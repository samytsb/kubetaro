//! The road of a scale-up in words: one line per step, whatever blocks, and the sections that
//! say what the blocked step is made of. Nothing here is drawn ([`crate::ui`] does it) and the
//! copy of the chain writes the same words.
//!
//! Of a trigger of KEDA only its type, its name and the name of its TriggerAuthentication are
//! there: the types of [`kd_api::scaling`] have no place for its metadata (rule A6).

use kd_api::scaling::{
    Amount, DownNote, GroupLimit, KedaPause, NodeCause, NodeGroup, NodeReason, Pace, PacePolicy,
    Step, StepState, TriggerHop,
};

use super::*;

/// How a step is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Nothing stops there.
    Passed,
    /// Something is broken there.
    Broken,
    /// A limit, a choice or a lead.
    Held,
    /// Under way.
    Waits,
    /// It could not be read.
    Unknown,
    /// An earlier step stops the autoscaler.
    NotReached,
}

/// A metric against its target, in thousandths of the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meter {
    /// The metric now.
    pub now_permille: u32,
}

/// One step of the road.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadLine {
    /// Which one.
    pub step: Step,
    /// "Métrique".
    pub name: String,
    /// How it is marked.
    pub mark: Mark,
    /// What a screen reader says of the mark.
    pub marked: String,
    /// "97 % pour une cible de 70 %".
    pub said: Vec<TextSegment>,
    /// "Il faudrait 14 Pods", each on its own.
    pub details: Vec<Vec<TextSegment>>,
    /// The metric against its target.
    pub meter: Option<Meter>,
}

/// A section beside the road.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    /// "Place sur les Nodes".
    pub title: String,
    /// A sentence before the rows.
    pub lead: Option<Vec<TextSegment>>,
    /// Its rows.
    pub rows: Vec<SideRow>,
    /// What the cluster says, word for word.
    pub raw: Option<WhyRaw>,
    /// A quiet line under them.
    pub note: Option<String>,
}

/// One row of a section.
#[derive(Debug, Clone, PartialEq)]
pub struct SideRow {
    /// The number the row starts with, drawn stronger.
    pub count: Option<String>,
    /// "Nodes sur 6", `NodePool`, `rabbitmq`.
    pub label: String,
    /// "Pas assez de CPU libre".
    pub value: Vec<TextSegment>,
    /// "Accès par TriggerAuthentication rabbitmq-auth".
    pub detail: Option<Vec<TextSegment>>,
    /// "cpu 64 sur 64", and its tone.
    pub state: Option<StatePart>,
}

fn copy_of(segments: &[TextSegment]) -> CopyText {
    let mut copy = CopyText::default();
    for segment in segments {
        if segment.mono {
            copy.push_code(segment.text.clone());
        } else {
            copy.push_text(segment.text.clone());
        }
    }
    copy
}

fn code(text: &str) -> Vec<TextSegment> {
    vec![TextSegment {
        text: safe(text),
        mono: true,
    }]
}

/// "Deployment `shop/orders`".
fn named(kind: &str, name: &str) -> Vec<TextSegment> {
    let mut segments = plain(format!("{} ", safe(kind)));
    segments.extend(code(name));
    segments
}

impl RoadLine {
    /// The step in the copy: its name, how it stands, what it says.
    pub(super) fn copy(&self) -> CopyText {
        let mut parts = vec![
            CopyText::text(format!("{} ({})", self.name, self.marked)),
            copy_of(&self.said),
        ];
        parts.extend(self.details.iter().map(|detail| copy_of(detail)));
        CopyText::joined(parts, " · ")
    }
}

impl Side {
    fn new(title: String) -> Side {
        Side {
            title,
            lead: None,
            rows: Vec::new(),
            raw: None,
            note: None,
        }
    }

    pub(super) fn copy(&self) -> CopyList {
        let row = |row: &SideRow| {
            let label = [row.count.as_deref(), Some(row.label.as_str())];
            let label: Vec<&str> = label.into_iter().flatten().collect();
            // A label is a word of the app, a kind or the type of a trigger, whose text comes
            // from the cluster.
            let mut parts = vec![cluster_copy(
                &label.join(" "),
                std::slice::from_ref(&row.label),
            )];
            parts.push(copy_of(&row.value));
            parts.extend(row.detail.as_deref().map(copy_of));
            let state = row.state.as_ref();
            parts.extend(
                state.map(|state| cluster_copy(&state.text, std::slice::from_ref(&state.text))),
            );
            parts.retain(|part| !part.0.is_empty());
            CopyText::joined(parts, " · ")
        };
        let lead = self.lead.as_deref().map(copy_of);
        let raw = self.raw.as_ref().map(|raw| {
            let mut copy = CopyText::default();
            copy.push_code(raw.message.clone());
            copy
        });
        CopyList {
            title: CopyText::text(self.title.clone()),
            items: (lead.into_iter())
                .chain(self.rows.iter().map(row))
                .chain(raw)
                .collect(),
        }
    }
}

