//! The installation key, the environment fingerprint and the partition key.
//!
//! Everything here is computed locally, without the network, so that the store
//! partition of a context is known at startup and offline.
//!
//! # What goes in the partition key
//!
//! Only non-secret identity fields, each fed to an HMAC-SHA-256 keyed with the
//! [`InstallKey`] (so the key reveals nothing to someone who reads the cache folder):
//!
//! | Field | Value |
//! |---|---|
//! | server | [`crate::live::ClusterTarget::server`] |
//! | trust | SHA-256 of each CA certificate (DER), or the `system-trust` marker |
//! | insecure | the `insecure` marker when `insecure-skip-tls-verify` is set |
//! | user | the kubeconfig user name |
//! | token | `present` when a token or token file is set (never the token) |
//! | client certificate | subject and issuer (DER) of the certificate, never the key |
//! | exec | command, arguments, `env` names and values |
//! | unsupported | the unsupported method name |
//! | env | the [`EnvFingerprint`] |
//!
//! A renewed token, a rotated token file, or a renewed client certificate with the same
//! subject and issuer keep the same partition.
//!
//! # Startup and the "identité différente" path
//!
//! At startup the login shell has not been read yet, so the key is computed with the
//! [`EnvFingerprint`] saved by the previous session ([`startup_partition_key`]). Once
//! the environment is resolved, [`partition_after_env`] computes the real fingerprint
//! and key, and says whether they differ from the startup ones ([`EnvRecheck`]).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use hmac::{KeyInit, Mac};
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use secrecy::{ExposeSecret, SecretBox};
use sha2::{Digest, Sha256};
use x509_cert::Certificate;
use x509_cert::der::{Decode, Encode};

use super::IdentityError;
use crate::live::{
    AuthSpec, ContextSpec, IDENTITY_ENV_VARS, PemSource, ResolvedEnv, TrustAnchors, UnsupportedAuth,
};

/// HMAC-SHA-256, the MAC of partition keys, fingerprints and pseudonyms.
pub type HmacSha256 = hmac::Hmac<sha2::Sha256>;

/// The length of the installation key, in bytes.
const INSTALL_KEY_LEN: usize = 32;

/// The random key of this installation (32 bytes, file mode 0600 in the app data
/// folder): HMAC key of partition keys and report pseudonyms.
pub struct InstallKey(SecretBox<[u8; INSTALL_KEY_LEN]>);

impl InstallKey {
    /// Reads the key at `path`, or creates it (random, mode 0600) when absent.
    ///
    /// The file holds the 32 raw bytes. A new key is written to a temporary file next to
    /// `path` and then linked to `path` without replacing it, so that two starts at once
    /// end with the same key and a crash never leaves a short key file. A file of the
    /// wrong length is an error: it is never replaced (that would move every cache to
    /// new partitions).
    pub fn load_or_create(path: &Path) -> Result<InstallKey, IdentityError> {
        let key_file_error = || IdentityError::KeyFile {
            path: path.to_path_buf(),
        };
        match read_key_file(path) {
            Ok(key) => return Ok(key),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(key_file_error()),
        }
        let mut bytes = [0u8; INSTALL_KEY_LEN];
        getrandom::fill(&mut bytes).map_err(|_| key_file_error())?;
        let created = create_key_file(path, &bytes);
        // Whether we created it or another start did at the same moment, the file now
        // holds the key to use.
        bytes.fill(0);
        created.map_err(|_| key_file_error())?;
        read_key_file(path).map_err(|_| key_file_error())
    }

    /// A key from fixed bytes (tests).
    pub fn from_bytes(bytes: [u8; INSTALL_KEY_LEN]) -> InstallKey {
        InstallKey(SecretBox::new(Box::new(bytes)))
    }

    /// A random key that is never saved: the pseudonyms of one diagnostic report when
    /// the installation key cannot be read (the fixtures of a UI, a data folder that
    /// cannot be written). `None` without a random source.
    pub fn ephemeral() -> Option<InstallKey> {
        let mut bytes = [0u8; INSTALL_KEY_LEN];
        getrandom::fill(&mut bytes).ok()?;
        let key = InstallKey::from_bytes(bytes);
        bytes.fill(0);
        Some(key)
    }

    /// The key bytes, for the HMAC computations of this module only.
    pub(crate) fn expose_bytes(&self) -> &[u8; INSTALL_KEY_LEN] {
        self.0.expose_secret()
    }

