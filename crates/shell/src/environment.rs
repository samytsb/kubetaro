//! The environment of a context: a label (PROD, STAGING, DEV, LOCAL) guessed from the
//! context name and the server host, or set by hand in the context picker (stored per
//! context name in `preferences.toml`, see [`crate::settings`]).
//!
//! # Labels only
//!
//! The author's rule stays: **every context is production**. No protection,
//! confirmation, read-only rule or default depends on the environment: the three
//! protected actions ask for a typed name on every context (the object's name for a
//! delete, the cluster's short name for exec and reveal), and the environment never
//! reaches the hosts, a request, the store or a log. It is never read from the cluster
//! either: the guess only looks at the context name and the server host of the
//! kubeconfig.
//!
//! # The guess ([`guess_env`])
//!
//! The context name is split into tokens on every character that is not a letter or a
//! digit (`-`, `_`, `.`, `:`, `/`, `@`, ...), and each token is compared in lower case,
//! whole: a substring never matches (`products-api` is [`Env::Unknown`]). A keyword
//! followed by digits counts as the keyword (`prod2`, `stg01`, `qa3`).
//!
//! | Environment | Tokens of the name | Or |
//! |---|---|---|
//! | [`Env::Prod`] | `prod`, `prd`, `production` | |
//! | [`Env::Staging`] | `stg`, `stage`, `staging`, `preprod`, `uat` | |
//! | [`Env::Dev`] | `dev`, `development`, `test`, `qa`, `sandbox` | |
//! | [`Env::Local`] | | the name starts with `kind-` or `k3d-`, or is or starts with `minikube`, `docker-desktop`, `rancher-desktop`, `orbstack`, `colima`; or the server host is `127.0.0.1`, `localhost`, `::1` or `host.docker.internal` |
//!
//! When several match, the first of Prod, Staging, Dev, Local wins (the safest label:
//! `kind-prod-mirror` is Prod). Nothing matches: [`Env::Unknown`] (no tag). EKS ARNs
//! (`arn:aws:eks:eu-west-1:123456789012:cluster/prod-eu`) and GKE names
//! (`gke_project_zone_prod`) are tokenised the same way.
//!
//! # Overrides
//!
//! An override set in the picker replaces the guess for one context name
//! ([`EnvOverrides`], [`resolve_env`]); "No environment" is the override
//! [`Env::Unknown`] (`"none"` in the file), and removing the override goes back to the
//! guess.

use std::collections::BTreeMap;

use crate::contexts::ContextEntry;

/// The environment label of a context. Labels only: nothing depends on it but the
/// tag and the dot the UI draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Env {
    /// Production (red dot, `PROD` tag).
    Prod,
    /// Staging, pre-production, UAT (amber dot, `STAGING` tag).
    Staging,
    /// Development, test, QA, sandbox (grey dot, `DEV` tag).
    Dev,
    /// A cluster on this machine: kind, k3d, minikube, Docker Desktop... (grey dot,
    /// `LOCAL` tag).
    Local,
    /// No environment: nothing guessed, or "No environment" set by hand (grey dot, no
    /// tag).
    #[default]
    Unknown,
}

impl Env {
    /// Every environment, in the order of the "Set environment" menu (after "Guess
    /// from the name"); [`Env::Unknown`] is "No environment".
    pub const ALL: [Env; 5] = [Env::Prod, Env::Staging, Env::Dev, Env::Local, Env::Unknown];

    /// The value written in `preferences.toml`: `prod`, `staging`, `dev`, `local`, or
    /// `none` for [`Env::Unknown`].
    pub fn as_str(self) -> &'static str {
        match self {
            Env::Prod => "prod",
            Env::Staging => "staging",
            Env::Dev => "dev",
            Env::Local => "local",
            Env::Unknown => "none",
        }
    }

    /// The environment of a value of `preferences.toml` ([`Env::as_str`]); `None` for
    /// any other text (exact, lower case).
    pub fn from_preference(value: &str) -> Option<Env> {
        Env::ALL.into_iter().find(|env| env.as_str() == value)
    }

    /// Whether the environment has a tag (every one but [`Env::Unknown`]).
    pub fn has_tag(self) -> bool {
        self != Env::Unknown
    }
}

/// The environments set by hand, per context name (the `[environments]` table of
/// `preferences.toml`).
pub type EnvOverrides = BTreeMap<String, Env>;

/// Tokens of the name that give each environment, safest first.
const NAME_TOKENS: [(Env, &[&str]); 3] = [
    (Env::Prod, &["prod", "prd", "production"]),
    (Env::Staging, &["stg", "stage", "staging", "preprod", "uat"]),
    (Env::Dev, &["dev", "development", "test", "qa", "sandbox"]),
];

/// Prefixes of a local cluster's context name (`kind-`, `k3d-`).
const LOCAL_PREFIXES: [&str; 2] = ["kind-", "k3d-"];

