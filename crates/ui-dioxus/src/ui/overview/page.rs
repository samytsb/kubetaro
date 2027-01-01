//! What every part of the Overview reads, gathered once per drawing: the window, the
//! counts of this second, the history, what is marked, and the counts made again for it.
//!
//! The headline, the charts, the names of the zones and the keyboard all start from a
//! [`Page`], so that two figures of one thing cannot differ.

use std::rc::Rc;

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::fleet::{
    FLEET_MAX_NODES, FleetNode, FleetPlan, FleetSnapshot, NodeSource, NodesUnread, PodCoverage,
    PodTrouble, Seat,
};
use kd_api::issues::{Issue, IssueList, IssueSource};
use kd_api::overview::{
    OverviewBucket, OverviewRange, OverviewSeries, OverviewSummary, PodCounts, Reading,
};
use kd_api::usage::UsageSnapshot;
use kd_api::view::ListView;
use kd_api::{Freshness, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::keys as ui_keys;
use kd_catalog::overview::keys as ov;
use kd_catalog::room::keys;

use super::super::View;
use super::{DAY, MINUTE, minutes_text};
use crate::keys::Effect;
use crate::overview::deck::Deck;
use crate::overview::lead::{self, Gap, Plot, Point};
use crate::overview::marks::Mark;
use crate::overview::{
    History, Moment, Past, Question, Stop, Tally, Target, history, kinds, moment, open, pin,
};
use crate::state::{Region, Screen, UiState};
use crate::text::{Weight, display_safe, ui_text_width};

/// The issues that have a number on the page: on the chart, and in the list.
pub(crate) const NUMBERED: usize = 5;

/// A lane under the lead chart: what moved with the failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    /// Container restarts.
    Restarts,
    /// Warning Events.
    Warnings,
    /// ExternalSecret syncs, the failed ones downward.
    Syncs,
    /// Nodes that are not ready or cordoned.
    Nodes,
}

impl Lane {
    /// The list a click on it opens.
    pub fn target(self) -> Target {
        match self {
            Lane::Restarts => Target::PodsByRestarts,
            Lane::Warnings => Target::Kind {
                kind: kinds::events(),
                namespace: None,
            },
            Lane::Syncs => Target::View(Screen::ExternalSecrets, ListView::Failing),
            Lane::Nodes => Target::Kind {
                kind: kinds::nodes(),
                namespace: None,
            },
        }
    }

    /// The key of its name.
    pub fn name(self) -> &'static str {
        match self {
            Lane::Restarts => keys::LANE_RESTARTS,
            Lane::Warnings => keys::LANE_WARNINGS,
            Lane::Syncs => keys::LANE_SYNCS,
            Lane::Nodes => keys::LANE_NODES,
        }
    }
}

/// The Nodes of a period that are not ready or cordoned.
pub(crate) fn unavailable(bucket: &OverviewBucket) -> Option<u32> {
    Some(bucket.nodes_total?.saturating_sub(bucket.nodes_ready?))
}

/// What the headline tells.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Story<'a> {
    /// The first Pods are not read yet.
    Waiting,
    /// A period of the past.
    Past(Moment),
    /// The first open issue.
    Issue(&'a Issue),
    /// So many Pods fail, and no issue names them yet.
    Failing(u32),
    /// No Pod could be read: nothing says how the cluster is.
    Unread {
        /// The Nodes could not be read either.
        nodes: bool,
        /// The account may list no Pod; else their list failed.
        refused: bool,
    },
    /// Nothing is wrong in what was read, and a source of the problems was not.
    Partly,
    /// All is well.
    Calm,
}

/// Where a sentence stands: in the place of what it explains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// The first column of the second row: no cabinet is drawn.
    Cabinets,
    /// The third one: the free room is not known.
    Free,
    /// The right end of the last line.
    Foot,
}

/// A sentence about what the page cannot show of the Nodes, and the check to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    /// Where it stands.
    pub place: Place,
    /// The sentence.
    pub text: String,
    /// `kubectl auth can-i …`, when a right is missing.
    pub command: Option<String>,
}

