//! How the diagnostic report is built ([`crate::diagnostic`], which says what it holds
//! and what it never holds). Private: it names kd-core (the installation key and its
//! pseudonyms, the cache schema version), which no public module of kd-shell may do.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jiff::Timestamp;
use kd_api::connection::{
    AccessLimit, AccessLimitReason, ConnectionState, EsoApiState, EsoRelease, IdentityStatus,
};
use kd_api::{Freshness, Kind, UnixMillis};
use kd_core::identity::{InstallKey, report_pseudonym};

use crate::contexts::{AuthKind, ContextEntry};
use crate::diagnostic::{REPORT_FORMAT, ReportEnv};
use crate::host::{HostPhase, HostStatus};

/// What the host keeps to write a report: the installation key and the logs folder.
#[derive(Debug, Clone, Default)]
pub(crate) struct ReportSource {
    /// The installation key; `None` when it cannot be read (the fixtures of a UI, a
    /// data folder that cannot be written): a key for this report only is drawn
    /// instead.
    pub(crate) key: Option<Arc<InstallKey>>,
    /// The logs folder, which holds the panic reports; `None` for the fixtures of a UI.
    pub(crate) logs: Option<PathBuf>,
}

impl ReportSource {
    /// The report of a host of kind `host` (`live`, `fixture`) at `now`.
    pub(crate) fn report(
        &self,
        host: &'static str,
        status: &HostStatus,
        contexts: &[ContextEntry],
        env: &ReportEnv,
        now: UnixMillis,
    ) -> String {
        let (key, stable) = match &self.key {
            Some(key) => (Some(Arc::clone(key)), true),
            None => (InstallKey::ephemeral().map(Arc::new), false),
        };
        let platform = Platform::read();
        let panic = self.logs.as_deref().and_then(last_panic);
        let context = status.connection.context.as_deref().or_else(|| {
            contexts
                .iter()
                .find(|context| context.current)
                .map(|context| context.name.as_str())
        });
        let current = context.and_then(|name| contexts.iter().find(|entry| entry.name == name));
        render(&Input {
            now,
            host,
            platform: &platform,
            env,
            status,
            context,
            auth: current.map(|entry| &entry.auth),
            key: key.as_deref(),
            stable,
            panic: panic.as_ref(),
        })
    }
}

/// [`crate::diagnostic::standalone_report`]: no installation key, no panic report.
pub(crate) fn standalone(
    status: &HostStatus,
    contexts: &[ContextEntry],
    env: &ReportEnv,
    now: UnixMillis,
) -> String {
    ReportSource::default().report("fixture", status, contexts, env, now)
}

/// [`crate::diagnostic::offline_report`]: the installation key of `config` if it
/// exists (never created here) and the panic reports of its logs folder.
pub(crate) fn offline(
    config: &crate::live::LiveConfig,
    status: &HostStatus,
    contexts: &[ContextEntry],
    env: &ReportEnv,
) -> String {
    without_host("live, offline", config, status, contexts, env)
}

/// The report of the no-context start ([`crate::live::NoContextHost`]): as
/// [`offline`], no context.
pub(crate) fn no_context(
    config: &crate::live::LiveConfig,
    status: &HostStatus,
    contexts: &[ContextEntry],
    env: &ReportEnv,
) -> String {
    without_host("live, no context", config, status, contexts, env)
}

/// The report of a live window that runs no host: the installation key of `config` if
/// it exists (never created here) and the panic reports of its logs folder.
fn without_host(
    host: &'static str,
    config: &crate::live::LiveConfig,
    status: &HostStatus,
    contexts: &[ContextEntry],
    env: &ReportEnv,
) -> String {
    let key_file = config.dirs.install_key_file();
    let key = key_file
        .is_file()
        .then(|| InstallKey::load_or_create(&key_file).ok())
        .flatten()
        .map(Arc::new);
    let source = ReportSource {
        key,
        logs: Some(config.dirs.logs.clone()),
    };
    source.report(host, status, contexts, env, crate::clock::system_now())
}

/// The OS and the webview, read from the system files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Platform {
    /// `macOS 27.2.1 (aarch64)`.
    pub(crate) os: String,
    /// The WebKit build (`22625.2.8.11.9`), macOS only.
    pub(crate) webkit: Option<String>,
}

