//! The layout of the "Why?" chain of the core, without a webview (read by its adapter,
//! [`crate::why_chain::document_chain`]).
//!
//! The core sends a [`ChainDocument`]: nodes, edges, tracks (the main one first) and
//! sibling groups. This module turns the main track into the list of things the panel
//! draws, top to bottom: the cause first, an edge label between two nodes, a sibling
//! group header before a grouped node, and the starting point last. It also decides the
//! outline of each node and the key that replays the reveal movement once per new
//! conclusion.
//!
//! The tone and the tags of a node ("Cause racine", "piste probable", "point de
//! départ") are the rules of [`kd_catalog::chain_look`]; this module only maps a tone
//! to its CSS class ([`tone_class`]).
//!
//! Rules:
//! - an edge arrow goes from the referencing object to the referenced one: up when the
//!   lower node references the upper one (a Pod reads a Secret), down otherwise (an
//!   ExternalSecret writes its Secret).

use std::collections::BTreeSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use kd_api::chain::{ChainDocument, ChainEdge, ChainNode, ChainTrack, NodeId, NodeRole};
use kd_api::codes::param;
use kd_api::{Code, Freshness, Kind};

/// One line of the chain trace, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainItem {
    /// A node card.
    Node {
        /// The node.
        id: NodeId,
        /// The node is drawn inside an expanded sibling group.
        member: bool,
    },
    /// The label of the edge between two nodes.
    Edge {
        /// Index of the edge in [`ChainDocument::edges`].
        edge: usize,
        /// The arrow points up (the lower node references the upper one).
        upward: bool,
        /// The edge is drawn inside an expanded sibling group.
        member: bool,
    },
    /// The header of a sibling group ("3 Pods · 3 CreateContainerConfigError").
    Group {
        /// Index of the group in [`ChainDocument::groups`].
        group: u32,
        /// The group is expanded.
        expanded: bool,
    },
}

pub use kd_catalog::{NodeTag, Tone, node_tags, node_tone};

/// The CSS class of a tone (`assets/app.css`: `.node.crit`, `.node.warn`, ...). The
/// tone itself comes from the rule of kd-catalog ([`kd_catalog::chain_look`]).
pub fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Critical => "crit",
        Tone::Warning => "warn",
        Tone::Good => "ok",
        Tone::Probable => "prob",
        Tone::Neutral => "neutral",
    }
}

/// A node by id.
pub fn node(document: &ChainDocument, id: NodeId) -> Option<&ChainNode> {
    let by_index = usize::try_from(id)
        .ok()
        .and_then(|index| document.nodes.get(index))
        .filter(|node| node.id == id);
    by_index.or_else(|| document.nodes.iter().find(|node| node.id == id))
}

/// The starting node of the document.
pub fn start_node(document: &ChainDocument) -> Option<&ChainNode> {
    document
        .nodes
        .iter()
        .find(|node| node.role == NodeRole::Start)
        .or_else(|| {
            document
                .nodes
                .iter()
                .find(|node| node.object == document.start)
        })
}

/// The main track, if the chain has one.
pub fn main_track(document: &ChainDocument) -> Option<&ChainTrack> {
    document.tracks.first()
}

/// The other tracks ("Autres pistes (n)").
pub fn other_tracks(document: &ChainDocument) -> &[ChainTrack] {
    document.tracks.get(1..).unwrap_or_default()
}

/// The lines of the panel for the main track, or the starting node alone when the
/// chain has no track (no anomaly, incomplete decode).
pub fn main_items(document: &ChainDocument, expanded: &BTreeSet<u32>) -> Vec<ChainItem> {
    match main_track(document) {
        Some(track) => track_items(document, track, expanded),
        None => start_node(document)
            .map(|start| {
                vec![ChainItem::Node {
                    id: start.id,
                    member: false,
                }]
            })
            .unwrap_or_default(),
    }
}

