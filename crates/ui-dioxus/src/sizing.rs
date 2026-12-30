//! The page "Right-sizing" (M11 to M18 of `docs/behaviour.md`), without drawing: its tabs,
//! what it asks the host, its lines with their words, its current row and its keys. It is
//! drawn by [`crate::ui::sizing`].
//!
//! The host works every number out ([`kd_api::sizing`]); the page puts them in words
//! ([`page`]). It asks for nothing until the context has a Prometheus.
//!
//! # Keys, while the page has the focus
//!
//! `1` to `3` the tabs, `j` `k` and the arrows the rows, Enter and → unfold and ← folds, `c`
//! copies the YAML of the unfolded row, `r` reads again.

mod draft;

use std::collections::BTreeSet;

use kd_api::codes::param;
use kd_api::sizing::{
    ContainerSizing, SIZING_DAYS, SizedAmount, SizedKind, SizingFailure, SizingOpen, SizingReason,
    SizingReport, SizingScaler, SizingUnreadable, SizingVerdict, WorkloadSizing,
};
use kd_api::usage::{Meter, Resource};
use kd_api::usage_history::PrometheusTarget;
use kd_api::view::{NamespaceFilter, TableId};
use kd_api::{Code, Command, ObjectKey, UnixMillis};
use kd_catalog::sizing::keys;
use kd_catalog::usage::keys as usage_keys;
use kd_catalog::{Catalog, room};

pub use self::draft::Proposal;
use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, KeyOutcome};
use crate::state::{Screen, UiState};
use crate::text::display_safe;

/// How many rows a page key moves by.
const PAGE: usize = 10;

/// Most rows a group shows: a namespace narrows the rest.
const MAX_ROWS: usize = 200;

/// A history shorter than this is said: the last hours of the 7 days are often not there yet.
const WHOLE_HOURS: u32 = SIZING_DAYS * 24 - 8;

// ---------------------------------------------------------------- what the UI owns

/// The tabs of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SizingTab {
    /// Every workload.
    #[default]
    All,
    /// Those that may run short.
    Raise,
    /// Those that reserve too much.
    Lower,
}

impl SizingTab {
    /// The tabs, in order (keys `1` to `3`).
    pub const ALL: [SizingTab; 3] = [SizingTab::All, SizingTab::Raise, SizingTab::Lower];

    /// Its title.
    pub fn key(self) -> &'static str {
        match self {
            SizingTab::All => keys::TAB_ALL,
            SizingTab::Raise => keys::TAB_RAISE,
            SizingTab::Lower => keys::TAB_LOWER,
        }
    }
}

/// A folded line of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// "Nothing to change".
    Fine,
    /// "Not measured enough".
    Unseen,
    /// "Followed by a VerticalPodAutoscaler".
    Autoscaled,
}

impl Group {
    const ALL: [Group; 3] = [Group::Fine, Group::Unseen, Group::Autoscaled];

    /// Its DOM key.
    fn id(self) -> &'static str {
        match self {
            Group::Fine => "fold-fine",
            Group::Unseen => "fold-unseen",
            Group::Autoscaled => "fold-autoscaled",
        }
    }

    fn verdict(self) -> SizingVerdict {
        match self {
            Group::Fine => SizingVerdict::Fine,
            Group::Unseen => SizingVerdict::Unseen,
            Group::Autoscaled => SizingVerdict::Autoscaled,
        }
    }

    fn texts(self) -> (&'static str, &'static str) {
        match self {
            Group::Fine => (keys::FOLD_FINE, keys::FOLD_FINE_TEXT),
            Group::Unseen => (keys::FOLD_UNSEEN, keys::FOLD_UNSEEN_TEXT),
            Group::Autoscaled => (keys::FOLD_VERTICAL, keys::FOLD_VERTICAL_TEXT),
        }
    }
}

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SizingUi {
    /// The tab.
    pub tab: SizingTab,
    /// The current row; `None` until it is moved: the first one.
    pub selected: Option<String>,
    /// The unfolded workload: one at a time.
    pub unfolded: Option<ObjectKey>,
    /// The unfolded lines.
    pub groups: BTreeSet<Group>,
    /// The rows on screen ([`stops`]), there while a key is handled only.
    pub stops: Vec<Stop>,
}

// ---------------------------------------------------------------- what is asked and shown

/// What the page asks the host for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The Prometheus of the context.
    pub prometheus: PrometheusTarget,
    /// The namespaces picked; empty: all of them.
    pub namespaces: Vec<String>,
    /// The unfolded workload.
    pub unfolded: Option<ObjectKey>,
}

