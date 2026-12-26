//! The adapter of the road of a scale-up ([`kd_api::scaling`]): the "Pourquoi ?" of an
//! autoscaler, of an object of KEDA and of a workload they drive. Rules A1 to A9 of
//! `docs/behaviour.md`.
//!
//! The chain is short: what blocks, then the objects between it and the one the detail shows.
//! Red is broken; a limit or a choice is amber. When nothing blocks there is no chain, a
//! sentence with its numbers instead. The whole road, passed steps too, is drawn under it
//! ([`road`]), with what the blocked step is made of beside it ([`sides`]).

use kd_api::compliance::NamedRule;
use kd_api::deletion::Said as ClusterSaid;
use kd_api::resources::ResourceId;
use kd_api::scaling::{
    AutoscalerHop, BlockGravity, BlockKind as Stops, KedaHop, MetricHop, NewNodes, NodeScaler,
    NodeStep, Refusal, RoomHop, Scaling, ScalingBlock, ScalingState, TargetHop, Verdict,
    has_scaling, scaled_jobs,
};
use kd_catalog::compliance::keys as rule_words;
use kd_catalog::reach::keys as reach_keys;
use kd_catalog::scaling::keys as words;
use kd_catalog::{CopyList, CopyText};

use super::deletion::total;
use super::reach::{Said, empty_chain, link, say, say_count, unread_note};
use super::*;

mod road;

pub use self::road::{Mark, Meter, RoadLine, Side, SideRow, road, room_sides, sides};

/// The class of the tag of a cause that is a limit, or somebody's choice: amber.
pub const HELD_CAUSE: &str = "root held";

/// The ids of the steps that stand alone; those of the Pods come from their names.
const START_ID: u32 = 0;
const CAUSE_ID: u32 = 1;
const LINK_ID: u32 = 2;
const POD_ID: u32 = 100;

/// The kinds that are in no namespace among those read here.
const CLUSTER_RESOURCES: [&str; 4] = [
    "nodes",
    "apiservices.apiregistration.k8s.io",
    "nodepools.karpenter.sh",
    "nodeclaims.karpenter.sh",
];

/// What the adapter reads.
#[derive(Debug, Clone, Copy)]
pub struct ScalingInput<'a> {
    /// The object the road was asked from.
    pub key: &'a ObjectKey,
    /// Where the reading stands.
    pub state: &'a ScalingState,
}

/// The "Why?" of an object that scales, or that is scaled. `expanded` says whether the folded
/// Pods are unfolded, `others_open` whether "Autres pistes" is.
pub fn scaling_chain(
    catalog: &Catalog,
    input: ScalingInput<'_>,
    expanded: bool,
    others_open: bool,
    context: Option<&str>,
    now: UnixMillis,
) -> WhyState {
    let name = safe(&input.key.name);
    let named = [("name", name.as_str())];
    let heading = segments(catalog, words::HEADING, &named, &["name"]);
    match input.state {
        ScalingState::Reading => WhyState::Waiting {
            heading,
            line: catalog.text(words::READING),
        },
        ScalingState::Gone => WhyState::Empty(catalog.text(reach_keys::GONE)),
        ScalingState::Nothing => WhyState::Empty(catalog.text_with(words::NOTHING, &named)),
        ScalingState::Unread { read } => {
            let mut whole = empty_chain(input.key, heading);
            let namespace = input.key.namespace.as_deref();
            whole
                .notes
                .extend(unread_note(catalog, &step_of(read, &name), read, namespace));
            whole.reveal_key = reveal_key_of(&[&input.key.name, "unread"]);
            whole.copy = summary_copy(catalog, &whole, &[], &[], context);
            WhyState::Shown(Box::new(whole))
        }
        ScalingState::Read { scaling } => {
            let drawn = Drawn {
                catalog,
                scaling,
                now,
            };
            WhyState::Shown(Box::new(drawn.chain(expanded, others_open, context)))
        }
    }
}

/// What a note calls a step that was not read: what was asked for, else the object.
fn step_of(read: &ChainRead, name: &str) -> String {
    match read {
        ChainRead::Forbidden { resource, .. } | ChainRead::Unavailable { resource } => {
            safe(resource)
        }
        _ => name.to_string(),
    }
}

/// A text of the catalog and its values, before it is written: as one string (a note, the
/// copy) or as segments, its machine words in mono.
#[derive(Debug, Clone)]
struct Words {
    key: &'static str,
    count: Option<u32>,
    values: Vec<(&'static str, String)>,
    mono: Vec<&'static str>,
}

fn words_of(key: &'static str) -> Words {
    Words {
        key,
        count: None,
        values: Vec::new(),
        mono: Vec::new(),
    }
}

/// How many rules refuse.
fn length(rules: &[NamedRule]) -> u32 {
    u32::try_from(rules.len()).unwrap_or(u32::MAX)
}

fn counted(key: &'static str, count: u32) -> Words {
    Words {
        count: Some(count),
        ..words_of(key)
    }
}

impl Words {
    fn with(mut self, name: &'static str, value: impl Into<String>) -> Words {
        self.values.push((name, value.into()));
        self
    }

    /// A value in mono: a name, a machine word.
    fn code(mut self, name: &'static str, value: &str) -> Words {
        self.mono.push(name);
        self.with(name, safe(value))
    }

    fn pairs(&self) -> Vec<(&str, &str)> {
        self.values
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect()
    }

    fn text(&self, catalog: &Catalog) -> String {
        match self.count {
            Some(count) => catalog.text_count(self.key, u64::from(count), &self.pairs()),
            None => catalog.text_with(self.key, &self.pairs()),
        }
    }