/// One number of a metric.
pub(super) fn amount(catalog: &Catalog, amount: &Amount) -> String {
    match amount {
        Amount::Percent(percent) => catalog.percent(f64::from(*percent)),
        Amount::Quantity(quantity) => safe(quantity),
    }
}

/// The limits of a full NodePool that are reached, else all of them.
pub(super) fn reached(group: &NodeGroup) -> Vec<&GroupLimit> {
    let reached: Vec<&GroupLimit> = (group.limits.iter())
        .filter(|limit| limit.used == limit.limit)
        .collect();
    if reached.is_empty() {
        group.limits.iter().collect()
    } else {
        reached
    }
}

/// "cpu 64 sur 64".
pub(super) fn limit_text(catalog: &Catalog, limit: &GroupLimit) -> String {
    words_of(words::GROUP_LIMIT)
        .with("resource", safe(&limit.resource))
        .with("used", safe(&limit.used))
        .with("limit", safe(&limit.limit))
        .text(catalog)
}

/// The steps of the road, in its order.
pub fn road(catalog: &Catalog, scaling: &Scaling) -> Vec<RoadLine> {
    let road = Road { catalog, scaling };
    (scaling.road.iter())
        .map(|step| road.line(step.step, step.state))
        .collect()
}

/// What a step says, before it is written.
struct Told {
    said: Words,
    details: Vec<Vec<TextSegment>>,
    meter: Option<Meter>,
}

impl From<Words> for Told {
    fn from(said: Words) -> Told {
        Told {
            said,
            details: Vec::new(),
            meter: None,
        }
    }
}

struct Road<'a> {
    catalog: &'a Catalog,
    scaling: &'a Scaling,
}