/// The lines of one track: cause first, an edge between two nodes, a group header
/// before a grouped node, the members of an expanded group with their own edges.
pub fn track_items(
    document: &ChainDocument,
    track: &ChainTrack,
    expanded: &BTreeSet<u32>,
) -> Vec<ChainItem> {
    let mut items = Vec::new();
    let mut upper: Option<NodeId> = None;
    for &id in &track.nodes {
        let group = node(document, id).and_then(|node| sibling_group(document, node));
        match group {
            Some(group) if expanded.contains(&group) => {
                items.push(ChainItem::Group {
                    group,
                    expanded: true,
                });
                for member in group_members_last(document, group, id) {
                    push_edge(document, &mut items, upper, member, true);
                    items.push(ChainItem::Node {
                        id: member,
                        member: true,
                    });
                }
            }
            Some(group) => {
                push_edge(document, &mut items, upper, id, false);
                items.push(ChainItem::Group {
                    group,
                    expanded: false,
                });
                items.push(ChainItem::Node { id, member: false });
            }
            None => {
                push_edge(document, &mut items, upper, id, false);
                items.push(ChainItem::Node { id, member: false });
            }
        }
        upper = Some(id);
    }
    items
}

/// Adds the edge between `upper` and `lower`, when there is one.
fn push_edge(
    document: &ChainDocument,
    items: &mut Vec<ChainItem>,
    upper: Option<NodeId>,
    lower: NodeId,
    member: bool,
) {
    let Some(upper) = upper else {
        return;
    };
    if let Some((edge, upward)) = edge_between(document, upper, lower) {
        items.push(ChainItem::Edge {
            edge,
            upward,
            member,
        });
    }
}

/// The sibling group of a node, when it has other members.
fn sibling_group(document: &ChainDocument, node: &ChainNode) -> Option<u32> {
    let group = node.group?;
    let index = usize::try_from(group).ok()?;
    let found = document
        .groups
        .get(index)
        .filter(|candidate| candidate.id == group)
        .or_else(|| {
            document
                .groups
                .iter()
                .find(|candidate| candidate.id == group)
        })?;
    (found.members.len() > 1).then_some(group)
}

/// The members of a group, the track node last (it stays next to what follows).
fn group_members_last(document: &ChainDocument, group: u32, track_node: NodeId) -> Vec<NodeId> {
    let Some(found) = document
        .groups
        .iter()
        .find(|candidate| candidate.id == group)
    else {
        return vec![track_node];
    };
    let mut members: Vec<NodeId> = found
        .members
        .iter()
        .copied()
        .filter(|member| *member != track_node)
        .collect();
    members.push(track_node);
    members
}

/// The edge between two nodes and the direction of its arrow. When several edges link
/// them (a Pod reads two keys of a Secret), the one naming the key of the upper node's
/// sentence wins.
pub fn edge_between(
    document: &ChainDocument,
    upper: NodeId,
    lower: NodeId,
) -> Option<(usize, bool)> {
    let wanted_key = node(document, upper).and_then(|node| node.params.get(param::KEY));
    let links = |edge: &ChainEdge| {
        (edge.from == lower && edge.to == upper) || (edge.from == upper && edge.to == lower)
    };
    let mut candidates = document
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| links(edge));
    let first = candidates.next()?;
    let chosen = std::iter::once(first)
        .chain(candidates)
        .find(|(_, edge)| wanted_key.is_some() && edge.key.as_ref() == wanted_key)
        .unwrap_or(first);
    let (index, edge) = chosen;
    Some((index, edge.from == lower))
}

/// What the keyboard focus of a chain shown can be on (rules R2 and R3 of
/// `docs/behaviour.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChainFocus {
    /// A node of the main track.
    Node(NodeId),
    /// The header of a sibling group, by [`kd_api::chain::SiblingGroup::id`]: Enter
    /// folds or unfolds it.
    Group(u32),
    /// The "Autres pistes (n)" header.
    OtherLeads,
    /// The row of another track, by [`ChainTrack::id`], while "Autres pistes" is open.
    OtherTrack(u32),
}

