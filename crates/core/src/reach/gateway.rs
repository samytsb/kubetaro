//! What the cluster says of the way through a Gateway: the HTTPRoute, its Gateways, what
//! their controllers answered, and the ReferenceGrants of the other namespaces. See the
//! rules of [`super`].

use futures_util::future::{join, join_all};
use kd_api::reach::{
    GATEWAY_GROUP, GatewayHop, MAX_GATEWAYS, MAX_LISTENERS, MAX_ROUTES, Route, RouteHop, RouteTo,
    Verdict, gateway_classes, gateways, reference_grants,
};
use kd_api::resources::ResourceId;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::text::display_safe;
use kd_api::{Kind, ObjectKey};
use kube_core::params::ListParams;
use serde_json::Value;

use super::read::{ReachFacts, ReadOutcome, Reader, Step, Wanted, count, spec, text, want};
use super::versions::GatewayVersions;
use crate::live::ResourceSpec;

/// ReferenceGrants asked for in one namespace.
const GRANTS_LIMIT: u32 = 200;

/// The most characters of the message of a controller that are kept.
const MAX_MESSAGE: usize = 1_000;

/// The kind of a route, as a ReferenceGrant writes it.
const HTTP_ROUTE: &str = "HTTPRoute";

/// An HTTPRoute as read, with its Gateways.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RouteFacts {
    pub(super) hop: RouteHop,
    /// One for each of [`RouteHop::gateways`].
    pub(super) gateways: Vec<GatewayFacts>,
    /// It names no parent.
    pub(super) no_parent: bool,
    /// `ResolvedRefs` is `False` for one of its parents.
    pub(super) backend_refused: Option<Said>,
    /// `PartiallyInvalid` is `True` for one of its parents.
    pub(super) rules_left_out: Option<Said>,
    /// How many rules it has, and how many of them have neither a backend nor a redirect.
    pub(super) rules: usize,
    pub(super) empty_rules: usize,
    /// How many backends get requests, of any kind.
    pub(super) backends: usize,
    /// A backend was not looked at: it is not a Service, or it is past the limit.
    pub(super) unchecked: bool,
}

/// What is known of one Gateway beside its [`GatewayHop`].
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct GatewayFacts {
    /// Its class was looked for and does not exist.
    pub(super) class_missing: bool,
    /// Why it is not ready, when its controller says so.
    pub(super) not_ready: Option<Said>,
    /// The listeners the route comes in through, each with why it is not ready.
    pub(super) listeners: Vec<(String, Option<Said>)>,
    /// What was answered for each `parentRef` to it.
    pub(super) answers: Vec<Answer>,
}

/// What a controller answered for one `parentRef`.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Answer {
    /// The Gateway takes the route.
    Accepted,
    /// It does not.
    Refused(Said),
    /// Nothing yet.
    Waiting,
}

/// A condition that says that something is wrong.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Said {
    pub(super) verdict: Verdict,
    /// It is about the object as it is now, not about an older version of it.
    pub(super) fresh: bool,
}

/// What one ReferenceGrant lets an HTTPRoute use: from which namespaces, and which Services
/// (`None`: all of them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Grant {
    from: Vec<String>,
    services: Vec<Option<String>>,
}

impl Grant {
    /// Whether it lets an HTTPRoute of `namespace` use `service`.
    pub(super) fn allows(&self, namespace: &str, service: &str) -> bool {
        self.from.iter().any(|from| from == namespace)
            && self
                .services
                .iter()
                .any(|name| name.as_deref().is_none_or(|name| name == service))
    }
}

/// One entry of `parentRefs`, its defaults written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParentRef {
    group: String,
    kind: String,
    namespace: String,
    name: String,
    section: Option<String>,
    port: Option<u64>,
}

/// One Gateway to read, with the entries that name it.
struct WantedGateway {
    key: ObjectKey,
    refs: Vec<ParentRef>,
}

fn versioned(id: ResourceId, plural: &str, version: &str, namespaced: bool) -> ResourceSpec {
    ResourceSpec {
        version: version.to_string(),
        ..spec(Kind::Resource(id), GATEWAY_GROUP, plural, namespaced)
    }
}

