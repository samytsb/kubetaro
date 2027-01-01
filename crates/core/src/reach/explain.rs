//! Where a request stops, from what was read and the Pods the engine watches. See the
//! rules of [`super`].

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use kd_api::freshness::Freshness;
use kd_api::reach::{
    Backing, BreakGravity, BreakKind, MAX_PODS, MAX_POLICIES, NearHop, PodHop, PodsHop,
    PoliciesHop, PortHop, Reach, ReachBreak, ServiceHop, SlicesHop, WorkloadHop,
};
use kd_api::resources::cert_manager::ChainRead;
use kd_api::time::UnixMillis;
use kd_api::{Code, Kind, ObjectKey};

use super::gateway_breaks::{backend_breaks, route_breaks};
use super::read::{
    IngressFacts, ReachFacts, ServiceFacts, ServiceRead, SliceFacts, SpaceFacts, SpaceWorkloads,
    WorkloadFacts, forbidden,
};
use crate::model::pod::ContainerPort;
use crate::model::pod_status::display_status;
use crate::model::{FirstList, Pod, State};

/// The way of a request and its breaks, the one where it stops first.
///
/// `workloads`: what [`super::read_workloads`] said, when [`needs_workloads`] asked for it.
pub fn explain(
    facts: &ReachFacts,
    workloads: Option<&WorkloadFacts>,
    state: &State,
    now: UnixMillis,
) -> Reach {
    let mut breaks = facts.ingress.as_ref().map_or_else(Vec::new, ingress_breaks);
    breaks.extend(facts.route.iter().flat_map(route_breaks));
    let mut services = Vec::new();
    for (index, service) in facts.services.iter().enumerate() {
        let (mut hop, mut kinds) = match &service.step {
            Err(read) => (unread(service, read.clone(), false), Vec::new()),
            Ok(None) => (
                unread(service, ChainRead::Listed, false),
                vec![certain(BreakKind::ServiceMissing, BreakGravity::Critical)],
            ),
            Ok(Some(found)) => {
                let view = ServiceView::new(facts, service, found, workloads, state);
                let kinds = view.breaks();
                (view.hop, kinds)
            }
        };
        if let Some(grants) = facts
            .space(&service.key)
            .and_then(|space| space.grants.as_ref())
        {
            hop.grants_read = Some(match grants {
                Ok(_) => ChainRead::Listed,
                Err(read) => read.clone(),
            });
            if facts.is_not_granted(&service.key) {
                // The Gateway stops the request before the Service.
                kinds.insert(0, certain(BreakKind::NotGranted, BreakGravity::Critical));
            }
        }
        breaks.extend(kinds.into_iter().map(|found| ReachBreak {
            service: Some(index),
            // Nothing is sent to it: nothing that is wrong there stops a request.
            ..if service.idle {
                lead(found.what)
            } else {
                found
            }
        }));
        services.push(hop);
    }
    if let Some(route) = &facts.route {
        breaks.extend(backend_breaks(route, &services, &breaks));
    }
    // A stable sort: the order of the way stays among equals.
    breaks.sort_by_key(rank);
    Reach {
        start: facts.start.clone(),
        read_at: now,
        ingress: facts.ingress.as_ref().map(|ingress| ingress.hop.clone()),
        route: facts.route.as_ref().map(|route| route.hop.clone()),
        services,
        more_services: facts.more_services,
        breaks,
    }
}

/// The namespaces whose workloads have to be read: a selector matches no Pod there, and
/// nothing says yet whether somebody scaled their workload to 0. Empty: none.
pub fn needs_workloads(facts: &ReachFacts, state: &State) -> Vec<String> {
    let empty = facts.selecting().filter(|(service, found)| {
        let pods = pods_hop(&service.key, &found.selector, state).0;
        pods.read == ChainRead::Listed
            && pods.selected == 0
            && facts
                .slices_of(&service.key)
                .is_none_or(|slices| slices.ready() == 0)
    });
    let namespaces: BTreeSet<String> = empty
        .filter_map(|(service, _)| service.key.namespace.clone())
        .collect();
    namespaces.into_iter().collect()
}