impl Road<'_> {
    fn line(&self, step: Step, state: StepState) -> RoadLine {
        let block = (self.scaling.blocks.iter()).find(|block| block.step == step);
        let mark = match state {
            StepState::Passed => Mark::Passed,
            StepState::Blocks => match block.map(tone_of) {
                Some(Tone::Critical) => Mark::Broken,
                _ => Mark::Held,
            },
            StepState::Waits => Mark::Waits,
            StepState::Unknown => Mark::Unknown,
            StepState::NotReached => Mark::NotReached,
        };
        let marked = self.catalog.text(match mark {
            Mark::Passed => words::MARK_PASSED,
            Mark::Broken | Mark::Held => words::MARK_BLOCKS,
            Mark::Waits => words::MARK_WAITS,
            Mark::Unknown => words::UNKNOWN,
            Mark::NotReached => words::NOT_REACHED,
        });
        let told = if state == StepState::NotReached {
            words_of(words::NOT_REACHED).into()
        } else {
            self.told(step, block)
                .unwrap_or_else(|| words_of(words::UNKNOWN).into())
        };
        let name = match step {
            Step::Keda => words::STEP_KEDA,
            Step::Target => words::STEP_TARGET,
            Step::Metric => words::STEP_METRIC,
            Step::Count => words::STEP_COUNT,
            Step::Bounds => words::STEP_BOUNDS,
            Step::Pace => words::STEP_PACE,
            Step::Create => words::STEP_CREATE,
            Step::Room => words::STEP_ROOM,
        };
        RoadLine {
            step,
            name: self.catalog.text(name),
            mark,
            marked,
            said: told.said.segments(self.catalog),
            details: told.details,
            meter: told.meter,
        }
    }

    /// What `step` says; `None` when it could not be read.
    fn told(&self, step: Step, block: Option<&ScalingBlock>) -> Option<Told> {
        match step {
            Step::Keda => self.keda(block),
            Step::Target => self.target(block),
            Step::Metric => self.metric(block),
            Step::Count => self.count(block),
            Step::Bounds => self.bounds(block),
            Step::Pace => self.pace(block),
            Step::Create => self.create(block),
            Step::Room => self.room(block),
        }
    }

    /// Whether `step` could not be read and nothing blocks there.
    fn is_unknown(&self, step: Step) -> bool {
        self.scaling.step(step) == Some(StepState::Unknown)
    }

    fn detail(&self, words: Words) -> Vec<TextSegment> {
        words.segments(self.catalog)
    }

    fn number(&self, count: u32) -> String {
        self.catalog.count(u64::from(count))
    }

    fn keda(&self, block: Option<&ScalingBlock>) -> Option<Told> {
        let hop = self.scaling.keda.as_ref()?;
        let count = total(hop.triggers.len(), hop.more_triggers);
        let mut told: Told = match block.map(|block| &block.what) {
            Some(Stops::KedaPaused { replicas }) => {
                let mut told: Told = words_of(words::KEDA_PAUSED).into();
                let held = replicas.map(|count| self.detail(counted(words::KEDA_HELD, count)));
                told.details.extend(held);
                return Some(told);
            }
            Some(Stops::KedaPausedOut) => return Some(words_of(words::KEDA_PAUSED_OUT).into()),
            Some(Stops::KedaNotReady) => {
                let kind = if hop.key.kind == Kind::Resource(scaled_jobs()) {
                    "ScaledJob"
                } else {
                    "ScaledObject"
                };
                words_of(words::KEDA_NOT_READY).with("kind", kind).into()
            }
            Some(Stops::TriggersFail { indexes }) => {
                counted(words::KEDA_FAILS, total(indexes.len(), 0))
                    .with("total", self.number(count))
                    .into()
            }
            Some(Stops::KedaFallback { .. }) => words_of(words::KEDA_FALLBACK).into(),
            _ if self.is_unknown(Step::Keda) => return None,
            _ => {
                let mut told: Told = counted(words::KEDA_READ, count).into();
                if hop.active == Some(false) {
                    told.details.push(self.detail(words_of(words::KEDA_IDLE)));
                }
                if hop.paused == Some(KedaPause::In) {
                    let line = self.detail(words_of(words::KEDA_PAUSED_IN));
                    told.details.push(line);
                }
                told
            }
        };
        let fallback = (self.scaling.blocks.iter()).find_map(|block| match block.what {
            Stops::KedaFallback { replicas } => replicas,
            _ => None,
        });
        if let Some(count) = fallback {
            let line = self.detail(counted(words::KEDA_FALLBACK_AT, count));
            told.details.push(line);
        }
        Some(told)
    }

    /// The workload, then what drives it when the page is its own.
    fn target(&self, block: Option<&ScalingBlock>) -> Option<Told> {
        let hop = self.scaling.target.as_ref()?;
        let mut told: Told = match block.map(|block| &block.what) {
            Some(Stops::TargetMissing) => words_of(words::TARGET_MISSING).into(),
            Some(Stops::TargetUnread) => words_of(words::TARGET_UNREAD).into(),
            Some(Stops::SelectorInvalid) => words_of(words::TARGET_SELECTOR).into(),
            Some(Stops::SharedPods { others }) => {
                let mut told: Told = words_of(words::TARGET_SHARED).into();
                let names = others.iter().take(SHOWN_SIBLINGS);
                told.details
                    .extend(names.map(|name| named("HorizontalPodAutoscaler", name)));
                return Some(told);
            }
            Some(Stops::TurnedOff) => words_of(words::TARGET_OFF).into(),
            _ if !hop.exists => return None,
            _ => counted(words::TARGET_READ, hop.wanted)
                .with("ready", self.number(hop.ready))
                .into(),
        };
        let is_own = hop.key.as_ref() == Some(&self.scaling.start);
        let line = match (&self.scaling.keda, &self.scaling.autoscaler) {
            (Some(keda), _) if is_own => named("ScaledObject", &qualified_key(&keda.key)),
            (None, Some(scaler)) if is_own => {
                named("HorizontalPodAutoscaler", &qualified_key(&scaler.key))
            }
            _ => {
                let namespace = self.scaling.start.namespace.as_deref().unwrap_or_default();
                named(&hop.kind_name, &format!("{namespace}/{}", hop.name))
            }
        };
        told.details.push(line);
        Some(told)
    }

    fn metric(&self, block: Option<&ScalingBlock>) -> Option<Told> {
        let hop = self.scaling.autoscaler.as_ref()?;
        let one = |key, name: &str| words_of(key).code("metric", name);
        Some(match block.map(|block| (&block.what, block.certain)) {
            Some((
                Stops::RequestMissing {
                    resource,
                    container,
                    ..
                },
                _,
            )) => {
                let said = words_of(words::METRIC_REQUEST)
                    .code("container", container)
                    .code("resource", resource);
                let why = self.detail(words_of(words::METRIC_REQUEST_WHY));
                Told {
                    details: vec![why],
                    ..said.into()
                }
            }
            Some((Stops::MetricsApi { api, exists }, _)) => {
                let key = if *exists {
                    words::METRIC_API_DOWN
                } else {
                    words::METRIC_API_MISSING
                };
                words_of(key).code("api", api).into()
            }
            Some((Stops::MetricUnread { metric }, certain)) => {
                let said = match metric {
                    Some(metric) => one(words::METRIC_UNREAD, metric),
                    None => words_of(words::METRICS_UNREAD),
                };
                let mut told: Told = said.into();
                if !certain {
                    let line = self.detail(words_of(words::NODE_METRIC_LEAD));
                    told.details.push(line);
                }
                told
            }
            _ if self.is_unknown(Step::Metric) => return None,
            _ if self.scaling.keda.is_some() => {
                let mut told: Told = words_of(words::METRIC_KEDA).into();
                if hop.key != self.scaling.start {
                    let name = qualified_key(&hop.key);
                    told.details.push(named("HorizontalPodAutoscaler", &name));
                }
                told
            }
            _ => match (hop.metrics.as_slice(), hop.more_metrics) {
                ([metric], 0) => one(words::METRIC_READ, &metric.name).into(),
                (metrics, more) => counted(words::METRICS_READ, total(metrics.len(), more)).into(),
            },
        })
    }

    /// What the metric that asks for the most asks for.
    fn count(&self, block: Option<&ScalingBlock>) -> Option<Told> {
        let hop = self.scaling.autoscaler.as_ref()?;
        if block.is_some() {
            return Some(words_of(words::COUNT_NO_ANSWER).into());
        }
        if self.is_unknown(Step::Count) {
            return None;
        }
        if (self.scaling.keda.as_ref()).is_some_and(|keda| keda.fallback) {
            return Some(counted(words::COUNT_FALLBACK, hop.desired).into());
        }
        let Some(metric) = main_metric(hop) else {
            return Some(counted(words::COUNT_ASKED, hop.desired).into());
        };
        let (now, target) = (metric.now.as_ref()?, metric.target.as_ref()?);
        let mut told: Told = words_of(words::COUNT_AGAINST)
            .with("now", amount(self.catalog, now))
            .with("target", amount(self.catalog, target))
            .into();
        told.meter = metric
            .ratio_permille
            .map(|now_permille| Meter { now_permille });
        if hop.metrics.len() > 1 {
            told.details.push(code(&metric.name));
        }
        let ready = (self.scaling.target.as_ref()).map_or(hop.current, |target| target.ready);
        let line = match metric.wants {
            _ if self.scaling.verdict == Verdict::Tolerated => {
                let tolerance = f64::from(hop.up.tolerance_permille) / 10.0;
                let tolerance = self.catalog.percent(tolerance);
                Some(words_of(words::COUNT_TOLERATED).with("tolerance", tolerance))
            }
            Some(wants) if wants > ready => Some(counted(words::COUNT_NEEDS, wants)),
            Some(wants) if wants < hop.current => Some(counted(words::COUNT_FEWER, wants)),
            _ if self.scaling.down == Some(DownNote::Rounds) => Some(words_of(words::COUNT_ROUNDS)),
            _ => None,
        };
        told.details.extend(line.map(|line| self.detail(line)));
        Some(told)
    }

    fn bounds(&self, block: Option<&ScalingBlock>) -> Option<Told> {
        let hop = self.scaling.autoscaler.as_ref()?;
        let between = words_of(words::BOUNDS_BETWEEN)
            .with("minimum", self.number(hop.minimum))
            .with("maximum", self.number(hop.maximum));
        if let Some(Stops::AtMaximum { maximum, .. }) = block.map(|block| &block.what) {
            let said = words_of(words::BOUNDS_MAXIMUM).with("maximum", self.number(*maximum));
            return Some(Told {
                details: vec![self.detail(between)],
                ..said.into()
            });
        }
        // The bounds are written in the autoscaler, whatever its status says.
        let mut told: Told = between.into();
        if let Some(DownNote::AtMinimum { minimum }) = self.scaling.down {
            let line = words_of(words::BOUNDS_MINIMUM).with("minimum", self.number(minimum));
            told.details.push(self.detail(line));
        }
        Some(told)
    }

    fn pace(&self, block: Option<&ScalingBlock>) -> Option<Told> {
        let hop = self.scaling.autoscaler.as_ref()?;
        let said = match block.map(|block| &block.what) {
            Some(Stops::ScaleUpOff) => return Some(words_of(words::PACE_OFF).into()),
            Some(Stops::HeldByWindow { seconds }) => {
                words_of(words::PACE_WINDOW).with("duration", seconds_text(*seconds))
            }
            Some(_) => words_of(words::PACE_POLICY),
            None if self.is_unknown(Step::Pace) => return None,
            None => words_of(words::PACE_FREE),
        };
        let mut told: Told = said.into();
        told.details.extend(self.paces(&hop.up).map(plain));
        let down = match self.scaling.down {
            Some(DownNote::Off) => Some(words_of(words::PACE_DOWN_OFF)),
            Some(DownNote::Window { seconds }) => {
                Some(words_of(words::PACE_DOWN_WINDOW).with("duration", seconds_text(seconds)))
            }
            _ => None,
        };
        told.details.extend(down.map(|line| self.detail(line)));
        Some(told)
    }

    /// "Jusqu'à 4 Pods ou le double toutes les 15s".
    fn paces(&self, pace: &Pace) -> Option<String> {
        let what = |policy: &PacePolicy| match (policy.percent, policy.value) {
            (false, value) => counted(words::PACE_PODS, value).text(self.catalog),
            (true, 100) => self.catalog.text(words::PACE_DOUBLE),
            (true, value) => words_of(words::PACE_PERCENT)
                .with("percent", self.catalog.percent(f64::from(value)))
                .text(self.catalog),
        };
        let every = |what: String, policy: &PacePolicy| {
            words_of(words::PACE_EVERY)
                .with("what", what)
                .with("duration", seconds_text(policy.period_seconds))
                .text(self.catalog)
        };
        let either = |texts: Vec<String>| {
            texts.into_iter().reduce(|first, second| {
                words_of(words::PACE_OR)
                    .with("first", first)
                    .with("second", second)
                    .text(self.catalog)
            })
        };
        // The numbers of Pods first: they are the shorter words.
        let mut policies: Vec<&PacePolicy> = pace.policies.iter().collect();
        policies.sort_by_key(|policy| policy.percent);
        let first = policies.first()?;
        let same = (policies.iter()).all(|policy| policy.period_seconds == first.period_seconds);
        let paces = if same {
            let texts = policies.iter().map(|policy| what(policy)).collect();
            every(either(texts)?, first)
        } else {
            let texts = policies.iter().map(|policy| every(what(policy), policy));
            either(texts.collect())?
        };
        Some(
            words_of(words::PACE_UP_TO)
                .with("paces", paces)
                .text(self.catalog),
        )
    }

    fn create(&self, block: Option<&ScalingBlock>) -> Option<Told> {
        let hop = self.scaling.target.as_ref()?;
        let missing = || {
            counted(
                words::CREATE_REFUSED,
                hop.wanted.saturating_sub(hop.created),
            )
            .with("wanted", self.number(hop.wanted))
        };
        let by = |what: &str| words_of(words::CREATE_BY).code("what", what);
        let detail = match block.map(|block| &block.what) {
            Some(Stops::UpdateRefused) => {
                return Some(words_of(words::CREATE_NUMBER).into());
            }
            Some(Stops::WaitsForPod { pod }) => {
                let said = words_of(words::CREATE_WAITS).code("pod", &pod.name);
                return Some(Told {
                    details: vec![self.detail(missing())],
                    ..said.into()
                });
            }
            Some(Stops::CreationRefused { refusal }) => match refusal {
                Refusal::Quota { quota, .. } => by(&format!("ResourceQuota {quota}")),
                Refusal::QuotaNeeds { fields, .. } => {
                    words_of(words::NODE_QUOTA_NEEDS).code("fields", &fields.join(", "))
                }
                Refusal::LimitRange => by("LimitRange"),
                Refusal::PodSecurity { level } => by(&format!("Pod Security {level}")),
                Refusal::Webhook { name, rules } => match rules.first() {
                    Some(rule) => by(&format!(
                        "{} {}",
                        crate::compliance::tool_name(rule.tool),
                        rule.name
                    )),
                    None => by(&format!("webhook {name}")),
                },
                Refusal::ServiceAccount { name } => words_of(why_keys::LABEL_VALUE)
                    .code("label", &format!("ServiceAccount {name}"))
                    .with("value", self.catalog.text(reach_keys::MISSING)),
                Refusal::Other => words_of(words::CREATE_CLUSTER),
            },
            _ if !hop.exists => return None,
            _ => {
                let said = counted(words::CREATE_READ, hop.created)
                    .with("wanted", self.number(hop.wanted));
                return Some(said.into());
            }
        };
        Some(Told {
            details: vec![self.detail(detail)],
            ..missing().into()
        })
    }

    fn room(&self, block: Option<&ScalingBlock>) -> Option<Told> {
        if let Some(Stops::NoRoom { pods }) = block.map(|block| &block.what) {
            let mut told: Told = counted(words::ROOM_MISSING, *pods).into();
            let new_nodes = self.scaling.room.as_ref().map(|room| &room.new_nodes);
            let line = new_nodes.map(|new_nodes| self.detail(new_node(self.catalog, new_nodes)));
            told.details.extend(line);
            return Some(told);
        }
        (!self.is_unknown(Step::Room)).then(|| words_of(words::ROOM_PASSED).into())
    }
}

