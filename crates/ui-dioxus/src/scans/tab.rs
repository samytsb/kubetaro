//! The tab "Scans" of a workload or of a Pod (X9 and X10 of `docs/behaviour.md`), without
//! drawing: for each container the vulnerabilities of its image, those with a fix first, then
//! the rules the object breaks. It reads when it opens, and at each "read again": not at each
//! change of the object. Drawn by [`crate::ui::scans_tab`].

use std::collections::BTreeSet;

use kd_api::detail::DetailTab;
use kd_api::scans::{
    BrokenRule, ContainerFinding, ContainerFlaws, ContainerScan, Flaw, ScanDoubt, ScanRead,
    WorkloadScans,
};
use kd_api::view::TableId;
use kd_api::{Command, ObjectKey, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::scans::keys;

use super::{FlawId, GapText, Note, Words, plain, safe, tool};
use crate::keys::Effect;
use crate::state::UiState;

/// The vulnerabilities that show before the folded ones.
const FIRST: usize = 8;

const HOUR: i64 = 60 * 60_000;

/// The object whose reports the tab needs now. `None`: the tab is not on screen, or the drawer
/// follows the selection of a list that still moves.
pub fn wanted(ui: &UiState) -> Option<&ObjectKey> {
    ui.detail
        .as_ref()
        .filter(|detail| detail.tab == DetailTab::Scans && detail.due.is_none())
        .map(|detail| &detail.key)
}

/// The last question sent, with its context generation.
pub type Sent = (u64, ObjectKey);

/// The command to send when the tab needs `wanted` and `sent` is the last question, and the
/// question then in force. `None`: nothing to send.
pub fn subscription(
    sent: Option<&Sent>,
    context_gen: u64,
    wanted: Option<&ObjectKey>,
) -> Option<(Command, Option<Sent>)> {
    match wanted {
        Some(key) => {
            let next = (context_gen, key.clone());
            let command = Command::AskWorkloadScans {
                key: Some(key.clone()),
            };
            (sent != Some(&next)).then_some((command, Some(next)))
        }
        None => sent.map(|_| (Command::AskWorkloadScans { key: None }, None)),
    }
}

/// Reads the reports of the object again.
pub fn refresh() -> Vec<Effect> {
    vec![Effect::Send {
        table: TableId::Pods,
        command: Command::RefreshWorkloadScans,
    }]
}

/// Shows the rows of the folded line `id`, or folds them.
pub fn toggle(ui: &mut UiState, id: &str) {
    if let Some(detail) = ui.detail.as_mut()
        && !detail.scans.remove(id)
    {
        detail.scans.insert(id.to_string());
    }
}

// ---------------------------------------------------------------- the lines of the tab

/// A vulnerability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlawRow {
    /// "Critical".
    pub severity: String,
    /// Its identifier.
    pub flaw: FlawId,
    /// The package, "×3" when the image has it three times.
    pub package: String,
    /// Its version in the image.
    pub installed: String,
    /// The versions without it, "–" when there is none.
    pub fixed: String,
    /// What it is.
    pub title: String,
}

/// A folded line, and its rows once open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlawFold {
    /// Its DOM key.
    pub id: String,
    /// "14 other critical and high with a fix".
    pub title: String,
    /// What it means.
    pub text: String,
    /// Its rows show.
    pub open: bool,
    /// The rows.
    pub rows: Vec<FlawRow>,
    /// "And 200 others, not listed."
    pub more: Option<String>,
}

/// A container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    /// Its name.
    pub name: String,
    /// It ends before the others start.
    pub init: bool,
    /// Its image.
    pub image: String,
    /// What is known of the image, a sentence each.
    pub notes: Vec<Note>,
    /// The first vulnerabilities.
    pub rows: Vec<FlawRow>,
    /// The others.
    pub folds: Vec<FlawFold>,
}

/// A rule the object breaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    /// The policy, or the number of the check.
    pub policy: String,
    /// The rule of the policy, or the title of the check.
    pub rule: String,
    /// "warning", "not checked", and what that means.
    pub tag: Option<(String, String)>,
    /// How bad it is to break it.
    pub severity: String,
    /// Who wrote it.
    pub tool: String,
    /// What it says.
    pub says: String,
}

/// The rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    /// Those that are broken.
    pub rows: Vec<Broken>,
    /// What is said when there is none, or when a report is old.
    pub notes: Vec<Note>,
}