impl Reader<'_> {
    pub(super) async fn way_of_route(
        &self,
        start: &ObjectKey,
        namespace: &str,
        versions: &GatewayVersions,
    ) -> ReadOutcome {
        let kind = ResourceSpec {
            version: versions.routes.clone(),
            ..spec(start.kind, GATEWAY_GROUP, "httproutes", true)
        };
        let object = match self.object(&kind, Some(namespace), &start.name).await {
            Ok(Some(object)) => object,
            Ok(None) => return ReadOutcome::Gone,
            Err(read) => return ReadOutcome::Unread(read),
        };
        let parents: Vec<ParentRef> = array(&object, "/spec/parentRefs")
            .filter_map(|parent| parent_ref(parent, namespace))
            .collect();
        let answers = Answers::of(&object, namespace);
        let mut parsed = Rules::of(&object, namespace);
        let (mut wanted, other_parents) = gateways_of(&parents);
        let more_gateways = count(wanted.len().saturating_sub(MAX_GATEWAYS));
        wanted.truncate(MAX_GATEWAYS);
        let (found, behind) = join(
            join_all(
                wanted
                    .iter()
                    .map(|gateway| self.gateway(gateway, versions, &answers)),
            ),
            self.behind(
                std::mem::take(&mut parsed.wanted),
                Some((namespace, &versions.grants)),
            ),
        )
        .await;
        let mut refused = self.refused.clone();
        behind.note(&mut refused);
        for (gateway, _) in &found {
            refused.note_read(&gateway.read, gateway.key.namespace.as_deref());
            if let Some(read) = &gateway.class_read {
                refused.note_read(read, None);
            }
        }
        let (gateways, facts) = found.into_iter().unzip();
        let route = RouteFacts {
            hop: RouteHop {
                gateways,
                more_gateways,
                other_parents,
                routes: parsed.routes,
                more_routes: parsed.more_routes,
            },
            gateways: facts,
            no_parent: parents.is_empty(),
            backend_refused: answers.wrong(&parents, "ResolvedRefs", Standing::False),
            rules_left_out: answers.wrong(&parents, "PartiallyInvalid", Standing::True),
            rules: parsed.rules,
            empty_rules: parsed.empty_rules,
            backends: parsed.backends,
            unchecked: parsed.others || behind.more_services > 0,
        };
        ReadOutcome::Read(Box::new(ReachFacts {
            start: start.clone(),
            ingress: None,
            route: Some(route),
            services: behind.services,
            more_services: behind.more_services,
            spaces: behind.spaces,
            refused,
        }))
    }

    /// One Gateway, then its class when no controller answered for it: a Gateway that got an
    /// answer has a class that exists.
    async fn gateway(
        &self,
        wanted: &WantedGateway,
        versions: &GatewayVersions,
        answers: &Answers,
    ) -> (GatewayHop, GatewayFacts) {
        let mut facts = GatewayFacts {
            answers: wanted
                .refs
                .iter()
                .map(|parent| answers.accepted(parent))
                .collect(),
            ..GatewayFacts::default()
        };
        let mut hop = GatewayHop {
            key: wanted.key.clone(),
            read: ChainRead::Listed,
            exists: false,
            class: String::new(),
            class_read: None,
            programmed: false,
            addresses: String::new(),
            asked: Vec::new(),
            listeners: Vec::new(),
            accepted: facts.answers.contains(&Answer::Accepted),
        };
        for parent in &wanted.refs {
            hop.asked.extend(parent.listener());
        }
        let kind = versioned(gateways(), "gateways", &versions.gateways, true);
        let namespace = wanted.key.namespace.as_deref();
        let object = match self.object(&kind, namespace, &wanted.key.name).await {
            Ok(Some(object)) => object,
            Ok(None) => return (hop, facts),
            Err(read) => {
                hop.read = read;
                return (hop, facts);
            }
        };
        hop.exists = true;
        hop.class = text(&object, "/spec/gatewayClassName").unwrap_or_default();
        hop.addresses = array(&object, "/status/addresses")
            .filter_map(|address| text(address, "/value"))
            .collect::<Vec<_>>()
            .join(", ");
        hop.listeners = array(&object, "/spec/listeners")
            .take(MAX_LISTENERS)
            .map(listener_text)
            .collect();
        facts.listeners = listeners_used(&object, &wanted.refs);
        let generation = generation(&object);
        let status = object.get("status");
        let accepted = condition(status, "Accepted", generation);
        let programmed = condition(status, "Programmed", generation);
        hop.programmed = matches!(programmed, Some((Standing::True, _)));
        let answered = matches!(accepted, Some((Standing::True | Standing::False, _)));
        facts.not_ready = [accepted, programmed]
            .into_iter()
            .flatten()
            .find(|(standing, _)| *standing == Standing::False)
            .map(|(_, said)| said);
        if !answered && !hop.class.is_empty() {
            let kind = versioned(
                gateway_classes(),
                "gatewayclasses",
                &versions.classes,
                false,
            );
            hop.class_read = Some(match self.object(&kind, None, &hop.class).await {
                Ok(found) => {
                    facts.class_missing = found.is_none();
                    ChainRead::Listed
                }
                Err(read) => read,
            });
        }
        (hop, facts)
    }

    /// The ReferenceGrants of `namespace` that let an HTTPRoute use a Service, and whether
    /// the list was cut.
    pub(super) async fn grants(&self, namespace: &str, version: &str) -> Step<(Vec<Grant>, bool)> {
        let kind = versioned(reference_grants(), "referencegrants", version, true);
        let params = ListParams::default().limit(GRANTS_LIMIT);
        let (grants, cut) = self.list::<Value>(&kind, Some(namespace), params).await?;
        Ok((grants.iter().map(grant).collect(), cut))
    }
}

