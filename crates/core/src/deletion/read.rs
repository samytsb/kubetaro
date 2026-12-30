//! What the cluster says of an object that is being deleted, one short read after another.
//! See the rules of [`super`].

use std::time::Duration;

use futures_util::future::join_all;
use http::StatusCode;
use kd_api::codes::Code;
use kd_api::deletion::{
    ApiServiceHop, LeftHop, LeftIn, LeftKind, LeftObject, MAX_API_SERVICES, MAX_FINALIZERS,
    MAX_LEFT, MAX_LEFT_KINDS, NodeHop, Said, api_services, nodes,
};
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindList, ResourceId, ResourceKind};
use kd_api::text::display_safe;
use kd_api::{Kind, ObjectKey, UnixMillis};
use kube_core::Request;
use kube_core::params::ListParams;
use serde::Deserialize;
use serde_json::Value;

use super::says::{api_service_name, failing_groups, only_waits, remaining};
use crate::decode_meta::METADATA_MEDIA_TYPE;
use crate::issues::issue_message;
use crate::live::{ApiTransport, HasCode, ResourceSpec, code_for_status};
use crate::model::text::clean_message;
use crate::model::time::parse_rfc3339_millis;
use crate::reach::{Refusals, Step, count, forbidden, resource_name, text};
use crate::watch::{GetOutcome, get_metadata, get_object, media};

/// The objects asked for of each kind that remains: one page.
pub const LEFT_LIMIT: u32 = 50;

/// The objects of a namespace looked at to find those an object owns.
const OWNED_LIMIT: u32 = 500;

/// The most bytes of one object read.
const MAX_OBJECT_BYTES: usize = 3 * 1024 * 1024;

/// The most bytes of one list read.
const MAX_LIST_BYTES: usize = 8 * 1024 * 1024;

/// One list has this deadline (a GET has its own).
const LIST_DEADLINE: Duration = Duration::from_secs(30);

/// The group and the plural of a kind.
type Resource = (&'static str, &'static str);

/// What each kind owns, when the app knows it: the group and the plural of the owner, then
/// the group and the plural of what it creates. The Pods are not here: the app watches them.
const OWNS: [(Resource, Resource); 4] = [
    (("apps", "deployments"), ("apps", "replicasets")),
    (("batch", "cronjobs"), ("batch", "jobs")),
    (("argoproj.io", "rollouts"), ("apps", "replicasets")),
    (
        ("cert-manager.io", "certificates"),
        ("cert-manager.io", "certificaterequests"),
    ),
];

/// The kinds that own Pods.
const OWNS_PODS: [Resource; 4] = [
    ("apps", "replicasets"),
    ("apps", "statefulsets"),
    ("apps", "daemonsets"),
    ("batch", "jobs"),
];

/// What the cluster said of the object and of what keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct DeletionFacts {
    pub(super) object: ObjectKey,
    pub(super) kind_name: String,
    pub(super) group: String,
    /// `plural.group`.
    pub(super) resource: String,
    pub(super) uid: String,
    pub(super) requested_at: UnixMillis,
    pub(super) due_at: UnixMillis,
    pub(super) grace_seconds: u32,
    /// Those of the metadata, in their order.
    pub(super) finalizers: Vec<String>,
    /// The Namespace still has its own finalizer, `kubernetes`, in its spec.
    pub(super) keeps_content: bool,
    pub(super) behind: Behind,
    /// What the object owns, when it is deleted in the foreground and the app could look.
    pub(super) owned: Owned,
    /// A condition of the object that is `False`, with a message.
    pub(super) said: Option<Said>,
    /// The steps that could not be read.
    pub(super) unread: Vec<ChainRead>,
    /// What was refused, for the next read.
    pub refused: Refusals,
}

impl DeletionFacts {
    /// The uid of the object that was read: another one may take its name.
    pub fn uid(&self) -> &str {
        &self.uid
    }
}

