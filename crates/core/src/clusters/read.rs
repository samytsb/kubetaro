//! The requests of one reading, and nothing else.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use futures_util::future::join_all;
use http::{HeaderValue, StatusCode, header};
use kd_api::clusters::{ClusterGap, ClusterPart, GapWhy};
use kd_api::overview::DeletingObject;
use kd_api::resources::{argo, cert_manager};
use kd_api::{Code, Freshness, Kind, Scope, UnixMillis};
use serde::Deserialize;
use serde_json::value::RawValue;
use tokio::time::{Instant, timeout_at};

use super::ClusterFacts;
use crate::decode_meta::RecentEvents;
use crate::discovery::parse_resource_list;
use crate::engine::decode::{Decoded, decode_object};
use crate::identity::{IdentityError, plan_namespaces, server_version};
use crate::issues::resource_key;
use crate::kinds::ESO_GROUP;
use crate::live::{ApiTransport, HasCode, ResourceSpec};
use crate::model::time::parse_rfc3339_millis;
use crate::model::{Interner, State, Undecoded};
use crate::overview::probe::{
    Probe, ProbeOutcome, ProbeResult, apply_outcome, now_millis, percent_encode, read_once,
};
use crate::upgrade::{Form, Page, pages};
use crate::watch::media::is_metadata_list_kind;
use crate::watch::{ListPriority, ListScheduler};

/// The lists of one cluster in flight at a time.
pub const MAX_LISTS: usize = 4;

/// The longest reading of a cluster, once it answered.
pub const READ_DEADLINE: Duration = Duration::from_secs(120);

/// The largest answer of the discovery of one group.
const MAX_GROUP_BYTES: usize = 1024 * 1024;

/// The Events that say why an ExternalSecret fails, as the live session watches them.
const ESO_EVENTS: &str = "involvedObject.kind=ExternalSecret";

/// The Warning Events, as the live session watches them.
const WARNING_EVENTS: &str = "type=Warning";

/// Where to read what the account may not list in the whole cluster.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reach {
    /// The namespace of the context.
    pub namespace: Option<String>,
    /// The namespaces of the settings.
    pub others: Vec<String>,
    /// The most namespaces read one by one.
    pub cap: usize,
}

/// The version of the cluster. `Err`: it does not answer, or not to this account; there is
/// nothing more to ask. `Ok(None)`: it answers without saying its version.
pub async fn version(transport: &dyn ApiTransport) -> Result<Option<String>, Code> {
    match server_version(transport).await {
        Ok(version) => Ok(Some(
            kd_api::text::display_safe(&version.git_version).into_owned(),
        )),
        Err(error) => match error {
            IdentityError::Status { http_status, .. }
                if http_status != StatusCode::UNAUTHORIZED.as_u16() =>
            {
                Ok(None)
            }
            IdentityError::InvalidResponse => Ok(None),
            error => Err(error.code()),
        },
    }
}