    /// A new HMAC keyed with this key.
    pub(super) fn mac(&self) -> HmacSha256 {
        // An HMAC key shorter than the hash block (64 bytes for SHA-256) is padded with
        // zeros by the HMAC definition, so this block-sized key gives the same MAC as the
        // 32 key bytes, without the fallible `new_from_slice`.
        let mut block = hmac::digest::Key::<HmacSha256>::default();
        block[..INSTALL_KEY_LEN].copy_from_slice(self.expose_bytes());
        let mac = <HmacSha256 as KeyInit>::new(&block);
        block.fill(0);
        mac
    }
}

impl std::fmt::Debug for InstallKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("InstallKey(<redacted>)")
    }
}

/// Reads a key file of exactly 32 bytes, and tightens its mode to 0600 on Unix.
fn read_key_file(path: &Path) -> io::Result<InstallKey> {
    let bytes = fs::read(path)?;
    let key: [u8; INSTALL_KEY_LEN] = bytes.as_slice().try_into().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "installation key of wrong length",
        )
    })?;
    restrict_mode(path)?;
    Ok(InstallKey::from_bytes(key))
}

/// Writes `bytes` to a new file at `path`, never replacing an existing one.
fn create_key_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = temporary_path(path)?;
    let written = write_new_private_file(&temporary, bytes).and_then(|()| {
        // `hard_link` fails when `path` exists: the first start to link wins.
        match fs::hard_link(&temporary, path) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
            _ => Ok(()),
        }
    });
    let removed = fs::remove_file(&temporary);
    written?;
    removed
}

/// A random temporary name next to `path`.
fn temporary_path(path: &Path) -> io::Result<PathBuf> {
    let suffix = getrandom::u64().map_err(|_| io::Error::other("no random source"))?;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{suffix:016x}"));
    Ok(path.with_file_name(name))
}

/// Creates `path` (it must not exist) with mode 0600 on Unix and writes `bytes`.
fn write_new_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Sets the mode of `path` to 0600 when it is wider (Unix only).
fn restrict_mode(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path)?.permissions().mode();
        if mode & 0o077 != 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The key of a store partition (hex HMAC).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PartitionKey(pub String);

/// HMAC of the identity variables of the resolved environment (exec `env` names, and
/// [`crate::live::env_dump::IDENTITY_ENV_VARS`]), saved per context between sessions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnvFingerprint(pub String);

/// The [`EnvFingerprint`] of `auth` in `env`.
///
/// Only an exec plugin reads the environment, so a context without `exec` always gets
/// the same fingerprint (a changed `AWS_PROFILE` does not move a token context). For an
/// exec plugin, each variable of [`IDENTITY_ENV_VARS`] and of the plugin `env` names
/// counts with the value the plugin sees: the `env` entry of the kubeconfig when it sets
/// the variable (it overrides the environment, like client-go), else the resolved value,
/// else "unset".
pub fn env_fingerprint(key: &InstallKey, auth: &AuthSpec, env: &ResolvedEnv) -> EnvFingerprint {
    let mut fields = Fields::new(key, "kd-env-fingerprint/v1");
    match &auth.exec {
        None => fields.add("exec", b"none"),
        Some(exec) => {
            let mut names: Vec<&str> = IDENTITY_ENV_VARS.to_vec();
            names.extend(exec.env.iter().map(|var| var.name.as_str()));
            names.sort_unstable();
            names.dedup();
            for name in names {
                // The last `env` entry of a name wins, like a process environment.
                let from_kubeconfig = exec.env.iter().rev().find(|var| var.name == name);
                let value = match from_kubeconfig {
                    Some(var) => Some(var.value.expose_secret()),
                    None => env.expose(name),
                };
                fields.add("var-name", name.as_bytes());
                match value {
                    Some(value) => fields.add("var-value", value.as_bytes()),
                    None => fields.add("var-unset", b""),
                }
            }
        }
    }
    EnvFingerprint(fields.finish())
}

