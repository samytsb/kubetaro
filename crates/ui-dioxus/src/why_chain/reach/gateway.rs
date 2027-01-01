//! The part of the way of a request before the Services of an HTTPRoute: the route, its
//! Gateways and their class.
//!
//! The Gateway stands after the HTTPRoute, which is the start: a request comes from it. One
//! that keeps the requests out is the cause, so it comes first, and the route is attached to
//! it.

use kd_api::reach::{BreakKind, GatewayHop, ReachBreak, RouteHop, Verdict};
use kd_api::resources::cert_manager::ChainRead;

use super::*;

/// The conditions a controller sets to `True` when all is well, as the cluster spells them.
const ACCEPTED: &str = "Accepted";
const PROGRAMMED: &str = "Programmed";

impl WhyNode {
    /// What a controller says, in its own words: its condition and its reason, then its
    /// message.
    fn with_verdict(self, verdict: &Verdict) -> WhyNode {
        let (condition, reason) = (safe(&verdict.condition), safe(&verdict.reason));
        if verdict.message.is_empty() {
            self.with_raw(&condition, reason)
        } else {
            let head = format!("{condition} · {reason}");
            self.with_raw(&head, safe(&verdict.message))
        }
    }
}

impl Way<'_> {
    /// The Gateway a break is about.
    pub(super) fn gateway(&self, found: &ReachBreak) -> Option<&GatewayHop> {
        self.reach.route.as_ref()?.gateways.get(found.gateway?)
    }

    /// The key of the sentence of a break before the Services, and its values.
    pub(super) fn gateway_sentence(
        &self,
        found: &ReachBreak,
    ) -> (&'static str, Vec<(&'static str, String)>) {
        let name = ("name", safe(&self.reach.start.name));
        let gateway = || {
            let hop = self.gateway(found);
            let text = hop.map(|hop| safe(&qualified_key(&hop.key)));
            ("gateway", text.unwrap_or_default())
        };
        match &found.what {
            BreakKind::GatewayMissing => (reach_keys::GATEWAY_MISSING, vec![gateway()]),
            BreakKind::GatewayClassMissing { class } => (
                reach_keys::GATEWAY_CLASS_MISSING,
                vec![("class", safe(class))],
            ),
            BreakKind::GatewayNotReady { .. } => (reach_keys::GATEWAY_NOT_READY, vec![gateway()]),
            BreakKind::ListenerNotReady { listener, .. } => (
                reach_keys::LISTENER_NOT_READY,
                vec![("listener", safe(listener)), gateway()],
            ),
            BreakKind::RouteNotAccepted { .. } => {
                (reach_keys::ROUTE_NOT_ACCEPTED, vec![gateway(), name])
            }
            BreakKind::RouteUnanswered => (reach_keys::ROUTE_UNANSWERED, vec![name, gateway()]),
            BreakKind::BackendRefused { .. } => (reach_keys::BACKEND_REFUSED, vec![name]),
            BreakKind::RulesLeftOut { .. } => (reach_keys::RULES_LEFT_OUT, vec![name]),
            BreakKind::NoBackend => (reach_keys::RULE_WITHOUT_BACKEND, vec![name]),
            _ => (reach_keys::NO_GATEWAY, vec![name]),
        }
    }

    /// The steps from a cause before the Services to the start.
    pub(super) fn broken_at_the_gateway(&self, found: &ReachBreak, route: &RouteHop) -> Vec<Block> {
        let catalog = self.catalog;
        let start = |blocks: Vec<Block>| -> Vec<Block> {
            let route = Block::Node(BlockKind::HttpRoute, Box::new(self.route_node(route)));
            blocks.into_iter().chain([route]).collect()
        };
        let says = |verdict: &Verdict| {
            let reason = safe(&verdict.reason);
            say(catalog, reach_keys::CONTROLLER_SAYS, &[("reason", &reason)])
        };
        let gateway = self.gateway(found);
        let blamed = |hop: &GatewayHop, said: Said, verdict: Option<&Verdict>| {
            let mut node = self.gateway_node(hop);
            // Its class and its state say nothing here, and "Programmed" would say too much.
            node.cluster.clear();
            if hop.exists {
                node = node.with_state(Vec::new());
            }
            let node = node.with_sentence(said);
            let node = match verdict {
                Some(verdict) => node.with_verdict(verdict),
                None => node,
            };
            self.blamed(BlockKind::Gateway, node, found)
        };
        match (&found.what, gateway) {
            (BreakKind::GatewayMissing, Some(hop)) => {
                let said = say(catalog, reach_keys::GATEWAY_MISSING_WHY, &[]);
                start(vec![blamed(hop, said, None)])
            }
            (BreakKind::GatewayClassMissing { class }, Some(hop)) => {
                let node = self.missing(GATEWAY_CLASS_ID, "GatewayClass", safe(class));
                let said = say(catalog, reach_keys::GATEWAY_CLASS_MISSING_WHY, &[]);
                let class = self.blamed(BlockKind::GatewayClass, node.with_sentence(said), found);
                let gateway = Block::Node(BlockKind::Gateway, Box::new(self.gateway_node(hop)));
                start(vec![class, gateway])
            }
            (
                BreakKind::GatewayNotReady { verdict }
                | BreakKind::ListenerNotReady { verdict, .. },
                Some(hop),
            ) => start(vec![blamed(hop, says(verdict), Some(verdict))]),
            _ => {
                let mut node = self.route_node(route).with_state(Vec::new());
                let (said, verdict) = match &found.what {
                    BreakKind::RouteNotAccepted { verdict } => {
                        let said = gateway.and_then(|hop| self.refusal(hop, verdict));
                        (said.unwrap_or_else(|| says(verdict)), Some(verdict))
                    }
                    BreakKind::BackendRefused { verdict } | BreakKind::RulesLeftOut { verdict } => {
                        (says(verdict), Some(verdict))
                    }
                    BreakKind::RouteUnanswered => {
                        (say(catalog, reach_keys::ROUTE_UNANSWERED_WHY, &[]), None)
                    }
                    BreakKind::NoBackend => {
                        let key = reach_keys::RULE_WITHOUT_BACKEND_WHY;
                        (say(catalog, key, &[]), None)
                    }
                    _ => (say(catalog, reach_keys::NO_GATEWAY_WHY, &[]), None),
                };
                node = node.with_sentence(said);
                if let Some(verdict) = verdict {
                    node = node.with_verdict(verdict);
                }
                let mut blocks = vec![self.blamed(BlockKind::HttpRoute, node, found)];
                // The one that does not take the route, else all of them.
                match gateway {
                    Some(hop) => blocks.push(self.gateway_block(hop)),
                    None => blocks.extend(route.gateways.iter().map(|hop| self.gateway_block(hop))),
                }
                blocks
            }
        }
    }

    /// The HTTPRoute the way starts from, then its Gateways.
    pub(super) fn through_gateways(&self) -> Vec<Block> {
        let Some(route) = &self.reach.route else {
            return Vec::new();
        };
        let start = Block::Node(BlockKind::HttpRoute, Box::new(self.route_node(route)));
        let gateways = route.gateways.iter().map(|hop| self.gateway_block(hop));
        std::iter::once(start).chain(gateways).collect()
    }

    /// Why a Gateway does not take the route, when its reason is one of the Gateway API and
    /// what was read shows it.
    fn refusal(&self, hop: &GatewayHop, verdict: &Verdict) -> Option<Said> {
        let catalog = self.catalog;
        let listeners = safe(&hop.listeners.join(", "));
        let asked = safe(&hop.asked.join(", "));
        match verdict.reason.as_str() {
            "NotAllowedByListeners" => Some(say(catalog, reach_keys::NOT_ALLOWED_WHY, &[])),
            "NoMatchingListenerHostname" if !listeners.is_empty() => Some(say(
                catalog,
                reach_keys::HOSTNAME_WHY,
                &[("listeners", &listeners)],
            )),
            "NoMatchingParent" if !listeners.is_empty() && !asked.is_empty() => Some(say(
                catalog,
                reach_keys::LISTENER_MISSING_WHY,
                &[("asked", &asked), ("listeners", &listeners)],
            )),
            _ => None,
        }
    }

    /// The name of an edge before the Services.
    pub(super) fn gateway_edge(
        &self,
        main: Option<&ReachBreak>,
        upper: BlockKind,
        lower: BlockKind,
    ) -> Option<(String, bool)> {
        let text = |key: &str| self.catalog.text(key);
        match (upper, lower) {
            (BlockKind::GatewayClass, BlockKind::Gateway) => {
                Some((text(reach_keys::EDGE_CLASS), true))
            }
            (BlockKind::Gateway, BlockKind::HttpRoute) => {
                Some((text(reach_keys::EDGE_ATTACHED), true))
            }
            (BlockKind::HttpRoute, BlockKind::Gateway) => {
                let gateways = &self.reach.route.as_ref()?.gateways;
                let refused = main
                    .is_some_and(|found| matches!(found.what, BreakKind::RouteNotAccepted { .. }));
                if refused {
                    return Some((text(reach_keys::EDGE_REFUSES), true));
                }
                if !gateways.iter().all(|hop| hop.accepted) {
                    // Nothing says that it sends anything: the route names it.
                    return Some((text(reach_keys::EDGE_ATTACHED), false));
                }
                let label = match gateways.as_slice() {
                    [hop] if hop.asked.len() == 1 => self.catalog.text_with(
                        reach_keys::EDGE_LISTENER,
                        &[("listener", &safe(&hop.asked.concat()))],
                    ),
                    _ => text(reach_keys::EDGE_SENDS),
                };
                Some((label, true))
            }
            _ => None,
        }
    }

    fn route_node(&self, route: &RouteHop) -> WhyNode {
        let start = &self.reach.start;
        let name = safe(&qualified_key(start));
        let taken = !route.gateways.is_empty() && route.gateways.iter().all(|hop| hop.accepted);
        let tone = if taken { Tone::Good } else { Tone::Neutral };
        let mut node = link(ROUTE_ID, "HTTPRoute", name, tone);
        if taken {
            node = node.with_state(vec![part(ACCEPTED, Tone::Good)]);
        }
        node.object = Some(start.clone());
        node.place = Place::Start;
        node.tags = vec![start_tag(self.catalog)];
        node
    }

    fn gateway_block(&self, hop: &GatewayHop) -> Block {
        Block::Node(BlockKind::Gateway, Box::new(self.gateway_node(hop)))
    }

    fn gateway_node(&self, hop: &GatewayHop) -> WhyNode {
        let name = safe(&qualified_key(&hop.key));
        let id = stable_id(NAMED_ID, &["Gateway", &name]);
        let mut node = link(id, "Gateway", name, Tone::Neutral);
        if !hop.exists {
            return self.not_there(node, &hop.read);
        }
        node.object = Some(hop.key.clone());
        if hop.programmed {
            node.tone = Tone::Good;
            node = node.with_state(vec![part(PROGRAMMED, Tone::Good)]);
        }
        if !hop.class.is_empty() {
            let class = safe(&hop.class);
            node = node.with_sentence(say(self.catalog, reach_keys::CLASS, &[("class", &class)]));
        }
        node.with_raw("status.addresses", safe(&hop.addresses))
    }

    /// The parents and the Gateways that were not followed.
    pub(super) fn gateway_notes(&self) -> Vec<WhyNote> {
        let catalog = self.catalog;
        let Some(route) = &self.reach.route else {
            return Vec::new();
        };
        let mut notes: Vec<WhyNote> = Vec::new();
        if !route.other_parents.is_empty() {
            let names = safe(&route.other_parents.join(", "));
            notes.push(say(catalog, reach_keys::OTHER_PARENTS, &[("names", &names)]).into());
        }
        if route.more_gateways > 0 {
            let key = reach_keys::GATEWAYS_NOT_FOLLOWED;
            notes.push(say_count(catalog, key, route.more_gateways, &[]).into());
        }
        notes
    }

    /// The Gateways and the classes that could not be read.
    pub(super) fn unread_gateways(&self) -> Vec<Option<WhyNote>> {
        let gateways = self.reach.route.iter().flat_map(|route| &route.gateways);
        let note = |step: &str, read: &ChainRead, namespace: Option<&str>| {
            unread_note(self.catalog, step, read, Where::of(namespace), self.context)
        };
        gateways
            .flat_map(|hop| {
                let class = hop.class_read.as_ref();
                [
                    note("Gateway", &hop.read, hop.key.namespace.as_deref()),
                    class.and_then(|read| note("GatewayClass", read, None)),
                ]
            })
            .collect()
    }
}