/// A mark of the Pods behind the Services: it changes when they do, and the way is then
/// worth reading again.
pub fn pods_mark(facts: &ReachFacts, state: &State) -> u64 {
    let mut hasher = DefaultHasher::new();
    for (service, found) in facts.selecting() {
        let pods = pods_hop(&service.key, &found.selector, state).0;
        // Not the number of Pods of the namespace: those of others come and go.
        (pods.live, pods.selected, pods.ready, pods.ended).hash(&mut hasher);
        std::mem::discriminant(&pods.read).hash(&mut hasher);
        (&pods.ready_pods, &pods.declared).hash(&mut hasher);
        for pod in &pods.not_ready {
            (&pod.key, &pod.status).hash(&mut hasher);
        }
        if let Some(near) = &pods.near {
            (&near.label, &near.found, &near.pods).hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Certain before leads, what stops a request before what bothers it, a workload scaled to 0
/// on purpose after what is wrong.
fn rank(found: &ReachBreak) -> u8 {
    match (found.gravity, found.was_proven()) {
        (BreakGravity::Critical, true) => 0,
        (BreakGravity::Critical, false) => 1,
        (BreakGravity::Attention, true) => 2,
        (BreakGravity::Expected, _) => 3,
        (BreakGravity::Attention, false) => 4,
    }
}

pub(super) fn found(what: BreakKind, gravity: BreakGravity, certain: bool) -> ReachBreak {
    ReachBreak {
        what,
        gravity,
        certain,
        dated: false,
        service: None,
        gateway: None,
    }
}

pub(super) fn certain(what: BreakKind, gravity: BreakGravity) -> ReachBreak {
    found(what, gravity, true)
}

/// What a list of Pods says, `proven` when it is live or when something just read says it too.
fn listed(what: BreakKind, gravity: BreakGravity, proven: bool) -> ReachBreak {
    ReachBreak {
        dated: !proven,
        ..found(what, gravity, proven)
    }
}

pub(super) fn lead(what: BreakKind) -> ReachBreak {
    found(what, BreakGravity::Attention, false)
}

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn ingress_breaks(ingress: &IngressFacts) -> Vec<ReachBreak> {
    let hop = &ingress.hop;
    let mut breaks = Vec::new();
    match &hop.class {
        Some(class) if ingress.class_missing => breaks.push(certain(
            BreakKind::ClassMissing {
                class: class.clone(),
            },
            BreakGravity::Critical,
        )),
        // A controller may still take the Ingresses without a class: a lead.
        None if hop.class_read == Some(ChainRead::Listed) && hop.default_class.is_none() => {
            breaks.push(lead(BreakKind::NoClass));
        }
        // Some controllers never write an address: a lead.
        _ if hop.addresses.is_empty() => breaks.push(lead(BreakKind::NoIngressAddress)),
        _ => {}
    }
    for tls in &hop.tls {
        if tls.read == ChainRead::Listed && !tls.exists {
            let what = BreakKind::TlsSecretMissing {
                secret: tls.secret.clone(),
            };
            breaks.push(certain(what, BreakGravity::Attention));
        }
    }
    breaks
}

impl ReachFacts {
    /// The Services that send to the Pods their selector matches.
    fn selecting(&self) -> impl Iterator<Item = (&ServiceRead, &ServiceFacts)> {
        self.services
            .iter()
            .filter_map(|service| match &service.step {
                Ok(Some(found)) if found.selects() => Some((service, found)),
                _ => None,
            })
    }

    /// What was read in the namespace of `service`.
    fn space(&self, service: &ObjectKey) -> Option<&SpaceFacts> {
        self.spaces.get(service.namespace.as_deref()?)
    }

    /// The addresses of a Service; `None` when nothing can be concluded from them.
    fn slices_of(&self, service: &ObjectKey) -> Option<SliceFacts> {
        let (slices, cut) = self.space(service)?.slices.as_ref().ok()?;
        match slices.get(&service.name) {
            Some(found) => Some(found.clone()),
            // None in a list that was cut proves nothing.
            None => (!cut).then(SliceFacts::default),
        }
    }

    /// Whether the ReferenceGrants of the namespace of `service` were read, and none lets the
    /// HTTPRoute use it.
    fn is_not_granted(&self, service: &ObjectKey) -> bool {
        let grants = self.space(service).and_then(|space| space.grants.as_ref());
        let Some(Ok((grants, cut))) = grants else {
            return false;
        };
        let from = self.start.namespace.as_deref().unwrap_or_default();
        !cut && !grants.iter().any(|grant| grant.allows(from, &service.name))
    }
}

impl ServiceFacts {
    fn selects(&self) -> bool {
        self.external_name.is_none() && !self.selector.is_empty()
    }
}

impl SliceFacts {
    fn ready(&self) -> u32 {
        count(self.targets.values().filter(|ready| **ready).count())
    }
}

fn unread(service: &ServiceRead, read: ChainRead, exists: bool) -> ServiceHop {
    ServiceHop {
        asked: service.asked.clone(),
        idle: service.idle,
        exists,
        ..ServiceHop::unread(service.key.clone(), read)
    }
}

/// One Service that exists, with what its breaks are decided on.
struct ServiceView {
    hop: ServiceHop,
    /// A request comes in through an Ingress or a Gateway.
    from_outside: bool,
    pending_address: bool,
    /// Its addresses; `None` when they prove nothing.
    slices: Option<SliceFacts>,
    /// The workload whose Pods it selects, when it selects no Pod.
    workload: Option<WorkloadHop>,
}

impl ServiceView {
    fn new(
        facts: &ReachFacts,
        service: &ServiceRead,
        found: &ServiceFacts,
        workloads: Option<&WorkloadFacts>,
        state: &State,
    ) -> ServiceView {
        let backing = match &found.external_name {
            Some(host) => Backing::ExternalName { host: host.clone() },
            None if found.selector.is_empty() => Backing::Manual,
            None => Backing::Selector,
        };
        let (pods, selected) = if found.selects() {
            pods_hop(&service.key, &found.selector, state)
        } else {
            (PodsHop::default(), Vec::new())
        };
        let ports = found
            .ports
            .iter()
            .map(|port| PortHop {
                declared_by: count(selected.iter().filter(|pod| declares(pod, port)).count()),
                ..port.clone()
            })
            .collect();
        let space = facts.space(&service.key);
        let slices = facts.slices_of(&service.key);
        let slices_hop = SlicesHop {
            read: match space.map(|space| &space.slices) {
                Some(Ok(_)) => ChainRead::Listed,
                Some(Err(read)) => read.clone(),
                None => ChainRead::Loading,
            },
            names: slices
                .as_ref()
                .map(|slices| slices.names.clone())
                .unwrap_or_default(),
            ready: slices.as_ref().map_or(0, SliceFacts::ready),
            not_ready: slices.as_ref().map_or(0, |slices| {
                count(slices.targets.len()).saturating_sub(slices.ready())
            }),
        };
        let unselected = pods.read == ChainRead::Listed && pods.selected == 0 && found.selects();
        let namespace = service.key.namespace.as_deref().unwrap_or_default();
        let workloads = workloads
            .filter(|_| unselected)
            .and_then(|workloads| workloads.spaces.get(namespace));
        let workload = workloads.and_then(|workloads| workloads.selected_by(&found.selector));
        let hop = ServiceHop {
            service_type: found.service_type.clone(),
            headless: found.headless,
            backing,
            selector: selector_text(&found.selector),
            publishes_not_ready: found.publishes_not_ready,
            ports,
            workloads_read: workloads.map(|workloads| workloads.read.clone()),
            policies: space
                .map_or_else(PoliciesHop::default, |space| policies_hop(space, &selected)),
            pods,
            slices: slices_hop,
            ..unread(service, ChainRead::Listed, true)
        };
        ServiceView {
            hop,
            from_outside: facts.ingress.is_some() || facts.route.is_some(),
            pending_address: found.pending_address,
            slices,
            workload,
        }
    }

    fn breaks(&self) -> Vec<ReachBreak> {
        let hop = &self.hop;
        if matches!(hop.backing, Backing::ExternalName { .. }) {
            return Vec::new();
        }
        let mut breaks: Vec<ReachBreak> = hop
            .asked
            .iter()
            .filter(|asked| hop.ports.iter().all(|port| !is_asked(port, asked)))
            .map(|port| {
                let what = BreakKind::PortMissing { port: port.clone() };
                certain(what, BreakGravity::Critical)
            })
            .collect();
        // An Ingress and a Gateway reach the Pods without the external address.
        if self.pending_address && !self.from_outside {
            breaks.push(certain(
                BreakKind::NoExternalAddress,
                BreakGravity::Attention,
            ));
        }
        if hop.backing == Backing::Manual {
            if self.no_ready_address() {
                breaks.push(if self.from_outside {
                    certain(BreakKind::NoEndpoint, BreakGravity::Critical)
                } else {
                    // Something else writes them, maybe later: a lead.
                    lead(BreakKind::NoEndpoint)
                });
            }
            return breaks;
        }
        self.pods_breaks(&mut breaks);
        breaks
    }

    fn no_ready_address(&self) -> bool {
        self.slices
            .as_ref()
            .is_some_and(|slices| slices.ready() == 0)
    }

    fn pods_breaks(&self, breaks: &mut Vec<ReachBreak>) {
        let pods = &self.hop.pods;
        let ready_address = self.hop.slices.ready > 0;
        // The EndpointSlices were just read: they settle what an older list of Pods says.
        let no_target = self
            .slices
            .as_ref()
            .is_some_and(|slices| slices.targets.is_empty());
        let no_endpoint = certain(BreakKind::NoEndpoint, BreakGravity::Critical);
        if pods.read != ChainRead::Listed {
            if self.no_ready_address() {
                breaks.push(no_endpoint);
            }
            return;
        }
        if pods.selected == 0 {
            if ready_address {
                return;
            }
            if !pods.live && self.slices.is_some() && !no_target {
                breaks.push(no_endpoint);
                return;
            }
            let (what, gravity) = match self.workload.clone() {
                Some(workload) if workload.replicas == 0 => {
                    (BreakKind::ScaledToZero { workload }, BreakGravity::Expected)
                }
                Some(workload) => (BreakKind::NoPodCreated { workload }, BreakGravity::Critical),
                None => (BreakKind::NoPodSelected, BreakGravity::Critical),
            };
            breaks.push(listed(what, gravity, pods.live || no_target));
            return;
        }
        let unknown = self.port_breaks(breaks);
        if pods.ready == 0 && !self.hop.publishes_not_ready && !ready_address {
            let proven = pods.live || self.no_ready_address();
            breaks.push(listed(
                BreakKind::NoPodReady,
                BreakGravity::Critical,
                proven,
            ));
        } else if !unknown && self.no_ready_address() {
            breaks.push(no_endpoint);
        }
    }

    /// The ports whose target the selected Pods do not declare. Returns whether a port name
    /// is unknown: its Service then has no address for that port.
    fn port_breaks(&self, breaks: &mut Vec<ReachBreak>) -> bool {
        let hop = &self.hop;
        let on_the_way: Vec<&PortHop> = hop
            .ports
            .iter()
            .filter(|port| {
                hop.asked.is_empty() || hop.asked.iter().any(|asked| is_asked(port, asked))
            })
            .collect();
        let unknown: Vec<&PortHop> = on_the_way
            .iter()
            .copied()
            .filter(|port| port.by_name && port.declared_by == 0)
            .collect();
        // Every port, or a port that is asked for: a request cannot get through.
        let gravity = if self.from_outside || unknown.len() == on_the_way.len() {
            BreakGravity::Critical
        } else {
            BreakGravity::Attention
        };
        for port in &unknown {
            let what = BreakKind::TargetPortUnknown {
                port: port.port,
                target: port.target.clone(),
            };
            // The name of a headless Service gives the addresses of the Pods, whatever the
            // port.
            breaks.push(if hop.headless && !self.from_outside {
                lead(what)
            } else {
                listed(what, gravity, hop.pods.live)
            });
        }
        // `containerPort` is informative: a lead, and only when the Pods declare ports.
        if !hop.pods.declared.is_empty() {
            for port in on_the_way {
                if !port.by_name && port.declared_by == 0 {
                    breaks.push(lead(BreakKind::TargetPortUndeclared {
                        port: port.port,
                        target: port.target.clone(),
                    }));
                }
            }
        }
        !unknown.is_empty()
    }
}

impl SpaceWorkloads {
    /// The workload whose Pods the selector matches: one that wants Pods first.
    fn selected_by(&self, selector: &[(String, String)]) -> Option<WorkloadHop> {
        self.workloads
            .iter()
            .filter(|(_, labels)| {
                selector
                    .iter()
                    .all(|(label, value)| labels.get(label) == Some(value))
            })
            .map(|(workload, _)| workload)
            .max_by_key(|workload| workload.replicas.min(1))
            .cloned()
    }
}

fn is_asked(port: &PortHop, asked: &str) -> bool {
    port.name.as_deref() == Some(asked) || port.port.to_string() == asked
}

fn selector_text(selector: &[(String, String)]) -> String {
    selector
        .iter()
        .map(|(label, value)| format!("{label}={value}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// The ports a Pod declares: those of its containers and of its sidecars.
fn ports_of(pod: &Pod) -> impl Iterator<Item = &ContainerPort> {
    pod.containers
        .iter()
        .chain(
            pod.init_containers
                .iter()
                .filter(|container| container.is_restartable_init()),
        )
        .flat_map(|container| container.ports.iter())
}

fn protocol(port: &ContainerPort) -> &str {
    port.protocol.as_deref().unwrap_or("TCP")
}

fn declares(pod: &Pod, port: &PortHop) -> bool {
    ports_of(pod).any(|declared| {
        let same = if port.by_name {
            declared.name.as_deref() == Some(port.target.as_str())
        } else {
            declared.port.to_string() == port.target
        };
        same && protocol(declared) == port.protocol
    })
}

fn declared_text(port: &ContainerPort) -> String {
    let number = format!("{}/{}", port.port, protocol(port));
    match port.name.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => format!("{name} {number}"),
        None => number,
    }
}

/// How the Pods of `namespace` (`None`: of the whole cluster) were read: a Pod that is not held
/// proves nothing unless they were listed.
pub(crate) fn pods_read(state: &State, namespace: Option<&str>) -> ChainRead {
    match state.freshness_for(Kind::Pod, namespace) {
        Freshness::Forbidden { .. } => forbidden("list", "pods"),
        Freshness::Untracked
            if state.first_list(Kind::Pod, namespace) == Some(FirstList::Failed) =>
        {
            ChainRead::Failed {
                code: Code::ReadFailed,
            }
        }
        Freshness::Untracked => ChainRead::Loading,
        _ => ChainRead::Listed,
    }
}

/// The Pods the selector of `service` matches, and those that run among them.
fn pods_hop<'a>(
    service: &ObjectKey,
    selector: &[(String, String)],
    state: &'a State,
) -> (PodsHop, Vec<&'a Pod>) {
    let namespace = service.namespace.as_deref();
    let mut hop = PodsHop {
        live: state.freshness_for(Kind::Pod, namespace).is_live(),
        read: pods_read(state, namespace),
        ..PodsHop::default()
    };
    if hop.read != ChainRead::Listed {
        return (hop, Vec::new());
    }
    let mut selected: Vec<&Pod> = Vec::new();
    let mut others: Vec<(&ObjectKey, &Pod)> = Vec::new();
    let mut declared: BTreeSet<String> = BTreeSet::new();
    for (key, pod) in &state.pods {
        if key.namespace.as_deref() != namespace {
            continue;
        }
        let matches = selector
            .iter()
            .all(|(label, value)| label_of(pod, label) == Some(value.as_str()));
        if pod.has_ended() {
            hop.ended += u32::from(matches);
            continue;
        }
        hop.in_namespace += 1;
        if !matches {
            others.push((key, pod));
            continue;
        }
        hop.selected += 1;
        declared.extend(ports_of(pod).map(declared_text));
        // A Pod that is being deleted gets no new request, ready or not.
        if pod.is_ready() && pod.meta.deleted_at.is_none() {
            hop.ready += 1;
            if hop.ready_pods.len() < MAX_PODS {
                hop.ready_pods.push(key.clone());
            }
        } else {
            let display = display_status(pod);
            hop.not_ready.push(PodHop {
                key: key.clone(),
                status: display.status,
                severity: display.severity,
            });
        }
        selected.push(pod);
    }
    hop.not_ready
        .sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.key.cmp(&b.key)));
    hop.not_ready.truncate(MAX_PODS);
    hop.declared = declared.into_iter().collect();
    if hop.selected == 0 {
        hop.near = near(selector, &others);
    }
    (hop, selected)
}

fn label_of<'a>(pod: &'a Pod, label: &str) -> Option<&'a str> {
    pod.meta.labels.get(label).map(|value| value.as_str())
}

