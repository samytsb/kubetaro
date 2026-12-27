//! What the cluster says of the road of a scale-up, one short read after another. See the
//! rules of [`super`].

use futures_util::future::{join, join3};
use kd_api::deletion::Said;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindList, ResourceId};
use kd_api::scaling::{
    CutList, NodeGroup, Refusal, TargetHop, autoscalers, has_scaling, may_scale, node_claims,
    node_pools, scaled_objects,
};
use kd_api::{Kind, ObjectKey};
use kube_core::params::ListParams;
use serde_json::Value;

use super::autoscaler::{self, AutoscalerFacts, Reference};
use super::clean::{EVENT_TIMES, Hidden, time_of};
use super::groups::{self, Claim};
use super::keda::{self, KedaFacts};
use super::says;
use crate::argo_rollout::annotation;
use crate::kinds::engine_kind;
use crate::live::{ApiTransport, ResourceSpec};
use crate::reach::{Reader, Refusals, Step, count, spec, text};

/// What a list holds, as Kubernetes writes it, and the most that is asked for.
type Asked = (&'static str, u32);

/// The autoscalers of one namespace.
const SCALERS: Asked = ("HorizontalPodAutoscalers", 500);

/// The ScaledObjects of one namespace.
const SCALED_OBJECTS: Asked = ("ScaledObjects", 500);

/// The ReplicaSets of one namespace.
const REPLICA_SETS: Asked = ("ReplicaSets", 500);

/// The Events of one object.
const EVENTS: Asked = ("Events", 100);

/// The NodePools of the cluster.
const POOLS: Asked = ("NodePools", 50);

/// The NodeClaims of the cluster.
const CLAIMS: Asked = ("NodeClaims", 200);

/// Where the cluster-autoscaler writes its status.
const STATUS_NAMESPACE: &str = "kube-system";
const STATUS_NAME: &str = "cluster-autoscaler-status";

/// What the cluster said of the road from one object.
#[derive(Debug, Clone, PartialEq)]
pub struct ScalingFacts {
    pub(super) start: ObjectKey,
    pub(super) keda: Option<KedaFacts>,
    pub(super) autoscaler: Option<AutoscalerFacts>,
    /// An autoscaler may be there: it could not be read.
    pub(super) autoscaler_unread: bool,
    /// The other autoscalers that name the same workload.
    pub(super) others: Vec<String>,
    pub(super) target: Option<TargetFacts>,
    /// The API of a metric that could not be read.
    pub(super) api: Option<ApiFacts>,
    /// The steps that could not be read.
    pub(super) unread: Vec<ChainRead>,
    /// The lists read in part, without what was looked for.
    pub(super) cut: Vec<CutList>,
    /// What was refused, for the next read.
    pub refused: Refusals,
}

impl ScalingFacts {
    /// What is known of the Pod `start` without asking anything: the app watches it.
    pub fn of_pod(start: &ObjectKey) -> ScalingFacts {
        ScalingFacts::nothing(start, &Refusals::default())
    }

    fn nothing(start: &ObjectKey, refused: &Refusals) -> ScalingFacts {
        ScalingFacts {
            start: start.clone(),
            keda: None,
            autoscaler: None,
            autoscaler_unread: false,
            others: Vec::new(),
            target: None,
            api: None,
            unread: Vec::new(),
            cut: Vec::new(),
            refused: refused.clone(),
        }
    }
}

/// The workload as read.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct TargetFacts {
    pub(super) hop: TargetHop,
    /// The cluster refused to create a Pod.
    pub(super) refusal: Option<(Refusal, Said)>,
    /// What would say why its Pods are missing (its ReplicaSets, its Events) could not be read.
    pub(super) unsaid: bool,
    /// A StatefulSet that creates its Pods one after another.
    pub(super) ordered: bool,
    /// It was created with `spec.paused` and never started a version.
    pub(super) never_started: bool,
}

/// The APIService of a metric.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ApiFacts {
    pub(super) name: String,
    pub(super) exists: bool,
    /// Its `Available` condition, when it is not `True`.
    pub(super) said: Option<Said>,
}

