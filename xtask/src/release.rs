//! `cargo xtask release [--dry-run] [--version X.Y.Z]` and `cargo xtask release-notes <tag>`.
//!
//! `release` cuts a version from the commits since the last `vX.Y.Z` tag, which follow
//! Conventional Commits (see CONTRIBUTING.md):
//!
//! - the next version follows Semantic Versioning: a breaking change (`type!:` or a
//!   `BREAKING CHANGE:` footer) raises the major version, or the minor version before
//!   1.0; `feat` raises the minor version; `fix` and `perf` the patch version. Other
//!   types alone release nothing, unless `--version` names the version;
//! - it writes the version into the root `Cargo.toml` (`[workspace.package]`), the app's
//!   `crates/ui-dioxus/Cargo.toml` and the entries of the local packages in both
//!   `Cargo.lock` files, checks both lockfiles with `cargo metadata --locked --offline`,
//!   and adds the version's section at the top of `CHANGELOG.md`. It refuses to run
//!   off `main`, with uncommitted changes, or when `origin/main` has commits it lacks;
//! - it commits these five files as `chore(release): vX.Y.Z` and creates the annotated
//!   tag `vX.Y.Z`. It pushes nothing: `git push --atomic origin main vX.Y.Z` runs the
//!   release workflow (`.github/workflows/release.yml`), which publishes the GitHub
//!   release.
//!
//! `release-notes <tag>` prints the body of that version's section of `CHANGELOG.md`, the
//! notes of the GitHub release. It fails if the tag does not match the workspace version.

use std::fmt;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

/// Options of `cargo xtask release`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseOptions {
    /// Print the next version and its changelog section, and change nothing.
    pub dry_run: bool,
    /// The version to release, instead of the one the commits give.
    pub version: Option<Version>,
}

/// A release version, `MAJOR.MINOR.PATCH` (no pre-release or build part).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// Parses `X.Y.Z` (decimal numbers without leading zeros).
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut number = || {
            let part = parts.next()?;
            let valid = !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'));
            if valid { part.parse().ok() } else { None }
        };
        let version = Self {
            major: number()?,
            minor: number()?,
            patch: number()?,
        };
        if parts.next().is_some() {
            None
        } else {
            Some(version)
        }
    }

    /// Parses a tag, `vX.Y.Z`.
    pub fn parse_tag(tag: &str) -> Option<Self> {
        tag.strip_prefix('v').and_then(Self::parse)
    }

    /// The version after this one for `bump` (itself for [`Bump::None`]). Before 1.0 a
    /// breaking change raises the minor version.
    pub fn bumped(self, bump: Bump) -> Self {
        let Self {
            major,
            minor,
            patch,
        } = self;
        match bump {
            Bump::None => self,
            Bump::Patch => Self {
                major,
                minor,
                patch: patch + 1,
            },
            Bump::Minor => Self {
                major,
                minor: minor + 1,
                patch: 0,
            },
            Bump::Major if major == 0 => Self {
                major,
                minor: minor + 1,
                patch: 0,
            },
            Bump::Major => Self {
                major: major + 1,
                minor: 0,
                patch: 0,
            },
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// How far a set of commits moves the version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bump {
    None,
    Patch,
    Minor,
    Major,
}

/// A commit since the last tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    pub body: String,
}

/// A Conventional Commits subject: `type(scope)!: summary`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conventional {
    pub kind: String,
    pub scope: Option<String>,
    pub breaking: bool,
    pub summary: String,
}

/// The types of CONTRIBUTING.md; a subject with another type is not conventional.
const TYPES: [&str; 11] = [
    "feat", "fix", "perf", "refactor", "docs", "test", "build", "ci", "chore", "style", "revert",
];