/// What no Pod has asked for, on all the Nodes or on one. A Node that is not ready, or
/// cordoned, takes no Pod: what is left on it is counted apart and is not free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Free {
    /// Thousandths of a core.
    pub cpu: Amounts,
    /// MiB of memory.
    pub memory: Amounts,
    /// Pod places.
    pub pods: Amounts,
    /// Pods that ask for nothing: they are in none of these figures.
    pub silent: u32,
}

/// One resource of the free room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Amounts {
    /// What the Nodes offer.
    pub offered: u64,
    /// What the Pods ask for.
    pub asked: u64,
    /// What is left on the Nodes that take no Pod.
    pub closed: u64,
    /// What is really used, as metrics-server measured it. `None` when it did not, or when
    /// a ready Node is missing: a sum with a hole would be a lie. Never for the Pod places.
    pub used: Option<u64>,
}

impl Amounts {
    /// What a new Pod can take.
    pub fn left(&self) -> u64 {
        self.offered.saturating_sub(self.asked + self.closed)
    }
}

impl Free {
    /// The sum over `nodes`; `None` when one of them does not say: a sum with a hole would
    /// be a lie.
    fn of<'a>(nodes: impl Iterator<Item = &'a FleetNode>, usage: &UsageSnapshot) -> Option<Free> {
        let mut sum = Free::default();
        let mut any = false;
        let mut used = usage.measures_nodes().then_some((0_u64, 0_u64));
        for node in nodes {
            let meters = usage.nodes.get(&node.name).map(|usage| usage.meters);
            let own = meters.and_then(|meters| meters.cpu.used.zip(meters.memory.used));
            used = match (used, own) {
                (Some((cpu, memory)), Some(own)) => {
                    Some((cpu + u64::from(own.0), memory + u64::from(own.1)))
                }
                // A Node that is down runs nothing.
                (used, None) if node.ready == Some(false) => used,
                _ => None,
            };
            let asked = node.requested?;
            let offer = node.allocatable;
            let open = node.ready == Some(true) && !node.cordoned;
            for (amounts, offered, taken) in [
                (&mut sum.cpu, u64::from(offer.cpu_milli?), asked.cpu_milli),
                (
                    &mut sum.memory,
                    u64::from(offer.memory_mib?),
                    asked.memory_mib,
                ),
                (&mut sum.pods, u64::from(offer.pods?), u32::from(asked.pods)),
            ] {
                let taken = u64::from(taken);
                amounts.offered += offered;
                amounts.asked += taken;
                if !open {
                    amounts.closed += offered.saturating_sub(taken);
                }
            }
            sum.silent += u32::from(asked.without_request);
            any = true;
        }
        sum.cpu.used = used.map(|(cpu, _)| cpu);
        sum.memory.used = used.map(|(_, memory)| memory);
        any.then_some(sum)
    }
}

/// The Overview of one drawing.
pub(crate) struct Page<'a> {
    /// The drawing it is of.
    pub view: &'a View,
    /// The geometry.
    pub deck: Deck,
    /// The summary, once it arrived.
    pub summary: Option<&'a OverviewSummary>,
    /// The history, once it arrived.
    pub series: Option<&'a OverviewSeries>,
    /// The Nodes and the Pods, once the Pods are read.
    pub fleet: Option<&'a FleetSnapshot>,
    /// The open issues, in their order.
    pub issues: &'a [Issue],
    /// Every list of Pods was refused, or could not be read: the page counts none, not even
    /// zero.
    pub unread: bool,
    /// The Pods by status at this second.
    pub now: Option<PodCounts>,
    /// The periods of the history.
    pub points: Vec<Point>,
    /// Its holes.
    pub gaps: Vec<Gap>,
    /// The lanes that are drawn.
    pub lanes: Vec<Lane>,
    /// The lead chart.
    pub plot: Option<Plot>,
    /// What is marked.
    pub mark: Mark,
    /// The moment marked, in the history.
    pub moment: Option<Moment>,
    /// The Pods counted again for what is marked.
    pub tally: Rc<Tally>,
}