/// What j/k move through, top to bottom: the nodes and sibling group headers of the
/// main track (start last), each once, then the "Autres pistes (n)" header when there
/// are other tracks, then one row per other track when it is open.
pub fn focus_order(
    document: &ChainDocument,
    items: &[ChainItem],
    others_open: bool,
) -> Vec<ChainFocus> {
    let mut order: Vec<ChainFocus> = Vec::new();
    for item in items {
        let focus = match item {
            ChainItem::Node { id, .. } => ChainFocus::Node(*id),
            ChainItem::Group { group, .. } => ChainFocus::Group(*group),
            ChainItem::Edge { .. } => continue,
        };
        if !order.contains(&focus) {
            order.push(focus);
        }
    }
    let others = other_tracks(document);
    if !others.is_empty() {
        order.push(ChainFocus::OtherLeads);
        if others_open {
            order.extend(others.iter().map(|track| ChainFocus::OtherTrack(track.id)));
        }
    }
    order
}

/// Unfolds `group` when it is folded, folds it otherwise. Returns true when the group
/// is now unfolded.
pub fn flip_group(expanded: &mut BTreeSet<u32>, group: u32) -> bool {
    if expanded.remove(&group) {
        false
    } else {
        expanded.insert(group);
        true
    }
}

/// Folds or unfolds sibling group `group`. When it folds, a cursor left on a member
/// that is no longer drawn moves to the group header.
pub fn toggle_group(document: &ChainDocument, chain: &mut crate::state::ChainUi, group: u32) {
    if flip_group(&mut chain.expanded_groups, group) {
        return;
    }
    let items = main_items(document, &chain.expanded_groups);
    let order = focus_order(document, &items, chain.other_leads_open);
    if chain.cursor.is_some_and(|cursor| !order.contains(&cursor)) {
        chain.cursor = Some(ChainFocus::Group(group));
    }
}

/// The item with the keyboard focus: the cursor when it is on screen, else the
/// starting point (the last node of the main track).
pub fn focused_item(cursor: Option<ChainFocus>, order: &[ChainFocus]) -> Option<ChainFocus> {
    cursor.filter(|focus| order.contains(focus)).or_else(|| {
        order
            .iter()
            .rev()
            .find(|focus| matches!(focus, ChainFocus::Node(_)))
            .copied()
    })
}

/// Height of the fade at the bottom of the scrolled "Why?" (the mask of `.why-scroll`
/// in `app.css`, over the end padding of the same height), in pixels.
pub const WHY_FADE: f32 = kd_tokens::layout::SPACE_6;

/// The part of the scrolled "Why?" where a line is drawn in full: the scroller's
/// (top, bottom) in client pixels, less the fade at its bottom ([`WHY_FADE`]). The
/// keyboard focus is brought into this area, never into the fade.
pub fn why_clear_area(scroller: (f64, f64)) -> (f64, f64) {
    let (top, bottom) = scroller;
    (top, bottom - f64::from(WHY_FADE))
}

/// The part of a scrolled page where a row is drawn in full: the scroller's (top, bottom) in
/// client pixels, less its filter row, of height `filter_row`, which stays over the rows. The
/// `scroll-padding-top` of the CSS does not count here: the browser leaves it out when the
/// offset itself is set.
pub fn below_filter_row(scroller: (f64, f64), filter_row: f64) -> (f64, f64) {
    let (top, bottom) = scroller;
    (top + filter_row, bottom)
}

/// The scroll offset that brings an item into view at the nearest edge of its
/// scrolled area (rule R3), or `None` when it is fully visible already. `item` and
/// `area` are (top, bottom) in the same coordinates (client pixels); `scroll_top` is
/// the current offset. An item taller than the area is aligned on its top.
pub fn nearest_scroll_top(item: (f64, f64), area: (f64, f64), scroll_top: f64) -> Option<f64> {
    let (item_top, item_bottom) = item;
    let (area_top, area_bottom) = area;
    let above = item_top < area_top;
    let below = item_bottom > area_bottom;
    let taller = item_bottom - item_top > area_bottom - area_top;
    let delta = if above || (below && taller) {
        item_top - area_top
    } else if below {
        item_bottom - area_bottom
    } else {
        return None;
    };
    let top = (scroll_top + delta).max(0.0);
    (top.is_finite() && (top - scroll_top).abs() >= 0.5).then_some(top)
}