/// The items of a JSON array; none when it is not there.
fn array<'v>(object: &'v Value, pointer: &str) -> impl Iterator<Item = &'v Value> {
    object
        .pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// A plain field, `or` when it is absent: an empty one is a value (the core group).
fn field<'v>(object: &'v Value, name: &str, or: &'v str) -> &'v str {
    object.get(name).and_then(Value::as_str).unwrap_or(or)
}

fn parent_ref(parent: &Value, namespace: &str) -> Option<ParentRef> {
    Some(ParentRef {
        group: field(parent, "group", GATEWAY_GROUP).to_string(),
        kind: field(parent, "kind", "Gateway").to_string(),
        namespace: field(parent, "namespace", namespace).to_string(),
        name: text(parent, "/name")?,
        section: text(parent, "/sectionName"),
        port: parent.get("port").and_then(Value::as_u64),
    })
}

impl ParentRef {
    fn is_gateway(&self) -> bool {
        self.group == GATEWAY_GROUP && self.kind == "Gateway"
    }

    /// The listener it asks for: its name, else its port.
    fn listener(&self) -> Option<String> {
        self.section
            .clone()
            .or_else(|| self.port.map(|port| port.to_string()))
    }
}

/// The Gateways `parents` name, once each, then the parents that are something else.
fn gateways_of(parents: &[ParentRef]) -> (Vec<WantedGateway>, Vec<String>) {
    let mut wanted: Vec<WantedGateway> = Vec::new();
    let mut others: Vec<String> = Vec::new();
    for parent in parents {
        if !parent.is_gateway() {
            let name = format!("{} {}/{}", parent.kind, parent.namespace, parent.name);
            let name = display_safe(&name).into_owned();
            if !others.contains(&name) {
                others.push(name);
            }
            continue;
        }
        let kind = Kind::Resource(gateways());
        let key = ObjectKey::namespaced(kind, &parent.namespace, &parent.name);
        match wanted.iter_mut().find(|known| known.key == key) {
            Some(known) => known.refs.push(parent.clone()),
            None => wanted.push(WantedGateway {
                key,
                refs: vec![parent.clone()],
            }),
        }
    }
    (wanted, others)
}

// ------------------------------------------------------------------ the conditions

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    True,
    False,
    /// `Unknown`, what the API server writes before a controller answers.
    Unknown,
}

fn generation(object: &Value) -> Option<i64> {
    object
        .pointer("/metadata/generation")
        .and_then(Value::as_i64)
}

/// The condition `kind` of what holds `conditions`, about an object now at `generation`.
fn condition(
    holder: Option<&Value>,
    kind: &str,
    generation: Option<i64>,
) -> Option<(Standing, Said)> {
    let condition =
        array(holder?, "/conditions").find(|condition| field(condition, "type", "") == kind)?;
    let standing = match field(condition, "status", "") {
        "True" => Standing::True,
        "False" => Standing::False,
        _ => Standing::Unknown,
    };
    let observed = condition.get("observedGeneration").and_then(Value::as_i64);
    let message: String = text(condition, "/message")
        .unwrap_or_default()
        .chars()
        .take(MAX_MESSAGE)
        .collect();
    let said = Said {
        verdict: Verdict {
            condition: kind.to_string(),
            reason: text(condition, "/reason").unwrap_or_default(),
            message,
        },
        // Without a number, nothing says that it is old.
        fresh: observed
            .zip(generation)
            .is_none_or(|(observed, now)| observed >= now),
    };
    Some((standing, said))
}

