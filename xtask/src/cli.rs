//! Argument parsing (std only, no clap: xtask builds on a bare toolchain).

use crate::bundle::BundleOptions;
use crate::release::{ReleaseOptions, Version};

pub const USAGE: &str = "\
cargo xtask: workspace automation (std only, no dependencies).

USAGE:
    cargo xtask bundle [--install]
    cargo xtask release [--dry-run] [--version X.Y.Z]
    cargo xtask release-notes <vX.Y.Z>
    cargo xtask help

bundle builds kd-dioxus in release and writes target/bundle/Kubetaro.app, a
local unsigned app for this Mac that opens the context picker on the first launch,
then the current context of the kubeconfig; --install copies it to ~/Applications.
It is not a signed release build.

release cuts the next version from the Conventional Commits since the last vX.Y.Z
tag (breaking: major, or minor before 1.0; feat: minor; fix, perf: patch), writes it
into both workspaces and their lockfiles, adds its section to CHANGELOG.md, commits
`chore(release): vX.Y.Z` and tags vX.Y.Z on an up-to-date main. It pushes nothing:
`git push --atomic origin main vX.Y.Z` publishes the GitHub release. --dry-run prints the version and the section only;
--version sets the version.

release-notes prints the CHANGELOG.md section of a tag, the notes of its GitHub
release.
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Bundle(BundleOptions),
    Release(ReleaseOptions),
    ReleaseNotes(String),
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let mut it = args.iter().map(String::as_str);
    match it.next() {
        None => Err("missing command".to_string()),
        Some("help" | "-h" | "--help") => Ok(Command::Help),
        Some("bundle") => parse_bundle(it),
        Some("release") => parse_release(it),
        Some("release-notes") => match (it.next(), it.next()) {
            (Some("-h" | "--help"), _) => Ok(Command::Help),
            (Some(tag), None) if !tag.starts_with('-') => {
                Ok(Command::ReleaseNotes(tag.to_string()))
            }
            _ => Err("release-notes takes one tag, such as v0.1.0".to_string()),
        },
        Some(other) => Err(format!("unknown command `{other}`")),
    }
}

fn parse_bundle<'a>(it: impl Iterator<Item = &'a str>) -> Result<Command, String> {
    let mut install = false;
    for arg in it {
        match arg {
            "-h" | "--help" => return Ok(Command::Help),
            "--install" => install = true,
            _ => return Err(format!("unknown option `{arg}`")),
        }
    }
    Ok(Command::Bundle(BundleOptions { install }))
}

fn parse_release<'a>(mut it: impl Iterator<Item = &'a str>) -> Result<Command, String> {
    let mut options = ReleaseOptions {
        dry_run: false,
        version: None,
    };
    while let Some(arg) = it.next() {
        match arg {
            "-h" | "--help" => return Ok(Command::Help),
            "--dry-run" => options.dry_run = true,
            "--version" => {
                let value = it.next().ok_or("--version needs a value, such as 0.2.0")?;
                let version = Version::parse(value.strip_prefix('v').unwrap_or(value))
                    .ok_or_else(|| format!("`{value}` is not an X.Y.Z version"))?;
                options.version = Some(version);
            }
            _ => return Err(format!("unknown option `{arg}`")),
        }
    }
    Ok(Command::Release(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["deploy"])).is_err());
        assert!(parse(&args(&["doctor"])).is_err());
    }

    #[test]
    fn help_everywhere() {
        assert_eq!(parse(&args(&["help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["bundle", "-h"])), Ok(Command::Help));
    }

    #[test]
    fn bundle_takes_install_only() {
        assert_eq!(
            parse(&args(&["bundle"])),
            Ok(Command::Bundle(BundleOptions { install: false }))
        );
        assert_eq!(
            parse(&args(&["bundle", "--install"])),
            Ok(Command::Bundle(BundleOptions { install: true }))
        );
        assert!(parse(&args(&["bundle", "--sign"])).is_err());
    }

    #[test]
    fn release_takes_dry_run_and_a_version() {
        let release = |dry_run, version: Option<&str>| {
            Ok(Command::Release(ReleaseOptions {
                dry_run,
                version: version.and_then(Version::parse),
            }))
        };
        assert_eq!(parse(&args(&["release"])), release(false, None));
        assert_eq!(parse(&args(&["release", "--dry-run"])), release(true, None));
        assert_eq!(
            parse(&args(&["release", "--version", "v0.2.0", "--dry-run"])),
            release(true, Some("0.2.0"))
        );
        assert!(parse(&args(&["release", "--version"])).is_err());
        assert!(parse(&args(&["release", "--version", "0.2"])).is_err());
        assert!(parse(&args(&["release", "--push"])).is_err());
    }

    #[test]
    fn release_notes_take_one_tag() {
        assert_eq!(
            parse(&args(&["release-notes", "v0.1.0"])),
            Ok(Command::ReleaseNotes("v0.1.0".to_string()))
        );
        assert!(parse(&args(&["release-notes"])).is_err());
        assert!(parse(&args(&["release-notes", "v0.1.0", "v0.2.0"])).is_err());
    }
}