/// The lines of the raw message box (rule R1): six in all, the head line included.
pub const RAW_BOX_LINES: usize = 6;

/// Width of the text of a raw box, in pixels, for a node at the first level of the rail:
/// the issue pane, the narrowest place of a rail, minus its border and padding
/// (1 + 2 x 20), the indent of a node (30) and the padding of the box (2 x 10).
pub const RAW_TEXT_WIDTH: f64 = kd_tokens::layout::ISSUE_PANE_WIDTH as f64 - 41.0 - 30.0 - 20.0;

/// The font size of a raw message, in pixels (the role `mono` in a link of the "Why?").
const RAW_FONT_SIZE: f64 = 11.5;

/// Extra indent of a node inside an unfolded sibling group, in pixels.
pub const MEMBER_INDENT: f64 = 14.0;

/// Whether the message of a raw box needs more lines than the box shows under its head
/// line, so that the box is clamped with an ellipsis and gets its tooltip (rule R1).
/// The count is an estimate in mono characters, one character short of the box width,
/// so that a borderline message counts as clamped (it then gets a tooltip it did not
/// strictly need, never the reverse). `width` is the one of the text of the box.
pub fn raw_box_is_clamped(message: &str, width: f64) -> bool {
    let chars = crate::text::mono_chars_in(width, RAW_FONT_SIZE).saturating_sub(1);
    crate::text::wrapped_line_count(message, chars) > RAW_BOX_LINES - 1
}

/// The object is absent (dashed outline, no message of its own).
pub fn is_absent(node: &ChainNode) -> bool {
    node.reason == Code::ReasonObjectAbsent
        || matches!(
            node.freshness,
            Freshness::Absent { .. } | Freshness::AbsentUnconfirmed { .. }
        )
}

/// The object does not exist, and that is proven: there is nothing to open.
pub fn is_missing(node: &ChainNode) -> bool {
    node.reason == Code::ReasonObjectAbsent && matches!(node.freshness, Freshness::Absent { .. })
}

/// The kind shown on a node: the real kind of an owner (`ReplicaSet`), else the kind.
pub fn kind_label(node: &ChainNode) -> &str {
    match (&node.owner_kind, node.object.kind) {
        (Some(owner_kind), Kind::Owner) => owner_kind,
        _ => node.object.kind.as_str(),
    }
}

/// `namespace/name`, or `name` for a cluster object.
pub fn qualified_name(node: &ChainNode) -> String {
    match &node.object.namespace {
        Some(namespace) => format!("{namespace}/{}", node.object.name),
        None => node.object.name.clone(),
    }
}

/// A key that changes when the conclusion changes (start, outcome, tracks and their
/// nodes), and not when a live update keeps it. The panel replays its reveal movement
/// once per key.
pub fn conclusion_key(document: &ChainDocument) -> u64 {
    let mut hasher = DefaultHasher::new();
    document.start.hash(&mut hasher);
    format!("{:?}", document.outcome).hash(&mut hasher);
    for track in &document.tracks {
        track.rule.as_str().hash(&mut hasher);
        track.nodes.hash(&mut hasher);
    }
    hasher.finish()
}

/// The two forms of "Copier la chaîne".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyFormat {
    /// French Markdown, for a ticket, a Slack thread or a GitHub issue
    /// ([`kd_catalog::Catalog::chain_markdown`]); the button and `y`.
    Markdown,
    /// The document as JSON, `schema_version` first ([`kd_catalog::chain_json`]).
    Json,
}

impl CopyFormat {
    /// Both forms, in the order of the buttons.
    pub const ALL: [CopyFormat; 2] = [CopyFormat::Markdown, CopyFormat::Json];

    /// The id of the off-screen element that holds this form where the webview copies
    /// it ([`crate::clipboard::COPIES_IN_WEBVIEW`]). A fixed id: no text from the
    /// cluster goes into the copy script.
    pub fn element_id(self) -> &'static str {
        match self {
            CopyFormat::Markdown => "chain-copy-markdown",
            CopyFormat::Json => "chain-copy-json",
        }
    }
}

