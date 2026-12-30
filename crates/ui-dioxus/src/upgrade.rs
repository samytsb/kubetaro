//! The page "Before an upgrade" (U1 to U9 of `docs/behaviour.md`), without drawing: its tabs,
//! the target it asks the host about, its lines with their words, its Markdown copy, its
//! current row and its keys. It is drawn by [`crate::ui::upgrade`].
//!
//! The host reads the cluster and works out what stands between it and the target
//! ([`kd_api::upgrade`]); the page puts it in words ([`page`]). What was not read is said, and
//! the page never says that the upgrade can start.
//!
//! # Keys, while the page has the focus
//!
//! `1` to `5` the tabs, `p` the next target, `r` reads the cluster again, `y` copies the page
//! in Markdown, `j` `k` and the arrows the rows, → unfolds and ← folds, Enter opens the object
//! of a row, or unfolds it when it has several.

use std::collections::BTreeSet;

use kd_api::codes::param;
use kd_api::detail::DetailTab;
use kd_api::resources::KindList;
use kd_api::upgrade::{
    ApiCheck, Finding, FindingWhat, Findings, GapWhy, ManifestsRead, Minor, ObjectList, RemovedApi,
    UpgradeAnswer, UpgradeGap, UpgradeRead, UpgradeReport,
};
use kd_api::view::TableId;
use kd_api::{Code, Command, Kind, ObjectKey, Params, UnixMillis};
use kd_catalog::upgrade::{keys, markdown_code, markdown_text};
use kd_catalog::{Catalog, TextSegment};

use crate::keys::{Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome};
use crate::state::{Screen, UiState};
use crate::text::display_safe;

/// How many rows a page key moves by.
const PAGE: usize = 10;

/// Most names a sentence says before "and 3 others".
const MAX_NAMES: usize = 4;

// ---------------------------------------------------------------- what the UI owns

/// The tabs of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpgradeTab {
    /// "All".
    #[default]
    All,
    /// "Versions".
    Versions,
    /// "APIs".
    Apis,
    /// "Drain".
    Drain,
    /// "Webhooks".
    Webhooks,
}

impl UpgradeTab {
    /// The tabs, in order (keys `1` to `5`).
    pub const ALL: [UpgradeTab; 5] = [
        UpgradeTab::All,
        UpgradeTab::Versions,
        UpgradeTab::Apis,
        UpgradeTab::Drain,
        UpgradeTab::Webhooks,
    ];

    /// Its title.
    pub fn key(self) -> &'static str {
        match self {
            UpgradeTab::All => keys::TAB_ALL,
            UpgradeTab::Versions => keys::TAB_VERSIONS,
            UpgradeTab::Apis => keys::TAB_APIS,
            UpgradeTab::Drain => keys::TAB_DRAIN,
            UpgradeTab::Webhooks => keys::TAB_WEBHOOKS,
        }
    }

    /// Whether it shows the section of `other`.
    fn shows(self, other: UpgradeTab) -> bool {
        self == UpgradeTab::All || self == other
    }

    /// What `answer` has for it.
    fn findings(self, answer: &UpgradeAnswer) -> Vec<&Findings> {
        match self {
            UpgradeTab::All => UpgradeTab::ALL[1..]
                .iter()
                .flat_map(|tab| tab.findings(answer))
                .collect(),
            UpgradeTab::Versions => vec![&answer.versions.findings],
            UpgradeTab::Apis => {
                let manifests = answer.releases.read.iter().flat_map(|read| &read.apis);
                let apis = answer.apis.apis.iter().map(|api| &api.findings);
                apis.chain(manifests.map(|api| &api.findings)).collect()
            }
            UpgradeTab::Drain => vec![&answer.drain.findings],
            UpgradeTab::Webhooks => vec![&answer.webhooks.findings],
        }
    }

    /// How many things there are to settle or to check in it.
    pub fn count(self, answer: &UpgradeAnswer) -> usize {
        let findings = self.findings(answer);
        findings.into_iter().map(Findings::total).sum()
    }
}

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpgradeUi {
    /// The tab.
    pub tab: UpgradeTab,
    /// The target the user picked. `None`: the next version.
    pub target: Option<Minor>,
    /// The DOM key of the row the keyboard is on; the first one when it is gone.
    pub selected: Option<String>,
    /// The rows that are unfolded.
    pub unfolded: BTreeSet<String>,
    /// What the page shows, for the keyboard: only while a key is handled.
    pub shown: Option<Shown>,
}

/// What the keyboard moves through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The rows.
    pub stops: Vec<Stop>,
    /// The target of the answer, and the ones that can be picked.
    pub target: Minor,
    /// See `target`.
    pub targets: Vec<Minor>,
}

/// The target the page asks about, while it is open.
pub fn query(ui: &UiState) -> Option<Option<Minor>> {
    (ui.screen == Screen::Upgrade).then_some(ui.upgrade.target)
}

/// The last question sent, with its context generation.
pub type Sent = (u64, Option<Minor>);

/// The command to send when the page asks for `wanted` and `sent` is the last question, and
/// the question then in force. `None`: nothing to send. Leaving the page stops what is read
/// for it.
pub fn subscription(
    sent: Option<&Sent>,
    context_gen: u64,
    wanted: Option<Option<Minor>>,
) -> Option<(Command, Option<Sent>)> {
    match wanted {
        Some(target) => {
            let next = (context_gen, target);
            (sent != Some(&next)).then_some((Command::AskUpgrade { target }, Some(next)))
        }
        None => sent.map(|_| (Command::LeaveUpgrade, None)),
    }
}

// ---------------------------------------------------------------- the lines of the page

/// How a part of a text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// As the row.
    Plain,
    /// What the line is about.
    Strong,
    /// A version of an API.
    Mono,
    /// Beside the point.
    Muted,
}

/// A part of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The text.
    pub text: String,
    /// How it is drawn.
    pub tone: Tone,
}

fn part(text: impl Into<String>, tone: Tone) -> Part {
    Part {
        text: text.into(),
        tone,
    }
}

/// The text of `parts`, without its drawing.
pub fn joined(parts: &[Part]) -> String {
    parts.iter().map(|part| part.text.as_str()).collect()
}

/// What Enter does on a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Enter {
    /// Opens its object.
    Open(ObjectKey),
    /// Unfolds or folds it.
    Toggle,
    /// Nothing: the cluster does not say what it is.
    Nothing,
}

/// Something to settle, or to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Its DOM key.
    pub id: String,
    /// The cluster proves it.
    pub sure: bool,
    /// What it is about.
    pub name: Vec<Part>,
    /// Why it matters.
    pub why: Vec<Part>,
    /// The kind of its object, or where it comes from.
    pub kind: String,
    /// Its namespace.
    pub namespace: String,
    /// Its Node, or how many.
    pub nodes: String,
    /// The names of its Nodes.
    pub nodes_title: String,
    /// What Enter does.
    pub enter: Enter,
    /// Its objects, when it has several.
    pub inside: Option<Inside>,
}

