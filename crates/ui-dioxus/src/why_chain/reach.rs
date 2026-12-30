//! The adapter of the way of a request ([`kd_api::reach`]): the "Pourquoi ?" of a Service, of
//! an Ingress and of an HTTPRoute. Rules W1 to W7 of `docs/behaviour.md`.
//!
//! The way is drawn as every other chain, what stops a request first: the Pods, their
//! EndpointSlice, the Service, the Ingress, or the HTTPRoute then its Gateways
//! ([`gateway`]). A proven problem is the cause; a serious one the app is not sure of is a
//! probable cause; a weaker one stays in "Autres pistes". Without a cause the whole way is
//! drawn, with what was checked, and that the app sent nothing to the Service.

use kd_api::detail::{DetailEvent, DetailEventType};
use kd_api::reach::{
    Backing, BreakGravity, BreakKind, IngressHop, NearHop, PodHop, Reach, ReachBreak, ReachState,
    RouteTo, ServiceHop, WorkloadHop, endpoint_slices, http_routes, ingresses,
};
use kd_catalog::reach::keys as reach_keys;

use super::*;

mod gateway;

/// The ids of the steps that stand alone; those of the Pods and of the Services of an
/// Ingress come from their names ([`stable_id`]).
const INGRESS_ID: u32 = 0;
const SERVICE_ID: u32 = 1;
const SLICE_ID: u32 = 2;
const WORKLOAD_ID: u32 = 3;
const CLASS_ID: u32 = 4;
const TLS_ID: u32 = 5;
const ROUTE_ID: u32 = 6;
const GATEWAY_CLASS_ID: u32 = 7;
const NAMED_ID: u32 = 100;

/// How many Pods a sentence names.
const NAMED_PODS: usize = 3;

/// What the adapter reads: what the host said of the way, and the Events of the detail (why
/// a LoadBalancer has no address is in one of them).
#[derive(Debug, Clone, Copy)]
pub struct ReachInput<'a> {
    /// The Service, the Ingress or the HTTPRoute.
    pub key: &'a ObjectKey,
    /// Where the reading stands.
    pub state: &'a ReachState,
    /// The Events of its detail, newest first.
    pub events: &'a [DetailEvent],
}

/// The "Why?" of a Service, an Ingress or an HTTPRoute. `expanded` says whether the folded
/// Pods or Services are unfolded, `others_open` whether "Autres pistes" is.
pub fn reach_chain(
    catalog: &Catalog,
    input: ReachInput<'_>,
    expanded: bool,
    others_open: bool,
    context: Option<&str>,
    now: UnixMillis,
) -> WhyState {
    let name = safe(&input.key.name);
    let heading = segments(catalog, reach_keys::WAITING, &[("name", &name)], &["name"]);
    match input.state {
        ReachState::Reading => WhyState::Waiting {
            heading,
            line: catalog.text(reach_keys::READING),
        },
        ReachState::Gone => WhyState::Empty(catalog.text(reach_keys::GONE)),
        ReachState::Unread { read } => {
            let mut whole = empty_chain(input.key, heading);
            let kind = start_kind(input.key);
            let place = Where::of(input.key.namespace.as_deref());
            whole
                .notes
                .extend(unread_note(catalog, kind, read, place, context));
            whole.reveal_key = reveal_key_of(&[&input.key.name, "unread"]);
            whole.copy = summary_copy(catalog, &whole, &[], &[], context);
            WhyState::Shown(Box::new(whole))
        }
        ReachState::Read { reach } => {
            let way = Way {
                catalog,
                reach,
                events: input.events,
                context,
                now,
            };
            WhyState::Shown(Box::new(way.chain(expanded, others_open)))
        }
    }
}

/// The kind of the object a way starts from.
fn start_kind(start: &ObjectKey) -> &'static str {
    match start.kind {
        Kind::Resource(id) if id == ingresses() => "Ingress",
        Kind::Resource(id) if id == http_routes() => "HTTPRoute",
        _ => "Service",
    }
}

/// A chain with its heading only.
pub(super) fn empty_chain(start: &ObjectKey, headline: Vec<TextSegment>) -> WhyChain {
    WhyChain {
        start: start.clone(),
        header: WhyHeader {
            headline,
            ..WhyHeader::default()
        },
        lines: Vec::new(),
        others: None,
        live: None,
        updated: None,
        outcome: None,
        deleted: false,
        quiet: None,
        aside: None,
        notes: Vec::new(),
        facts: None,
        open: None,
        reveal_key: 0,
        json: false,
        nodes_open: false,
        copy: CopyChain::default(),
    }
}

/// A text of the catalog and the cluster values in it.
pub(super) struct Said {
    text: String,
    cluster: Vec<String>,
}

pub(super) fn say(catalog: &Catalog, key: &str, values: &[(&str, &str)]) -> Said {
    Said {
        text: catalog.text_with(key, values),
        cluster: values.iter().map(|(_, value)| value.to_string()).collect(),
    }
}

pub(super) fn say_count(catalog: &Catalog, key: &str, count: u32, values: &[(&str, &str)]) -> Said {
    Said {
        text: catalog.text_count(key, u64::from(count), values),
        cluster: values.iter().map(|(_, value)| value.to_string()).collect(),
    }
}

impl From<Said> for WhyNote {
    fn from(said: Said) -> WhyNote {
        WhyNote {
            text: said.text,
            cluster: said.cluster,
            command: None,
            service: None,
        }
    }
}

/// A text of the catalog and its values, before it is written: as one string (a note, the
/// copy) or as segments, its machine words in mono.
#[derive(Debug, Clone)]
pub(super) struct Words {
    pub(super) key: &'static str,
    count: Option<u32>,
    values: Vec<(&'static str, String)>,
    mono: Vec<&'static str>,
}

pub(super) fn words_of(key: &'static str) -> Words {
    Words {
        key,
        count: None,
        values: Vec::new(),
        mono: Vec::new(),
    }
}

pub(super) fn counted(key: &'static str, count: u32) -> Words {
    Words {
        count: Some(count),
        ..words_of(key)
    }
}

impl Words {
    pub(super) fn with(mut self, name: &'static str, value: impl Into<String>) -> Words {
        self.values.push((name, value.into()));
        self
    }

    /// A value in mono: a name, a machine word.
    pub(super) fn code(mut self, name: &'static str, value: &str) -> Words {
        self.mono.push(name);
        self.with(name, safe(value))
    }

    fn pairs(&self) -> Vec<(&str, &str)> {
        self.values
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect()
    }