/// Parses a commit as Conventional Commits, or `None` when its subject is not one.
pub fn parse_conventional(subject: &str, body: &str) -> Option<Conventional> {
    let (head, summary) = subject.split_once(": ")?;
    let (head, bang) = match head.strip_suffix('!') {
        Some(head) => (head, true),
        None => (head, false),
    };
    let (kind, scope) = match head.split_once('(') {
        Some((kind, rest)) => {
            let scope = rest.strip_suffix(')')?;
            let valid = !scope.is_empty()
                && scope
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_/.".contains(&b));
            if !valid {
                return None;
            }
            (kind, Some(scope.to_string()))
        }
        None => (head, None),
    };
    let summary = summary.trim();
    if !TYPES.contains(&kind) || summary.is_empty() {
        return None;
    }
    let footer = body
        .lines()
        .any(|line| line.starts_with("BREAKING CHANGE:") || line.starts_with("BREAKING-CHANGE:"));
    Some(Conventional {
        kind: kind.to_string(),
        scope,
        breaking: bang || footer,
        summary: summary.to_string(),
    })
}

/// The bump of one commit.
fn bump_of(commit: &Conventional) -> Bump {
    match commit.kind.as_str() {
        _ if commit.breaking => Bump::Major,
        "feat" => Bump::Minor,
        "fix" | "perf" => Bump::Patch,
        _ => Bump::None,
    }
}

/// The bump of a set of commits: the largest one.
pub fn bump_for(commits: &[Commit]) -> Bump {
    commits
        .iter()
        .filter_map(|c| parse_conventional(&c.subject, &c.body))
        .map(|c| bump_of(&c))
        .max()
        .unwrap_or(Bump::None)
}

/// The section of `version` in `CHANGELOG.md`. `commits` are newest first, as `git log`
/// gives them; the section lists them oldest first. `repo` (the GitHub URL) adds commit
/// links, and with `previous` (the last tag) a link to the full diff.
pub fn changelog_section(
    version: Version,
    date: &str,
    commits: &[Commit],
    repo: Option<&str>,
    previous: Option<&str>,
) -> String {
    let mut breaking = Vec::new();
    let mut features = Vec::new();
    let mut fixes = Vec::new();
    let mut perf = Vec::new();
    let mut other = Vec::new();
    for commit in commits.iter().rev() {
        let short = commit.sha.get(..7).unwrap_or(&commit.sha);
        let link = match repo {
            Some(repo) => format!(" ([{short}]({repo}/commit/{}))", commit.sha),
            None => format!(" ({short})"),
        };
        match parse_conventional(&commit.subject, &commit.body) {
            Some(c) => {
                let scope = c
                    .scope
                    .as_deref()
                    .map(|s| format!("**{s}:** "))
                    .unwrap_or_default();
                let line = format!("- {scope}{}{link}", capitalized(&c.summary));
                match c.kind.as_str() {
                    _ if c.breaking => breaking.push(line),
                    "feat" => features.push(line),
                    "fix" => fixes.push(line),
                    "perf" => perf.push(line),
                    _ => {}
                }
            }
            None => other.push(format!("- {}{link}", commit.subject.trim())),
        }
    }
    let mut out = format!("## {version} - {date}\n");
    for (title, lines) in [
        ("Breaking changes", breaking),
        ("Features", features),
        ("Bug fixes", fixes),
        ("Performance", perf),
        ("Other changes", other),
    ] {
        if !lines.is_empty() {
            out.push_str(&format!("\n### {title}\n\n{}\n", lines.join("\n")));
        }
    }
    if let (Some(repo), Some(previous)) = (repo, previous) {
        out.push_str(&format!(
            "\n[Full diff]({repo}/compare/{previous}...v{version})\n"
        ));
    }
    out
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The header of a new `CHANGELOG.md`.
const CHANGELOG_HEADER: &str = "# Changelog

Every release of Kubetaro, newest first. Versions follow
[Semantic Versioning](https://semver.org/), and commits follow
[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).
";

/// `CHANGELOG.md` with `section` added above the newest release (or a new file).
pub fn with_section(changelog: Option<&str>, section: &str) -> String {
    let existing = changelog.unwrap_or(CHANGELOG_HEADER);
    match existing.find("\n## ") {
        Some(at) => format!("{}{section}\n{}", &existing[..=at], &existing[at + 1..]),
        None => format!(
            "{}\n{section}",
            existing.trim_end_matches('\n').to_string() + "\n"
        ),
    }
}

/// The body of the section of `version` in `changelog` (without its heading).
pub fn section_body(changelog: &str, version: Version) -> Option<String> {
    let heading = format!("## {version} - ");
    let start = changelog
        .lines()
        .position(|line| line.starts_with(&heading))?;
    let body: Vec<&str> = changelog
        .lines()
        .skip(start + 1)
        .take_while(|line| !line.starts_with("## "))
        .collect();
    Some(body.join("\n").trim().to_string() + "\n")
}

/// The value of `key = "…"` in the table `[table]` of a Cargo.toml.
pub fn toml_value(text: &str, table: &str, key: &str) -> Option<String> {
    let header = format!("[{table}]");
    let prefix = format!("{key} = \"");
    text.lines()
        .skip_while(|line| line.trim() != header)
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
        .find_map(|line| {
            line.strip_prefix(&prefix)?
                .strip_suffix('"')
                .map(str::to_string)
        })
}

/// `text` with `version = "old"` of the table `[table]` set to `new`.
pub fn set_toml_version(
    text: &str,
    table: &str,
    old: Version,
    new: Version,
) -> Result<String, String> {
    let header = format!("[{table}]");
    let from = format!("version = \"{old}\"");
    let mut in_table = false;
    let mut done = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_table = trimmed == header;
        }
        if in_table && !done && trimmed == from {
            out.push_str(&line.replace(&from, &format!("version = \"{new}\"")));
            done = true;
        } else {
            out.push_str(line);
        }
    }
    if done {
        Ok(out)
    } else {
        Err(format!("no `{from}` in [{table}]"))
    }
}