/// Reads the cluster once. `eso` is the version of External Secrets it serves; `Ok(None)`: it
/// has none, `Err`: the app cannot tell, or cannot read it.
pub async fn read(
    transport: &dyn ApiTransport,
    version: Option<String>,
    eso: Result<Option<&str>, GapWhy>,
    reach: &Reach,
) -> ClusterFacts {
    let reader = Reader {
        transport,
        lists: ListScheduler::new(MAX_LISTS),
        until: Instant::now() + READ_DEADLINE,
    };
    let mut facts = ClusterFacts {
        version,
        ..ClusterFacts::default()
    };
    let mut missing = Missing::default();
    let external = async {
        let Ok(Some(version)) = eso else {
            return (Vec::new(), Vec::new());
        };
        let served = reader.served(ESO_GROUP, version).await;
        // When the cluster does not say what it serves, each kind is asked for.
        let is_served = |spec: &ResourceSpec| match &served {
            Ok(plurals) => plurals.contains(&spec.plural),
            Err(_) => true,
        };
        let specs = [
            ResourceSpec::external_secrets(version),
            ResourceSpec::secret_stores(version),
            ResourceSpec::cluster_secret_stores(version),
        ];
        let (asked, absent): (Vec<_>, Vec<_>) = specs.into_iter().partition(is_served);
        let lists = asked.into_iter().map(|spec| reader.list(spec, None, None));
        (join_all(lists).await, absent)
    };
    let events = |selector: &'static str| reader.list(ResourceSpec::events(), None, Some(selector));
    let (pods, (external, absent), eso_events, warnings, namespaces, probes) = tokio::join!(
        reader.list(ResourceSpec::pods(), None, None),
        external,
        events(ESO_EVENTS),
        events(WARNING_EVENTS),
        reader.deleting_namespaces(),
        reader.probes(),
    );
    match eso {
        Err(why) => missing.note(ClusterPart::ExternalSecrets, why),
        Ok(None) => {
            facts.state.unserved.insert(Kind::ExternalSecret);
        }
        Ok(Some(_)) => {}
    }
    let unserved = absent.iter().map(|spec| spec.kind);
    facts.state.unserved.extend(unserved);

    let parts: BTreeSet<_> = external.iter().map(|own| part_of(own.spec.kind)).collect();
    let external_parts = parts.len() + usize::from(eso.is_err());

    // ---- what the live session watches
    let mut keeper = Keeper::default();
    let mut refused = Vec::new();
    for listed in std::iter::once(pods)
        .chain(external)
        .chain([eso_events, warnings])
    {
        if listed.end == Err(GapWhy::Forbidden) && listed.spec.namespaced {
            if !refused.contains(&listed.spec) {
                refused.push(listed.spec.clone());
            }
        } else if let Some(part) = part_of(listed.spec.kind) {
            missing.note_end(part, &listed);
        }
        keeper.keep(&mut facts.state, listed);
    }
    let with_secrets = with_external_secrets(&facts.state);
    if !refused.is_empty() {
        let plan = plan_namespaces(
            reach.namespace.as_deref(),
            &reach.others,
            &with_secrets,
            reach.cap,
        );
        for spec in refused {
            let selector = (spec.kind == Kind::Event).then_some(WARNING_EVENTS);
            let each = plan
                .tracked()
                .iter()
                .map(|namespace| reader.list(spec.clone(), Some(namespace.clone()), selector));
            let mut within = Vec::new();
            for listed in join_all(each).await {
                if listed.end.is_ok() {
                    within.extend(listed.namespace.clone());
                }
                keeper.keep(&mut facts.state, listed);
            }
            if let Some(part) = part_of(spec.kind) {
                missing.note(part, GapWhy::Forbidden);
                missing.read_within(part, within);
            }
        }
    }

    // ---- what it reads now and then
    // The Pods and the Namespaces, then the others.
    facts.asked = 2 + external_parts + probes.len();
    match namespaces {
        Ok(deleting) => facts.namespaces = deleting,
        Err(why) => missing.note(ClusterPart::Namespaces, why),
    }
    for (probe, result) in probes {
        let part = part_of_probe(probe);
        let result = match result {
            Ok(result) => result,
            Err(why) => {
                missing.note(part, why);
                continue;
            }
        };
        match &result {
            ProbeResult::Forbidden => missing.note(part, GapWhy::Forbidden),
            ProbeResult::Failed(_) => missing.note(part, GapWhy::Failed),
            ProbeResult::Ready {
                truncated: true, ..
            } => missing.note(part, GapWhy::TooMuch),
            ProbeResult::Ready { .. } => {}
        }
        let outcome = ProbeOutcome {
            probe,
            at: now_millis(),
            result,
        };
        apply_outcome(&mut facts.readings, &outcome);
    }

    // ---- what several problems can have in common
    let watched = watched_namespaces(reach, with_secrets);
    let concerned = concerned_namespaces(&facts, now_millis());
    let wanted = watched
        .into_iter()
        .filter(|namespace| concerned.contains(namespace));
    let lists = wanted.flat_map(|namespace| {
        [
            ResourceSpec::secrets_metadata(),
            ResourceSpec::config_maps_metadata(),
        ]
        .map(|spec| reader.list(spec, Some(namespace.clone()), None))
    });
    for listed in join_all(lists).await {
        // Not known: the problems are not put together, and each one still counts.
        keeper.keep(&mut facts.state, listed);
    }
    facts.gaps = missing.into_gaps();
    facts
}

