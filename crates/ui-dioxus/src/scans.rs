//! The page "Scan results" (X1 to X8 of `docs/behaviour.md`), without drawing: its tabs, its
//! filters, what it asks the host, its lines with their words, its current row and its keys. It
//! is drawn by [`crate::ui::scans`]. The tab "Scans" of a workload is in [`tab`], its Markdown
//! in [`copy`].
//!
//! The core brings the reports to what runs ([`kd_api::scans`]); the page puts them in words
//! ([`page`]). Nothing here says that something is safe: an image without a report is listed as
//! such, whatever the filters.
//!
//! # Keys, while the page has the focus
//!
//! `1` and `2` the tabs, `j` `k` and the arrows the rows, Enter and → unfold and ← folds, Enter
//! on a workload opens it, `f` keeps what has a fix, `y` copies the page, `r` reads again.

pub mod copy;
pub mod tab;

use std::collections::{BTreeSet, HashSet};

use kd_api::codes::param;
use kd_api::detail::DetailTab;
use kd_api::resources::KindList;
use kd_api::scans::{
    FlawCounts, FlawPlace, FlawSeverity, ImageFixes, ImageScan, PackageUpdate, RuleObject,
    RuleOutcome, RuleScan, RuleSource, SCAN_OLD_MS, ScanDoubt, ScanGap, ScanPart, ScanRead,
    ScanTools, ScansReport,
};
use kd_api::upgrade::GapWhy;
use kd_api::view::TableId;
use kd_api::{Command, ObjectKey, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::scans::keys;
use kd_catalog::upgrade::keys as why_keys;

use crate::keys::{Effect, KeyContext, KeyInput, KeyName, KeyOutcome};
use crate::state::{Screen, UiState};
use crate::text::display_safe;

/// How many rows a page key moves by.
const PAGE: usize = 10;

/// The reports of images read at each click, as the host does.
const MORE_IMAGES: u32 = 20;

/// Most names of a cell: the others are counted.
const MAX_NAMES: usize = 3;

/// Most characters of the digest of an image that show.
const DIGEST: usize = "@sha256:".len() + 12;

// ---------------------------------------------------------------- what the UI owns

/// The tabs of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScansTab {
    /// The images that run, and their vulnerabilities.
    #[default]
    Images,
    /// The rules that are broken.
    Rules,
}

impl ScansTab {
    /// The tabs of a cluster that has `tools`, in order (keys `1` and `2`).
    pub fn of(tools: ScanTools) -> Vec<ScansTab> {
        let served = [
            (tools.images, ScansTab::Images),
            (tools.rules(), ScansTab::Rules),
        ];
        served
            .into_iter()
            .filter_map(|(is, tab)| is.then_some(tab))
            .collect()
    }

    /// Its title.
    pub fn key(self) -> &'static str {
        match self {
            ScansTab::Images => keys::TAB_IMAGES,
            ScansTab::Rules => keys::TAB_RULES,
        }
    }
}

/// The severities the page keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Floor {
    /// All of them.
    #[default]
    All,
    /// The critical and the high ones.
    Serious,
    /// The critical ones.
    Critical,
}

impl Floor {
    /// Every one, in order.
    pub const ALL: [Floor; 3] = [Floor::All, Floor::Serious, Floor::Critical];

    /// Its text.
    pub fn key(self) -> &'static str {
        match self {
            Floor::All => keys::FLOOR_ALL,
            Floor::Serious => keys::FLOOR_SERIOUS,
            Floor::Critical => keys::FLOOR_CRITICAL,
        }
    }

    fn keeps(self, severity: FlawSeverity) -> bool {
        match self {
            Floor::All => true,
            Floor::Serious => severity <= FlawSeverity::High,
            Floor::Critical => severity == FlawSeverity::Critical,
        }
    }

    /// Those of `counts` that put an image among the first ones.
    fn first(self, counts: &FlawCounts) -> u32 {
        match self {
            Floor::All | Floor::Serious => counts.serious(),
            Floor::Critical => counts.critical,
        }
    }
}

/// Where an image is on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// "With a fix": the rows that show first, never folded.
    Fixable,
    /// "Not read yet".
    Unread,
    /// "Without a published fix".
    NoFix,
    /// "Neither critical nor high".
    Minor,
    /// "Nothing found".
    Empty,
    /// "Without a report".
    Unscanned,
    /// "Report not read": the list that would have it was not.
    Refused,
}

impl Group {
    /// The folded ones, in order.
    const FOLDED: [Group; 6] = [
        Group::Unread,
        Group::NoFix,
        Group::Minor,
        Group::Empty,
        Group::Unscanned,
        Group::Refused,
    ];

    /// Its DOM key.
    pub fn id(self) -> &'static str {
        match self {
            Group::Fixable => "scn-fixable",
            Group::Unread => "scn-unread",
            Group::NoFix => "scn-no-fix",
            Group::Minor => "scn-minor",
            Group::Empty => "scn-empty",
            Group::Unscanned => "scn-unscanned",
            Group::Refused => "scn-refused",
        }
    }

    /// Where `image` goes. `None`: the filters leave it out. An image nothing is known of, and
    /// one whose whole report is not read, are never left out for it.
    fn of(image: &ImageScan, gaps: &[ScanGap], floor: Floor, fixable: bool) -> Option<Group> {
        let Some(counts) = &image.counts else {
            return Some(if is_refused(image, gaps) {
                Group::Refused
            } else {
                Group::Unscanned
            });
        };
        let group = match &image.fixes {
            _ if counts.total() == 0 => Group::Empty,
            _ if counts.serious() == 0 => Group::Minor,
            _ if floor.first(counts) == 0 => return None,
            None => Group::Unread,
            Some(fixes) if floor.first(&fixes.fixable) > 0 => Group::Fixable,
            Some(_) => Group::NoFix,
        };
        let kept = match group {
            Group::Empty => floor == Floor::All && !fixable,
            Group::Minor => {
                let none = |fixes: &ImageFixes| fixes.fixable.total() == 0;
                floor == Floor::All && !(fixable && image.fixes.as_ref().is_some_and(none))
            }
            Group::NoFix => !fixable,
            Group::Fixable | Group::Unread | Group::Unscanned | Group::Refused => true,
        };
        kept.then_some(group)
    }
}