impl Platform {
    /// Reads the OS version and the WebKit version of this system.
    pub(crate) fn read() -> Platform {
        let arch = std::env::consts::ARCH;
        let (name, version) = match std::env::consts::OS {
            "macos" => (
                "macOS",
                read_small("/System/Library/CoreServices/SystemVersion.plist")
                    .and_then(|text| plist_string(&text, "ProductVersion")),
            ),
            "linux" => (
                "Linux",
                read_small("/etc/os-release")
                    .or_else(|| read_small("/usr/lib/os-release"))
                    .and_then(|text| os_release(&text)),
            ),
            "windows" => ("Windows", None),
            other => (other, None),
        };
        let os = match version {
            Some(version) => format!("{name} {} ({arch})", version_text(&version)),
            None => format!("{name} ({arch})"),
        };
        let webkit = (std::env::consts::OS == "macos")
            .then(|| {
                read_small("/System/Library/Frameworks/WebKit.framework/Resources/Info.plist")
                    .and_then(|text| plist_string(&text, "CFBundleVersion"))
            })
            .flatten();
        Platform { os, webkit }
    }
}

/// The last panic of the logs folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PanicFacts {
    /// The report file name (`panic-20261115T083000Z.txt`).
    pub(crate) file: String,
    /// Where in the code (`crates/core/src/engine/mod.rs:120:9`), if the report says.
    pub(crate) location: Option<String>,
}

/// The newest panic report of `logs`, with where it happened.
fn last_panic(logs: &Path) -> Option<PanicFacts> {
    let path = crate::panic::panic_reports(logs).into_iter().next()?;
    let file = path.file_name()?.to_str()?.to_string();
    let location = read_small(&path).and_then(|text| {
        text.lines()
            .find_map(|line| line.strip_prefix("location: "))
            .map(code_location)
    });
    Some(PanicFacts { file, location })
}

/// Everything [`render`] writes.
struct Input<'a> {
    now: UnixMillis,
    host: &'static str,
    platform: &'a Platform,
    env: &'a ReportEnv,
    status: &'a HostStatus,
    /// The context in use (shown as a pseudonym only).
    context: Option<&'a str>,
    /// Its auth method.
    auth: Option<&'a AuthKind>,
    /// The key of the pseudonyms; `None` without a random source (names are then
    /// left out).
    key: Option<&'a InstallKey>,
    /// The key is the installation key (pseudonyms stable across reports).
    stable: bool,
    panic: Option<&'a PanicFacts>,
}

/// The report text.
fn render(input: &Input<'_>) -> String {
    let status = input.status;
    let connection = &status.connection;
    let mut out = String::new();
    let line = |out: &mut String, label: &str, value: &str| {
        let _ = writeln!(out, "{label}: {value}");
    };

    out.push_str("Kubetaro diagnostic report\n");
    line(&mut out, "format", &REPORT_FORMAT.to_string());
    line(&mut out, "generated", &time_text(input.now));
    line(&mut out, "app", env!("CARGO_PKG_VERSION"));
    line(&mut out, "os", &input.platform.os);
    let ui = match &input.platform.webkit {
        Some(webkit) => format!(
            "{}, WebKit {}",
            version_text(&input.env.ui),
            version_text(webkit)
        ),
        None => version_text(&input.env.ui),
    };
    line(&mut out, "ui", &ui);
    line(
        &mut out,
        "locale",
        &optional_text(input.env.locale.as_deref()),
    );
    line(
        &mut out,
        "keyboard",
        &keyboard_text(input.env.keyboard.as_deref()),
    );
    line(
        &mut out,
        "cache schema",
        &kd_core::store::SCHEMA_VERSION.to_string(),
    );
    let pseudonyms = match (input.key, input.stable) {
        (Some(_), true) => "stable for this installation",
        (Some(_), false) => "for this report only",
        (None, _) => "none (names left out)",
    };
    line(&mut out, "pseudonyms", pseudonyms);

    out.push_str("\n[connection]\n");
    line(&mut out, "host", input.host);
    let context = match (input.context, input.key) {
        (Some(name), Some(key)) => format!("ctx-{}", report_pseudonym(key, "context", name)),
        (Some(_), None) => "(left out)".to_string(),
        (None, _) => "none".to_string(),
    };
    line(&mut out, "context", &context);
    line(&mut out, "state", &state_text(connection.shown_state()));
    line(&mut out, "identity", identity_text(&connection.identity));
    line(&mut out, "auth", &auth_text(input.auth, input.key));
    let tls = if connection.tls_verification_disabled {
        "disabled by the kubeconfig"
    } else {
        "on"
    };
    line(&mut out, "tls verification", tls);
    line(
        &mut out,
        "server version",
        &optional_text(connection.server_version.as_deref()),
    );
    line(
        &mut out,
        "external secrets api",
        &eso_text(connection.eso_api.as_ref()),
    );
    line(
        &mut out,
        "external secrets release",
        &release_text(connection.eso_release.as_ref()),
    );
    line(
        &mut out,
        "restarts after a crash",
        &input.env.restarts.to_string(),
    );
    let phase = match status.phase {
        HostPhase::Loading => "loading",
        HostPhase::Live => "live",
        HostPhase::Stopped => "stopped",
        HostPhase::NoContext => "no context",
    };
    line(&mut out, "engine", phase);
    line(
        &mut out,
        "event channel full",
        &format!("{} times", status.channel_overflows),
    );

    out.push_str("\n[objects]\n");
    if status.objects.is_empty() {
        out.push_str("none\n");
    }
    for count in &status.objects {
        let mut value = count.objects.to_string();
        if count.undecoded > 0 {
            let _ = write!(value, " ({} undecoded)", count.undecoded);
        }
        line(&mut out, kind_text(count.kind), &value);
    }

    out.push_str("\n[watches]\n");
    let watches = watch_lines(status);
    if watches.is_empty() {
        out.push_str("none\n");
    }
    for (kind, value) in watches {
        line(&mut out, kind, &value);
    }

    out.push_str("\n[access limits]\n");
    if connection.limits.is_empty() {
        out.push_str("none\n");
    }
    for limit in &connection.limits {
        line(&mut out, kind_text(limit.kind), &limit_text(limit));
    }

    let _ = writeln!(
        out,
        "\n[errors] (last {}, oldest first)",
        crate::host::MAX_RECENT_ERRORS
    );
    if status.errors.is_empty() {
        out.push_str("none\n");
    }
    for error in &status.errors {
        let kind = error.kind.map_or("connection", kind_text);
        let _ = writeln!(
            out,
            "{} {} {kind}",
            time_text(error.at),
            error.code.as_str()
        );
    }

    out.push_str("\n[last panic]\n");
    match input.panic {
        Some(panic) => {
            let _ = writeln!(
                out,
                "{} at {}",
                panic.file,
                panic.location.as_deref().unwrap_or("unknown")
            );
        }
        None => out.push_str("none\n"),
    }
    out
}