/// What was read about the room for one Pod.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomFacts {
    /// The uid of the Pod.
    pub(super) pod: String,
    /// What the cluster-autoscaler last said of it: it adds a Node, or it does not.
    pub(super) autoscaler: Option<AutoscalerSays>,
    /// What Karpenter last said of it.
    pub(super) karpenter: Option<KarpenterSays>,
    /// The cluster serves the kinds of Karpenter.
    pub(super) has_karpenter: bool,
    /// The cluster-autoscaler writes its status.
    pub(super) has_status: bool,
    pub(super) groups: Vec<NodeGroup>,
    /// Every NodePool is at its limit: all of them were read.
    pub(super) all_full: bool,
    pub(super) claims: Vec<Claim>,
    /// The steps that could not be read.
    pub(super) unread: Vec<ChainRead>,
    /// The lists read in part, without what was looked for.
    pub(super) cut: Vec<CutList>,
    /// What was refused, for the next read.
    pub refused: Refusals,
}

impl RoomFacts {
    /// The uid of the Pod it was read for.
    pub fn pod(&self) -> &str {
        &self.pod
    }
}

/// An Event of the cluster-autoscaler about a Pod.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AutoscalerSays {
    /// It adds a Node; `false`: it does not.
    pub(super) adds: bool,
    pub(super) group: Option<String>,
    pub(super) reasons: Vec<kd_api::scaling::NodeReason>,
    pub(super) said: Said,
}

/// An Event of Karpenter about a Pod.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct KarpenterSays {
    pub(super) what: KarpenterEvent,
    pub(super) said: Said,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum KarpenterEvent {
    /// It keeps a place for the Pod, on this NodeClaim when it names one.
    Nominated(Option<String>),
    /// No NodePool is of use.
    Refused {
        /// They are at their limits.
        full: bool,
    },
    /// The cloud has no such machine left.
    NoCapacity,
}

/// How a read ended.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadOutcome {
    /// It was read; a step inside can have failed.
    Read(Box<ScalingFacts>),
    /// The start does not exist.
    Gone,
    /// The start cannot be read.
    Unread(ChainRead),
}

/// Reads the road from `start` (an autoscaler, an object of KEDA, a workload or a Pod) among
/// the `kinds` the cluster serves. What `refused` holds is not asked again. Of a Pod nothing
/// is asked: the app watches it.
pub async fn read(
    transport: &dyn ApiTransport,
    start: &ObjectKey,
    kinds: &KindList,
    refused: &Refusals,
) -> ReadOutcome {
    let road = Road {
        reader: Reader { transport, refused },
        kinds,
        namespace: start.namespace.as_deref().unwrap_or_default(),
    };
    let mut notes = Notes::default();
    let facts = ScalingFacts::nothing(start, refused);
    let facts = match start.kind {
        Kind::Pod => Ok(facts),
        Kind::Resource(id) if id == autoscalers() => {
            road.follow_autoscaler(facts, &mut notes).await
        }
        kind if has_scaling(kind) => road.follow_keda(facts, &mut notes).await,
        kind if may_scale(kind) => road.follow_workload(facts, &mut notes).await,
        _ => return ReadOutcome::Gone,
    };
    match facts {
        Ok(mut facts) => {
            facts.cut = notes.into(&mut facts.unread, &mut facts.refused);
            ReadOutcome::Read(Box::new(facts))
        }
        Err(Stop::Gone) => ReadOutcome::Gone,
        Err(Stop::Unread(read)) => ReadOutcome::Unread(read),
    }
}

/// Reads whether something adds a Node for the Pod `pod`, whose uid is `uid`.
pub async fn read_room(
    transport: &dyn ApiTransport,
    pod: &ObjectKey,
    uid: &str,
    kinds: &KindList,
    refused: &Refusals,
) -> RoomFacts {
    let road = Road {
        reader: Reader { transport, refused },
        kinds,
        namespace: pod.namespace.as_deref().unwrap_or_default(),
    };
    let mut facts = RoomFacts {
        pod: uid.to_string(),
        autoscaler: None,
        karpenter: None,
        has_karpenter: kinds.get(node_pools()).is_some(),
        has_status: false,
        groups: Vec::new(),
        all_full: false,
        claims: Vec::new(),
        unread: Vec::new(),
        cut: Vec::new(),
        refused: refused.clone(),
    };
    let mut notes = Notes::default();
    if facts.has_karpenter {
        let (events, pools, claims) = join3(
            road.events(uid),
            road.list(&road.karpenter(node_pools(), "nodepools"), None, POOLS),
            road.list(&road.karpenter(node_claims(), "nodeclaims"), None, CLAIMS),
        )
        .await;
        facts.take_events(notes.newest(events, road.namespace));
        let pools = notes.take(pools, None).unwrap_or_default();
        facts.groups = pools.items.iter().filter_map(groups::pool).collect();
        facts.all_full = pools.cut.is_none()
            && !facts.groups.is_empty()
            && facts.groups.iter().all(|group| group.full);
        if facts.karpenter.is_none() {
            notes.cut(pools.cut);
        }
        // Those that matter first: at their limit, or with something wrong.
        facts
            .groups
            .sort_by_key(|group| !group.full && group.said.is_none());
        facts.groups.truncate(kd_api::scaling::MAX_NODE_GROUPS);
        let claims = notes.take(claims, None).unwrap_or_default();
        facts.claims = claims.items.iter().filter_map(groups::claim).collect();
        if facts.misses_its_claim() {
            notes.cut(claims.cut);
        }
    } else {
        let status = spec(Kind::ConfigMap, "", "configmaps", true);
        let (events, status) = join(
            road.events(uid),
            road.reader
                .object(&status, Some(STATUS_NAMESPACE), STATUS_NAME),
        )
        .await;
        facts.take_events(notes.newest(events, road.namespace));
        let status = notes.take(status, Some(STATUS_NAMESPACE)).flatten();
        facts.has_status = status.is_some();
        facts.groups = status
            .as_ref()
            .and_then(|map| map.pointer("/data/status"))
            .and_then(Value::as_str)
            .map(groups::autoscaler_groups)
            .unwrap_or_default();
    }
    facts.cut = notes.into(&mut facts.unread, &mut facts.refused);
    facts
}

