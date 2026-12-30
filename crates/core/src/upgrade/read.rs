//! The reads of the page: when it opens, when the user asks again, and never by themselves.
//!
//! - **Bounded**: [`MAX_PAGES`] pages of [`PAGE_OBJECTS`] objects and [`MAX_PAGE_BYTES`] for a
//!   list, within [`LIST_DEADLINE`]. Past that the list is not whole: its check is not made,
//!   and the page says so.
//! - **One refusal is one check less.** The others go on.
//! - **No Secret is read here**: the releases of Helm come from the labels of their Secrets,
//!   and what an object was written with from its `managedFields`, both in metadata form.
//! - **A version that leaves is never asked for** when another one of the same kind is served:
//!   the API server would count the app among its callers.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use bytes::Bytes;
use futures_util::future::{join, join_all};
use http::{HeaderValue, StatusCode, header};
use kd_api::ObjectKey;
use kd_api::upgrade::{Finding, FindingWhat, Findings, GapWhy, Minor, UpgradeRead, WebhooksCheck};
use serde::Deserialize;

use super::drain::{DrainFacts, check, workload_key};
use super::table::{Removal, leaving};
use super::wire::{
    BudgetWire, Head, NodeFact, NodeWire, Page, PodWire, ReleaseFact, SliceWire, VolumeWire,
    WebhookFact, WebhooksWire, WorkloadWire, clean,
};
use super::{Missing, Reading, findings, last_target, objects};
use crate::decode_meta::METADATA_MEDIA_TYPE;
use crate::discovery::{DISCOVERY_ACCEPT, parse_aggregated};
use crate::identity::server_version;
use crate::kinds::engine_kind;
use crate::live::{ApiTransport, TransportError};
use crate::overview::probe::percent_encode;
use crate::resources::TABLE_MEDIA_TYPE;
use crate::watch::media::{full_media_type_ok, is_metadata_list_kind, metadata_media_type_ok};

/// The objects of one page.
pub const PAGE_OBJECTS: usize = 500;

/// The most pages read of a list: 20 000 objects.
pub const MAX_PAGES: usize = 40;

/// The most bytes of one page.
const MAX_PAGE_BYTES: usize = 64 * 1024 * 1024;

/// The longest wait for a whole list.
pub const LIST_DEADLINE: Duration = Duration::from_secs(60);

/// The most Services of webhooks looked at.
pub const MAX_WEBHOOK_SERVICES: usize = 50;

/// The managers of Kubernetes itself: they go to the target with the cluster.
const OWN_MANAGERS: [&str; 6] = [
    "api-priority-and-fairness",
    "kube-apiserver",
    "kube-controller-manager",
    "kube-scheduler",
    "kubelet",
    "cloud-controller-manager",
];

/// The kinds nobody can list: the API server answers them and forgets them.
const REVIEWS: &str = "reviews";