/// The objects under a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inside {
    /// They show.
    pub open: bool,
    /// The objects.
    pub objects: Vec<Object>,
    /// "and 120 more".
    pub more: Option<String>,
}

/// An object under a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    /// Its DOM key.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// Its namespace.
    pub namespace: String,
    /// What Enter opens.
    pub key: ObjectKey,
}

/// A folded line: what a drain does, which is nothing to settle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    /// Its DOM key.
    pub id: String,
    /// Its text.
    pub text: Vec<Part>,
    /// Its objects.
    pub inside: Inside,
}

/// The kubelets of one version on the axis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxisNodes {
    /// The column.
    pub at: usize,
    /// "9 Nodes".
    pub text: String,
    /// An API server of the target accepts them.
    pub accepted: bool,
}

/// The versions of the cluster on a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Axis {
    /// The versions, the oldest first.
    pub versions: Vec<String>,
    /// The column of the API server.
    pub current: usize,
    /// Its version as it writes it (`v1.31.4-eks-7f9249a`).
    pub version: String,
    /// The column of the target.
    pub target: usize,
    /// The kubelets. `None`: the Nodes were not read.
    pub nodes: Option<Vec<AxisNodes>>,
    /// The columns of the kubelets the target accepts, both included.
    pub accepted: (usize, usize),
    /// "Accepted by a 1.32 API server".
    pub accepted_text: String,
}

/// The question about the Helm releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    /// "14 Helm releases were not read."
    pub title: String,
    /// Why it matters.
    pub text: String,
    /// The text of the button.
    pub button: String,
    /// They are being read.
    pub reading: bool,
}

/// A line of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The title of a section, how many things it has, a note on its right.
    Section {
        /// The title.
        title: String,
        /// How many things there are to settle or to check.
        count: usize,
        /// The note.
        note: Option<String>,
    },
    /// The versions.
    Axis(Axis),
    /// The version of an API the rows under it are about.
    Api(Vec<Part>),
    /// Something to settle, or to check.
    Row(Row),
    /// A folded line.
    Fold(Fold),
    /// What was checked and holds (`fine`), or what the page can only say.
    Said {
        /// It was checked, and holds.
        fine: bool,
        /// The text.
        text: Vec<Part>,
    },
    /// The Helm releases that were not read.
    Ask(Ask),
}

/// Something that was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GapText {
    /// "Nodes not read."
    pub what: String,
    /// Why.
    pub why: String,
    /// The command that says the same.
    pub command: Option<String>,
}

/// The page in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The answer in one sentence, on the first tab.
    pub lede: Option<String>,
    /// The sentences under it.
    pub sub: Vec<String>,
    /// What was not read.
    pub gaps: Vec<GapText>,
    /// The sections.
    pub lines: Vec<Line>,
    /// What the page does not check.
    pub limits: Vec<String>,
}

// ---------------------------------------------------------------- words

fn number(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

/// `segments` with the value `strong` in bold.
/// Why nothing was read when the network is the reason.
pub(crate) fn out_of_reach(catalog: &Catalog) -> String {
    let said = catalog.message(Code::WatchUnreachable, &Params::new(), 0);
    format!("{said}.")
}

fn toned(segments: Vec<TextSegment>, strong: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for segment in segments {
        let tone = if segment.mono && segment.text == strong {
            Tone::Strong
        } else {
            Tone::Plain
        };
        match parts.last_mut() {
            Some(last) if last.tone == tone => last.text.push_str(&segment.text),
            _ => parts.push(part(segment.text, tone)),
        }
    }
    parts
}

/// `flowcontrol.apiserver.k8s.io/v1beta3` as `v1beta3`.
fn version_of(api_version: &str) -> &str {
    api_version.rsplit('/').next().unwrap_or(api_version)
}

/// The section something that was not read belongs to. `None`: every one.
fn section_of(read: &UpgradeRead) -> Option<UpgradeTab> {
    match read {
        UpgradeRead::Version => None,
        UpgradeRead::Nodes => Some(UpgradeTab::Versions),
        UpgradeRead::Served
        | UpgradeRead::Calls
        | UpgradeRead::Objects { .. }
        | UpgradeRead::Releases => Some(UpgradeTab::Apis),
        UpgradeRead::Pods
        | UpgradeRead::Budgets
        | UpgradeRead::Workloads
        | UpgradeRead::Volumes => Some(UpgradeTab::Drain),
        UpgradeRead::Webhooks | UpgradeRead::WebhookServices => Some(UpgradeTab::Webhooks),
    }
}

/// The page for `report`. `None`: the first reading is not over.
pub fn page(
    catalog: &Catalog,
    kinds: &KindList,
    report: &UpgradeReport,
    ui: &UpgradeUi,
    now: UnixMillis,
) -> Option<Page> {
    let words = Words {
        catalog,
        kinds,
        report,
        ui,
        now,
    };
    let gaps = report
        .gaps
        .iter()
        .filter(|gap| section_of(&gap.read).is_none_or(|section| ui.tab.shows(section)))
        .map(|gap| words.gap(gap))
        .collect();
    let Some(answer) = &report.answer else {
        return report.read_at.map(|_| Page {
            lede: Some(catalog.text(keys::NO_VERSION)),
            sub: Vec::new(),
            gaps,
            lines: Vec::new(),
            limits: Vec::new(),
        });
    };
    let mut lines = Vec::new();
    if ui.tab.shows(UpgradeTab::Versions) {
        words.versions(answer, &mut lines);
    }
    if ui.tab.shows(UpgradeTab::Apis) {
        words.apis(answer, &mut lines);
        words.releases(answer, &mut lines);
    }
    if ui.tab.shows(UpgradeTab::Drain) {
        words.drain(answer, &mut lines);
    }
    if ui.tab.shows(UpgradeTab::Webhooks) {
        words.webhooks(answer, &mut lines);
    }
    let whole = ui.tab == UpgradeTab::All;
    Some(Page {
        lede: whole.then(|| words.lede(answer)),
        sub: if whole { words.sub(answer) } else { Vec::new() },
        gaps,
        lines,
        limits: words.limits(answer),
    })
}

struct Words<'a> {
    catalog: &'a Catalog,
    kinds: &'a KindList,
    report: &'a UpgradeReport,
    ui: &'a UpgradeUi,
    now: UnixMillis,
}