impl RoomFacts {
    /// Whether Karpenter keeps a place for the Pod on a NodeClaim that was not read.
    fn misses_its_claim(&self) -> bool {
        let says = self.karpenter.as_ref().map(|says| &says.what);
        let Some(KarpenterEvent::Nominated(Some(name))) = says else {
            return false;
        };
        self.claims.iter().all(|claim| &claim.name != name)
    }

    /// Keeps the newest Event of each of the two that add Nodes.
    fn take_events(&mut self, events: Vec<Value>) {
        let hidden = Hidden::default();
        for event in events {
            let raw = event.get("message").and_then(Value::as_str);
            let raw = raw.unwrap_or_default();
            let reason = text(&event, "/reason").unwrap_or_default();
            let by_karpenter = ["/source/component", "/reportingComponent"]
                .into_iter()
                .filter_map(|at| event.pointer(at)?.as_str())
                .any(|from| from.contains("karpenter") || from.contains("eks-auto-mode"));
            let what = match reason.as_str() {
                "Nominated" if by_karpenter => {
                    Some(KarpenterEvent::Nominated(says::nominated_claim(raw)))
                }
                "FailedScheduling" if by_karpenter => Some(KarpenterEvent::Refused {
                    full: says::over_limits(raw),
                }),
                "InsufficientCapacityError" => Some(KarpenterEvent::NoCapacity),
                _ => None,
            };
            let said = hidden.said_by_event(&event);
            if let Some(what) = what {
                if self
                    .karpenter
                    .as_ref()
                    .is_none_or(|known| known.said.at <= said.at)
                {
                    self.karpenter = Some(KarpenterSays { what, said });
                }
                continue;
            }
            let adds = match reason.as_str() {
                "TriggeredScaleUp" => true,
                "NotTriggerScaleUp" => false,
                _ => continue,
            };
            if self
                .autoscaler
                .as_ref()
                .is_none_or(|known| known.said.at <= said.at)
            {
                self.autoscaler = Some(AutoscalerSays {
                    adds,
                    group: says::triggered_group(raw).filter(|_| adds),
                    reasons: if adds {
                        Vec::new()
                    } else {
                        says::not_triggered(raw)
                    },
                    said,
                });
            }
        }
    }
}

/// The start itself could not be read.
enum Stop {
    Gone,
    Unread(ChainRead),
}

/// The first objects of a list.
#[derive(Default)]
struct Page {
    items: Vec<Value>,
    /// The cluster holds more.
    cut: Option<CutList>,
}

/// What is missing from the road.
#[derive(Default)]
struct Notes {
    /// The steps that failed, each with its namespace.
    failed: Vec<(ChainRead, Option<String>)>,
    /// The lists read in part.
    cut: Vec<CutList>,
}

impl Notes {
    /// What `step` read; notes why when it did not.
    fn take<T>(&mut self, step: Step<T>, namespace: Option<&str>) -> Option<T> {
        match step {
            Ok(found) => Some(found),
            Err(read) => {
                self.failed.push((read, namespace.map(str::to_string)));
                None
            }
        }
    }

    /// The Events of `step`, of which the newest counts: it can be in the part that was cut.
    fn newest(&mut self, step: Step<Page>, namespace: &str) -> Vec<Value> {
        let page = self.take(step, Some(namespace)).unwrap_or_default();
        self.cut(page.cut);
        page.items
    }