impl<'a> Page<'a> {
    /// The page of `view`.
    pub fn of(view: &'a View) -> Page<'a> {
        let deck = Deck::of(view.ui.window, crate::frame::sidebar_width(&view.ui));
        let summary = view.data.overview_summary.as_deref();
        let fleet = Some(view.frame.fleet.as_ref()).filter(|fleet| fleet.epoch != 0);
        let list = view.data.issues.as_deref();
        let unread = match fleet {
            _ if list.is_some_and(IssueList::pods_failed) => true,
            // A namespace has not answered yet.
            _ if list.is_some_and(|list| list.unanswered.contains(&IssueSource::Pods)) => false,
            Some(fleet) => fleet.coverage == PodCoverage::Namespaces(0),
            // An account that reads some namespaces has the refusal of the whole list too.
            None => summary.is_some_and(|summary| {
                matches!(summary.pods.freshness, Freshness::Forbidden { .. })
                    && summary.pods.counts.total() == 0
            }),
        };
        // Without a Pod to count, every period of the history would be a zero.
        let series = view
            .data
            .overview_series
            .as_deref()
            .filter(|series| !unread && !series.buckets.is_empty());
        let issues = list.map_or(&[][..], |list| &list.open);
        let untracked = |summary: &&OverviewSummary| summary.pods.freshness == Freshness::Untracked;
        let now = match fleet {
            _ if unread => None,
            // The Nodes came first: no Pod was counted yet.
            Some(fleet)
                if fleet.counts.total() == 0 && summary.is_some_and(|of| untracked(&of)) =>
            {
                None
            }
            Some(fleet) => Some(fleet.counts),
            None => summary
                .filter(|summary| !untracked(summary))
                .map(|summary| summary.pods.counts),
        };
        let lanes = series.map_or_else(Vec::new, |series| lanes(summary, series));
        let numbered = series.is_some_and(|series| {
            let from = series
                .buckets
                .first()
                .map_or(series.at, |first| first.start);
            let inside =
                |issue: &Issue| issue.since.is_some_and(|since| lead::on_chart(from, since));
            issues.iter().take(NUMBERED).any(inside)
        });
        let mut mark = view.ui.marks.shown();
        let moment = mark
            .moment
            .and_then(|start| moment(series?, start))
            // The period under way is now.
            .filter(|at| series.is_some_and(|series| at.index + 1 < series.buckets.len()));
        if moment.is_none() {
            mark.moment = None;
        }
        let tally = fleet.map_or_else(Rc::default, |fleet| {
            tally(view, fleet, &mark, moment.map(|at| at.end))
        });
        Page {
            view,
            deck,
            summary,
            series,
            fleet,
            issues,
            unread,
            now,
            points: series.map_or_else(Vec::new, |series| lead::points(series, now.as_ref())),
            gaps: series.map_or_else(Vec::new, lead::gaps),
            plot: series.map(|series| Plot::of(&deck, series, lanes.len(), numbered)),
            lanes,
            mark,
            moment,
            tally,
        }
    }

    /// The texts.
    pub fn catalog(&self) -> &'a Catalog {
        self.view.catalog()
    }

    /// The Pods by status at the moment marked, or now; `None` when nothing was counted.
    pub fn counts(&self) -> Option<PodCounts> {
        match self.moment {
            Some(at) => self.series?.buckets.get(at.index)?.pods,
            None => self.now,
        }
    }