    pub(super) fn text(&self, catalog: &Catalog) -> String {
        match self.count {
            Some(count) => catalog.text_count(self.key, u64::from(count), &self.pairs()),
            None => catalog.text_with(self.key, &self.pairs()),
        }
    }

    pub(super) fn segments(&self, catalog: &Catalog) -> Vec<TextSegment> {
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

    pub(super) fn said(&self, catalog: &Catalog) -> Said {
        match self.count {
            Some(count) => say_count(catalog, self.key, count, &self.pairs()),
            None => say(catalog, self.key, &self.pairs()),
        }
    }
}

/// Where a right is asked for.
#[derive(Debug, Clone, Copy)]
pub(super) enum Where<'a> {
    /// A kind that is in no namespace.
    Cluster,
    /// One namespace.
    Namespace(&'a str),
    /// Every namespace at once.
    Every,
}

impl<'a> Where<'a> {
    /// In `namespace`, else in none.
    pub(super) fn of(namespace: Option<&'a str>) -> Where<'a> {
        namespace.map_or(Where::Cluster, Where::Namespace)
    }
}

/// The note of a step that could not be read: the right that is missing and the command that
/// checks it on `context`, or why `step` failed. `None` for a step that was read, or never asked
/// for.
pub(super) fn unread_note(
    catalog: &Catalog,
    step: &str,
    read: &ChainRead,
    place: Where<'_>,
    context: Option<&str>,
) -> Option<WhyNote> {
    match read {
        ChainRead::Listed | ChainRead::Loading => None,
        ChainRead::Forbidden { verb, resource } => {
            let command = match place {
                Where::Namespace(namespace) => catalog.text_with(
                    kd_catalog::kinds::keys::FORBIDDEN_COMMAND_NAMESPACE,
                    &[
                        ("verb", verb),
                        ("resource", resource),
                        ("namespace", &safe(namespace)),
                    ],
                ),
                Where::Cluster => catalog.text_with(
                    kd_catalog::kinds::keys::FORBIDDEN_COMMAND,
                    &[("verb", verb), ("resource", resource)],
                ),
                Where::Every => catalog.text_with(
                    kd_catalog::kinds::keys::FORBIDDEN_COMMAND_EVERY_NAMESPACE,
                    &[("verb", verb), ("resource", resource)],
                ),
            };
            let values = [("verb", verb.as_str()), ("resource", resource.as_str())];
            Some(WhyNote {
                text: catalog.text_with(reach_keys::FORBIDDEN, &values),
                cluster: vec![resource.clone()],
                command: Some(with_context(command, context)),
                service: None,
            })
        }
        ChainRead::Failed { code } => {
            let values = [("step", step), ("code", code.as_str())];
            Some(WhyNote::plain(
                catalog.text_with(reach_keys::FAILED, &values),
            ))
        }
        ChainRead::Unavailable { resource } => Some(
            say(
                catalog,
                cert_keys::CHAIN_UNAVAILABLE,
                &[("resource", resource)],
            )
            .into(),
        ),
    }
}

/// `web`, `web +2`: the first name and how many more.
fn first_of(names: &[String], namespace: Option<&str>) -> Option<String> {
    let first = names.first()?;
    let mut text = match namespace {
        Some(namespace) => format!("{}/{}", safe(namespace), safe(first)),
        None => safe(first),
    };
    if names.len() > 1 {
        text.push_str(&format!(" +{}", names.len() - 1));
    }
    Some(text)
}

/// One node, a link of the way.
pub(super) fn link(id: u32, kind: &str, name: String, tone: Tone) -> WhyNode {
    WhyNode {
        id,
        kind: kind.to_string(),
        icon: NodeIcon::Kind,
        object: None,
        name,
        sentence: String::new(),
        state: None,
        state_parts: Vec::new(),
        tone,
        place: Place::Link,
        tags: Vec::new(),
        raw: None,
        absent: false,
        member: false,
        badge: None,
        cluster: Vec::new(),
    }
}

impl WhyNode {
    pub(super) fn with_state(mut self, parts: Vec<StatePart>) -> WhyNode {
        (self.state, self.state_parts) = state_of(parts);
        self
    }

    pub(super) fn with_sentence(mut self, said: Said) -> WhyNode {
        self.sentence = said.text;
        self.cluster.extend(said.cluster);
        self
    }

    pub(super) fn with_raw(mut self, head: &str, message: String) -> WhyNode {
        self.raw = (!message.is_empty()).then(|| WhyRaw {
            head: head.to_string(),
            message,
        });
        self
    }
}

/// `spec.ports` of a Service, one line per port (`http 80 → web/TCP`).
fn ports_text(service: &ServiceHop) -> String {
    let lines: Vec<String> = service
        .ports
        .iter()
        .map(|port| {
            let name = port.name.as_deref().filter(|name| !name.is_empty());
            let name = name.map(|name| format!("{name} ")).unwrap_or_default();
            safe(&format!(
                "{name}{} → {}/{}",
                port.port, port.target, port.protocol
            ))
        })
        .collect();
    lines.join("\n")
}

fn selects(service: &ServiceHop) -> bool {
    service.exists && service.backing == Backing::Selector
}

/// Whether what is broken is that no Pod answers behind the Service.
fn is_about_pods(found: &ReachBreak) -> bool {
    matches!(
        found.what,
        BreakKind::NoPodSelected
            | BreakKind::ScaledToZero { .. }
            | BreakKind::NoPodCreated { .. }
            | BreakKind::NoPodReady
    )
}

/// The way being drawn.
struct Way<'a> {
    catalog: &'a Catalog,
    reach: &'a Reach,
    events: &'a [DetailEvent],
    /// The context in use.
    context: Option<&'a str>,
    now: UnixMillis,
}

impl Way<'_> {
    fn chain(&self, expanded: bool, others_open: bool) -> WhyChain {
        let catalog = self.catalog;
        // A weak lead is never the cause: the whole way is drawn.
        let main = self.reach.breaks.first().filter(|found| {
            found.was_proven() || !matches!(found.gravity, BreakGravity::Attention)
        });
        let blocks = match main {
            Some(found) => self.broken(found),
            None => self.whole(),
        };
        let edge = |upper, lower| self.edge(main, upper, lower);
        let every = all_lines(&blocks, edge);
        let cause = every.iter().find_map(|line| match line {
            WhyLine::Node(node) if node.place == Place::Cause => Some(node.as_ref().clone()),
            _ => None,
        });
        let mut whole = empty_chain(&self.reach.start, self.headline(main));
        // An old list of Pods makes a cause less sure, not less serious.
        whole.header.gravity = cause.as_ref().and_then(|node| match main {
            Some(found) if found.was_proven() && found.gravity == BreakGravity::Critical => {
                Some(Gravity::Critical)
            }
            _ => gravity_of(node.tone),
        });
        whole.header.probable = main.is_some_and(|found| !found.certain);
        whole.header.cause = cause.as_ref().map(cause_text);
        whole.header.affected = main.and_then(|found| self.affected(found));
        whole.lines = adapter_lines(&blocks, expanded, edge);
        whole.others = self.others(main, others_open);
        whole.live = Some(Live {
            text: catalog.text_with(
                reach_keys::READ_AT,
                &[("time", &catalog.date_time(self.reach.read_at, self.now))],
            ),
            on: false,
        });
        whole.outcome = main.is_none().then(|| self.checked());
        whole.notes = self.notes(main);
        whole.facts = self.routes();
        whole.open = self.open(main, cause.as_ref());
        whole.reveal_key = reveal_key_of(&[
            &self.reach.start.name,
            &cause.as_ref().map(cause_text).unwrap_or_default(),
            &whole
                .header
                .headline
                .iter()
                .map(|segment| segment.text.as_str())
                .collect::<String>(),
        ]);
        whole.copy = summary_copy(catalog, &whole, &every, &[], self.context);
        whole
    }