/// What the page needs now. `None`: it is not on screen, or there is no Prometheus.
pub fn wanted(ui: &UiState) -> Option<Asked> {
    if ui.screen != Screen::Sizing {
        return None;
    }
    Some(Asked {
        prometheus: ui.prometheus.clone()?,
        namespaces: ui.namespace.iter().map(str::to_string).collect(),
        unfolded: ui.sizing.unfolded.clone(),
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
        return sent.map(|_| Command::LeaveSizing).into_iter().collect();
    };
    let sent = sent
        .filter(|(sent_gen, _)| *sent_gen == context_gen)
        .map(|(_, asked)| asked);
    let mut commands = Vec::new();
    if sent.is_none_or(|sent| {
        sent.prometheus != wanted.prometheus || sent.namespaces != wanted.namespaces
    }) {
        commands.push(Command::AskSizing {
            prometheus: wanted.prometheus.clone(),
            namespaces: wanted.namespaces.clone(),
        });
    }
    // Another Prometheus forgets the unfolded row.
    let known = sent
        .filter(|sent| sent.prometheus == wanted.prometheus)
        .and_then(|sent| sent.unfolded.as_ref());
    if known != wanted.unfolded.as_ref() {
        commands.push(Command::UnfoldSizing {
            key: wanted.unfolded.clone(),
        });
    }
    commands
}

/// The report the page may show: the one of the Prometheus in use.
pub fn shown<'a>(
    report: Option<&'a SizingReport>,
    prometheus: Option<&PrometheusTarget>,
) -> Option<&'a SizingReport> {
    report.filter(|report| Some(&report.target) == prometheus)
}

// ---------------------------------------------------------------- the lines of the page

/// How much a text stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Tone {
    /// As the text around.
    #[default]
    Plain,
    /// It should be looked at.
    Watch,
    /// A container is about to be killed, or was.
    Hot,
}

/// The CPU or the memory of one Pod.
#[derive(Debug, Clone, PartialEq)]
pub struct Use {
    /// What was used.
    pub used: String,
    /// What is asked for.
    pub asked: String,
    /// How bad it is.
    pub tone: Tone,
    /// The fill of its bar and the place of its tick, from 0 to 1. `None`: nothing to compare.
    pub bar: Option<(f64, Option<f64>)>,
}

/// The last cell of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Why it should be raised.
    Why {
        /// The worst reason.
        text: String,
        /// Every reason, with its container.
        title: String,
        /// How bad it is.
        tone: Tone,
    },
    /// What is reserved for nothing: the CPU and the memory; `None`: nothing.
    Spare(Option<String>, Option<String>),
    /// How long it was seen, or what looks after it.
    Text(String),
}

/// One workload.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Its DOM key.
    pub id: String,
    /// The workload.
    pub key: ObjectKey,
    /// Its name.
    pub name: String,
    /// "Deployment", "DaemonSet, one per Node".
    pub kind: String,
    /// "HPA".
    pub scaled: bool,
    /// Its namespace.
    pub namespace: String,
    /// Its Pods.
    pub pods: String,
    /// Its CPU.
    pub cpu: Use,
    /// Its memory.
    pub memory: Use,
    /// Its last cell.
    pub end: End,
    /// What is under it once unfolded.
    pub panel: Option<Box<Panel>>,
}

/// The value proposed in a cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proposed {
    /// Another one.
    New(String),
    /// The same.
    Same,
    /// None: it was not seen long enough, or something else chooses.
    None,
}

/// The CPU or the memory of a container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cells {
    /// What was used.
    pub used: String,
    /// How bad it is.
    pub tone: Tone,
    /// What is asked for.
    pub asked: String,
    /// What would be.
    pub proposed: Proposed,
    /// Its limit.
    pub limit: Option<String>,
    /// The limit proposed.
    pub new_limit: Option<String>,
}

/// A container of the unfolded row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerRow {
    /// Its name.
    pub name: String,
    /// It is in the Pods and not in the workload.
    pub added: bool,
    /// Its CPU.
    pub cpu: Cells,
    /// Its memory.
    pub memory: Cells,
}

/// A sentence, its beginning stronger.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Note {
    /// Its beginning.
    pub strong: String,
    /// The rest.
    pub text: String,
}

/// What stands beside the containers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Side {
    /// Nothing to change: nothing to copy.
    Nothing,
    /// Why there is no YAML yet, or none at all.
    Text(String),
    /// The YAML: each line, and whether it has a value proposed.
    Yaml(Vec<(String, bool)>),
}

/// What is under an unfolded row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panel {
    /// Its containers.
    pub containers: Vec<ContainerRow>,
    /// What to know about the numbers.
    pub notes: Vec<Note>,
    /// The YAML.
    pub side: Side,
}

/// One line of the page.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// The title of a group, its count and the header of its last column.
    Section(String, usize, String, bool),
    /// A workload.
    Row(Box<Row>),
    /// A folded group: its key, its title with its count, its text, whether it is open.
    Fold(Group, String, String, bool),
    /// A sentence in the place of the rows.
    Text(String),
}

/// What is not whole on the page, and the way out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    /// What.
    pub text: String,
    /// The command that checks the rights.
    pub command: Option<String>,
    /// The button that reads on: "Retry", "Read the rest".
    pub again: Option<String>,
}

/// The page.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The answer in one sentence.
    pub lede: Option<String>,
    /// The share of the cluster.
    pub facts: Option<String>,
    /// Why it is not whole.
    pub troubles: Vec<Trouble>,
    /// What was not read yet.
    pub unread: Option<Trouble>,
    /// The lines.
    pub lines: Vec<Line>,
}

/// The workloads of `report` in the namespaces picked.
fn in_view<'a>(
    report: &'a SizingReport,
    namespaces: &'a NamespaceFilter,
) -> impl Iterator<Item = &'a WorkloadSizing> {
    report
        .workloads
        .iter()
        .filter(|workload| namespaces.allows(workload.key.namespace.as_deref()))
}

