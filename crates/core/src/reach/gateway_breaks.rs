//! Where a request stops between the Gateway and the Services of an HTTPRoute. See the rules
//! of [`super`]; what is behind a Service is in [`super::explain`].

use kd_api::reach::{BreakGravity, BreakKind, GatewayHop, ReachBreak, ServiceHop};
use kd_api::resources::cert_manager::ChainRead;

use super::explain::{certain, found, lead};
use super::gateway::{Answer, GatewayFacts, RouteFacts, Said};

/// What stops a request at one Gateway.
#[derive(Default)]
struct AtGateway {
    breaks: Vec<ReachBreak>,
    /// No request gets through it to the route.
    closed: bool,
}

impl AtGateway {
    fn stop(&mut self, what: BreakKind, sure: bool) {
        self.breaks.push(found(what, BreakGravity::Critical, sure));
        self.closed = true;
    }

    /// Something is wrong, and requests still come in.
    fn bother(&mut self, what: BreakKind, sure: bool) {
        self.breaks.push(found(what, BreakGravity::Attention, sure));
    }
}

/// The breaks of the Gateways and of the rules of `route`.
///
/// A Gateway that is closed stops every request only when no other one is open: else it
/// concerns a part of them, and what is not sure about it stays a lead.
pub(super) fn route_breaks(route: &RouteFacts) -> Vec<ReachBreak> {
    if route.no_parent {
        return vec![certain(BreakKind::NoGateway, BreakGravity::Critical)];
    }
    let hops = route.hop.gateways.iter();
    let ways: Vec<AtGateway> = hops
        .zip(&route.gateways)
        .map(|(hop, facts)| at_gateway(hop, facts))
        .collect();
    let shut = route.hop.more_gateways == 0
        && route.hop.other_parents.is_empty()
        && ways.iter().all(|way| way.closed);
    let mut breaks: Vec<ReachBreak> = Vec::new();
    for (index, way) in ways.into_iter().enumerate() {
        breaks.extend(way.breaks.into_iter().map(|found| ReachBreak {
            gateway: Some(index),
            gravity: if shut {
                found.gravity
            } else {
                BreakGravity::Attention
            },
            ..found
        }));
    }
    if let Some(said) = &route.rules_left_out {
        let what = BreakKind::RulesLeftOut {
            verdict: said.verdict.clone(),
        };
        breaks.push(found(what, BreakGravity::Attention, said.fresh));
    }
    // What a controller answers there is its own business: never certain.
    if route.empty_rules > 0 {
        breaks.push(if route.empty_rules == route.rules {
            found(BreakKind::NoBackend, BreakGravity::Critical, false)
        } else {
            lead(BreakKind::NoBackend)
        });
    }
    breaks
}

fn at_gateway(hop: &GatewayHop, facts: &GatewayFacts) -> AtGateway {
    let mut way = AtGateway::default();
    if hop.read == ChainRead::Listed && !hop.exists {
        way.stop(BreakKind::GatewayMissing, true);
        return way;
    }
    if facts.class_missing {
        let class = hop.class.clone();
        way.stop(BreakKind::GatewayClassMissing { class }, true);
        return way;
    }
    let wrong: Vec<(&String, &Said)> = facts
        .listeners
        .iter()
        .filter_map(|(name, said)| Some((name, said.as_ref()?)))
        .collect();
    let every = wrong.len() == facts.listeners.len();
    for (listener, said) in wrong {
        let what = BreakKind::ListenerNotReady {
            listener: listener.clone(),
            verdict: said.verdict.clone(),
        };
        if every {
            way.stop(what, said.fresh);
        } else {
            way.bother(what, said.fresh);
        }
    }
    if let Some(said) = &facts.not_ready {
        let verdict = said.verdict.clone();
        // Like a LoadBalancer that waits: a request may come in by another address.
        let waits = verdict.reason == "AddressNotAssigned";
        let what = BreakKind::GatewayNotReady { verdict };
        if waits {
            way.bother(what, said.fresh);
        } else {
            way.stop(what, said.fresh);
        }
    }
    let refusals: Vec<&Said> = facts
        .answers
        .iter()
        .filter_map(|answer| match answer {
            Answer::Refused(said) => Some(said),
            _ => None,
        })
        .collect();
    for said in &refusals {
        let verdict = said.verdict.clone();
        let what = BreakKind::RouteNotAccepted { verdict };
        if hop.accepted {
            way.bother(what, said.fresh);
        } else {
            way.stop(what, said.fresh);
        }
    }
    // The silence is what is left to say: a Gateway that is not ready explains it.
    if !hop.accepted && refusals.is_empty() && !way.closed {
        way.stop(BreakKind::RouteUnanswered, false);
    }
    way
}

/// What the controller says of the backends (`ResolvedRefs`), when `breaks` does not already
/// name the one that is wrong. What was just read wins: a backend it says is missing, or not
/// allowed, while it is there, is a lead.
pub(super) fn backend_breaks(
    route: &RouteFacts,
    services: &[ServiceHop],
    breaks: &[ReachBreak],
) -> Option<ReachBreak> {
    let said = route.backend_refused.as_ref()?;
    let explained = breaks.iter().any(|found| {
        matches!(
            found.what,
            BreakKind::NotGranted | BreakKind::ServiceMissing | BreakKind::PortMissing { .. }
        )
    });
    if explained {
        return None;
    }
    // A backend that was not looked at may be the one it means.
    let denied = !route.unchecked
        && match said.verdict.reason.as_str() {
            "BackendNotFound" => services.iter().all(|hop| hop.exists),
            "RefNotPermitted" => services
                .iter()
                .all(|hop| matches!(hop.grants_read, None | Some(ChainRead::Listed))),
            _ => false,
        };
    let what = BreakKind::BackendRefused {
        verdict: said.verdict.clone(),
    };
    if denied {
        return Some(lead(what));
    }
    let gravity = if route.backends <= 1 {
        BreakGravity::Critical
    } else {
        BreakGravity::Attention
    };
    Some(found(what, gravity, said.fresh))
}