/// Reads what the page shows, but for the calls ([`super::read_calls`]) and the manifests of
/// Helm.
pub async fn read(transport: &dyn ApiTransport) -> Reading {
    let mut missing = Vec::new();
    let version = server_version(transport).await.ok().and_then(|version| {
        Some((
            Minor::parse(&version.git_version)?,
            clean(&version.git_version),
        ))
    });
    let (nodes, served, drain, webhooks, releases) = tokio::join!(
        list::<NodeWire, _, _>(transport, "/api/v1/nodes", |node| Some(NodeFact::from(
            node
        ))),
        served(transport),
        drain(transport),
        webhooks(transport),
        releases(transport),
    );
    let mut note = |read: UpgradeRead, why: GapWhy| missing.push(Missing::of(read, why));
    if version.is_none() {
        note(UpgradeRead::Version, GapWhy::Failed);
    }
    let nodes = nodes.map_err(|why| note(UpgradeRead::Nodes, why)).ok();
    let served = served.map_err(|why| note(UpgradeRead::Served, why)).ok();
    let mut traces = Vec::new();
    if let (Some((current, _)), Some(served)) = (&version, &served) {
        let leaving: Vec<&'static Removal> = leaving(*current, last_target(*current))
            .filter(|removal| served.holds(removal) && has_objects(removal))
            .collect();
        let found = join_all(
            leaving
                .iter()
                .map(|removal| written_with(transport, removal, served, *current)),
        )
        .await;
        for (removal, found) in leaving.into_iter().zip(found) {
            match found {
                Ok(findings) => traces.push((removal, findings)),
                Err(why) => note(
                    UpgradeRead::Objects {
                        kind: removal.kind.to_string(),
                    },
                    why,
                ),
            }
        }
    }
    let (drain, not_drained) = drain;
    let (webhooks, not_answered) = webhooks;
    let releases = releases
        .map_err(|why| note(UpgradeRead::Releases, why))
        .ok();
    missing.extend(not_drained);
    missing.extend(not_answered);
    // One line for a check: several versions of a kind can leave, and a check can have two lists.
    // A refusal is the reason the user can do something about.
    missing.sort_by_cached_key(|own| (own.read.clone(), own.why != GapWhy::Forbidden));
    missing.dedup_by(|a, b| a.read == b.read);
    Reading {
        version,
        nodes,
        served,
        traces,
        drain,
        webhooks,
        releases,
        missing,
    }
}

// ---------------------------------------------------------------- the lists

/// What `keep` makes of each object of the list at `path`, read to its end.
async fn list<T, U, F>(transport: &dyn ApiTransport, path: &str, keep: F) -> Result<Vec<U>, GapWhy>
where
    T: for<'de> Deserialize<'de>,
    F: FnMut(T) -> Option<U>,
{
    let read = |body: &[u8]| Page::<T>::read(body);
    pages(transport, path, "", Form::Whole, read, keep).await
}

/// The same for objects in metadata form.
async fn list_heads<U>(
    transport: &dyn ApiTransport,
    path: &str,
    query: &str,
    keep: impl FnMut(Head) -> Option<U>,
) -> Result<Vec<U>, GapWhy> {
    #[derive(Deserialize)]
    struct Kind {
        kind: Option<String>,
    }
    let read = |body: &[u8]| {
        // Before anything else is taken from it: a whole object could hold a value.
        let kind: Kind = serde_json::from_slice(body).ok()?;
        is_metadata_list_kind(kind.kind.as_deref())
            .then(|| Page::<Head>::read(body))
            .flatten()
    };
    pages(transport, path, query, Form::Metadata, read, keep).await
}

/// The form a list is asked in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// The objects as they are.
    Whole,
    /// Their metadata only.
    Metadata,
    /// The columns the API server makes of them.
    Table,
}

impl Form {
    fn accept(self) -> &'static str {
        match self {
            Form::Whole => "application/json",
            Form::Metadata => METADATA_MEDIA_TYPE,
            Form::Table => TABLE_MEDIA_TYPE,
        }
    }

    /// Whether an answer of this type can be read: its `kind` says the rest.
    fn takes(self) -> fn(&str) -> bool {
        match self {
            Form::Whole => full_media_type_ok,
            Form::Metadata => metadata_media_type_ok,
            Form::Table => |content_type| content_type.starts_with("application/json"),
        }
    }
}

/// What `keep` makes of each entry `read` finds in the pages of the list at `path`, read to its
/// end within the limits of this module.
pub(crate) async fn pages<T, U>(
    transport: &dyn ApiTransport,
    path: &str,
    query: &str,
    form: Form,
    read: impl Fn(&[u8]) -> Option<(Vec<T>, Option<String>)>,
    mut keep: impl FnMut(T) -> Option<U>,
) -> Result<Vec<U>, GapWhy> {
    let all = async {
        let mut kept = Vec::new();
        let mut next = String::new();
        for _ in 0..MAX_PAGES {
            let path = format!("{path}?limit={PAGE_OBJECTS}{query}{next}");
            let (accept, type_ok) = (form.accept(), form.takes());
            let body = get(transport, &path, accept, type_ok, MAX_PAGE_BYTES).await?;
            let (items, token) = read(&body).ok_or(GapWhy::Failed)?;
            kept.extend(items.into_iter().filter_map(&mut keep));
            match token {
                Some(token) => next = format!("&continue={}", percent_encode(&token)),
                None => return Ok(kept),
            }
        }
        Err(GapWhy::TooMuch)
    };
    tokio::time::timeout(LIST_DEADLINE, all)
        .await
        .unwrap_or(Err(GapWhy::Timeout))
}