/// Whether something adds a Node, in a sentence.
fn new_node(catalog: &Catalog, new_nodes: &NewNodes) -> Words {
    match new_nodes {
        NewNodes::Coming { .. } => words_of(words::NEW_COMING),
        NewNodes::Stuck { step, .. } => words_of(match step {
            NodeStep::Launch => words::NEW_LAUNCH,
            NodeStep::Register => words::NEW_REGISTER,
            NodeStep::Initialize => words::NEW_INITIALIZE,
        }),
        NewNodes::Refused { by, .. } => {
            words_of(words::NEW_REFUSED).with("scaler", scaler_name(catalog, *by))
        }
        NewNodes::Full {
            by: NodeScaler::Karpenter,
        } => words_of(words::NEW_FULL_POOLS),
        NewNodes::Full {
            by: NodeScaler::ClusterAutoscaler,
        } => words_of(words::NEW_FULL_GROUPS),
        NewNodes::Silent { by } => {
            words_of(words::NEW_SILENT).with("scaler", scaler_name(catalog, *by))
        }
        NewNodes::NotSeen => words_of(words::NEW_NOT_SEEN),
        NewNodes::Unread => words_of(words::NEW_UNREAD),
    }
}

/// The sections beside the road: the triggers of KEDA, several metrics, the quota that is used
/// up, the room on the Nodes.
pub fn sides(catalog: &Catalog, scaling: &Scaling, now: UnixMillis) -> Vec<Side> {
    let mut sides = Vec::new();
    let keda = scaling.keda.as_ref().filter(|hop| {
        let blocks = scaling.blocks.iter().any(|block| block.step == Step::Keda);
        !hop.triggers.is_empty() && (hop.key == scaling.start || blocks)
    });
    sides.extend(keda.map(|hop| triggers(catalog, hop)));
    let scaler = scaling.autoscaler.as_ref();
    let scaler = scaler.filter(|hop| hop.metrics.len() > 1 || hop.more_metrics > 0);
    sides.extend(scaler.map(|hop| metrics(catalog, hop)));
    let quota = scaling.blocks.iter().find_map(|block| match &block.what {
        Stops::CreationRefused {
            refusal: Refusal::Quota { lines, .. },
        } if !lines.is_empty() => Some(lines),
        _ => None,
    });
    sides.extend(quota.map(|lines| {
        Side {
            rows: (lines.iter())
                .map(|line| SideRow {
                    count: None,
                    label: safe(&line.resource),
                    value: words_of(words::QUOTA_USED)
                        .with("used", safe(&line.used))
                        .with("limit", safe(&line.limited))
                        .segments(catalog),
                    detail: None,
                    state: Some(part(
                        words_of(words::QUOTA_ASKS)
                            .with("requested", safe(&line.requested))
                            .text(catalog),
                        Tone::Critical,
                    )),
                })
                .collect(),
            ..Side::new(catalog.text(words::QUOTA_TITLE))
        }
    }));
    if let Some(room) = &scaling.room {
        // The step of the road says already whether something adds a Node.
        sides.extend(rooms(catalog, room, false, true, now));
    }
    sides
}

