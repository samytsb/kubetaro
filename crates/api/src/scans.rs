//! What Trivy Operator and the policy engines (Kyverno and others) wrote in the cluster about
//! what runs (X1 to X10 of `docs/behaviour.md`).
//!
//! # What the UI sends and receives
//!
//! - [`crate::Command::AskScans`] opens the page, or picks other namespaces; the host answers
//!   with [`crate::Event::ScansUpdated`] (a [`ScansReport`]), at once and each time a part of
//!   the reading ends. [`crate::Command::RefreshScans`] reads again,
//!   [`crate::Command::ReadMoreScans`] reads the next whole reports,
//!   [`crate::Command::OpenScan`] the one of an unfolded image, and
//!   [`crate::Command::LeaveScans`] stops: the page is closed.
//! - [`crate::Command::AskWorkloadScans`] reads what is about one workload, when its tab opens;
//!   the host answers with [`crate::Event::WorkloadScansUpdated`] (a [`WorkloadScans`]).
//!   [`crate::Command::RefreshWorkloadScans`] reads it again.
//!
//! # What is never said
//!
//! A container without a report was not scanned, or its report is not there yet: it has no
//! numbers, not zeros ([`ContainerFinding::Unscanned`], [`ImageScan::counts`]). Nothing here says
//! that something is safe. The reports of the secrets Trivy found in the images
//! (`ExposedSecretReport`) have the text around them: Trivy masks them, and the app still never
//! reads one.

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::resources::KindList;
use crate::time::{DurationMillis, UnixMillis};
use crate::upgrade::GapWhy;

/// The age from which a report does not speak of now: the databases of flaws change every day.
pub const SCAN_OLD_MS: DurationMillis = 7 * 24 * 60 * 60_000;

/// The most images and the most rules of the page, and the most flaws of one report; the
/// numbers count them all.
pub const SCANS_MAX_ROWS: usize = 1_000;

/// The most objects behind one rule, and the most workloads behind one image.
pub const SCANS_MAX_OBJECTS: usize = 100;

/// The API group of the reports of Trivy Operator.
pub const TRIVY_GROUP: &str = "aquasecurity.github.io";

/// The reports of the flaws of the images.
pub const TRIVY_IMAGES: &str = "vulnerabilityreports";

/// The reports of the checks of the configuration.
pub const TRIVY_CHECKS: &str = "configauditreports";

/// Where the policy engines write: the group, the reports of the namespaces, and those of the
/// whole cluster. Each is read when the cluster serves it: the second one follows the first.
pub const POLICY_KINDS: [(&str, &str, &str); 2] = [
    ("wgpolicyk8s.io", "policyreports", "clusterpolicyreports"),
    ("openreports.io", "reports", "clusterreports"),
];

/// The sites a link of a report may open, in the browser and on a click only. Any other link is
/// text.
pub const FLAW_HOSTS: [&str; 9] = [
    "avd.aquasec.com",
    "nvd.nist.gov",
    "www.cve.org",
    "github.com",
    "osv.dev",
    "security-tracker.debian.org",
    "ubuntu.com",
    "access.redhat.com",
    "pkg.go.dev",
];

/// `url`, when it is an https address of one of [`FLAW_HOSTS`] and nothing else: no port, no
/// account, no character a browser would rewrite.
pub fn flaw_link(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let plain = url.len() <= 512
        && url
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'\\' | b'"' | b'<' | b'>'));
    (plain && FLAW_HOSTS.contains(&host)).then_some(url)
}

/// How bad a flaw is, or how bad it is to break a rule, by whoever wrote it. The worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlawSeverity {
    /// `CRITICAL`.
    Critical,
    /// `HIGH`.
    High,
    /// `MEDIUM`.
    Medium,
    /// `LOW`, and the `info` of a policy.
    Low,
    /// Nobody said.
    Unknown,
}