/// Whether nobody knows if `image` has a report: the list that would have it is one of `gaps`.
fn is_refused(image: &ImageScan, gaps: &[ScanGap]) -> bool {
    let here = |gap: &ScanGap| {
        let its = |namespace: &String| image.runs.iter().any(|run| run.namespace == *namespace);
        gap.read == ScanRead::Images && gap.namespace.as_ref().is_none_or(its)
    };
    image.counts.is_none() && image.doubt.is_none() && gaps.iter().any(here)
}

/// The number of a tab. `None`: a zero there would only say that nothing was read.
pub fn tab_count(report: &ScansReport, tab: ScansTab) -> Option<usize> {
    let refused = |images: bool| {
        let mut gaps = report.gaps.iter();
        gaps.any(|gap| (gap.read == ScanRead::Images) == images)
    };
    let (count, unknown) = match tab {
        ScansTab::Images => (report.images_total as usize, refused(true)),
        ScansTab::Rules => {
            let unknown = refused(false) || report.rules_lost.is_some();
            (report.rules.len(), unknown)
        }
    };
    (report.read_at.is_some() && (count > 0 || !unknown)).then_some(count)
}

/// What is unfolded on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfolded {
    /// An image, by its name.
    Image(String),
    /// A rule, by who wrote it and its name.
    Rule(RuleSource, String),
}

impl Unfolded {
    /// The DOM key of its row.
    pub fn id(&self) -> String {
        match self {
            Unfolded::Image(image) => format!("scn-image-{image}"),
            Unfolded::Rule(RuleSource::Trivy, policy) => format!("scn-check-{policy}"),
            Unfolded::Rule(RuleSource::Policy(engine), policy) => {
                format!("scn-policy-{engine}-{policy}")
            }
        }
    }
}

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScansUi {
    /// The tab the user went to ([`shown_tab`] is the one that shows).
    pub tab: ScansTab,
    /// The severities.
    pub floor: Floor,
    /// Only the images with a fix.
    pub fixable: bool,
    /// The current row; `None` until it is moved: the first one.
    pub selected: Option<String>,
    /// The unfolded row: one at a time.
    pub unfolded: Option<Unfolded>,
    /// The unfolded lines.
    pub groups: BTreeSet<Group>,
    /// The rows on screen ([`stops`]), there while a key is handled only.
    pub stops: Vec<Stop>,
}

/// The tab that shows: the one the user went to when the cluster has it.
pub fn shown_tab(tools: ScanTools, ui: &ScansUi) -> ScansTab {
    let tabs = ScansTab::of(tools);
    tabs.iter()
        .copied()
        .find(|tab| *tab == ui.tab)
        .or(tabs.first().copied())
        .unwrap_or_default()
}

// ---------------------------------------------------------------- what is asked

/// What the page asks the host for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The namespaces picked; empty: all of them.
    pub namespaces: Vec<String>,
    /// The unfolded image: its whole report is read.
    pub image: Option<String>,
}

/// What the page needs now. `None`: it is not on screen.
pub fn wanted(ui: &UiState) -> Option<Asked> {
    (ui.screen == Screen::Scans).then(|| Asked {
        namespaces: ui.namespace.iter().map(str::to_string).collect(),
        image: match &ui.scans.unfolded {
            Some(Unfolded::Image(image)) => Some(image.clone()),
            _ => None,
        },
    })
}

/// The commands to send when the page needs `wanted` and `sent` is what was asked last (with
/// its context generation). Leaving the page stops what is read for it.
pub fn subscription(
    sent: Option<&(u64, Asked)>,
    context_gen: u64,
    wanted: Option<&Asked>,
) -> Vec<Command> {
    let Some(wanted) = wanted else {
        return sent.map(|_| Command::LeaveScans).into_iter().collect();
    };
    let sent = sent
        .filter(|(sent_gen, _)| *sent_gen == context_gen)
        .map(|(_, asked)| asked)
        .filter(|sent| sent.namespaces == wanted.namespaces);
    let mut commands = Vec::new();
    if sent.is_none() {
        commands.push(Command::AskScans {
            namespaces: wanted.namespaces.clone(),
        });
    }
    // Other namespaces forget the unfolded image: it is asked for again.
    if let Some(image) = &wanted.image
        && sent.and_then(|sent| sent.image.as_ref()) != Some(image)
    {
        commands.push(Command::OpenScan {
            image: image.clone(),
        });
    }
    commands
}

// ---------------------------------------------------------------- the lines of the page

/// A sentence, its beginning stronger.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Note {
    /// Its beginning.
    pub strong: String,
    /// The rest.
    pub text: String,
}

/// A number of a row, and how much it stands out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Num {
    /// The number; "–" when nobody knows.
    pub text: String,
    /// It is zero, or not known.
    pub quiet: bool,
}

/// The cell "With a fix" of an image.
#[derive(Debug, Clone, PartialEq)]
pub enum FixCell {
    /// "19 of 21", and the fill of its bar from 0 to 1.
    Of(String, f64),
    /// Why there is no number.
    Text(String),
}

/// An image.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRow {
    /// Its DOM key.
    pub id: String,
    /// What is unfolded with it.
    pub on: Unfolded,
    /// Its whole name.
    pub title: String,
    /// `ghcr.io/shop/`, empty without a registry.
    pub registry: String,
    /// `checkout-api`.
    pub name: String,
    /// `:2.14.3`, or the start of the digest.
    pub tag: String,
    /// The first workload that runs it.
    pub runs: String,
    /// "and 2 others".
    pub runs_more: Option<String>,
    /// Its critical ones.
    pub critical: Num,
    /// Its high ones.
    pub high: Num,
    /// What has a fix.
    pub fix: FixCell,
    /// How old its report is.
    pub age: String,
    /// It is too old to speak of now.
    pub old: bool,
    /// What is under it once unfolded.
    pub panel: Option<Box<ImagePanel>>,
}

/// A package to update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRow {
    /// Its name.
    pub name: String,
    /// Its version in the image.
    pub installed: String,
    /// The versions that settle it.
    pub fixed: String,
    /// The critical ones it settles.
    pub critical: Num,
    /// The high ones.
    pub high: Num,
    /// Its worst one.
    pub flaw: FlawId,
    /// What that one is.
    pub title: String,
}

/// The identifier of a vulnerability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlawId {
    /// `CVE-2024-6119`.
    pub id: String,
    /// Its page, on a site of the list ([`kd_api::scans::flaw_link`]).
    pub link: Option<String>,
}