impl Words<'_> {
    fn text(&self, key: &str) -> String {
        self.catalog.text(key)
    }

    fn with(&self, key: &str, values: &[(&str, &str)]) -> String {
        self.catalog.text_with(key, values)
    }

    fn counted(&self, key: &str, count: usize, values: &[(&str, &str)]) -> String {
        self.catalog.text_count(key, number(count), values)
    }

    /// The sentence of `key` whose `value` is in bold.
    fn about(&self, key: &str, name: &str, value: &str, others: &[(&str, &str)]) -> Vec<Part> {
        let mut values = vec![(name, value)];
        values.extend_from_slice(others);
        toned(self.catalog.text_segments(key, &values), value)
    }

    /// `names` as people list them: "a, b and c", "a, b, c, d and 3 others".
    fn list(&self, names: &[String]) -> String {
        use kd_catalog::rights::keys::{AND, OTHERS};
        if names.len() > MAX_NAMES {
            let others = self.counted(OTHERS, names.len() - MAX_NAMES, &[]);
            return format!("{} {others}", names[..MAX_NAMES].join(", "));
        }
        match names {
            [] => String::new(),
            [one] => one.clone(),
            [first @ .., last] => self.with(AND, &[("a", &first.join(", ")), ("b", last)]),
        }
    }

    fn was_read(&self, read: &UpgradeRead) -> bool {
        self.report.gaps.iter().all(|gap| gap.read != *read)
    }

    // ------------------------------------------------------------ the answer

    fn lede(&self, answer: &UpgradeAnswer) -> String {
        let findings = UpgradeTab::All.findings(answer);
        let sure: usize = findings.iter().map(|own| own.sure).sum();
        if sure == 0 {
            return self.text(keys::CALM);
        }
        let target = answer.target.to_string();
        self.counted(keys::LEDE, sure, &[("target", &target)])
    }

    fn sub(&self, answer: &UpgradeAnswer) -> Vec<String> {
        let findings = UpgradeTab::All.findings(answer);
        let sure: usize = findings.iter().map(|own| own.sure).sum();
        let to_check: usize = findings.iter().map(|own| own.to_check).sum();
        let to_check_key = if sure > 0 {
            keys::OTHERS_TO_CHECK
        } else {
            keys::TO_CHECK
        };
        [
            (to_check_key, to_check),
            (keys::WILL_STOP, answer.drain.single.total),
            (keys::NOT_CHECKED, self.report.gaps.len()),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(key, count)| self.counted(key, count, &[]))
        .collect()
    }

    fn gap(&self, gap: &UpgradeGap) -> GapText {
        let what = match &gap.read {
            UpgradeRead::Version => keys::GAP_VERSION,
            UpgradeRead::Nodes => keys::GAP_NODES,
            UpgradeRead::Served => keys::GAP_SERVED,
            UpgradeRead::Calls => keys::GAP_CALLS,
            UpgradeRead::Objects { .. } => keys::GAP_OBJECTS,
            UpgradeRead::Pods => keys::GAP_PODS,
            UpgradeRead::Budgets => keys::GAP_BUDGETS,
            UpgradeRead::Workloads => keys::GAP_WORKLOADS,
            UpgradeRead::Volumes => keys::GAP_VOLUMES,
            UpgradeRead::Webhooks => keys::GAP_WEBHOOKS,
            UpgradeRead::WebhookServices => keys::GAP_SERVICES,
            UpgradeRead::Releases => keys::GAP_RELEASES,
        };
        let what = match &gap.read {
            UpgradeRead::Objects { kind } => self.with(what, &[("kinds", &self.kinds_of(kind, 2))]),
            _ => self.text(what),
        };
        let user = gap.user.as_deref().map(safe);
        let why = match (gap.why, user) {
            (GapWhy::Forbidden, Some(user)) => {
                let key = if gap.read == UpgradeRead::Calls {
                    keys::WHY_METRICS
                } else {
                    keys::WHY_REFUSED
                };
                self.with(key, &[(param::USER, &user)])
            }
            (GapWhy::Forbidden, None) => self.text(keys::WHY_NO_RIGHT),
            (GapWhy::TooMuch, _) => self.text(keys::WHY_TOO_MUCH),
            (GapWhy::Timeout, _) => self.text(keys::WHY_TIMEOUT),
            (GapWhy::Unreachable, _) => out_of_reach(self.catalog),
            (GapWhy::Failed, _) => self.text(keys::WHY_FAILED),
        };
        GapText {
            what,
            why,
            command: gap.command.as_deref().map(safe),
        }
    }

    fn limits(&self, answer: &UpgradeAnswer) -> Vec<String> {
        let known = answer.known_until.to_string();
        let mut limits = vec![
            self.text(keys::LIMIT_CONTROLLERS),
            self.text(keys::LIMIT_HOST),
            self.with(keys::LIMIT_TABLE, &[("known", &known)]),
        ];
        // What was counted is said of the APIs the cluster serves.
        let counted = self.ui.tab.shows(UpgradeTab::Apis)
            && answer.apis.apis.iter().any(|api| api.served)
            && !answer.apis.reading_calls
            && self.was_read(&UpgradeRead::Calls);
        if counted {
            limits.push(self.text(keys::LIMIT_COUNTER));
        }
        limits
    }

    // ------------------------------------------------------------ the versions

    fn versions(&self, answer: &UpgradeAnswer, lines: &mut Vec<Line>) {
        let check = &answer.versions;
        let target = answer.target.to_string();
        lines.push(Line::Section {
            title: self.text(keys::TAB_VERSIONS),
            count: check.findings.total(),
            note: None,
        });
        lines.push(Line::Axis(self.axis(answer)));
        self.rows(
            &About::of(UpgradeTab::Versions, answer),
            &check.findings,
            lines,
        );
        let nodes: usize = check.kubelets.iter().flatten().map(|own| own.nodes).sum();
        if nodes > 0 && check.findings.total() == 0 {
            let gap = answer.target.0.saturating_sub(check.oldest.0).to_string();
            let nodes = self.counted(keys::NODES, nodes, &[]);
            let others = [("gap", gap.as_str()), ("target", target.as_str())];
            lines.push(Line::Said {
                fine: true,
                text: self.about(keys::NODES_FINE, "nodes", &nodes, &others),
            });
        }
        if answer.target > answer.current.next() {
            let through: Vec<String> = (answer.current.next().0..=answer.target.0)
                .map(|minor| Minor(minor).to_string())
                .collect();
            let versions = through.join(", ");
            lines.push(Line::Said {
                fine: false,
                text: self.about(keys::STEPS, "versions", &versions, &[]),
            });
        }
    }

    fn axis(&self, answer: &UpgradeAnswer) -> Axis {
        let check = &answer.versions;
        let own = || check.kubelets.iter().flatten().map(|own| own.minor);
        let first = own().chain([check.oldest, answer.current]).min();
        let first = first.unwrap_or(answer.current);
        let last = own().chain([answer.target]).max().unwrap_or(answer.target);
        let at = |minor: Minor| usize::try_from(minor.0.saturating_sub(first.0)).unwrap_or(0);
        let target = answer.target.to_string();
        Axis {
            versions: (first.0..=last.0)
                .map(|minor| Minor(minor).to_string())
                .collect(),
            current: at(answer.current),
            version: safe(&answer.version),
            target: at(answer.target),
            nodes: check.kubelets.as_ref().map(|kubelets| {
                kubelets
                    .iter()
                    .map(|own| AxisNodes {
                        at: at(own.minor),
                        text: self.counted(keys::NODES, own.nodes, &[]),
                        accepted: own.accepted,
                    })
                    .collect()
            }),
            accepted: (at(check.oldest), at(answer.target)),
            accepted_text: self.with(keys::ACCEPTED, &[("target", &target)]),
        }
    }

    // ------------------------------------------------------------ the APIs

    fn apis(&self, answer: &UpgradeAnswer, lines: &mut Vec<Line>) {
        let check = &answer.apis;
        let target = answer.target.to_string();
        let next = answer.target == answer.current.next();
        let key = if next {
            keys::APIS_IN
        } else {
            keys::APIS_UNTIL
        };
        lines.push(Line::Section {
            title: self.with(key, &[("target", &target)]),
            count: check.apis.iter().map(|api| api.findings.total()).sum(),
            note: None,
        });
        for api in check.apis.iter().filter(|api| api.findings.total() > 0) {
            lines.push(Line::Api(self.api(&api.api, false, !next)));
            let about = About {
                api: Some((&api.api, false)),
                ..About::of(UpgradeTab::Apis, answer)
            };
            self.rows(&about, &api.findings, lines);
        }
        let mut say = |fine: bool, text: Vec<Part>| lines.push(Line::Said { fine, text });
        let quiet = check.apis.iter().filter(|api| api.findings.total() == 0);
        let (served, absent): (Vec<&ApiCheck>, Vec<&ApiCheck>) = quiet.partition(|api| api.served);
        if check.reading_calls {
            say(
                false,
                vec![part(self.text(keys::READING_CALLS), Tone::Plain)],
            );
        } else {
            for api in served {
                // Nothing found is only said of what was read.
                let kind = api.api.kind.clone();
                let whole = self.was_read(&UpgradeRead::Calls)
                    && self.was_read(&UpgradeRead::Objects { kind });
                let key = if whole {
                    keys::UNUSED
                } else {
                    keys::UNUSED_SO_FAR
                };
                let version = version_of(&api.api.api_version);
                let text = self.about(key, "kind", &api.api.kind, &[("version", version)]);
                say(whole, text);
            }
        }
        if check.known && !absent.is_empty() {
            let names: Vec<String> = absent
                .iter()
                .map(|api| format!("{} {}", api.api.kind, version_of(&api.api.api_version)))
                .collect();
            let key = if absent.len() == check.apis.len() {
                keys::NONE_SERVED
            } else {
                keys::OTHERS_NOT_SERVED
            };
            let first = self.counted(key, absent.len(), &[]);
            say(
                true,
                vec![
                    part(first, Tone::Strong),
                    part(format!(" ({})", self.list(&names)), Tone::Plain),
                ],
            );
        }
        if check.apis.is_empty() {
            let known = answer.target.min(answer.known_until).to_string();
            let text = self.with(keys::NONE_LEAVES, &[("target", &known)]);
            say(true, vec![part(text, Tone::Strong)]);
        }
        if answer.target > answer.known_until {
            let known = answer.known_until.to_string();
            let text = self.with(keys::PAST_TABLE, &[("known", &known)]);
            say(false, vec![part(text, Tone::Plain)]);
        }
    }

    /// "**FlowSchema** `…/v1beta3` devient `…/v1` servie depuis la 1.29".
    fn api(&self, api: &RemovedApi, gone: bool, when: bool) -> Vec<Part> {
        let removed = api.removed_in.to_string();
        let mut parts = vec![
            part(api.kind.clone(), Tone::Strong),
            part(api.api_version.clone(), Tone::Mono),
        ];
        let left = match (gone, when || api.replacement.is_none()) {
            (true, _) => Some(keys::GONE_IN),
            (false, true) => Some(keys::REMOVED_IN),
            (false, false) => None,
        };
        let left = left.map(|key| self.with(key, &[("removed", &removed)]));
        let after = self.text(if api.replacement.is_some() {
            keys::BECOMES
        } else {
            keys::ALONE
        });
        parts.push(part(
            left.map_or(after.clone(), |left| format!("{left}, {after}")),
            Tone::Plain,
        ));
        if let Some(replacement) = &api.replacement {
            let since = replacement.since.to_string();
            parts.push(part(replacement.api_version.clone(), Tone::Mono));
            parts.push(part(
                self.with(keys::SINCE, &[("since", &since)]),
                Tone::Muted,
            ));
        }
        parts
    }

    // ------------------------------------------------------------ the Helm releases

    fn releases(&self, answer: &UpgradeAnswer, lines: &mut Vec<Line>) {
        let check = &answer.releases;
        match (&check.read, check.total) {
            (Some(read), total) => self.manifests(answer, read, total.unwrap_or(0), lines),
            (None, Some(0)) => lines.push(Line::Said {
                fine: true,
                text: vec![part(self.text(keys::NO_RELEASE), Tone::Strong)],
            }),
            (None, Some(total)) => lines.push(Line::Ask(Ask {
                title: self.counted(keys::RELEASES_UNREAD, total, &[]),
                text: self.text(keys::RELEASES_WHY),
                button: self.text(if check.reading {
                    keys::READING_MANIFESTS
                } else {
                    keys::READ_MANIFESTS
                }),
                reading: check.reading,
            })),
            (None, None) => {}
        }
    }

    fn manifests(
        &self,
        answer: &UpgradeAnswer,
        read: &ManifestsRead,
        total: usize,
        lines: &mut Vec<Line>,
    ) {
        let time = self.catalog.time(read.at);
        lines.push(Line::Section {
            title: self.text(keys::MANIFESTS),
            count: read.apis.iter().map(|api| api.findings.total()).sum(),
            note: Some(self.counted(keys::MANIFESTS_READ, read.count, &[("time", &time)])),
        });
        let mut named = BTreeSet::new();
        let mut whole = true;
        for api in &read.apis {
            lines.push(Line::Api(self.api(&api.api, api.gone, true)));
            let about = About {
                api: Some((&api.api, api.gone)),
                ..About::of(UpgradeTab::Apis, answer)
            };
            self.rows(&about, &api.findings, lines);
            whole &= api.findings.rows.len() == api.findings.total();
            for key in api.findings.rows.iter().flat_map(|row| &row.about.objects) {
                named.insert((&key.namespace, &key.name));
            }
        }
        let clean = read.count.saturating_sub(named.len());
        if whole && clean > 0 {
            let key = if named.is_empty() {
                keys::RELEASES
            } else {
                keys::OTHER_RELEASES
            };
            let releases = self.counted(key, clean, &[]);
            let target = answer.target.min(answer.known_until).to_string();
            lines.push(Line::Said {
                fine: true,
                text: self.about(keys::CLEAN, "releases", &releases, &[("target", &target)]),
            });
        }
        for (key, count) in [
            (keys::MANIFESTS_FAILED, read.failed),
            (
                keys::MANIFESTS_LEFT,
                total.saturating_sub(read.count + read.failed),
            ),
        ] {
            if count > 0 {
                lines.push(Line::Said {
                    fine: false,
                    text: vec![part(self.counted(key, count, &[]), Tone::Plain)],
                });
            }
        }
    }

    // ------------------------------------------------------------ the drain

    fn drain(&self, answer: &UpgradeAnswer, lines: &mut Vec<Line>) {
        let check = &answer.drain;
        lines.push(Line::Section {
            title: self.text(keys::DRAIN),
            count: check.findings.total(),
            note: None,
        });
        self.rows(
            &About::of(UpgradeTab::Drain, answer),
            &check.findings,
            lines,
        );
        if let Some(open) = check.budgets_open.filter(|open| *open > 0) {
            let budgets = self.counted(keys::BUDGETS, open, &[]);
            lines.push(self.fine_count(keys::BUDGETS_FINE, "budgets", open, &budgets));
        }
        let whole = check.findings.rows.len() == check.findings.total();
        let lone = |row: &Finding| row.what == FindingWhat::NoController;
        if check.pods_read && whole && !check.findings.rows.iter().any(lone) {
            lines.push(Line::Said {
                fine: true,
                text: vec![part(self.text(keys::CONTROLLERS_FINE), Tone::Strong)],
            });
        }
        for (id, list, name, key, value) in [
            (
                "upg-single",
                &check.single,
                keys::SINGLE_NAME,
                keys::SINGLE,
                "workloads",
            ),
            (
                "upg-empty-dirs",
                &check.empty_dirs,
                keys::EMPTY_DIRS_NAME,
                keys::EMPTY_DIRS,
                "pods",
            ),
        ] {
            if list.total > 0 {
                let what = self.counted(name, list.total, &[]);
                lines.push(Line::Fold(Fold {
                    id: id.to_string(),
                    text: self.about(key, value, &what, &[]),
                    inside: self.inside(id, list),
                }));
            }
        }
    }

    /// A counted sentence about what holds.
    fn fine_count(&self, key: &str, name: &str, count: usize, value: &str) -> Line {
        let segments = self
            .catalog
            .text_count_segments(key, number(count), &[(name, value)]);
        Line::Said {
            fine: true,
            text: toned(segments, value),
        }
    }

    // ------------------------------------------------------------ the webhooks

    fn webhooks(&self, answer: &UpgradeAnswer, lines: &mut Vec<Line>) {
        let check = &answer.webhooks;
        lines.push(Line::Section {
            title: self.text(keys::WEBHOOKS),
            count: check.findings.total(),
            note: None,
        });
        self.rows(
            &About::of(UpgradeTab::Webhooks, answer),
            &check.findings,
            lines,
        );
        let count = |count: usize| self.counted(keys::WEBHOOK_COUNT, count, &[]);
        match check.answering {
            Some(0) if check.findings.total() == 0 && check.outside == 0 => {
                lines.push(Line::Said {
                    fine: true,
                    text: vec![part(self.text(keys::NO_WEBHOOK), Tone::Strong)],
                });
            }
            Some(up) if up > 0 => {
                lines.push(self.fine_count(keys::WEBHOOKS_FINE, "webhooks", up, &count(up)));
            }
            _ => {}
        }
        if check.outside > 0 {
            let outside = count(check.outside);
            let line = self.fine_count(keys::WEBHOOKS_OUTSIDE, "webhooks", check.outside, &outside);
            if let Line::Said { text, .. } = line {
                lines.push(Line::Said { fine: false, text });
            }
        }
    }

    // ------------------------------------------------------------ one finding

    fn rows(&self, about: &About<'_>, findings: &Findings, lines: &mut Vec<Line>) {
        for finding in &findings.rows {
            lines.push(Line::Row(self.row(about, finding)));
        }
        let left = findings.total().saturating_sub(findings.rows.len());
        if left > 0 {
            let text = self.counted(kd_catalog::issues::keys::MORE, left, &[]);
            lines.push(Line::Said {
                fine: false,
                text: vec![part(text, Tone::Plain)],
            });
        }
    }

    fn row(&self, about: &About<'_>, finding: &Finding) -> Row {
        let first = finding.about.objects.first();
        let id = row_id(about, finding);
        let several = finding.about.total > 1;
        let inside = several.then(|| self.inside(&id, &finding.about));
        let enter = match first {
            _ if several => Enter::Toggle,
            Some(key) => Enter::Open(key.clone()),
            None => Enter::Nothing,
        };
        let namespace = match &finding.what {
            FindingWhat::WebhookDown { service, .. } => service.split('/').next(),
            _ => first.and_then(|key| key.namespace.as_deref()),
        };
        Row {
            sure: finding.sure,
            name: self.name(finding),
            why: self.why(about, finding),
            kind: match &finding.what {
                FindingWhat::Written { .. } => self.text(keys::TRACE),
                FindingWhat::Called => self.text(keys::COUNTER),
                FindingWhat::InManifest { .. } => self.text(keys::RELEASE),
                // The row has no room for its last word, and no use for it.
                FindingWhat::WebhookDown { .. } => finding
                    .kind
                    .strip_suffix("Configuration")
                    .unwrap_or(&finding.kind)
                    .to_string(),
                _ => safe(&finding.kind),
            },
            namespace: namespace.map(safe).unwrap_or_default(),
            nodes: match finding.nodes.as_slice() {
                [] => String::new(),
                [node] => safe(node),
                nodes => self.counted(keys::NODES, nodes.len(), &[]),
            },
            nodes_title: safe(&finding.nodes.join(", ")),
            enter,
            inside,
            id,
        }
    }

    /// What a row is about: the name of its object, or how many it has.
    fn name(&self, finding: &Finding) -> Vec<Part> {
        let total = finding.about.total;
        let first = finding.about.objects.first();
        let name = match (&finding.what, first) {
            (FindingWhat::Called, _) | (_, None) => self.text(keys::CLIENT),
            (FindingWhat::WebhookDown { names, .. }, _) if names.len() == 1 => safe(&names[0]),
            (_, Some(key)) if total == 1 => safe(&key.name),
            _ if finding.kind == "Node" => self.counted(keys::NODES, total, &[]),
            _ => format!(
                "{} {}",
                self.catalog.count(number(total)),
                self.kinds_of(&finding.kind, total)
            ),
        };
        match &finding.what {
            FindingWhat::KubeletsTooOld { minor, .. } | FindingWhat::KubeletsTooNew { minor } => {
                let minor = minor.to_string();
                let text = self.with(keys::IN_VERSION, &[("name", &name), ("minor", &minor)]);
                vec![part(text, Tone::Strong)]
            }
            _ => vec![part(name, Tone::Strong)],
        }
    }

    fn why(&self, about: &About<'_>, finding: &Finding) -> Vec<Part> {
        let plain = |text: String| vec![part(text, Tone::Plain)];
        let target = about.target.to_string();
        let removed = about
            .api
            .map_or(about.target, |(api, _)| api.removed_in)
            .to_string();
        match &finding.what {
            FindingWhat::KubeletsTooOld { oldest, .. } => {
                let oldest = oldest.to_string();
                plain(self.with(keys::TOO_OLD, &[("target", &target), ("oldest", &oldest)]))
            }
            FindingWhat::KubeletsTooNew { .. } => {
                plain(self.with(keys::TOO_NEW, &[("target", &target)]))
            }
            FindingWhat::KubeletsUnknown => plain(self.text(keys::UNKNOWN_VERSION)),
            FindingWhat::Written { manager, at } => {
                let manager = safe(manager);
                let version = about
                    .api
                    .map_or("", |(api, _)| version_of(&api.api_version));
                let date = at.map(|at| self.catalog.date(at, self.now));
                let key = match (&date, finding.about.total > 1) {
                    (None, _) => keys::WRITTEN_BY,
                    (Some(_), false) => keys::WRITTEN,
                    (Some(_), true) => keys::WRITTEN_MANY,
                };
                let mut others = vec![("version", version)];
                others.extend(date.as_deref().map(|date| ("date", date)));
                self.about(key, "manager", &manager, &others)
            }
            FindingWhat::Called => plain(self.text(keys::CALLED)),
            FindingWhat::KindLeaves => {
                plain(self.with(keys::KIND_LEAVES, &[("removed", &removed)]))
            }
            FindingWhat::InManifest { revision } => {
                let revision = revision.to_string();
                plain(if about.api.is_none_or(|(_, gone)| gone) {
                    self.with(keys::NAMES_GONE, &[("revision", &revision)])
                } else {
                    let values = [("revision", revision.as_str()), ("removed", &removed)];
                    self.with(keys::NAMES_LEAVING, &values)
                })
            }
            FindingWhat::BudgetNever { needs, covers } => {
                let needs = self.needs(*needs);
                let covers = covers.to_string();
                plain(self.with(
                    keys::BUDGET_NEVER,
                    &[("needs", &needs), ("covers", &covers)],
                ))
            }
            FindingWhat::BudgetWaits { needs, ready, more } => {
                let needs = self.needs(*needs);
                let ready = ready.to_string();
                let more = usize::try_from(*more).unwrap_or(usize::MAX);
                let values = [("needs", needs.as_str()), ("ready", ready.as_str())];
                plain(self.counted(keys::BUDGET_WAITS, more, &values))
            }
            FindingWhat::BudgetFailed => plain(self.text(keys::BUDGET_FAILED)),
            FindingWhat::BudgetUnread => plain(self.text(keys::BUDGET_UNREAD)),
            FindingWhat::SeveralBudgets { budgets } => {
                let names: Vec<String> = budgets.iter().map(|name| safe(name)).collect();
                let names = self.list(&names);
                plain(self.counted(keys::SEVERAL_BUDGETS, budgets.len(), &[("names", &names)]))
            }
            FindingWhat::NoController => plain(self.text(keys::NO_CONTROLLER)),
            FindingWhat::NodeVolume => plain(self.text(keys::NODE_VOLUME)),
            FindingWhat::WebhookDown {
                resources, service, ..
            } => {
                let service = safe(service.rsplit('/').next().unwrap_or(service));
                let what = self.resources(resources);
                plain(self.with(
                    keys::WEBHOOK_DOWN,
                    &[("what", &what), ("service", &service)],
                ))
            }
        }
    }

    fn needs(&self, count: u32) -> String {
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        self.counted(keys::NEEDS, count, &[])
    }

    /// "les Pods et les Deployments", from the resources of the rules of a webhook.
    fn resources(&self, resources: &[String]) -> String {
        if resources.iter().any(|own| own == "*") {
            return self.text(keys::EVERYTHING);
        }
        let names: Vec<String> = resources
            .iter()
            .map(|plural| {
                let known = self.kinds.kinds.iter().find(|kind| kind.plural == *plural);
                let name = match known {
                    Some(kind) => self.kinds_of(&kind.name, 2),
                    None => safe(plural),
                };
                self.with(keys::THE, &[("name", &name)])
            })
            .collect();
        self.list(&names)
    }

    fn kinds_of(&self, kind: &str, count: usize) -> String {
        crate::group::kind_word(self.catalog, self.kinds, kind, count)
    }

    /// The objects under the row `id`.
    fn inside(&self, id: &str, list: &ObjectList) -> Inside {
        let left = list.total.saturating_sub(list.objects.len());
        Inside {
            open: self.ui.unfolded.contains(id),
            objects: list
                .objects
                .iter()
                .map(|key| Object {
                    id: format!(
                        "{id}/{}/{}/{}",
                        key.kind.as_str(),
                        key.namespace.as_deref().unwrap_or_default(),
                        key.name
                    ),
                    name: safe(&key.name),
                    kind: self.kind_name(key),
                    namespace: key.namespace.as_deref().map(safe).unwrap_or_default(),
                    key: key.clone(),
                })
                .collect(),
            more: (left > 0).then(|| self.counted(kd_catalog::issues::keys::MORE, left, &[])),
        }
    }

    fn kind_name(&self, key: &ObjectKey) -> String {
        match key.kind {
            Kind::Resource(id) => self
                .kinds
                .get(id)
                .map(|kind| safe(&kind.name))
                .unwrap_or_default(),
            other => other.as_str().to_string(),
        }
    }
}