impl FlawSeverity {
    /// Every one, the worst first.
    pub const ALL: [FlawSeverity; 5] = [
        FlawSeverity::Critical,
        FlawSeverity::High,
        FlawSeverity::Medium,
        FlawSeverity::Low,
        FlawSeverity::Unknown,
    ];

    /// The one a report writes, whatever its case.
    pub fn parse(text: &str) -> FlawSeverity {
        match text.to_ascii_lowercase().as_str() {
            "critical" => FlawSeverity::Critical,
            "high" => FlawSeverity::High,
            "medium" => FlawSeverity::Medium,
            "low" | "info" => FlawSeverity::Low,
            _ => FlawSeverity::Unknown,
        }
    }
}

/// How many of each severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FlawCounts {
    /// Critical.
    pub critical: u32,
    /// High.
    pub high: u32,
    /// Medium.
    pub medium: u32,
    /// Low.
    pub low: u32,
    /// Of a severity nobody said.
    pub unknown: u32,
}

impl FlawCounts {
    /// How many of `severity`.
    pub fn of(&self, severity: FlawSeverity) -> u32 {
        match severity {
            FlawSeverity::Critical => self.critical,
            FlawSeverity::High => self.high,
            FlawSeverity::Medium => self.medium,
            FlawSeverity::Low => self.low,
            FlawSeverity::Unknown => self.unknown,
        }
    }

    /// Counts one more of `severity`.
    pub fn add(&mut self, severity: FlawSeverity) {
        let own = match severity {
            FlawSeverity::Critical => &mut self.critical,
            FlawSeverity::High => &mut self.high,
            FlawSeverity::Medium => &mut self.medium,
            FlawSeverity::Low => &mut self.low,
            FlawSeverity::Unknown => &mut self.unknown,
        };
        *own = own.saturating_add(1);
    }

    /// All of them.
    pub fn total(&self) -> u32 {
        FlawSeverity::ALL
            .into_iter()
            .fold(0, |sum, severity| sum.saturating_add(self.of(severity)))
    }

    /// The critical and the high ones: what the page puts first.
    pub fn serious(&self) -> u32 {
        self.critical.saturating_add(self.high)
    }

    /// The order of a list, the worst first.
    pub fn rank(&self) -> std::cmp::Reverse<(u32, u32, u32, u32, u32)> {
        std::cmp::Reverse((
            self.critical,
            self.high,
            self.medium,
            self.low,
            self.unknown,
        ))
    }
}

/// Where the package of a flaw comes from: it says who can settle it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlawPlace {
    /// The system of the image: it comes with its base.
    System,
    /// A library of the application.
    Application,
    /// The report does not say.
    Unknown,
}

/// A flaw of a package of an image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flaw {
    /// `CVE-2024-6119`.
    pub id: String,
    /// The package.
    pub package: String,
    /// Its version in the image.
    pub installed: String,
    /// The versions without the flaw, as the report writes them; `None`: there is none yet.
    pub fixed: Option<String>,
    /// How bad it is.
    pub severity: FlawSeverity,
    /// What it is, in English, as its database says it.
    pub title: String,
    /// Where the package comes from.
    pub place: FlawPlace,
    /// Its page in a database, when it is on one of [`FLAW_HOSTS`].
    pub link: Option<String>,
    /// How many copies of this version of the package the image has.
    pub copies: u32,
}

/// Why a report does not speak of what runs now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanDoubt {
    /// It is older than [`SCAN_OLD_MS`].
    Old,
    /// It is about another image than the one that runs.
    ImageChanged,
}

/// The system of an image.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ImageSystem {
    /// `debian 12.5`; empty when the image has none, or when it was not found.
    pub name: String,
    /// It gets no fix any more.
    pub ended: bool,
}

// ---------------------------------------------------------------- the page

