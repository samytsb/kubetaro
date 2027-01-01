//! The page "Compliance" (X11 to X20 of `docs/behaviour.md`), without drawing: its tabs, its
//! filters, what it asks the host, its lines with their words, its current row and its keys. It
//! is drawn by [`crate::ui::compliance`]. A rule opened is in [`rule`], what can be changed in
//! it in [`order`], the Markdown of the page in [`copy`].
//!
//! The core reads the rules and who breaks them ([`kd_api::compliance`]); the page puts them in
//! words ([`page`]). A rule nobody has checked is never said to be respected: it has a section
//! of its own, with why. Violations and objects are never added.
//!
//! # Keys, while the page has the focus
//!
//! `1` and `2` the tabs, `j` `k` and the arrows the rows, Enter opens a rule and unfolds a
//! workload, → unfolds and ← folds, `y` copies the page, `r` reads again.

pub mod copy;
pub mod order;
pub mod rule;

use std::collections::{BTreeSet, HashMap};

use kd_api::compliance::{
    ComplianceGap, ComplianceRead, ComplianceReport, Debt, Debtor, PolicyDoes, PolicyEngine,
    PolicyFamily, PolicyFinding, PolicyHealth, PolicyMode, PolicyRule, PolicyStance, PolicyTool,
    PolicyUnknown, is_policy,
};
use kd_api::detail::DetailTab;
use kd_api::resources::{KindList, ResourceId};
use kd_api::scans::{RuleObject, RuleOutcome, RuleScan, RuleSource, ScanTools};
use kd_api::view::TableId;
use kd_api::{Command, Kind, ObjectKey, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::compliance::keys;
use kd_catalog::scans::keys as scan_keys;

use crate::keys::{Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome};
use crate::scans::{GapText, Num, ObjectRow, Words, safe, tool};
use crate::state::{Screen, UiState};

/// How many rows a page key moves by.
const PAGE: usize = 10;

/// Most names of a cell: the others are counted.
const MAX_NAMES: usize = 3;

// ---------------------------------------------------------------- what the UI owns

/// The tabs of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComplianceTab {
    /// The rules.
    #[default]
    Rules,
    /// Who breaks them, by namespace.
    Who,
}

impl ComplianceTab {
    /// Both, in order (keys `1` and `2`).
    pub const ALL: [ComplianceTab; 2] = [ComplianceTab::Rules, ComplianceTab::Who];

    /// Its title.
    pub fn key(self) -> &'static str {
        match self {
            ComplianceTab::Rules => keys::TAB_RULES,
            ComplianceTab::Who => keys::TAB_WHO,
        }
    }
}

/// The modes the page keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keep {
    /// All of them, and what has none.
    #[default]
    All,
    /// One: that of the strongest part of a rule.
    Mode(PolicyMode),
}

impl Keep {
    /// Every one, in order.
    pub const ALL: [Keep; 4] = [
        Keep::All,
        Keep::Mode(PolicyMode::Block),
        Keep::Mode(PolicyMode::Warn),
        Keep::Mode(PolicyMode::Observe),
    ];

    /// Its text.
    pub fn key(self) -> &'static str {
        match self {
            Keep::All => keys::KEEP_ALL,
            Keep::Mode(PolicyMode::Block) => keys::KEEP_BLOCK,
            Keep::Mode(PolicyMode::Warn) => keys::KEEP_WARN,
            Keep::Mode(PolicyMode::Observe) => keys::KEEP_OBSERVE,
        }
    }

    fn keeps(self, stance: &PolicyStance) -> bool {
        match self {
            Keep::All => true,
            Keep::Mode(mode) => stance.strongest() == Some(mode),
        }
    }
}

/// What is folded at the end of the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// The rules that change, create or delete objects: nothing to respect.
    Changes,
    /// The checks of Trivy.
    Checks,
    /// The rules of another engine: only its reports say them.
    Others,
}

impl Group {
    /// Its DOM key.
    pub fn id(self) -> &'static str {
        match self {
            Group::Changes => "rul-changes",
            Group::Checks => "rul-checks",
            Group::Others => "rul-others",
        }
    }
}

/// What is unfolded on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfolded {
    /// A workload: its namespace, its kind and its name.
    Debtor(Option<String>, String, String),
    /// A check the app only shows, by who wrote it and its name.
    Check(RuleSource, String),
}

impl Unfolded {
    /// The DOM key of its row.
    pub fn id(&self) -> String {
        match self {
            Unfolded::Debtor(namespace, kind, name) => {
                let namespace = namespace.as_deref().unwrap_or_default();
                format!("rul-who-{namespace}/{kind}/{name}")
            }
            Unfolded::Check(source, name) => {
                // Not the name of the tool: Kyverno has one for its two families.
                let source = match source {
                    RuleSource::Trivy => "Trivy",
                    RuleSource::Policy(engine) => engine,
                };
                format!("rul-check-{source}-{name}")
            }
        }
    }
}

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComplianceUi {
    /// The tab.
    pub tab: ComplianceTab,
    /// The modes.
    pub keep: Keep,
    /// The current row; `None` until it is moved: the first one.
    pub selected: Option<String>,
    /// The unfolded row: one at a time.
    pub unfolded: Option<Unfolded>,
    /// The unfolded lines.
    pub groups: BTreeSet<Group>,
    /// The rows on screen ([`stops`]), there while a key is handled only.
    pub stops: Vec<Stop>,
    /// The name of a rule to open once the rules are read ([`find`]).
    pub finding: Option<String>,
}

// ---------------------------------------------------------------- what is asked

/// What the page asks the host for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The namespaces picked; empty: all of them.
    pub namespaces: Vec<String>,
}

/// Whether `key` is a rule of Kyverno or of Gatekeeper.
pub fn is_rule(key: &ObjectKey, kinds: &KindList) -> bool {
    let Kind::Resource(id) = key.kind else {
        return false;
    };
    kinds
        .get(id)
        .is_some_and(|kind| is_policy(&kind.group, &kind.plural))
}