/// The watches of each kind, as freshness counts (`live 11, possibly stale 1`), in
/// the order of [`Kind::ALL`]. The namespaces are left out.
fn watch_lines(status: &HostStatus) -> Vec<(&'static str, String)> {
    let mut lines = Vec::new();
    for kind in Kind::ALL {
        let mut counts: Vec<(&'static str, usize)> = Vec::new();
        for scope in status.scopes.iter().filter(|scope| scope.kind == kind) {
            let tag = freshness_text(&scope.freshness);
            match counts.iter_mut().find(|(known, _)| *known == tag) {
                Some((_, count)) => *count += 1,
                None => counts.push((tag, 1)),
            }
        }
        if counts.is_empty() {
            continue;
        }
        let value = counts
            .iter()
            .map(|(tag, count)| format!("{tag} {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push((kind_text(kind), value));
    }
    lines
}

/// The API plural of a kind; any discovered kind is `other` (its group may name the
/// user's company: never written).
fn kind_text(kind: Kind) -> &'static str {
    match kind {
        Kind::Pod => "pods",
        Kind::ExternalSecret => "externalsecrets",
        Kind::SecretStore => "secretstores",
        Kind::ClusterSecretStore => "clustersecretstores",
        Kind::Secret => "secrets",
        Kind::ConfigMap => "configmaps",
        Kind::Event => "events",
        Kind::Owner => "owners",
        Kind::Resource(_) => "other",
    }
}

fn freshness_text(freshness: &Freshness) -> &'static str {
    match freshness {
        Freshness::Live => "live",
        Freshness::Cache { .. } => "cache",
        Freshness::PossiblyStale { .. } => "possibly stale",
        Freshness::Forbidden { .. } => "forbidden",
        Freshness::Absent { .. } => "absent",
        Freshness::AbsentUnconfirmed { .. } => "absent unconfirmed",
        Freshness::Untracked => "untracked",
    }
}

/// The connection state; plugin names, URLs, device codes and stderr are left out.
fn state_text(state: &ConnectionState) -> String {
    match state {
        ConnectionState::Offline => "offline".to_string(),
        ConnectionState::Starting => "starting".to_string(),
        ConnectionState::AwaitingApproval { .. } => "awaiting plugin approval".to_string(),
        ConnectionState::Connecting { .. } => "connecting".to_string(),
        ConnectionState::Interactive { .. } => "waiting for a browser login".to_string(),
        ConnectionState::Connected => "connected".to_string(),
        ConnectionState::Failed { failure } => format!("failed {}", failure.code.as_str()),
    }
}

/// Whether the identity is confirmed; the user and the groups are left out.
fn identity_text(identity: &IdentityStatus) -> &'static str {
    match identity {
        IdentityStatus::Unconfirmed => "unconfirmed",
        IdentityStatus::Unavailable => "unconfirmed (SelfSubjectReview not served)",
        IdentityStatus::Confirmed { .. } => "confirmed",
        IdentityStatus::Different { .. } => "confirmed (cache of another identity hidden)",
    }
}