/// The count of each tab.
pub fn counts(report: &SizingReport, namespaces: &NamespaceFilter) -> [usize; 3] {
    let of = |verdict| {
        in_view(report, namespaces)
            .filter(|workload| workload.verdict == verdict)
            .count()
    };
    [
        in_view(report, namespaces).count(),
        of(SizingVerdict::Raise),
        of(SizingVerdict::Lower),
    ]
}

/// The page of `report`. `None`: nothing was read yet.
pub fn page(
    catalog: &Catalog,
    report: &SizingReport,
    ui: &SizingUi,
    namespaces: &NamespaceFilter,
    now: UnixMillis,
) -> Option<Page> {
    let words = Words {
        catalog,
        open: report.open.as_ref(),
        unfolded: ui.unfolded.as_ref(),
        now,
    };
    let workloads: Vec<&WorkloadSizing> = in_view(report, namespaces).collect();
    let unread: u32 = report
        .unread
        .iter()
        .filter(|unread| namespaces.allows(Some(&unread.namespace)))
        .map(|unread| unread.workloads)
        .sum();
    let reading = report.reading.is_some();
    if workloads.is_empty() && reading {
        return None;
    }
    let of = |verdict: SizingVerdict| -> Vec<&WorkloadSizing> {
        workloads
            .iter()
            .copied()
            .filter(|workload| workload.verdict == verdict)
            .collect()
    };
    let (raise, lower) = (of(SizingVerdict::Raise), of(SizingVerdict::Lower));
    let spare = lower
        .iter()
        .fold((0_u64, 0_u64), |(cpu, memory), workload| {
            (
                cpu.saturating_add(workload.spare_cpu),
                memory.saturating_add(workload.spare_memory),
            )
        });
    let lede = if !workloads.is_empty() {
        Some(words.lede(spare, raise.len()))
    } else if report.failed.is_some() {
        Some(catalog.text(keys::LEDE_UNREAD))
    } else {
        (unread == 0).then(|| catalog.text(keys::LEDE_NOTHING))
    };
    let mut troubles: Vec<Trouble> = Vec::new();
    if let Some(failure) = &report.failed {
        troubles.push(words.failure(failure, reading));
    }
    troubles.extend(report.gaps.iter().map(|gap| words.gap(gap)));
    let waits = unread > 0 && !reading && report.failed.is_none();
    Some(Page {
        facts: (!lower.is_empty())
            .then(|| words.facts(spare, report))
            .flatten(),
        lede,
        troubles,
        unread: waits.then(|| Trouble {
            text: catalog.text_count(keys::UNREAD, u64::from(unread), &[]),
            command: None,
            again: Some(catalog.text(keys::READ_MORE)),
        }),
        lines: if workloads.is_empty() {
            Vec::new()
        } else {
            words.lines(ui, &raise, &lower, of)
        },
    })
}

/// Puts the numbers in words.
struct Words<'a> {
    catalog: &'a Catalog,
    /// What the host read of the unfolded workload.
    open: Option<&'a SizingOpen>,
    unfolded: Option<&'a ObjectKey>,
    now: UnixMillis,
}