/// The partition key of `context` (see the module documentation for the fields).
///
/// Reads the client certificate file when the kubeconfig names one (its subject and
/// issuer only). An unreadable or invalid CA bundle or certificate is
/// [`IdentityError::Certificate`].
pub fn partition_key(
    key: &InstallKey,
    context: &ContextSpec,
    env: &EnvFingerprint,
) -> Result<PartitionKey, IdentityError> {
    let mut fields = Fields::new(key, "kd-partition/v1");
    let target = &context.target;
    fields.add("server", target.server.as_bytes());
    match &target.trust {
        TrustAnchors::System => fields.add("trust", b"system-trust"),
        TrustAnchors::Bundle(bundle) => {
            let certificates = bundle
                .certificates()
                .map_err(|_| IdentityError::Certificate)?;
            for certificate in certificates {
                fields.add("ca-sha256", &Sha256::digest(certificate.as_ref()));
            }
        }
    }
    if target.is_insecure() {
        fields.add("tls", b"insecure");
    }
    fields.add("user", context.user_name.as_bytes());
    let auth = &context.auth;
    if auth.bearer.is_some() {
        fields.add("token", b"present");
    }
    if let Some(client) = &auth.client_certificate {
        let (subject, issuer) = certificate_names(&client.certificate)?;
        fields.add("cert-subject", &subject);
        fields.add("cert-issuer", &issuer);
    }
    if let Some(exec) = &auth.exec {
        fields.add("exec-command", exec.command.as_bytes());
        for argument in &exec.args {
            fields.add("exec-arg", argument.expose_secret().as_bytes());
        }
        for var in &exec.env {
            fields.add("exec-env-name", var.name.as_bytes());
            fields.add("exec-env-value", var.value.expose_secret().as_bytes());
        }
    }
    match &auth.unsupported {
        Some(UnsupportedAuth::AuthProvider { name }) => {
            fields.add("auth-provider", name.as_bytes());
        }
        Some(UnsupportedAuth::BasicAuth) => fields.add("basic-auth", b"present"),
        Some(UnsupportedAuth::Impersonation) => fields.add("impersonation", b"present"),
        None => {}
    }
    fields.add("env", env.0.as_bytes());
    Ok(PartitionKey(fields.finish()))
}

/// A stable, opaque file name for the context named `context_name` (64 hex
/// characters): where the live host keeps what it remembers about a context between
/// sessions (the saved [`EnvFingerprint`]). Context names may hold `/` or `:` (EKS
/// ARNs) and must not appear in file names of the cache folders.
pub fn context_tag(key: &InstallKey, context_name: &str) -> String {
    let mut fields = Fields::new(key, "kd-context-tag/v1");
    fields.add("context", context_name.as_bytes());
    fields.finish()
}

/// The length of a report pseudonym, in hex characters (48 bits: no collision in the
/// few names of one report, and nothing to brute-force from the report alone).
pub const PSEUDONYM_LEN: usize = 12;

/// The pseudonym of `value` in the diagnostic report: the first [`PSEUDONYM_LEN`] hex
/// characters of an HMAC with the installation key, so the same name gives the same
/// pseudonym in every report of this installation and nobody without the key can tell
/// which name it was. `category` (`context`, `plugin`, ...) keeps equal texts of two
/// categories apart.
pub fn report_pseudonym(key: &InstallKey, category: &str, value: &str) -> String {
    let mut fields = Fields::new(key, "kd-report-pseudonym/v1");
    fields.add("category", category.as_bytes());
    fields.add("value", value.as_bytes());
    let mut hex = fields.finish();
    hex.truncate(PSEUDONYM_LEN);
    hex
}

/// The partition key to open at startup, before the login shell is read: with the
/// fingerprint `saved` by the previous session for this context. `None` on the first
/// session of a context (nothing cached yet: wait for the environment).
pub fn startup_partition_key(
    key: &InstallKey,
    context: &ContextSpec,
    saved: Option<&EnvFingerprint>,
) -> Result<Option<PartitionKey>, IdentityError> {
    saved
        .map(|fingerprint| partition_key(key, context, fingerprint))
        .transpose()
}

/// How the environment read from the login shell compares with the startup key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvRecheck {
    /// No fingerprint was saved (first session of the context): open the resolved key.
    FirstSession,
    /// The identity variables did not change: keep the startup partition.
    Unchanged,
    /// The identity variables changed: the "identité différente" path. The startup
    /// partition must not be shown as this identity's data.
    Differs {
        /// The key that was opened at startup.
        startup: PartitionKey,
    },
}

/// The fingerprint and key of a context once the environment is resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPartition {
    /// The fingerprint to save for the next session.
    pub fingerprint: EnvFingerprint,
    /// The partition key with that fingerprint.
    pub key: PartitionKey,
    /// How it compares with the startup key.
    pub recheck: EnvRecheck,
}

/// Recomputes the fingerprint and the partition key of `context` with the resolved
/// environment `env`, and compares them with the fingerprint `saved` by the previous
/// session (the one [`startup_partition_key`] used).
pub fn partition_after_env(
    key: &InstallKey,
    context: &ContextSpec,
    saved: Option<&EnvFingerprint>,
    env: &ResolvedEnv,
) -> Result<ResolvedPartition, IdentityError> {
    let fingerprint = env_fingerprint(key, &context.auth, env);
    let resolved = partition_key(key, context, &fingerprint)?;
    let recheck = match saved {
        None => EnvRecheck::FirstSession,
        Some(saved) if *saved == fingerprint => EnvRecheck::Unchanged,
        Some(saved) => EnvRecheck::Differs {
            startup: partition_key(key, context, saved)?,
        },
    };
    Ok(ResolvedPartition {
        fingerprint,
        key: resolved,
        recheck,
    })
}