    /// Notes that what was looked for is not in the part of the list that was read.
    fn cut(&mut self, list: Option<CutList>) {
        add_cut(&mut self.cut, list);
    }

    /// How many steps failed so far.
    fn failures(&self) -> usize {
        self.failed.len()
    }

    fn into(self, unread: &mut Vec<ChainRead>, refused: &mut Refusals) -> Vec<CutList> {
        for (read, namespace) in self.failed {
            refused.note_read(&read, namespace.as_deref());
            if !unread.contains(&read) {
                unread.push(read);
            }
        }
        self.cut
    }
}

/// Adds `list` to `cut`, once: the Events of two objects have the same line.
pub(super) fn add_cut(cut: &mut Vec<CutList>, list: Option<CutList>) {
    if let Some(list) = list
        && !cut.contains(&list)
    {
        cut.push(list);
    }
}

pub(super) fn conditions(object: &Value) -> impl Iterator<Item = &Value> {
    object
        .pointer("/status/conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The condition of the type `name`, whatever its status.
pub(super) fn condition<'v>(object: &'v Value, name: &str) -> Option<&'v Value> {
    conditions(object).find(|condition| condition.get("type").and_then(Value::as_str) == Some(name))
}

/// The status of a condition; `None`: `Unknown`.
pub(super) fn status_of(condition: &Value) -> Option<bool> {
    match condition.get("status").and_then(Value::as_str) {
        Some("True") => Some(true),
        Some("False") => Some(false),
        _ => None,
    }
}

pub(super) fn number(object: &Value, pointer: &str) -> Option<u32> {
    let found = object.pointer(pointer)?.as_u64()?;
    u32::try_from(found).ok()
}

/// The object that controls `object`, when its kind is `kind` of the group `group`.
fn controller<'v>(object: &'v Value, group: &str, kind: &str) -> Option<&'v str> {
    object
        .pointer("/metadata/ownerReferences")?
        .as_array()?
        .iter()
        .find(|owner| {
            let field = |name: &str| owner.get(name).and_then(Value::as_str);
            field("kind") == Some(kind)
                && field("apiVersion").is_some_and(|version| version.starts_with(group))
        })?
        .get("name")?
        .as_str()
}

/// The road in one namespace.
struct Road<'a> {
    reader: Reader<'a>,
    kinds: &'a KindList,
    namespace: &'a str,
}

/// The workloads every cluster serves, for a cluster that has not said its kinds yet: the
/// kind, the group and the plural.
const WORKLOADS: [(&str, &str, &str); 3] = [
    ("Deployment", "apps", "deployments"),
    ("StatefulSet", "apps", "statefulsets"),
    ("ReplicaSet", "apps", "replicasets"),
];