/// A package to update, and what that settles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageUpdate {
    /// The package.
    pub package: String,
    /// Its version in the image.
    pub installed: String,
    /// The versions that settle its flaws, as the report writes them, each once.
    pub fixed: Vec<String>,
    /// Where it comes from.
    pub place: FlawPlace,
    /// The flaws a fix exists for.
    pub counts: FlawCounts,
    /// The worst of them.
    pub worst: Flaw,
}

/// What the whole report of an image says.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ImageFixes {
    /// The system of the image.
    pub system: ImageSystem,
    /// All its flaws.
    pub counts: FlawCounts,
    /// The flaws a fix exists for.
    pub fixable: FlawCounts,
    /// The packages to update, the worst first.
    pub updates: Vec<PackageUpdate>,
    /// How many more there are.
    pub more: u32,
}

/// A workload that runs an image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanRun {
    /// Its Kubernetes kind (`Deployment`).
    pub kind: String,
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// Its key, when the app can open it.
    pub key: Option<ObjectKey>,
    /// Its containers with this image.
    pub containers: Vec<String>,
}

/// An image that runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageScan {
    /// Its name, as the Pods write it.
    pub image: String,
    /// The workloads that run it, cut at [`SCANS_MAX_OBJECTS`].
    pub runs: Vec<ScanRun>,
    /// How many there are.
    pub workloads: u32,
    /// Its flaws; `None`: no report is about it, or the one there is speaks of another image
    /// ([`ScanDoubt::ImageChanged`]). That is not the same as none.
    pub counts: Option<FlawCounts>,
    /// When its report was written.
    pub scanned_at: Option<UnixMillis>,
    /// Why its report does not speak of now.
    pub doubt: Option<ScanDoubt>,
    /// What its whole report says, once it is read.
    pub fixes: Option<ImageFixes>,
    /// Why its whole report could not be read.
    pub unreadable: Option<GapWhy>,
}

/// Who wrote that a rule is broken.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleSource {
    /// A policy somebody installed, by its engine (`kyverno`), empty when it is not said.
    Policy(String),
    /// A check that comes with Trivy.
    Trivy,
}

/// What came of a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleOutcome {
    /// It is broken.
    Fail,
    /// It is broken, and whoever wrote it only warns.
    Warn,
    /// The engine could not say: nothing is known about the object.
    Error,
}

/// An object that breaks a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleObject {
    /// Its Kubernetes kind.
    pub kind: String,
    /// Its namespace.
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
    /// Its key, when the app can open it.
    pub key: Option<ObjectKey>,
    /// What came of it.
    pub outcome: RuleOutcome,
    /// What the engine says, cleaned and cut.
    pub message: String,
}

/// A policy, or a check, and the objects that break it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleScan {
    /// Who wrote it.
    pub source: RuleSource,
    /// Its name (`require-requests-limits`), or its number at Trivy (`KSV-0014`).
    pub policy: String,
    /// Its title, or its category; empty when there is none.
    pub title: String,
    /// How bad it is to break it.
    pub severity: FlawSeverity,
    /// The worst that came of it.
    pub outcome: RuleOutcome,
    /// How many objects break it, among the reports that were read.
    pub total: u32,
    /// The first ones, by namespace and name.
    pub objects: Vec<RuleObject>,
}

/// What a list or a report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanRead {
    /// The flaws of the images (Trivy).
    Images,
    /// The checks of the configuration (Trivy).
    Checks,
    /// The policies.
    Policies,
}

/// The tools whose reports the cluster can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScanTools {
    /// The flaws of the images.
    pub images: bool,
    /// The checks of the configuration.
    pub checks: bool,
    /// The policies.
    pub policies: bool,
}

impl ScanTools {
    /// The ones whose reports are in what the cluster serves.
    pub fn of(kinds: &KindList) -> ScanTools {
        let serves = |group: &str, plural: &str| {
            kinds
                .kinds
                .iter()
                .any(|kind| kind.group == group && kind.plural == plural)
        };
        ScanTools {
            images: serves(TRIVY_GROUP, TRIVY_IMAGES),
            checks: serves(TRIVY_GROUP, TRIVY_CHECKS),
            policies: POLICY_KINDS
                .iter()
                .any(|(group, plural, _)| serves(group, plural)),
        }
    }