/// Exec plugins written by name; any other plugin is a pseudonym (its name may be a
/// script of the user).
const KNOWN_PLUGINS: &[&str] = &[
    "aws",
    "aws-iam-authenticator",
    "az",
    "doctl",
    "gcloud",
    "gke-gcloud-auth-plugin",
    "ibmcloud",
    "kubectl",
    "kubectl-oidc_login",
    "kubelogin",
    "oc",
    "oci",
    "pinniped",
    "rancher",
    "scw",
    "tsh",
];

/// Unsupported auth methods written by name.
const KNOWN_METHODS: &[&str] = &[
    "azure",
    "basic-auth",
    "gcp",
    "impersonation",
    "oidc",
    "openstack",
];

/// The auth method of the context, with its plugin.
fn auth_text(auth: Option<&AuthKind>, key: Option<&InstallKey>) -> String {
    let named = |category: &str, value: &str, known: &[&str]| -> String {
        let base = value.rsplit(['/', '\\']).next().unwrap_or(value);
        if known.contains(&base) {
            base.to_string()
        } else {
            match key {
                Some(key) => format!("{category}-{}", report_pseudonym(key, category, value)),
                None => "(left out)".to_string(),
            }
        }
    };
    match auth {
        None => "unknown".to_string(),
        Some(AuthKind::Exec { plugin }) => {
            format!("exec, plugin {}", named("plugin", plugin, KNOWN_PLUGINS))
        }
        Some(AuthKind::Token) => "token".to_string(),
        Some(AuthKind::ClientCertificate) => "client certificate".to_string(),
        Some(AuthKind::Oidc) => "auth-provider oidc (unsupported)".to_string(),
        Some(AuthKind::Anonymous) => "anonymous".to_string(),
        Some(AuthKind::Unsupported { name }) => {
            format!("unsupported {}", named("method", name, KNOWN_METHODS))
        }
    }
}

fn eso_text(eso: Option<&EsoApiState>) -> String {
    match eso {
        None => "not read yet".to_string(),
        Some(EsoApiState::Served { version }) => {
            format!("external-secrets.io/{} served", version_text(version))
        }
        Some(EsoApiState::Absent) => "absent".to_string(),
        Some(EsoApiState::Unsupported { version }) => {
            format!(
                "external-secrets.io/{} only (unsupported)",
                version_text(version)
            )
        }
        Some(EsoApiState::Unknown) => "discovery failed, v1 tried".to_string(),
    }
}

/// The release of the ESO controller (versions already checked by the host, checked
/// again here).
fn release_text(release: Option<&EsoRelease>) -> String {
    match release {
        None => "not read yet".to_string(),
        Some(EsoRelease::Versions { versions }) => versions
            .iter()
            .take(3)
            .map(|version| version_text(version))
            .collect::<Vec<_>>()
            .join(", "),
        Some(EsoRelease::NotFound) => {
            "not found (no Deployment labelled app.kubernetes.io/name=external-secrets)".to_string()
        }
        Some(EsoRelease::Forbidden) => "not readable (Deployments forbidden)".to_string(),
        Some(EsoRelease::Failed { code }) => format!("not read ({})", code.as_str()),
    }
}

/// An access limit reduced to its reason and code; the namespaces are left out.
fn limit_text(limit: &AccessLimit) -> String {
    match &limit.reason {
        AccessLimitReason::Rights {
            namespaces, code, ..
        } => format!(
            "{}, watched in {} namespaces",
            code.as_str(),
            namespaces.len()
        ),
        AccessLimitReason::Unreadable { code, .. } => format!("{}, not readable", code.as_str()),
        AccessLimitReason::NamespaceCap { tracked, total, .. } => {
            format!("namespace cap, {tracked} of {total} namespaces")
        }
    }
}

/// `2026-11-15T08:30:00Z` (UTC, to the second).
fn time_text(at: UnixMillis) -> String {
    Timestamp::from_second(at.div_euclid(1_000))
        .map(|time| time.to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}

/// The longest version-like text kept.
const MAX_VERSION_LEN: usize = 64;

/// `text` if it looks like a version, a locale or a layout identifier (letters,
/// digits, `.`, `_`, `-`, `+`, `@`, spaces between words; at most 64 characters),
/// else `(unreadable)`: a text of the cluster or of the system never brings anything
/// else into the report.
fn version_text(text: &str) -> String {
    let text = text.trim();
    let allowed =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '@' | ' ');
    if text.is_empty() || text.len() > MAX_VERSION_LEN || !text.chars().all(allowed) {
        return "(unreadable)".to_string();
    }
    text.to_string()
}