    /// The period whose sums the lanes write: the one marked, else the last one that holds
    /// a minute.
    pub fn period(&self) -> Option<&'a OverviewBucket> {
        let series = self.series?;
        match self.moment {
            Some(at) => series.buckets.get(at.index),
            None => series
                .buckets
                .iter()
                .rev()
                .take(2)
                .find(|bucket| bucket.covered > 0)
                .or(series.buckets.last()),
        }
    }

    /// The history holds no period yet: there is no curve to draw.
    pub fn starting(&self) -> bool {
        self.series
            .is_none_or(|series| history(series) == History::Starting)
    }

    /// Nothing fails or waits now: the lead chart shows what runs.
    pub fn flows(&self) -> bool {
        self.now
            .is_some_and(|now| now.failing() == 0 && now.pending == 0)
    }

    /// The issues that have a number, with it.
    pub fn numbered(&self) -> impl Iterator<Item = (usize, &'a Issue)> + use<'a> {
        self.issues.iter().take(NUMBERED).enumerate()
    }

    /// How many issues are open: the list of the host is cut, and says by how many.
    pub fn open_count(&self) -> u64 {
        let list = self.view.data.issues.as_deref();
        (self.issues.len() + list.map_or(0, |list| list.more_open as usize)) as u64
    }

    /// The account may not list the Nodes, or their reading failed.
    fn nodes_unread(&self) -> bool {
        match self.fleet {
            Some(fleet) => matches!(
                fleet.source,
                NodeSource::SeenByPods {
                    why: NodesUnread::Forbidden | NodesUnread::Failed(_)
                }
            ),
            None => self.summary.is_some_and(|summary| {
                let nodes = &summary.kinds.nodes;
                matches!(nodes, Reading::Forbidden { .. } | Reading::Failed { .. })
            }),
        }
    }

    /// The headline.
    pub fn story(&self) -> Story<'a> {
        if let Some(at) = self.moment {
            return Story::Past(at);
        }
        if let Some(issue) = self.issues.first() {
            return Story::Issue(issue);
        }
        if self.unread {
            return Story::Unread {
                nodes: self.nodes_unread(),
                refused: !(self.view.data.issues.as_deref()).is_some_and(IssueList::pods_failed),
            };
        }
        match self.now {
            Some(now) if now.failing() > 0 => Story::Failing(now.failing()),
            Some(_) if !self.answered() => Story::Waiting,
            Some(_) if self.unread_sources().is_empty() => Story::Calm,
            Some(_) => Story::Partly,
            None => Story::Waiting,
        }
    }

    /// Every source of the problems has answered: until then nothing says that all is well.
    pub fn answered(&self) -> bool {
        let issues = self.view.data.issues.as_deref();
        crate::issues::answered(issues, self.summary, &self.view.frame.kinds)
    }

    /// Whether `lane` was counted in `bucket`. The period under way may hold no whole minute
    /// yet: it counts from the time its source is read.
    pub fn is_counted(&self, lane: Lane, bucket: &OverviewBucket) -> bool {
        if bucket.covered > 0 {
            return true;
        }
        let read = |freshness: &Freshness| freshness.is_live();
        let answers = |summary: &OverviewSummary| match lane {
            Lane::Restarts => {
                let pods = &summary.pods.freshness;
                // The account reads some namespaces: the whole list is refused.
                read(pods) || matches!(pods, Freshness::Forbidden { .. })
            }
            Lane::Warnings => read(&summary.warnings.freshness),
            Lane::Syncs => read(&summary.external_secrets.freshness),
            // Their own count says whether they were read. They are read by turns, and keep the
            // last answer: the watch of the Pods says whether the cluster still gives one.
            Lane::Nodes => summary.pods.freshness.dated_at().is_none(),
        };
        self.is_under_way(bucket) && self.summary.is_some_and(answers)
    }

    /// The sources of the problems that were refused or that failed.
    pub fn unread_sources(&self) -> Vec<crate::issues::Unread> {
        crate::issues::unread(self.view.data.issues.as_deref(), self.summary)
    }

    /// What `lane` counts in `bucket`, in words: "1 440 redémarrages". The syncs say what failed
    /// when something did. `None`: nothing was counted there.
    pub fn lane_says(&self, lane: Lane, bucket: &OverviewBucket) -> Option<(u32, String)> {
        if !self.is_counted(lane, bucket) {
            return None;
        }
        let (count, key) = match lane {
            Lane::Restarts => (bucket.restarts, keys::RESTARTS),
            Lane::Warnings => (bucket.warnings, keys::WARNINGS),
            Lane::Syncs if bucket.syncs_failed > 0 => (bucket.syncs_failed, keys::FAILED_SYNCS),
            Lane::Syncs => (bucket.syncs_succeeded, keys::SYNCS),
            Lane::Nodes => (self.unavailable_nodes(bucket)?, keys::UNAVAILABLE_NODES),
        };
        let text = self.catalog().text_count(key, u64::from(count), &[]);
        Some((count, text))
    }

    /// [`unavailable`]; the period under way may have no count yet: its end is now.
    pub fn unavailable_nodes(&self, bucket: &OverviewBucket) -> Option<u32> {
        let now = || {
            let nodes = self.summary?.kinds.nodes.value()?;
            self.is_under_way(bucket)
                .then(|| nodes.total() - nodes.ready)
        };
        unavailable(bucket).or_else(now)
    }

    fn is_under_way(&self, bucket: &OverviewBucket) -> bool {
        let last = self.series.and_then(|series| series.buckets.last());
        last.is_some_and(|last| last.start == bucket.start)
    }

    /// Every Node is drawn as a cell.
    pub fn has_cabinets(&self) -> bool {
        self.fleet.is_some_and(|fleet| {
            fleet.plan != FleetPlan::Flat && fleet.seats.iter().any(Option::is_some)
        })
    }

    /// The Pods are in namespaces. The fleet keeps the slot of a namespace whose last Pod is
    /// gone.
    pub fn has_namespaces(&self) -> bool {
        !self.unread
            && self
                .fleet
                .is_some_and(|fleet| fleet.namespaces.iter().any(|of| of.total > 0))
    }

    /// The free room, of the Node marked or of all of them; `None` when the app does not
    /// know it, and at a moment: it has no history.
    pub fn free(&self) -> Option<Free> {
        let fleet = self.fleet.filter(|_| self.moment.is_none())?;
        if !matches!(fleet.source, NodeSource::Read { .. }) || fleet.coverage != PodCoverage::All {
            return None;
        }
        let usage = &self.view.frame.usage;
        let all = Free::of(fleet.seats.iter().flatten().map(AsRef::as_ref), usage)?;
        match self.marked_node() {
            Some((_, node)) => Free::of(std::iter::once(node), usage).or(Some(all)),
            None => Some(all),
        }
    }

    /// The Node marked.
    pub fn marked_node(&self) -> Option<(Seat, &'a FleetNode)> {
        let seat = self.mark.seat?;
        Some((seat, self.fleet?.node(seat)?))
    }

    /// The Nodes were read and there is none.
    pub fn no_nodes(&self) -> bool {
        self.fleet.is_some_and(|fleet| {
            matches!(fleet.source, NodeSource::Read { .. })
                && fleet.unplaced == 0
                && !fleet.seats.iter().any(Option::is_some)
        })
    }

    /// What the page cannot show of the Nodes, and why (O3).
    pub fn notes(&self) -> Vec<Note> {
        let Some(fleet) = self.fleet else {
            return Vec::new();
        };
        let catalog = self.catalog();
        let nodes = fleet.seats.iter().flatten().count() as u64;
        // The Nodes that run a visible Pod are drawn: what is missing is the free room.
        let missing = if nodes == 0 {
            Place::Cabinets
        } else {
            Place::Free
        };
        let mut notes = Vec::new();
        let mut say = |place: Place, text: String, command: Option<String>| {
            notes.push(Note {
                place,
                text,
                command,
            });
        };
        match &fleet.source {
            NodeSource::Waiting => {}
            // In a calm cluster the headline says it.
            NodeSource::Read { .. } if self.no_nodes() => {
                if !matches!(self.story(), Story::Calm) {
                    say(Place::Cabinets, catalog.text(keys::NO_NODES), None);
                }
            }
            NodeSource::Read { truncated, .. } => {
                let flat = fleet.plan == FleetPlan::Flat;
                if flat {
                    let count = catalog.count(nodes);
                    let limit = catalog.count(FLEET_MAX_NODES as u64);
                    let values = [("count", count.as_str()), ("limit", limit.as_str())];
                    let text = catalog.text_with(keys::TOO_MANY, &values);
                    say(Place::Cabinets, text, None);
                }
                if *truncated {
                    let count = catalog.count(nodes);
                    let text = catalog.text_with(keys::TRUNCATED, &[("count", &count)]);
                    say(if flat { Place::Cabinets } else { Place::Foot }, text, None);
                }
            }
            NodeSource::SeenByPods { why } => match why {
                NodesUnread::Forbidden => {
                    let text = if nodes == 0 {
                        catalog.text(keys::NODES_REFUSED_NONE)
                    } else {
                        catalog.text_count(keys::NODES_REFUSED, nodes, &[])
                    };
                    say(missing, text, self.check("nodes"));
                }
                NodesUnread::Failed(code) => {
                    let nodes = (param::KIND.to_string(), "nodes".to_string());
                    let now = self.view.frame.now;
                    let reason = catalog.label(*code, &kd_api::Params::from([nodes]), now);
                    let text = catalog.text_with(keys::NODES_FAILED, &[("reason", &reason)]);
                    say(missing, text, None);
                }
                NodesUnread::Offline => say(missing, catalog.text(keys::NODES_OFFLINE), None),
            },
        }
        // With no Pod at all the headline says it.
        if let PodCoverage::Namespaces(count @ 1..) = fleet.coverage {
            let text = catalog.text_count(keys::PODS_PARTIAL, u64::from(count), &[]);
            say(Place::Free, text, None);
        }
        if fleet.unplaced > 0 {
            let text = catalog.text_count(keys::UNPLACED, u64::from(fleet.unplaced), &[]);
            say(Place::Foot, text, None);
        }
        notes
    }

    /// The height of the content of the slab: more than the slab when a sentence is longer
    /// than its part, or when a refusal on the last line has its check under it.
    pub fn content(&self, notes: &[Note]) -> f32 {
        let deck = &self.deck;
        let size = deck.size;
        let of = |place: Place, width: f32| -> f32 {
            let here = notes.iter().filter(|note| note.place == place);
            here.map(|note| {
                let text = ui_text_width(&note.text, size.pick(12.0, 13.0), Weight::Regular);
                let lines = (text / f64::from(width.max(1.0))).ceil() as f32;
                let check = if note.command.is_some() { 30.0 } else { 0.0 };
                lines * size.pick(17.0, 19.0) + check + 6.0
            })
            .sum()
        };
        let [(_, first), _, (_, third)] = deck.columns;
        let most = of(Place::Cabinets, first).max(of(Place::Free, third));
        // At a moment too: the slab keeps its height.
        let refused = self
            .summary
            .is_some_and(|summary| LastLine { summary }.refused());
        deck.content(
            deck.row.head + most - deck.row.h,
            if refused { 20.0 } else { 0.0 },
        )
    }

    /// The check of the right to list `resource`, in the context in use, quoted for the
    /// shell: the readings list every namespace, so it does too.
    pub fn check(&self, resource: &str) -> Option<String> {
        kd_shell::can_i_list_all_namespaces(resource, self.view.frame.context_name())
            .map(|command| display_safe(&command).into_owned())
    }

    /// The two readings of the last line; `None` before the first summary, and at a moment:
    /// they have no history.
    pub fn last_line(&self) -> Option<LastLine<'a>> {
        let summary = self.summary.filter(|_| self.moment.is_none())?;
        Some(LastLine { summary })
    }

    // -------------------------------------------------------------- the keyboard

    /// The stop has the mark of the keyboard. Behind a dialog, the keys are for the dialog.
    pub fn at_stop(&self, stop: Stop) -> bool {
        let ui = &self.view.ui;
        ui.focus == Region::Table
            && ui.overview.cursor == Some(stop)
            && super::super::behind_inert(self.view).is_none()
    }

    /// The index the mark of the keyboard has in `stop`.
    pub fn marked(&self, stop: Stop) -> Option<usize> {
        self.view.ui.overview.mark.filter(|_| self.at_stop(stop))
    }

    /// The classes of a stop.
    pub fn stop_class(&self, base: &str, stop: Stop) -> String {
        if self.at_stop(stop) {
            format!("{base} cur")
        } else {
            base.to_string()
        }
    }
}