    /// Whether there is one: otherwise nothing is read, and the sidebar has no entry.
    pub fn any(self) -> bool {
        self.images || self.rules()
    }

    /// Whether one of them speaks of rules.
    pub fn rules(self) -> bool {
        self.checks || self.policies
    }
}

/// Something that could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanGap {
    /// What.
    pub read: ScanRead,
    /// Why.
    pub why: GapWhy,
    /// The namespace, when only one was asked for.
    pub namespace: Option<String>,
    /// For a refusal: the `kubectl auth can-i` command that says the same.
    pub command: Option<String>,
    /// The account it was refused to.
    pub user: Option<String>,
}

/// The whole reports of one part of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScanProgress {
    /// Those that were read.
    pub read: u32,
    /// Those that could be.
    pub total: u32,
}

impl ScanProgress {
    /// Those that were not read.
    pub fn left(self) -> u32 {
        self.total.saturating_sub(self.read)
    }
}

/// Whole reports that could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScansLost {
    /// How many.
    pub count: u32,
    /// Why, for the first of them.
    pub why: GapWhy,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScansReport {
    /// The tools the cluster has.
    pub tools: ScanTools,
    /// The cluster did not say what it serves: whether it has a tool is not known.
    pub tools_unknown: bool,
    /// The lists are being read.
    pub reading: bool,
    /// Whole reports are being read.
    pub reading_whole: bool,
    /// When the lists were read; `None` before.
    pub read_at: Option<UnixMillis>,
    /// None of them could be: `read_at` is when they were asked for.
    pub nothing_read: bool,
    /// What could not be read.
    pub gaps: Vec<ScanGap>,
    /// The images, the worst first; those without a report last. Cut at [`SCANS_MAX_ROWS`].
    pub images: Vec<ImageScan>,
    /// How many there are.
    pub images_total: u32,
    /// The whole reports of the images.
    pub images_read: ScanProgress,
    /// The rules that are broken, for the page "Compliance" ([`crate::compliance`]); the page of
    /// the images has none: the policies first, then the checks of Trivy, the ones most
    /// objects break first. Cut at [`SCANS_MAX_ROWS`].
    pub rules: Vec<RuleScan>,
    /// The whole reports about rules.
    pub rules_read: ScanProgress,
    /// Those of them that could not be read: a rule they name is not in `rules`.
    pub rules_lost: Option<ScansLost>,
    /// The reports of what has no Pod any more (the ReplicaSets of old revisions, the Jobs that
    /// ended): they are left out.
    pub idle: u32,
    /// The Pods are not known: the images are those of the reports, whether they run or not.
    pub blind: bool,
}

// ---------------------------------------------------------------- one workload

/// What is known of the image of a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerFinding {
    /// No report is about it.
    Unscanned,
    /// Its report could not be read.
    Unreadable(GapWhy),
    /// Its report.
    Read(Box<ContainerFlaws>),
}

/// The report of a container.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContainerFlaws {
    /// When it was written.
    pub scanned_at: Option<UnixMillis>,
    /// Why it does not speak of now.
    pub doubt: Option<ScanDoubt>,
    /// The image it is about, when it is another one than the one that runs.
    pub scanned: Option<String>,
    /// The system of the image.
    pub system: ImageSystem,
    /// All the flaws.
    pub counts: FlawCounts,
    /// Those a fix exists for.
    pub fixable: FlawCounts,
    /// The flaws: those with a fix first, then the worst first. Cut at [`SCANS_MAX_ROWS`].
    pub flaws: Vec<Flaw>,
}