impl Words<'_> {
    fn text(&self, key: &str) -> String {
        self.catalog.text(key)
    }

    fn lede(&self, (cpu, memory): (u64, u64), raise: usize) -> String {
        let catalog = self.catalog;
        let count = u64::try_from(raise).unwrap_or(u64::MAX);
        let amounts = match (cpu, memory) {
            (0, 0) => {
                return if raise == 0 {
                    catalog.text(keys::LEDE_NONE)
                } else {
                    catalog.text_count(keys::LEDE_RAISE, count, &[])
                };
            }
            // One core alone would not agree with the verb.
            (cpu, 0) if cpu < 2_000 => format!("{cpu}m"),
            (cpu, 0) => amount(catalog, Resource::Cpu, cpu),
            (0, memory) => amount(catalog, Resource::Memory, memory),
            (cpu, memory) => catalog.text_with(
                keys::AMOUNTS,
                &[
                    ("cpu", &amount(catalog, Resource::Cpu, cpu)),
                    ("memory", &amount(catalog, Resource::Memory, memory)),
                ],
            ),
        };
        let values = [("amounts", amounts.as_str())];
        if raise == 0 {
            catalog.text_with(keys::LEDE_SPARE, &values)
        } else {
            catalog.text_count(keys::LEDE_BOTH, count, &values)
        }
    }

    /// What the spare is of the whole cluster, when the Nodes are known.
    fn facts(&self, (cpu, memory): (u64, u64), report: &SizingReport) -> Option<String> {
        let catalog = self.catalog;
        let share = |spare: u64, offered: Option<u64>| {
            let offered = offered.filter(|offered| *offered > 0 && spare > 0)?;
            Some(percent(catalog, spare, offered))
        };
        let cpu = share(cpu, report.offered_cpu);
        let memory = share(memory, report.offered_memory);
        Some(match (cpu, memory) {
            (Some(cpu), Some(memory)) => {
                catalog.text_with(keys::SHARE_BOTH, &[("cpu", &cpu), ("memory", &memory)])
            }
            (Some(cpu), None) => catalog.text_with(keys::SHARE_CPU, &[("cpu", &cpu)]),
            (None, Some(memory)) => catalog.text_with(keys::SHARE_MEMORY, &[("memory", &memory)]),
            (None, None) => return None,
        })
    }

    /// Why the Prometheus was not read whole. The code of the curves says it in the words of
    /// the curves: only what fits here is taken from it.
    fn failure(&self, failure: &SizingFailure, reading: bool) -> Trouble {
        let catalog = self.catalog;
        let mut params = failure.params.clone();
        for param in [param::NAME, param::MESSAGE, param::USER] {
            if let Some(value) = params.get_mut(param) {
                *value = display_safe(value).into_owned();
            }
        }
        let name = params.get(param::NAME).cloned().unwrap_or_default();
        let text = match failure.code {
            Code::UsageHistoryQueryFailed => {
                let text = catalog.text_with(keys::FAILED_QUERY, &[("name", &name)]);
                match params.get(param::MESSAGE) {
                    Some(why) => {
                        catalog.text_with(usage_keys::PART, &[("name", &text), ("value", why)])
                    }
                    None => text,
                }
            }
            Code::UsageHistoryTooLarge => catalog.text_with(keys::FAILED_LARGE, &[("name", &name)]),
            Code::UsageHistoryTimeout | Code::UsageHistoryForbidden => {
                catalog.message(failure.code, &params, self.now)
            }
            code => {
                let message = catalog.message(code, &params, self.now);
                match catalog.action_once(code, &params, self.now) {
                    Some(action) => format!("{message}. {action}"),
                    None => message,
                }
            }
        };
        Trouble {
            text: format!("{text}."),
            command: (failure.code == Code::UsageHistoryForbidden)
                .then(|| failure.params.get(param::COMMAND).cloned())
                .flatten(),
            // The next group is asked already.
            again: (!reading).then(|| catalog.text(keys::RETRY)),
        }
    }

    /// The autoscalers that could not be listed.
    fn gap(&self, gap: &SizingFailure) -> Trouble {
        let mut params = gap.params.clone();
        if let Some(user) = params.get_mut(param::USER) {
            *user = display_safe(user).into_owned();
        }
        let message = self.catalog.message(gap.code, &params, self.now);
        Trouble {
            text: self
                .catalog
                .text_with(keys::GAP_SCALER, &[("message", &message)]),
            command: (gap.code == Code::AccessForbidden)
                .then(|| gap.params.get(param::COMMAND).cloned())
                .flatten(),
            again: None,
        }
    }

    fn lines<'a>(
        &self,
        ui: &SizingUi,
        raise: &[&WorkloadSizing],
        lower: &[&WorkloadSizing],
        of: impl Fn(SizingVerdict) -> Vec<&'a WorkloadSizing>,
    ) -> Vec<Line> {
        let mut lines = Vec::new();
        for (tab, title, column, end, none, group) in [
            (
                SizingTab::Raise,
                keys::TAB_RAISE,
                keys::COL_WHY,
                false,
                keys::NO_RAISE,
                raise,
            ),
            (
                SizingTab::Lower,
                keys::TAB_LOWER,
                keys::COL_SPARE,
                true,
                keys::NO_LOWER,
                lower,
            ),
        ] {
            if ui.tab != SizingTab::All && ui.tab != tab {
                continue;
            }
            if !group.is_empty() {
                lines.push(Line::Section(
                    self.text(title),
                    group.len(),
                    self.text(column),
                    end,
                ));
                self.rows(&mut lines, group);
            } else if ui.tab == tab {
                lines.push(Line::Text(self.text(none)));
            }
        }
        if ui.tab == SizingTab::All {
            for group in Group::ALL {
                let workloads = of(group.verdict());
                if workloads.is_empty() {
                    continue;
                }
                let (title, text) = group.texts();
                let count = u64::try_from(workloads.len()).unwrap_or(u64::MAX);
                let title = format!("{}, {}", self.text(title), self.catalog.count(count));
                let open = ui.groups.contains(&group);
                lines.push(Line::Fold(group, title, self.text(text), open));
                if open {
                    self.rows(&mut lines, &workloads);
                }
            }
        }
        lines
    }

    fn rows(&self, lines: &mut Vec<Line>, workloads: &[&WorkloadSizing]) {
        // The unfolded one is drawn wherever it is.
        let shown = |(index, workload): &(usize, &&WorkloadSizing)| {
            *index < MAX_ROWS || Some(&workload.key) == self.unfolded
        };
        let before = lines.len();
        lines.extend(
            workloads
                .iter()
                .enumerate()
                .filter(shown)
                .map(|(_, workload)| Line::Row(Box::new(self.row(workload)))),
        );
        let left = workloads.len().saturating_sub(lines.len() - before);
        if left > 0 {
            let left = u64::try_from(left).unwrap_or(u64::MAX);
            lines.push(Line::Text(self.catalog.text_count(
                keys::MORE_ROWS,
                left,
                &[],
            )));
        }
    }

    fn row(&self, workload: &WorkloadSizing) -> Row {
        let catalog = self.catalog;
        let namespace = workload.key.namespace.as_deref().unwrap_or_default();
        Row {
            id: row_id(&workload.key, workload.kind),
            key: workload.key.clone(),
            name: display_safe(&workload.key.name).into_owned(),
            kind: match workload.kind {
                SizedKind::DaemonSet => catalog.text(keys::PER_NODE),
                kind => kind.as_str().to_string(),
            },
            scaled: !workload.scalers.is_empty(),
            namespace: display_safe(namespace).into_owned(),
            pods: catalog.count(u64::from(workload.pods)),
            cpu: self.pod_use(workload, Resource::Cpu),
            memory: self.pod_use(workload, Resource::Memory),
            end: self.end(workload),
            panel: (Some(&workload.key) == self.unfolded).then(|| Box::new(self.panel(workload))),
        }
    }

    fn pod_use(&self, workload: &WorkloadSizing, resource: Resource) -> Use {
        let sized = workload.of(resource);
        let tone = workload
            .containers
            .iter()
            .map(|container| tone_of(container, resource))
            .max()
            .unwrap_or_default();
        let meter = Meter {
            used: sized.used,
            request: sized.request,
            limit: sized.limit,
        };
        let compared = [sized.request, sized.limit]
            .into_iter()
            .flatten()
            .any(|amount| amount > 0);
        Use {
            used: self.used(resource, sized),
            asked: self.asked(resource, sized),
            tone,
            bar: sized.used.filter(|_| compared).map(|used| {
                let request = sized.request.filter(|request| *request > 0);
                (
                    meter.share(used),
                    request.map(|request| meter.share(request)),
                )
            }),
        }
    }

    fn used(&self, resource: Resource, sized: &SizedAmount) -> String {
        sized.used.map_or_else(
            || "–".to_string(),
            |used| amount(self.catalog, resource, u64::from(used)),
        )
    }

    fn asked(&self, resource: Resource, sized: &SizedAmount) -> String {
        sized.request.map_or_else(
            || {
                self.text(match resource {
                    Resource::Cpu => keys::NONE_CPU,
                    Resource::Memory => keys::NONE_MEMORY,
                })
            },
            |request| amount(self.catalog, resource, u64::from(request)),
        )
    }

    fn end(&self, workload: &WorkloadSizing) -> End {
        match workload.verdict {
            SizingVerdict::Raise => self.why(workload),
            SizingVerdict::Unseen => End::Text(self.seen(workload.hours())),
            SizingVerdict::Autoscaled => End::Text(
                workload
                    .vertical
                    .as_deref()
                    .map(|name| display_safe(name).into_owned())
                    .unwrap_or_default(),
            ),
            SizingVerdict::Lower | SizingVerdict::Fine => {
                let spare = |resource, spare: u64| {
                    (workload.verdict == SizingVerdict::Lower && spare > 0)
                        .then(|| amount(self.catalog, resource, spare))
                };
                End::Spare(
                    spare(Resource::Cpu, workload.spare_cpu),
                    spare(Resource::Memory, workload.spare_memory),
                )
            }
        }
    }

    fn why(&self, workload: &WorkloadSizing) -> End {
        let reasons = workload.reasons();
        let Some((worst, container)) = reasons.first().copied() else {
            return End::Text(String::new());
        };
        let many = workload.containers.len() > 1;
        let title: Vec<String> = reasons
            .iter()
            .map(|(reason, container)| {
                let text = self.reason(*reason, container);
                if many {
                    self.part(&container.name, &text)
                } else {
                    text
                }
            })
            .collect();
        // "No request" is said once for the two of a container.
        let nothing = [SizingReason::NoMemoryRequest, SizingReason::NoCpuRequest]
            .iter()
            .all(|reason| container.reasons.contains(reason));
        End::Why {
            text: if nothing && worst == SizingReason::NoMemoryRequest {
                self.text(keys::WHY_NO_REQUEST)
            } else {
                self.reason(worst, container)
            },
            title: title.join(", "),
            tone: tone(worst),
        }
    }

    fn reason(&self, reason: SizingReason, container: &ContainerSizing) -> String {
        let catalog = self.catalog;
        match reason {
            SizingReason::OutOfMemory => {
                let time = container
                    .killed_at
                    .map(|at| catalog.date_time(at, self.now))
                    .unwrap_or_default();
                catalog.text_with(keys::WHY_KILLED, &[("time", &time)])
            }
            SizingReason::MemoryNearLimit => {
                let (used, limit) = (container.memory.used, container.memory.limit);
                let share = percent(
                    catalog,
                    u64::from(used.unwrap_or(0)),
                    u64::from(limit.unwrap_or(1)),
                );
                catalog.text_with(keys::WHY_MEMORY_LIMIT, &[("share", &share)])
            }
            SizingReason::MemoryOverRequest => catalog.text(keys::WHY_MEMORY_OVER),
            SizingReason::NoMemoryRequest => catalog.text(keys::WHY_NO_MEMORY),
            SizingReason::CpuNearLimit => catalog.text(keys::WHY_CPU_LIMIT),
            SizingReason::CpuOverRequest => catalog.text(keys::WHY_CPU_OVER),
            SizingReason::NoCpuRequest => catalog.text(keys::WHY_NO_CPU),
        }
    }

    /// "5 days seen", "less than a day seen", "never measured".
    fn seen(&self, hours: u32) -> String {
        match hours {
            0 => self.text(keys::SEEN_NEVER),
            1..24 => self.text(keys::SEEN_LESS),
            _ => self
                .catalog
                .text_count(keys::SEEN_DAYS, u64::from(hours / 24), &[]),
        }
    }

    /// "api: No memory request".
    fn part(&self, name: &str, value: &str) -> String {
        self.catalog.text_with(
            usage_keys::PART,
            &[("name", &display_safe(name)), ("value", value)],
        )
    }

    // ------------------------------------------------------------ the unfolded row

    fn panel(&self, workload: &WorkloadSizing) -> Panel {
        let open = self.open.filter(|open| open.key == workload.key);
        let added: &[String] = open.map(|open| open.added.as_slice()).unwrap_or_default();
        let autoscaled = workload.verdict == SizingVerdict::Autoscaled;
        Panel {
            containers: workload
                .containers
                .iter()
                .map(|container| {
                    let known = container.is_known() && !autoscaled;
                    ContainerRow {
                        name: display_safe(&container.name).into_owned(),
                        added: added.contains(&container.name),
                        cpu: self.cells(container, Resource::Cpu, known),
                        memory: self.cells(container, Resource::Memory, known),
                    }
                })
                .collect(),
            notes: self.notes(workload, open),
            side: self.side(workload, open),
        }
    }

    fn cells(&self, container: &ContainerSizing, resource: Resource, known: bool) -> Cells {
        let sized = container.of(resource);
        let write = |value: u32| amount(self.catalog, resource, u64::from(value));
        Cells {
            used: self.used(resource, sized),
            tone: tone_of(container, resource),
            asked: self.asked(resource, sized),
            proposed: match sized.new_request {
                Some(value) => Proposed::New(write(value)),
                None if known => Proposed::Same,
                None => Proposed::None,
            },
            limit: sized.limit.map(write),
            new_limit: sized.new_limit.map(write),
        }
    }

    fn side(&self, workload: &WorkloadSizing, open: Option<&SizingOpen>) -> Side {
        let about = |key: &str| Side::Text(self.of_kind(key, workload.kind));
        if !workload.changes() {
            return Side::Nothing;
        }
        let Some(open) = open.filter(|open| !open.reading) else {
            return about(keys::YAML_READING);
        };
        match open.failed {
            Some(SizingUnreadable::Forbidden) => about(keys::YAML_FORBIDDEN),
            Some(SizingUnreadable::Gone) => about(keys::YAML_GONE),
            Some(SizingUnreadable::Failed) => about(keys::YAML_FAILED),
            None if open.yaml.is_empty() => about(keys::YAML_ELSEWHERE),
            None => Side::Yaml(
                open.yaml
                    .iter()
                    .map(|line| (display_safe(&line.text).into_owned(), line.changed))
                    .collect(),
            ),
        }
    }

    fn of_kind(&self, key: &str, kind: SizedKind) -> String {
        self.catalog.text_with(key, &[("kind", kind.as_str())])
    }

    fn notes(&self, workload: &WorkloadSizing, open: Option<&SizingOpen>) -> Vec<Note> {
        let catalog = self.catalog;
        let mut notes = Vec::new();
        for container in &workload.containers {
            if container.killed_at.is_some() {
                notes.push(self.killed(container));
            }
        }
        notes.extend(workload.scalers.iter().map(|scaler| self.scaler(scaler)));
        for name in open.map(|open| open.added.as_slice()).unwrap_or_default() {
            notes.push(Note {
                strong: catalog.text_with(
                    keys::NOTE_ADDED,
                    &[
                        ("container", &display_safe(name)),
                        ("kind", workload.kind.as_str()),
                    ],
                ),
                text: self.text(keys::NOTE_ADDED_TEXT),
            });
        }
        if workload.loses_guaranteed {
            notes.push(Note {
                strong: self.text(keys::NOTE_CLASS),
                text: self.text(keys::NOTE_CLASS_TEXT),
            });
        }
        if workload.verdict == SizingVerdict::Autoscaled {
            if let Some(name) = &workload.vertical {
                notes.push(plain(catalog.text_with(
                    keys::NOTE_VERTICAL,
                    &[
                        ("name", &display_safe(name)),
                        ("kind", workload.kind.as_str()),
                    ],
                )));
            }
        } else {
            self.history(&mut notes, workload);
        }
        if workload.changes() {
            notes.push(plain(self.text(keys::NOTE_RULE)));
        }
        if open.is_some_and(|open| open.argo_cd) {
            notes.push(plain(self.of_kind(keys::NOTE_ARGO, workload.kind)));
        }
        notes
    }

    /// What a limit hid is not known.
    fn killed(&self, container: &ContainerSizing) -> Note {
        let catalog = self.catalog;
        let strong = catalog.text_with(
            keys::NOTE_KILLED,
            &[("container", &display_safe(&container.name))],
        );
        let text = match (container.memory.limit, container.memory.new_limit) {
            (None, _) => self.text(keys::NOTE_KILLED_NODE),
            (Some(limit), Some(_)) => {
                let limit = amount(catalog, Resource::Memory, u64::from(limit));
                catalog.text_with(keys::NOTE_KILLED_LIMIT, &[("limit", &limit)])
            }
            (Some(_), None) => ".".to_string(),
        };
        Note { strong, text }
    }

    fn scaler(&self, scaler: &SizingScaler) -> Note {
        let catalog = self.catalog;
        let name = match scaler.resource {
            Resource::Cpu => kd_api::view::SortColumn::Cpu,
            Resource::Memory => kd_api::view::SortColumn::Memory,
        };
        let write = |value: u32| amount(catalog, scaler.resource, u64::from(value));
        Note {
            strong: catalog.text_with(
                keys::NOTE_SCALER,
                &[
                    ("name", &display_safe(&scaler.name)),
                    ("percent", &catalog.percent(f64::from(scaler.percent))),
                    ("resource", &catalog.column(name)),
                ],
            ),
            text: match (scaler.from, scaler.after) {
                (None, _) => self.text(keys::NOTE_SCALER_BLIND),
                (Some(from), Some(after)) if after != from => catalog.text_with(
                    keys::NOTE_SCALER_MOVES,
                    &[("after", &write(after)), ("before", &write(from))],
                ),
                (Some(from), _) => {
                    catalog.text_with(keys::NOTE_SCALER_STAYS, &[("before", &write(from))])
                }
            },
        }
    }

    /// How much of the 7 days was seen, when it is not all of them.
    fn history(&self, notes: &mut Vec<Note>, workload: &WorkloadSizing) {
        let containers = &workload.containers;
        if workload.hours() == 0 {
            notes.push(plain(self.text(keys::NOTE_NEVER)));
            return;
        }
        let partial = |container: &&ContainerSizing| container.hours < WHOLE_HOURS;
        let same = containers
            .iter()
            .all(|container| container.hours / 24 == workload.hours() / 24);
        let about: Vec<&ContainerSizing> = if same {
            containers.iter().take(1).filter(partial).collect()
        } else {
            containers.iter().filter(partial).collect()
        };
        for container in about {
            let mut text = if container.hours == 0 {
                format!("{}.", self.text(keys::SEEN_NEVER))
            } else {
                let seen = self.seen(container.hours);
                self.catalog
                    .text_with(keys::NOTE_PARTIAL, &[("seen", &seen)])
            };
            if !container.is_known() {
                text = format!("{text} {}", self.text(keys::NOTE_UNSEEN));
            }
            notes.push(plain(if same {
                text
            } else {
                self.part(&container.name, &text)
            }));
        }
    }
}