/// What stands behind the object, by kind.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Behind {
    /// Nothing more was asked.
    Nothing,
    /// A Namespace.
    Namespace {
        /// The groups of the API that do not answer.
        services: Vec<ApiServiceHop>,
        /// What it still holds.
        left: Option<LeftHop>,
        /// The cluster says that deleting what it holds failed.
        failed: Option<Said>,
    },
    /// A CustomResourceDefinition.
    Definition {
        /// The objects of its kind.
        left: Option<LeftHop>,
        /// The cluster says that deleting them failed.
        failed: Option<Said>,
    },
    /// A Pod.
    Pod {
        /// Its Node, when it has one; the read when it failed.
        node: Option<Step<NodeHop>>,
        /// The containers its Node has not said stopped.
        running: Vec<String>,
        /// It ended (`Succeeded`, `Failed`).
        ended: bool,
    },
    /// A PersistentVolume.
    Volume {
        /// `status.phase` is `Bound`.
        bound: bool,
        /// `spec.claimRef`.
        claim: Option<ObjectKey>,
        /// `status.phase` is `Failed`: its disk could not be deleted.
        failed: Option<Said>,
    },
    /// An Argo CD Application whose resources could not be deleted (`DeletionError`).
    Application {
        /// What it says.
        failed: Option<Said>,
    },
}

/// What an object deleted in the foreground owns.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Owned {
    /// Nothing says it, or it is not deleted in the foreground.
    Unknown,
    /// Pods: those the engine holds say it.
    Pods,
    /// Objects of another kind, just read.
    Left(LeftHop),
}

/// How a read ended.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadOutcome {
    /// It was read; a step inside can have failed.
    Read(Box<DeletionFacts>),
    /// The object is gone, or another one of the same name, that nobody deletes, took its
    /// place.
    Gone,
    /// The object cannot be read.
    Unread(ChainRead),
}

/// Reads what keeps `object`, of the kind `kind`, among the `kinds` the cluster serves. What
/// `refused` holds is not asked again.
pub async fn read(
    transport: &dyn ApiTransport,
    object: &ObjectKey,
    kind: &ResourceKind,
    kinds: &KindList,
    refused: &Refusals,
) -> ReadOutcome {
    let reader = Reader {
        transport,
        kinds,
        refused,
    };
    let found = match reader.object(object, kind).await {
        Ok(Some(found)) => found,
        Ok(None) => return ReadOutcome::Gone,
        Err(read) => return ReadOutcome::Unread(read),
    };
    let Some(mut facts) = facts_of(object, kind, &found, refused) else {
        return ReadOutcome::Gone;
    };
    let mut notes = Notes::default();
    facts.behind = reader.behind(&facts, kind, &found, &mut notes).await;
    facts.owned = reader.owned(&facts, kind, &mut notes).await;
    if matches!(facts.behind, Behind::Nothing) {
        facts.said = failing_condition(&found);
    }
    for (read, namespace) in notes.0 {
        facts.refused.note_read(&read, namespace.as_deref());
        if !facts.unread.contains(&read) {
            facts.unread.push(read);
        }
    }
    ReadOutcome::Read(Box::new(facts))
}

/// The steps that failed, each with its namespace.
#[derive(Default)]
struct Notes(Vec<(ChainRead, Option<String>)>);

impl Notes {
    /// What `step` read; notes why when it did not.
    fn take<T>(&mut self, step: Step<T>, namespace: Option<&str>) -> Option<T> {
        match step {
            Ok(found) => Some(found),
            Err(read) => {
                self.0.push((read, namespace.map(str::to_string)));
                None
            }
        }
    }
}