/// The packages of one origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packages {
    /// "Base image", ", debian 12.5".
    pub from: Note,
    /// The packages.
    pub rows: Vec<PackageRow>,
}

/// An object a panel names: a click opens it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectRow {
    /// Its DOM key.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// Its namespace.
    pub namespace: String,
    /// Its key, when the app can open it.
    pub key: Option<ObjectKey>,
    /// What the rule says of it; empty for a workload that runs an image.
    pub says: String,
    /// The engine could not check it.
    pub unchecked: bool,
}

/// What is under an unfolded image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePanel {
    /// What a new version of it would settle.
    pub packages: Vec<Packages>,
    /// What to know beside.
    pub notes: Vec<Note>,
    /// What runs it.
    pub runs: Vec<ObjectRow>,
    /// "and 2 others".
    pub more: Option<String>,
}

/// A rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRow {
    /// Its DOM key.
    pub id: String,
    /// What is unfolded with it.
    pub on: Unfolded,
    /// Its name.
    pub name: String,
    /// Its title.
    pub title: String,
    /// "warning", "not checked", and what that means.
    pub tag: Option<(String, String)>,
    /// The first objects that break it.
    pub who: String,
    /// How many there are.
    pub objects: String,
    /// How bad it is to break it.
    pub severity: String,
    /// Who wrote it.
    pub tool: String,
    /// The objects, once unfolded.
    pub panel: Option<RulePanel>,
}

/// What is under an unfolded rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulePanel {
    /// The objects.
    pub objects: Vec<ObjectRow>,
    /// "And 14 other objects."
    pub more: Option<String>,
}

/// A folded line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    /// What it folds.
    pub group: Group,
    /// "Not read yet".
    pub title: String,
    /// How many images.
    pub count: usize,
    /// What it means.
    pub text: String,
    /// Its rows show.
    pub open: bool,
    /// "Read 7 more".
    pub more: Option<String>,
}

/// A line of the page.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// The title of a section, and how many rows it has.
    Section(String, usize),
    /// An image.
    Image(Box<ImageRow>),
    /// A rule.
    Rule(Box<RuleRow>),
    /// A folded line.
    Fold(Fold),
    /// A sentence.
    Text(String),
    /// What was not read, and the button that reads on.
    Left(String, Option<String>),
}

/// Something that was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GapText {
    /// What, and where.
    pub what: String,
    /// Why.
    pub why: String,
    /// The command that says the same.
    pub command: Option<String>,
}

/// The page in words.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The tab.
    pub tab: ScansTab,
    /// The answer in one sentence.
    pub lede: String,
    /// The sentences under it.
    pub facts: Vec<String>,
    /// What was not read.
    pub gaps: Vec<GapText>,
    /// The lines.
    pub lines: Vec<Line>,
    /// What the page does not say.
    pub limits: Vec<String>,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// The cluster has no tool, or did not say: a title and a sentence.
    Nothing(String, String),
    /// The page.
    Page(Box<Page>),
}

impl Shown {
    /// The page, when there is one.
    pub fn page(self) -> Option<Page> {
        match self {
            Shown::Page(page) => Some(*page),
            Shown::Nothing(..) => None,
        }
    }
}

// ---------------------------------------------------------------- words

fn number(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

/// What the page shows for `report`. `None`: the first reading is not over.
pub fn page(
    catalog: &Catalog,
    report: &ScansReport,
    ui: &ScansUi,
    now: UnixMillis,
) -> Option<Shown> {
    let words = Words {
        catalog,
        now,
        all: false,
    };
    words.shown(report, ui)
}

/// The words of the page and of the tab.
struct Words<'a> {
    catalog: &'a Catalog,
    now: UnixMillis,
    /// Every row is unfolded: the page is copied.
    all: bool,
}