fn plain(text: String) -> Note {
    Note {
        strong: String::new(),
        text,
    }
}

fn tone(reason: SizingReason) -> Tone {
    if reason.is_critical() {
        Tone::Hot
    } else {
        Tone::Watch
    }
}

/// How bad the use of `resource` by `container` is.
fn tone_of(container: &ContainerSizing, resource: Resource) -> Tone {
    container
        .reasons
        .iter()
        .filter(|reason| reason.resource() == resource)
        .map(|reason| tone(*reason))
        .max()
        .unwrap_or_default()
}

/// The DOM key of the row of a workload.
fn row_id(key: &ObjectKey, kind: SizedKind) -> String {
    let namespace = key.namespace.as_deref().unwrap_or_default();
    format!("{}/{namespace}/{}", kind.as_str(), key.name)
}

/// `part` of `whole` in percent, without a decimal that says nothing.
fn percent(catalog: &Catalog, part: u64, whole: u64) -> String {
    let percent = part as f64 * 100.0 / whole.max(1) as f64;
    catalog.percent(if percent < 1.0 {
        percent
    } else {
        percent.round()
    })
}

/// An amount with its unit: "250m", "1,5 cœur", "38 cœurs", "768 Mi", "1,25 Gi".
pub fn amount(catalog: &Catalog, resource: Resource, value: u64) -> String {
    match resource {
        Resource::Cpu if value < 1_000 => format!("{value}m"),
        Resource::Cpu => {
            let (text, shown) = decimal(catalog, value, 1_000);
            catalog.text_amount(room::keys::CORES, shown, &[("value", &text)])
        }
        Resource::Memory => {
            let (unit, size) = match value {
                0..1_024 => ("Mi", 1),
                1_024..1_048_576 => ("Gi", 1_024),
                _ => ("Ti", 1_048_576),
            };
            format!("{}\u{a0}{unit}", decimal(catalog, value, size).0)
        }
    }
}