impl Road<'_> {
    /// The version `id` is served in; `usual` when the cluster has not said it.
    fn version(&self, id: ResourceId, usual: &str) -> String {
        let served = self.kinds.get(id).map(|kind| kind.version.clone());
        served.unwrap_or_else(|| usual.to_string())
    }

    fn autoscalers(&self) -> ResourceSpec {
        let id = autoscalers();
        ResourceSpec {
            // `v1` has the CPU alone, in another shape.
            version: Some(self.version(id, "v2"))
                .filter(|version| version != "v1")
                .unwrap_or_else(|| "v2".to_string()),
            ..spec(
                Kind::Resource(id),
                "autoscaling",
                "horizontalpodautoscalers",
                true,
            )
        }
    }

    fn keda(&self, kind: Kind) -> ResourceSpec {
        let (id, plural) = match kind {
            Kind::Resource(id) if id != scaled_objects() => (id, "scaledjobs"),
            _ => (scaled_objects(), "scaledobjects"),
        };
        ResourceSpec {
            version: self.version(id, "v1alpha1"),
            ..spec(
                Kind::Resource(id),
                kd_api::scaling::KEDA_GROUP,
                plural,
                true,
            )
        }
    }

    fn karpenter(&self, id: ResourceId, plural: &str) -> ResourceSpec {
        ResourceSpec {
            version: self.version(id, "v1"),
            ..spec(
                Kind::Resource(id),
                kd_api::scaling::KARPENTER_GROUP,
                plural,
                false,
            )
        }
    }

    /// How the workload `named` is asked for; `None`: the cluster does not serve its kind.
    fn workload(&self, named: &Reference) -> Option<ResourceSpec> {
        let served = self
            .kinds
            .kinds
            .iter()
            .find(|kind| kind.name == named.kind && kind.group == named.group);
        if let Some(kind) = served {
            return Some(ResourceSpec {
                version: kind.version.clone(),
                ..spec(kind.kind, &kind.group, &kind.plural, kind.namespaced)
            });
        }
        WORKLOADS
            .iter()
            .find(|(kind, group, _)| *kind == named.kind && *group == named.group)
            .map(|(_, group, plural)| spec(engine_kind(group, plural), group, plural, true))
    }

    async fn list(&self, spec: &ResourceSpec, namespace: Option<&str>, asked: Asked) -> Step<Page> {
        self.page(spec, namespace, asked, ListParams::default())
            .await
    }

    /// The Events of one object, by its uid: another one may have had its name.
    async fn events(&self, uid: &str) -> Step<Page> {
        let params = ListParams::default().fields(&format!("involvedObject.uid={uid}"));
        let events = spec(Kind::Event, "", "events", true);
        self.page(&events, Some(self.namespace), EVENTS, params)
            .await
    }

    async fn page(
        &self,
        spec: &ResourceSpec,
        namespace: Option<&str>,
        (kinds, limit): Asked,
        params: ListParams,
    ) -> Step<Page> {
        let params = params.limit(limit);
        let (items, is_cut) = self.reader.list(spec, namespace, params).await?;
        let cut = is_cut.then(|| CutList {
            kinds: kinds.to_string(),
            read: count(items.len()),
        });
        Ok(Page { items, cut })
    }

    async fn follow_autoscaler(
        &self,
        mut facts: ScalingFacts,
        notes: &mut Notes,
    ) -> Result<ScalingFacts, Stop> {
        let object = self.start(&self.autoscalers(), &facts.start.name).await?;
        let named = autoscaler::target_of(&object);
        let (hidden, listed) = join(
            self.owner(&object, &mut facts, notes),
            self.list(&self.autoscalers(), Some(self.namespace), SCALERS),
        )
        .await;
        // Those of the same workload, to say which ones share its Pods. A list that is refused
        // or cut is not a step that is missing: the controller says it when it matters.
        if let Err(read) = &listed {
            facts.refused.note_read(read, Some(self.namespace));
        }
        facts.others = others(&listed.unwrap_or_default().items, &object, &named);
        self.follow(&object, &named, &hidden, &mut facts, notes)
            .await;
        Ok(facts)
    }

    async fn follow_keda(
        &self,
        mut facts: ScalingFacts,
        notes: &mut Notes,
    ) -> Result<ScalingFacts, Stop> {
        let start = facts.start.clone();
        let object = self.start(&self.keda(start.kind), &start.name).await?;
        let hidden = Hidden::of_triggers(keda::triggers_of(&object));
        let mut found = keda::facts(&start, &object, &hidden);
        self.failure(&mut found, &hidden, notes).await;
        let is_object = start.kind == Kind::Resource(scaled_objects());
        facts.keda = Some(found);
        if !is_object {
            return Ok(facts);
        }
        let named = Reference::at(
            &object,
            "/spec/scaleTargetRef",
            Some(("Deployment", "apps")),
        );
        let name = facts
            .keda
            .as_ref()
            .and_then(|keda| keda.hop.autoscaler.clone())
            .unwrap_or_else(|| format!("keda-hpa-{}", start.name));
        let step = self
            .reader
            .object(&self.autoscalers(), Some(self.namespace), &name)
            .await;
        facts.autoscaler_unread = step.is_err();
        match notes.take(step, Some(self.namespace)).flatten() {
            Some(autoscaler) => {
                self.follow(&autoscaler, &named, &hidden, &mut facts, notes)
                    .await;
            }
            None => facts.target = Some(self.target(&named, notes).await),
        }
        Ok(facts)
    }

    async fn follow_workload(
        &self,
        mut facts: ScalingFacts,
        notes: &mut Notes,
    ) -> Result<ScalingFacts, Stop> {
        let start = facts.start.clone();
        let Some((plural, group, kind)) = workload_of(start.kind) else {
            return Err(Stop::Gone);
        };
        let named = Reference {
            group: group.to_string(),
            kind: kind.to_string(),
            name: start.name.clone(),
        };
        let own = ResourceSpec {
            version: match start.kind {
                Kind::Resource(id) if group != "apps" => self.version(id, "v1alpha1"),
                _ => "v1".to_string(),
            },
            ..spec(start.kind, group, plural, true)
        };
        let (object, listed) = join(
            self.start(&own, &start.name),
            self.list(&self.autoscalers(), Some(self.namespace), SCALERS),
        )
        .await;
        let object = object?;
        let refused = listed.is_err();
        let listed = notes.take(listed, Some(self.namespace)).unwrap_or_default();
        let mut mine = listed
            .items
            .iter()
            .filter(|scaler| same_workload(&autoscaler::target_of(scaler), &named));
        if let Some(scaler) = mine.next() {
            facts.others = mine
                .filter_map(|other| text(other, "/metadata/name"))
                .collect();
            let hidden = self.owner(scaler, &mut facts, notes).await;
            self.read_metrics(scaler, &hidden, &mut facts, notes).await;
        } else {
            facts.autoscaler_unread = refused || listed.cut.is_some();
            notes.cut(listed.cut);
            if self.kinds.get(scaled_objects()).is_some() {
                // KEDA removes the autoscaler of a ScaledObject that is paused.
                self.scaled_object_of(&named, &mut facts, notes).await;
            }
        }
        facts.target = Some(self.target_facts(&own, &named, &object, notes).await);
        Ok(facts)
    }

    /// The object the road starts from.
    async fn start(&self, spec: &ResourceSpec, name: &str) -> Result<Value, Stop> {
        match self.reader.object(spec, Some(self.namespace), name).await {
            Ok(Some(object)) => Ok(object),
            Ok(None) => Err(Stop::Gone),
            Err(read) => Err(Stop::Unread(read)),
        }
    }

    /// Reads the ScaledObject that owns the autoscaler `scaler`, and gives what its messages
    /// may not show.
    async fn owner(&self, scaler: &Value, facts: &mut ScalingFacts, notes: &mut Notes) -> Hidden {
        let Some(name) = controller(scaler, kd_api::scaling::KEDA_GROUP, "ScaledObject") else {
            return Hidden::default();
        };
        let kind = Kind::Resource(scaled_objects());
        let key = ObjectKey::namespaced(kind, self.namespace, name);
        let step = self
            .reader
            .object(&self.keda(kind), Some(self.namespace), name)
            .await;
        let read = step.as_ref().err().cloned();
        match notes.take(step, Some(self.namespace)) {
            Some(Some(object)) => {
                let hidden = Hidden::of_triggers(keda::triggers_of(&object));
                let mut found = keda::facts(&key, &object, &hidden);
                self.failure(&mut found, &hidden, notes).await;
                facts.keda = Some(found);
                hidden
            }
            Some(None) => Hidden::default(),
            None => {
                facts.keda = read.map(|read| KedaFacts::unread(key, read));
                Hidden::default()
            }
        }
    }

    /// The ScaledObject of the workload `named`, when it has one without an autoscaler.
    async fn scaled_object_of(
        &self,
        named: &Reference,
        facts: &mut ScalingFacts,
        notes: &mut Notes,
    ) {
        let kind = Kind::Resource(scaled_objects());
        let step = self
            .list(&self.keda(kind), Some(self.namespace), SCALED_OBJECTS)
            .await;
        let listed = notes.take(step, Some(self.namespace)).unwrap_or_default();
        let usual = Some(("Deployment", "apps"));
        let found = listed.items.iter().find(|object| {
            same_workload(&Reference::at(object, "/spec/scaleTargetRef", usual), named)
        });
        let Some((object, name)) =
            found.and_then(|object| Some((object, text(object, "/metadata/name")?)))
        else {
            return notes.cut(listed.cut);
        };
        let hidden = Hidden::of_triggers(keda::triggers_of(object));
        let key = ObjectKey::namespaced(kind, self.namespace, &name);
        let mut found = keda::facts(&key, object, &hidden);
        self.failure(&mut found, &hidden, notes).await;
        facts.keda = Some(found);
    }

    /// The Event of the trigger that fails, when one does.
    async fn failure(&self, facts: &mut KedaFacts, hidden: &Hidden, notes: &mut Notes) {
        let fails = facts.said.is_some() || !facts.failing().is_empty() || facts.hop.fallback;
        if !fails || facts.uid.is_empty() {
            return;
        }
        let events = self.events(&facts.uid).await;
        facts.event = notes
            .newest(events, self.namespace)
            .iter()
            .filter(|event| text(event, "/reason").as_deref() == Some("KEDAScalerFailed"))
            .map(|event| hidden.said_by_event(event))
            .max_by_key(|said| said.at);
        // A trigger KEDA cannot reach and an object it cannot use have the same condition:
        // only the first one has an Event.
        let is_alone = facts.hop.triggers.len() == 1 && facts.hop.more_triggers == 0;
        facts.only_one_fails |= is_alone && facts.event.is_some() && facts.hop.ready == Some(false);
    }

    /// The metrics of the autoscaler `scaler`, and its workload `named`.
    async fn follow(
        &self,
        scaler: &Value,
        named: &Reference,
        hidden: &Hidden,
        facts: &mut ScalingFacts,
        notes: &mut Notes,
    ) {
        self.read_metrics(scaler, hidden, facts, notes).await;
        facts.target = Some(self.target(named, notes).await);
    }

    async fn read_metrics(
        &self,
        scaler: &Value,
        hidden: &Hidden,
        facts: &mut ScalingFacts,
        notes: &mut Notes,
    ) {
        facts.autoscaler = autoscaler::facts(scaler, self.namespace, facts.keda.as_ref(), hidden);
        let failing = facts
            .autoscaler
            .as_ref()
            .and_then(|scaler| scaler.condition("ScalingActive"))
            .filter(|condition| condition.status == Some(false) && condition.missing.is_none())
            .and_then(|condition| api_of(&condition.said.reason));
        if let Some(name) = failing {
            facts.api = self.api(name, notes).await;
        }
    }

    /// The APIService that serves the metrics of one sort.
    async fn api(&self, name: &str, notes: &mut Notes) -> Option<ApiFacts> {
        let id = kd_api::deletion::api_services();
        let services = spec(
            Kind::Resource(id),
            "apiregistration.k8s.io",
            "apiservices",
            false,
        );
        let step = self.reader.object(&services, None, name).await;
        let found = notes.take(step, None)?;
        Some(ApiFacts {
            name: name.to_string(),
            exists: found.is_some(),
            said: found
                .as_ref()
                .and_then(|api| condition(api, "Available"))
                .filter(|available| status_of(available) != Some(true))
                .map(|available| Hidden::default().said(available)),
        })
    }

    async fn target(&self, named: &Reference, notes: &mut Notes) -> TargetFacts {
        let mut hop = TargetHop {
            key: None,
            kind_name: named.kind.clone(),
            name: named.name.clone(),
            read: ChainRead::Listed,
            exists: false,
            wanted: 0,
            created: 0,
            ready: 0,
            paused: false,
        };
        let Some(workload) = self.workload(named) else {
            hop.read = ChainRead::Unavailable {
                resource: named.kind.clone(),
            };
            return TargetFacts::without_pods(hop);
        };
        hop.key = Some(ObjectKey::namespaced(
            workload.kind,
            self.namespace,
            &named.name,
        ));
        let step = self
            .reader
            .object(&workload, Some(self.namespace), &named.name)
            .await;
        if let Err(read) = &step {
            hop.read = read.clone();
        }
        match notes.take(step, Some(self.namespace)).flatten() {
            Some(object) => self.target_facts(&workload, named, &object, notes).await,
            None => TargetFacts::without_pods(hop),
        }
    }

    /// What the workload `object` says of its Pods, and why the cluster refuses some.
    async fn target_facts(
        &self,
        workload: &ResourceSpec,
        named: &Reference,
        object: &Value,
        notes: &mut Notes,
    ) -> TargetFacts {
        let hop = TargetHop {
            key: Some(ObjectKey::namespaced(
                workload.kind,
                self.namespace,
                &named.name,
            )),
            kind_name: named.kind.clone(),
            name: named.name.clone(),
            read: ChainRead::Listed,
            exists: true,
            wanted: number(object, "/spec/replicas").unwrap_or(1),
            created: number(object, "/status/replicas").unwrap_or(0),
            ready: number(object, "/status/readyReplicas").unwrap_or(0),
            paused: object.pointer("/spec/paused").and_then(Value::as_bool) == Some(true),
        };
        let is_ordered = named.kind == "StatefulSet"
            && text(object, "/spec/podManagementPolicy").as_deref() != Some("Parallel");
        let never_started =
            hop.paused && hop.wanted > 0 && hop.created == 0 && had_no_version(&named.kind, object);
        let mut refusal = None;
        let failures = notes.failures();
        if hop.wanted > hop.created && !never_started {
            refusal = refused_pod(object);
            let uid = text(object, "/metadata/uid").unwrap_or_default();
            if refusal.is_none() && !uid.is_empty() {
                refusal = match named.kind.as_str() {
                    // A StatefulSet has no condition for it: an Event alone says it.
                    "StatefulSet" => self.refused_by_event(&uid, notes).await,
                    // A paused Deployment does not copy the condition of its ReplicaSet.
                    "Rollout" => self.refused_replica_set(&uid, notes).await,
                    "Deployment" if hop.paused => self.refused_replica_set(&uid, notes).await,
                    _ => None,
                };
            }
        }
        TargetFacts {
            hop,
            refusal,
            unsaid: notes.failures() > failures,
            ordered: is_ordered,
            never_started,
        }
    }

    async fn refused_by_event(&self, uid: &str, notes: &mut Notes) -> Option<(Refusal, Said)> {
        let events = self.events(uid).await;
        let events = notes.newest(events, self.namespace);
        let newest = events
            .iter()
            .filter(|event| {
                let reason = event.get("reason").and_then(Value::as_str);
                matches!(reason, Some("FailedCreate" | "SuccessfulCreate"))
            })
            .max_by_key(|event| time_of(event, &EVENT_TIMES))?;
        if text(newest, "/reason").as_deref() != Some("FailedCreate") {
            return None;
        }
        let message = newest.get("message").and_then(Value::as_str)?;
        Some((
            says::refusal(message),
            Hidden::default().said_by_event(newest),
        ))
    }

    async fn refused_replica_set(&self, uid: &str, notes: &mut Notes) -> Option<(Refusal, Said)> {
        let id = ResourceId::of("apps", "replicasets");
        let sets = spec(Kind::Resource(id), "apps", "replicasets", true);
        let step = self.list(&sets, Some(self.namespace), REPLICA_SETS).await;
        let sets = notes.take(step, Some(self.namespace))?;
        let refused = sets
            .items
            .iter()
            .filter(|set| {
                set.pointer("/metadata/ownerReferences")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|owner| owner.get("uid").and_then(Value::as_str) == Some(uid))
            })
            .find_map(refused_pod);
        if refused.is_none() {
            notes.cut(sets.cut);
        }
        refused
    }
}