/// What the rows of a section are about.
struct About<'a> {
    section: UpgradeTab,
    target: Minor,
    /// The version of an API, and whether it is already gone.
    api: Option<(&'a RemovedApi, bool)>,
}

impl About<'_> {
    fn of(section: UpgradeTab, answer: &UpgradeAnswer) -> Self {
        About {
            section,
            target: answer.target,
            api: None,
        }
    }
}

/// The DOM key of a finding, the same each time the cluster is read.
fn row_id(about: &About<'_>, finding: &Finding) -> String {
    let api = about
        .api
        .map(|(api, _)| format!("{} {}", api.api_version, api.kind))
        .unwrap_or_default();
    let first = finding.about.objects.first();
    let object = |tag: &str| {
        let namespace = first.and_then(|key| key.namespace.as_deref());
        let name = first.map(|key| key.name.as_str()).unwrap_or_default();
        let kind = &finding.kind;
        format!("{tag}-{kind}-{}/{name}", namespace.unwrap_or_default())
    };
    // A row that has several objects keeps its key when the first of them goes.
    let what = match &finding.what {
        FindingWhat::KubeletsTooOld { minor, .. } | FindingWhat::KubeletsTooNew { minor } => {
            format!("kubelets-{minor}")
        }
        FindingWhat::KubeletsUnknown => "kubelets".to_string(),
        FindingWhat::Written { manager, .. } => format!("written-{manager}"),
        FindingWhat::Called => "called".to_string(),
        FindingWhat::KindLeaves => "objects".to_string(),
        FindingWhat::InManifest { .. } => object("release"),
        FindingWhat::BudgetNever { .. }
        | FindingWhat::BudgetWaits { .. }
        | FindingWhat::BudgetFailed
        | FindingWhat::BudgetUnread => object("budget"),
        FindingWhat::SeveralBudgets { budgets } => {
            let namespace = first.and_then(|key| key.namespace.as_deref());
            let namespace = namespace.unwrap_or_default();
            format!("budgets-{namespace}/{}", budgets.join(","))
        }
        FindingWhat::NoController => object("lone"),
        FindingWhat::NodeVolume => object("volume"),
        FindingWhat::WebhookDown { service, .. } => format!("{}-{service}", object("webhook")),
    };
    format!("upg-{:?}-{api}-{what}", about.section)
}