/// Names of local cluster tools: a context name equal to one or starting with one is
/// local.
const LOCAL_TOOLS: [&str; 5] = [
    "minikube",
    "docker-desktop",
    "rancher-desktop",
    "orbstack",
    "colima",
];

/// Server hosts on this machine.
const LOCAL_HOSTS: [&str; 4] = ["127.0.0.1", "localhost", "::1", "host.docker.internal"];

/// Guesses the environment of the context `name` whose API server is `server` (a URL
/// such as `https://127.0.0.1:6443`, or `host:port` as in [`ContextEntry::server`]).
/// Reads nothing but the two texts (see the module rules).
pub fn guess_env(name: &str, server: &str) -> Env {
    let lower = name.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|character: char| !character.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();
    for (env, keywords) in NAME_TOKENS {
        if tokens.iter().any(|token| is_keyword(token, keywords)) {
            return env;
        }
    }
    let local_name = LOCAL_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        || LOCAL_TOOLS.iter().any(|tool| lower.starts_with(tool));
    let host = server_host(server).to_lowercase();
    if local_name || LOCAL_HOSTS.contains(&host.as_str()) {
        return Env::Local;
    }
    Env::Unknown
}

/// Whether `token` is one of `keywords`, or one of them followed by digits only.
fn is_keyword(token: &str, keywords: &[&str]) -> bool {
    let base = token.trim_end_matches(|character: char| character.is_ascii_digit());
    !base.is_empty() && keywords.contains(&base)
}