/// The Pods that match all the selector but one label: those whose value looks like the one
/// asked for first, then the most numerous. With one label only, a value that looks like
/// nothing asked for says nothing.
fn near(selector: &[(String, String)], pods: &[(&ObjectKey, &Pod)]) -> Option<NearHop> {
    let mut groups: BTreeMap<(usize, Option<&str>), Vec<&ObjectKey>> = BTreeMap::new();
    for (key, pod) in pods {
        let mut wrong = selector
            .iter()
            .enumerate()
            .filter(|(_, (label, value))| label_of(pod, label) != Some(value.as_str()));
        if let (Some((at, (label, _))), None) = (wrong.next(), wrong.next()) {
            groups
                .entry((at, label_of(pod, label)))
                .or_default()
                .push(key);
        }
    }
    let looks_alike = |at: usize, value: Option<&str>| {
        selector
            .get(at)
            .zip(value)
            .is_some_and(|((_, wanted), value)| alike(wanted, value))
    };
    let ((at, value), keys) = groups
        .into_iter()
        .filter(|((at, value), _)| selector.len() > 1 || looks_alike(*at, *value))
        .max_by_key(|((at, value), keys)| {
            (looks_alike(*at, *value), value.is_some(), keys.len())
        })?;
    let (label, wanted) = selector.get(at)?;
    Some(NearHop {
        label: label.clone(),
        wanted: wanted.clone(),
        found: value.map(str::to_string),
        count: count(keys.len()),
        pods: keys.into_iter().take(MAX_PODS).cloned().collect(),
    })
}