// ---------------------------------------------------------------- the Markdown copy

/// The whole page in Markdown, whatever the tab: what is to settle as a list of tasks, what
/// was checked as done. `context` is the name of the cluster.
pub fn markdown(
    catalog: &Catalog,
    kinds: &KindList,
    report: &UpgradeReport,
    context: Option<&str>,
    now: UnixMillis,
) -> Option<String> {
    let answer = report.answer.as_ref()?;
    let page = page(catalog, kinds, report, &UpgradeUi::default(), now)?;
    let current = answer.current.to_string();
    let target = answer.target.to_string();
    let mut blocks = vec![format!("# {}", catalog.text(keys::TITLE))];
    let mut head = Vec::new();
    if let Some(context) = context {
        let values = [
            ("context", context),
            ("current", current.as_str()),
            ("target", target.as_str()),
        ];
        let title = catalog.text_segments(keys::MARKDOWN_TITLE, &values);
        head.push(
            title
                .iter()
                .map(|segment| match segment.text == context {
                    true => format!("**{}**", markdown_text(context)),
                    false => markdown_text(&segment.text),
                })
                .collect::<String>(),
        );
    }
    if let Some(at) = report.read_at {
        let moment = format!("{} {}", catalog.date(at, now), catalog.time(at));
        let values = [("datetime", moment.as_str()), ("version", &answer.version)];
        head.push(markdown_text(
            &catalog.text_with(keys::MARKDOWN_READ, &values),
        ));
    }
    blocks.push(head.join("\\\n"));
    let mut lede: Vec<String> = page
        .lede
        .iter()
        .map(|lede| format!("**{}.**", markdown_text(lede)))
        .collect();
    lede.extend(page.sub.iter().map(|sentence| markdown_text(sentence)));
    blocks.push(lede.join(" "));
    let mut list: Vec<String> = page.gaps.iter().map(gap_markdown).collect();
    let flush = |list: &mut Vec<String>, blocks: &mut Vec<String>| {
        if !list.is_empty() {
            blocks.push(std::mem::take(list).join("\n"));
        }
    };
    let to_check = markdown_text(&catalog.text(keys::MARKDOWN_CHECK));
    for line in &page.lines {
        match line {
            Line::Section { title, note, .. } => {
                flush(&mut list, &mut blocks);
                blocks.push(format!("## {}", markdown_text(title)));
                blocks.extend(note.as_deref().map(markdown_text));
            }
            Line::Axis(axis) => {
                let nodes: Vec<String> = axis
                    .nodes
                    .iter()
                    .flatten()
                    .filter_map(|own| {
                        let version = axis.versions.get(own.at)?;
                        Some(format!("{version} ({})", markdown_text(&own.text)))
                    })
                    .collect();
                if !nodes.is_empty() {
                    list.push(format!(
                        "- {} {}",
                        markdown_text(&catalog.text(keys::KUBELETS)),
                        nodes.join(", ")
                    ));
                }
            }
            Line::Api(parts) => {
                flush(&mut list, &mut blocks);
                let parts: Vec<String> = parts.iter().map(part_markdown).collect();
                blocks.push(parts.join(" "));
            }
            Line::Row(row) => {
                let check = if row.sure {
                    String::new()
                } else {
                    format!("_{to_check}_ ")
                };
                let place: Vec<String> = [&row.kind, &row.namespace, &row.nodes_title]
                    .into_iter()
                    .filter(|text| !text.is_empty())
                    .map(|text| markdown_text(text))
                    .collect();
                let mut item = format!(
                    "- [ ] {check}{} ({}) {}",
                    parts_markdown(&row.name),
                    place.join(", "),
                    parts_markdown(&row.why)
                );
                if let Some(inside) = &row.inside {
                    item.push_str(&inside_markdown(inside));
                }
                list.push(item);
            }
            Line::Fold(fold) => list.push(format!(
                "- {}{}",
                parts_markdown(&fold.text),
                inside_markdown(&fold.inside)
            )),
            Line::Said { fine, text } => {
                let mark = if *fine { "- [x] " } else { "- " };
                list.push(format!("{mark}{}", parts_markdown(text)));
            }
            Line::Ask(ask) => list.push(format!(
                "- **{}** {}",
                markdown_text(&ask.title),
                markdown_text(&ask.text)
            )),
        }
    }
    flush(&mut list, &mut blocks);
    blocks.push(format!("## {}", markdown_text(&catalog.text(keys::LIMITS))));
    let limits: Vec<String> = page
        .limits
        .iter()
        .map(|limit| format!("- {}", markdown_text(limit)))
        .collect();
    blocks.push(limits.join("\n"));
    Some(blocks.join("\n\n") + "\n")
}