/// The metadata of the object `found`; `None` when nobody deletes it.
fn facts_of(
    object: &ObjectKey,
    kind: &ResourceKind,
    found: &Value,
    refused: &Refusals,
) -> Option<DeletionFacts> {
    let due_at = time(found.pointer("/metadata/deletionTimestamp"))?;
    let grace_seconds = found
        .pointer("/metadata/deletionGracePeriodSeconds")
        .and_then(Value::as_u64)
        .and_then(|seconds| u32::try_from(seconds).ok())
        .unwrap_or(0);
    let finalizers = names(found, "/metadata/finalizers").collect();
    Some(DeletionFacts {
        object: object.clone(),
        kind_name: kind.name.clone(),
        group: kind.group.clone(),
        resource: resource_name(&spec_of(kind)),
        uid: text(found, "/metadata/uid").unwrap_or_default(),
        requested_at: due_at.saturating_sub(i64::from(grace_seconds) * 1_000),
        due_at,
        grace_seconds,
        finalizers,
        keeps_content: is(kind, "", "namespaces")
            && names(found, "/spec/finalizers").any(|name| name == "kubernetes"),
        behind: Behind::Nothing,
        owned: Owned::Unknown,
        said: None,
        unread: Vec::new(),
        refused: refused.clone(),
    })
}

fn is(kind: &ResourceKind, group: &str, plural: &str) -> bool {
    kind.group == group && kind.plural == plural
}

fn time(value: Option<&Value>) -> Option<UnixMillis> {
    parse_rfc3339_millis(value?.as_str()?).ok()
}

/// The texts of the array at `pointer`, safe to show.
fn names<'v>(object: &'v Value, pointer: &str) -> impl Iterator<Item = String> + 'v {
    object
        .pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| display_safe(name).into_owned())
}

fn conditions(object: &Value) -> impl Iterator<Item = &Value> {
    object
        .pointer("/status/conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The condition of the type `name`, whatever its status.
fn condition<'v>(object: &'v Value, name: &str) -> Option<&'v Value> {
    conditions(object).find(|condition| condition.get("type").and_then(Value::as_str) == Some(name))
}

/// The message of the condition of the type `name` when its status is `True`, uncut.
fn message_when_true<'v>(object: &'v Value, name: &str) -> Option<&'v str> {
    condition(object, name)
        .filter(|condition| condition.get("status").and_then(Value::as_str) == Some("True"))
        .and_then(|condition| condition.get("message"))
        .and_then(Value::as_str)
}

/// A message of a controller, as an issue carries it; empty without one.
fn message(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .and_then(|text| issue_message(&clean_message(text)))
        .unwrap_or_default()
}

/// What a condition says.
fn said(condition: &Value) -> Said {
    Said {
        source: text(condition, "/type").unwrap_or_default(),
        reason: text(condition, "/reason").unwrap_or_default(),
        message: message(condition.get("message")),
        at: time(condition.get("lastTransitionTime")),
    }
}

/// The condition of `object` that is `False` with a message, the newest one: what its
/// controller says is wrong with it.
fn failing_condition(object: &Value) -> Option<Said> {
    conditions(object)
        .filter(|condition| condition.get("status").and_then(Value::as_str) == Some("False"))
        .map(said)
        .filter(|said| !said.message.is_empty())
        .max_by_key(|said| said.at)
}

fn spec_of(kind: &ResourceKind) -> ResourceSpec {
    ResourceSpec {
        kind: kind.kind,
        group: kind.group.clone(),
        version: kind.version.clone(),
        plural: kind.plural.clone(),
        namespaced: kind.namespaced,
        // Of a ConfigMap too, only the metadata: it can hold anything.
        metadata_only: matches!(kind.kind, Kind::Secret | Kind::ConfigMap) || kind.is_secret(),
    }
}

struct Reader<'a> {
    transport: &'a dyn ApiTransport,
    kinds: &'a KindList,
    refused: &'a Refusals,
}