impl TargetFacts {
    fn without_pods(hop: TargetHop) -> TargetFacts {
        TargetFacts {
            hop,
            refusal: None,
            unsaid: false,
            ordered: false,
            never_started: false,
        }
    }
}

/// Whether `object`, a workload of kind `kind`, never started a version. The first ReplicaSet of
/// a Deployment is numbered in its annotation, and none is made while it is paused. The one of a
/// Rollout may be made and numbered without a Pod: its status names a version that started.
fn had_no_version(kind: &str, object: &Value) -> bool {
    match kind {
        "Deployment" => annotation(object, crate::rollout::REVISION).is_none(),
        "Rollout" => text(object, "/status/stableRS").is_none_or(|hash| hash.is_empty()),
        _ => false,
    }
}

/// Why the cluster refuses to create a Pod of `object`, a workload or a ReplicaSet.
fn refused_pod(object: &Value) -> Option<(Refusal, Said)> {
    let failure = condition(object, "ReplicaFailure")
        .filter(|condition| status_of(condition) == Some(true))?;
    // `FailedDelete` is about a Pod that is too many.
    if text(failure, "/reason").as_deref() == Some("FailedDelete") {
        return None;
    }
    let message = failure.get("message").and_then(Value::as_str)?;
    Some((says::refusal(message), Hidden::default().said(failure)))
}