/// What `read` makes of the whole object at `path`, within `limit` bytes and the time of a list.
pub(crate) async fn one<T>(
    transport: &dyn ApiTransport,
    path: &str,
    limit: usize,
    read: impl Fn(&[u8]) -> Option<T>,
) -> Result<T, GapWhy> {
    let (accept, type_ok) = (Form::Whole.accept(), Form::Whole.takes());
    let body = get(transport, path, accept, type_ok, limit);
    let body = tokio::time::timeout(LIST_DEADLINE, body)
        .await
        .unwrap_or(Err(GapWhy::Timeout))?;
    read(&body).ok_or(GapWhy::Failed)
}

/// The body of one GET.
async fn get(
    transport: &dyn ApiTransport,
    path: &str,
    accept: &'static str,
    type_ok: fn(&str) -> bool,
    limit: usize,
) -> Result<Bytes, GapWhy> {
    let request = http::Request::get(path)
        .header(header::ACCEPT, HeaderValue::from_static(accept))
        .body(Vec::new())
        .map_err(|_| GapWhy::Failed)?;
    let response = transport.send(request).await.map_err(why_of)?;
    if let Some(why) = why_of_status(response.status()) {
        return Err(why);
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !type_ok(content_type) {
        return Err(GapWhy::Failed);
    }
    response
        .into_body()
        .collect_limited(limit)
        .await
        .map_err(why_of)
}

/// Why no answer came, or not to its end.
pub(super) fn why_of(error: TransportError) -> GapWhy {
    match error {
        TransportError::Timeout { .. } => GapWhy::Timeout,
        TransportError::BodyTooLarge { .. } | TransportError::LineTooLong { .. } => GapWhy::TooMuch,
        TransportError::Unreachable { .. }
        | TransportError::ConnectionLost { .. }
        | TransportError::Proxy { .. }
        | TransportError::BodyInterrupted => GapWhy::Unreachable,
        _ => GapWhy::Failed,
    }
}

/// Why an answer says nothing. `None`: it does.
pub(super) fn why_of_status(status: StatusCode) -> Option<GapWhy> {
    match status {
        StatusCode::FORBIDDEN => Some(GapWhy::Forbidden),
        status if status.is_success() => None,
        _ => Some(GapWhy::Failed),
    }
}

// ---------------------------------------------------------------- the APIs

/// The versions of the APIs the cluster serves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Served {
    /// Group, version, plural.
    resources: BTreeSet<(String, String, String)>,
    /// Group and version, from a server that does not list its resources with them.
    versions: BTreeSet<(String, String)>,
}

impl Served {
    /// Whether the version that leaves is served.
    pub(super) fn holds(&self, removal: &Removal) -> bool {
        self.serves(removal.group, removal.version, removal.plural)
    }

    fn serves(&self, group: &str, version: &str, plural: &str) -> bool {
        let named = |own: &(String, String)| own.0 == group && own.1 == version;
        self.versions.iter().any(named)
            || self
                .resources
                .iter()
                .any(|own| own.0 == group && own.1 == version && own.2 == plural)
    }

    /// Every version of `plural` in `group`.
    fn versions_of<'a>(&'a self, group: &'a str, plural: &'a str) -> impl Iterator<Item = &'a str> {
        let whole = self
            .versions
            .iter()
            .filter(move |own| own.0 == group)
            .map(|own| own.1.as_str());
        let named = self
            .resources
            .iter()
            .filter(move |own| own.0 == group && own.2 == plural)
            .map(|own| own.1.as_str());
        named.chain(whole)
    }
}