impl Words<'_> {
    fn shown(&self, report: &ScansReport, ui: &ScansUi) -> Option<Shown> {
        if !report.tools.any() {
            let note = if report.tools_unknown {
                keys::TOOLS_UNKNOWN
            } else {
                keys::EMPTY_NOTE
            };
            return (!report.reading)
                .then(|| Shown::Nothing(self.text(keys::EMPTY), self.text(note)));
        }
        report.read_at?;
        let tab = shown_tab(report.tools, ui);
        let gaps = report
            .gaps
            .iter()
            .filter(|gap| (gap.read == ScanRead::Images) == (tab == ScansTab::Images))
            .map(|gap| self.gap(gap))
            .collect();
        let page = match tab {
            ScansTab::Images => Page {
                tab,
                lede: self.images_lede(report),
                facts: self.images_facts(report),
                gaps,
                lines: self.images(report, ui),
                limits: self.images_limits(report),
            },
            ScansTab::Rules => Page {
                tab,
                lede: self.rules_lede(report),
                facts: self.rules_facts(report),
                gaps,
                lines: self.rules(report, ui),
                limits: self.rules_limits(report),
            },
        };
        Some(Shown::Page(Box::new(page)))
    }

    fn text(&self, key: &str) -> String {
        self.catalog.text(key)
    }

    fn with(&self, key: &str, values: &[(&str, &str)]) -> String {
        self.catalog.text_with(key, values)
    }

    fn counted(&self, key: &str, count: u32, values: &[(&str, &str)]) -> String {
        self.catalog.text_count(key, u64::from(count), values)
    }

    /// "and 3 others".
    fn others(&self, count: usize) -> Option<String> {
        (count > 0).then(|| {
            self.catalog
                .text_count(kd_catalog::rights::keys::OTHERS, number(count), &[])
        })
    }

    fn num(&self, count: u32) -> Num {
        Num {
            text: self.catalog.count(u64::from(count)),
            quiet: count == 0,
        }
    }

    /// Why something was not read.
    fn why(&self, why: GapWhy, user: Option<&str>) -> String {
        match (why, user) {
            (GapWhy::Forbidden, Some(user)) => {
                self.with(why_keys::WHY_REFUSED, &[(param::USER, &safe(user))])
            }
            (GapWhy::Forbidden, None) => self.text(why_keys::WHY_NO_RIGHT),
            (GapWhy::TooMuch, _) => self.text(why_keys::WHY_TOO_MUCH),
            (GapWhy::Timeout, _) => self.text(why_keys::WHY_TIMEOUT),
            (GapWhy::Failed, _) => self.text(why_keys::WHY_FAILED),
        }
    }

    fn gap(&self, gap: &ScanGap) -> GapText {
        let what = self.text(match gap.read {
            ScanRead::Images => keys::GAP_IMAGES,
            ScanRead::Checks => keys::GAP_CHECKS,
            ScanRead::Policies => keys::GAP_POLICIES,
        });
        let why = self.why(gap.why, gap.user.as_deref());
        GapText {
            what,
            why: match &gap.namespace {
                Some(namespace) => {
                    let place = self.with(keys::GAP_IN, &[("namespace", &safe(namespace))]);
                    format!("{place} {why}")
                }
                None => why,
            },
            command: gap.command.as_deref().map(safe),
        }
    }

    /// "4 critical, 17 high, 41 medium": those there are, the worst first.
    fn few(&self, counts: &FlawCounts) -> Vec<String> {
        FlawSeverity::ALL
            .into_iter()
            .filter(|severity| counts.of(*severity) > 0)
            .map(|severity| {
                let key = match severity {
                    FlawSeverity::Critical => keys::FEW_CRITICAL,
                    FlawSeverity::High => keys::FEW_HIGH,
                    FlawSeverity::Medium => keys::FEW_MEDIUM,
                    FlawSeverity::Low => keys::FEW_LOW,
                    FlawSeverity::Unknown => keys::FEW_UNKNOWN,
                };
                self.counted(key, counts.of(severity), &[])
            })
            .collect()
    }

    fn severity(&self, severity: FlawSeverity) -> String {
        self.text(match severity {
            FlawSeverity::Critical => keys::SEVERITY_CRITICAL,
            FlawSeverity::High => keys::SEVERITY_HIGH,
            FlawSeverity::Medium => keys::SEVERITY_MEDIUM,
            FlawSeverity::Low => keys::SEVERITY_LOW,
            FlawSeverity::Unknown => keys::SEVERITY_UNKNOWN,
        })
    }

    /// Whether what was written at `at` is too old to speak of now.
    fn is_old(&self, at: Option<UnixMillis>) -> bool {
        at.is_some_and(|at| self.now.saturating_sub(at) > SCAN_OLD_MS)
    }

    // ------------------------------------------------------------ the images

    fn images_lede(&self, report: &ScansReport) -> String {
        let known: Vec<&FlawCounts> = report
            .images
            .iter()
            .filter_map(|image| image.counts.as_ref())
            .collect();
        if known.is_empty() {
            let refused = report.gaps.iter().any(|gap| gap.read == ScanRead::Images);
            return self.text(match report.images.is_empty() {
                _ if refused => keys::LEDE_UNREADABLE,
                true => keys::LEDE_NO_IMAGE,
                false => keys::LEDE_NO_REPORT,
            });
        }
        let read = report.images.iter().filter_map(|image| {
            let fixes = image.fixes.as_ref()?;
            (fixes.counts.serious() > 0).then_some(&fixes.fixable)
        });
        let (mut fixable, mut images, mut any) = (FlawCounts::default(), 0u32, false);
        for own in read {
            any = true;
            if own.serious() > 0 {
                images = images.saturating_add(1);
                fixable.critical = fixable.critical.saturating_add(own.critical);
                fixable.high = fixable.high.saturating_add(own.high);
            }
        }
        if images > 0 {
            let amount = self.amount(&fixable);
            return self.counted(keys::LEDE_FIX, images, &[("amount", &amount)]);
        }
        let serious = known.iter().filter(|counts| counts.serious() > 0).count();
        match (any, serious) {
            (_, 0) => self.text(keys::LEDE_MINOR),
            (true, _) => self.text(keys::LEDE_NO_FIX),
            (false, count) => self
                .catalog
                .text_count(keys::LEDE_SERIOUS, number(count), &[]),
        }
    }

    /// "14 critical vulnerabilities and 130 high".
    fn amount(&self, counts: &FlawCounts) -> String {
        match (counts.critical, counts.high) {
            (0, high) => self.counted(keys::AMOUNT_HIGH, high, &[]),
            (critical, 0) => self.counted(keys::AMOUNT_CRITICAL, critical, &[]),
            (critical, high) => {
                let high = self.counted(keys::FEW_HIGH, high, &[]);
                self.counted(keys::AMOUNT_BOTH, critical, &[("high", &high)])
            }
        }
    }

    fn images_facts(&self, report: &ScansReport) -> Vec<String> {
        if report.images.is_empty() {
            return Vec::new();
        }
        let mut facts = vec![if report.blind {
            self.text(keys::FACT_BLIND)
        } else {
            self.counted(keys::FACT_RUN, report.images_total, &[])
        }];
        // Those of a list that was not read are not among them: the gap says it.
        let unscanned = report.images.iter().filter(|image| {
            let group = Group::of(image, &report.gaps, Floor::All, false);
            group == Some(Group::Unscanned)
        });
        let unscanned = u32::try_from(unscanned.count()).unwrap_or(u32::MAX);
        for (key, count) in [
            (keys::FACT_WHOLE, report.images_read.read),
            (keys::FACT_LEFT, report.images_read.left()),
            (keys::FACT_UNSCANNED, unscanned),
        ] {
            if count > 0 {
                facts.push(self.counted(key, count, &[]));
            }
        }
        facts
    }

    fn images(&self, report: &ScansReport, ui: &ScansUi) -> Vec<Line> {
        let of = |group: Group| -> Vec<&ImageScan> {
            report
                .images
                .iter()
                .filter(|image| Group::of(image, &report.gaps, ui.floor, ui.fixable) == Some(group))
                .collect()
        };
        let row = |image: &ImageScan| Line::Image(Box::new(self.image(image, report, ui)));
        let mut lines = Vec::new();
        let first = of(Group::Fixable);
        if !first.is_empty() {
            lines.push(Line::Section(self.text(keys::FIXABLE), first.len()));
            lines.extend(first.into_iter().map(row));
        } else if (ui.fixable || ui.floor != Floor::All) && report.images_read.read > 0 {
            lines.push(Line::Text(self.text(keys::NO_IMAGE_LEFT)));
        }
        for group in Group::FOLDED {
            let images = of(group);
            if images.is_empty() {
                continue;
            }
            let open = ui.groups.contains(&group);
            let (title, text) = match group {
                Group::Unread => (keys::FOLD_UNREAD, keys::FOLD_UNREAD_TEXT),
                Group::NoFix if ui.floor == Floor::Critical => {
                    (keys::FOLD_NO_FIX, keys::FOLD_NO_FIX_CRITICAL)
                }
                Group::NoFix | Group::Fixable => (keys::FOLD_NO_FIX, keys::FOLD_NO_FIX_TEXT),
                Group::Minor => (keys::FOLD_MINOR, keys::FOLD_MINOR_TEXT),
                Group::Empty => (keys::FOLD_EMPTY, keys::FOLD_EMPTY_TEXT),
                Group::Unscanned => (keys::FOLD_UNSCANNED, keys::FOLD_UNSCANNED_TEXT),
                Group::Refused => (keys::FOLD_REFUSED, keys::FOLD_REFUSED_TEXT),
            };
            let left = report.images_read.left().min(MORE_IMAGES);
            lines.push(Line::Fold(Fold {
                group,
                title: self.text(title),
                count: images.len(),
                text: self.text(text),
                open,
                more: (group == Group::Unread && left > 0 && !report.reading_whole)
                    .then(|| self.counted(keys::READ_MORE, left, &[])),
            }));
            if open {
                lines.extend(images.into_iter().map(row));
            }
        }
        lines
    }

    fn image(&self, image: &ImageScan, report: &ScansReport, ui: &ScansUi) -> ImageRow {
        let on = Unfolded::Image(image.image.clone());
        let title = safe(&image.image);
        let (registry, name, tag) = split(&title);
        let num = |own: fn(&FlawCounts) -> u32| match &image.counts {
            Some(counts) => self.num(own(counts)),
            None => Num {
                text: "–".to_string(),
                quiet: true,
            },
        };
        let open = self.all || ui.unfolded.as_ref() == Some(&on);
        ImageRow {
            id: on.id(),
            title: title.clone(),
            registry,
            name,
            tag,
            runs: image
                .runs
                .first()
                .map(|run| safe(&run.name))
                .unwrap_or_default(),
            runs_more: self.others((image.workloads as usize).saturating_sub(1)),
            critical: num(|counts| counts.critical),
            high: num(|counts| counts.high),
            fix: self.fix(image, report, ui.floor),
            age: image
                .scanned_at
                .map(|at| self.catalog.age(at, self.now))
                .unwrap_or_default(),
            old: image.doubt == Some(ScanDoubt::Old),
            panel: open.then(|| Box::new(self.image_panel(image, report, ui.floor))),
            on,
        }
    }

    fn fix(&self, image: &ImageScan, report: &ScansReport, floor: Floor) -> FixCell {
        let text = |key: &str| FixCell::Text(self.text(key));
        let Some(counts) = &image.counts else {
            return text(match image.doubt {
                Some(ScanDoubt::ImageChanged) => keys::CELL_CHANGED,
                _ if is_refused(image, &report.gaps) => keys::CELL_UNREAD,
                _ => keys::CELL_NONE,
            });
        };
        match &image.fixes {
            Some(fixes) => {
                // Nothing critical nor high: what is left counts.
                let (fixed, total) = match floor.first(&fixes.counts) {
                    0 => (fixes.fixable.total(), fixes.counts.total()),
                    first => (floor.first(&fixes.fixable), first),
                };
                if total == 0 {
                    return FixCell::Text(String::new());
                }
                let values = [fixed, total].map(|count| self.catalog.count(u64::from(count)));
                FixCell::Of(
                    self.with(keys::OF, &[("fixed", &values[0]), ("total", &values[1])]),
                    f64::from(fixed) / f64::from(total),
                )
            }
            None if image.unreadable.is_some() => text(keys::CELL_FAILED),
            None if counts.total() == 0 => FixCell::Text(String::new()),
            None if report.reading_whole && counts.serious() > 0 => text(keys::CELL_READING),
            None => text(keys::CELL_UNREAD),
        }
    }

    fn image_panel(&self, image: &ImageScan, report: &ScansReport, floor: Floor) -> ImagePanel {
        let on = Unfolded::Image(image.image.clone());
        let mut notes = Vec::new();
        let packages = match (&image.counts, &image.fixes) {
            (None, _) => {
                notes.push(if is_refused(image, &report.gaps) {
                    self.refused()
                } else {
                    self.unscanned(image.doubt == Some(ScanDoubt::ImageChanged))
                });
                Vec::new()
            }
            (Some(_), Some(fixes)) => self.packages(fixes, floor, &mut notes),
            (Some(counts), None) => {
                if counts.total() > 0 {
                    notes.push(plain(match image.unreadable {
                        Some(why) => {
                            let what = self.text(keys::WHOLE_FAILED);
                            format!("{what} {}", self.why(why, None))
                        }
                        None => self.text(keys::WHOLE_READING),
                    }));
                }
                notes.push(self.counts(counts));
                Vec::new()
            }
        };
        if image.doubt == Some(ScanDoubt::Old) {
            notes.push(plain(self.text(keys::OLD_TITLE)));
        }
        let runs: Vec<ObjectRow> = image
            .runs
            .iter()
            .map(|run| ObjectRow {
                id: format!("{}/{}/{}/{}", on.id(), run.kind, run.namespace, run.name),
                name: safe(&run.name),
                kind: safe(&run.kind),
                namespace: safe(&run.namespace),
                key: run.key.clone(),
                says: String::new(),
                unchecked: false,
            })
            .collect();
        // Without the Pods, nothing says what runs it.
        let more = (image.workloads as usize).saturating_sub(runs.len());
        ImagePanel {
            packages,
            notes,
            runs: if report.blind { Vec::new() } else { runs },
            more: self.others(more),
        }
    }

    /// An image nothing is known of: `changed` when its report is about another one.
    fn unscanned(&self, changed: bool) -> Note {
        let (strong, text) = if changed {
            (keys::CHANGED, keys::CHANGED_TEXT)
        } else {
            (keys::NO_REPORT, keys::NO_REPORT_TEXT)
        };
        Note {
            strong: self.text(strong),
            text: self.text(text),
        }
    }

    /// The list of the reports was not read.
    fn refused(&self) -> Note {
        Note {
            strong: self.text(keys::REFUSED),
            text: self.text(keys::REFUSED_TEXT),
        }
    }

    /// "In all: 4 critical, 17 high, 41 medium."
    fn counts(&self, counts: &FlawCounts) -> Note {
        plain(match self.few(counts) {
            few if few.is_empty() => self.text(keys::NOTHING),
            few => self.with(keys::ALL_COUNTS, &[("counts", &few.join(", "))]),
        })
    }

    /// The packages to update, by origin: those that settle a serious one, or all of them when
    /// there is none.
    fn packages(&self, fixes: &ImageFixes, floor: Floor, notes: &mut Vec<Note>) -> Vec<Packages> {
        let serious = floor.first(&fixes.fixable) > 0;
        let kept = |update: &&PackageUpdate| !serious || floor.first(&update.counts) > 0;
        let from = |place: FlawPlace| match place {
            FlawPlace::System => Note {
                strong: self.text(keys::FROM_BASE),
                text: match fixes.system.name.as_str() {
                    "" => String::new(),
                    system => format!(", {}", safe(system)),
                },
            },
            FlawPlace::Application => Note {
                strong: self.text(keys::FROM_APP),
                text: String::new(),
            },
            FlawPlace::Unknown => Note {
                strong: self.text(keys::FROM_UNKNOWN),
                text: String::new(),
            },
        };
        let packages: Vec<Packages> = [
            FlawPlace::System,
            FlawPlace::Application,
            FlawPlace::Unknown,
        ]
        .into_iter()
        .map(|place| Packages {
            from: from(place),
            rows: fixes
                .updates
                .iter()
                .filter(|update| update.place == place)
                .filter(kept)
                .map(|update| self.package(update))
                .collect(),
        })
        .filter(|packages| !packages.rows.is_empty())
        .collect();
        let shown: usize = packages.iter().map(|own| own.rows.len()).sum();
        let hidden = u32::try_from(fixes.updates.len() - shown).unwrap_or(u32::MAX);
        let hidden = hidden.saturating_add(fixes.more);
        if shown == 0 && fixes.counts.total() > 0 {
            notes.push(plain(self.text(keys::NO_FIX)));
        }
        if hidden > 0 {
            notes.push(plain(self.counted(keys::MORE_PACKAGES, hidden, &[])));
        }
        if fixes.system.ended {
            let system = safe(&fixes.system.name);
            notes.push(Note {
                strong: self.with(keys::ENDED, &[("system", &system)]),
                text: self.text(keys::ENDED_TEXT),
            });
        }
        notes.push(self.counts(&fixes.counts));
        packages
    }

    fn package(&self, update: &PackageUpdate) -> PackageRow {
        PackageRow {
            name: safe(&update.package),
            installed: safe(&update.installed),
            fixed: safe(&update.fixed.join(", ")),
            critical: self.num(update.counts.critical),
            high: self.num(update.counts.high),
            flaw: FlawId {
                id: safe(&update.worst.id),
                link: update.worst.link.clone(),
            },
            title: safe(&update.worst.title),
        }
    }

    fn images_limits(&self, report: &ScansReport) -> Vec<String> {
        let shown = u32::try_from(report.images.len()).unwrap_or(u32::MAX);
        let mut limits = Vec::new();
        for (key, count) in [
            (keys::LIMIT_ROWS, report.images_total.saturating_sub(shown)),
            (keys::LIMIT_IDLE, report.idle),
        ] {
            if count > 0 {
                limits.push(self.counted(key, count, &[]));
            }
        }
        limits.insert(0, self.with(keys::LIMIT_FROM, &[("tools", TRIVY_OPERATOR)]));
        limits.push(self.text(keys::LIMIT_OLD));
        limits.push(self.text(keys::LIMIT_TAG));
        limits
    }

    // ------------------------------------------------------------ the rules

    fn rules_lede(&self, report: &ScansReport) -> String {
        let broken = |rule: &&RuleScan| rule.outcome != RuleOutcome::Error;
        let policies: Vec<&RuleScan> = report
            .rules
            .iter()
            .filter(|rule| rule.source != RuleSource::Trivy)
            .filter(broken)
            .collect();
        if !policies.is_empty() {
            let count = number(policies.len());
            let rules = self.catalog.text_count(keys::LEDE_POLICIES, count, &[]);
            // An object that breaks two of them counts once, so all of them must be there.
            let whole = policies
                .iter()
                .all(|rule| rule.total as usize <= rule.objects.len());
            if !whole {
                return rules;
            }
            let objects: HashSet<(&str, Option<&str>, &str)> = policies
                .iter()
                .flat_map(|rule| &rule.objects)
                .filter(|object| object.outcome != RuleOutcome::Error)
                .map(|object| (&*object.kind, object.namespace.as_deref(), &*object.name))
                .collect();
            let count = number(objects.len());
            return self
                .catalog
                .text_count(keys::LEDE_BY, count, &[("rules", &rules)]);
        }
        let checks = report.rules.iter().filter(broken).count();
        if checks > 0 {
            return self
                .catalog
                .text_count(keys::LEDE_CHECKS, number(checks), &[]);
        }
        let refused = report.gaps.iter().any(|gap| gap.read != ScanRead::Images);
        self.text(if refused || report.rules_lost.is_some() {
            keys::LEDE_RULES_UNREADABLE
        } else {
            keys::LEDE_NO_RULE
        })
    }

    fn rules_facts(&self, report: &ScansReport) -> Vec<String> {
        let mut facts = Vec::new();
        if report.rules_read.left() > 0 {
            let values = [report.rules_read.read, report.rules_read.total]
                .map(|count| self.catalog.count(u64::from(count)));
            let values = [("read", &*values[0]), ("total", &*values[1])];
            facts.push(self.with(keys::FACT_RULES, &values));
        }
        if let Some(lost) = &report.rules_lost {
            facts.push(self.counted(keys::RULES_LOST, lost.count, &[]));
            facts.push(self.why(lost.why, None));
        }
        facts
    }

    fn rules(&self, report: &ScansReport, ui: &ScansUi) -> Vec<Line> {
        let mut lines = Vec::new();
        for (title, trivy) in [(keys::SEC_POLICIES, false), (keys::SEC_CHECKS, true)] {
            let rules: Vec<&RuleScan> = report
                .rules
                .iter()
                .filter(|rule| (rule.source == RuleSource::Trivy) == trivy)
                .filter(|rule| ui.floor.keeps(rule.severity))
                .collect();
            if !rules.is_empty() {
                lines.push(Line::Section(self.text(title), rules.len()));
                let rows = rules.into_iter().map(|rule| self.rule(rule, ui));
                lines.extend(rows.map(|row| Line::Rule(Box::new(row))));
            }
        }
        if lines.is_empty() && !report.rules.is_empty() {
            lines.push(Line::Text(self.text(keys::NO_RULE_LEFT)));
        }
        let left = report.rules_read.left();
        if left > 0 {
            let more = (!report.reading_whole).then(|| self.text(keys::READ_NEXT));
            lines.push(Line::Left(self.counted(keys::RULES_LEFT, left, &[]), more));
        }
        lines
    }

    fn rule(&self, rule: &RuleScan, ui: &ScansUi) -> RuleRow {
        let on = Unfolded::Rule(rule.source.clone(), rule.policy.clone());
        let names: Vec<String> = rule
            .objects
            .iter()
            .take(MAX_NAMES)
            .map(|object| safe(&object.name))
            .collect();
        let rest = (rule.total as usize) > names.len();
        let open = self.all || ui.unfolded.as_ref() == Some(&on);
        RuleRow {
            id: on.id(),
            name: safe(&rule.policy),
            title: safe(&rule.title),
            tag: self.outcome(rule.outcome),
            who: names.join(", ") + if rest { "…" } else { "" },
            objects: self.catalog.count(u64::from(rule.total)),
            severity: self.severity(rule.severity),
            tool: tool(&rule.source),
            panel: open.then(|| self.rule_panel(rule, &on)),
            on,
        }
    }

    /// The tag of a rule that is not plainly broken, and what it means.
    fn outcome(&self, outcome: RuleOutcome) -> Option<(String, String)> {
        let (tag, title) = match outcome {
            RuleOutcome::Fail => return None,
            RuleOutcome::Warn => (keys::WARNS, keys::WARNS_TITLE),
            RuleOutcome::Error => (keys::UNCHECKED, keys::UNCHECKED_TITLE),
        };
        Some((self.text(tag), self.text(title)))
    }

    fn rule_panel(&self, rule: &RuleScan, on: &Unfolded) -> RulePanel {
        let row = |object: &RuleObject| {
            let namespace = object.namespace.as_deref().unwrap_or_default();
            ObjectRow {
                id: format!("{}/{}/{namespace}/{}", on.id(), object.kind, object.name),
                name: safe(&object.name),
                kind: safe(&object.kind),
                namespace: safe(namespace),
                key: object.key.clone(),
                says: safe(&object.message),
                unchecked: object.outcome == RuleOutcome::Error,
            }
        };
        let more = (rule.total as usize).saturating_sub(rule.objects.len());
        RulePanel {
            objects: rule.objects.iter().map(row).collect(),
            more: (more > 0).then(|| {
                self.catalog
                    .text_count(keys::MORE_OBJECTS, number(more), &[])
            }),
        }
    }

    fn rules_limits(&self, report: &ScansReport) -> Vec<String> {
        let mut tools: Vec<String> = report
            .rules
            .iter()
            .filter(|rule| rule.source != RuleSource::Trivy)
            .map(|rule| tool(&rule.source))
            .filter(|tool| tool != "–")
            .collect::<BTreeSet<String>>()
            .into_iter()
            .collect();
        if report.tools.checks {
            tools.push(TRIVY_OPERATOR.to_string());
        }
        let mut limits = Vec::new();
        if !tools.is_empty() {
            limits.push(self.with(keys::LIMIT_FROM, &[("tools", &tools.join(", "))]));
        }
        limits.push(self.text(keys::LIMIT_LISTED));
        if report.idle > 0 {
            limits.push(self.counted(keys::LIMIT_IDLE, report.idle, &[]));
        }
        limits
    }
}

