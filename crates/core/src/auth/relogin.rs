//! The command to run again when the credentials of a plugin expired:
//! `aws sso login --profile $AWS_PROFILE`, `gcloud auth login`, `az login`, otherwise
//! the plugin name.
//!
//! The first three are the login commands the app knows ([`LoginCommand`]): only those
//! may be opened in a terminal ("Lancer dans un terminal"). The plugin name of an
//! unknown plugin is shown and copied only.

use std::fmt;

use crate::live::{ExecSpec, ResolvedEnv};

/// A login command of a CLI the app knows. Every word is a plain name (letters, digits,
/// `.`, `_`, `-`), so its line reads the same in a terminal as on screen, and its words
/// need no quoting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginCommand {
    /// `aws sso login`, with `--profile <name>` when the profile is a plain name.
    AwsSso {
        /// The AWS profile, from the plugin `env` or the resolved environment.
        profile: Option<String>,
    },
    /// `gcloud auth login` (`gcloud`, `gke-gcloud-auth-plugin`).
    GcloudAuth,
    /// `az login` (`az`, `kubelogin`).
    AzLogin,
}

impl LoginCommand {
    /// The words of the command, the program first (`aws`, `sso`, `login`, …).
    pub fn words(&self) -> Vec<String> {
        let words: &[&str] = match self {
            LoginCommand::AwsSso { .. } => &["aws", "sso", "login"],
            LoginCommand::GcloudAuth => &["gcloud", "auth", "login"],
            LoginCommand::AzLogin => &["az", "login"],
        };
        let mut words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
        if let LoginCommand::AwsSso {
            profile: Some(profile),
        } = self
        {
            words.push("--profile".to_string());
            words.push(profile.clone());
        }
        words
    }

    /// The command line shown and copied: the words joined by spaces.
    pub fn line(&self) -> String {
        self.words().join(" ")
    }
}

impl fmt::Display for LoginCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.line())
    }
}

/// The login command of the plugin of `spec`, when the app knows it: `aws` (and
/// `aws-*`), `gcloud` and `gke-gcloud-auth-plugin`, `az` and `kubelogin`. `None` for
/// any other plugin.
///
/// The AWS profile comes from the plugin `env`, then from the resolved environment; it
/// is a profile name, not a secret, and is left out when it holds unusual characters
/// or starts with `-` (the command is then `aws sso login`). Plugin arguments are never
/// read (they may hold secrets).
pub fn login_command(spec: &ExecSpec, env: &ResolvedEnv) -> Option<LoginCommand> {
    let plugin = spec.plugin_name();
    match plugin.as_str() {
        name if name == "aws" || name.starts_with("aws-") => {
            let profile = spec
                .env
                .iter()
                // Of two values the process gets the last one.
                .rev()
                .find(|variable| variable.name == "AWS_PROFILE")
                .map(|variable| secrecy::ExposeSecret::expose_secret(&variable.value))
                .or_else(|| env.expose("AWS_PROFILE"))
                .filter(|profile| is_plain_name(profile))
                .map(str::to_string);
            Some(LoginCommand::AwsSso { profile })
        }
        "gcloud" | "gke-gcloud-auth-plugin" => Some(LoginCommand::GcloudAuth),
        "az" | "kubelogin" => Some(LoginCommand::AzLogin),
        _ => None,
    }
}

/// The login command to show for `auth.credentials_expired` with the plugin of `spec`:
/// the line of [`login_command`], else the plugin name.
pub fn relogin_command(spec: &ExecSpec, env: &ResolvedEnv) -> String {
    login_command(spec, env).map_or_else(|| spec.plugin_name(), |command| command.line())
}