fn gap_markdown(gap: &GapText) -> String {
    let command = gap
        .command
        .as_deref()
        .map(|command| format!(" {}", markdown_code(command)))
        .unwrap_or_default();
    format!(
        "- **{}** {}{command}",
        markdown_text(&gap.what),
        markdown_text(&gap.why)
    )
}

fn part_markdown(part: &Part) -> String {
    match part.tone {
        Tone::Strong => format!("**{}**", markdown_text(&part.text)),
        Tone::Mono => markdown_code(&part.text),
        Tone::Plain | Tone::Muted => markdown_text(&part.text),
    }
}

fn parts_markdown(parts: &[Part]) -> String {
    parts.iter().map(part_markdown).collect()
}

/// The names under an item, on one line.
fn inside_markdown(inside: &Inside) -> String {
    let mut names: Vec<String> = inside
        .objects
        .iter()
        .map(|object| match object.namespace.as_str() {
            "" => markdown_code(&object.name),
            namespace => markdown_code(&format!("{namespace}/{}", object.name)),
        })
        .collect();
    names.extend(inside.more.as_deref().map(markdown_text));
    format!("\n  - {}", names.join(", "))
}

// ---------------------------------------------------------------- the clicks and the keys

/// A row the keyboard moves through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// Its DOM key.
    pub id: String,
    /// The row it is inside of.
    pub parent: Option<String>,
    /// Whether it is unfolded; `None`: it has nothing to unfold.
    pub open: Option<bool>,
    /// What Enter does.
    pub enter: Enter,
}