/// What the page needs now. `None`: neither it nor a rule is on screen. The detail of a rule
/// needs the same reading, wherever it was opened from.
pub fn wanted(ui: &UiState, kinds: &KindList) -> Option<Asked> {
    let opened = ui.detail.as_ref().map(|detail| &detail.key);
    let shown = ui.screen == Screen::Compliance || opened.is_some_and(|key| is_rule(key, kinds));
    shown.then(|| Asked {
        namespaces: ui.namespace.iter().map(str::to_string).collect(),
    })
}

/// The command to send when the page needs `wanted` and `sent` is what was asked last (with its
/// context generation). Leaving the page stops what is read for it.
pub fn subscription(
    sent: Option<&(u64, Asked)>,
    context_gen: u64,
    wanted: Option<&Asked>,
) -> Option<Command> {
    let Some(wanted) = wanted else {
        return sent.map(|_| Command::LeaveCompliance);
    };
    let same = sent.is_some_and(|(sent_gen, asked)| *sent_gen == context_gen && asked == wanted);
    (!same).then(|| Command::AskCompliance {
        namespaces: wanted.namespaces.clone(),
    })
}

// ---------------------------------------------------------------- the lines of the page

/// How a mode looks: its icon, and how much it stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// It refuses.
    Block,
    /// It warns.
    Warn,
    /// It observes.
    Observe,
    /// Its engine does not apply it.
    Off,
    /// It has no mode, or one the app does not know.
    Plain,
}

/// What a rule does, in a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mode {
    /// How it looks.
    pub look: Look,
    /// "Blocks", "Not ready".
    pub text: String,
}

/// A number and what it counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Count {
    /// The number.
    pub num: Num,
    /// "objects", "violations", "rules".
    pub unit: String,
}

/// A rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyRow {
    /// Its DOM key.
    pub id: String,
    /// Its key.
    pub key: ObjectKey,
    /// Its mode.
    pub mode: Mode,
    /// Its name.
    pub name: String,
    /// Its title, or what it checks.
    pub title: String,
    /// The first ones that break it, or why nobody knows.
    pub who: String,
    /// `who` is a reason.
    pub why: bool,
    /// How many break it. `None`: nobody knows.
    pub count: Option<Count>,
    /// How many exceptions it has.
    pub exceptions: Num,
    /// Who applies it.
    pub tool: String,
}

/// A rule a workload breaks, under its row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebtRow {
    /// Its DOM key.
    pub id: String,
    /// The rule.
    pub key: ObjectKey,
    /// Its name.
    pub name: String,
    /// Its mode.
    pub mode: Mode,
    /// What it says of the workload.
    pub says: String,
    /// An exception can be made from here.
    pub except: bool,
}

/// A workload that breaks rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebtorRow {
    /// Its DOM key.
    pub id: String,
    /// What is unfolded with it.
    pub on: Unfolded,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// The rules, those that block first.
    pub breaks: Vec<(Look, String)>,
    /// How many.
    pub count: Count,
    /// The same with what they say, once unfolded.
    pub panel: Option<Vec<DebtRow>>,
    /// Its row, to open it; its id is [`DebtorRow::id`] with `/open`.
    pub object: ObjectRow,
}

/// A check of another tool: the app only shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRow {
    /// Its DOM key.
    pub id: String,
    /// What is unfolded with it.
    pub on: Unfolded,
    /// Its name.
    pub name: String,
    /// Its title.
    pub title: String,
    /// "not checked", and what that means.
    pub tag: Option<(String, String)>,
    /// How bad it is to break it, by whoever wrote it.
    pub severity: String,
    /// The first objects that break it.
    pub who: String,
    /// How many there are.
    pub count: Count,
    /// Who wrote it.
    pub tool: String,
    /// The objects, once unfolded, and how many more.
    pub panel: Option<(Vec<ObjectRow>, Option<String>)>,
}

/// A folded line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    /// What it folds.
    pub group: Group,
    /// Its title.
    pub title: String,
    /// How many rows.
    pub count: usize,
    /// What it means.
    pub text: String,
    /// Its rows show.
    pub open: bool,
}

/// A line of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The title of a section, and how many rows it has.
    Section(String, usize),
    /// A rule.
    Rule(Box<PolicyRow>),
    /// A workload.
    Debtor(Box<DebtorRow>),
    /// A check the app only shows.
    Check(Box<CheckRow>),
    /// A folded line.
    Fold(Fold),
    /// A sentence.
    Text(String),
    /// What was not read, and the button that reads on.
    Left(String, Option<String>),
}

/// A length as a number of the page.
fn amount(length: usize) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
}

/// The page in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The tab.
    pub tab: ComplianceTab,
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
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// The number of a tab, and of the sentence over it. `None`: a zero there would only say that
/// nothing was read.
pub fn tab_count(report: &ComplianceReport, tab: ComplianceTab) -> Option<u32> {
    let (count, read) = match tab {
        ComplianceTab::Rules => (report.rules_total, ComplianceRead::Rules),
        ComplianceTab::Who => (report.debtors_total, ComplianceRead::Reports),
    };
    let unknown = report.gaps.iter().any(|gap| gap.read == read)
        || (tab == ComplianceTab::Who && report.rules.iter().any(is_unknown));
    (report.read_at.is_some() && (count > 0 || !unknown)).then_some(count)
}

fn is_unknown(rule: &PolicyRule) -> bool {
    checks(rule) && matches!(rule.finding, PolicyFinding::Unknown(_))
}

/// Whether there is something to respect in `rule`.
pub(crate) fn checks(rule: &PolicyRule) -> bool {
    matches!(rule.does, PolicyDoes::Checks | PolicyDoes::ChecksImages)
}

/// Whether its engine applies `rule`, as far as it says.
pub(crate) fn applies(rule: &PolicyRule) -> bool {
    !matches!(
        rule.health,
        PolicyHealth::NotApplied | PolicyHealth::NotReady(_)
    )
}

/// The rule of `key` in what was read.
pub fn rule_of<'a>(report: &'a ComplianceReport, key: &ObjectKey) -> Option<&'a PolicyRule> {
    report.rules.iter().find(|rule| rule.key == *key)
}