/// The two readings of the last line.
#[derive(Clone, Copy)]
pub(crate) struct LastLine<'a> {
    summary: &'a OverviewSummary,
}

impl<'a> LastLine<'a> {
    /// The volume claims.
    pub fn claims(&self) -> &'a Reading<kd_api::overview::PvcCounts> {
        &self.summary.kinds.persistent_volume_claims
    }

    /// The Services.
    pub fn services(&self) -> &'a Reading<kd_api::overview::ServiceCounts> {
        &self.summary.kinds.services
    }

    /// The endpoints of the Services.
    pub fn endpoints(&self) -> &'a Reading<kd_api::overview::EndpointCounts> {
        &self.summary.kinds.endpoints
    }

    /// Whether one was refused: its check takes a line of its own.
    fn refused(&self) -> bool {
        matches!(self.claims(), Reading::Forbidden { .. })
            || matches!(self.services(), Reading::Forbidden { .. })
    }
}

/// The lanes of `series` that say something: that of the warnings goes away when the Events
/// are refused and none was ever counted, that of the syncs in a cluster without an
/// ExternalSecret, that of the Nodes while they were never read.
fn lanes(summary: Option<&OverviewSummary>, series: &OverviewSeries) -> Vec<Lane> {
    let mut lanes = vec![Lane::Restarts];
    let refused = summary
        .is_some_and(|summary| matches!(summary.warnings.freshness, Freshness::Forbidden { .. }));
    if !refused || series.buckets.iter().any(|bucket| bucket.warnings > 0) {
        lanes.push(Lane::Warnings);
    }
    let synced = |bucket: &OverviewBucket| bucket.syncs_succeeded + bucket.syncs_failed > 0;
    if summary.is_none_or(|summary| summary.external_secrets.total > 0)
        || series.buckets.iter().any(synced)
    {
        lanes.push(Lane::Syncs);
    }
    if series.buckets.iter().any(|b| unavailable(b).is_some()) {
        lanes.push(Lane::Nodes);
    }
    lanes
}