/// Letters, digits, `.`, `_` and `-` only, not starting with `-` (the command runs in
/// a terminal: a profile is never read as an option).
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;
    use crate::live::{ExecEnvVar, ExecInteractiveMode};

    fn spec(command: &str, env: Vec<ExecEnvVar>) -> ExecSpec {
        ExecSpec {
            api_version: "client.authentication.k8s.io/v1".to_string(),
            command: command.to_string(),
            args: vec![SecretString::from("--profile=witness")],
            env,
            interactive_mode: ExecInteractiveMode::Never,
            provide_cluster_info: false,
            install_hint: None,
        }
    }

    fn profile_env(value: &str) -> Vec<ExecEnvVar> {
        vec![ExecEnvVar {
            name: "AWS_PROFILE".to_string(),
            value: SecretString::from(value),
        }]
    }

    #[test]
    fn each_plugin_has_its_login_command() {
        let env = ResolvedEnv::from_pairs([("AWS_PROFILE".to_string(), "shell-dev".to_string())]);
        assert_eq!(
            relogin_command(&spec("/usr/local/bin/aws", profile_env("prod")), &env),
            "aws sso login --profile prod"
        );
        assert_eq!(
            relogin_command(&spec("aws", Vec::new()), &env),
            "aws sso login --profile shell-dev"
        );
        assert_eq!(
            relogin_command(&spec("aws", Vec::new()), &ResolvedEnv::empty()),
            "aws sso login"
        );
        let odd = ResolvedEnv::from_pairs([("AWS_PROFILE".to_string(), "x; rm".to_string())]);
        assert_eq!(
            relogin_command(&spec("aws", Vec::new()), &odd),
            "aws sso login"
        );
        assert_eq!(
            relogin_command(&spec("gke-gcloud-auth-plugin", Vec::new()), &env),
            "gcloud auth login"
        );
        assert_eq!(
            relogin_command(&spec("kubelogin", Vec::new()), &env),
            "az login"
        );
        assert_eq!(relogin_command(&spec("/opt/tsh", Vec::new()), &env), "tsh");
    }

    /// A variable written twice in the kubeconfig: the plugin gets the last one.
    #[test]
    fn the_last_profile_of_the_plugin_env_is_the_one_to_log_in_with() {
        let twice = [profile_env("dev"), profile_env("prod")].concat();
        assert_eq!(
            relogin_command(&spec("aws", twice), &ResolvedEnv::empty()),
            "aws sso login --profile prod"
        );
    }

    /// Only aws, gcloud and az have a login command the app may open in a terminal; the
    /// plugin name of any other plugin is text to copy only.
    #[test]
    fn only_the_three_known_clis_have_a_login_command() {
        let env = ResolvedEnv::empty();
        let known = [
            ("aws", "aws sso login"),
            ("/usr/local/bin/aws", "aws sso login"),
            ("aws-iam-authenticator", "aws sso login"),
            ("gcloud", "gcloud auth login"),
            ("gke-gcloud-auth-plugin", "gcloud auth login"),
            ("az", "az login"),
            ("/opt/homebrew/bin/kubelogin", "az login"),
        ];
        for (plugin, line) in known {
            let command = login_command(&spec(plugin, Vec::new()), &env);
            assert_eq!(command.map(|command| command.line()).as_deref(), Some(line));
        }
        for plugin in [
            "tsh",
            "/opt/tsh",
            "kd-fake-plugin",
            "awscli",
            "gcloud-x",
            "",
        ] {
            assert_eq!(
                login_command(&spec(plugin, Vec::new()), &env),
                None,
                "{plugin}"
            );
        }
        assert_eq!(
            login_command(&spec("gcloud", Vec::new()), &env).map(|command| command.words()),
            Some(vec![
                "gcloud".to_string(),
                "auth".to_string(),
                "login".to_string()
            ])
        );
    }

    /// A profile that could be read as shell syntax or as an option, or that spans
    /// lines, is left out: the command is `aws sso login` with no profile, from the
    /// plugin `env` as from the resolved environment. The plugin arguments are never
    /// read.
    #[test]
    fn a_hostile_profile_falls_back_to_no_profile() {
        let hostile = [
            "dev; rm -rf ~",
            "$(x)",
            "`x`",
            "dev prod",
            "dev\nprod",
            "dev'prod",
            "dev\"prod",
            "--profile",
            "",
        ];
        for profile in hostile {
            let from_exec =
                login_command(&spec("aws", profile_env(profile)), &ResolvedEnv::empty());
            assert_eq!(
                from_exec,
                Some(LoginCommand::AwsSso { profile: None }),
                "{profile:?}"
            );
            let shell = ResolvedEnv::from_pairs([("AWS_PROFILE".to_string(), profile.to_string())]);
            let from_shell = login_command(&spec("aws", Vec::new()), &shell);
            assert_eq!(
                from_shell.map(|command| command.line()).as_deref(),
                Some("aws sso login"),
                "{profile:?}"
            );
        }
        // A plain name is kept, and every word stays a plain name.
        let command = login_command(
            &spec("aws", profile_env("prod-eu_1.a")),
            &ResolvedEnv::empty(),
        )
        .expect("a login command");
        assert_eq!(command.line(), "aws sso login --profile prod-eu_1.a");
        assert!(
            command
                .words()
                .iter()
                .all(|word| is_plain_name(word.trim_start_matches('-')))
        );
        assert!(
            !command.line().contains("witness"),
            "plugin arguments are never read"
        );
    }
}