    fn segments(&self, catalog: &Catalog) -> Vec<TextSegment> {
        let pairs = self.pairs();
        let Some(count) = self.count else {
            return segments(catalog, self.key, &pairs, &self.mono);
        };
        let mono: Vec<&str> = (pairs.iter())
            .filter(|(name, _)| self.mono.contains(name))
            .map(|(_, value)| *value)
            .collect();
        catalog
            .text_count_segments(self.key, u64::from(count), &pairs)
            .into_iter()
            .map(|segment| TextSegment {
                mono: segment.mono && mono.contains(&segment.text.as_str()),
                text: segment.text,
            })
            .collect()
    }

    fn said(&self, catalog: &Catalog) -> Said {
        match self.count {
            Some(count) => say_count(catalog, self.key, count, &self.pairs()),
            None => say(catalog, self.key, &self.pairs()),
        }
    }
}

/// What adds Nodes, in a sentence.
fn scaler_name(catalog: &Catalog, by: NodeScaler) -> String {
    catalog.text(match by {
        NodeScaler::Karpenter => words::KARPENTER,
        NodeScaler::ClusterAutoscaler => words::CLUSTER_AUTOSCALER,
    })
}

/// The metric that asks for the most Pods, when its numbers are known.
fn main_metric(hop: &AutoscalerHop) -> Option<&MetricHop> {
    (hop.metrics.iter())
        .filter(|metric| metric.now.is_some() && metric.target.is_some())
        .max_by_key(|metric| (metric.wants, metric.ratio_permille))
}

/// The head of a raw message: its reason and its time.
fn said_head(catalog: &Catalog, said: &ClusterSaid, now: UnixMillis) -> String {
    let mut head = vec![safe(&said.source), safe(&said.reason)];
    head.extend(said.at.map(|at| catalog.date_time(at, now)));
    head.retain(|part| !part.is_empty());
    head.dedup();
    head.join(" · ")
}

/// Where a cause stands among the objects of the road.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Keda,
    Scaler,
    Target,
}

/// The road being drawn.
struct Drawn<'a> {
    catalog: &'a Catalog,
    scaling: &'a Scaling,
    now: UnixMillis,
}