    fn service(&self, found: &ReachBreak) -> Option<&ServiceHop> {
        self.reach.services.get(found.service?)
    }

    // ---------------------------------------------------------------- the words

    fn headline(&self, main: Option<&ReachBreak>) -> Vec<TextSegment> {
        let name = safe(&self.reach.start.name);
        match main {
            Some(found) => {
                let (key, values) = self.sentence(found);
                let values: Vec<(&str, &str)> = values
                    .iter()
                    .map(|(name, value)| (*name, value.as_str()))
                    .collect();
                let mono: Vec<&str> = values.iter().map(|(name, _)| *name).collect();
                segments(self.catalog, key, &values, &mono)
            }
            None => {
                let partly = self
                    .reach
                    .reads()
                    .any(|read| !matches!(read, ChainRead::Listed | ChainRead::Loading))
                    || self.untracked().is_some();
                let key = if partly {
                    reach_keys::FINE_PARTLY
                } else {
                    reach_keys::FINE
                };
                segments(self.catalog, key, &[("name", &name)], &["name"])
            }
        }
    }

    /// The key of the sentence of a break, and its values.
    fn sentence(&self, found: &ReachBreak) -> (&'static str, Vec<(&'static str, String)>) {
        let hop = self.service(found);
        let service = || {
            let name = hop.map_or(&self.reach.start.name, |hop| &hop.key.name);
            ("service", safe(name))
        };
        let name = || ("name", safe(&self.reach.start.name));
        let workload = |workload: &WorkloadHop| {
            let text = format!("{} {}", workload.kind_name, workload.key.name);
            ("workload", safe(&text))
        };
        match &found.what {
            BreakKind::ClassMissing { class } => {
                (reach_keys::CLASS_MISSING, vec![("class", safe(class))])
            }
            BreakKind::NoClass => (reach_keys::NO_CLASS, vec![name()]),
            BreakKind::NoIngressAddress => (reach_keys::NO_INGRESS_ADDRESS, vec![name()]),
            BreakKind::TlsSecretMissing { secret } => {
                (reach_keys::TLS_MISSING, vec![("secret", safe(secret))])
            }
            BreakKind::NoGateway
            | BreakKind::GatewayMissing
            | BreakKind::GatewayClassMissing { .. }
            | BreakKind::GatewayNotReady { .. }
            | BreakKind::ListenerNotReady { .. }
            | BreakKind::RouteNotAccepted { .. }
            | BreakKind::RouteUnanswered
            | BreakKind::BackendRefused { .. }
            | BreakKind::RulesLeftOut { .. }
            | BreakKind::NoBackend => self.gateway_sentence(found),
            BreakKind::NotGranted => {
                let namespace = hop.and_then(|hop| hop.key.namespace.as_deref());
                let namespace = safe(namespace.unwrap_or_default());
                (
                    reach_keys::NOT_GRANTED,
                    vec![("namespace", namespace), name(), service()],
                )
            }
            BreakKind::ServiceMissing => (reach_keys::SERVICE_MISSING, vec![service()]),
            BreakKind::PortMissing { port } => (
                reach_keys::PORT_MISSING,
                vec![service(), ("port", safe(port))],
            ),
            BreakKind::NoExternalAddress => (reach_keys::NO_ADDRESS, vec![service()]),
            BreakKind::NoPodSelected => (reach_keys::NO_POD, vec![service()]),
            BreakKind::ScaledToZero { workload: found } => {
                (reach_keys::SCALED, vec![service(), workload(found)])
            }
            BreakKind::NoPodCreated { workload: found } => {
                (reach_keys::NOT_CREATED, vec![service(), workload(found)])
            }
            BreakKind::NoPodReady => (reach_keys::NOT_READY, vec![service()]),
            BreakKind::TargetPortUnknown { target, .. } => (
                reach_keys::TARGET_UNKNOWN,
                vec![service(), ("target", safe(target))],
            ),
            BreakKind::TargetPortUndeclared { port, target } => (
                reach_keys::TARGET_UNDECLARED,
                vec![
                    ("port", port.to_string()),
                    service(),
                    ("target", safe(target)),
                    ("ports", hop.map(declared_text).unwrap_or_default()),
                ],
            ),
            BreakKind::NoEndpoint => (reach_keys::NO_ENDPOINT, vec![service()]),
        }
    }

    /// How many routes of the Ingress or of the HTTPRoute the break concerns.
    fn affected(&self, found: &ReachBreak) -> Option<String> {
        let (routes, more) = self.reach.routes()?;
        let to = |test: &dyn Fn(&RouteTo) -> bool| {
            let concerned = routes.iter().filter(|route| test(&route.to)).count();
            u32::try_from(concerned).unwrap_or(u32::MAX)
        };
        // The routes that are not listed may be about it too: no number is better than a
        // wrong one.
        let count = match (&found.what, self.service(found)) {
            (BreakKind::NoBackend, _) if more == 0 => to(&|to| *to == RouteTo::Nothing),
            (_, Some(hop)) if more == 0 => to(&|to| is_to(to, &hop.key)),
            (BreakKind::ClassMissing { .. }, _) => to(&|_| true).saturating_add(more),
            (_, None)
                if self.reach.route.is_some()
                    && found.what != BreakKind::NoBackend
                    && found.gravity == BreakGravity::Critical =>
            {
                to(&|_| true).saturating_add(more)
            }
            _ => 0,
        };
        (count > 0).then(|| {
            self.catalog
                .text_count(reach_keys::ROUTE_COUNT, u64::from(count), &[])
        })
    }