/// The name of a tool. Never translated.
pub(crate) fn tool_name(tool: PolicyTool) -> &'static str {
    match tool {
        PolicyTool::Kyverno => "Kyverno",
        PolicyTool::Gatekeeper => "Gatekeeper",
    }
}

// ---------------------------------------------------------------- words

/// What the page shows for `report`. `None`: the first reading is not over.
pub fn page(
    catalog: &Catalog,
    report: &ComplianceReport,
    ui: &ComplianceUi,
    now: UnixMillis,
) -> Option<Shown> {
    Reader::new(catalog, report, now, false).shown(ui)
}

/// The words of the page and of a rule.
pub(crate) struct Reader<'a> {
    words: Words<'a>,
    report: &'a ComplianceReport,
}

impl<'a> Reader<'a> {
    /// `all`: every row is unfolded, the page is copied.
    pub(crate) fn new(
        catalog: &'a Catalog,
        report: &'a ComplianceReport,
        now: UnixMillis,
        all: bool,
    ) -> Reader<'a> {
        Reader {
            words: Words { catalog, now, all },
            report,
        }
    }

    fn text(&self, key: &str) -> String {
        self.words.text(key)
    }

    fn with(&self, key: &str, values: &[(&str, &str)]) -> String {
        self.words.with(key, values)
    }

    fn shown(&self, ui: &ComplianceUi) -> Option<Shown> {
        let report = self.report;
        if !report.tools.any() {
            let note = if report.tools_unknown {
                keys::EMPTY_UNKNOWN
            } else {
                keys::EMPTY_NOTE
            };
            return (!report.reading)
                .then(|| Shown::Nothing(self.text(keys::EMPTY), self.text(note)));
        }
        report.read_at?;
        let gaps = report.gaps.iter().map(|gap| self.gap(gap)).collect();
        let (lede, facts, lines) = match ui.tab {
            ComplianceTab::Rules => (self.rules_lede(), self.rules_facts(), self.rules(ui)),
            ComplianceTab::Who => (self.who_lede(), self.who_facts(), self.who(ui)),
        };
        Some(Shown::Page(Box::new(Page {
            tab: ui.tab,
            lede,
            facts,
            gaps,
            lines,
            limits: self.limits(ui.tab),
        })))
    }

    fn gap(&self, gap: &ComplianceGap) -> GapText {
        let key = match gap.read {
            ComplianceRead::Rules => keys::GAP_RULES,
            ComplianceRead::Exceptions => keys::GAP_EXCEPTIONS,
            ComplianceRead::Templates => keys::GAP_TEMPLATES,
            ComplianceRead::Engines => keys::GAP_ENGINES,
            ComplianceRead::Reports => keys::GAP_REPORTS,
            ComplianceRead::Checks => scan_keys::GAP_CHECKS,
        };
        let why = self.words.why(gap.why, gap.user.as_deref());
        GapText {
            what: self.with(key, &[("resource", &safe(&gap.resource))]),
            why: match &gap.namespace {
                Some(namespace) => {
                    let place = self.with(scan_keys::GAP_IN, &[("namespace", &safe(namespace))]);
                    format!("{place} {why}")
                }
                None => why,
            },
            command: gap.command.as_deref().map(safe),
        }
    }

    /// The mode of a rule in a word, or why it does nothing.
    pub(crate) fn mode(&self, rule: &PolicyRule) -> Mode {
        let (look, key) = match (&rule.health, &rule.stance) {
            (PolicyHealth::NotApplied, _) => (Look::Off, keys::NOT_APPLIED),
            (PolicyHealth::NotReady(_), _) => (Look::Off, keys::NOT_READY),
            (_, PolicyStance::One(mode)) => mode_word(*mode),
            (_, PolicyStance::Mixed(PolicyMode::Block)) => (Look::Block, keys::MODE_BLOCK_PART),
            (_, PolicyStance::Mixed(PolicyMode::Warn)) => (Look::Warn, keys::MODE_WARN_PART),
            (_, PolicyStance::Mixed(PolicyMode::Observe)) => mode_word(PolicyMode::Observe),
            (_, PolicyStance::Other(value)) => {
                return Mode {
                    look: Look::Plain,
                    text: safe(value),
                };
            }
            (_, PolicyStance::None) => match does_word(rule.does) {
                Some(key) => (Look::Plain, key),
                None => {
                    return Mode {
                        look: Look::Plain,
                        text: "–".to_string(),
                    };
                }
            },
        };
        Mode {
            look,
            text: self.text(key),
        }
    }

    /// Why nobody knows who breaks a rule.
    pub(crate) fn unknown(&self, why: PolicyUnknown) -> String {
        self.text(match why {
            PolicyUnknown::Reading => keys::UNKNOWN_READING,
            PolicyUnknown::ChecksNothing => keys::UNKNOWN_NOTHING,
            PolicyUnknown::NotApplied => keys::UNKNOWN_NOT_APPLIED,
            PolicyUnknown::NotReady => keys::UNKNOWN_NOT_READY,
            PolicyUnknown::NoBackground => keys::UNKNOWN_NO_BACKGROUND,
            PolicyUnknown::NeverAudited => keys::UNKNOWN_NEVER_AUDITED,
            PolicyUnknown::NotChecked => keys::UNKNOWN_NOT_CHECKED,
            PolicyUnknown::NoReport => keys::UNKNOWN_NO_REPORT,
            PolicyUnknown::Skipped => keys::UNKNOWN_SKIPPED,
            PolicyUnknown::NotAllRead => keys::UNKNOWN_NOT_ALL_READ,
            PolicyUnknown::ListCut => keys::UNKNOWN_LIST_CUT,
            PolicyUnknown::NoReports => keys::UNKNOWN_NO_REPORTS,
            PolicyUnknown::Unread(_) => keys::UNKNOWN_UNREAD,
        })
    }

    fn unit(&self, key: &str, count: u32) -> Count {
        Count {
            num: self.words.num(count),
            unit: self.words.counted(key, count, &[]),
        }
    }

    // ------------------------------------------------------------ the rules

    /// Where a rule is on the page.
    fn section(rule: &PolicyRule) -> Section {
        if !checks(rule) {
            return Section::Changes;
        }
        match rule.finding {
            _ if !applies(rule) => Section::Off,
            finding if finding.is_broken() => Section::Broken,
            PolicyFinding::Unknown(_) => Section::Unknown,
            _ => Section::Respected,
        }
    }

    fn rules_lede(&self) -> String {
        let report = self.report;
        if !report.tools.manages() {
            return self.others_lede();
        }
        let of = |section: Section| {
            report
                .rules
                .iter()
                .filter(move |rule| Self::section(rule) == section)
        };
        let broken: Vec<&PolicyRule> = of(Section::Broken).collect();
        if !broken.is_empty() {
            let count = |test: &dyn Fn(Option<PolicyMode>) -> bool| {
                broken
                    .iter()
                    .filter(|rule| test(rule.stance.strongest()))
                    .count()
            };
            let modes: Vec<String> = [
                (keys::FEW_BLOCK, Some(PolicyMode::Block)),
                (keys::FEW_WARN, Some(PolicyMode::Warn)),
                (keys::FEW_OBSERVE, Some(PolicyMode::Observe)),
                (keys::FEW_OTHER, None),
            ]
            .into_iter()
            .map(|(key, mode)| (key, count(&|own| own == mode)))
            .filter(|(_, count)| *count > 0)
            .map(|(key, count)| self.words.counted(key, amount(count), &[]))
            .collect();
            return self.words.counted(
                keys::LEDE_BROKEN,
                amount(broken.len()),
                &[("modes", &modes.join(", "))],
            );
        }
        let respected = of(Section::Respected).count();
        let unread = report
            .gaps
            .iter()
            .any(|gap| gap.read == ComplianceRead::Rules);
        if respected > 0 {
            return self
                .words
                .counted(keys::LEDE_RESPECTED, amount(respected), &[]);
        }
        match report.rules.is_empty() {
            true if unread => self.text(keys::LEDE_UNREADABLE),
            true => self.text(keys::LEDE_NONE),
            false => self.unknown_lede(),
        }
    }

    /// The answer when nobody is known to break a rule, nor to respect one.
    fn unknown_lede(&self) -> String {
        match &*self.report.namespaces {
            [first, ..] if self.is_silent() => {
                let count = amount(self.report.namespaces.len());
                let first = safe(first);
                self.words
                    .counted(keys::LEDE_NO_REPORT, count, &[("namespace", &first)])
            }
            _ => self.text(keys::LEDE_UNKNOWN),
        }
    }

    /// Every report is read, and none speaks of the namespaces picked: no answer is to come.
    fn is_silent(&self) -> bool {
        let report = self.report;
        let rules = report.rules.iter();
        let findings: Vec<PolicyFinding> = rules
            .filter(|rule| checks(rule) && applies(rule))
            .map(|rule| rule.finding)
            .collect();
        let no_report = PolicyFinding::Unknown(PolicyUnknown::NoReport);
        // The audit of Gatekeeper has its time, and writes no report.
        let is_silent = |finding: &PolicyFinding| {
            *finding == no_report
                || matches!(
                    finding,
                    PolicyFinding::Unknown(PolicyUnknown::NoBackground)
                        | PolicyFinding::Respected { at: Some(_) }
                )
        };
        !report.namespaces.is_empty()
            && findings.contains(&no_report)
            && findings.iter().all(is_silent)
    }

    /// The answer where only checks are read.
    fn others_lede(&self) -> String {
        let broken = |rule: &&RuleScan| rule.outcome != RuleOutcome::Error;
        let count = |trivy: bool| {
            let own = self
                .report
                .others
                .iter()
                .filter(move |rule| (rule.source == RuleSource::Trivy) == trivy);
            amount(own.filter(broken).count())
        };
        match (count(false), count(true)) {
            (0, 0) if self.report.gaps.is_empty() && self.report.reports_lost.is_none() => {
                self.text(scan_keys::LEDE_NO_RULE)
            }
            (0, 0) => self.text(scan_keys::LEDE_RULES_UNREADABLE),
            (0, checks) => self.words.counted(scan_keys::LEDE_CHECKS, checks, &[]),
            (policies, _) => self.words.counted(scan_keys::LEDE_POLICIES, policies, &[]),
        }
    }

    /// "Kyverno 1.19.2".
    fn engine(&self, engine: &PolicyEngine) -> String {
        let name = tool_name(engine.tool);
        match &engine.version {
            Some(version) => format!("{name} {}", safe(version)),
            None => name.to_string(),
        }
    }

    fn tools(&self) -> Vec<String> {
        [
            (self.report.tools.kyverno, PolicyTool::Kyverno),
            (self.report.tools.gatekeeper, PolicyTool::Gatekeeper),
        ]
        .into_iter()
        .filter(|(is, _)| *is)
        .map(|(_, tool)| {
            let engine = self.report.engines.iter().find(|own| own.tool == tool);
            engine.map_or_else(|| tool_name(tool).to_string(), |engine| self.engine(engine))
        })
        .collect()
    }

    /// "Kyverno 1.19.2 and Gatekeeper 3.24.0".
    fn joined(&self, names: &[String]) -> String {
        match names {
            [first, second] => self.with(keys::AND, &[("first", first), ("second", second)]),
            names => names.join(", "),
        }
    }

    fn rules_facts(&self) -> Vec<String> {
        let report = self.report;
        let mut facts = Vec::new();
        if report.tools.manages()
            && let Some(count) = tab_count(report, ComplianceTab::Rules)
        {
            let tools = self.joined(&self.tools());
            facts.push(
                self.words
                    .counted(keys::FACT_RULES, count, &[("tools", &tools)]),
            );
        }
        for engine in &report.engines {
            let tool = [("tool", tool_name(engine.tool))];
            if engine.guards == Some(false) {
                facts.push(self.with(keys::FACT_GUARD, &tool));
            }
            if engine.looks == Some(false) {
                facts.push(self.with(keys::FACT_LOOKS, &tool));
            }
        }
        let gone = report
            .rules
            .iter()
            .filter(|rule| rule.health == PolicyHealth::NotApplied)
            .count();
        if gone > 0 {
            let kyverno = report
                .engines
                .iter()
                .find(|engine| engine.tool == PolicyTool::Kyverno);
            let version = kyverno.and_then(|engine| engine.version.as_deref());
            let version = safe(version.unwrap_or_default());
            let fact = self.words.counted(
                keys::FACT_NOT_APPLIED,
                amount(gone),
                &[("version", &version)],
            );
            facts.push(fact.replace("  ", " "));
        }
        facts.extend(self.reports_facts());
        facts
    }

    /// How far the reports are read.
    fn reports_facts(&self) -> Vec<String> {
        let report = self.report;
        let read = report.reports_read;
        let mut facts = Vec::new();
        if read.left() > 0 {
            let values = [read.read, read.total].map(|n| self.words.num(n).text);
            let values = [("read", &*values[0]), ("total", &*values[1])];
            facts.push(self.with(scan_keys::FACT_RULES, &values));
        }
        match &report.reports_lost {
            Some(lost) => {
                facts.push(self.words.counted(scan_keys::RULES_LOST, lost.count, &[]));
                facts.push(self.words.why(lost.why, None));
            }
            None if read.left() == 0 && (read.total > 0 || self.is_silent()) => {
                facts.push(self.text(keys::FACT_ALL_READ));
            }
            None => {}
        }
        facts
    }

    fn rules(&self, ui: &ComplianceUi) -> Vec<Line> {
        let report = self.report;
        let of = |section: Section| -> Vec<&PolicyRule> {
            report
                .rules
                .iter()
                .filter(|rule| Self::section(rule) == section && ui.keep.keeps(&rule.stance))
                .collect()
        };
        let row = |rule: &PolicyRule| Line::Rule(Box::new(self.rule(rule)));
        let mut lines = Vec::new();
        for (section, title) in [
            (Section::Broken, keys::SEC_BROKEN),
            (Section::Off, keys::SEC_OFF),
            (Section::Unknown, keys::SEC_UNKNOWN),
            (Section::Respected, keys::SEC_RESPECTED),
        ] {
            let rules = of(section);
            if !rules.is_empty() {
                lines.push(Line::Section(self.text(title), rules.len()));
                lines.extend(rules.into_iter().map(row));
            }
        }
        if lines.is_empty() && ui.keep != Keep::All {
            lines.push(Line::Text(self.text(keys::NO_RULE_LEFT)));
        }
        if ui.keep == Keep::All {
            self.folds(ui, of(Section::Changes), &mut lines);
        }
        let left = report.reports_read.left();
        if left > 0 {
            let more = (!report.reading_whole).then(|| self.text(scan_keys::READ_NEXT));
            let text = self.words.counted(scan_keys::RULES_LEFT, left, &[]);
            lines.push(Line::Left(text, more));
        }
        lines
    }

    /// What has no mode, folded: the rules that change objects, and what the app only shows.
    fn folds(&self, ui: &ComplianceUi, changes: Vec<&PolicyRule>, lines: &mut Vec<Line>) {
        let checks = |trivy: bool| -> Vec<Line> {
            self.report
                .others
                .iter()
                .filter(|rule| (rule.source == RuleSource::Trivy) == trivy)
                .map(|rule| Line::Check(Box::new(self.check(rule, ui))))
                .collect()
        };
        let changes = changes.into_iter();
        let changes = changes.map(|rule| Line::Rule(Box::new(self.rule(rule))));
        for (group, title, text, rows) in [
            (
                Group::Changes,
                keys::FOLD_CHANGES,
                keys::FOLD_CHANGES_TEXT,
                changes.collect(),
            ),
            (
                Group::Others,
                keys::FOLD_OTHERS,
                keys::FOLD_OTHERS_TEXT,
                checks(false),
            ),
            (
                Group::Checks,
                keys::FOLD_CHECKS,
                keys::FOLD_CHECKS_TEXT,
                checks(true),
            ),
        ] {
            if rows.is_empty() {
                continue;
            }
            // Where the page has nothing else, there is nothing to fold.
            let open = ui.groups.contains(&group) || !self.report.tools.manages();
            lines.push(Line::Fold(Fold {
                group,
                title: self.text(title),
                count: rows.len(),
                text: self.text(text),
                open,
            }));
            if open || self.words.all {
                lines.extend(rows);
            }
        }
    }

    fn rule(&self, rule: &PolicyRule) -> PolicyRow {
        let (who, why) = self.breakers(rule);
        let unit = match rule.family {
            PolicyFamily::Gatekeeper => keys::UNIT_VIOLATIONS,
            _ => keys::UNIT_OBJECTS,
        };
        let known = !matches!(rule.finding, PolicyFinding::Unknown(_));
        let title = if rule.title.is_empty() {
            &rule.says
        } else {
            &rule.title
        };
        PolicyRow {
            id: rule_id(&rule.key),
            key: rule.key.clone(),
            mode: self.mode(rule),
            name: safe(&rule.key.name),
            title: safe(title),
            who,
            why,
            count: known.then(|| self.unit(unit, rule.finding.count())),
            exceptions: self.words.num(amount(rule.exceptions.len())),
            tool: tool_name(rule.family.tool()).to_string(),
        }
    }

    /// The first ones that break a rule, or why nobody knows.
    fn breakers(&self, rule: &PolicyRule) -> (String, bool) {
        if checks(rule)
            && let PolicyHealth::NotReady(message) = &rule.health
            && !message.is_empty()
        {
            return (safe(message), true);
        }
        match rule.finding {
            PolicyFinding::Unknown(why) => (self.unknown(why), true),
            PolicyFinding::Respected { .. } => (String::new(), false),
            PolicyFinding::Objects { .. } => (names(&rule.objects, rule.objects.len()), false),
            PolicyFinding::Violations { listed, cut, .. } => {
                let mut who = names(&rule.objects, rule.objects.len());
                if cut {
                    let listed = self.words.counted(keys::LISTED, listed, &[]);
                    who = format!("{who} · {listed}");
                }
                (who, false)
            }
        }
    }

    fn check(&self, rule: &RuleScan, ui: &ComplianceUi) -> CheckRow {
        let on = Unfolded::Check(rule.source.clone(), rule.policy.clone());
        let open = self.words.all || ui.unfolded.as_ref() == Some(&on);
        CheckRow {
            id: on.id(),
            name: safe(&rule.policy),
            title: safe(&rule.title),
            tag: self.words.outcome(rule.outcome),
            severity: self.words.severity(rule.severity),
            who: names(&rule.objects, rule.total as usize),
            count: self.unit(keys::UNIT_OBJECTS, rule.total),
            tool: tool(&rule.source),
            panel: open.then(|| {
                let id = on.id();
                let rows = rule.objects.iter().map(|object| object_row(&id, object));
                let more = (rule.total as usize).saturating_sub(rule.objects.len());
                let more = (more > 0).then(|| self.more_objects(more));
                (rows.collect(), more)
            }),
            on,
        }
    }

    /// "And 14 other objects."
    pub(crate) fn more_objects(&self, count: usize) -> String {
        self.words
            .counted(scan_keys::MORE_OBJECTS, amount(count), &[])
    }

    /// What the rows of a rule leave out: the objects over their limit, or what the audit did
    /// not list.
    pub(crate) fn without_a_row(&self, rule: &PolicyRule) -> Option<String> {
        let objects = match rule.finding {
            PolicyFinding::Violations { cut: true, .. } => return Some(self.text(keys::FACT_CUT)),
            PolicyFinding::Violations { objects, .. } => objects,
            finding => finding.count(),
        };
        let more = (objects as usize).saturating_sub(rule.objects.len());
        (more > 0).then(|| self.more_objects(more))
    }

    // ------------------------------------------------------------ who breaks them

    fn who_lede(&self) -> String {
        let report = self.report;
        if report.debtors_total == 0 {
            return if report.rules.iter().any(is_unknown) {
                self.unknown_lede()
            } else {
                self.text(keys::LEDE_WHO_NONE)
            };
        }
        let what = self
            .words
            .counted(keys::LEDE_WHO, report.debtors_total, &[]);
        let whole = report.debtors.len() >= report.debtors_total as usize;
        let namespaces: BTreeSet<&String> = report
            .debtors
            .iter()
            .filter_map(|debtor| debtor.namespace.as_ref())
            .collect();
        if !whole || namespaces.is_empty() {
            return what;
        }
        let count = amount(namespaces.len());
        self.words
            .counted(keys::IN_NAMESPACES, count, &[("what", &what)])
    }

    fn who_facts(&self) -> Vec<String> {
        let mut facts = Vec::new();
        if self.report.debtors_total > 0 {
            facts.push(self.text(keys::FACT_ORDER));
        }
        if self.report.debtors_cut {
            facts.push(self.text(keys::FACT_CUT));
        }
        facts.extend(self.reports_facts());
        facts
    }

    fn who(&self, ui: &ComplianceUi) -> Vec<Line> {
        let rules: HashMap<&ObjectKey, &PolicyRule> = self
            .report
            .rules
            .iter()
            .map(|rule| (&rule.key, rule))
            .collect();
        let mut lines: Vec<Line> = Vec::new();
        let mut shown: Vec<(Option<&String>, Vec<Line>)> = Vec::new();
        for debtor in &self.report.debtors {
            let debts: Vec<(&Debt, &PolicyRule)> = debtor
                .debts
                .iter()
                .filter_map(|debt| Some((debt, *rules.get(&debt.rule)?)))
                .filter(|(_, rule)| ui.keep.keeps(&rule.stance))
                .collect();
            if debts.is_empty() {
                continue;
            }
            let row = Line::Debtor(Box::new(self.debtor(debtor, &debts, ui)));
            let namespace = debtor.namespace.as_ref();
            match shown.last_mut() {
                Some((last, rows)) if *last == namespace => rows.push(row),
                _ => shown.push((namespace, vec![row])),
            }
        }
        for (namespace, rows) in shown {
            let title =
                namespace.map_or_else(|| self.text(keys::SEC_CLUSTER), |namespace| safe(namespace));
            lines.push(Line::Section(title, rows.len()));
            lines.extend(rows);
        }
        if lines.is_empty() && ui.keep != Keep::All && !self.report.debtors.is_empty() {
            lines.push(Line::Text(self.text(keys::NO_RULE_LEFT)));
        }
        lines
    }

    fn debtor(
        &self,
        debtor: &Debtor,
        debts: &[(&Debt, &PolicyRule)],
        ui: &ComplianceUi,
    ) -> DebtorRow {
        let on = Unfolded::Debtor(
            debtor.namespace.clone(),
            debtor.kind.clone(),
            debtor.name.clone(),
        );
        let id = on.id();
        let open = self.words.all || ui.unfolded.as_ref() == Some(&on);
        let row = |(debt, rule): &(&Debt, &PolicyRule)| DebtRow {
            id: format!("{id}/{}", rule_id(&rule.key)),
            key: rule.key.clone(),
            name: safe(&rule.key.name),
            mode: self.mode(rule),
            says: safe(&debt.message),
            except: debtor.namespace.is_some() && order::except_block(self.report, rule).is_none(),
        };
        DebtorRow {
            name: safe(&debtor.name),
            kind: safe(&debtor.kind),
            breaks: debts
                .iter()
                .map(|(_, rule)| (self.mode(rule).look, safe(&rule.key.name)))
                .collect(),
            count: self.unit(keys::UNIT_RULES, amount(debts.len())),
            panel: open.then(|| debts.iter().map(row).collect()),
            object: ObjectRow {
                id: format!("{id}/open"),
                name: safe(&debtor.name),
                kind: safe(&debtor.kind),
                namespace: safe(debtor.namespace.as_deref().unwrap_or_default()),
                key: debtor.key.clone(),
                says: String::new(),
                unchecked: false,
            },
            id,
            on,
        }
    }

    // ------------------------------------------------------------ what the page does not say

    fn limits(&self, tab: ComplianceTab) -> Vec<String> {
        let report = self.report;
        let mut tools: Vec<String> = Vec::new();
        for (is, name) in [
            (report.tools.kyverno, tool_name(PolicyTool::Kyverno)),
            (report.tools.gatekeeper, tool_name(PolicyTool::Gatekeeper)),
            (report.tools.checks, "Trivy Operator"),
        ] {
            if is {
                tools.push(name.to_string());
            }
        }
        let mut limits = Vec::new();
        if !tools.is_empty() {
            limits.push(self.with(scan_keys::LIMIT_FROM, &[("tools", &tools.join(", "))]));
        }
        if report.tools.gatekeeper {
            limits.push(self.text(keys::LIMIT_COUNTS));
        }
        let of = |total: u32, shown: usize| total.saturating_sub(amount(shown));
        let (key, hidden) = match tab {
            ComplianceTab::Rules => (keys::LIMIT_ROWS, of(report.rules_total, report.rules.len())),
            ComplianceTab::Who => (
                keys::LIMIT_DEBTORS,
                of(report.debtors_total, report.debtors.len()),
            ),
        };
        for (key, count) in [(key, hidden), (scan_keys::LIMIT_IDLE, report.idle)] {
            if count > 0 {
                limits.push(self.words.counted(key, count, &[]));
            }
        }
        limits.push(self.text(keys::LIMIT_NATIVE));
        limits
    }
}