/// The name of the tool that writes about the images. Never translated.
const TRIVY_OPERATOR: &str = "Trivy Operator";

/// Who wrote a rule, as people write it: `kyverno` is Kyverno.
fn tool(source: &RuleSource) -> String {
    let engine = match source {
        RuleSource::Trivy => return "Trivy".to_string(),
        RuleSource::Policy(engine) => safe(engine),
    };
    let mut letters = engine.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => "–".to_string(),
    }
}

fn plain(text: String) -> Note {
    Note {
        strong: String::new(),
        text,
    }
}

/// `ghcr.io/shop/api:2.14.3` as its registry, its name and its tag. A digest is cut: the row
/// has the whole name as its tooltip.
fn split(image: &str) -> (String, String, String) {
    let at = image.rfind('/').map_or(0, |at| at + 1);
    // `localhost:5000/api@sha256:…`: the tag is after the last `/`.
    let (registry, rest) = match image.find('@') {
        Some(digest) if at > digest => ("", image),
        _ => image.split_at(at),
    };
    let end = rest.find([':', '@']).unwrap_or(rest.len());
    let (name, tag) = rest.split_at(end);
    let digest = tag.find('@').map_or(tag.len(), |digest| digest + DIGEST);
    let tag = match tag.get(..digest) {
        Some(cut) if cut.len() < tag.len() => format!("{cut}…"),
        _ => tag.to_string(),
    };
    (registry.to_string(), name.to_string(), tag)
}