/// Whether two label values look like the same word: the case and the dashes put aside, one
/// inside the other, or two letters apart at most.
fn alike(a: &str, b: &str) -> bool {
    let bare = |text: &str| -> Vec<char> {
        text.chars()
            .filter(|letter| letter.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let (a, b) = (bare(a), bare(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.len() < 3 {
        return !short.is_empty() && short == long;
    }
    long.windows(short.len()).any(|part| part == short)
        || (short.len() > 3 && distance(&short, &long) <= 2)
}

/// How many letters to add, remove or change to go from one word to the other.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (line, from) in a.iter().enumerate() {
        let mut before = line;
        let mut left = line + 1;
        for (cell, to) in row.iter_mut().skip(1).zip(b) {
            let above = *cell;
            left = (left + 1)
                .min(above + 1)
                .min(before + usize::from(from != to));
            before = above;
            *cell = left;
        }
        if let Some(first) = row.first_mut() {
            *first = line + 1;
        }
    }
    row.last().copied().unwrap_or(0)
}

/// The NetworkPolicies that select one of `pods`.
fn policies_hop(space: &SpaceFacts, pods: &[&Pod]) -> PoliciesHop {
    let policies = match &space.policies {
        Ok(policies) => policies,
        Err(read) => {
            return PoliciesHop {
                read: read.clone(),
                ..PoliciesHop::default()
            };
        }
    };
    let mut names: Vec<String> = policies
        .iter()
        .filter(|(_, selector)| pods.iter().any(|pod| selector.matches_pod(pod)))
        .map(|(name, _)| name.clone())
        .collect();
    let more = count(names.len().saturating_sub(MAX_POLICIES));
    names.truncate(MAX_POLICIES);
    PoliciesHop {
        read: ChainRead::Listed,
        names,
        more,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_value_looks_like_another_one() {
        for (a, b) in [
            ("frontend", "front-end"),
            ("Web", "web"),
            ("web", "web-server"),
            ("frontend", "forntend"),
            ("payment", "payments"),
        ] {
            assert!(alike(a, b) && alike(b, a), "{a} / {b}");
        }
        for (a, b) in [
            ("web", "api"),
            ("db", "web-db"),
            ("api", "app"),
            ("", "web"),
        ] {
            assert!(!alike(a, b) && !alike(b, a), "{a} / {b}");
        }
    }
}