/// `lock` with the local packages (those without a `source`) at `old` set to `new`, and
/// how many were set.
pub fn set_lock_versions(lock: &str, old: Version, new: Version) -> (String, usize) {
    let from = format!("version = \"{old}\"");
    let to = format!("version = \"{new}\"");
    let mut count = 0;
    let blocks: Vec<String> = lock
        .split_inclusive("[[package]]\n")
        .map(|block| {
            let local = !block.lines().any(|line| line.starts_with("source = "));
            if local && block.lines().any(|line| line == from) {
                count += 1;
                block
                    .split_inclusive('\n')
                    .map(|line| {
                        if line.trim_end() == from {
                            line.replace(&from, &to)
                        } else {
                            line.to_string()
                        }
                    })
                    .collect()
            } else {
                block.to_string()
            }
        })
        .collect();
    (blocks.concat(), count)
}

/// The civil date (`YYYY-MM-DD`, UTC) of a Unix time, after Howard Hinnant's
/// `civil_from_days`.
pub fn utc_date(unix_seconds: u64) -> String {
    let days = (unix_seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Splits the output of `git log --format=%H%x1f%s%x1f%b%x1e`.
pub fn parse_log(output: &str) -> Vec<Commit> {
    output
        .split('\x1e')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').splitn(3, '\x1f');
            let sha = fields.next()?.trim();
            if sha.is_empty() {
                return None;
            }
            Some(Commit {
                sha: sha.to_string(),
                subject: fields.next().unwrap_or_default().to_string(),
                body: fields.next().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

pub fn run_cli(options: &ReleaseOptions) -> ExitCode {
    report(run(options))
}

pub fn run_notes_cli(tag: &str) -> ExitCode {
    match notes(tag) {
        Ok(body) => {
            print!("{body}");
            ExitCode::SUCCESS
        }
        Err(message) => report(Err(message)),
    }
}

fn report(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

const ROOT_TOML: &str = "Cargo.toml";
const ROOT_LOCK: &str = "Cargo.lock";
const APP_TOML: &str = "crates/ui-dioxus/Cargo.toml";
const APP_LOCK: &str = "crates/ui-dioxus/Cargo.lock";
const CHANGELOG: &str = "CHANGELOG.md";

/// The version of the workspace, after checking that the app has the same one.
fn workspace_version(root: &Path) -> Result<Version, String> {
    let root_toml = read(&root.join(ROOT_TOML))?;
    let app_toml = read(&root.join(APP_TOML))?;
    let version = toml_value(&root_toml, "workspace.package", "version")
        .and_then(|v| Version::parse(&v))
        .ok_or("no X.Y.Z version in [workspace.package] of Cargo.toml")?;
    let app = toml_value(&app_toml, "package", "version")
        .and_then(|v| Version::parse(&v))
        .ok_or("no X.Y.Z version in [package] of crates/ui-dioxus/Cargo.toml")?;
    if app != version {
        return Err(format!(
            "the app is at {app} and the workspace at {version}: align them first"
        ));
    }
    Ok(version)
}

fn notes(tag: &str) -> Result<String, String> {
    let version = Version::parse_tag(tag).ok_or_else(|| format!("`{tag}` is not a vX.Y.Z tag"))?;
    let root = crate::bundle::repo_root()?;
    let current = workspace_version(&root)?;
    if current != version {
        return Err(format!(
            "the tag {tag} does not match the workspace version {current}"
        ));
    }
    let changelog = read(&root.join(CHANGELOG))?;
    section_body(&changelog, version)
        .ok_or_else(|| format!("CHANGELOG.md has no section for {version}"))
}

fn run(options: &ReleaseOptions) -> Result<(), String> {
    let root = crate::bundle::repo_root()?;
    let branch = git(&root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if branch.trim() != "main" && !options.dry_run {
        return Err(format!(
            "releases are cut from main, not `{}`",
            branch.trim()
        ));
    }
    if !git(&root, &["status", "--porcelain"])?.trim().is_empty() && !options.dry_run {
        return Err("the working tree has changes: commit or stash them first".to_string());
    }
    if !options.dry_run {
        git(&root, &["fetch", "--quiet", "origin", "main"])?;
        if git(
            &root,
            &["merge-base", "--is-ancestor", "FETCH_HEAD", "HEAD"],
        )
        .is_err()
        {
            return Err("main is behind origin/main: pull first".to_string());
        }
    }
    let current = workspace_version(&root)?;
    let previous = git(
        &root,
        &["describe", "--tags", "--abbrev=0", "--match", "v[0-9]*"],
    )
    .ok()
    .map(|tag| tag.trim().to_string());
    let range = previous.as_ref().map(|tag| format!("{tag}..HEAD"));
    let mut log = vec!["log", "--no-merges", "--format=%H%x1f%s%x1f%b%x1e"];
    log.extend(range.as_deref());
    let commits = parse_log(&git(&root, &log)?);
    let since = previous.as_deref().unwrap_or("the first commit");
    for commit in &commits {
        if parse_conventional(&commit.subject, &commit.body).is_none() {
            eprintln!(
                "warning: {} is not a Conventional Commit: \"{}\" (listed under Other changes)",
                commit.sha.get(..7).unwrap_or(&commit.sha),
                commit.subject
            );
        }
    }
    let next = match options.version {
        Some(version) if version <= current => {
            return Err(format!(
                "--version {version} is not above the current version {current}"
            ));
        }
        Some(version) => version,
        None => match bump_for(&commits) {
            Bump::None => {
                return Err(format!(
                    "no feat, fix, perf or breaking commit since {since}: nothing to release \
                     (--version X.Y.Z releases anyway)"
                ));
            }
            bump => current.bumped(bump),
        },
    };
    let tag = format!("v{next}");
    if git(
        &root,
        &["rev-parse", "-q", "--verify", &format!("refs/tags/{tag}")],
    )
    .is_ok()
    {
        return Err(format!("the tag {tag} exists already"));
    }
    let root_toml = read(&root.join(ROOT_TOML))?;
    let repo = toml_value(&root_toml, "workspace.package", "repository");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("the clock is before 1970: {error}"))?;
    let section = changelog_section(
        next,
        &utc_date(now.as_secs()),
        &commits,
        repo.as_deref(),
        previous.as_deref(),
    );
    println!(
        "{current} -> {next} ({} commits since {since})\n\n{section}",
        commits.len()
    );
    if options.dry_run {
        println!("dry run: nothing changed");
        return Ok(());
    }

    let paths = [ROOT_TOML, APP_TOML, ROOT_LOCK, APP_LOCK, CHANGELOG];
    let originals: Vec<Option<String>> = paths
        .iter()
        .map(|p| fs::read_to_string(root.join(p)).ok())
        .collect();
    let result = write_release(&root, current, next, &section);
    if let Err(message) = result {
        for (path, original) in paths.iter().zip(&originals) {
            let path = root.join(path);
            // Best effort: puts every file back as it was.
            let _ = match original {
                Some(text) => fs::write(&path, text),
                None => fs::remove_file(&path),
            };
        }
        return Err(format!("{message} (the files are back as they were)"));
    }
    let mut add = vec!["add", "--"];
    add.extend(paths);
    git(&root, &add)?;
    git(
        &root,
        &["commit", "--quiet", "-m", &format!("chore(release): {tag}")],
    )?;
    git(
        &root,
        &["tag", "-a", &tag, "-m", &format!("Kubetaro {next}")],
    )?;
    println!("committed chore(release): {tag} and tagged {tag}");
    println!("publish it with: git push --atomic origin main {tag}");
    Ok(())
}

/// Writes the new version and the changelog, then checks both lockfiles.
fn write_release(
    root: &Path,
    current: Version,
    next: Version,
    section: &str,
) -> Result<(), String> {
    let root_toml = set_toml_version(
        &read(&root.join(ROOT_TOML))?,
        "workspace.package",
        current,
        next,
    )?;
    let app_toml = set_toml_version(&read(&root.join(APP_TOML))?, "package", current, next)?;
    write(&root.join(ROOT_TOML), &root_toml)?;
    write(&root.join(APP_TOML), &app_toml)?;
    for lock in [ROOT_LOCK, APP_LOCK] {
        let (text, count) = set_lock_versions(&read(&root.join(lock))?, current, next);
        if count == 0 {
            return Err(format!("{lock} has no local package at {current}"));
        }
        write(&root.join(lock), &text)?;
    }
    let changelog = fs::read_to_string(root.join(CHANGELOG)).ok();
    write(
        &root.join(CHANGELOG),
        &with_section(changelog.as_deref(), section),
    )?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let host = host_triple()?;
    for dir in [root.to_path_buf(), root.join("crates/ui-dioxus")] {
        // `--locked` checks the whole lockfile; the platform filter only spares the
        // packages of other platforms, which a Mac's cache may not hold.
        let status = Command::new(&cargo)
            .args(["metadata", "--locked", "--offline", "--format-version", "1"])
            .args(["--filter-platform", &host])
            .current_dir(&dir)
            .stdout(Stdio::null())
            .status()
            .map_err(|error| format!("cargo could not start: {error}"))?;
        if !status.success() {
            return Err(format!(
                "cargo metadata --locked --offline failed in {} (see its error above)",
                dir.display()
            ));
        }
    }
    Ok(())
}

/// The host target triple, from `rustc -vV`.
fn host_triple() -> Result<String, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .arg("-vV")
        .output()
        .map_err(|error| format!("rustc could not start: {error}"))?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(|host| host.trim().to_string())
        .ok_or_else(|| "rustc -vV gives no host".to_string())
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("git could not start: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).expect("a version")
    }

    fn commit(sha: &str, subject: &str, body: &str) -> Commit {
        Commit {
            sha: sha.to_string(),
            subject: subject.to_string(),
            body: body.to_string(),
        }
    }

    #[test]
    fn versions_parse_strictly() {
        assert_eq!(
            v("0.12.3"),
            Version {
                major: 0,
                minor: 12,
                patch: 3
            }
        );
        assert_eq!(Version::parse_tag("v1.0.0"), Some(v("1.0.0")));
        for bad in [
            "1.0",
            "1.0.0.0",
            "01.0.0",
            "1.0.0-rc.1",
            "v1.0.0",
            "1..0",
            "",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert_eq!(Version::parse_tag("1.0.0"), None);
    }

    #[test]
    fn bumps_follow_semver_and_stay_below_1_0_on_breaking_changes() {
        assert_eq!(v("0.0.1").bumped(Bump::Minor), v("0.1.0"));
        assert_eq!(v("0.1.4").bumped(Bump::Patch), v("0.1.5"));
        assert_eq!(v("0.3.2").bumped(Bump::Major), v("0.4.0"));
        assert_eq!(v("1.3.2").bumped(Bump::Major), v("2.0.0"));
        assert_eq!(v("1.3.2").bumped(Bump::Minor), v("1.4.0"));
        assert_eq!(v("1.3.2").bumped(Bump::None), v("1.3.2"));
    }

    #[test]
    fn conventional_subjects_parse() {
        let c =
            parse_conventional("fix(live): recover watches after a 403", "").expect("conventional");
        assert_eq!(
            (c.kind.as_str(), c.scope.as_deref(), c.breaking),
            ("fix", Some("live"), false)
        );
        assert_eq!(c.summary, "recover watches after a 403");
        assert!(
            parse_conventional("feat!: drop --size", "")
                .expect("conventional")
                .breaking
        );
        assert!(
            parse_conventional("feat(shell)!: drop --size", "")
                .expect("conventional")
                .breaking
        );
        let footer = "Body.\n\nBREAKING CHANGE: --size is gone";
        assert!(
            parse_conventional("refactor: rename", footer)
                .expect("conventional")
                .breaking
        );
        for bad in [
            "Initial commit",
            "core: decode Pods",
            "Fix: x",
            "feat(): x",
            "feat(a b): x",
            "feat:x",
            "feat: ",
        ] {
            assert_eq!(parse_conventional(bad, ""), None, "{bad}");
        }
    }

    #[test]
    fn the_largest_bump_wins() {
        let commits = [
            commit("a", "docs: readme", ""),
            commit("b", "fix: one", ""),
            commit("c", "feat(ui): two", ""),
        ];
        assert_eq!(bump_for(&commits), Bump::Minor);
        assert_eq!(bump_for(&commits[..2]), Bump::Patch);
        assert_eq!(bump_for(&commits[..1]), Bump::None);
        assert_eq!(bump_for(&[commit("d", "perf!: faster", "")]), Bump::Major);
        assert_eq!(bump_for(&[commit("e", "Update things", "")]), Bump::None);
    }

    #[test]
    fn the_section_groups_user_facing_commits_oldest_first() {
        let commits = [
            commit("ccccccc3", "feat!: drop --size", ""),
            commit("bbbbbbb2", "chore(deps): update cookie", ""),
            commit("aaaaaaa1", "fix(auth): stop waiting for plugin pipes", ""),
            commit("ddddddd0", "feat(ui): add the peek", ""),
            commit("eeeeeee9", "Merge stuff", ""),
        ];
        let repo = "https://github.com/o/r";
        let section = changelog_section(
            v("0.2.0"),
            "2026-12-10",
            &commits,
            Some(repo),
            Some("v0.1.0"),
        );
        assert_eq!(
            section,
            "## 0.2.0 - 2026-12-10\n\
             \n### Breaking changes\n\n- Drop --size ([ccccccc](https://github.com/o/r/commit/ccccccc3))\n\
             \n### Features\n\n- **ui:** Add the peek ([ddddddd](https://github.com/o/r/commit/ddddddd0))\n\
             \n### Bug fixes\n\n- **auth:** Stop waiting for plugin pipes ([aaaaaaa](https://github.com/o/r/commit/aaaaaaa1))\n\
             \n### Other changes\n\n- Merge stuff ([eeeeeee](https://github.com/o/r/commit/eeeeeee9))\n\
             \n[Full diff](https://github.com/o/r/compare/v0.1.0...v0.2.0)\n"
        );
        let plain = changelog_section(v("0.1.0"), "2026-12-10", &commits[2..3], None, None);
        assert_eq!(
            plain,
            "## 0.1.0 - 2026-12-10\n\n### Bug fixes\n\n- **auth:** Stop waiting for plugin pipes (aaaaaaa)\n"
        );
    }

    #[test]
    fn sections_go_above_the_newest_release_and_read_back() {
        let first = with_section(None, "## 0.1.0 - 2026-12-10\n\n### Features\n\n- A\n");
        assert!(first.starts_with(CHANGELOG_HEADER));
        assert!(first.ends_with("\n\n## 0.1.0 - 2026-12-10\n\n### Features\n\n- A\n"));
        let second = with_section(
            Some(&first),
            "## 0.2.0 - 2026-12-11\n\n### Bug fixes\n\n- B\n",
        );
        let newer = second.find("## 0.2.0").expect("0.2.0");
        let older = second.find("## 0.1.0").expect("0.1.0");
        assert!(newer < older);
        assert!(second.contains("- B\n\n## 0.1.0"));
        let header_gap = format!("{}\n## 0.2.0", CHANGELOG_HEADER);
        assert!(
            second.starts_with(&header_gap),
            "one blank line under the header"
        );
        let third = with_section(Some(&second), "## 0.3.0 - 2026-12-12\n\n- C\n");
        assert!(third.starts_with(&format!("{}\n## 0.3.0", CHANGELOG_HEADER)));
        assert!(third.contains("- C\n\n## 0.2.0"));
        assert_eq!(
            section_body(&second, v("0.2.0")).as_deref(),
            Some("### Bug fixes\n\n- B\n")
        );
        assert_eq!(
            section_body(&second, v("0.1.0")).as_deref(),
            Some("### Features\n\n- A\n")
        );
        assert_eq!(section_body(&second, v("0.3.0")), None);
    }

    #[test]
    fn only_the_version_of_the_named_table_changes() {
        let toml = "[workspace.package]\nversion = \"0.0.1\"\n\n[dependencies]\nfoo = { version = \"0.0.1\" }\nversion = \"0.0.1\"\n";
        let out = set_toml_version(toml, "workspace.package", v("0.0.1"), v("0.1.0")).expect("set");
        assert_eq!(
            out,
            toml.replacen("version = \"0.0.1\"", "version = \"0.1.0\"", 1)
        );
        assert_eq!(
            toml_value(&out, "workspace.package", "version").as_deref(),
            Some("0.1.0")
        );
        assert!(set_toml_version(toml, "package", v("0.0.1"), v("0.1.0")).is_err());
    }

    #[test]
    fn only_local_packages_change_in_the_lockfile() {
        let lock = "version = 4\n\n[[package]]\nname = \"kd-api\"\nversion = \"0.0.1\"\ndependencies = [\n \"serde\",\n]\n\n\
                    [[package]]\nname = \"other\"\nversion = \"0.0.1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
                    [[package]]\nname = \"xtask\"\nversion = \"0.0.1\"\n";
        let (out, count) = set_lock_versions(lock, v("0.0.1"), v("0.1.0"));
        assert_eq!(count, 2);
        assert!(out.contains("name = \"kd-api\"\nversion = \"0.1.0\""));
        assert!(out.contains("name = \"xtask\"\nversion = \"0.1.0\""));
        assert!(out.contains("name = \"other\"\nversion = \"0.0.1\""));
        assert!(out.starts_with("version = 4\n"));
    }

    #[test]
    fn dates_are_utc_civil_dates() {
        assert_eq!(utc_date(0), "1970-01-01");
        assert_eq!(utc_date(951_782_400), "2000-02-29");
        assert_eq!(utc_date(1_796_947_199), "2026-12-10");
        assert_eq!(utc_date(1_796_947_200), "2026-12-11");
    }

    #[test]
    fn the_log_splits_into_commits() {
        let out = "abc\x1ffix: a\x1f\x1e\ndef\x1ffeat: b\x1fBody\nmore\n\x1e\n";
        assert_eq!(
            parse_log(out),
            vec![
                commit("abc", "fix: a", ""),
                commit("def", "feat: b", "Body\nmore\n")
            ]
        );
    }
}