/// A container of a workload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerScan {
    /// Its name.
    pub name: String,
    /// It ends before the others start.
    pub init: bool,
    /// Its image.
    pub image: String,
    /// What is known of it.
    pub finding: ContainerFinding,
}

/// A rule a workload breaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokenRule {
    /// Who wrote it.
    pub source: RuleSource,
    /// The policy, or the number of the check.
    pub policy: String,
    /// The rule of the policy, empty when there is none.
    pub rule: String,
    /// Its title, or its category; empty when there is none.
    pub title: String,
    /// How bad it is to break it.
    pub severity: FlawSeverity,
    /// What came of it.
    pub outcome: RuleOutcome,
    /// What the engine says, cleaned and cut.
    pub message: String,
}

/// What is about one workload, or one Pod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadScans {
    /// The object.
    pub key: ObjectKey,
    /// The tools the cluster has.
    pub tools: ScanTools,
    /// It is being read.
    pub reading: bool,
    /// When it was read; `None` before.
    pub read_at: Option<UnixMillis>,
    /// No list could be: `read_at` is when they were asked for.
    pub nothing_read: bool,
    /// What could not be read.
    pub gaps: Vec<ScanGap>,
    /// Its containers, in the order of its newest Pod. Without a Pod, those of its own reports:
    /// a Deployment has none, they are about its ReplicaSets and nothing says which one is next.
    pub containers: Vec<ContainerScan>,
    /// The rules it breaks: the policies first, the worst first.
    pub rules: Vec<BrokenRule>,
    /// The parts a report was found about: without one, an empty list says nothing.
    pub found: ScanTools,
    /// When the oldest report about its rules was written.
    pub ruled_at: Option<UnixMillis>,
}

impl WorkloadScans {
    /// Nothing known of `key` yet.
    pub fn new(key: ObjectKey) -> Self {
        WorkloadScans {
            key,
            tools: ScanTools::default(),
            reading: false,
            read_at: None,
            nothing_read: false,
            gaps: Vec::new(),
            containers: Vec::new(),
            rules: Vec::new(),
            found: ScanTools::default(),
            ruled_at: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_https_page_of_a_known_site_is_a_link() {
        for url in [
            "https://avd.aquasec.com/nvd/cve-2024-6119",
            "https://github.com/advisories/GHSA-xxxx",
            "https://nvd.nist.gov/vuln/detail/CVE-2024-6119?a=b#c",
        ] {
            assert_eq!(flaw_link(url), Some(url));
        }
        for url in [
            "http://avd.aquasec.com/nvd/cve-2024-6119",
            "https://avd.aquasec.com.evil.example/x",
            "https://avd.aquasec.com@evil.example/x",
            "https://evil.example/https://avd.aquasec.com/",
            "https://avd.aquasec.com:8443/x",
            "https://avd.aquasec.com\\@evil.example/",
            "https://AVD.aquasec.com/x y",
            "https://nvd.nist.gov/\u{202e}x",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "",
        ] {
            assert_eq!(flaw_link(url), None, "{url}");
        }
    }

    #[test]
    fn severities_go_from_the_worst_to_the_one_nobody_said() {
        assert!(FlawSeverity::ALL.is_sorted());
        assert_eq!(FlawSeverity::parse("CRITICAL"), FlawSeverity::Critical);
        assert_eq!(FlawSeverity::parse("info"), FlawSeverity::Low);
        assert_eq!(FlawSeverity::parse("severe"), FlawSeverity::Unknown);
        let mut counts = FlawCounts::default();
        for severity in FlawSeverity::ALL {
            counts.add(severity);
        }
        counts.add(FlawSeverity::High);
        assert_eq!((counts.total(), counts.serious(), counts.high), (6, 3, 2));
        let more = FlawCounts {
            critical: 1,
            ..FlawCounts::default()
        };
        let less = FlawCounts {
            high: 40,
            ..FlawCounts::default()
        };
        assert!(
            more.rank() < less.rank(),
            "one critical goes before 40 high"
        );
    }
}