// ---------------------------------------------------------------- the clicks and the keys

/// A row the keyboard moves through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// Its DOM key.
    pub id: String,
    /// The row it is inside of.
    pub parent: Option<Unfolded>,
    /// Whether it is unfolded; `None`: it has nothing to unfold.
    pub open: Option<bool>,
    /// What it is.
    pub on: StopOn,
}

/// What a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopOn {
    /// It unfolds.
    Row(Unfolded),
    /// It shows the rows of a group.
    Group(Group),
    /// It opens an object.
    Object(ObjectKey),
}

/// The rows of `page`, for the keyboard.
pub fn stops(page: &Page) -> Vec<Stop> {
    let mut stops = Vec::new();
    for line in &page.lines {
        let (id, on, objects) = match line {
            Line::Image(row) => {
                let runs = row.panel.as_ref().map(|panel| &panel.runs);
                (&row.id, &row.on, runs)
            }
            Line::Rule(row) => {
                let objects = row.panel.as_ref().map(|panel| &panel.objects);
                (&row.id, &row.on, objects)
            }
            Line::Fold(fold) => {
                stops.push(Stop {
                    id: fold.group.id().to_string(),
                    parent: None,
                    open: Some(fold.open),
                    on: StopOn::Group(fold.group),
                });
                continue;
            }
            Line::Section(..) | Line::Text(_) | Line::Left(..) => continue,
        };
        stops.push(Stop {
            id: id.clone(),
            parent: None,
            open: Some(objects.is_some()),
            on: StopOn::Row(on.clone()),
        });
        for object in objects.into_iter().flatten() {
            if let Some(key) = &object.key {
                stops.push(Stop {
                    id: object.id.clone(),
                    parent: Some(on.clone()),
                    open: None,
                    on: StopOn::Object(key.clone()),
                });
            }
        }
    }
    stops
}