/// The DER subject and issuer of the client certificate of `source` (the first
/// certificate of the PEM text).
fn certificate_names(source: &PemSource) -> Result<(Vec<u8>, Vec<u8>), IdentityError> {
    let der = match source {
        PemSource::Inline(pem) => CertificateDer::from_pem_slice(pem.expose_secret().as_bytes()),
        // The context list reads it (for "last opened"): capped, and only a regular
        // file, never a FIFO or a device that could hold the caller.
        PemSource::File(path) => {
            let pem = crate::kubeconfig::files::read_capped(path)
                .map_err(|_| IdentityError::Certificate)?;
            CertificateDer::from_pem_slice(&pem)
        }
    }
    .map_err(|_| IdentityError::Certificate)?;
    let certificate =
        Certificate::from_der(der.as_ref()).map_err(|_| IdentityError::Certificate)?;
    let tbs = certificate.tbs_certificate();
    let subject = tbs
        .subject()
        .to_der()
        .map_err(|_| IdentityError::Certificate)?;
    let issuer = tbs
        .issuer()
        .to_der()
        .map_err(|_| IdentityError::Certificate)?;
    Ok((subject, issuer))
}

/// An HMAC over named fields, each written as tag, length and bytes so that two
/// different field lists never give the same input.
pub(super) struct Fields {
    mac: HmacSha256,
}

impl Fields {
    /// A new MAC for the purpose `domain` (a different domain gives unrelated values).
    pub(super) fn new(key: &InstallKey, domain: &str) -> Self {
        let mut fields = Fields { mac: key.mac() };
        fields.add("domain", domain.as_bytes());
        fields
    }

    /// Adds one field.
    pub(super) fn add(&mut self, tag: &str, value: &[u8]) {
        for part in [tag.as_bytes(), value] {
            self.mac.update(&(part.len() as u64).to_be_bytes());
            self.mac.update(part);
        }
    }

    /// The MAC in lower-case hex.
    pub(super) fn finish(self) -> String {
        let bytes = self.mac.finalize().into_bytes();
        let mut hex = String::with_capacity(bytes.len() * 2);
        for byte in bytes.iter() {
            hex.push_str(&format!("{byte:02x}"));
        }
        hex
    }
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;
    use crate::live::{BearerSource, ClusterTarget, ExecEnvVar, ExecInteractiveMode, ExecSpec};

    /// The partition key is built on these bytes: a library that wrote the names in
    /// another order would move the user to another partition.
    #[test]
    fn the_names_of_a_certificate_are_the_bytes_it_holds() {
        // Several groups in one set, as Kubernetes writes them.
        let pem = include_str!("../../tests/fixtures/identity/groups.pem");
        let source = PemSource::Inline(SecretString::from(pem.to_string()));
        let (subject, issuer) = certificate_names(&source).expect("a valid certificate");
        let der = CertificateDer::from_pem_slice(pem.as_bytes()).expect("a PEM certificate");
        assert_eq!(subject.len(), 88);
        assert_eq!(subject, issuer, "self-signed");
        let found = der.windows(subject.len()).filter(|part| *part == subject);
        assert_eq!(found.count(), 2, "the subject and the issuer, unchanged");
    }

    fn key() -> InstallKey {
        InstallKey::from_bytes([7; 32])
    }

    fn token_context(token: &str) -> ContextSpec {
        ContextSpec {
            context_name: "dev".to_string(),
            cluster_name: "dev".to_string(),
            user_name: "alice".to_string(),
            namespace: None,
            target: ClusterTarget::new("https://k8s.test:6443"),
            auth: AuthSpec {
                bearer: Some(BearerSource::Inline(SecretString::from(token.to_string()))),
                ..AuthSpec::anonymous()
            },
            user_file: PathBuf::from("/fixtures/config"),
            kubeconfig_files: vec![PathBuf::from("/fixtures/config")],
        }
    }

    fn exec_auth(env: Vec<ExecEnvVar>) -> AuthSpec {
        AuthSpec {
            exec: Some(ExecSpec {
                api_version: "client.authentication.k8s.io/v1".to_string(),
                command: "aws".to_string(),
                args: vec![SecretString::from("eks".to_string())],
                env,
                interactive_mode: ExecInteractiveMode::Never,
                provide_cluster_info: false,
                install_hint: None,
            }),
            ..AuthSpec::anonymous()
        }
    }