/// `/apis`, as a server without aggregated discovery writes it.
#[derive(Deserialize)]
struct Groups {
    groups: Vec<Group>,
}

#[derive(Deserialize)]
struct Group {
    name: String,
    versions: Vec<GroupVersion>,
}

#[derive(Deserialize)]
struct GroupVersion {
    version: String,
}

async fn served(transport: &dyn ApiTransport) -> Result<Served, GapWhy> {
    // Either form of the discovery.
    let read = get(
        transport,
        "/apis",
        DISCOVERY_ACCEPT,
        |_| true,
        MAX_PAGE_BYTES,
    );
    let body = tokio::time::timeout(LIST_DEADLINE, read)
        .await
        .unwrap_or(Err(GapWhy::Timeout))?;
    if let Ok(Some(resources)) = parse_aggregated(&body) {
        return Ok(Served {
            resources: resources
                .into_iter()
                .map(|own| (own.group, own.version, own.plural))
                .collect(),
            ..Served::default()
        });
    }
    let groups: Groups = serde_json::from_slice(&body).map_err(|_| GapWhy::Failed)?;
    Ok(Served {
        versions: groups
            .groups
            .into_iter()
            .flat_map(|group| {
                let name = group.name;
                group
                    .versions
                    .into_iter()
                    .map(move |own| (name.clone(), own.version))
            })
            .collect(),
        ..Served::default()
    })
}

/// Whether the cluster keeps objects of this kind that somebody wrote. The Events are many
/// and gone in an hour: their counter is enough.
fn has_objects(removal: &Removal) -> bool {
    !removal.plural.ends_with(REVIEWS) && removal.plural != "events"
}

/// The version to ask the objects of a kind in: its replacement, else another one that stays,
/// else the one that leaves when nothing replaces it.
fn version_to_ask(
    removal: &Removal,
    served: &Served,
    current: Minor,
) -> Option<(&'static str, String)> {
    let Some((group, version, _)) = removal.instead else {
        return Some((removal.group, removal.version.to_string()));
    };
    if served.serves(group, version, removal.plural) {
        return Some((group, version.to_string()));
    }
    served
        .versions_of(removal.group, removal.plural)
        .find(|version| {
            !leaving(current, last_target(current)).any(|own| {
                own.group == removal.group
                    && own.plural == removal.plural
                    && own.version == *version
            })
        })
        .map(|version| (removal.group, version.to_string()))
}

/// Who wrote objects with the version that leaves, from their `managedFields`.
async fn written_with(
    transport: &dyn ApiTransport,
    removal: &'static Removal,
    served: &Served,
    current: Minor,
) -> Result<Findings, GapWhy> {
    let (group, version) = version_to_ask(removal, served, current).ok_or(GapWhy::Failed)?;
    let kind = engine_kind(group, removal.plural);
    let path = format!("/apis/{group}/{version}/{}", removal.plural);
    let leaves = removal.instead.is_none();
    let api_version = removal.api_version();
    let found = list_heads(transport, &path, "", |head| {
        let meta = head.metadata;
        let key = ObjectKey {
            kind,
            namespace: meta.namespace,
            name: meta.name,
        };
        if leaves {
            return Some((key, String::new(), None));
        }
        let last = meta
            .managed_fields
            .iter()
            .filter(|own| own.api_version == api_version && !is_of_kubernetes(&own.manager))
            .filter(|own| {
                // The same manager wrote since with a version that stays.
                !meta.managed_fields.iter().any(|later| {
                    later.manager == own.manager
                        && later.api_version != api_version
                        && later.at() > own.at()
                })
            })
            .max_by_key(|own| own.at())?;
        Some((key, clean(&last.manager), last.at()))
    })
    .await?;
    // One finding for all that one manager wrote.
    let mut managers: BTreeMap<String, (Vec<ObjectKey>, Option<i64>)> = BTreeMap::new();
    for (key, manager, at) in found {
        let own = managers.entry(manager).or_default();
        own.0.push(key);
        own.1 = own.1.max(at);
    }
    Ok(findings(
        managers
            .into_iter()
            .map(|(manager, (keys, at))| Finding {
                sure: leaves,
                kind: removal.kind.to_string(),
                about: objects(keys),
                nodes: Vec::new(),
                what: if leaves {
                    FindingWhat::KindLeaves
                } else {
                    FindingWhat::Written { manager, at }
                },
            })
            .collect(),
    ))
}