/// Where a rule is on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Broken,
    Off,
    Unknown,
    Respected,
    Changes,
}

/// The look and the word of a mode.
pub(crate) fn mode_word(mode: PolicyMode) -> (Look, &'static str) {
    match mode {
        PolicyMode::Block => (Look::Block, keys::MODE_BLOCK),
        PolicyMode::Warn => (Look::Warn, keys::MODE_WARN),
        PolicyMode::Observe => (Look::Observe, keys::MODE_OBSERVE),
    }
}

/// The word of what has no mode.
fn does_word(does: PolicyDoes) -> Option<&'static str> {
    match does {
        PolicyDoes::Changes => Some(keys::DOES_CHANGES),
        PolicyDoes::Creates => Some(keys::DOES_CREATES),
        PolicyDoes::Deletes => Some(keys::DOES_DELETES),
        PolicyDoes::Checks | PolicyDoes::ChecksImages => None,
    }
}

/// The first names of `objects`, and "…" when `total` is more.
fn names(objects: &[RuleObject], total: usize) -> String {
    let names: Vec<String> = objects
        .iter()
        .take(MAX_NAMES)
        .map(|object| safe(&object.name))
        .collect();
    names.join(", ") + if total > names.len() { "…" } else { "" }
}

/// An object under the row `id`.
pub(crate) fn object_row(id: &str, object: &RuleObject) -> ObjectRow {
    let namespace = object.namespace.as_deref().unwrap_or_default();
    ObjectRow {
        id: format!("{id}/{}/{namespace}/{}", object.kind, object.name),
        name: safe(&object.name),
        kind: safe(&object.kind),
        namespace: safe(namespace),
        key: object.key.clone(),
        says: safe(&object.message),
        unchecked: object.outcome == RuleOutcome::Error,
    }
}