/// `value` in units of `size`, as a text and as the number this text holds: under ten it has
/// one decimal, or the two of a quarter, as people write requests.
fn decimal(catalog: &Catalog, value: u64, size: u64) -> (String, f64) {
    let exact = value as f64 / size as f64;
    let digits = if value >= size * 10 || value.is_multiple_of(size) {
        0
    } else if (value * 4).is_multiple_of(size) && !(value * 2).is_multiple_of(size) {
        2
    } else {
        1
    };
    let text = format!("{exact:.digits$}");
    let shown = text.parse().unwrap_or(exact);
    // "2.0" is written "2".
    match text.strip_suffix(".0").unwrap_or(&text).split_once('.') {
        Some((before, after)) => {
            let separator = catalog.locale().decimal_separator();
            (format!("{before}{separator}{after}"), shown)
        }
        None => (catalog.count(shown as u64), shown),
    }
}

// ---------------------------------------------------------------- the clicks and the keys

/// A row the keyboard moves through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// Its DOM key.
    pub id: String,
    /// Whether it is unfolded.
    pub open: bool,
    /// What it unfolds.
    pub on: StopOn,
}

/// What a row unfolds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopOn {
    /// The containers of a workload.
    Workload(ObjectKey),
    /// The rows of a group.
    Group(Group),
}