/// `status.parents` of an HTTPRoute: what each controller answered.
struct Answers {
    entries: Vec<(ParentRef, Value)>,
    generation: Option<i64>,
}

impl Answers {
    fn of(object: &Value, namespace: &str) -> Answers {
        Answers {
            entries: array(object, "/status/parents")
                .filter_map(|entry| {
                    let parent = parent_ref(entry.get("parentRef")?, namespace)?;
                    Some((parent, entry.clone()))
                })
                .collect(),
            generation: generation(object),
        }
    }

    /// Whether the route is accepted there. Two controllers may answer for the same parent:
    /// one that takes the route is enough.
    fn accepted(&self, parent: &ParentRef) -> Answer {
        let mut refused = None;
        for (_, entry) in self.entries.iter().filter(|(known, _)| known == parent) {
            match condition(Some(entry), "Accepted", self.generation) {
                Some((Standing::True, _)) => return Answer::Accepted,
                Some((Standing::False, said)) => {
                    refused.get_or_insert(said);
                }
                _ => {}
            }
        }
        refused.map_or(Answer::Waiting, Answer::Refused)
    }

    /// The first condition `kind` that stands at `standing`, among those of `parents`: the
    /// answer for a parent that was taken out is of no use.
    fn wrong(&self, parents: &[ParentRef], kind: &str, standing: Standing) -> Option<Said> {
        self.entries
            .iter()
            .filter(|(parent, _)| parents.contains(parent))
            .filter_map(|(_, entry)| condition(Some(entry), kind, self.generation))
            .find(|(found, _)| *found == standing)
            .map(|(_, said)| said)
    }
}

// ------------------------------------------------------------------ the listeners

/// `https 443/HTTPS *.example.com`.
fn listener_text(listener: &Value) -> String {
    let name = text(listener, "/name").unwrap_or_default();
    let port = listener.get("port").and_then(Value::as_u64).unwrap_or(0);
    let protocol = text(listener, "/protocol").unwrap_or_default();
    match text(listener, "/hostname") {
        Some(host) => format!("{name} {port}/{protocol} {host}"),
        None => format!("{name} {port}/{protocol}"),
    }
}

/// The listeners `refs` come in through (every one of them when one entry asks for none),
/// each with the condition that says that it is not ready.
fn listeners_used(gateway: &Value, refs: &[ParentRef]) -> Vec<(String, Option<Said>)> {
    let generation = generation(gateway);
    array(gateway, "/spec/listeners")
        .filter_map(|listener| {
            let name = text(listener, "/name")?;
            let port = listener.get("port").and_then(Value::as_u64);
            let used = refs.iter().any(|parent| {
                parent
                    .section
                    .as_ref()
                    .is_none_or(|section| *section == name)
                    && parent.port.is_none_or(|asked| Some(asked) == port)
            });
            if !used {
                return None;
            }
            let status = array(gateway, "/status/listeners")
                .find(|status| field(status, "name", "") == name);
            // The one that says the most first: a certificate that is not found also makes
            // the listener not programmed.
            let wrong = [
                ("Conflicted", Standing::True),
                ("ResolvedRefs", Standing::False),
                ("Accepted", Standing::False),
                ("Programmed", Standing::False),
            ]
            .into_iter()
            .find_map(|(kind, bad)| {
                condition(status, kind, generation)
                    .filter(|(standing, _)| *standing == bad)
                    .map(|(_, said)| said)
            });
            Some((name, wrong))
        })
        .collect()
}

// ------------------------------------------------------------------ the rules

/// What the rules of an HTTPRoute say.
#[derive(Default)]
struct Rules {
    routes: Vec<Route>,
    more_routes: u32,
    wanted: Vec<Wanted>,
    rules: usize,
    empty_rules: usize,
    backends: usize,
    /// A backend is not a Service.
    others: bool,
}