/// The text "Copier la chaîne" puts on the clipboard. kd-catalog has already cleaned
/// every cluster string ([`kd_api::text::display_safe`]) and, in the Markdown, escaped it
/// or put it in code, so it is copied as is. No Secret value: the document never holds
/// one. `context` is the context in use, `now` the clock of the panel.
pub fn copy_text(
    catalog: &kd_catalog::Catalog,
    document: &ChainDocument,
    format: CopyFormat,
    context: Option<&str>,
    now: kd_api::UnixMillis,
) -> String {
    match format {
        CopyFormat::Markdown => catalog.chain_markdown(document, context, now),
        CopyFormat::Json => kd_catalog::chain_json(document),
    }
}

/// The chain the app already holds for `object` (the last chain the core sent, when it
/// starts there): the cause banner, the Why dot and `y` read only this one.
pub fn known_chain<'a>(
    chain: Option<&'a ChainDocument>,
    object: &kd_api::ObjectKey,
) -> Option<&'a ChainDocument> {
    chain.filter(|document| &document.start == object)
}

/// The cause of a known chain that found an anomaly: the first node of its main track.
pub fn cause(document: &ChainDocument) -> Option<&ChainNode> {
    if document.outcome != kd_api::chain::ChainOutcome::Anomaly {
        return None;
    }
    let track = main_track(document)?;
    let first = *track.nodes.first()?;
    node(document, first).filter(|cause| cause.object != document.start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use kd_api::chain::Certainty;

    /// The node items, top to bottom.
    fn focusable_nodes(items: &[ChainItem]) -> Vec<NodeId> {
        items
            .iter()
            .filter_map(|item| match item {
                ChainItem::Node { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_s1_track_reads_from_the_cause_down_to_the_start() {
        let document = fixture::s1_pod_chain();
        let items = main_items(&document, &BTreeSet::new());
        let nodes = focusable_nodes(&items);
        assert_eq!(nodes.len(), 4, "store, ExternalSecret, Secret, start Pod");
        let first = node(&document, nodes[0]).unwrap();
        assert_eq!(first.object.kind, Kind::SecretStore);
        let last = node(&document, nodes[3]).unwrap();
        assert_eq!(last.role, NodeRole::Start);
        // Edges: store ↑ (the ExternalSecret reads it), Secret ↓ (written), Pod ↑.
        let arrows: Vec<bool> = items
            .iter()
            .filter_map(|item| match item {
                ChainItem::Edge { upward, .. } => Some(*upward),
                _ => None,
            })
            .collect();
        assert_eq!(arrows, vec![true, false, true]);
        // The folded group header sits right above the start node.
        let group_at = items
            .iter()
            .position(|item| {
                matches!(
                    item,
                    ChainItem::Group {
                        expanded: false,
                        ..
                    }
                )
            })
            .unwrap();
        assert!(matches!(
            items[group_at + 1],
            ChainItem::Node { member: false, .. }
        ));
    }

    #[test]
    fn the_edge_naming_the_missing_key_wins() {
        let document = fixture::s1_pod_chain();
        let items = main_items(&document, &BTreeSet::new());
        let last_edge = items
            .iter()
            .rev()
            .find_map(|item| match item {
                ChainItem::Edge { edge, .. } => Some(*edge),
                _ => None,
            })
            .unwrap();
        assert_eq!(document.edges[last_edge].key.as_deref(), Some("password"));
    }

    #[test]
    fn an_expanded_group_shows_every_member_with_its_edge() {
        let document = fixture::s1_pod_chain();
        let expanded = BTreeSet::from([0]);
        let items = main_items(&document, &expanded);
        let members = items
            .iter()
            .filter(|item| matches!(item, ChainItem::Node { member: true, .. }))
            .count();
        assert_eq!(members, 3);
        let member_edges = items
            .iter()
            .filter(|item| matches!(item, ChainItem::Edge { member: true, .. }))
            .count();
        assert_eq!(member_edges, 3);
        // The start node stays last.
        let nodes = focusable_nodes(&items);
        let start = start_node(&document).unwrap().id;
        assert_eq!(nodes.last(), Some(&start));
    }

    #[test]
    fn tags_follow_the_certainty() {
        let document = fixture::s1_pod_chain();
        let cause = &document.nodes[0];
        assert_eq!(node_tags(&document, cause, false), vec![NodeTag::RootCause]);
        let start = start_node(&document).unwrap();
        assert_eq!(
            node_tags(&document, start, false),
            vec![NodeTag::StartingPoint]
        );

        let mut forbidden = cause.clone();
        forbidden.certainty = Certainty::Probable;
        forbidden.freshness = Freshness::Forbidden { at: 1 };
        assert_eq!(
            node_tags(&document, &forbidden, false),
            vec![NodeTag::ProbableLead]
        );
        assert_eq!(node_tone(&document, &forbidden), Tone::Probable);
    }

    #[test]
    fn a_healthy_chain_shows_its_start_alone_without_root_cause() {
        let document = fixture::healthy_external_secret_chain();
        let items = main_items(&document, &BTreeSet::new());
        assert_eq!(items.len(), 1);
        let start = start_node(&document).unwrap();
        assert!(!node_tags(&document, start, false).contains(&NodeTag::RootCause));
    }

    #[test]
    fn the_conclusion_key_ignores_live_updates_only() {
        let document = fixture::s1_pod_chain();
        let mut refreshed = document.clone();
        refreshed.computed_at += 60_000;
        refreshed.nodes[1].raw_message = Some("new message".to_string());
        assert_eq!(conclusion_key(&document), conclusion_key(&refreshed));
        let mut other = document.clone();
        other.tracks.swap(0, 1);
        assert_ne!(conclusion_key(&document), conclusion_key(&other));
    }

    #[test]
    fn the_focus_defaults_to_the_starting_point() {
        use ChainFocus::{Node, OtherLeads, OtherTrack};
        let order = [Node(3), Node(1), Node(2), OtherLeads, OtherTrack(1)];
        assert_eq!(focused_item(None, &order), Some(Node(2)));
        assert_eq!(focused_item(Some(Node(1)), &order), Some(Node(1)));
        assert_eq!(
            focused_item(Some(OtherTrack(1)), &order),
            Some(OtherTrack(1))
        );
        assert_eq!(focused_item(Some(Node(9)), &order), Some(Node(2)));
        assert_eq!(focused_item(Some(OtherTrack(4)), &order), Some(Node(2)));
        assert_eq!(focused_item(None, &[]), None);
    }

    #[test]
    fn the_other_leads_follow_the_main_track_in_the_keyboard_order() {
        use ChainFocus::{Group, Node, OtherLeads, OtherTrack};
        let document = fixture::multi_track_pod_chain();
        let items = main_items(&document, &BTreeSet::new());
        // The folded sibling group header is focusable, right above the start node.
        assert_eq!(
            focus_order(&document, &items, false),
            vec![Node(0), Node(1), Group(0), Node(2), OtherLeads],
            "folded: the header only"
        );
        assert_eq!(
            focus_order(&document, &items, true),
            vec![
                Node(0),
                Node(1),
                Group(0),
                Node(2),
                OtherLeads,
                OtherTrack(1),
                OtherTrack(2)
            ],
            "open: one row per other track, in tracks order"
        );
        // A chain with one track has no header.
        let single = fixture::s1_external_secret_chain();
        let items = main_items(&single, &BTreeSet::new());
        assert!(!focus_order(&single, &items, true).contains(&OtherLeads));
    }

    #[test]
    fn the_nearest_edge_scroll_moves_only_what_is_needed() {
        // Area from 100 to 400 px, scrolled by 50.
        assert_eq!(
            nearest_scroll_top((150.0, 200.0), (100.0, 400.0), 50.0),
            None
        );
        // Below: its bottom lands on the bottom edge.
        assert_eq!(
            nearest_scroll_top((380.0, 460.0), (100.0, 400.0), 50.0),
            Some(110.0)
        );
        // Above: its top lands on the top edge.
        assert_eq!(
            nearest_scroll_top((60.0, 90.0), (100.0, 400.0), 50.0),
            Some(10.0)
        );
        // Never above the start of the content.
        assert_eq!(
            nearest_scroll_top((20.0, 90.0), (100.0, 400.0), 50.0),
            Some(0.0)
        );
        // Taller than the area: aligned on its top.
        assert_eq!(
            nearest_scroll_top((300.0, 800.0), (100.0, 400.0), 0.0),
            Some(200.0)
        );
    }

    #[test]
    fn the_focused_line_is_kept_out_of_the_fade() {
        // The fade is the 24 px of the CSS mask (--space-6).
        assert_eq!(WHY_FADE, 24.0);
        assert_eq!(why_clear_area((0.0, 814.0)), (0.0, 814.0 - 24.0));
        // A line in the fade band scrolls up by its overlap with it.
        assert_eq!(
            nearest_scroll_top((780.0, 800.0), why_clear_area((0.0, 814.0)), 0.0),
            Some(10.0)
        );
        // Above the fade, nothing moves.
        assert_eq!(
            nearest_scroll_top((760.0, 790.0), why_clear_area((0.0, 814.0)), 0.0),
            None
        );
        // The top edge is unchanged: a line above it comes down to it.
        assert_eq!(
            nearest_scroll_top((-30.0, -10.0), why_clear_area((0.0, 814.0)), 100.0),
            Some(70.0)
        );
    }

    #[test]
    fn a_row_is_never_left_under_the_filter_row() {
        // A page from 48 to 900 px, scrolled by 300, with a filter row of 44 px over it: its
        // rows show in full from 92 px.
        let page = below_filter_row((48.0, 900.0), 44.0);
        // Under the filter row, in full then in part: its top lands on its bottom edge.
        assert_eq!(nearest_scroll_top((50.0, 84.0), page, 300.0), Some(258.0));
        assert_eq!(nearest_scroll_top((80.0, 114.0), page, 300.0), Some(288.0));
        // Right below it, nothing moves.
        assert_eq!(nearest_scroll_top((92.0, 126.0), page, 300.0), None);
        // The bottom edge is the one of the page.
        assert_eq!(nearest_scroll_top((866.0, 900.0), page, 300.0), None);
        assert_eq!(nearest_scroll_top((880.0, 914.0), page, 300.0), Some(314.0));
    }

    #[test]
    fn a_long_raw_message_is_clamped_and_a_short_one_is_not() {
        let clamped = |message: &str| raw_box_is_clamped(message, RAW_TEXT_WIDTH);
        assert!(clamped(fixture::LONG_RAW_MESSAGE));
        assert!(!clamped(fixture::S1_KUBELET_MESSAGE));
        // One unbroken token (an ARN) wraps inside itself: 5 lines fit, 6 do not.
        let token_of = |lines: usize| "a".repeat(51 * lines);
        assert!(!clamped(&token_of(5)));
        assert!(clamped(&token_of(6)));
        // A narrower column clamps sooner.
        assert!(raw_box_is_clamped(&token_of(5), RAW_TEXT_WIDTH - 60.0));
    }

    #[test]
    fn the_copied_chain_is_the_catalog_markdown_or_the_json() {
        let catalog = kd_catalog::Catalog::french_utc();
        let document = fixture::s1_pod_chain();
        let now = document.computed_at;
        let markdown = copy_text(
            &catalog,
            &document,
            CopyFormat::Markdown,
            Some("kind-s1"),
            now,
        );
        assert_eq!(
            markdown,
            catalog.chain_markdown(&document, Some("kind-s1"), now)
        );
        assert!(markdown.starts_with("### Pourquoi `"), "{markdown}");
        assert!(markdown.contains("`kind-s1`"));
        assert!(markdown.contains(fixture::S1_START_POD));
        let json = copy_text(&catalog, &document, CopyFormat::Json, None, now);
        assert_eq!(json, kd_catalog::chain_json(&document));
        assert!(json.starts_with("{\n  \"schema_version\": 1,"), "{json}");
        assert_ne!(
            CopyFormat::Markdown.element_id(),
            CopyFormat::Json.element_id()
        );
    }
}