/// The Pods of `fleet` that answer `mark` at `end`, counted once per question: a movement
/// of the pointer that changes nothing counts nothing again.
fn tally(view: &View, fleet: &FleetSnapshot, mark: &Mark, end: Option<UnixMillis>) -> Rc<Tally> {
    let question = Question::of(fleet, mark, end);
    let mut kept = view.handles.tally;
    if let Some((of, tally)) = kept.peek().as_ref()
        && *of == question
    {
        return tally.clone();
    }
    let tally = Rc::new(Tally::of(fleet, &question));
    kept.set(Some((question, tally.clone())));
    tally
}

// ------------------------------------------------------------------ gestures

/// Points at `mark`, from a chart. The same as before draws nothing again.
pub(crate) fn point(view: &View, mark: Mark) {
    if view.state.peek().marks.point != mark {
        view.update(|ui| {
            // The pointer takes over from the keyboard.
            ui.overview.mark = None;
            ui.marks.point(mark);
            Vec::new()
        });
    }
}

/// The handler of a pointer that leaves what it pointed at.
pub(crate) fn leave(view: &View) -> impl FnMut(MouseEvent) + 'static {
    let view = view.clone();
    move |_| point(&view, Mark::default())
}

/// The handler of a pointer that comes on `mark`.
pub(crate) fn enter(view: &View, mark: Mark) -> impl FnMut(MouseEvent) + 'static {
    let view = view.clone();
    move |_| point(&view, mark.clone())
}