/// The DOM key of the row of a rule.
pub fn rule_id(key: &ObjectKey) -> String {
    let namespace = key.namespace.as_deref().unwrap_or_default();
    format!("rul-rule-{:?}/{namespace}/{}", key.kind, key.name)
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
    /// It opens a rule.
    Rule(ObjectKey),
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
    let inside = |id: &str, parent: &Unfolded, on: StopOn| Stop {
        id: id.to_string(),
        parent: Some(parent.clone()),
        open: None,
        on,
    };
    for line in &page.lines {
        match line {
            Line::Rule(row) => stops.push(Stop {
                id: row.id.clone(),
                parent: None,
                open: None,
                on: StopOn::Rule(row.key.clone()),
            }),
            Line::Debtor(row) => {
                stops.push(Stop {
                    id: row.id.clone(),
                    parent: None,
                    open: Some(row.panel.is_some()),
                    on: StopOn::Row(row.on.clone()),
                });
                for debt in row.panel.iter().flatten() {
                    stops.push(inside(&debt.id, &row.on, StopOn::Rule(debt.key.clone())));
                }
                if let (Some(_), Some(key)) = (&row.panel, &row.object.key) {
                    stops.push(inside(&row.object.id, &row.on, StopOn::Object(key.clone())));
                }
            }
            Line::Check(row) => {
                stops.push(Stop {
                    id: row.id.clone(),
                    parent: None,
                    open: Some(row.panel.is_some()),
                    on: StopOn::Row(row.on.clone()),
                });
                for object in row.panel.iter().flat_map(|(objects, _)| objects) {
                    if let Some(key) = &object.key {
                        stops.push(inside(&object.id, &row.on, StopOn::Object(key.clone())));
                    }
                }
            }
            Line::Fold(fold) => stops.push(Stop {
                id: fold.group.id().to_string(),
                parent: None,
                open: Some(fold.open),
                on: StopOn::Group(fold.group),
            }),
            Line::Section(..) | Line::Text(_) | Line::Left(..) => {}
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
pub fn current_id(page: &Page, ui: &ComplianceUi) -> Option<String> {
    let stops = stops(page);
    let at = current(&stops, ui.selected.as_ref());
    stops.get(at).map(|stop| stop.id.clone())
}

/// Shows a tab.
pub fn set_tab(ui: &mut UiState, tab: ComplianceTab) {
    if ui.compliance.tab != tab {
        ui.compliance.tab = tab;
        ui.compliance.selected = None;
        ui.compliance.unfolded = None;
        // "Copied" was about the other tab.
        ui.live.copied = None;
    }
}

/// Keeps the modes of `keep`.
pub fn set_keep(ui: &mut UiState, keep: Keep) {
    ui.compliance.keep = keep;
    ui.live.copied = None;
}

/// Unfolds the row `on`, or folds it. It becomes the current one.
pub fn toggle_row(ui: &mut UiState, on: &Unfolded) {
    let page = &mut ui.compliance;
    page.selected = Some(on.id());
    page.unfolded = (page.unfolded.as_ref() != Some(on)).then(|| on.clone());
}

/// Shows the rows of a group, or folds them. Its line becomes the current one.
pub fn toggle_group(ui: &mut UiState, group: Group) {
    ui.compliance.selected = Some(group.id().to_string());
    if !ui.compliance.groups.remove(&group) {
        ui.compliance.groups.insert(group);
    }
}

/// Opens a rule over the page, from the row `id`: Escape comes back to it.
pub fn open_rule(ui: &mut UiState, id: &str, key: ObjectKey) -> Vec<Effect> {
    ui.compliance.selected = Some(id.to_string());
    crate::drawer::open_object(ui, None, key, DetailTab::Overview)
}

/// Opens an object the row `id` names: a workload on what the rules say of it, where a tool
/// writes it. ⌘[ comes back.
pub fn open_object(ui: &mut UiState, id: &str, key: ObjectKey, kinds: &KindList) -> Vec<Effect> {
    if ui.detail.is_none() {
        ui.compliance.selected = Some(id.to_string());
    }
    let list = crate::palette::list_screen(&key, kinds);
    let tab = if DetailTab::has_scans(key.kind) && ScanTools::of(kinds).any() {
        DetailTab::Scans
    } else {
        DetailTab::Overview
    };
    crate::drawer::open_object(ui, list, key, tab)
}

/// The key of a rule of which only the name is known: a refusal of the cluster has neither its
/// kind nor its namespace. Opening it asks the page for the rule ([`find`]).
pub(crate) fn named_rule(name: &str) -> ObjectKey {
    ObjectKey::cluster(Kind::Resource(by_name()), name)
}

/// The name in a key of [`named_rule`].
pub(crate) fn rule_name(key: &ObjectKey) -> Option<&str> {
    (key.kind == Kind::Resource(by_name())).then_some(key.name.as_str())
}

/// No cluster serves it: a group has a dot or is empty, and a plural is in lower case.
fn by_name() -> ResourceId {
    ResourceId::of("Kubetaro", "RuleByName")
}

/// Shows the page, and opens the rule `name` once the rules are read ([`settle`]): something
/// else than the page names it ("Why?").
pub fn find(ui: &mut UiState, name: &str) -> Vec<Effect> {
    let effects = crate::keys::go_to(ui, Screen::Compliance);
    ui.compliance.tab = ComplianceTab::Rules;
    ui.compliance.keep = Keep::All;
    ui.compliance.finding = Some(name.to_string());
    effects
}

/// Opens the rule the page was asked for, once it is known which one it is. Two rules can have
/// the same name: the page then shows the first one, current, and opens none.
pub fn settle(ui: &mut UiState, report: Option<&ComplianceReport>) -> Vec<Effect> {
    let Some(name) = ui.compliance.finding.as_deref() else {
        return Vec::new();
    };
    if ui.screen != Screen::Compliance {
        ui.compliance.finding = None;
        return Vec::new();
    }
    let Some(report) = report.filter(|report| report.read_at.is_some() && !report.reading) else {
        return Vec::new();
    };
    let mut named = report.rules.iter().filter(|rule| rule.key.name == name);
    let (first, second) = (named.next().map(|rule| rule.key.clone()), named.next());
    let alone = second.is_none();
    ui.compliance.finding = None;
    let Some(key) = first else {
        return Vec::new();
    };
    let id = rule_id(&key);
    if alone {
        return open_rule(ui, &id, key);
    }
    ui.compliance.selected = Some(id.clone());
    vec![Effect::RevealIssue(id)]
}

fn send(command: Command) -> Vec<Effect> {
    vec![Effect::Send {
        // Not a command of a list: it carries the generation of the Pods, as the
        // subscriptions do.
        table: TableId::Pods,
        command,
    }]
}

/// Reads the rules and the reports again.
pub fn refresh() -> Vec<Effect> {
    send(Command::RefreshCompliance)
}

/// Reads the next whole reports. The page gets the focus: the button goes away once none is left.
pub fn read_more() -> Vec<Effect> {
    let mut effects = send(Command::ReadMoreCompliance);
    effects.push(Effect::Focus(FocusTarget::Table));
    effects
}

/// The tab of a digit key, by the character it produces or by its place (AZERTY).
pub fn tab_key(input: &KeyInput) -> Option<ComplianceTab> {
    match crate::scans::digit(input)? {
        1 => Some(ComplianceTab::Rules),
        2 => Some(ComplianceTab::Who),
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
        return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
    }
    if input.is_char("r") {
        return KeyOutcome::handled(refresh());
    }
    if input.is_char("y") {
        return KeyOutcome::handled(vec![Effect::CopyCompliance]);
    }
    let stops = std::mem::take(&mut ui.compliance.stops);
    let at = current(&stops, ui.compliance.selected.as_ref());
    let stop = stops.get(at);
    if input.is(&KeyName::Enter) || input.is_char("d") {
        let Some(stop) = stop else {
            return KeyOutcome::ignored();
        };
        return KeyOutcome::handled(match &stop.on {
            StopOn::Rule(key) => open_rule(ui, &stop.id, key.clone()),
            StopOn::Object(key) => open_object(ui, &stop.id, key.clone(), cx.kinds),
            StopOn::Row(_) | StopOn::Group(_) => toggle(ui, stop),
        });
    }
    if input.is(&KeyName::ArrowRight) || input.is(&KeyName::ArrowLeft) {
        let unfold = input.is(&KeyName::ArrowRight);
        return KeyOutcome::handled(match stop {
            Some(stop) if stop.open == Some(!unfold) => toggle(ui, stop),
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
    ui.compliance.selected = Some(stop.id.clone());
    KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
}

/// Unfolds a row or a group, or folds it; it stays on screen.
fn toggle(ui: &mut UiState, stop: &Stop) -> Vec<Effect> {
    match &stop.on {
        StopOn::Row(on) => toggle_row(ui, on),
        StopOn::Group(group) => toggle_group(ui, *group),
        StopOn::Rule(_) | StopOn::Object(_) => {}
    }
    vec![Effect::RevealIssue(stop.id.clone())]
}

#[cfg(test)]
mod tests;