/// The part of the reading a kind the live session watches is for. The Events only date the
/// problems, the Secrets and the ConfigMaps only put them together.
fn part_of(kind: Kind) -> Option<ClusterPart> {
    match kind {
        Kind::Pod => Some(ClusterPart::Pods),
        Kind::ExternalSecret => Some(ClusterPart::ExternalSecrets),
        Kind::SecretStore | Kind::ClusterSecretStore => Some(ClusterPart::SecretStores),
        Kind::Secret | Kind::ConfigMap | Kind::Event | Kind::Owner | Kind::Resource(_) => None,
    }
}

fn part_of_probe(probe: Probe) -> ClusterPart {
    match probe {
        Probe::Deployments => ClusterPart::Deployments,
        Probe::PersistentVolumeClaims => ClusterPart::PersistentVolumeClaims,
        Probe::Applications => ClusterPart::Applications,
        Probe::Certificates => ClusterPart::Certificates,
        _ => ClusterPart::Nodes,
    }
}

/// The namespaces that hold ExternalSecrets, by name.
fn with_external_secrets(state: &State) -> Vec<String> {
    let namespaces: BTreeSet<&String> = state
        .external_secrets
        .keys()
        .filter_map(|key| key.namespace.as_ref())
        .collect();
    namespaces.into_iter().cloned().collect()
}

/// The namespaces whose Secrets and ConfigMaps the live session would watch: the one of the
/// context, then the ones that hold ExternalSecrets, within the cap. A cause found elsewhere
/// would put together problems that are apart once the cluster is open.
fn watched_namespaces(reach: &Reach, with_secrets: Vec<String>) -> Vec<String> {
    let mut namespaces: Vec<String> = reach.namespace.iter().cloned().collect();
    for namespace in with_secrets {
        if !namespaces.contains(&namespace) {
            namespaces.push(namespace);
        }
    }
    namespaces.truncate(reach.cap);
    namespaces
}

/// The namespaces of the problems whose cause is looked for: a cluster where all is well is
/// asked for no Secret at all.
fn concerned_namespaces(facts: &ClusterFacts, now: UnixMillis) -> BTreeSet<String> {
    let drafts = facts.drafts(now);
    let open = drafts.iter().filter(|draft| draft.issue.severity.is_open());
    open.filter_map(|draft| draft.representative.as_ref()?.namespace.clone())
        .collect()
}

// ---------------------------------------------------------------- what is missing

/// What is not known, one entry for a part.
#[derive(Default)]
struct Missing(BTreeMap<ClusterPart, (GapWhy, Vec<String>)>);

impl Missing {
    /// The first reason of a part stays.
    fn note(&mut self, part: ClusterPart, why: GapWhy) {
        self.0.entry(part).or_insert((why, Vec::new()));
    }

    /// Notes a list that is not whole, or that holds an object the app cannot read.
    fn note_end(&mut self, part: ClusterPart, listed: &Listed) {
        match listed.end {
            Err(why) => self.note(part, why),
            Ok(()) if !listed.undecoded.is_empty() => self.note(part, GapWhy::Failed),
            Ok(()) => {}
        }
    }

    fn read_within(&mut self, part: ClusterPart, namespaces: Vec<String>) {
        if let Some((_, within)) = self.0.get_mut(&part) {
            *within = namespaces;
        }
    }

    fn into_gaps(self) -> Vec<ClusterGap> {
        let gaps = self.0.into_iter();
        gaps.map(|(part, (why, within))| ClusterGap { part, why, within })
            .collect()
    }
}

// ---------------------------------------------------------------- the lists

/// The objects of one list, up to where it stopped.
struct Listed {
    spec: ResourceSpec,
    namespace: Option<String>,
    objects: Vec<Decoded>,
    undecoded: Vec<Undecoded>,
    end: Result<(), GapWhy>,
}