fn current(stops: &[Stop], selected: Option<&String>) -> usize {
    selected
        .and_then(|selected| stops.iter().position(|stop| stop.id == *selected))
        .unwrap_or(0)
}

/// The DOM key of the current row of `page`.
pub fn current_id(page: &Page, ui: &ScansUi) -> Option<String> {
    let stops = stops(page);
    let at = current(&stops, ui.selected.as_ref());
    stops.get(at).map(|stop| stop.id.clone())
}

/// Shows a tab.
pub fn set_tab(ui: &mut UiState, tab: ScansTab) {
    if ui.scans.tab != tab {
        ui.scans.tab = tab;
        ui.scans.selected = None;
        ui.scans.unfolded = None;
        // "Copied" was about the other tab.
        ui.live.copied = None;
    }
}

/// Keeps the severities of `floor`.
pub fn set_floor(ui: &mut UiState, floor: Floor) {
    ui.scans.floor = floor;
    ui.live.copied = None;
}

/// Keeps the images with a fix, or all of them again.
pub fn toggle_fixable(ui: &mut UiState) {
    ui.scans.fixable = !ui.scans.fixable;
    ui.live.copied = None;
}

/// Unfolds the row `on`, or folds it. It becomes the current one.
pub fn toggle_row(ui: &mut UiState, on: &Unfolded) {
    ui.scans.selected = Some(on.id());
    ui.scans.unfolded = (ui.scans.unfolded.as_ref() != Some(on)).then(|| on.clone());
}