impl Drawn<'_> {
    fn chain(&self, expanded: bool, others_open: bool, context: Option<&str>) -> WhyChain {
        let catalog = self.catalog;
        let scaling = self.scaling;
        let main = scaling.cause();
        let blocks = main.map(|found| self.blocks(found)).unwrap_or_default();
        let edge = |upper, lower| self.edge(main, upper, lower);
        let every = all_lines(&blocks, edge);
        let root = every.iter().find_map(|line| match line {
            WhyLine::Node(node) if node.place == Place::Cause => Some(node.as_ref().clone()),
            _ => None,
        });
        let headline = match main {
            Some(found) => self.title(found),
            None => self.fine(),
        };
        let mut whole = empty_chain(&scaling.start, headline.segments(catalog));
        whole.header.gravity = main.map(|found| match tone_of(found) {
            Tone::Critical => Gravity::Critical,
            _ => Gravity::Attention,
        });
        whole.header.since = main
            .and_then(|found| self.since(found))
            .map(|at| since_text(catalog, at, self.now));
        whole.header.probable = main.is_some_and(|found| !found.certain);
        whole.header.cause = root.as_ref().map(cause_text);
        whole.header.affected = main.and_then(|found| match found.what {
            // On the page of a Pod, it is the one that waits.
            Stops::NoRoom { pods } if scaling.start.kind != Kind::Pod => {
                Some(counted(words::PODS, pods).text(catalog))
            }
            _ => None,
        });
        whole.lines = adapter_lines(&blocks, expanded, edge);
        whole.others = self.others(others_open);
        whole.live = Some(Live {
            text: catalog.text_with(
                reach_keys::READ_AT,
                &[("time", &catalog.date_time(scaling.read_at, self.now))],
            ),
            on: false,
        });
        whole.outcome = main.is_none().then(|| catalog.text(self.outcome()));
        whole.notes = self.notes();
        // Each step is an object of the cluster: Enter opens the one it is on.
        whole.nodes_open = true;
        whole.open = root.as_ref().and_then(|node| {
            let target = node.object.clone()?;
            let label = if crate::compliance::rule_name(&target).is_some() {
                catalog.text(rule_words::WHY_OPEN)
            } else {
                display_safe(&catalog.open_kind(&node.kind)).into_owned()
            };
            Some(OpenAction { label, target })
        });
        whole.reveal_key = reveal_key_of(&[
            &scaling.start.name,
            &root.as_ref().map(cause_text).unwrap_or_default(),
            headline.key,
        ]);
        whole.copy = summary_copy(catalog, &whole, &every, &[], context);
        whole.copy.lists.extend(self.copied());
        whole
    }

    // ---------------------------------------------------------------- the words

    /// The name of the object of the detail.
    fn name(&self) -> &str {
        &self.scaling.start.name
    }

    /// The name of the workload, else the one of the object of the detail.
    fn target(&self) -> &str {
        (self.scaling.target.as_ref()).map_or(self.name(), |target| target.name.as_str())
    }

    /// The name of the autoscaler, else the one of the object of the detail.
    fn scaler(&self) -> &str {
        (self.scaling.autoscaler.as_ref()).map_or(self.name(), |hop| hop.key.name.as_str())
    }

    /// `ScaledObject`, or `ScaledJob`.
    fn keda_kind(&self) -> &'static str {
        match &self.scaling.keda {
            Some(hop) if hop.key.kind == Kind::Resource(scaled_jobs()) => "ScaledJob",
            _ => "ScaledObject",
        }
    }

    /// The number of Pods KEDA holds in fallback, when it is and says it.
    fn fallback(&self) -> Option<u32> {
        (self.scaling.blocks.iter()).find_map(|found| match found.what {
            Stops::KedaFallback { replicas } => replicas,
            _ => None,
        })
    }

    /// The sentence of what blocks.
    fn title(&self, found: &ScalingBlock) -> Words {
        let name = |key| words_of(key).code("name", self.name());
        let scaler = |key| words_of(key).code("name", self.scaler());
        let target = |key| words_of(key).code("target", self.target());
        // KEDA holds the workload; a ScaledJob has none.
        let held = |words: Words| words.code("name", self.target());
        let kind = (self.scaling.target.as_ref()).map_or("", |hop| hop.kind_name.as_str());
        match &found.what {
            Stops::KedaPaused {
                replicas: Some(count),
            } => held(counted(words::TITLE_PAUSED_AT, *count)),
            Stops::KedaPaused { replicas: None } => held(words_of(words::TITLE_PAUSED)),
            Stops::KedaPausedOut => held(words_of(words::TITLE_PAUSED_OUT)),
            Stops::KedaNotReady => {
                held(words_of(words::TITLE_NOT_READY)).with("kind", self.keda_kind())
            }
            Stops::TriggersFail { indexes } => match (indexes.len(), self.fallback()) {
                (1, Some(count)) => held(counted(words::TITLE_TRIGGER_FALLBACK, count)),
                (_, Some(count)) => held(counted(words::TITLE_FALLBACK_AT, count)),
                (failing, None) => held(counted(words::TITLE_TRIGGERS, total(failing, 0).max(1))),
            },
            Stops::KedaFallback {
                replicas: Some(count),
            } => held(counted(words::TITLE_FALLBACK_AT, *count)),
            Stops::KedaFallback { replicas: None } => held(words_of(words::TITLE_FALLBACK)),
            Stops::TargetMissing => target(words::TITLE_TARGET_MISSING)
                .code("name", self.name())
                .with("kind", safe(kind)),
            Stops::TargetUnread => target(words::TITLE_TARGET_UNREAD)
                .code("name", self.scaler())
                .with("kind", safe(kind)),
            Stops::SelectorInvalid => target(words::TITLE_SELECTOR),
            Stops::SharedPods { .. } if found.certain => scaler(words::TITLE_SHARED),
            Stops::SharedPods { .. } => target(words::TITLE_SHARED_LEAD),
            Stops::TurnedOff => target(words::TITLE_OFF),
            Stops::NoAnswer => scaler(words::TITLE_NO_ANSWER),
            Stops::RequestMissing {
                resource,
                container,
                ..
            } => scaler(words::TITLE_REQUEST)
                .code("resource", resource)
                .code("container", container),
            Stops::MetricsApi { api, exists } => {
                let key = if *exists {
                    words::TITLE_API_DOWN
                } else {
                    words::TITLE_API_MISSING
                };
                scaler(key).code("api", api)
            }
            Stops::MetricUnread {
                metric: Some(metric),
            } => scaler(words::TITLE_METRIC).code("metric", metric),
            Stops::MetricUnread { metric: None } => scaler(words::TITLE_METRICS),
            Stops::AtMaximum {
                maximum,
                wants: Some(wants),
            } => counted(words::TITLE_MAXIMUM_WANTS, *maximum)
                .code("name", self.name())
                .with("wants", self.catalog.count(u64::from(*wants))),
            Stops::AtMaximum {
                maximum,
                wants: None,
            } => counted(words::TITLE_MAXIMUM, *maximum).code("name", self.name()),
            Stops::ScaleUpOff => name(words::TITLE_UP_OFF),
            Stops::HeldByPolicy => name(words::TITLE_POLICY),
            Stops::HeldByWindow { seconds } => {
                name(words::TITLE_WINDOW).with("duration", seconds_text(*seconds))
            }
            Stops::UpdateRefused => target(words::TITLE_UPDATE_REFUSED),
            Stops::CreationRefused { refusal } => match refusal {
                Refusal::Quota { quota, .. } => target(words::TITLE_QUOTA).code("quota", quota),
                Refusal::QuotaNeeds { quota, fields } => target(words::TITLE_QUOTA_NEEDS)
                    .code("quota", quota)
                    .code("fields", &fields.join(", ")),
                Refusal::LimitRange => target(words::TITLE_LIMIT_RANGE),
                Refusal::PodSecurity { level } => {
                    target(words::TITLE_POD_SECURITY).code("level", level)
                }
                Refusal::Webhook { name, rules } => match rules.first() {
                    Some(rule) => counted(rule_words::WHY_TITLE, length(rules))
                        .code("target", self.target())
                        .code("rule", &rule.name),
                    None => target(words::TITLE_WEBHOOK).code("webhook", name),
                },
                Refusal::ServiceAccount { name } => {
                    target(words::TITLE_ACCOUNT).code("account", name)
                }
                Refusal::Other => target(words::TITLE_REFUSED),
            },
            Stops::WaitsForPod { pod } => target(words::TITLE_WAITS).code("pod", &pod.name),
            Stops::NoRoom { pods } => {
                let new_nodes = self.scaling.room.as_ref().map(|room| &room.new_nodes);
                if self.scaling.start.kind == Kind::Pod {
                    let (key, by) = match new_nodes {
                        Some(NewNodes::Coming { .. }) => (words::TITLE_POD_ROOM_COMING, None),
                        Some(NewNodes::Stuck { .. }) => (words::TITLE_POD_ROOM_STUCK, None),
                        Some(NewNodes::Full { by }) => (words::TITLE_POD_ROOM_FULL, Some(*by)),
                        Some(NewNodes::Refused { by, .. }) => {
                            (words::TITLE_POD_ROOM_REFUSED, Some(*by))
                        }
                        _ => (words::TITLE_POD_ROOM, None),
                    };
                    return match by {
                        Some(by) => name(key).with("scaler", scaler_name(self.catalog, by)),
                        None => name(key),
                    };
                }
                let (key, by) = match new_nodes {
                    Some(NewNodes::Coming { .. }) => (words::TITLE_ROOM_COMING, None),
                    Some(NewNodes::Stuck { .. }) => (words::TITLE_ROOM_STUCK, None),
                    Some(NewNodes::Full { by }) => (words::TITLE_ROOM_FULL, Some(*by)),
                    Some(NewNodes::Refused { by, .. }) => (words::TITLE_ROOM_REFUSED, Some(*by)),
                    _ => (words::TITLE_ROOM, None),
                };
                let title = counted(key, *pods).code("target", self.target());
                match by {
                    Some(by) => title.with("scaler", scaler_name(self.catalog, by)),
                    None => title,
                }
            }
        }
    }

    /// The sentence when nothing blocks.
    fn fine(&self) -> Words {
        let scaling = self.scaling;
        let name = |key| words_of(key).code("name", self.name());
        let target = |key| words_of(key).code("target", self.target());
        let numbers = || {
            let metric = scaling.autoscaler.as_ref().and_then(main_metric)?;
            let now = road::amount(self.catalog, metric.now.as_ref()?);
            Some((now, road::amount(self.catalog, metric.target.as_ref()?)))
        };
        let hop = scaling.target.as_ref();
        let wanted = hop.map_or(0, |hop| hop.wanted);
        let is_short = hop.is_some_and(|hop| hop.exists && hop.ready < hop.wanted);
        match scaling.verdict {
            Verdict::Enough if scaling.autoscaler.is_none() => name(words::FINE_JOBS),
            Verdict::Enough | Verdict::Tolerated => {
                let Some((now, aim)) = numbers() else {
                    return name(words::FINE_NOTHING);
                };
                if scaling.verdict == Verdict::Tolerated {
                    words_of(words::FINE_TOLERATED)
                } else {
                    counted(words::FINE_ENOUGH, wanted)
                }
                .with("now", now)
                .with("target", aim)
            }
            Verdict::Growing => {
                let ready = hop.map_or(0, |hop| hop.ready);
                let asked = (scaling.autoscaler.as_ref()).map_or(wanted, |hop| hop.desired);
                target(words::FINE_GROWING)
                    .with("ready", self.catalog.count(u64::from(ready)))
                    .with("wanted", self.catalog.count(u64::from(asked.max(wanted))))
            }
            Verdict::Idle => counted(words::FINE_IDLE, wanted).code("target", self.target()),
            Verdict::NotKnown => name(words::FINE_NOT_KNOWN),
            Verdict::Blocked | Verdict::Unexplained if is_short => target(words::FINE_SHORT),
            Verdict::Blocked | Verdict::Unexplained => name(words::FINE_NOTHING),
        }
    }

    /// The line under that sentence.
    fn outcome(&self) -> &'static str {
        match self.scaling.verdict {
            _ if !self.scaling.unread.is_empty() => words::OUTCOME_PARTIAL,
            Verdict::Enough if self.scaling.autoscaler.is_none() => words::OUTCOME_KEDA,
            Verdict::Idle => words::OUTCOME_KEDA,
            Verdict::Enough | Verdict::Tolerated => words::OUTCOME_FINE,
            Verdict::Growing => words::OUTCOME_GROWING,
            Verdict::NotKnown => words::OUTCOME_PARTIAL,
            Verdict::Blocked | Verdict::Unexplained => words::OUTCOME_READ,
        }
    }

    /// Since when it blocks, when the cluster says it.
    fn since(&self, found: &ScalingBlock) -> Option<UnixMillis> {
        match found.what {
            Stops::NoRoom { .. } => self.scaling.room.as_ref()?.since,
            _ => found.said.as_ref()?.at,
        }
    }

    /// The other things that block, "Autres pistes (n)". A fallback is said with the trigger
    /// that fails.
    fn others(&self, open: bool) -> Option<OtherLeads> {
        let with_trigger = matches!(
            self.scaling.cause().map(|found| &found.what),
            Some(Stops::TriggersFail { .. })
        );
        let rows: Vec<OtherRow> = (self.scaling.blocks.iter())
            .enumerate()
            .skip(1)
            .filter(|(_, found)| {
                !(with_trigger && matches!(found.what, Stops::KedaFallback { .. }))
            })
            .map(|(index, found)| {
                let blocks = self.blocks(found);
                let who = blocks.into_iter().find_map(|block| match block {
                    Block::Node(_, node) => Some((node.kind.clone(), node.name.clone())),
                    Block::Group { .. } => None,
                });
                OtherRow {
                    id: u32::try_from(index).unwrap_or(u32::MAX),
                    severity: match tone_of(found) {
                        Tone::Critical => "crit",
                        _ => "warn",
                    },
                    sentence: self.title(found).text(self.catalog),
                    who,
                    probable: (!found.certain)
                        .then(|| self.catalog.text(keys::CHAIN_PROBABLE_LEAD)),
                }
            })
            .collect();
        let summary = rows.first()?.who.as_ref();
        Some(OtherLeads {
            label: self.catalog.other_leads(rows.len()),
            summary: summary
                .map(|(kind, name)| format!("{kind} {name}"))
                .unwrap_or_default(),
            open,
            rows,
        })
    }

    /// A workload whose rollout is paused, then the steps that were not read.
    fn notes(&self) -> Vec<WhyNote> {
        let paused = (self.scaling.target.as_ref()).filter(|hop| hop.paused);
        let paused = paused.map(|hop| {
            let line = words_of(words::PAUSED_ROLLOUT).code("target", &hop.name);
            WhyNote::from(line.said(self.catalog))
        });
        let namespace = self.scaling.start.namespace.as_deref();
        let unread = self.scaling.unread.iter().filter_map(|read| {
            let of_cluster = matches!(read, ChainRead::Forbidden { resource, .. }
                if CLUSTER_RESOURCES.contains(&resource.as_str()));
            unread_note(
                self.catalog,
                &step_of(read, &safe(self.name())),
                read,
                namespace.filter(|_| !of_cluster),
            )
        });
        paused.into_iter().chain(unread).collect()
    }

    /// The road and its sections, for the copy.
    fn copied(&self) -> Vec<CopyList> {
        if self.scaling.start.kind == Kind::Pod {
            let room = self.scaling.room.as_ref();
            let sides = room.map(|room| room_sides(self.catalog, room, true, self.now));
            return sides.iter().flatten().map(Side::copy).collect();
        }
        let steps = road(self.catalog, self.scaling);
        let mut lists = vec![CopyList {
            title: CopyText::text(self.catalog.text(words::ROAD)),
            items: steps.iter().map(RoadLine::copy).collect(),
        }];
        let sides = sides(self.catalog, self.scaling, self.now);
        lists.extend(sides.iter().map(Side::copy));
        lists
    }

    // ---------------------------------------------------------------- the steps

    /// The level of the object of the detail.
    fn start_level(&self) -> Level {
        let start = &self.scaling.start;
        let is_keda = (self.scaling.keda.as_ref()).is_some_and(|hop| hop.key == *start);
        if is_keda {
            Level::Keda
        } else if has_scaling(start.kind) {
            Level::Scaler
        } else {
            Level::Target
        }
    }

    /// The steps from `found` to the object of the detail.
    fn blocks(&self, found: &ScalingBlock) -> Vec<Block> {
        let refused = |kind: BlockKind, node: WhyNode| {
            let mut blocks = vec![self.blamed(kind, node, found)];
            blocks.extend(self.way(Level::Target));
            blocks
        };
        match &found.what {
            Stops::KedaPaused { .. }
            | Stops::KedaPausedOut
            | Stops::KedaNotReady
            | Stops::TriggersFail { .. }
            | Stops::KedaFallback { .. } => self.chain_from(Level::Keda, found),
            Stops::TargetMissing
            | Stops::TargetUnread
            | Stops::SelectorInvalid
            | Stops::TurnedOff
            | Stops::RequestMissing { .. } => self.chain_from(Level::Target, found),
            Stops::SharedPods { others } => {
                let Some(other) = others.first() else {
                    return self.chain_from(Level::Scaler, found);
                };
                let key = self.beside(kd_api::scaling::autoscalers(), other);
                let name = safe(&qualified_key(&key));
                let mut node = link(CAUSE_ID, "HorizontalPodAutoscaler", name, Tone::Neutral);
                node.object = Some(key);
                let mut blocks = vec![self.blamed(BlockKind::OtherScaler, node, found)];
                blocks.extend(self.way(Level::Scaler));
                blocks
            }
            Stops::MetricsApi { api, exists } => {
                let mut node = link(CAUSE_ID, "APIService", safe(api), Tone::Neutral);
                node.object = exists.then(|| {
                    ObjectKey::cluster(Kind::Resource(kd_api::deletion::api_services()), api)
                });
                if !exists {
                    node = self.absent(node);
                }
                let mut blocks = vec![self.blamed(BlockKind::MetricsApi, node, found)];
                blocks.extend(self.way(Level::Scaler));
                blocks
            }
            Stops::NoAnswer
            | Stops::MetricUnread { .. }
            | Stops::AtMaximum { .. }
            | Stops::ScaleUpOff
            | Stops::HeldByPolicy
            | Stops::HeldByWindow { .. }
            | Stops::UpdateRefused => self.chain_from(Level::Scaler, found),
            Stops::CreationRefused { refusal } => match refusal {
                Refusal::Quota { quota, .. } | Refusal::QuotaNeeds { quota, .. } => {
                    let key = self.beside(ResourceId::of("", "resourcequotas"), quota);
                    let name = safe(&qualified_key(&key));
                    let mut node = link(CAUSE_ID, "ResourceQuota", name, Tone::Neutral);
                    node.object = Some(key);
                    refused(BlockKind::Refuser, node)
                }
                Refusal::PodSecurity { .. } => {
                    let namespace = self.scaling.start.namespace.as_deref().unwrap_or_default();
                    let mut node = link(CAUSE_ID, "Namespace", safe(namespace), Tone::Neutral);
                    let kind = Kind::Resource(ResourceId::of("", "namespaces"));
                    node.object = Some(ObjectKey::cluster(kind, namespace));
                    refused(BlockKind::Refuser, node)
                }
                Refusal::Webhook { name, rules } => {
                    let node = match rules.first() {
                        // Its kind is not in the message: the page of the rules finds it.
                        Some(rule) => WhyNode {
                            object: Some(crate::compliance::named_rule(&rule.name)),
                            ..link(
                                CAUSE_ID,
                                crate::compliance::tool_name(rule.tool),
                                safe(&rule.name),
                                Tone::Neutral,
                            )
                        },
                        None => link(CAUSE_ID, "Webhook", safe(name), Tone::Neutral),
                    };
                    refused(BlockKind::Refuser, node)
                }
                Refusal::ServiceAccount { name } => {
                    let key = self.beside(ResourceId::of("", "serviceaccounts"), name);
                    let name = safe(&qualified_key(&key));
                    let node = link(CAUSE_ID, "ServiceAccount", name, Tone::Neutral);
                    refused(BlockKind::Account, self.absent(node))
                }
                Refusal::LimitRange | Refusal::Other => self.chain_from(Level::Target, found),
            },
            Stops::WaitsForPod { pod } => {
                let mut node = link(CAUSE_ID, "Pod", safe(&qualified_key(pod)), Tone::Neutral);
                node.object = Some(pod.clone());
                refused(BlockKind::Pod, node)
            }
            Stops::NoRoom { .. } => self.room_blocks(found),
        }
    }

    /// The Pods that wait, under what should give them a Node when it is known.
    fn room_blocks(&self, found: &ScalingBlock) -> Vec<Block> {
        let Some(room) = &self.scaling.room else {
            return self.chain_from(Level::Target, found);
        };
        let source = self.node_source(room);
        let mut pods: Vec<WhyNode> = (room.pods.iter())
            .map(|pod| self.pending(pod, room, tone_of(found)))
            .collect();
        unique_ids(&mut pods, &[START_ID, CAUSE_ID, LINK_ID]);
        // A Pod that waits is asked about itself.
        if let Some(own) = (pods.first_mut()).filter(|_| self.scaling.start.kind == Kind::Pod) {
            own.place = Place::Start;
            own.tags = vec![start_tag(self.catalog)];
        }
        let mut blocks = Vec::new();
        match source {
            Some(node) => blocks.push(self.blamed(BlockKind::NodeSource, node, found)),
            None => {
                if let Some(first) = pods.first_mut() {
                    self.blame(first, found);
                    if let Some(message) = &room.message {
                        let at = room.since.map(|at| self.catalog.date_time(at, self.now));
                        let head = ["FailedScheduling".to_string()].into_iter().chain(at);
                        let head: Vec<String> = head.collect();
                        first.raw = Some(WhyRaw {
                            head: head.join(" · "),
                            message: safe(message),
                        });
                    }
                }
            }
        }
        // One Pod stands for the others: they wait for the same thing.
        let hidden = room.count.saturating_sub(total(pods.len(), 0));
        let more = |count| self.catalog.text_count(words::MORE_PODS, count, &[]);
        let taken = SHOWN_SIBLINGS - 1;
        blocks.extend(sibling_blocks(BlockKind::Pod, pods, taken, hidden, more));
        blocks.extend(self.way(Level::Target));
        blocks
    }

    /// The NodePool that is full, or the NodeClaim that does not arrive.
    fn node_source(&self, room: &RoomHop) -> Option<WhyNode> {
        match &room.new_nodes {
            NewNodes::Full {
                by: NodeScaler::Karpenter,
            } => {
                let pool = room.groups.iter().find(|group| group.full)?;
                let key = pool.key.as_ref()?;
                let state = self.catalog.text(words::STATE_LIMIT);
                let mut node = link(CAUSE_ID, "NodePool", safe(&key.name), Tone::Neutral)
                    .with_state(vec![part(state, Tone::Neutral)]);
                node.object = Some(key.clone());
                let limits: Vec<String> = (road::reached(pool).into_iter())
                    .map(|limit| road::limit_text(self.catalog, limit))
                    .collect();
                Some(node.with_raw("spec.limits", limits.join(" · ")))
            }
            NewNodes::Stuck {
                claim: Some(claim),
                said,
                ..
            } => {
                let mut node = link(CAUSE_ID, "NodeClaim", safe(&claim.name), Tone::Neutral);
                node.object = Some(claim.clone());
                Some(match said {
                    Some(said) => {
                        let head = said_head(self.catalog, said, self.now);
                        node.with_raw(&head, safe(&said.message))
                    }
                    None => node,
                })
            }
            _ => None,
        }
    }

    fn pending(&self, pod: &ObjectKey, room: &RoomHop, tone: Tone) -> WhyNode {
        let name = safe(&qualified_key(pod));
        let id = stable_id(POD_ID, &["Pod", &name]);
        let said = match room.nodes.filter(|count| *count > 0) {
            Some(count) => counted(words::NODE_NO_ROOM, count),
            None => words_of(words::NODE_NO_ROOM_ANY),
        };
        let mut node = link(id, "Pod", name, tone)
            .with_state(vec![part("Pending", tone)])
            .with_sentence(said.said(self.catalog));
        node.object = Some(pod.clone());
        node
    }

    /// The key of `name`, in the namespace of the road.
    fn beside(&self, kind: ResourceId, name: &str) -> ObjectKey {
        let namespace = self.scaling.start.namespace.as_deref().unwrap_or_default();
        ObjectKey::namespaced(Kind::Resource(kind), namespace, name)
    }

    fn absent(&self, node: WhyNode) -> WhyNode {
        let state = self.catalog.text(reach_keys::MISSING);
        let mut node = node.with_state(vec![part(state, Tone::Neutral)]);
        node.absent = true;
        node
    }

    /// The chain whose cause is the object of `level`.
    fn chain_from(&self, level: Level, found: &ScalingBlock) -> Vec<Block> {
        let mut blocks = self.way(level);
        if let Some(Block::Node(_, node)) = blocks.first_mut() {
            self.blame(node, found);
        }
        blocks
    }

    /// The object of `level`, then the one of the detail.
    fn way(&self, level: Level) -> Vec<Block> {
        let start = self.start_level();
        let mut blocks = Vec::new();
        if level != start {
            blocks.extend(self.at(level, LINK_ID));
        }
        blocks.extend(self.at(start, START_ID).map(|block| match block {
            Block::Node(kind, mut node) => {
                node.place = Place::Start;
                node.tags = vec![start_tag(self.catalog)];
                Block::Node(kind, node)
            }
            group => group,
        }));
        blocks
    }

    /// The object of `level`, when it was read.
    fn at(&self, level: Level, id: u32) -> Option<Block> {
        let (kind, node) = match level {
            Level::Keda => (
                BlockKind::Keda,
                self.keda_node(self.scaling.keda.as_ref()?, id),
            ),
            Level::Scaler => {
                let hop = self.scaling.autoscaler.as_ref()?;
                (BlockKind::Scaler, self.scaler_node(hop, id))
            }
            Level::Target => {
                let hop = self.scaling.target.as_ref()?;
                (BlockKind::Workload, self.target_node(hop, id))
            }
        };
        Some(Block::Node(kind, Box::new(node)))
    }

    /// "Son autoscaler demande 8 Pods", under what it drives and what made it.
    fn asked(&self) -> Option<Said> {
        let hop = self.scaling.autoscaler.as_ref()?;
        (hop.desired > 0).then(|| counted(words::NODE_SCALER_WANTS, hop.desired).said(self.catalog))
    }

    fn keda_node(&self, hop: &KedaHop, id: u32) -> WhyNode {
        let state = if hop.paused.is_some() {
            Some(words::STATE_PAUSED)
        } else if hop.fallback {
            Some(words::STATE_FALLBACK)
        } else if hop.ready == Some(false) {
            Some(words::STATE_NOT_READY)
        } else {
            None
        };
        let state = state.map(|key| part(self.catalog.text(key), Tone::Neutral));
        let name = safe(&qualified_key(&hop.key));
        let mut node =
            link(id, self.keda_kind(), name, Tone::Neutral).with_state(state.into_iter().collect());
        if let Some(said) = self.asked() {
            node = node.with_sentence(said);
        }
        node.icon = NodeIcon::Scaler;
        node.object = Some(hop.key.clone());
        node
    }

    fn scaler_node(&self, hop: &AutoscalerHop, id: u32) -> WhyNode {
        let state = words_of(words::STATE_PODS)
            .with("pods", self.catalog.count(u64::from(hop.current)))
            .with("maximum", self.catalog.count(u64::from(hop.maximum)));
        let name = safe(&qualified_key(&hop.key));
        let mut node = link(id, "HorizontalPodAutoscaler", name, Tone::Neutral)
            .with_state(vec![part(state.text(self.catalog), Tone::Neutral)]);
        if hop.desired > 0 {
            let said = counted(words::NODE_WANTS, hop.desired);
            node = node.with_sentence(said.said(self.catalog));
        }
        node.icon = NodeIcon::Scaler;
        node.object = Some(hop.key.clone());
        node
    }

    fn target_node(&self, hop: &TargetHop, id: u32) -> WhyNode {
        let name = match (&hop.key, &self.scaling.start.namespace) {
            (Some(key), _) => qualified_key(key),
            (None, Some(namespace)) => format!("{namespace}/{}", hop.name),
            (None, None) => hop.name.clone(),
        };
        let mut node = link(id, &safe(&hop.kind_name), safe(&name), Tone::Neutral);
        if !hop.exists {
            return if hop.read == ChainRead::Listed {
                self.absent(node)
            } else {
                node
            };
        }
        let state = words_of(words::STATE_READY)
            .with("ready", self.catalog.count(u64::from(hop.ready)))
            .with("wanted", self.catalog.count(u64::from(hop.wanted)));
        node = node.with_state(vec![part(state.text(self.catalog), Tone::Good)]);
        if let Some(said) = self.asked() {
            node = node.with_sentence(said);
        }
        node.object = hop.key.clone();
        node
    }

    fn blamed(&self, kind: BlockKind, mut node: WhyNode, found: &ScalingBlock) -> Block {
        self.blame(&mut node, found);
        Block::Node(kind, Box::new(node))
    }

    /// Makes `node` the cause: its tone, its tag, what it does wrong, and what the cluster
    /// says of it.
    fn blame(&self, node: &mut WhyNode, found: &ScalingBlock) {
        let tone = tone_of(found);
        node.tone = tone;
        for part in &mut node.state_parts {
            part.tone = tone;
        }
        let said = self.blame_words(found).said(self.catalog);
        let mut drawn = node.clone().with_sentence(said);
        if let Some(said) = &found.said {
            let head = said_head(self.catalog, said, self.now);
            drawn = drawn.with_raw(&head, safe(&said.message));
        }
        *node = drawn;
        mark_cause(self.catalog, node, None);
        if let Some(tag) = node.tags.first_mut() {
            if !found.certain {
                *tag = WhyTag {
                    class: "prob",
                    text: self.catalog.text(why_keys::PROBABLE_CAUSE),
                };
            } else if tone != Tone::Critical {
                // A limit, or somebody's choice: nothing is broken.
                tag.class = HELD_CAUSE;
            }
        }
    }

    /// What the cause does, as a short sentence.
    fn blame_words(&self, found: &ScalingBlock) -> Words {
        match &found.what {
            Stops::KedaPaused { .. } | Stops::KedaPausedOut => words_of(words::NODE_ANNOTATED),
            Stops::KedaNotReady => words_of(words::NODE_NOT_READY),
            Stops::TriggersFail { indexes } => match (indexes.as_slice(), &self.scaling.keda) {
                ([index], Some(hop)) => {
                    let trigger = hop.triggers.iter().find(|trigger| trigger.index == *index);
                    let kind = trigger.map(|trigger| trigger.kind.as_str());
                    words_of(words::NODE_TRIGGER).code("trigger", kind.unwrap_or("—"))
                }
                (indexes, _) => counted(words::NODE_TRIGGERS, total(indexes.len(), 0)),
            },
            Stops::KedaFallback { .. } => words_of(words::NODE_FALLBACK),
            Stops::TargetMissing => words_of(words::NODE_TARGET_MISSING),
            Stops::TargetUnread => words_of(words::NODE_TARGET_UNREAD),
            Stops::SelectorInvalid => words_of(words::NODE_SELECTOR),
            Stops::SharedPods { .. } => words_of(words::NODE_SHARED),
            Stops::TurnedOff => words_of(words::NODE_OFF),
            Stops::NoAnswer => words_of(words::NODE_NO_ANSWER),
            Stops::RequestMissing {
                resource,
                container,
                ..
            } => words_of(words::NODE_REQUEST)
                .code("container", container)
                .code("resource", resource),
            Stops::MetricsApi { exists: false, .. } => words_of(words::NODE_API_MISSING),
            Stops::MetricsApi { .. } => words_of(words::NODE_API_DOWN),
            Stops::MetricUnread { .. } if found.certain => words_of(words::NODE_METRIC),
            Stops::MetricUnread { .. } => words_of(words::NODE_METRIC_LEAD),
            Stops::AtMaximum { .. } => words_of(words::NODE_MAXIMUM),
            Stops::ScaleUpOff | Stops::HeldByPolicy | Stops::HeldByWindow { .. } => {
                words_of(words::NODE_PACE)
            }
            Stops::UpdateRefused => words_of(words::NODE_UPDATE_REFUSED),
            Stops::CreationRefused { refusal } => match refusal {
                Refusal::Quota { .. } => words_of(words::NODE_QUOTA),
                Refusal::QuotaNeeds { fields, .. } => {
                    words_of(words::NODE_QUOTA_NEEDS).code("fields", &fields.join(", "))
                }
                Refusal::PodSecurity { level } => {
                    words_of(words::NODE_POD_SECURITY).code("level", level)
                }
                Refusal::Webhook { rules, .. } if !rules.is_empty() => {
                    let names: Vec<&str> = rules.iter().map(|rule| rule.name.as_str()).collect();
                    counted(rule_words::WHY_NODE, length(rules)).code("rules", &names.join(", "))
                }
                Refusal::Webhook { .. } => words_of(words::NODE_WEBHOOK),
                Refusal::ServiceAccount { .. } => words_of(words::NODE_ACCOUNT),
                Refusal::LimitRange | Refusal::Other => words_of(words::NODE_REFUSED),
            },
            Stops::WaitsForPod { .. } => words_of(words::NODE_HOLDS),
            Stops::NoRoom { .. } => {
                let room = self.scaling.room.as_ref();
                match room.map(|room| (&room.new_nodes, room.nodes)) {
                    Some((
                        NewNodes::Full {
                            by: NodeScaler::Karpenter,
                        },
                        _,
                    )) => words_of(words::NODE_POOL_FULL),
                    Some((
                        NewNodes::Stuck {
                            claim: Some(_),
                            step,
                            ..
                        },
                        _,
                    )) => words_of(match step {
                        NodeStep::Launch => words::NODE_LAUNCH,
                        NodeStep::Register => words::NODE_REGISTER,
                        NodeStep::Initialize => words::NODE_INITIALIZE,
                    }),
                    Some((_, Some(count))) if count > 0 => counted(words::NODE_NO_ROOM, count),
                    _ => words_of(words::NODE_NO_ROOM_ANY),
                }
            }
        }
    }

    /// The name of the edge between two steps, the lower one pointing at the upper one.
    fn edge(
        &self,
        main: Option<&ScalingBlock>,
        upper: BlockKind,
        lower: BlockKind,
    ) -> Option<(String, bool)> {
        let waits = matches!(
            main.map(|found| &found.what),
            Some(Stops::WaitsForPod { .. })
        );
        let key = match (upper, lower) {
            (BlockKind::NodeSource, BlockKind::Pod) => words::EDGE_NODE,
            (BlockKind::Pod, BlockKind::Workload) if waits => words::EDGE_WAITS,
            (BlockKind::Pod, BlockKind::Workload) => words::EDGE_CREATES,
            (BlockKind::Workload, BlockKind::Scaler | BlockKind::Keda) => words::EDGE_DRIVES,
            (BlockKind::Scaler | BlockKind::Keda, BlockKind::Workload) => words::EDGE_DRIVEN,
            (BlockKind::Scaler, BlockKind::Keda) => words::EDGE_CREATES,
            (BlockKind::Keda, BlockKind::Scaler) => words::EDGE_CREATED,
            (BlockKind::MetricsApi, _) => words::EDGE_READS,
            (BlockKind::OtherScaler, _) => words::EDGE_SHARES,
            (BlockKind::Refuser, _) => words::EDGE_REFUSED,
            (BlockKind::Account, _) => words::EDGE_NEEDS,
            _ => return None,
        };
        Some((self.catalog.text(key), true))
    }
}

/// Red for what is broken and proven; amber for a lead, a limit or a choice.
fn tone_of(found: &ScalingBlock) -> Tone {
    match found.gravity {
        BlockGravity::Broken if found.certain => Tone::Critical,
        _ => Tone::Warning,
    }
}

/// "15s", "5m".
fn seconds_text(seconds: u32) -> String {
    human_duration(i64::from(seconds) * 1_000)
}

#[cfg(test)]
mod tests;