/// Puts the lists in the state, as the engine does.
#[derive(Default)]
struct Keeper {
    events: RecentEvents,
}

impl Keeper {
    fn keep(&mut self, state: &mut State, listed: Listed) {
        let now = now_millis();
        for object in listed.objects {
            match object {
                Decoded::Pod(pod) => {
                    state.upsert_pod(pod);
                }
                Decoded::ExternalSecret(object) => {
                    state.upsert_external_secret(object);
                }
                Decoded::SecretStore(store) => {
                    state.upsert_secret_store(store);
                }
                Decoded::Secret(secret) => {
                    state.upsert_secret(secret);
                }
                Decoded::ConfigMap(config_map) => {
                    state.upsert_config_map(config_map);
                }
                Decoded::Event(event) => {
                    self.events.insert(state, event);
                }
            }
        }
        for undecoded in listed.undecoded {
            state.record_undecoded(undecoded);
        }
        let freshness = match listed.end {
            Ok(()) => Freshness::Live,
            Err(GapWhy::Forbidden) => Freshness::Forbidden { at: now },
            // What it holds is there; what it does not hold may be there too.
            Err(_) => Freshness::PossiblyStale { last_proof: now },
        };
        let scope = Scope {
            kind: listed.spec.kind,
            namespace: listed.namespace,
        };
        state.set_freshness(scope, freshness);
    }
}

struct Reader<'t> {
    transport: &'t dyn ApiTransport,
    lists: ListScheduler,
    until: Instant,
}