/// The handler of a click that opens `target`.
pub(crate) fn opens(view: &View, target: Target) -> impl FnMut(MouseEvent) + 'static {
    let view = view.clone();
    move |event: MouseEvent| {
        event.stop_propagation();
        go(&view, target.clone());
    }
}

/// Opens `target`: nothing is pointed at any more.
pub(crate) fn go(view: &View, target: Target) {
    view.update(move |ui| leave_for(ui, target));
}

fn leave_for(ui: &mut UiState, target: Target) -> Vec<Effect> {
    ui.marks.clear();
    open(ui, target)
}

/// The handler of a click that pins `mark`, or opens it when it is pinned already.
pub(crate) fn pins(view: &View, mark: Mark) -> impl FnMut(MouseEvent) + 'static {
    let view = view.clone();
    move |event: MouseEvent| {
        event.stop_propagation();
        let mark = mark.clone();
        view.update(move |ui| pin(ui, mark));
    }
}

// ------------------------------------------------------------------ marks and words

/// The mark of a status.
pub(crate) fn of_trouble(trouble: PodTrouble) -> Mark {
    Mark {
        trouble: Some(trouble),
        ..Mark::default()
    }
}

/// The mark of a Node.
pub(crate) fn of_seat(seat: Seat) -> Mark {
    Mark {
        seat: Some(seat),
        ..Mark::default()
    }
}

/// The mark of an issue.
pub(crate) fn of_issue(issue: &Issue) -> Mark {
    Mark {
        issue: Some(issue.id.clone()),
        ..Mark::default()
    }
}

/// The name of a status that is not Running, as the lists write it.
pub(in crate::ui) fn trouble_name(catalog: &Catalog, trouble: PodTrouble) -> String {
    catalog.text(match trouble {
        PodTrouble::CrashLoop => ov::STATUS_CRASH_LOOP,
        PodTrouble::ImagePull => ov::STATUS_IMAGE_PULL,
        PodTrouble::OtherFailure => ov::STATUS_FAILED,
        PodTrouble::Pending => ov::STATUS_PENDING,
    })
}