/// The sections under the chain of a Pod that waits for room on a Node; `own_chain`: that
/// chain is the one of its road, which has the NodeClaim and its message already.
pub fn room_sides(
    catalog: &Catalog,
    room: &RoomHop,
    own_chain: bool,
    now: UnixMillis,
) -> Vec<Side> {
    rooms(catalog, room, true, own_chain, now)
}

fn triggers(catalog: &Catalog, hop: &KedaHop) -> Side {
    let state = |trigger: &TriggerHop| match trigger.failures {
        Some(count) => {
            let text = counted(words::TRIGGER_FAILS, count.max(1)).text(catalog);
            Some(part(text, Tone::Critical))
        }
        // Without its condition, nothing says that the others are read.
        None => (hop.ready == Some(true) || hop.triggers.iter().any(|one| one.failures.is_some()))
            .then(|| part(catalog.text(words::TRIGGER_READ), Tone::Neutral)),
    };
    let rows = (hop.triggers.iter()).map(|trigger| SideRow {
        count: None,
        label: safe(&trigger.kind),
        value: match &trigger.name {
            Some(name) => code(name),
            None => plain("—".to_string()),
        },
        detail: (trigger.authentication.as_ref()).map(|name| {
            words_of(words::TRIGGER_AUTH)
                .code("name", name)
                .segments(catalog)
        }),
        state: state(trigger),
    });
    let more = (hop.more_triggers > 0).then(|| {
        let more = counted(words::TRIGGERS_MORE, hop.more_triggers);
        more_row(more.text(catalog))
    });
    Side {
        rows: rows.chain(more).collect(),
        note: Some(catalog.text(words::TRIGGERS_NOTE)),
        ..Side::new(catalog.text(words::TRIGGERS_TITLE))
    }
}