/// The keyboard layout: an Apple layout as its identifier
/// (`com.apple.keylayout.French`); any other one was installed by the user and its
/// identifier may carry a name they chose, so only its existence is written.
fn keyboard_text(layout: Option<&str>) -> String {
    match layout {
        None => "unknown".to_string(),
        Some(layout) if layout.starts_with("com.apple.") => version_text(layout),
        Some(_) => "a layout installed by the user".to_string(),
    }
}

/// [`version_text`] of a value that may be missing.
fn optional_text(text: Option<&str>) -> String {
    text.map_or_else(|| "unknown".to_string(), version_text)
}

/// Where a panic happened, without the user's folders: a path of this repository
/// from `crates/`, a dependency from its `<name>-<version>` folder, the standard
/// library as rustc wrote it, anything else as its file name only.
fn code_location(location: &str) -> String {
    let mut path = location.trim().replace('\\', "/");
    let bytes = path.as_bytes();
    let windows_drive = bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let absolute = path.starts_with('/') || windows_drive;
    if !absolute {
        // Relative to the workspace cargo built from: `../core/src/x.rs` is `core/...`.
        while let Some(rest) = path.strip_prefix("../").or_else(|| path.strip_prefix("./")) {
            path = rest.to_string();
        }
    }
    let kept = if let Some(index) = path.rfind("/crates/") {
        path[index + 1..].to_string()
    } else if !absolute {
        path
    } else if let Some(index) = path.find("/registry/src/") {
        // `.../registry/src/<index>/<crate>-<version>/src/...`.
        let rest = &path[index + "/registry/src/".len()..];
        rest.split_once('/')
            .map_or_else(|| rest.to_string(), |(_, after)| after.to_string())
    } else if path.starts_with("/rustc/") {
        path
    } else {
        path.rsplit('/').next().unwrap_or_default().to_string()
    };
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':');
    if kept.is_empty() || kept.len() > 200 || !kept.chars().all(allowed) || kept.contains("..") {
        return "unknown".to_string();
    }
    kept
}

/// The largest system file read (64 KiB).
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// A small text file, or `None`.
fn read_small(path: impl AsRef<Path>) -> Option<String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(MAX_FILE_BYTES).read_to_string(&mut text).ok()?;
    Some(text)
}

/// The string value of `key` in an XML property list (`<key>K</key><string>V</string>`);
/// `None` for a binary one or a missing key.
fn plist_string(text: &str, key: &str) -> Option<String> {
    let marker = format!("<key>{key}</key>");
    let after = &text[text.find(&marker)? + marker.len()..];
    let after = after.trim_start().strip_prefix("<string>")?;
    let value = &after[..after.find("</string>")?];
    Some(value.trim().to_string())
}