impl Reader<'_> {
    /// GETs one object: `None` when it does not exist.
    async fn get(
        &self,
        spec: &ResourceSpec,
        namespace: Option<&str>,
        name: &str,
    ) -> Step<Option<Value>> {
        let resource = resource_name(spec);
        if let Some(read) = self.refused.known("get", &resource, namespace) {
            return Err(read);
        }
        let outcome = if spec.metadata_only {
            get_metadata(self.transport, spec, namespace, name).await
        } else {
            get_object(self.transport, spec, namespace, name, MAX_OBJECT_BYTES).await
        };
        match outcome {
            GetOutcome::Found(raw) => {
                serde_json::from_str(raw.json())
                    .map(Some)
                    .map_err(|_| ChainRead::Failed {
                        code: Code::ReadFailed,
                    })
            }
            GetOutcome::Absent => Ok(None),
            GetOutcome::Forbidden => Err(forbidden("get", &resource)),
            GetOutcome::Failed(failure) => Err(ChainRead::Failed { code: failure.code }),
        }
    }

    async fn object(&self, object: &ObjectKey, kind: &ResourceKind) -> Step<Option<Value>> {
        self.get(&spec_of(kind), object.namespace.as_deref(), &object.name)
            .await
    }

    async fn behind(
        &self,
        facts: &DeletionFacts,
        kind: &ResourceKind,
        found: &Value,
        notes: &mut Notes,
    ) -> Behind {
        if is(kind, "", "namespaces") {
            return self.namespace(&facts.object.name, found, notes).await;
        }
        if is(kind, "apiextensions.k8s.io", "customresourcedefinitions") {
            return self.definition(found, notes).await;
        }
        if is(kind, "", "pods") {
            return self.pod(found, notes).await;
        }
        if is(kind, "", "persistentvolumes") {
            return volume(found);
        }
        if is(kind, "argoproj.io", "applications") {
            let failed = condition(found, "DeletionError").map(said);
            return Behind::Application { failed };
        }
        Behind::Nothing
    }

    async fn namespace(&self, name: &str, found: &Value, notes: &mut Notes) -> Behind {
        let groups = message_when_true(found, "NamespaceDeletionDiscoveryFailure")
            .map(failing_groups)
            .unwrap_or_default();
        let mut services = Vec::new();
        for group_version in groups.into_iter().take(MAX_API_SERVICES) {
            services.extend(self.api_service(group_version, notes).await);
        }
        let failed = condition(found, "NamespaceDeletionContentFailure")
            .filter(|_| {
                message_when_true(found, "NamespaceDeletionContentFailure")
                    .is_some_and(|message| !only_waits(message))
            })
            .map(said);
        let remains = message_when_true(found, "NamespaceContentRemaining")
            .map(remaining)
            .unwrap_or_default();
        let left = if remains.is_empty() {
            None
        } else {
            Some(self.content(name, remains, notes).await)
        };
        Behind::Namespace {
            services,
            left,
            failed,
        }
    }

    /// The APIService of a group that does not answer.
    async fn api_service(&self, group_version: String, notes: &mut Notes) -> Option<ApiServiceHop> {
        let name = api_service_name(&group_version)?;
        let id = api_services();
        let spec = ResourceSpec {
            kind: Kind::Resource(id),
            group: "apiregistration.k8s.io".to_string(),
            version: "v1".to_string(),
            plural: "apiservices".to_string(),
            namespaced: false,
            metadata_only: false,
        };
        let step = self.get(&spec, None, &name).await;
        let mut hop = ApiServiceHop {
            key: ObjectKey::cluster(Kind::Resource(id), &name),
            group_version: display_safe(&group_version).into_owned(),
            read: ChainRead::Listed,
            exists: false,
            said: None,
            service: None,
        };
        if let Err(read) = &step {
            hop.read = read.clone();
        }
        if let Some(Some(found)) = notes.take(step, None) {
            hop.exists = true;
            hop.said = condition(&found, "Available")
                .filter(|condition| condition.get("status").and_then(Value::as_str) != Some("True"))
                .map(said);
            let part = |name: &str| text(&found, &format!("/spec/service/{name}"));
            hop.service = part("namespace")
                .zip(part("name"))
                .map(|(namespace, name)| {
                    let services = Kind::Resource(ResourceId::of("", "services"));
                    ObjectKey::namespaced(services, &namespace, &name)
                });
        }
        Some(hop)
    }

    /// The objects the Namespace `namespace` still holds: how many of each kind, as its
    /// condition says, and the names of those of the first kinds.
    async fn content(
        &self,
        namespace: &str,
        remains: Vec<(String, u32)>,
        notes: &mut Notes,
    ) -> LeftHop {
        let kind_of = |resource: &str| {
            let (plural, group) = resource.split_once('.').unwrap_or((resource, ""));
            self.kinds.kinds.iter().find(|kind| is(kind, group, plural))
        };
        let listed: Vec<&ResourceKind> = remains
            .iter()
            .filter_map(|(resource, _)| kind_of(resource))
            .filter(|kind| kind.namespaced && kind.can_list)
            .take(MAX_LEFT_KINDS)
            .collect();
        let steps = join_all(
            listed
                .iter()
                .map(|kind| self.list(kind, Some(namespace), LEFT_LIMIT)),
        )
        .await;
        let mut objects = Vec::new();
        for (kind, step) in listed.iter().zip(steps) {
            if let Some(page) = notes.take(step, Some(namespace)) {
                objects.extend(page.items.into_iter().map(|item| item.left(kind)));
            }
        }
        let total = remains
            .iter()
            .fold(0u32, |sum, (_, count)| sum.saturating_add(*count));
        LeftHop {
            inside: LeftIn::Namespace,
            kinds: remains
                .into_iter()
                .map(|(resource, count)| LeftKind {
                    kind_name: kind_of(&resource).map(|kind| kind.name.clone()),
                    resource,
                    count: Some(count),
                })
                .collect(),
            objects: sorted(objects),
            total: Some(total),
        }
    }

    /// The objects of the kind a CustomResourceDefinition defines.
    async fn definition(&self, found: &Value, notes: &mut Notes) -> Behind {
        let failed = condition(found, "Terminating")
            .filter(|condition| {
                condition.get("reason").and_then(Value::as_str) == Some("InstanceDeletionFailed")
            })
            .map(said);
        let Some(kind) = defined_kind(found) else {
            return Behind::Definition { left: None, failed };
        };
        let step = self.list(&kind, None, LEFT_LIMIT).await;
        let left = notes
            .take(step, None)
            .filter(|page| !page.items.is_empty())
            .map(|page| page.hop(LeftIn::Definition, &kind));
        Behind::Definition { left, failed }
    }

    async fn pod(&self, found: &Value, notes: &mut Notes) -> Behind {
        let ended = matches!(
            found.pointer("/status/phase").and_then(Value::as_str),
            Some("Succeeded" | "Failed")
        );
        let running = found
            .pointer("/status/containerStatuses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|status| status.pointer("/state/running").is_some())
            .filter_map(|status| text(status, "/name"))
            .collect();
        let node = match text(found, "/spec/nodeName") {
            Some(name) => {
                let step = self.node(&name).await;
                if let Err(read) = &step {
                    notes.0.push((read.clone(), None));
                }
                Some(step)
            }
            None => None,
        };
        Behind::Pod {
            node,
            running,
            ended,
        }
    }

    async fn node(&self, name: &str) -> Step<NodeHop> {
        let id = nodes();
        let spec = ResourceSpec {
            kind: Kind::Resource(id),
            group: String::new(),
            version: "v1".to_string(),
            plural: "nodes".to_string(),
            namespaced: false,
            metadata_only: false,
        };
        let found = self.get(&spec, None, name).await?;
        Ok(NodeHop {
            key: ObjectKey::cluster(Kind::Resource(id), name),
            exists: found.is_some(),
            said: found
                .as_ref()
                .and_then(|node| condition(node, "Ready"))
                .filter(|ready| ready.get("status").and_then(Value::as_str) != Some("True"))
                .map(said),
        })
    }

    /// What an object deleted in the foreground owns.
    async fn owned(&self, facts: &DeletionFacts, kind: &ResourceKind, notes: &mut Notes) -> Owned {
        if !facts
            .finalizers
            .iter()
            .any(|name| name == "foregroundDeletion")
        {
            return Owned::Unknown;
        }
        if OWNS_PODS
            .iter()
            .any(|(group, plural)| is(kind, group, plural))
        {
            return Owned::Pods;
        }
        let owned = OWNS
            .iter()
            .find(|((group, plural), _)| is(kind, group, plural))
            .and_then(|(_, (group, plural))| {
                self.kinds.kinds.iter().find(|kind| is(kind, group, plural))
            });
        let Some(owned) = owned else {
            return Owned::Unknown;
        };
        let namespace = facts.object.namespace.as_deref();
        let step = self.list(owned, namespace, OWNED_LIMIT).await;
        let Some(mut page) = notes.take(step, namespace) else {
            return Owned::Unknown;
        };
        // Only those that block their owner are waited for.
        page.items.retain(|item| {
            item.metadata
                .owner_references
                .iter()
                .flatten()
                .any(|owner| owner.uid == facts.uid && owner.block_owner_deletion)
        });
        // Past the page, nothing says which ones are its own.
        page.remaining = page.remaining.filter(|more| *more == 0);
        Owned::Left(page.hop(LeftIn::Owner, owned))
    }

    /// One page of the metadata of the objects of `kind`.
    async fn list(&self, kind: &ResourceKind, namespace: Option<&str>, limit: u32) -> Step<Page> {
        let spec = spec_of(kind);
        let resource = resource_name(&spec);
        if let Some(read) = self.refused.known("list", &resource, namespace) {
            return Err(read);
        }
        let failed = |code: Code| ChainRead::Failed { code };
        let params = ListParams::default().limit(limit);
        let mut request = spec
            .collection_path(namespace)
            .ok()
            .and_then(|collection| Request::new(collection).list_metadata(&params).ok())
            .ok_or_else(|| failed(Code::ReadFailed))?;
        let headers = request.headers_mut();
        headers.insert(
            http::header::ACCEPT,
            http::HeaderValue::from_static(METADATA_MEDIA_TYPE),
        );
        headers.remove(http::header::CONTENT_TYPE);
        let exchange = async {
            let response = self
                .transport
                .send(request)
                .await
                .map_err(|error| failed(error.code()))?;
            let status = response.status();
            if status == StatusCode::FORBIDDEN {
                return Err(forbidden("list", &resource));
            }
            if status == StatusCode::NOT_FOUND {
                return Err(ChainRead::Unavailable {
                    resource: resource.clone(),
                });
            }
            if !status.is_success() {
                return Err(failed(code_for_status(status).unwrap_or(Code::ReadFailed)));
            }
            let content_type = response
                .headers()
                .get(http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            // Never the whole objects: a Secret is one of the kinds a Namespace holds.
            if !media::metadata_media_type_ok(content_type) {
                return Err(failed(Code::WatchMetadataUnsupported));
            }
            response
                .into_body()
                .collect_limited(MAX_LIST_BYTES)
                .await
                .map_err(|error| failed(error.code()))
        };
        let body = tokio::time::timeout(LIST_DEADLINE, exchange)
            .await
            .unwrap_or(Err(failed(Code::WatchUnreachable)))?;
        let list: WireList = serde_json::from_slice(&body).map_err(|_| failed(Code::ReadFailed))?;
        if !media::is_metadata_list_kind(list.kind.as_deref()) {
            return Err(failed(Code::WatchMetadataUnsupported));
        }
        let more = list
            .metadata
            .continue_token
            .is_some_and(|token| !token.is_empty());
        Ok(Page {
            items: list.items.unwrap_or_default(),
            remaining: if more {
                list.metadata
                    .remaining_item_count
                    .and_then(|count| u32::try_from(count).ok())
            } else {
                Some(0)
            },
        })
    }
}

/// The kind the CustomResourceDefinition `found` defines, in the version it is stored in.
fn defined_kind(found: &Value) -> Option<ResourceKind> {
    let group = text(found, "/spec/group")?;
    let plural = text(found, "/spec/names/plural")?;
    let versions = found.pointer("/spec/versions")?.as_array()?;
    let is_true =
        |version: &Value, name: &str| version.get(name).and_then(Value::as_bool) == Some(true);
    let version = versions
        .iter()
        .find(|version| is_true(version, "storage") && is_true(version, "served"))
        .or_else(|| versions.iter().find(|version| is_true(version, "served")))?;
    let id = ResourceId::of(&group, &plural);
    Some(ResourceKind {
        id,
        kind: crate::kinds::engine_kind(&group, &plural),
        name: text(found, "/spec/names/kind")?,
        version: text(version, "/name")?,
        namespaced: found.pointer("/spec/scope").and_then(Value::as_str) == Some("Namespaced"),
        can_list: true,
        can_watch: true,
        category: kd_api::resources::KindCategory::Custom,
        dedicated_page: false,
        group,
        plural,
    })
}

fn volume(found: &Value) -> Behind {
    let phase = found.pointer("/status/phase").and_then(Value::as_str);
    let part = |name: &str| text(found, &format!("/spec/claimRef/{name}"));
    let claim = part("namespace")
        .zip(part("name"))
        .map(|(namespace, name)| {
            let claims = Kind::Resource(ResourceId::of("", "persistentvolumeclaims"));
            ObjectKey::namespaced(claims, &namespace, &name)
        });
    Behind::Volume {
        bound: phase == Some("Bound"),
        claim,
        failed: (phase == Some("Failed")).then(|| Said {
            source: "Failed".to_string(),
            reason: text(found, "/status/reason").unwrap_or_default(),
            message: message(found.pointer("/status/message")),
            at: time(found.pointer("/status/lastPhaseTransitionTime")),
        }),
    }
}

/// Those a finalizer keeps first, then those whose time passed, then the names.
pub(super) fn sorted(mut objects: Vec<LeftObject>) -> Vec<LeftObject> {
    objects.sort_by(|a, b| {
        let rank = |object: &LeftObject| (object.finalizers.is_empty(), object.due_at.is_none());
        (rank(a), a.due_at, &a.kind_name, &a.key).cmp(&(rank(b), b.due_at, &b.kind_name, &b.key))
    });
    objects.truncate(MAX_LEFT);
    objects
}

/// One page of metadata.
struct Page {
    items: Vec<WireObject>,
    /// How many more the cluster holds; `None`: it did not say.
    remaining: Option<u32>,
}

impl Page {
    /// The objects of `kind` it holds.
    fn hop(self, inside: LeftIn, kind: &ResourceKind) -> LeftHop {
        let total = self
            .remaining
            .map(|more| more.saturating_add(count(self.items.len())));
        LeftHop {
            inside,
            kinds: vec![LeftKind {
                resource: resource_name(&spec_of(kind)),
                kind_name: Some(kind.name.clone()),
                count: total,
            }],
            objects: sorted(self.items.into_iter().map(|item| item.left(kind)).collect()),
            total,
        }
    }
}

// ------------------------------------------------------------------ the wire

#[derive(Deserialize)]
struct WireList {
    kind: Option<String>,
    #[serde(default)]
    metadata: WireListMeta,
    items: Option<Vec<WireObject>>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireListMeta {
    #[serde(rename = "continue")]
    continue_token: Option<String>,
    remaining_item_count: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireObject {
    metadata: WireMeta,
}

/// The metadata of an object: nothing else of it is read.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireMeta {
    name: String,
    namespace: Option<String>,
    deletion_timestamp: Option<String>,
    finalizers: Option<Vec<String>>,
    owner_references: Option<Vec<WireOwner>>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireOwner {
    uid: String,
    block_owner_deletion: bool,
}

impl WireObject {
    fn left(self, kind: &ResourceKind) -> LeftObject {
        let safe = |text: String| display_safe(&text).into_owned();
        LeftObject {
            key: ObjectKey {
                kind: kind.kind,
                namespace: self.metadata.namespace,
                name: self.metadata.name,
            },
            kind_name: kind.name.clone(),
            due_at: self
                .metadata
                .deletion_timestamp
                .and_then(|at| parse_rfc3339_millis(&at).ok()),
            finalizers: self
                .metadata
                .finalizers
                .unwrap_or_default()
                .into_iter()
                .take(MAX_FINALIZERS)
                .map(safe)
                .collect(),
        }
    }
}