fn more_row(label: String) -> SideRow {
    SideRow {
        count: None,
        label,
        value: Vec::new(),
        detail: None,
        state: None,
    }
}

fn metrics(catalog: &Catalog, hop: &AutoscalerHop) -> Side {
    let rows = hop.metrics.iter().map(|metric| {
        let value = match (&metric.now, &metric.target) {
            (Some(now), Some(target)) => words_of(words::COUNT_AGAINST)
                .with("now", amount(catalog, now))
                .with("target", amount(catalog, target))
                .segments(catalog),
            _ => plain(catalog.text(words::UNKNOWN)),
        };
        let wants = metric.wants.map(|count| counted(words::PODS, count));
        SideRow {
            count: None,
            label: safe(&metric.name),
            value,
            detail: metric.container.as_deref().map(code),
            state: wants.map(|wants| part(wants.text(catalog), Tone::Neutral)),
        }
    });
    let more = (hop.more_metrics > 0).then(|| {
        let more = counted(words::METRICS_MORE, hop.more_metrics);
        more_row(more.text(catalog))
    });
    Side {
        rows: rows.chain(more).collect(),
        ..Side::new(catalog.text(words::METRICS_TITLE))
    }
}

/// "Place sur les Nodes", why each one is of no use; "Nouveau Node", whether something adds
/// one: `alone` when no road says it above, `has_claim` when the chain draws the NodeClaim.
fn rooms(
    catalog: &Catalog,
    room: &RoomHop,
    alone: bool,
    has_claim: bool,
    now: UnixMillis,
) -> Vec<Side> {
    let mut sides = Vec::new();
    if !room.reasons.is_empty() {
        sides.push(Side {
            rows: (room.reasons.iter())
                .map(|reason| reason_row(catalog, reason, room.nodes))
                .collect(),
            ..Side::new(catalog.text(words::ROOM_TITLE))
        });
    }
    let mut node = Side::new(catalog.text(words::NODE_TITLE));
    let mut lead = new_node(catalog, &room.new_nodes).segments(catalog);
    let mut reasons: &[NodeReason] = &[];
    match &room.new_nodes {
        NewNodes::Coming {
            name: Some(name), ..
        } => {
            lead.extend(plain(" · ".to_string()));
            lead.extend(code(name));
        }
        NewNodes::Stuck { said, claim, .. } => {
            if let Some(claim) = claim {
                lead.extend(plain(" · ".to_string()));
                lead.extend(code(&claim.name));
            }
            let said = said.as_ref().filter(|_| !has_claim || claim.is_none());
            node.raw = raw_of(catalog, said, now);
        }
        NewNodes::Refused {
            reasons: why, said, ..
        } => {
            reasons = why;
            // Read into its reasons, the message says nothing more.
            node.raw = raw_of(catalog, said.as_ref().filter(|_| why.is_empty()), now);
        }
        _ => {}
    }
    node.rows
        .extend((reasons.iter()).map(|reason| group_reason_row(catalog, reason)));
    let full = matches!(room.new_nodes, NewNodes::Full { .. });
    let groups = room.groups.iter();
    node.rows
        .extend(groups.map(|group| group_row(catalog, group, full)));
    if alone || (node.rows.is_empty() && node.raw.is_none()) {
        node.lead = Some(lead);
    }
    // Under a road, a section that repeats its step is left out.
    if alone || !node.rows.is_empty() || node.raw.is_some() {
        sides.push(node);
    }
    sides
}