impl Reader<'_> {
    /// One list, with the decoder of its kind.
    async fn list(
        &self,
        spec: ResourceSpec,
        namespace: Option<String>,
        selector: Option<&'static str>,
    ) -> Listed {
        let mut listed = Listed {
            spec,
            namespace,
            objects: Vec::new(),
            undecoded: Vec::new(),
            end: Err(GapWhy::Failed),
        };
        let kind = listed.spec.kind;
        let Ok(path) = listed.spec.collection_path(listed.namespace.as_deref()) else {
            return listed;
        };
        let query = selector.map_or_else(String::new, |selector| {
            format!("&fieldSelector={}", percent_encode(selector))
        });
        let mut interner = Interner::new();
        let objects = &mut listed.objects;
        let undecoded = &mut listed.undecoded;
        let keep = |raw: Box<RawValue>| -> Option<()> {
            match decode_object(kind, raw.get(), &mut interner) {
                Ok(object) => objects.push(object),
                Err(error) => undecoded.push(Undecoded::from_failure(
                    kind,
                    raw.get(),
                    &error,
                    &mut interner,
                )),
            }
            None
        };
        let (form, page): (Form, ReadPage) = if listed.spec.metadata_only {
            (Form::Metadata, heads)
        } else {
            (Form::Whole, Page::<Box<RawValue>>::read)
        };
        let all = async {
            let _permit = self.lists.acquire(ListPriority::Visible).await;
            pages(self.transport, &path, &query, form, page, keep).await
        };
        listed.end = match timeout_at(self.until, all).await {
            Ok(end) => end.map(|_| ()),
            Err(_) => Err(GapWhy::Timeout),
        };
        // As in the live session: an object that is not in metadata form ends its list, so that
        // a Secret is not said to be absent when it was not understood.
        if listed.spec.metadata_only && !listed.undecoded.is_empty() {
            listed.end = Err(GapWhy::Failed);
        }
        listed
    }

    /// The Namespaces that are being deleted, from the metadata of them all.
    async fn deleting_namespaces(&self) -> Result<Vec<DeletingObject>, GapWhy> {
        #[derive(Deserialize)]
        struct Head {
            metadata: Meta,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Meta {
            name: String,
            deletion_timestamp: Option<String>,
        }
        let keep = |raw: Box<RawValue>| {
            let head: Head = serde_json::from_str(raw.get()).ok()?;
            let at = parse_rfc3339_millis(&head.metadata.deletion_timestamp?).ok()?;
            Some(DeletingObject {
                key: resource_key("", "namespaces", None, &head.metadata.name),
                at,
            })
        };
        let path = "/api/v1/namespaces";
        let all = async {
            let _permit = self.lists.acquire(ListPriority::Visible).await;
            pages(self.transport, path, "", Form::Metadata, heads, keep).await
        };
        timeout_at(self.until, all)
            .await
            .unwrap_or(Err(GapWhy::Timeout))
    }

    /// The periodic readings the problems come from, each one once. A kind the cluster does not
    /// serve is not there: a 403 would hide it.
    async fn probes(&self) -> Vec<(Probe, Result<ProbeResult, GapWhy>)> {
        let built_in = [
            Probe::Nodes,
            Probe::Deployments,
            Probe::PersistentVolumeClaims,
        ];
        let built_in = join_all(built_in.map(|probe| self.probe(probe)));
        let argo = self.served_probe(
            Probe::Applications,
            argo::GROUP,
            "v1alpha1",
            argo::APPLICATIONS,
        );
        let certificates = self.served_probe(
            Probe::Certificates,
            cert_manager::GROUP,
            "v1",
            cert_manager::CERTIFICATES,
        );
        let (mut read, argo, certificates) = tokio::join!(built_in, argo, certificates);
        read.extend(argo);
        read.extend(certificates);
        read
    }

    async fn probe(&self, probe: Probe) -> (Probe, Result<ProbeResult, GapWhy>) {
        let read = timeout_at(self.until, read_once(self.transport, &self.lists, probe));
        (probe, read.await.map_err(|_| GapWhy::Timeout))
    }

    async fn served_probe(
        &self,
        probe: Probe,
        group: &str,
        version: &str,
        plural: &str,
    ) -> Option<(Probe, Result<ProbeResult, GapWhy>)> {
        match self.served(group, version).await {
            Ok(plurals) if plurals.iter().any(|own| own == plural) => Some(self.probe(probe).await),
            Ok(_) => None,
            Err(why) => Some((probe, Err(why))),
        }
    }

    /// The kinds that the cluster serves in this version of the group, by their plural.
    async fn served(&self, group: &str, version: &str) -> Result<Vec<String>, GapWhy> {
        timeout_at(self.until, self.discover(group, version))
            .await
            .unwrap_or(Err(GapWhy::Timeout))
    }

    async fn discover(&self, group: &str, version: &str) -> Result<Vec<String>, GapWhy> {
        let request = http::Request::get(format!("/apis/{group}/{version}"))
            .header(header::ACCEPT, HeaderValue::from_static("application/json"))
            .body(Vec::new())
            .map_err(|_| GapWhy::Failed)?;
        let answer = self.transport.send(request).await;
        let response = answer.map_err(|_| GapWhy::Failed)?;
        match response.status() {
            StatusCode::NOT_FOUND => return Ok(Vec::new()),
            StatusCode::FORBIDDEN => return Err(GapWhy::Forbidden),
            status if !status.is_success() => return Err(GapWhy::Failed),
            _ => {}
        }
        let body = response.into_body().collect_limited(MAX_GROUP_BYTES).await;
        let body = body.map_err(|_| GapWhy::Failed)?;
        let kinds = parse_resource_list(group, version, &body).map_err(|_| GapWhy::Failed)?;
        Ok(kinds.into_iter().map(|kind| kind.plural).collect())
    }
}

/// Reads one page: its raw objects, and the token of the next one.
type ReadPage = fn(&[u8]) -> Option<(Vec<Box<RawValue>>, Option<String>)>;

/// A page in metadata form. Anything else is refused before an object is taken from it: a whole
/// Secret holds values.
fn heads(body: &[u8]) -> Option<(Vec<Box<RawValue>>, Option<String>)> {
    #[derive(Deserialize)]
    struct Head {
        kind: Option<String>,
    }
    let head: Head = serde_json::from_slice(body).ok()?;
    if !is_metadata_list_kind(head.kind.as_deref()) {
        return None;
    }
    Page::<Box<RawValue>>::read(body)
}
