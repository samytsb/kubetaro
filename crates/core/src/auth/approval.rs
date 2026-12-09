//! Exec plugin approvals: a plugin runs only once the user approved
//! its fingerprint, and a change of program, argument, environment or kubeconfig file
//! asks again.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use secrecy::ExposeSecret;
use sha2::{Digest, Sha256};

use crate::live::{AuthError, ContextSpec, ExecSpec};

use super::{AuthOptions, lock, path};

/// Domain separation of the fingerprint input, so that it never equals another hash.
const FINGERPRINT_DOMAIN: &[u8] = b"kd-exec-approval-v1";

/// The approval fingerprint of an exec plugin: SHA-256 (hex) over the absolute resolved
/// program, every argument, every `env` name and value, and the kubeconfig file that
/// defined the user. Never logged with its inputs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ApprovalFingerprint(pub String);

/// Computes the [`ApprovalFingerprint`] of `spec` once its program was resolved.
///
/// Each field is written with its length first, so that moving a character from one
/// argument to the next changes the fingerprint.
pub fn approval_fingerprint(
    spec: &ExecSpec,
    resolved_program: &Path,
    kubeconfig_file: &Path,
) -> ApprovalFingerprint {
    let mut hasher = Sha256::new();
    write_field(&mut hasher, FINGERPRINT_DOMAIN);
    write_field(&mut hasher, resolved_program.as_os_str().as_encoded_bytes());
    write_count(&mut hasher, spec.args.len());
    for argument in &spec.args {
        write_field(&mut hasher, argument.expose_secret().as_bytes());
    }
    write_count(&mut hasher, spec.env.len());
    for variable in &spec.env {
        write_field(&mut hasher, variable.name.as_bytes());
        write_field(&mut hasher, variable.value.expose_secret().as_bytes());
    }
    write_field(&mut hasher, kubeconfig_file.as_os_str().as_encoded_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest.iter() {
        hex.push_str(&format!("{byte:02x}"));
    }
    ApprovalFingerprint(hex)
}

/// Feeds one length-prefixed field to the hasher.
fn write_field(hasher: &mut Sha256, bytes: &[u8]) {
    write_count(hasher, bytes.len());
    hasher.update(bytes);
}

/// Feeds a count as 8 little-endian bytes.
fn write_count(hasher: &mut Sha256, count: usize) {
    hasher.update((count as u64).to_le_bytes());
}

/// Keeps the approved exec plugin fingerprints.
pub trait ApprovalStore: Send + Sync + 'static {
    /// Whether `fingerprint` was approved.
    fn is_approved(&self, fingerprint: &ApprovalFingerprint) -> bool;

    /// Records the approval of `fingerprint` (after the user confirmed in the UI).
    fn approve(&self, fingerprint: &ApprovalFingerprint) -> std::io::Result<()>;
}

/// An in-memory [`ApprovalStore`] (tests).
#[derive(Debug, Default)]
pub struct MemoryApprovals {
    approved: Mutex<BTreeSet<ApprovalFingerprint>>,
}

impl ApprovalStore for MemoryApprovals {
    fn is_approved(&self, fingerprint: &ApprovalFingerprint) -> bool {
        lock(&self.approved).contains(fingerprint)
    }

    fn approve(&self, fingerprint: &ApprovalFingerprint) -> std::io::Result<()> {
        lock(&self.approved).insert(fingerprint.clone());
        Ok(())
    }
}

/// What the approval dialog shows and approves for the exec plugin of a context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecApproval {
    /// The plugin name (`aws`, `gke-gcloud-auth-plugin`).
    pub plugin: String,
    /// The absolute program that would run.
    pub program: PathBuf,
    /// The kubeconfig file that defined the user.
    pub kubeconfig_file: PathBuf,
    /// The fingerprint to pass to [`ApprovalStore::approve`].
    pub fingerprint: ApprovalFingerprint,
    /// Whether the store already approves it.
    pub approved: bool,
}

/// The approval of the exec plugin of `context`, or `None` when the context uses no
/// plugin. Resolves the program on the plugin PATH but runs nothing.
pub fn exec_approval(
    context: &ContextSpec,
    options: &AuthOptions,
) -> Result<Option<ExecApproval>, AuthError> {
    let Some(spec) = &context.auth.exec else {
        return Ok(None);
    };
    let plugin = spec.plugin_name();
    let program = path::resolve_program(&spec.command, &options.env, &options.extra_path)
        .ok_or_else(|| AuthError::PluginNotFound {
            plugin: plugin.clone(),
            path_source: options.path_source.clone(),
        })?;
    let fingerprint = approval_fingerprint(spec, &program, &context.user_file);
    let approved = options.approvals.is_approved(&fingerprint);
    Ok(Some(ExecApproval {
        plugin,
        program,
        kubeconfig_file: context.user_file.clone(),
        fingerprint,
        approved,
    }))
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;
    use crate::live::{ExecEnvVar, ExecInteractiveMode};

    fn spec(args: &[&str]) -> ExecSpec {
        ExecSpec {
            api_version: "client.authentication.k8s.io/v1".to_string(),
            command: "aws".to_string(),
            args: args.iter().map(|arg| SecretString::from(*arg)).collect(),
            env: vec![ExecEnvVar {
                name: "AWS_PROFILE".to_string(),
                value: SecretString::from("dev"),
            }],
            interactive_mode: ExecInteractiveMode::Never,
            provide_cluster_info: false,
            install_hint: None,
        }
    }

    #[test]
    fn fingerprint_changes_with_each_input() {
        let program = Path::new("/usr/local/bin/aws");
        let file = Path::new("/fixtures/config");
        let base = approval_fingerprint(&spec(&["eks", "get-token"]), program, file);
        assert_eq!(base.0.len(), 64);
        assert_eq!(
            base,
            approval_fingerprint(&spec(&["eks", "get-token"]), program, file)
        );
        assert_ne!(
            base,
            approval_fingerprint(&spec(&["eks", "get-token", "--x"]), program, file)
        );
        assert_ne!(
            base,
            approval_fingerprint(&spec(&["eksg", "et-token"]), program, file)
        );
        assert_ne!(
            base,
            approval_fingerprint(&spec(&["eks", "get-token"]), Path::new("/opt/aws"), file)
        );
        assert_ne!(
            base,
            approval_fingerprint(&spec(&["eks", "get-token"]), program, Path::new("/other"))
        );
        let mut other_env = spec(&["eks", "get-token"]);
        other_env.env[0].value = SecretString::from("prod");
        assert_ne!(base, approval_fingerprint(&other_env, program, file));
    }

    #[test]
    fn memory_store_remembers_approvals() {
        let store = MemoryApprovals::default();
        let fingerprint = ApprovalFingerprint("ab".to_string());
        assert!(!store.is_approved(&fingerprint));
        store.approve(&fingerprint).expect("approve");
        assert!(store.is_approved(&fingerprint));
    }
}