/// `ID VERSION_ID` of `os-release` (`debian 12`): `ID` is lower-case letters, digits,
/// `.`, `_` and `-` by the specification, where `NAME` may hold `/` or `!` (`Debian
/// GNU/Linux`, `Pop!_OS`).
fn os_release(text: &str) -> Option<String> {
    let value = |name: &str| {
        text.lines().find_map(|line| {
            let value = line.strip_prefix(name)?.strip_prefix('=')?;
            let value = value.trim().trim_matches(['"', '\'']).to_string();
            (!value.is_empty()).then_some(value)
        })
    };
    match (value("ID"), value("VERSION_ID")) {
        (Some(id), Some(version)) => Some(format!("{id} {version}")),
        (Some(id), None) => Some(id),
        (None, _) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{KindCount, RecentError, ScopeState};
    use kd_api::Code;
    use kd_api::connection::{ConnectionFailure, ConnectionStatus};

    /// 2026-11-15T08:30:00Z.
    const AT: UnixMillis = 1_794_731_400_000;

    fn key() -> InstallKey {
        InstallKey::from_bytes([3; 32])
    }

    fn platform() -> Platform {
        Platform {
            os: "macOS 27.2.1 (aarch64)".to_string(),
            webkit: Some("22625.2.8.11.9".to_string()),
        }
    }

    fn env() -> ReportEnv {
        ReportEnv {
            ui: "Dioxus 0.7.10".to_string(),
            locale: Some("fr_FR".to_string()),
            keyboard: Some("com.apple.keylayout.French".to_string()),
            restarts: 1,
        }
    }

    fn status() -> HostStatus {
        HostStatus {
            phase: HostPhase::Live,
            connection: ConnectionStatus {
                context: Some("prod-eu".to_string()),
                state: ConnectionState::Connected,
                identity: IdentityStatus::Confirmed {
                    user: "alice@example.com".to_string(),
                    groups: vec!["team-payments".to_string()],
                },
                server_version: Some("v1.31.2-eks-a737599".to_string()),
                eso_api: Some(EsoApiState::Served {
                    version: "v1".to_string(),
                }),
                eso_release: Some(EsoRelease::Versions {
                    versions: vec!["v0.16.2".to_string()],
                }),
                limits: vec![AccessLimit {
                    kind: Kind::Secret,
                    reason: AccessLimitReason::NamespaceCap {
                        tracked: 50,
                        total: 83,
                        untracked: vec!["payments-blue".to_string()],
                    },
                }],
                ..ConnectionStatus::default()
            },
            objects: vec![
                KindCount {
                    kind: Kind::Pod,
                    objects: 50_000,
                    undecoded: 0,
                },
                KindCount {
                    kind: Kind::ExternalSecret,
                    objects: 503,
                    undecoded: 2,
                },
            ],
            scopes: vec![
                ScopeState {
                    kind: Kind::Secret,
                    namespace: Some("payments".to_string()),
                    freshness: Freshness::Live,
                },
                ScopeState {
                    kind: Kind::Secret,
                    namespace: Some("billing".to_string()),
                    freshness: Freshness::PossiblyStale { last_proof: AT },
                },
                ScopeState {
                    kind: Kind::Pod,
                    namespace: None,
                    freshness: Freshness::Live,
                },
            ],
            errors: vec![RecentError {
                at: AT,
                code: Code::WatchEsoAbsent,
                kind: Some(Kind::ExternalSecret),
                namespace: Some("payments".to_string()),
            }],
            ..HostStatus::default()
        }
    }

    fn report(status: &HostStatus, auth: Option<&AuthKind>, panic: Option<&PanicFacts>) -> String {
        let key = key();
        render(&Input {
            now: AT,
            host: "live",
            platform: &platform(),
            env: &env(),
            status,
            context: status.connection.context.as_deref(),
            auth,
            key: Some(&key),
            stable: true,
            panic,
        })
    }

    #[test]
    fn the_report_holds_the_facts_and_no_name() {
        let auth = AuthKind::Exec {
            plugin: "aws".to_string(),
        };
        let panic = PanicFacts {
            file: "panic-20261115T083000Z.txt".to_string(),
            location: Some("crates/core/src/engine/mod.rs:120:9".to_string()),
        };
        let text = report(&status(), Some(&auth), Some(&panic));
        let pseudonym = report_pseudonym(&key(), "context", "prod-eu");
        for expected in [
            "Kubetaro diagnostic report\nformat: 1\n",
            "generated: 2026-11-15T08:30:00Z\n",
            "os: macOS 27.2.1 (aarch64)\n",
            "ui: Dioxus 0.7.10, WebKit 22625.2.8.11.9\n",
            "locale: fr_FR\n",
            "keyboard: com.apple.keylayout.French\n",
            &format!("context: ctx-{pseudonym}\n"),
            "state: connected\n",
            "identity: confirmed\n",
            "auth: exec, plugin aws\n",
            "server version: v1.31.2-eks-a737599\n",
            "external secrets api: external-secrets.io/v1 served\n",
            "external secrets release: v0.16.2\n",
            "restarts after a crash: 1\n",
            "pods: 50000\n",
            "externalsecrets: 503 (2 undecoded)\n",
            "[watches]\npods: live 1\nsecrets: live 1, possibly stale 1\n",
            "secrets: namespace cap, 50 of 83 namespaces\n",
            "2026-11-15T08:30:00Z watch.eso_absent externalsecrets\n",
            "panic-20261115T083000Z.txt at crates/core/src/engine/mod.rs:120:9\n",
        ] {
            assert!(text.contains(expected), "{expected:?} missing from\n{text}");
        }
        let schema = format!("cache schema: {}\n", kd_core::store::SCHEMA_VERSION);
        assert!(text.contains(&schema), "{schema:?} missing from\n{text}");
        for name in [
            "prod-eu",
            "alice",
            "example.com",
            "team-payments",
            "payments",
            "billing",
        ] {
            assert!(!text.contains(name), "{name} in\n{text}");
        }
    }

    #[test]
    fn unknown_plugins_and_methods_are_pseudonyms() {
        let status = status();
        let script = AuthKind::Exec {
            plugin: "/Users/alice/bin/alice-login.sh".to_string(),
        };
        let text = report(&status, Some(&script), None);
        let pseudonym = report_pseudonym(&key(), "plugin", "/Users/alice/bin/alice-login.sh");
        assert!(
            text.contains(&format!("auth: exec, plugin plugin-{pseudonym}\n")),
            "{text}"
        );
        assert!(!text.contains("alice"), "{text}");
        let known = AuthKind::Exec {
            plugin: "/opt/homebrew/bin/gke-gcloud-auth-plugin".to_string(),
        };
        assert!(report(&status, Some(&known), None).contains("plugin gke-gcloud-auth-plugin\n"));
        let custom = AuthKind::Unsupported {
            name: "acme-sso".to_string(),
        };
        let text = report(&status, Some(&custom), None);
        assert!(text.contains("auth: unsupported method-"), "{text}");
        assert!(!text.contains("acme"), "{text}");
    }

    #[test]
    fn cluster_texts_are_kept_only_when_they_look_like_versions() {
        let mut status = status();
        status.connection.server_version = Some("v1.30 <script>prod-eu</script>".to_string());
        status.connection.eso_api = Some(EsoApiState::Unsupported {
            version: "v9\nsecret: hunter2".to_string(),
        });
        status.connection.eso_release = Some(EsoRelease::Versions {
            versions: vec!["v1 <img src=x>".to_string()],
        });
        status.connection.state = ConnectionState::Failed {
            failure: ConnectionFailure {
                code: Code::WatchUnreachable,
                params: [("server".to_string(), "https://10.0.0.1".to_string())].into(),
                relogin_command: Some("aws sso login --profile prod".to_string()),
                login_in_terminal: true,
                install_hint: None,
                stderr_tail: vec!["witness-plugin-stderr".to_string()],
            },
        };
        let text = report(&status, None, None);
        assert!(text.contains("server version: (unreadable)\n"), "{text}");
        assert!(text.contains("external secrets api: external-secrets.io/(unreadable) only"));
        assert!(text.contains("state: failed watch.unreachable\n"), "{text}");
        assert!(
            text.contains("external secrets release: (unreadable)\n"),
            "{text}"
        );
        for leaked in [
            "script", "hunter2", "10.0.0.1", "profile", "witness", "prod-eu",
        ] {
            assert!(!text.contains(leaked), "{leaked} in\n{text}");
        }
    }

    /// As the foot says it: the session goes on, and nothing reaches the cluster.
    #[test]
    fn a_connection_that_reaches_nothing_is_not_connected() {
        let mut status = status();
        status.connection.unreachable = true;
        let text = report(&status, None, None);
        assert!(text.contains("state: offline\n"), "{text}");
    }

    #[test]
    fn an_empty_host_says_none() {
        let key = key();
        let text = render(&Input {
            now: AT,
            host: "live",
            platform: &platform(),
            env: &ReportEnv::default(),
            status: &HostStatus::default(),
            context: None,
            auth: None,
            key: Some(&key),
            stable: false,
            panic: None,
        });
        for expected in [
            "pseudonyms: for this report only\n",
            "context: none\n",
            "state: offline\n",
            "locale: unknown\n",
            "external secrets api: not read yet\n",
            "external secrets release: not read yet\n",
            "[objects]\nnone\n",
            "[watches]\nnone\n",
            "[access limits]\nnone\n",
            "[last panic]\nnone\n",
        ] {
            assert!(text.contains(expected), "{expected:?} missing from\n{text}");
        }
    }

    #[test]
    fn panic_locations_lose_the_user_folders() {
        for (location, expected) in [
            (
                "crates/core/src/engine/mod.rs:120:9",
                "crates/core/src/engine/mod.rs:120:9",
            ),
            (
                "/Users/alice/Project/kubetaro/crates/core/src/x.rs:3:1",
                "crates/core/src/x.rs:3:1",
            ),
            (
                "/Users/alice/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tokio-1.54.1/src/runtime/park.rs:10:5",
                "tokio-1.54.1/src/runtime/park.rs:10:5",
            ),
            (
                "/rustc/90b35a6239c3d8bdabc530a6a0816f7ff89a0aaf/library/core/src/option.rs:2:3",
                "/rustc/90b35a6239c3d8bdabc530a6a0816f7ff89a0aaf/library/core/src/option.rs:2:3",
            ),
            ("/home/alice/work/main.rs:1:1", "main.rs:1:1"),
            ("src/main.rs:4:2", "src/main.rs:4:2"),
            ("../core/src/x.rs:1:1", "core/src/x.rs:1:1"),
            ("src/../../x.rs:1:1", "unknown"),
            ("C:\\Users\\alice\\src\\main.rs:1:1", "main.rs:1:1"),
        ] {
            assert_eq!(code_location(location), expected, "{location}");
        }
    }

    #[test]
    fn only_apple_keyboard_layouts_are_named() {
        assert_eq!(
            keyboard_text(Some("com.apple.keylayout.French")),
            "com.apple.keylayout.French"
        );
        assert_eq!(
            keyboard_text(Some("org.sil.ukelele.keyboardlayout.alice-azerty")),
            "a layout installed by the user"
        );
        assert_eq!(keyboard_text(None), "unknown");
    }

    #[test]
    fn the_offline_window_reports_the_panic_with_the_installation_key() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = crate::settings::AppDirs {
            config: dir.path().join("config"),
            data: dir.path().join("data"),
            cache: dir.path().join("cache"),
            logs: dir.path().join("logs"),
        };
        let config =
            crate::live::LiveConfig::new(dirs.clone(), crate::live::PluginEnv::Fixed(Vec::new()));
        let status = status();
        // No key file yet: pseudonyms for this report only, and no key file created.
        let report = offline(&config, &status, &[], &env());
        assert!(report.contains("host: live, offline\n"), "{report}");
        assert!(
            report.contains("pseudonyms: for this report only\n"),
            "{report}"
        );
        assert!(report.contains("[last panic]\nnone\n"), "{report}");
        assert!(!dirs.install_key_file().exists());

        std::fs::create_dir_all(&dirs.data).unwrap();
        let key = InstallKey::load_or_create(&dirs.install_key_file()).unwrap();
        crate::panic::write_panic_report(
            &dirs.logs,
            AT,
            "Kubetaro 0.0.1 panic report\nlocation: crates/core/src/engine/mod.rs:120:9\n",
        )
        .unwrap();
        let report = offline(&config, &status, &[], &env());
        assert!(
            report.contains("pseudonyms: stable for this installation\n"),
            "{report}"
        );
        let pseudonym = report_pseudonym(&key, "context", "prod-eu");
        assert!(
            report.contains(&format!("context: ctx-{pseudonym}\n")),
            "{report}"
        );
        assert!(
            report.contains("panic-20261115T083000Z.txt at crates/core/src/engine/mod.rs:120:9\n"),
            "{report}"
        );
    }

    #[test]
    fn the_last_panic_report_is_found() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(last_panic(dir.path()), None);
        crate::panic::write_panic_report(
            dir.path(),
            AT,
            "Kubetaro 0.0.1 panic report\nlocation: /Users/alice/k/crates/core/src/a.rs:1:2\nmessage: prod-eu\n",
        )
        .unwrap();
        let panic = last_panic(dir.path()).unwrap();
        assert_eq!(panic.file, "panic-20261115T083000Z.txt");
        assert_eq!(panic.location.as_deref(), Some("crates/core/src/a.rs:1:2"));
    }

    #[test]
    fn system_files_are_read_without_a_parser() {
        let plist = "<?xml version=\"1.0\"?>\n<plist><dict>\n\t<key>ProductName</key>\n\t<string>macOS</string>\n\t<key>ProductVersion</key>\n\t<string>27.2.1</string>\n</dict></plist>";
        assert_eq!(
            plist_string(plist, "ProductVersion").as_deref(),
            Some("27.2.1")
        );
        assert_eq!(plist_string(plist, "Missing"), None);
        assert_eq!(plist_string("bplist00\u{1}", "ProductVersion"), None);
        let release = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";
        assert_eq!(os_release(release).as_deref(), Some("ubuntu 24.04"));
        let debian = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"12\"\nID=debian\n";
        assert_eq!(os_release(debian).as_deref(), Some("debian 12"));
        assert_eq!(version_text("debian 12"), "debian 12");
        let arch = "NAME=\"Arch Linux\"\nID=arch\nBUILD_ID=rolling\n";
        assert_eq!(os_release(arch).as_deref(), Some("arch"));
        let platform = Platform::read();
        assert!(!platform.os.is_empty());
    }

    #[test]
    fn version_texts_refuse_anything_but_version_characters() {
        assert_eq!(version_text("v1.31.2-eks-a737599"), "v1.31.2-eks-a737599");
        assert_eq!(version_text("Dioxus 0.7.10"), "Dioxus 0.7.10");
        assert_eq!(version_text("a/b"), "(unreadable)");
        assert_eq!(version_text(""), "(unreadable)");
        assert_eq!(version_text(&"1".repeat(65)), "(unreadable)");
        assert_eq!(version_text("x\u{202e}y"), "(unreadable)");
    }
}