fn same_workload(one: &Reference, other: &Reference) -> bool {
    one.kind == other.kind && one.name == other.name && one.group == other.group
}

/// The other autoscalers of `listed` that name the workload `named`.
fn others(listed: &[Value], own: &Value, named: &Reference) -> Vec<String> {
    listed
        .iter()
        .filter(|scaler| scaler.pointer("/metadata/uid") != own.pointer("/metadata/uid"))
        .filter(|scaler| same_workload(&autoscaler::target_of(scaler), named))
        .filter_map(|scaler| text(scaler, "/metadata/name"))
        .collect()
}

/// The plural, the group and the name of the kind of a workload that can be scaled.
fn workload_of(kind: Kind) -> Option<(&'static str, &'static str, &'static str)> {
    [
        ("deployments", "apps", "Deployment"),
        ("statefulsets", "apps", "StatefulSet"),
        ("replicasets", "apps", "ReplicaSet"),
        ("rollouts", "argoproj.io", "Rollout"),
    ]
    .into_iter()
    .find(|(plural, group, _)| kind == Kind::Resource(ResourceId::of(group, plural)))
}

/// The APIService behind the metrics whose reading failed for `reason`.
fn api_of(reason: &str) -> Option<&'static str> {
    match reason {
        "FailedGetResourceMetric" | "FailedGetContainerResourceMetric" => {
            Some("v1beta1.metrics.k8s.io")
        }
        "FailedGetPodsMetric" | "FailedGetObjectMetric" => Some("v1beta1.custom.metrics.k8s.io"),
        "FailedGetExternalMetric" => Some("v1beta1.external.metrics.k8s.io"),
        _ => None,
    }
}