/// The rows of `page`, for the keyboard.
pub fn stops(page: &Page) -> Vec<Stop> {
    page.lines
        .iter()
        .filter_map(|line| match line {
            Line::Row(row) => Some(Stop {
                id: row.id.clone(),
                open: row.panel.is_some(),
                on: StopOn::Workload(row.key.clone()),
            }),
            Line::Fold(group, _, _, open) => Some(Stop {
                id: group.id().to_string(),
                open: *open,
                on: StopOn::Group(*group),
            }),
            Line::Section(..) | Line::Text(_) => None,
        })
        .collect()
}

/// The DOM key of the line of a group.
pub fn group_id(group: Group) -> &'static str {
    group.id()
}

fn current(stops: &[Stop], selected: Option<&String>) -> usize {
    selected
        .and_then(|selected| stops.iter().position(|stop| stop.id == *selected))
        .unwrap_or(0)
}

/// The DOM key of the current row of `page`.
pub fn current_id(page: &Page, ui: &SizingUi) -> Option<String> {
    let stops = stops(page);
    let at = current(&stops, ui.selected.as_ref());
    stops.get(at).map(|stop| stop.id.clone())
}

/// Shows a tab.
pub fn set_tab(ui: &mut UiState, tab: SizingTab) {
    if ui.sizing.tab != tab {
        ui.sizing.tab = tab;
        ui.sizing.selected = None;
        unfold(ui, None);
    }
}