/// Shows the rows of a group, or folds them. Its line becomes the current one.
pub fn toggle_group(ui: &mut UiState, group: Group) {
    ui.scans.selected = Some(group.id().to_string());
    if !ui.scans.groups.remove(&group) {
        ui.scans.groups.insert(group);
    }
}

/// Opens an object the row `id` names: a workload on what the scanners say of it. ⌘[ comes
/// back.
pub fn open(ui: &mut UiState, id: &str, key: ObjectKey, kinds: &KindList) -> Vec<Effect> {
    ui.scans.selected = Some(id.to_string());
    let list = crate::palette::list_screen(&key, kinds);
    let tab = if DetailTab::has_scans(key.kind) {
        DetailTab::Scans
    } else {
        DetailTab::Overview
    };
    crate::drawer::open_object(ui, list, key, tab)
}

fn send(command: Command) -> Vec<Effect> {
    vec![Effect::Send {
        // Not a command of a list: it carries the generation of the Pods, as the
        // subscriptions do.
        table: TableId::Pods,
        command,
    }]
}

/// Reads the reports again.
pub fn refresh() -> Vec<Effect> {
    send(Command::RefreshScans)
}

/// Reads the next whole reports of the tab.
pub fn read_more(tab: ScansTab) -> Vec<Effect> {
    send(Command::ReadMoreScans {
        part: match tab {
            ScansTab::Images => ScanPart::Images,
            ScansTab::Rules => ScanPart::Rules,
        },
    })
}

/// The tab of a digit key, by the character it produces or by its place (AZERTY).
pub fn tab_key(input: &KeyInput) -> Option<ScansTab> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => text.parse::<u8>().ok(),
        _ => None,
    };
    match produced.or(input.digit)? {
        1 => Some(ScansTab::Images),
        2 => Some(ScansTab::Rules),
        _ => None,
    }
}

/// Keys while the page has the focus (see the module documentation).
pub fn list_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    if input.is(&KeyName::Escape) {
        if ui.detail.is_some() {
            return KeyOutcome::handled(crate::keys::close_detail(ui));
        }
        return KeyOutcome::ignored();
    }
    if let Some(tab) = tab_key(input) {
        set_tab(ui, tab);
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("r") {
        return KeyOutcome::handled(refresh());
    }
    if input.is_char("f") {
        toggle_fixable(ui);
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("y") {
        return KeyOutcome::handled(vec![Effect::CopyScans]);
    }
    let stops = std::mem::take(&mut ui.scans.stops);
    let at = current(&stops, ui.scans.selected.as_ref());
    let stop = stops.get(at);
    if input.is(&KeyName::Enter) || input.is_char("d") {
        let Some(stop) = stop else {
            return KeyOutcome::ignored();
        };
        return match &stop.on {
            StopOn::Object(key) => KeyOutcome::handled(open(ui, &stop.id, key.clone(), cx.kinds)),
            _ => {
                toggle(ui, stop);
                KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
            }
        };
    }
    if input.is(&KeyName::ArrowRight) || input.is(&KeyName::ArrowLeft) {
        let unfold = input.is(&KeyName::ArrowRight);
        return KeyOutcome::handled(match stop {
            Some(stop) if stop.open == Some(!unfold) => {
                toggle(ui, stop);
                vec![Effect::RevealIssue(stop.id.clone())]
            }
            // ← inside of a row folds that one.
            Some(Stop {
                parent: Some(parent),
                ..
            }) if !unfold => {
                toggle_row(ui, parent);
                vec![Effect::RevealIssue(parent.id())]
            }
            _ => Vec::new(),
        });
    }
    let last = stops.len().saturating_sub(1);
    let target = if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        at + 1
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        at.saturating_sub(1)
    } else if input.is(&KeyName::PageDown) {
        at + PAGE
    } else if input.is(&KeyName::PageUp) {
        at.saturating_sub(PAGE)
    } else if input.is(&KeyName::Home) {
        0
    } else if input.is(&KeyName::End) {
        last
    } else {
        return KeyOutcome::ignored();
    };
    let Some(stop) = stops.get(target.min(last)) else {
        return KeyOutcome::handled(Vec::new());
    };
    ui.scans.selected = Some(stop.id.clone());
    KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
}

/// Unfolds a row or a group, or folds it.
fn toggle(ui: &mut UiState, stop: &Stop) {
    match &stop.on {
        StopOn::Row(on) => toggle_row(ui, on),
        StopOn::Group(group) => toggle_group(ui, *group),
        StopOn::Object(_) => {}
    }
}

#[cfg(test)]
mod tests;