    /// The other breaks, "Autres pistes (n)".
    fn others(&self, main: Option<&ReachBreak>, open: bool) -> Option<OtherLeads> {
        let rows: Vec<OtherRow> = self
            .reach
            .breaks
            .iter()
            .enumerate()
            .skip(usize::from(main.is_some()))
            .map(|(index, found)| {
                let (key, values) = self.sentence(found);
                let values: Vec<(&str, &str)> = values
                    .iter()
                    .map(|(name, value)| (*name, value.as_str()))
                    .collect();
                let who = match (self.service(found), self.gateway(found)) {
                    (Some(hop), _) => ("Service", &hop.key),
                    (None, Some(hop)) => ("Gateway", &hop.key),
                    (None, None) => (start_kind(&self.reach.start), &self.reach.start),
                };
                OtherRow {
                    id: u32::try_from(index).unwrap_or(u32::MAX),
                    severity: match found.gravity {
                        BreakGravity::Critical if found.was_proven() => "crit",
                        _ => "warn",
                    },
                    sentence: self.catalog.text_with(key, &values),
                    who: Some((who.0.to_string(), safe(&qualified_key(who.1)))),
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

    /// "Checked: Ingress, Service, Pod…": the steps the cluster answered for, and that the
    /// app sent nothing to the Service.
    fn checked(&self) -> String {
        let read = |read: &ChainRead| *read == ChainRead::Listed;
        let any = |test: &dyn Fn(&ServiceHop) -> bool| self.reach.services.iter().any(test);
        let ingress = self.reach.ingress.as_ref();
        let gateways = || self.reach.route.iter().flat_map(|route| &route.gateways);
        let steps = [
            ("HTTPRoute", self.reach.route.is_some()),
            ("Gateway", gateways().any(|hop| read(&hop.read))),
            (
                "GatewayClass",
                gateways().any(|hop| hop.class_read.as_ref().is_some_and(read)),
            ),
            (
                "ReferenceGrant",
                any(&|hop| hop.grants_read.as_ref().is_some_and(read)),
            ),
            ("Ingress", ingress.is_some()),
            (
                "IngressClass",
                ingress.is_some_and(|hop| hop.class_read.as_ref().is_some_and(read)),
            ),
            (
                "Secret",
                ingress.is_some_and(|hop| hop.tls.iter().any(|tls| read(&tls.read))),
            ),
            ("Service", any(&|hop| read(&hop.read))),
            (
                "EndpointSlice",
                any(&|hop| hop.exists && read(&hop.slices.read)),
            ),
            ("Pod", any(&|hop| selects(hop) && read(&hop.pods.read))),
            (
                "NetworkPolicy",
                any(&|hop| selects(hop) && read(&hop.policies.read)),
            ),
        ];
        let list: Vec<&str> = steps
            .into_iter()
            .filter_map(|(kind, checked)| checked.then_some(kind))
            .collect();
        self.catalog
            .text_with(reach_keys::CHECKED, &[("list", &list.join(", "))])
    }

    // ---------------------------------------------------------------- the steps

    /// The steps from the cause to the start.
    fn broken(&self, found: &ReachBreak) -> Vec<Block> {
        let catalog = self.catalog;
        let one = |kind: BlockKind, node: WhyNode, said: Said| {
            vec![self.blamed(kind, node.with_sentence(said), found)]
        };
        let Some(hop) = self.service(found) else {
            if let Some(route) = &self.reach.route {
                return self.broken_at_the_gateway(found, route);
            }
            let namespace = self.reach.start.namespace.as_deref().unwrap_or_default();
            let mut blocks = match &found.what {
                BreakKind::ClassMissing { class } => one(
                    BlockKind::IngressClass,
                    self.missing(CLASS_ID, "IngressClass", safe(class)),
                    say(catalog, reach_keys::CLASS_MISSING_WHY, &[]),
                ),
                BreakKind::TlsSecretMissing { secret } => one(
                    BlockKind::TlsSecret,
                    self.missing(TLS_ID, "Secret", safe(&format!("{namespace}/{secret}"))),
                    say(catalog, reach_keys::TLS_MISSING_WHY, &[]),
                ),
                _ => return self.whole(),
            };
            blocks.extend(self.ingress());
            return blocks;
        };
        let namespace = safe(hop.key.namespace.as_deref().unwrap_or_default());
        let mut blocks = match &found.what {
            BreakKind::NotGranted => {
                let said = say(
                    catalog,
                    reach_keys::NOT_GRANTED_WHY,
                    &[("namespace", &namespace)],
                );
                // Its ports prove nothing here.
                let mut node = self.bare_service(hop);
                node.raw = None;
                one(BlockKind::Service, node, said)
            }
            BreakKind::ServiceMissing => {
                let said = say(
                    catalog,
                    reach_keys::SERVICE_MISSING_WHY,
                    &[("namespace", &namespace)],
                );
                one(BlockKind::Service, self.service_node(hop, SERVICE_ID), said)
            }
            BreakKind::PortMissing { .. } => one(
                BlockKind::Service,
                self.bare_service(hop),
                say(catalog, reach_keys::PORT_MISSING_WHY, &[]),
            ),
            BreakKind::NoExternalAddress => {
                let node = self.bare_service(hop).with_state(vec![part(
                    catalog.text(reach_keys::WITHOUT_ADDRESS),
                    Tone::Warning,
                )]);
                let node = match self.newest_warning() {
                    Some((head, message)) => node.with_raw(&head, message),
                    None => node,
                };
                one(
                    BlockKind::Service,
                    node,
                    say(catalog, reach_keys::NO_ADDRESS_WHY, &[]),
                )
            }
            BreakKind::NoPodSelected => one(
                BlockKind::Service,
                self.bare_service(hop)
                    .with_raw("spec.selector", safe(&hop.selector)),
                self.no_pod_said(hop),
            ),
            BreakKind::TargetPortUnknown { port, .. } => {
                let port = port.to_string();
                let said = if hop.pods.declared.is_empty() {
                    say(catalog, reach_keys::TARGET_NONE_WHY, &[("port", &port)])
                } else {
                    let ports = declared_text(hop);
                    say(
                        catalog,
                        reach_keys::TARGET_UNKNOWN_WHY,
                        &[("port", &port), ("ports", &ports)],
                    )
                };
                one(BlockKind::Service, self.bare_service(hop), said)
            }
            BreakKind::ScaledToZero { workload } => {
                let node = self
                    .workload_node(workload, Tone::Neutral)
                    .with_sentence(say(catalog, reach_keys::SCALED_WHY, &[]));
                let mut blocks = vec![Block::Node(BlockKind::Workload, Box::new(node))];
                blocks.push(self.service_block(hop));
                blocks
            }
            BreakKind::NoPodCreated { workload } => {
                let said = say_count(catalog, reach_keys::NOT_CREATED_WHY, workload.replicas, &[]);
                let mut blocks = one(
                    BlockKind::Workload,
                    self.workload_node(workload, Tone::Critical),
                    said,
                );
                blocks.push(self.service_block(hop));
                blocks
            }
            BreakKind::NoPodReady => {
                let mut nodes = self.pod_nodes(hop);
                if let Some(first) = nodes.first_mut() {
                    first.sentence = catalog.text(reach_keys::NOT_READY_WHY);
                    self.blame(first, found);
                }
                let mut blocks = self.pod_blocks(hop, nodes);
                blocks.extend(self.slice_block(hop));
                blocks.push(self.service_block(hop));
                blocks
            }
            BreakKind::NoEndpoint => {
                let mut blocks = one(
                    BlockKind::EndpointSlice,
                    self.slice_node(hop),
                    say(catalog, reach_keys::NO_ENDPOINT_WHY, &[]),
                );
                blocks.push(self.service_block(hop));
                blocks
            }
            // A lead about a port number, or a break of the Ingress itself.
            _ => return self.whole(),
        };
        blocks.extend(self.entry());
        blocks
    }

    /// What a request comes in through: the Ingress, or the HTTPRoute and its Gateways.
    fn entry(&self) -> Vec<Block> {
        let ingress = self.ingress();
        ingress.into_iter().chain(self.through_gateways()).collect()
    }

    /// An object that does not exist.
    fn missing(&self, id: u32, kind: &str, name: String) -> WhyNode {
        let state = self.catalog.text(reach_keys::MISSING);
        let mut node =
            link(id, kind, name, Tone::Critical).with_state(vec![part(state, Tone::Critical)]);
        node.absent = true;
        node
    }

    /// `node` as the cause.
    fn blamed(&self, kind: BlockKind, mut node: WhyNode, found: &ReachBreak) -> Block {
        self.blame(&mut node, found);
        Block::Node(kind, Box::new(node))
    }

    /// The whole way: the Pods, the EndpointSlice and the Service, then the Ingress or the
    /// HTTPRoute; several Services stand side by side, without what is behind.
    fn whole(&self) -> Vec<Block> {
        let mut blocks = match self.reach.services.as_slice() {
            [hop] => {
                let mut blocks = Vec::new();
                if selects(hop) && hop.pods.read == ChainRead::Listed {
                    blocks.extend(self.pod_blocks(hop, self.pod_nodes(hop)));
                }
                if hop.exists {
                    blocks.extend(self.slice_block(hop));
                }
                blocks.push(self.service_block(hop));
                blocks
            }
            services => {
                let mut nodes: Vec<WhyNode> = services
                    .iter()
                    .map(|hop| {
                        let name = qualified_key(&hop.key);
                        self.service_node(hop, stable_id(NAMED_ID, &["Service", &name]))
                    })
                    .collect();
                unique_ids(&mut nodes, &[]);
                let summary = |count| {
                    self.catalog
                        .text_count(reach_keys::MORE_SERVICES, count, &[])
                };
                sibling_blocks(
                    BlockKind::Service,
                    nodes,
                    0,
                    self.reach.more_services,
                    summary,
                )
            }
        };
        blocks.extend(self.entry());
        blocks
    }

    /// Makes `node` the cause, sure or probable, as bad as its break.
    fn blame(&self, node: &mut WhyNode, found: &ReachBreak) {
        let tone = match (found.certain, found.gravity) {
            (false, _) => Tone::Probable,
            (true, BreakGravity::Critical) => Tone::Critical,
            (true, _) => Tone::Warning,
        };
        node.tone = tone;
        // Pods that are ready stay so, under a Service whose port is wrong.
        for part in &mut node.state_parts {
            if part.tone != Tone::Good {
                part.tone = tone;
            }
        }
        mark_cause(self.catalog, node, None);
        if !found.certain
            && let Some(tag) = node.tags.first_mut()
        {
            *tag = WhyTag {
                class: "prob",
                text: self.catalog.text(why_keys::PROBABLE_CAUSE),
            };
        }
    }

    /// The name of the edge between two steps, the lower one pointing at the upper one.
    fn edge(
        &self,
        main: Option<&ReachBreak>,
        upper: BlockKind,
        lower: BlockKind,
    ) -> Option<(String, bool)> {
        let text = |key: &str| Some((self.catalog.text(key), true));
        match (upper, lower) {
            (BlockKind::IngressClass, BlockKind::Ingress) => text(reach_keys::EDGE_CLASS),
            (BlockKind::TlsSecret, BlockKind::Ingress) => Some(("TLS".to_string(), true)),
            (BlockKind::Service, BlockKind::Ingress | BlockKind::HttpRoute) => {
                let hop = match (main, self.reach.services.as_slice()) {
                    (Some(found), _) => self.service(found),
                    (None, [hop]) => Some(hop),
                    (None, _) => None,
                };
                let missing = main.and_then(|found| match &found.what {
                    BreakKind::PortMissing { port } => Some(port),
                    _ => None,
                });
                let asked = hop.and_then(|hop| match hop.asked.as_slice() {
                    [port] => Some(port),
                    _ => None,
                });
                match missing.or(asked) {
                    Some(port) => Some((
                        self.catalog
                            .text_with(reach_keys::EDGE_SENDS_PORT, &[("port", &safe(port))]),
                        true,
                    )),
                    None => text(reach_keys::EDGE_SENDS),
                }
            }
            (BlockKind::EndpointSlice, BlockKind::Service) => text(reach_keys::EDGE_ADDRESSES),
            (BlockKind::Pod, BlockKind::EndpointSlice) => text(reach_keys::EDGE_POINTS),
            (BlockKind::Pod, BlockKind::Service) => text(reach_keys::EDGE_SELECTS),
            (BlockKind::Workload, BlockKind::Service) => text(reach_keys::EDGE_SELECTS_OF),
            _ => self.gateway_edge(main, upper, lower),
        }
    }

    /// The Ingress the way starts from.
    fn ingress(&self) -> Option<Block> {
        let ingress = self.reach.ingress.as_ref()?;
        let start = &self.reach.start;
        let mut node = link(
            INGRESS_ID,
            "Ingress",
            safe(&qualified_key(start)),
            Tone::Neutral,
        );
        if ingress.addresses.is_empty() {
            node = node.with_state(vec![part(
                self.catalog.text(reach_keys::WITHOUT_ADDRESS),
                Tone::Neutral,
            )]);
        }
        if let Some(said) = self.class_said(ingress) {
            node = node.with_sentence(said);
        }
        node = node.with_raw("status.loadBalancer", safe(&ingress.addresses));
        node.object = Some(start.clone());
        node.place = Place::Start;
        node.tags = vec![start_tag(self.catalog)];
        Some(Block::Node(BlockKind::Ingress, Box::new(node)))
    }

    fn class_said(&self, ingress: &IngressHop) -> Option<Said> {
        let (key, class) = match (&ingress.class, &ingress.default_class) {
            (Some(class), _) => (reach_keys::CLASS, class),
            (None, Some(class)) => (reach_keys::CLASS_DEFAULT, class),
            (None, None) => return None,
        };
        Some(say(self.catalog, key, &[("class", &safe(class))]))
    }

    fn service_block(&self, hop: &ServiceHop) -> Block {
        Block::Node(
            BlockKind::Service,
            Box::new(self.service_node(hop, SERVICE_ID)),
        )
    }

    /// A Service that is the cause, for a sentence of its own.
    fn bare_service(&self, hop: &ServiceHop) -> WhyNode {
        let mut node = self.service_node(hop, SERVICE_ID);
        node.sentence.clear();
        node.cluster.clear();
        node
    }

    fn service_node(&self, hop: &ServiceHop, id: u32) -> WhyNode {
        let catalog = self.catalog;
        let mut node = link(id, "Service", safe(&qualified_key(&hop.key)), Tone::Neutral);
        if hop.key == self.reach.start {
            node.place = Place::Start;
            node.tags = vec![start_tag(catalog)];
        }
        if !hop.exists {
            return self.not_there(node, &hop.read);
        }
        node.object = Some(hop.key.clone());
        let pods = &hop.pods;
        if hop.idle {
            // Nothing is sent to it: whatever its Pods do, nothing is wrong.
            node = node.with_state(vec![part(catalog.text(reach_keys::IDLE), Tone::Neutral)]);
        } else if selects(hop) && pods.read == ChainRead::Listed {
            node.tone = match pods.ready {
                // The EndpointSlices, which were just read, say otherwise.
                0 if hop.slices.ready > 0 || self.at_zero(hop) => Tone::Neutral,
                0 if hop.publishes_not_ready => Tone::Warning,
                0 => Tone::Critical,
                ready if ready < pods.selected => Tone::Warning,
                _ => Tone::Good,
            };
            if pods.selected > 0 {
                let state = catalog.text_count(
                    reach_keys::PODS_READY,
                    u64::from(pods.ready),
                    &[("pods", &catalog.count(u64::from(pods.selected)))],
                );
                let tone = node.tone;
                node = node.with_state(vec![part(state, tone)]);
            }
        }
        let said = match &hop.backing {
            Backing::Selector => say(
                catalog,
                reach_keys::SELECTS,
                &[("selector", &safe(&hop.selector))],
            ),
            Backing::Manual => say(catalog, reach_keys::NO_SELECTOR, &[]),
            Backing::ExternalName { host } => {
                say(catalog, reach_keys::EXTERNAL_NAME, &[("host", &safe(host))])
            }
        };
        node.with_sentence(said)
            .with_raw("spec.ports", ports_text(hop))
    }

    /// `node` for an object that does not exist, or that could not be read.
    fn not_there(&self, mut node: WhyNode, read: &ChainRead) -> WhyNode {
        let (key, tone) = match read {
            ChainRead::Listed => (reach_keys::MISSING, Tone::Critical),
            ChainRead::Forbidden { .. } => (why_keys::READ_FORBIDDEN, Tone::Probable),
            ChainRead::Unavailable { .. } => (why_keys::READ_UNAVAILABLE, Tone::Probable),
            ChainRead::Loading => (why_keys::READ_LOADING, Tone::Probable),
            ChainRead::Failed { .. } => (why_keys::READ_FAILED, Tone::Probable),
        };
        node.absent = true;
        node.tone = tone;
        node.with_state(vec![part(self.catalog.text(key), tone)])
    }

    /// The workload behind `hop` is at 0: a choice, nothing red about it.
    fn at_zero(&self, hop: &ServiceHop) -> bool {
        self.reach.breaks.iter().any(|found| {
            matches!(found.what, BreakKind::ScaledToZero { .. })
                && self
                    .service(found)
                    .is_some_and(|other| other.key == hop.key)
        })
    }

    /// The EndpointSlice of a Service, once read: `None` when it proves nothing.
    fn slice_block(&self, hop: &ServiceHop) -> Option<Block> {
        let known = hop.slices.read == ChainRead::Listed && !hop.slices.names.is_empty();
        known.then(|| Block::Node(BlockKind::EndpointSlice, Box::new(self.slice_node(hop))))
    }

    fn slice_node(&self, hop: &ServiceHop) -> WhyNode {
        let catalog = self.catalog;
        let slices = &hop.slices;
        let namespace = hop.key.namespace.as_deref();
        let Some(name) = first_of(&slices.names, namespace) else {
            let mut node =
                link(SLICE_ID, "EndpointSlice", "—".to_string(), Tone::Critical).with_state(vec![
                    part(catalog.text(reach_keys::MISSING), Tone::Critical),
                ]);
            node.absent = true;
            return node;
        };
        let tone = if slices.ready == 0 {
            Tone::Critical
        } else {
            Tone::Good
        };
        let mut node = link(SLICE_ID, "EndpointSlice", name, tone);
        node.object = slices.names.first().map(|name| ObjectKey {
            kind: Kind::Resource(endpoint_slices()),
            namespace: hop.key.namespace.clone(),
            name: name.clone(),
        });
        let mut said = say(
            catalog,
            reach_keys::ADDRESSES,
            &[
                ("ready", &slices.ready.to_string()),
                ("not_ready", &slices.not_ready.to_string()),
            ],
        );
        said.cluster.clear();
        node.with_sentence(said)
    }

    fn workload_node(&self, workload: &WorkloadHop, tone: Tone) -> WhyNode {
        let mut node = link(
            WORKLOAD_ID,
            &workload.kind_name,
            safe(&qualified_key(&workload.key)),
            tone,
        );
        node.object = Some(workload.key.clone());
        let replicas = u64::from(workload.replicas);
        let state = self.catalog.text_count(reach_keys::REPLICAS, replicas, &[]);
        node.with_state(vec![part(state, tone)])
    }

    /// The Pods of a Service, those that are not ready first.
    fn pod_nodes(&self, hop: &ServiceHop) -> Vec<WhyNode> {
        let not_ready = hop.pods.not_ready.iter().map(|pod| self.waiting_pod(pod));
        let ready = hop.pods.ready_pods.iter().map(|key| {
            let mut node = pod_node(key, Tone::Good);
            node = node.with_state(vec![part(self.catalog.text(reach_keys::READY), Tone::Good)]);
            node
        });
        let mut nodes: Vec<WhyNode> = not_ready.chain(ready).collect();
        unique_ids(&mut nodes, &[]);
        nodes
    }

    fn waiting_pod(&self, pod: &PodHop) -> WhyNode {
        let tone = match step_tone(pod.severity) {
            Tone::Good => Tone::Warning,
            tone => tone,
        };
        let mut parts = vec![part(safe(&pod.status), tone)];
        // "Running" alone would read as fine.
        if pod.status == "Running" {
            parts.push(part(self.catalog.text(cert_keys::READY_FALSE), tone));
        }
        let mut node = pod_node(&pod.key, tone).with_state(parts);
        node.cluster.push(safe(&pod.status));
        node
    }

    fn pod_blocks(&self, hop: &ServiceHop, nodes: Vec<WhyNode>) -> Vec<Block> {
        let named = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
        let extra = hop.pods.selected.saturating_sub(named);
        let summary = |count| self.catalog.text_count(reach_keys::MORE_PODS, count, &[]);
        sibling_blocks(BlockKind::Pod, nodes, 0, extra, summary)
    }

    /// Why no Pod is selected: the label that differs, or how many Pods there are.
    fn no_pod_said(&self, hop: &ServiceHop) -> Said {
        let catalog = self.catalog;
        let Some(near) = &hop.pods.near else {
            let namespace = safe(hop.key.namespace.as_deref().unwrap_or_default());
            return match hop.pods.in_namespace {
                0 => say(
                    catalog,
                    reach_keys::NAMESPACE_EMPTY,
                    &[("namespace", &namespace)],
                ),
                count => say_count(catalog, reach_keys::NO_POD_WHY, count, &[]),
            };
        };
        let pods = pods_text(near);
        let label = safe(&near.label);
        let wanted = safe(&near.wanted);
        let Some(found) = near.found.as_deref().map(safe) else {
            return say_count(
                catalog,
                reach_keys::NEAR_WITHOUT,
                near.count,
                &[("label", &label), ("pods", &pods)],
            );
        };
        // A selector of one label has no other label a Pod could have.
        let key = if hop.selector.contains(',') {
            reach_keys::NEAR
        } else {
            reach_keys::NEAR_ALIKE
        };
        let values = [
            ("label", label.as_str()),
            ("found", &found),
            ("wanted", &wanted),
            ("pods", &pods),
        ];
        let mut said = say_count(catalog, key, near.count, &values);
        // `tier=back` is one value in the copy.
        said.cluster.push(format!("{label}={found}"));
        said
    }

    /// The newest Warning Event of the detail: its reason with its time, its message.
    fn newest_warning(&self) -> Option<(String, String)> {
        let event = self
            .events
            .iter()
            .find(|event| event.event_type == DetailEventType::Warning)?;
        let reason = safe(event.reason.as_deref().unwrap_or("Warning"));
        let head = match event.last_at {
            Some(at) => self.catalog.text_with(
                keys::CHAIN_STATE_AT,
                &[
                    ("state", &reason),
                    ("time", &self.catalog.date_time(at, self.now)),
                ],
            ),
            None => reason,
        };
        Some((head, safe(event.message.as_deref()?)))
    }

    // ---------------------------------------------------------------- what follows

    /// The Service whose Pods the app does not follow.
    fn untracked(&self) -> Option<&ServiceHop> {
        self.reach
            .services
            .iter()
            .find(|hop| selects(hop) && hop.pods.read == ChainRead::Loading)
    }

    fn notes(&self, main: Option<&ReachBreak>) -> Vec<WhyNote> {
        let catalog = self.catalog;
        let mut notes: Vec<WhyNote> = Vec::new();
        // What is special about the Service drawn; with several of them each one says it on
        // its own page.
        let hop = match (main, self.reach.services.as_slice()) {
            (Some(found), _) => self.service(found),
            (None, [hop]) => Some(hop),
            (None, _) => None,
        };
        if let Some(hop) = hop.filter(|hop| hop.exists) {
            notes.extend(self.service_notes(hop));
        }
        // Nothing rests on that list where the EndpointSlices prove what is wrong with the Pods.
        let is_proven = |index: usize| {
            let breaks = self.reach.breaks.iter();
            let mut breaks = breaks.filter(|found| found.service == Some(index));
            breaks
                .clone()
                .any(|found| found.certain && is_about_pods(found))
                && breaks.all(|found| found.certain)
        };
        let stale = |(index, hop): (usize, &ServiceHop)| {
            selects(hop)
                && hop.pods.read == ChainRead::Listed
                && !hop.pods.live
                && !is_proven(index)
        };
        if self.reach.services.iter().enumerate().any(stale) {
            notes.push(WhyNote::plain(catalog.text(reach_keys::PODS_STALE)));
        }
        if let Some(hop) = self.untracked() {
            let namespace = safe(hop.key.namespace.as_deref().unwrap_or_default());
            notes.push(
                say(
                    catalog,
                    reach_keys::PODS_UNTRACKED,
                    &[("namespace", &namespace)],
                )
                .into(),
            );
        }
        // Each step that could not be read, once: the Services of an Ingress miss the same
        // rights.
        for note in self.unread() {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        if self.reach.more_services > 0 {
            let more = self.reach.more_services;
            notes.push(say_count(catalog, reach_keys::NOT_FOLLOWED, more, &[]).into());
        }
        notes.extend(self.gateway_notes());
        if let Some((_, more)) = self.reach.routes()
            && more > 0
        {
            notes.push(say_count(catalog, reach_keys::MORE_ROUTES, more, &[]).into());
        }
        notes
    }

    fn service_notes(&self, hop: &ServiceHop) -> Vec<WhyNote> {
        let catalog = self.catalog;
        let mut notes: Vec<WhyNote> = Vec::new();
        let plain = |key: &str| WhyNote::plain(catalog.text(key));
        let pods = &hop.pods;
        if hop.publishes_not_ready {
            notes.push(plain(reach_keys::PUBLISHES));
        } else if pods.ready > 0 && pods.ready < pods.selected {
            notes.push(WhyNote::plain(catalog.text_with(
                reach_keys::PARTLY_READY,
                &[
                    ("ready", &pods.ready.to_string()),
                    ("pods", &pods.selected.to_string()),
                ],
            )));
        }
        if hop.headless {
            notes.push(plain(reach_keys::HEADLESS));
        }
        if pods.ended > 0 {
            notes.push(say_count(catalog, reach_keys::ENDED, pods.ended, &[]).into());
        }
        if !hop.policies.names.is_empty() {
            let mut names = safe(&hop.policies.names.join(", "));
            if hop.policies.more > 0 {
                names.push_str(&format!(" +{}", hop.policies.more));
            }
            // Who may come in through them has a page of its own.
            notes.push(WhyNote {
                service: Some(hop.key.clone()),
                ..WhyNote::from(say(catalog, reach_keys::POLICIES, &[("names", &names)]))
            });
        }
        notes
    }

    /// The steps that could not be read, in the order of the way.
    fn unread(&self) -> Vec<WhyNote> {
        let note = |step: &str, read: &ChainRead, place: Where<'_>| {
            unread_note(self.catalog, step, read, place, self.context)
        };
        let place = Where::of(self.reach.start.namespace.as_deref());
        let mut notes: Vec<Option<WhyNote>> = self.unread_gateways();
        if let Some(ingress) = &self.reach.ingress {
            if let Some(read) = &ingress.class_read {
                notes.push(note("IngressClass", read, Where::Cluster));
            }
            for tls in &ingress.tls {
                notes.push(note("Secret", &tls.read, place));
            }
        }
        for hop in &self.reach.services {
            let place = Where::of(hop.key.namespace.as_deref());
            if let Some(read) = &hop.grants_read {
                notes.push(note("ReferenceGrant", read, place));
            }
            notes.push(note("Service", &hop.read, place));
            if !hop.exists {
                continue;
            }
            notes.push(note("EndpointSlice", &hop.slices.read, place));
            if selects(hop) {
                notes.push(note("Pod", &hop.pods.read, place));
                notes.push(note("NetworkPolicy", &hop.policies.read, place));
            }
            if let Some(read) = &hop.workloads_read {
                notes.push(note("Deployment, StatefulSet", read, place));
            }
        }
        notes.into_iter().flatten().collect()
    }

    /// The routes of the Ingress or of the HTTPRoute: what comes in, and where it goes.
    fn routes(&self) -> Option<Facts> {
        let (routes, _) = self.reach.routes()?;
        let rows: Vec<(String, String, bool)> = routes
            .iter()
            .map(|route| {
                let (to, mono) = self.route_to(&route.to);
                (safe(&route.from), to, mono)
            })
            .collect();
        (!rows.is_empty()).then(|| Facts {
            title: self.catalog.text(reach_keys::ROUTES),
            rows,
        })
    }

    /// Where a route goes, and whether that is only a name of the cluster.
    fn route_to(&self, to: &RouteTo) -> (String, bool) {
        let catalog = self.catalog;
        match to {
            RouteTo::Service {
                namespace,
                name,
                port,
                weight,
            } => {
                let mut text = String::new();
                if self.reach.start.namespace.as_deref() != Some(namespace.as_str()) {
                    text.push_str(&format!("{namespace}/"));
                }
                text.push_str(name);
                if let Some(port) = port {
                    text.push_str(&format!(":{port}"));
                }
                let text = safe(&text);
                match weight {
                    Some(weight) => {
                        let values = [("to", text.as_str()), ("weight", &weight.to_string())];
                        (catalog.text_with(reach_keys::WEIGHT, &values), true)
                    }
                    None => (text, true),
                }
            }
            RouteTo::Other { name: Some(name) } => {
                let name = safe(name);
                let text = catalog.text_with(reach_keys::OTHER_BACKEND, &[("name", &name)]);
                (text, true)
            }
            RouteTo::Other { name: None } => (catalog.text(reach_keys::RESOURCE_BACKEND), false),
            RouteTo::Redirect => (catalog.text(reach_keys::REDIRECT), false),
            RouteTo::Nothing => (catalog.text(reach_keys::WITHOUT_BACKEND), false),
        }
    }

    /// "Open <kind> ↵": the cause when it exists, the workload somebody scaled to 0, else the
    /// next step of an Ingress or of an HTTPRoute.
    fn open(&self, main: Option<&ReachBreak>, cause: Option<&WhyNode>) -> Option<OpenAction> {
        let (kind, target) = match (main.map(|found| &found.what), cause) {
            (Some(BreakKind::ScaledToZero { workload }), _) => {
                (workload.kind_name.as_str(), workload.key.clone())
            }
            (Some(BreakKind::ClassMissing { .. }), _) => return None,
            (Some(_), Some(cause)) => (cause.kind.as_str(), cause.object.clone()?),
            _ if self.reach.routes().is_some() => {
                let hop = self.reach.services.iter().find(|hop| hop.exists)?;
                ("Service", hop.key.clone())
            }
            _ => return None,
        };
        let label = self.catalog.open_kind(&safe(kind));
        Some(OpenAction { label, target })
    }
}

/// Whether a route goes to `service`.
fn is_to(to: &RouteTo, service: &ObjectKey) -> bool {
    matches!(to, RouteTo::Service { namespace, name, .. }
        if *name == service.name && service.namespace.as_deref() == Some(namespace.as_str()))
}

fn pod_node(key: &ObjectKey, tone: Tone) -> WhyNode {
    let id = stable_id(NAMED_ID, &["Pod", &key.name]);
    let mut node = link(id, "Pod", safe(&qualified_key(key)), tone);
    node.object = Some(key.clone());
    node
}

/// The ports the selected Pods declare.
fn declared_text(hop: &ServiceHop) -> String {
    safe(&hop.pods.declared.join(", "))
}

/// The names of the Pods that almost match, the first ones only.
fn pods_text(near: &NearHop) -> String {
    let names: Vec<&str> = near
        .pods
        .iter()
        .take(NAMED_PODS)
        .map(|pod| pod.name.as_str())
        .collect();
    let mut text = safe(&names.join(", "));
    let more = usize::try_from(near.count)
        .unwrap_or(usize::MAX)
        .saturating_sub(names.len());
    if more > 0 {
        text.push_str(&format!(" +{more}"));
    }
    text
}

#[cfg(test)]
mod tests;