/// The tab in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabPage {
    /// What was not read.
    pub gaps: Vec<GapText>,
    /// The containers, when Trivy writes about images here.
    pub containers: Vec<Container>,
    /// No container is known: what that means.
    pub nothing: Option<Note>,
    /// The rules, when something here writes about them.
    pub rules: Option<Rules>,
}

/// The tab for `scans`, whose unfolded lines are `open`. `None`: it is not read yet.
pub fn page(
    catalog: &Catalog,
    scans: &WorkloadScans,
    open: &BTreeSet<String>,
    now: UnixMillis,
) -> Option<TabPage> {
    scans.read_at?;
    let words = Words {
        catalog,
        now,
        all: false,
    };
    let containers: Vec<Container> = scans
        .containers
        .iter()
        .map(|container| words.container(container, scans, open))
        .collect();
    let about_images = scans.tools.images;
    Some(TabPage {
        gaps: scans.gaps.iter().map(|gap| words.gap(gap)).collect(),
        nothing: (about_images && containers.is_empty()).then(|| {
            if is_refused(scans, true) {
                return words.refused();
            }
            Note {
                strong: words.text(keys::NO_REPORT),
                text: words.text(keys::NO_CONTAINER_TEXT),
            }
        }),
        containers: if about_images { containers } else { Vec::new() },
        rules: scans.tools.rules().then(|| words.broken_rules(scans)),
    })
}

/// Whether a list of the reports was not read: of the images, or of the rules.
fn is_refused(scans: &WorkloadScans, images: bool) -> bool {
    let mut gaps = scans.gaps.iter();
    gaps.any(|gap| (gap.read == ScanRead::Images) == images)
}