impl Rules {
    fn of(object: &Value, namespace: &str) -> Rules {
        let mut hosts: Vec<String> = array(object, "/spec/hostnames")
            .filter_map(Value::as_str)
            .map(|host| display_safe(host).into_owned())
            .collect();
        if hosts.is_empty() {
            hosts.push("*".to_string());
        }
        let mut parsed = Rules::default();
        for rule in array(object, "/spec/rules") {
            parsed.rules += 1;
            let ends = parsed.ends(rule, namespace);
            let mut matches: Vec<String> = array(rule, "/matches").map(match_text).collect();
            if matches.is_empty() {
                matches.push("/".to_string());
            }
            let lines = hosts
                .iter()
                .flat_map(|host| matches.iter().map(move |path| (host, path)))
                .flat_map(|line| ends.iter().map(move |to| (line, to)));
            for ((host, path), to) in lines {
                if parsed.routes.len() < MAX_ROUTES {
                    parsed.routes.push(Route {
                        from: format!("{host}{path}"),
                        to: to.clone(),
                    });
                } else {
                    parsed.more_routes = parsed.more_routes.saturating_add(1);
                }
            }
        }
        parsed
    }

    /// Where a rule sends to, its Services added to those that are followed.
    fn ends(&mut self, rule: &Value, namespace: &str) -> Vec<RouteTo> {
        let backends: Vec<&Value> = array(rule, "/backendRefs").collect();
        if backends.is_empty() {
            let end = answered_by_a_filter(rule).unwrap_or(RouteTo::Nothing);
            self.empty_rules += usize::from(end == RouteTo::Nothing);
            return vec![end];
        }
        let alone = backends.len() == 1;
        backends
            .into_iter()
            .map(|backend| {
                // What the API server writes when nothing is asked.
                let weight = backend.get("weight").and_then(Value::as_u64).unwrap_or(1);
                self.backends += usize::from(weight > 0);
                let kind = field(backend, "kind", "Service");
                let name = text(backend, "/name").unwrap_or_default();
                if kind != "Service" || !field(backend, "group", "").is_empty() {
                    self.others = true;
                    return named(kind, &name);
                }
                let namespace = field(backend, "namespace", namespace).to_string();
                let port = backend.get("port").and_then(Value::as_u64);
                let port = port.map(|port| port.to_string());
                want(
                    &mut self.wanted,
                    &namespace,
                    &name,
                    port.clone(),
                    weight == 0,
                );
                RouteTo::Service {
                    namespace,
                    name,
                    port,
                    weight: (!alone || weight == 0)
                        .then(|| u32::try_from(weight).unwrap_or(u32::MAX)),
                }
            })
            .collect()
    }
}

fn named(kind: &str, name: &str) -> RouteTo {
    RouteTo::Other {
        name: Some(display_safe(format!("{kind} {name}").trim()).into_owned()),
    }
}

/// What answers for a rule without a backend: a redirect, or a filter of the controller.
fn answered_by_a_filter(rule: &Value) -> Option<RouteTo> {
    array(rule, "/filters").find_map(|filter| match field(filter, "type", "") {
        "RequestRedirect" => Some(RouteTo::Redirect),
        "ExtensionRef" => {
            let filter = filter.get("extensionRef")?;
            Some(named(
                field(filter, "kind", "ExtensionRef"),
                field(filter, "name", ""),
            ))
        }
        _ => None,
    })
}

/// What a match asks of a request: its path, then what else (`/api (GET, header x-canary)`).
/// A header and a query parameter are named; the value asked for, which may be a token, is
/// not.
fn match_text(matched: &Value) -> String {
    let path = text(matched, "/path/value").unwrap_or_else(|| "/".to_string());
    let names = |pointer: &str| {
        let names: Vec<String> = array(matched, pointer)
            .filter_map(|named| text(named, "/name"))
            .collect();
        (!names.is_empty()).then(|| names.join(", "))
    };
    let kind = text(matched, "/path/type").filter(|kind| kind != "PathPrefix");
    let asked: Vec<String> = [
        text(matched, "/method"),
        kind,
        names("/headers").map(|names| format!("header {names}")),
        names("/queryParams").map(|names| format!("query {names}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if asked.is_empty() {
        path
    } else {
        format!("{path} ({})", asked.join(", "))
    }
}

fn grant(grant: &Value) -> Grant {
    Grant {
        from: array(grant, "/spec/from")
            .filter(|from| {
                field(from, "group", "") == GATEWAY_GROUP && field(from, "kind", "") == HTTP_ROUTE
            })
            .map(|from| field(from, "namespace", "").to_string())
            .collect(),
        services: array(grant, "/spec/to")
            .filter(|to| field(to, "group", "").is_empty() && field(to, "kind", "") == "Service")
            .map(|to| text(to, "/name"))
            .collect(),
    }
}