/// The colour of a status, as a class.
pub(crate) fn trouble_class(trouble: PodTrouble) -> &'static str {
    match trouble {
        PodTrouble::CrashLoop => "k-crash",
        PodTrouble::ImagePull => "k-image",
        PodTrouble::OtherFailure => "k-other",
        PodTrouble::Pending => "k-pending",
    }
}

/// `text` with the number `number` in it set apart: what is before it, itself, what is
/// after.
pub(crate) fn around<'t>(text: &'t str, number: &'t str) -> [&'t str; 3] {
    match text.split_once(number) {
        Some((before, after)) => [before, number, after],
        None => ["", "", text],
    }
}

/// `text` with its number as the strong part.
pub(crate) fn counted(text: &str, number: &str) -> Element {
    let [before, number, after] = around(text, number);
    rsx! {
        "{before}"
        if !number.is_empty() {
            b { "{number}" }
        }
        "{after}"
    }
}

/// How long an issue has lasted, in words: "1 min" from its first second, "2 h 43 min", "42 j".
/// Empty without a start.
pub(crate) fn lasted(page: &Page<'_>, issue: &Issue) -> String {
    match issue.since.map(|since| page.view.frame.now - since) {
        Some(lasted) if lasted < DAY => minutes_text(page.view, (lasted / MINUTE).max(1)),
        Some(lasted) => {
            let days = page.catalog().count((lasted / DAY).unsigned_abs());
            page.catalog()
                .text_with(ov::DURATION_DAYS, &[("count", &days)])
        }
        None => String::new(),
    }
}

/// The time of `at`, with its day when it is not today or when the axis is in days.
pub(crate) fn clock(page: &Page<'_>, at: UnixMillis) -> String {
    page.catalog().date_time(at, page.view.frame.now)
}

/// The sentence of a period: "06:20 : 280 hors Running", or why there is no number.
pub(crate) fn say_period(page: &Page<'_>, at: &Moment) -> String {
    let catalog = page.catalog();
    let time = clock(page, at.end);
    match at.past {
        Past::Closed => catalog.text_with(keys::PAST_CLOSED, &[("time", &time)]),
        Past::Before => catalog.text_with(keys::PAST_BEFORE, &[("time", &time)]),
        Past::Counted => {
            let count = page.points.get(at.index).map_or(0, Point::total);
            let count = catalog.count(u64::from(count));
            catalog.text_with(keys::SAY_MOMENT, &[("time", &time), ("count", &count)])
        }
    }
}

/// The state of a Node as `kubectl` writes it; `None` when it was not read.
pub(crate) fn node_state(catalog: &Catalog, node: &FleetNode) -> Option<String> {
    let mut words = vec![catalog.text(if node.ready? {
        ov::NODE_READY
    } else {
        ov::NODE_NOT_READY
    })];
    if node.cordoned {
        words.push(catalog.text(ov::NODE_SCHEDULING_DISABLED));
    }
    Some(words.join(", "))
}

/// The name of a zone, or that there is none.
pub(crate) fn zone_name(page: &Page<'_>, zone: u16) -> String {
    let name = page
        .fleet
        .and_then(|fleet| fleet.zones.get(usize::from(zone)))
        .map_or("", |zone| zone.name.as_ref());
    if name.is_empty() {
        page.catalog().text(keys::NO_ZONE)
    } else {
        display_safe(name).into_owned()
    }
}

/// The word for the Pods, as the sidebar has it: a name, for a column or a bar.
pub(crate) fn pods_word(catalog: &Catalog) -> String {
    catalog.text(ui_keys::NAV_PODS)
}

/// "1 Pod", "16 Pods", or "16/110 Pods" among `places`: the word agrees with the number it
/// follows.
pub(crate) fn pods_text(catalog: &Catalog, pods: u32, places: Option<u16>) -> String {
    let count = |count: u32| catalog.text_count(ui_keys::TABLE_POD_COUNT, u64::from(count), &[]);
    match places {
        Some(places) => format!(
            "{}/{}",
            catalog.count(u64::from(pods)),
            count(places.into())
        ),
        None => count(pods),
    }
}

/// Whether the axis of `series` counts in days.
pub(crate) fn in_days(series: &OverviewSeries) -> bool {
    series.range == OverviewRange::Week
}