fn is_of_kubernetes(manager: &str) -> bool {
    OWN_MANAGERS.iter().any(|own| manager.starts_with(own))
}

// ---------------------------------------------------------------- the drain

async fn drain(transport: &dyn ApiTransport) -> (kd_api::upgrade::DrainCheck, Vec<Missing>) {
    let single = |plural: &'static str| async move {
        let path = format!("/apis/apps/v1/{plural}");
        list(transport, &path, move |own: WorkloadWire| {
            own.is_single()
                .then(|| workload_key(plural, own.metadata.namespace, own.metadata.name))
        })
        .await
    };
    let (pods, budgets, deployments, stateful_sets, volumes) = tokio::join!(
        list(transport, "/api/v1/pods", |pod: PodWire| Some(pod.into())),
        list(
            transport,
            "/apis/policy/v1/poddisruptionbudgets",
            |budget: BudgetWire| Some(budget.into())
        ),
        single("deployments"),
        single("statefulsets"),
        list(
            transport,
            "/api/v1/persistentvolumes",
            VolumeWire::claim_on_a_node
        ),
    );
    let mut missing = Vec::new();
    let mut note = |read: UpgradeRead, why: GapWhy| missing.push(Missing::of(read, why));
    let mut facts = DrainFacts {
        pods: pods.map_err(|why| note(UpgradeRead::Pods, why)).ok(),
        budgets: budgets.map_err(|why| note(UpgradeRead::Budgets, why)).ok(),
        ..DrainFacts::default()
    };
    match volumes {
        Ok(claims) => facts.claims_on_a_node = claims.into_iter().collect(),
        Err(why) => note(UpgradeRead::Volumes, why),
    }
    for (plural, workloads) in [
        ("deployments", deployments),
        ("statefulsets", stateful_sets),
    ] {
        match workloads {
            Ok(own) => facts.single.extend(own),
            Err(why) => missing.push(Missing {
                plural: Some(plural),
                ..Missing::of(UpgradeRead::Workloads, why)
            }),
        }
    }
    (check(facts), missing)
}

// ---------------------------------------------------------------- the webhooks