impl Words<'_> {
    fn container(
        &self,
        container: &ContainerScan,
        scans: &WorkloadScans,
        open: &BTreeSet<String>,
    ) -> Container {
        let mut own = Container {
            name: safe(&container.name),
            init: container.init,
            image: safe(&container.image),
            notes: Vec::new(),
            rows: Vec::new(),
            folds: Vec::new(),
        };
        match &container.finding {
            ContainerFinding::Unscanned if is_refused(scans, true) => {
                own.notes.push(self.refused());
            }
            ContainerFinding::Unscanned => own.notes.push(self.unscanned(false)),
            ContainerFinding::Unreadable(why) => own.notes.push(Note {
                strong: self.text(keys::WHOLE_FAILED),
                text: self.why(*why, None),
            }),
            ContainerFinding::Read(flaws) => self.flaws(flaws, &container.name, open, &mut own),
        }
        own
    }

    fn flaws(
        &self,
        read: &ContainerFlaws,
        container: &str,
        open: &BTreeSet<String>,
        own: &mut Container,
    ) {
        if read.doubt == Some(ScanDoubt::ImageChanged) {
            let image = safe(read.scanned.as_deref().unwrap_or_default());
            own.notes.push(Note {
                strong: self.text(keys::CHANGED),
                text: self.with(keys::CHANGED_FROM, &[("image", &image)]),
            });
        }
        let few = self.few(&read.counts);
        let serious = usize::from(read.counts.critical > 0) + usize::from(read.counts.high > 0);
        let (first, rest) = few.split_at(serious.min(few.len()));
        let mut counts = Note {
            strong: first.join(", "),
            text: rest.join(", "),
        };
        if few.is_empty() {
            counts.text = self.text(keys::NOTHING);
        } else {
            if !first.is_empty() && !rest.is_empty() {
                counts.strong.push_str(", ");
            }
            counts.text.push('.');
        }
        if let Some(scanned) = self.scanned(read) {
            counts.text = format!("{} {scanned}.", counts.text);
        }
        own.notes.push(counts);
        if read.doubt == Some(ScanDoubt::Old) {
            own.notes.push(plain(self.text(keys::OLD_TITLE)));
        }
        if read.system.ended {
            let system = safe(&read.system.name);
            own.notes.push(Note {
                strong: self.with(keys::ENDED, &[("system", &system)]),
                text: self.text(keys::ENDED_TEXT),
            });
        }
        let is_serious = |flaw: &&Flaw| flaw.severity <= kd_api::scans::FlawSeverity::High;
        let of = |serious: bool, fixed: Option<bool>| -> Vec<&Flaw> {
            read.flaws
                .iter()
                .filter(|flaw| is_serious(flaw) == serious)
                .filter(|flaw| fixed.is_none_or(|fixed| flaw.fixed.is_some() == fixed))
                .collect()
        };
        let fixable = of(true, Some(true));
        let (first, others) = fixable.split_at(FIRST.min(fixable.len()));
        own.rows = first.iter().map(|flaw| self.flaw(flaw)).collect();
        let minor = read.counts.total() - read.counts.serious();
        let minor_fixable = read.fixable.total().saturating_sub(read.fixable.serious());
        let minor_text = match minor_fixable {
            0 => String::new(),
            count => self.counted(keys::TAB_MINOR_TEXT, count, &[]),
        };
        let folds = [
            (
                "fix",
                keys::TAB_MORE_FIX,
                read.fixable.serious().saturating_sub(copies(first)),
                String::new(),
                others.to_vec(),
            ),
            (
                "no-fix",
                keys::TAB_NO_FIX,
                read.counts.serious().saturating_sub(read.fixable.serious()),
                self.text(keys::TAB_NO_FIX_TEXT),
                of(true, Some(false)),
            ),
            ("minor", keys::TAB_MINOR, minor, minor_text, of(false, None)),
        ];
        own.folds = folds
            .into_iter()
            .filter(|(_, _, count, _, _)| *count > 0)
            .map(|(group, key, count, text, flaws)| {
                let id = format!("{container}/{group}");
                let open = open.contains(&id);
                let left = count.saturating_sub(copies(&flaws));
                FlawFold {
                    title: self.counted(key, count, &[]),
                    text,
                    open,
                    rows: match open {
                        true => flaws.iter().map(|flaw| self.flaw(flaw)).collect(),
                        false => Vec::new(),
                    },
                    more: (open && left > 0).then(|| self.counted(keys::MORE_FLAWS, left, &[])),
                    id,
                }
            })
            .collect();
    }

    /// "Scanned 2 days ago, on debian 12.5".
    fn scanned(&self, read: &ContainerFlaws) -> Option<String> {
        let hours = self.now.saturating_sub(read.scanned_at?).max(0) / HOUR;
        let count = |hours: i64| u64::try_from(hours).unwrap_or(0);
        let scanned = match hours {
            0 => self.text(keys::SCANNED_NOW),
            1..48 => self
                .catalog
                .text_count(keys::SCANNED_HOURS, count(hours), &[]),
            _ => self
                .catalog
                .text_count(keys::SCANNED_DAYS, count(hours / 24), &[]),
        };
        Some(match read.system.name.as_str() {
            "" => scanned,
            system => {
                let system = safe(system);
                self.with(
                    keys::SCANNED_ON,
                    &[("scanned", &scanned), ("system", &system)],
                )
            }
        })
    }

    fn flaw(&self, flaw: &Flaw) -> FlawRow {
        let package = safe(&flaw.package);
        FlawRow {
            severity: self.severity(flaw.severity),
            flaw: FlawId {
                id: safe(&flaw.id),
                link: flaw.link.clone(),
            },
            package: match flaw.copies {
                0 | 1 => package,
                copies => format!("{package} ×{copies}"),
            },
            installed: safe(&flaw.installed),
            fixed: flaw.fixed.as_deref().map_or("–".to_string(), safe),
            title: safe(&flaw.title),
        }
    }

    fn broken_rules(&self, scans: &WorkloadScans) -> Rules {
        let mut notes = Vec::new();
        if scans.rules.is_empty() {
            notes.push(if is_refused(scans, false) {
                self.refused()
            } else if scans.found.rules() {
                plain(self.text(keys::NO_BROKEN_RULE))
            } else {
                Note {
                    strong: self.text(keys::NO_REPORT),
                    text: self.text(keys::NO_RULE_REPORT_TEXT),
                }
            });
        }
        if self.is_old(scans.ruled_at) {
            notes.push(plain(self.text(keys::RULES_OLD_TITLE)));
        }
        Rules {
            rows: scans.rules.iter().map(|rule| self.broken(rule)).collect(),
            notes,
        }
    }

    fn broken(&self, rule: &BrokenRule) -> Broken {
        let policy = safe(&rule.policy);
        let named = [&rule.rule, &rule.title]
            .into_iter()
            .find(|name| !name.is_empty() && **name != rule.policy);
        Broken {
            policy,
            rule: named.map(|name| safe(name)).unwrap_or_default(),
            tag: self.outcome(rule.outcome),
            severity: self.severity(rule.severity),
            tool: tool(&rule.source),
            says: safe(&rule.message),
        }
    }
}

/// How many times the image has `flaws`, as its report counts them.
fn copies(flaws: &[&Flaw]) -> u32 {
    flaws
        .iter()
        .fold(0, |sum, flaw| flaw.copies.saturating_add(sum))
}