/// The rows of `page`, for the keyboard.
pub fn stops(page: &Page) -> Vec<Stop> {
    let mut stops = Vec::new();
    for line in &page.lines {
        let (id, enter, inside) = match line {
            Line::Row(row) => (&row.id, row.enter.clone(), row.inside.as_ref()),
            Line::Fold(fold) => (&fold.id, Enter::Toggle, Some(&fold.inside)),
            _ => continue,
        };
        stops.push(Stop {
            id: id.clone(),
            parent: None,
            open: inside.map(|inside| inside.open),
            enter,
        });
        for object in inside
            .filter(|inside| inside.open)
            .iter()
            .flat_map(|inside| &inside.objects)
        {
            stops.push(Stop {
                id: object.id.clone(),
                parent: Some(id.clone()),
                open: None,
                enter: Enter::Open(object.key.clone()),
            });
        }
    }
    stops
}

/// Where the current row is in `stops`: the one the user went to, else the first one.
fn current(stops: &[Stop], selected: Option<&String>) -> usize {
    selected
        .and_then(|selected| stops.iter().position(|stop| stop.id == *selected))
        .unwrap_or(0)
}

/// The DOM key of the current row of `page`.
pub fn current_id(page: &Page, ui: &UpgradeUi) -> Option<String> {
    let stops = stops(page);
    let at = current(&stops, ui.selected.as_ref());
    stops.get(at).map(|stop| stop.id.clone())
}