/// The host of a server URL or `host:port`: no scheme, path, user information or port;
/// an IPv6 address without its brackets.
fn server_host(server: &str) -> &str {
    let rest = server.split_once("://").map_or(server, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if let Some(bracketed) = authority.strip_prefix('[') {
        return bracketed.split(']').next().unwrap_or_default();
    }
    match authority.split_once(':') {
        // One colon: `host:port`. More: a bare IPv6 address such as `::1`.
        Some((host, port)) if !port.contains(':') => host,
        _ => authority,
    }
}

/// The environment of a context and whether it was guessed: the override of `name` if
/// there is one (`guessed` false), else [`guess_env`] (`guessed` true).
pub fn resolve_env(name: &str, server: &str, overrides: &EnvOverrides) -> (Env, bool) {
    match overrides.get(name) {
        Some(env) => (*env, false),
        None => (guess_env(name, server), true),
    }
}

/// Sets [`ContextEntry::env`] and [`ContextEntry::env_guessed`] of every entry from
/// `overrides` and the guess: call it again after an override changes, so that the
/// rows, the sidebar switcher and the palette follow at once. Memory only.
pub fn apply_environments(contexts: &mut [ContextEntry], overrides: &EnvOverrides) {
    for context in contexts {
        let (env, guessed) = resolve_env(&context.name, &context.server, overrides);
        context.env = env;
        context.env_guessed = guessed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn guess(name: &str) -> Env {
        guess_env(name, "api.example.internal:443")
    }

    #[test]
    fn the_name_tokens_give_the_environment() {
        let table: [(&str, Env); 24] = [
            ("prod", Env::Prod),
            ("prod-eu-west", Env::Prod),
            ("eu_prd_1", Env::Prod),
            ("payments.production", Env::Prod),
            ("prod2", Env::Prod),
            ("team@prod01", Env::Prod),
            ("stg-eu", Env::Staging),
            ("staging-eu", Env::Staging),
            ("eu:stage", Env::Staging),
            ("preprod", Env::Staging),
            ("checkout/uat", Env::Staging),
            ("stg2", Env::Staging),
            ("dev", Env::Dev),
            ("aks-shared-dev", Env::Dev),
            ("development", Env::Dev),
            ("ci_test", Env::Dev),
            ("qa", Env::Dev),
            ("qa3", Env::Dev),
            ("my-sandbox", Env::Dev),
            ("kind-kwok-bench", Env::Local),
            ("k3d-lab", Env::Local),
            ("minikube", Env::Local),
            ("docker-desktop", Env::Local),
            ("rancher-edge-03", Env::Unknown),
        ];
        for (name, expected) in table {
            assert_eq!(guess(name), expected, "{name}");
        }
        for name in ["minikube-2", "rancher-desktop", "orbstack", "colima-arm"] {
            assert_eq!(guess(name), Env::Local, "{name}");
        }
    }

    #[test]
    fn the_server_host_of_a_local_cluster_gives_local() {
        for server in [
            "127.0.0.1:6443",
            "https://127.0.0.1:41235",
            "localhost:8443",
            "https://LOCALHOST",
            "[::1]:6443",
            "https://[::1]:6443/prefix",
            "::1",
            "host.docker.internal:6443",
            "https://user@localhost:6443",
        ] {
            assert_eq!(guess_env("lab", server), Env::Local, "{server}");
        }
        for server in [
            "api.example.internal:443",
            "127.0.0.2:6443",
            "localhost.example.com:443",
            "kubernetes.docker.internal:6443",
            "",
        ] {
            assert_eq!(guess_env("lab", server), Env::Unknown, "{server}");
        }
    }

    #[test]
    fn substrings_and_look_alikes_never_match() {
        for name in [
            "products-api",
            "reproduction",
            "prodigy",
            "devops",
            "devil",
            "testing",
            "latest",
            "stagecoach",
            "qatar-east",
            "sandboxes",
            "kindly",
            "kind",
            "k3dlab",
            "my-minikube",
            "prod-",
            "",
            "2",
            "p-r-o-d",
        ] {
            let expected = match name {
                // `prod-` still holds the whole token `prod`.
                "prod-" => Env::Prod,
                _ => Env::Unknown,
            };
            assert_eq!(guess(name), expected, "{name}");
        }
    }

    #[test]
    fn arns_and_gke_names_are_tokenised_like_any_name() {
        assert_eq!(
            guess("arn:aws:eks:eu-west-1:123456789012:cluster/prod-eu"),
            Env::Prod
        );
        assert_eq!(
            guess("arn:aws:eks:eu-west-1:123456789012:cluster/payments"),
            Env::Unknown
        );
        assert_eq!(
            guess("arn:aws:eks:us-east-1:123456789012:cluster/stg"),
            Env::Staging
        );
        assert_eq!(guess("gke_proj_zone_prod"), Env::Prod);
        assert_eq!(guess("gke_acme-data_europe-west1_analytics"), Env::Unknown);
        assert_eq!(guess("gke_acme-dev_europe-west1_api"), Env::Dev);
    }

    #[test]
    fn case_does_not_matter() {
        assert_eq!(guess("PROD-eu"), Env::Prod);
        assert_eq!(guess("Staging_EU"), Env::Staging);
        assert_eq!(guess("Kind-Lab"), Env::Local);
        assert_eq!(guess("MINIKUBE"), Env::Local);
    }

    #[test]
    fn the_safest_environment_wins() {
        assert_eq!(guess("kind-prod-mirror"), Env::Prod);
        assert_eq!(guess("dev-to-prod"), Env::Prod);
        assert_eq!(guess("pre-prod"), Env::Prod);
        assert_eq!(guess("stg-dev"), Env::Staging);
        assert_eq!(guess("minikube-qa"), Env::Dev);
        assert_eq!(guess_env("test", "127.0.0.1:6443"), Env::Dev);
        assert_eq!(guess_env("prod-eu", "localhost:6443"), Env::Prod);
    }

    fn entry(name: &str, server: &str) -> ContextEntry {
        ContextEntry {
            name: name.to_string(),
            server: server.to_string(),
            auth: crate::AuthKind::Token,
            namespace: None,
            cached_at: None,
            current: false,
            kubeconfig_current: false,
            env: Env::Unknown,
            env_guessed: true,
            short_name: name.to_string(),
        }
    }

    #[test]
    fn an_override_wins_and_removing_it_returns_to_the_guess() {
        let mut contexts = vec![
            entry("staging-eu", "api.staging-eu.example.internal:443"),
            entry("lab", "10.0.0.1:6443"),
            entry("kind-kwok-bench", "127.0.0.1:6443"),
        ];
        let mut overrides = EnvOverrides::new();
        apply_environments(&mut contexts, &overrides);
        let envs = |contexts: &[ContextEntry]| -> Vec<(Env, bool)> {
            contexts
                .iter()
                .map(|context| (context.env, context.env_guessed))
                .collect()
        };
        assert_eq!(
            envs(&contexts),
            [
                (Env::Staging, true),
                (Env::Unknown, true),
                (Env::Local, true)
            ]
        );

        overrides.insert("staging-eu".to_string(), Env::Prod);
        overrides.insert("lab".to_string(), Env::Dev);
        overrides.insert("kind-kwok-bench".to_string(), Env::Unknown);
        overrides.insert("gone-context".to_string(), Env::Prod);
        apply_environments(&mut contexts, &overrides);
        assert_eq!(
            envs(&contexts),
            [(Env::Prod, false), (Env::Dev, false), (Env::Unknown, false)]
        );
        assert_eq!(
            resolve_env("staging-eu", "", &overrides),
            (Env::Prod, false)
        );

        overrides.remove("staging-eu");
        overrides.remove("kind-kwok-bench");
        apply_environments(&mut contexts, &overrides);
        assert_eq!(
            envs(&contexts),
            [(Env::Staging, true), (Env::Dev, false), (Env::Local, true)]
        );
    }

    #[test]
    fn preference_values_round_trip() {
        for env in Env::ALL {
            assert_eq!(Env::from_preference(env.as_str()), Some(env));
        }
        assert_eq!(Env::from_preference("none"), Some(Env::Unknown));
        for value in ["", "PROD", "Prod", "production", "unknown", " prod"] {
            assert_eq!(Env::from_preference(value), None, "{value:?}");
        }
        assert!(!Env::Unknown.has_tag());
        assert!(Env::Local.has_tag());
    }
}