/// Unfolds the row of `key`, and folds the one before. `None`: folds it.
fn unfold(ui: &mut UiState, key: Option<ObjectKey>) {
    ui.sizing.unfolded = key;
    // "Copied" was about the YAML of the other row.
    ui.live.copied = None;
}

/// Unfolds a row, or folds it. It becomes the current one.
pub fn toggle(ui: &mut UiState, stop: &Stop) {
    ui.sizing.selected = Some(stop.id.clone());
    match &stop.on {
        StopOn::Workload(key) => unfold(ui, (!stop.open).then(|| key.clone())),
        StopOn::Group(group) => {
            if !ui.sizing.groups.remove(group) {
                ui.sizing.groups.insert(*group);
            }
        }
    }
}

fn send(command: Command) -> Vec<Effect> {
    vec![Effect::Send {
        // Not a command of a list: it carries the generation of the Pods, as the
        // subscriptions do.
        table: TableId::Pods,
        command,
    }]
}

/// Reads the 7 days again.
pub fn refresh(ui: &UiState) -> Vec<Effect> {
    if ui.prometheus.is_none() {
        return Vec::new();
    }
    send(Command::RefreshSizing)
}

/// "Read the rest", "Retry". The page gets the focus: the button goes away with its line.
pub fn read_more() -> Vec<Effect> {
    let mut effects = send(Command::ReadMoreSizing);
    effects.push(Effect::Focus(FocusTarget::Table));
    effects
}

/// "Edit…": the editor of `workload` opens over its own list, with the values proposed
/// already written ([`Proposal`]). Nothing is sent before "Check…" and its popup.
pub fn edit(
    ui: &mut UiState,
    workload: &WorkloadSizing,
    kinds: &kd_api::resources::KindList,
) -> Vec<Effect> {
    let key = workload.key.clone();
    let list = crate::palette::list_screen(&key, kinds);
    let mut effects =
        crate::drawer::open_object(ui, list, key.clone(), kd_api::detail::DetailTab::Yaml);
    effects.extend(crate::edit::start_with(
        ui,
        crate::drawer::table_of(&key),
        key,
        Proposal::of(workload),
    ));
    effects
}

/// The tab of a digit key, by the character it produces or by its place (AZERTY).
pub fn tab_key(input: &KeyInput) -> Option<SizingTab> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => text.parse::<u8>().ok(),
        _ => None,
    };
    let index = usize::from(produced.or(input.digit)?).checked_sub(1)?;
    SizingTab::ALL.get(index).copied()
}

/// Keys while the page has the focus (see the module documentation).
pub fn list_key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    if input.is(&KeyName::Escape) {
        if ui.detail.is_some() {
            return KeyOutcome::handled(crate::keys::close_detail(ui));
        }
        return KeyOutcome::ignored();
    }
    if ui.prometheus.is_none() {
        // The page has one button.
        return if input.is(&KeyName::Enter) {
            KeyOutcome::handled(crate::prometheus_setting::open(ui))
        } else {
            KeyOutcome::ignored()
        };
    }
    if let Some(tab) = tab_key(input) {
        set_tab(ui, tab);
        return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
    }
    if input.is_char("r") {
        return KeyOutcome::handled(refresh(ui));
    }
    if input.is_char("c") {
        return KeyOutcome::handled(vec![Effect::CopySizing]);
    }
    let stops = std::mem::take(&mut ui.sizing.stops);
    let at = current(&stops, ui.sizing.selected.as_ref());
    let toggles = |open: bool| {
        input.is(&KeyName::Enter)
            || (input.is(&KeyName::ArrowRight) && !open)
            || (input.is(&KeyName::ArrowLeft) && open)
    };
    if let Some(stop) = stops.get(at)
        && toggles(stop.open)
    {
        toggle(ui, stop);
        return KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())]);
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
    } else if input.is(&KeyName::ArrowRight) || input.is(&KeyName::ArrowLeft) {
        at
    } else {
        return KeyOutcome::ignored();
    };
    let Some(stop) = stops.get(target.min(last)) else {
        return KeyOutcome::handled(Vec::new());
    };
    ui.sizing.selected = Some(stop.id.clone());
    KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
}

#[cfg(test)]
mod tests;