/// Shows a tab.
pub fn set_tab(ui: &mut UiState, tab: UpgradeTab) {
    if ui.upgrade.tab != tab {
        ui.upgrade.tab = tab;
        ui.upgrade.selected = None;
        // "Copied" was about the other tab.
        ui.live.copied = None;
    }
}

/// Picks a target.
pub fn set_target(ui: &mut UiState, target: Minor) {
    ui.upgrade.target = Some(target);
    // "Copied" was about the other version.
    ui.live.copied = None;
}

/// Unfolds the row `id`, or folds it. It becomes the current one.
pub fn toggle(ui: &mut UiState, id: &str) {
    ui.upgrade.selected = Some(id.to_string());
    if !ui.upgrade.unfolded.remove(id) {
        ui.upgrade.unfolded.insert(id.to_string());
    }
}

/// Opens the page, from the list of the Nodes or the palette. ⌘[ comes back.
pub fn open(ui: &mut UiState) -> Vec<Effect> {
    crate::keys::go_to(ui, Screen::Upgrade)
}

fn send(command: Command) -> Vec<Effect> {
    vec![Effect::Send {
        table: TableId::Pods,
        command,
    }]
}

/// Reads the cluster again.
pub fn refresh() -> Vec<Effect> {
    send(Command::RefreshUpgrade)
}

/// Reads the manifests of the Helm releases. The page gets the focus: the button that asks for
/// them goes away with its line once they are read.
pub fn read_manifests() -> Vec<Effect> {
    let mut effects = send(Command::ReadUpgradeManifests);
    effects.push(Effect::Focus(FocusTarget::Table));
    effects
}

/// Does what Enter, or a click, does on the row `id`.
pub fn enter(ui: &mut UiState, id: &str, enter: Enter, kinds: &KindList) -> Vec<Effect> {
    ui.upgrade.selected = Some(id.to_string());
    match enter {
        Enter::Open(key) => {
            let list = crate::palette::list_screen(&key, kinds);
            crate::drawer::open_object(ui, list, key, DetailTab::Overview)
        }
        Enter::Toggle => {
            toggle(ui, id);
            Vec::new()
        }
        Enter::Nothing => Vec::new(),
    }
}

/// The tab of a digit key, by the character it produces or by its place (AZERTY).
pub fn tab_key(input: &KeyInput) -> Option<UpgradeTab> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => text.parse::<u8>().ok(),
        _ => None,
    };
    let index = usize::from(produced.or(input.digit)?).checked_sub(1)?;
    UpgradeTab::ALL.get(index).copied()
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
    let Some(shown) = ui.upgrade.shown.take() else {
        return KeyOutcome::ignored();
    };
    if input.is_char("p") {
        let at = shown.targets.iter().position(|own| *own == shown.target);
        let next = at.map_or(0, |at| (at + 1) % shown.targets.len());
        if let Some(next) = shown.targets.get(next) {
            set_target(ui, *next);
        }
        return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
    }
    if input.is_char("y") {
        return KeyOutcome::handled(vec![Effect::CopyUpgrade]);
    }
    let stops = shown.stops;
    let at = current(&stops, ui.upgrade.selected.as_ref());
    let stop = stops.get(at);
    if input.is(&KeyName::Enter) || input.is_char("d") {
        return match stop {
            Some(stop) => KeyOutcome::handled(enter(ui, &stop.id, stop.enter.clone(), cx.kinds)),
            None => KeyOutcome::ignored(),
        };
    }
    if input.is(&KeyName::ArrowRight) || input.is(&KeyName::ArrowLeft) {
        let unfold = input.is(&KeyName::ArrowRight);
        match stop {
            Some(stop) if stop.open == Some(!unfold) => toggle(ui, &stop.id),
            // ← inside of a row folds that one.
            Some(Stop {
                parent: Some(parent),
                ..
            }) if !unfold => {
                toggle(ui, parent);
                return KeyOutcome::handled(vec![Effect::RevealIssue(parent.clone())]);
            }
            _ => {}
        }
        return KeyOutcome::handled(Vec::new());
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
    ui.upgrade.selected = Some(stop.id.clone());
    KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
}

#[cfg(test)]
mod tests;