fn raw_of(catalog: &Catalog, said: Option<&ClusterSaid>, now: UnixMillis) -> Option<WhyRaw> {
    let said = said.filter(|said| !said.message.is_empty())?;
    Some(WhyRaw {
        head: said_head(catalog, said, now),
        message: safe(&said.message),
    })
}

/// A count at the head of a text, apart from the rest: "4", "Nodes sur 6".
fn split_count(catalog: &Catalog, count: u32, text: String) -> (Option<String>, String) {
    let number = catalog.count(u64::from(count));
    match text.strip_prefix(number.as_str()) {
        Some(rest) => (Some(number), rest.trim_start().to_string()),
        None => (None, text),
    }
}

fn reason_row(catalog: &Catalog, reason: &NodeReason, nodes: Option<u32>) -> SideRow {
    let (count, label) = match (reason.count, nodes) {
        (None, _) => (None, catalog.text(words::ROOM_POD)),
        (Some(count), Some(nodes)) => {
            let text = counted(words::ROOM_NODES, count)
                .with("total", catalog.count(u64::from(nodes)))
                .text(catalog);
            split_count(catalog, count, text)
        }
        (Some(count), None) => {
            let text = counted(words::ROOM_NODES_ONLY, count).text(catalog);
            split_count(catalog, count, text)
        }
    };
    SideRow {
        count,
        label,
        value: reason_text(catalog, reason),
        detail: None,
        state: None,
    }
}