async fn webhooks(transport: &dyn ApiTransport) -> (WebhooksCheck, Vec<Missing>) {
    const ROOT: &str = "/apis/admissionregistration.k8s.io/v1";
    let of = |plural: &'static str, mutating: bool| async move {
        let path = format!("{ROOT}/{plural}");
        let found = list(transport, &path, |own: WebhooksWire| {
            Some(own.facts(mutating))
        });
        found.await
    };
    let (validating, mutating) = join(
        of("validatingwebhookconfigurations", false),
        of("mutatingwebhookconfigurations", true),
    )
    .await;
    let mut missing = Vec::new();
    let mut facts: Vec<WebhookFact> = Vec::new();
    for (plural, found) in [
        ("mutatingwebhookconfigurations", mutating),
        ("validatingwebhookconfigurations", validating),
    ] {
        match found {
            Ok(own) => facts.extend(own.into_iter().flatten()),
            Err(why) => missing.push(Missing {
                plural: Some(plural),
                ..Missing::of(UpgradeRead::Webhooks, why)
            }),
        }
    }
    let services: BTreeSet<&(String, String)> = facts
        .iter()
        .filter_map(|fact| fact.service.as_ref())
        .collect();
    let asked: Vec<&(String, String)> = services
        .iter()
        .copied()
        .take(MAX_WEBHOOK_SERVICES)
        .collect();
    let answers = join_all(asked.iter().map(|service| answers(transport, service))).await;
    let mut unread = (services.len() > asked.len()).then_some(GapWhy::TooMuch);
    let mut answering: BTreeMap<&(String, String), bool> = BTreeMap::new();
    for (service, answer) in asked.into_iter().zip(answers) {
        match answer {
            Ok(answer) => {
                answering.insert(service, answer);
            }
            Err(why) => unread = Some(why),
        }
    }
    if let Some(why) = unread {
        missing.push(Missing::of(UpgradeRead::WebhookServices, why));
    }
    let mut check = WebhooksCheck::default();
    let mut up = 0;
    let mut rows = Vec::new();
    for fact in &facts {
        let Some(service) = &fact.service else {
            check.outside += fact.names.len();
            continue;
        };
        match answering.get(service) {
            Some(true) => up += fact.names.len(),
            Some(false) => rows.push(webhook_down(fact, service)),
            None => {}
        }
    }
    check.findings = findings(rows);
    check.answering = missing.is_empty().then_some(up);
    (check, missing)
}

fn webhook_down(fact: &WebhookFact, (namespace, service): &(String, String)) -> Finding {
    let (plural, kind) = if fact.mutating {
        (
            "mutatingwebhookconfigurations",
            "MutatingWebhookConfiguration",
        )
    } else {
        (
            "validatingwebhookconfigurations",
            "ValidatingWebhookConfiguration",
        )
    };
    let everything = fact.resources.iter().any(|own| own == "*" || own == "*/*");
    Finding {
        sure: true,
        kind: kind.to_string(),
        about: objects([ObjectKey {
            kind: engine_kind("admissionregistration.k8s.io", plural),
            namespace: None,
            name: fact.configuration.clone(),
        }]),
        nodes: Vec::new(),
        what: FindingWhat::WebhookDown {
            names: fact.names.iter().map(|own| clean(own)).collect(),
            resources: if everything {
                vec!["*".to_string()]
            } else {
                fact.resources.iter().map(|own| clean(own)).collect()
            },
            service: clean(&format!("{namespace}/{service}")),
        },
    }
}

/// Whether a Pod is ready behind a Service. One that does not exist has none.
async fn answers(
    transport: &dyn ApiTransport,
    (namespace, service): &(String, String),
) -> Result<bool, GapWhy> {
    let path = format!(
        "/apis/discovery.k8s.io/v1/namespaces/{}/endpointslices",
        percent_encode(namespace),
    );
    let query = format!(
        "&labelSelector={}",
        percent_encode(&format!("kubernetes.io/service-name={service}")),
    );
    let ready = pages(
        transport,
        &path,
        &query,
        Form::Whole,
        Page::<SliceWire>::read,
        |slice| slice.answers().then_some(()),
    );
    Ok(!ready.await?.is_empty())
}

// ---------------------------------------------------------------- the releases

/// The revision an upgrade of each release starts from: the last one deployed, else the last.
async fn releases(transport: &dyn ApiTransport) -> Result<Vec<ReleaseFact>, GapWhy> {
    let query = format!(
        "&labelSelector={}",
        percent_encode("owner=helm,status notin (superseded,uninstalled,uninstalling)"),
    );
    let found = list_heads(transport, "/api/v1/secrets", &query, |head| {
        ReleaseFact::of(head.metadata)
    })
    .await?;
    let mut releases: BTreeMap<(String, String), ReleaseFact> = BTreeMap::new();
    for fact in found {
        let rank = |own: &ReleaseFact| (own.deployed, own.revision);
        match releases.entry((fact.namespace.clone(), fact.name.clone())) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(fact);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                if rank(&fact) > rank(entry.get()) {
                    entry.insert(fact);
                }
            }
        }
    }
    Ok(releases.into_values().collect())
}