    #[test]
    fn the_hmac_matches_the_rfc_4231_definition_with_a_padded_key() {
        // A block-sized key padded with zeros must give the MAC of the short key.
        let short = <HmacSha256 as KeyInit>::new_from_slice(&[7; 32]);
        let Ok(mut short) = short else {
            panic!("HMAC accepts any key length");
        };
        short.update(b"abc");
        let mut padded = key().mac();
        padded.update(b"abc");
        assert_eq!(
            short.finalize().into_bytes(),
            padded.finalize().into_bytes()
        );
    }

    #[test]
    fn a_renewed_token_keeps_the_partition() {
        let env = EnvFingerprint("e".to_string());
        let first = partition_key(&key(), &token_context("kd-witness-token-1"), &env);
        let second = partition_key(&key(), &token_context("kd-witness-token-2"), &env);
        assert_eq!(first, second);
        let Ok(PartitionKey(hex)) = first else {
            panic!("a token context has a key");
        };
        assert_eq!(hex.len(), 64);
        assert!(
            hex.bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
    }

    #[test]
    fn the_install_key_changes_every_key() {
        let env = EnvFingerprint("e".to_string());
        let context = token_context("t");
        let other = InstallKey::from_bytes([8; 32]);
        assert_ne!(
            partition_key(&key(), &context, &env),
            partition_key(&other, &context, &env)
        );
    }

    #[test]
    fn the_env_fingerprint_ignores_the_environment_without_exec() {
        let auth = token_context("t").auth;
        let prod = ResolvedEnv::from_pairs([("AWS_PROFILE".to_string(), "prod".to_string())]);
        assert_eq!(
            env_fingerprint(&key(), &auth, &prod),
            env_fingerprint(&key(), &auth, &ResolvedEnv::empty())
        );
    }

    #[test]
    fn a_kubeconfig_env_entry_overrides_the_resolved_value() {
        let pinned = exec_auth(vec![ExecEnvVar {
            name: "AWS_PROFILE".to_string(),
            value: SecretString::from("prod".to_string()),
        }]);
        let prod = ResolvedEnv::from_pairs([("AWS_PROFILE".to_string(), "prod".to_string())]);
        let dev = ResolvedEnv::from_pairs([("AWS_PROFILE".to_string(), "dev".to_string())]);
        assert_eq!(
            env_fingerprint(&key(), &pinned, &prod),
            env_fingerprint(&key(), &pinned, &dev)
        );
        let free = exec_auth(Vec::new());
        assert_ne!(
            env_fingerprint(&key(), &free, &prod),
            env_fingerprint(&key(), &free, &dev)
        );
        // Unset and empty are different values.
        let empty = ResolvedEnv::from_pairs([("AWS_PROFILE".to_string(), String::new())]);
        assert_ne!(
            env_fingerprint(&key(), &free, &empty),
            env_fingerprint(&key(), &free, &ResolvedEnv::empty())
        );
    }

    #[test]
    fn fields_are_length_prefixed() {
        let mut one = Fields::new(&key(), "d");
        one.add("a", b"bc");
        let mut two = Fields::new(&key(), "d");
        two.add("ab", b"c");
        assert_ne!(one.finish(), two.finish());
    }

    #[test]
    fn the_install_key_debug_is_redacted() {
        assert_eq!(format!("{:?}", key()), "InstallKey(<redacted>)");
    }

    #[test]
    fn report_pseudonyms_are_stable_per_key_and_category() {
        let one = report_pseudonym(&key(), "context", "prod-eu");
        assert_eq!(one.len(), PSEUDONYM_LEN);
        assert!(one.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(one, report_pseudonym(&key(), "context", "prod-eu"));
        assert_ne!(one, report_pseudonym(&key(), "context", "prod-us"));
        assert_ne!(one, report_pseudonym(&key(), "plugin", "prod-eu"));
        let other = InstallKey::from_bytes([8; 32]);
        assert_ne!(one, report_pseudonym(&other, "context", "prod-eu"));
        // Not the context tag of the cache folders (another domain).
        assert!(!context_tag(&key(), "prod-eu").starts_with(&one));
    }

    #[test]
    fn ephemeral_keys_differ() {
        let (Some(first), Some(second)) = (InstallKey::ephemeral(), InstallKey::ephemeral()) else {
            panic!("no random source");
        };
        assert_ne!(
            report_pseudonym(&first, "context", "a"),
            report_pseudonym(&second, "context", "a")
        );
    }
}