fn group_reason_row(catalog: &Catalog, reason: &NodeReason) -> SideRow {
    let count = reason.count.unwrap_or(1);
    let text = counted(words::GROUPS, count).text(catalog);
    let (count, label) = split_count(catalog, count, text);
    SideRow {
        count,
        label,
        value: reason_text(catalog, reason),
        detail: None,
        state: None,
    }
}

/// Why a Node is of no use; a reason the app does not know, as the cluster writes it.
fn reason_text(catalog: &Catalog, reason: &NodeReason) -> Vec<TextSegment> {
    let detail = reason.detail.as_deref().filter(|text| !text.is_empty());
    let key = match reason.why {
        NodeCause::Cpu => words::REASON_CPU,
        NodeCause::Memory => words::REASON_MEMORY,
        NodeCause::Resource => words::REASON_RESOURCE,
        NodeCause::Pods => words::REASON_PODS,
        NodeCause::Taint if detail.is_some() => words::REASON_TAINT,
        NodeCause::Taint => words::REASON_TAINT_ANY,
        NodeCause::NodeAffinity => words::REASON_NODE_AFFINITY,
        NodeCause::PodAffinity => words::REASON_POD_AFFINITY,
        NodeCause::PodAntiAffinity => words::REASON_POD_ANTI_AFFINITY,
        NodeCause::Spread => words::REASON_SPREAD,
        NodeCause::Cordoned => words::REASON_CORDONED,
        NodeCause::VolumeZone => words::REASON_VOLUME_ZONE,
        NodeCause::VolumeMissing => words::REASON_VOLUME_MISSING,
        NodeCause::VolumeLimit => words::REASON_VOLUME_LIMIT,
        NodeCause::Claim => words::REASON_CLAIM,
        NodeCause::Port => words::REASON_PORT,
        NodeCause::GroupMaximum => words::REASON_GROUP_MAXIMUM,
        NodeCause::GroupBackoff => words::REASON_GROUP_BACKOFF,
        NodeCause::GroupNotReady => words::REASON_GROUP_NOT_READY,
        NodeCause::ClusterLimit => words::REASON_CLUSTER_LIMIT,
        NodeCause::Other => return code(detail.unwrap_or("—")),
    };
    let takes_detail = matches!(reason.why, NodeCause::Resource | NodeCause::Taint);
    match detail.filter(|_| takes_detail) {
        Some(detail) => words_of(key).code("detail", detail).segments(catalog),
        None => words_of(key).segments(catalog),
    }
}

/// A NodePool, or a group of the cluster-autoscaler: its size, or the limit it reached.
fn group_row(catalog: &Catalog, group: &NodeGroup, all_full: bool) -> SideRow {
    let label = if group.key.is_some() {
        "NodePool".to_string()
    } else {
        catalog.text(words::GROUP)
    };
    let tone = if group.full && all_full {
        Tone::Critical
    } else if group.full {
        Tone::Warning
    } else {
        Tone::Neutral
    };
    let limits = if group.full {
        reached(group)
    } else {
        group.limits.iter().collect()
    };
    let state = if limits.is_empty() {
        let nodes = group.nodes.map(|nodes| catalog.count(u64::from(nodes)));
        let maximum = (group.maximum).map(|maximum| catalog.count(u64::from(maximum)));
        nodes.zip(maximum).map(|(nodes, maximum)| {
            words_of(words::GROUP_NODES)
                .with("nodes", nodes)
                .with("maximum", maximum)
                .text(catalog)
        })
    } else {
        let limits: Vec<String> = (limits.into_iter())
            .map(|limit| limit_text(catalog, limit))
            .collect();
        Some(limits.join(" · "))
    };
    SideRow {
        count: None,
        label,
        value: code(&group.name),
        detail: (group.said.as_ref())
            .filter(|said| !said.message.is_empty())
            .map(|said| code(&said.message)),
        state: state.map(|state| part(state, tone)),
    }
}
