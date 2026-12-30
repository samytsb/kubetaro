//! The "Why?" of an object as one model, without a webview: what the shared component
//! ([`crate::ui::why`]) draws in the Why tab of the detail drawer and in the issue pane,
//! whatever the object.
//!
//! Six adapters fill the same [`WhyChain`]:
//! - [`document_chain`]: the chain the core computed ([`ChainDocument`]: a Pod, an
//!   ExternalSecret), every behaviour of the chain panel kept (sibling groups that
//!   expand, "Autres pistes (n)", the live indicator, the reveal keyed by conclusion);
//! - [`argo_chain`]: an Argo CD Application, from the summary lines of its detail (the
//!   Argo CD hooks of kd-core): the Application at the bottom, above it the resources
//!   that are not synced or not healthy (3 at most, then a folded "+n more") and the
//!   last sync when it failed or runs; a condition is a node when it is the cause, a
//!   line under the chain otherwise;
//! - [`cert_chain`]: a cert-manager Certificate, from its summary and its
//!   [`IssuanceChain`]: the Certificate at the bottom, above it its CertificateRequest,
//!   the ACME Order and the Challenges; a Certificate that is its own cause (it expires
//!   soon, its renewal is overdue) keeps the steps of its issuance under way in an
//!   [`Aside`] under the chain;
//! - [`reach_chain`]: a Service, an Ingress or an HTTPRoute, from the way of a request the host
//!   followed ([`kd_api::reach`]): that object at the bottom, above it the steps up to the
//!   first place where a request stops, below an HTTPRoute the Gateways it is attached to;
//! - [`deletion_chain`]: an object of any kind that is being deleted, from what the host read
//!   ([`kd_api::deletion`]): that object at the bottom, above it its finalizers and what keeps
//!   them;
//! - [`scaling_chain`]: an autoscaler, an object of KEDA, a workload they drive or a Pod that
//!   waits for room, from the road of a scale-up the host followed ([`kd_api::scaling`]): that
//!   object at the bottom, above it what blocks; [`road`] and [`sides`] say the rest.
//!
//! Rules shared by the six:
//! - the cause is on top and the start at the bottom; a node is the cause, a link or
//!   the start ([`Place`]); only the cause draws its raw message in a box, every other
//!   node keeps its raw message for its tooltip and for the copy;
//! - the header says how bad (the eyebrow), the cause as a sentence (the headline, the
//!   same sentence as the cause banner of the detail for a chain of the core), the
//!   root cause object and how many objects are affected;
//! - the copy ([`WhyChain::copy`]) is the model kd-catalog writes as Markdown
//!   ([`kd_catalog::write_markdown`]): the chain of the core keeps the copy of the chain
//!   panel byte for byte ([`kd_catalog::Catalog::chain_copy`]), the adapters fill the
//!   same model from their nodes. Every cluster string is cleaned with
//!   [`display_safe`] here and escaped or put in code by the writer.
//!
//! Nothing here sends anything: an adapter reads what the app already holds (the chain
//! the core sent, the detail of the object).

use std::collections::BTreeSet;

use kd_api::application::ApplicationDepth;
use kd_api::chain::{Certainty, ChainDocument, ChainNode, ChainOutcome, NodeRole, TrackSeverity};
use kd_api::overview::certificate_fails;
use kd_api::resources::SummaryField;
use kd_api::resources::argo::fields as argo_fields;
use kd_api::resources::cert_manager::{ChainRead, IssuanceChain, fields as cert_fields};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_catalog::format::{chosen_duration, human_duration};
use kd_catalog::kinds::argo::keys as argo_keys;
use kd_catalog::kinds::cert_manager::keys as cert_keys;
use kd_catalog::why::keys as why_keys;
use kd_catalog::{
    Catalog, CopyChain, CopyLine, CopyList, CopyNode, CopyRaw, CopyText, NodeTag, TextSegment,
    Tone, keys,
};

use crate::cert_manager::Expiry;
use crate::chain::{
    ChainFocus, ChainItem, conclusion_key, is_absent, is_missing, kind_label, main_items,
    main_track, node, node_tags, node_tone, other_tracks, qualified_name, start_node,
};
use crate::text::{display_safe, with_context};

mod deletion;
mod reach;
mod scaling;

pub use self::deletion::{DeletionInput, deletion_chain};
pub use self::reach::{ReachInput, reach_chain};
pub use self::scaling::{
    HELD_CAUSE, Mark, Meter, RoadLine, ScalingInput, Side, SideRow, road, room_sides,
    scaling_chain, sides,
};

/// How many resources (Argo CD) or Challenges (cert-manager) are drawn before the
/// folded "+n more" group.
pub const SHOWN_SIBLINGS: usize = 3;

/// The id of the folded group of an adapter (its keyboard stop is
/// [`ChainFocus::Group`] of it).
pub const SIBLINGS_GROUP: u32 = 0;

/// What the component shows.
#[derive(Debug, Clone, PartialEq)]
pub enum WhyState {
    /// Nothing selected: one line.
    Empty(String),
    /// Asked for, not there yet: the heading the chain will get (so that it does not
    /// jump), then the waiting line.
    Waiting {
        /// The heading, its object name in mono.
        heading: Vec<TextSegment>,
        /// "Computing the chain…", "Reading the Application…".
        line: String,
    },
    /// The chain.
    Shown(Box<WhyChain>),
}

/// How bad the cause is: the eyebrow of the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gravity {
    /// "Critical".
    Critical,
    /// "Needs attention".
    Attention,
}

/// The header: eyebrow, headline, root cause, affected.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WhyHeader {
    /// The eyebrow; `None` without a cause.
    pub gravity: Option<Gravity>,
    /// "since 06:05", when the time is known.
    pub since: Option<String>,
    /// The cause as a sentence (the `h2`), its object names in mono.
    pub headline: Vec<TextSegment>,
    /// "SecretStore payments/vault-backend": the root cause, in mono.
    pub cause: Option<String>,
    /// The core is not sure about the cause: "Probable cause", not "Root cause".
    pub probable: bool,
    /// "4 objects · 3 Pods · 3 CreateContainerConfigError".
    pub affected: Option<String>,
    /// More label and value rows under the headline ("Deletion requested 2d14h ago").
    pub rows: Vec<(String, String)>,
    /// The cluster values in the text parts of the headline and in "Affected" (a
    /// status, a condition type): the copy puts them in code ([`cluster_copy`]).
    pub cluster: Vec<String>,
}

/// Where a node sits: the rail point it gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The cause: a filled point with a halo, the raw box.
    Cause,
    /// Between the cause and the start: a ring in the tone of the node.
    Link,
    /// The starting point: a `--text-2` ring.
    Start,
}

/// The icon of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeIcon {
    /// An object: the icon its kind has in the sidebar.
    Kind,
    /// The last sync of an Application.
    Sync,
    /// A condition of an Application (`InvalidSpecError`).
    Condition,
    /// A finalizer.
    Finalizer,
}

/// The tag of a node, next to its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhyTag {
    /// `root` (red), `prob` (amber), `start` (white 7 %).
    pub class: &'static str,
    /// Its words.
    pub text: String,
}

/// The raw message of a node: a box on the cause, a tooltip elsewhere (rule R1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhyRaw {
    /// The head line (condition reason or state, its time).
    pub head: String,
    /// The message.
    pub message: String,
}

/// One part of the state of a node, in its own tone: "Synced" fine (`--text-2`),
/// "Degraded" critical, on the same node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePart {
    /// Its words.
    pub text: String,
    /// Its tone (not the tone of the node: a fine state is never drawn red).
    pub tone: Tone,
}

/// The state of a node from its parts: the text the copy and the headline read (the
/// parts joined with " · ") and the parts the component draws.
fn state_of(parts: Vec<StatePart>) -> (Option<String>, Vec<StatePart>) {
    let parts: Vec<StatePart> = parts
        .into_iter()
        .filter(|part| !part.text.is_empty())
        .collect();
    let text = (!parts.is_empty()).then(|| {
        parts
            .iter()
            .map(|part| part.text.as_str())
            .collect::<Vec<_>>()
            .join(" · ")
    });
    (text, parts)
}

/// One part of a state.
fn part(text: impl Into<String>, tone: Tone) -> StatePart {
    StatePart {
        text: text.into(),
        tone,
    }
}

/// One node of the trace.
#[derive(Debug, Clone, PartialEq)]
pub struct WhyNode {
    /// Its keyboard stop is [`ChainFocus::Node`] of this id; unique in the chain. An
    /// adapter derives it from what the node stands for (its object, its condition), so
    /// that a live update that adds or moves a node keeps the cursor on its object.
    pub id: u32,
    /// The kind, as the cluster writes it ("Sync" for the last sync of an Application).
    pub kind: String,
    /// The icon of the kind.
    pub icon: NodeIcon,
    /// The object a double click (a chain of the core) opens, when the app can name it.
    pub object: Option<ObjectKey>,
    /// `ns/name` (or what names the node), in mono.
    pub name: String,
    /// One sentence; empty when it would only repeat the headline or the state.
    pub sentence: String,
    /// The state, right-aligned (the parts joined with " · ").
    pub state: Option<String>,
    /// The parts of the state, each in its own tone.
    pub state_parts: Vec<StatePart>,
    /// The tone of the node (the color of its point).
    pub tone: Tone,
    /// Where it sits.
    pub place: Place,
    /// Its tags.
    pub tags: Vec<WhyTag>,
    /// Its raw message.
    pub raw: Option<WhyRaw>,
    /// The object is absent, or was not read (a dashed point).
    pub absent: bool,
    /// The node is drawn inside an unfolded group.
    pub member: bool,
    /// The freshness badge of a node that is not live.
    pub badge: Option<String>,
    /// The cluster values in its kind, state and sentence (a status, a domain, a
    /// message excerpt): the copy puts them in code ([`cluster_copy`]).
    pub cluster: Vec<String>,
}

/// The label of the edge between two nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhyEdge {
    /// Its Dioxus key (after the conclusion key).
    pub key: String,
    /// Its words.
    pub label: String,
    /// The arrow points up (the lower node references the upper one).
    pub upward: bool,
    /// Drawn inside an unfolded group.
    pub member: bool,
}

/// The header of a group of siblings: folded, it stands for its hidden members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhyGroup {
    /// Its keyboard stop is [`ChainFocus::Group`] of this id.
    pub id: u32,
    /// "3 Pods · 3 CreateContainerConfigError", "+2 more resources out of sync".
    pub summary: String,
    /// "2 hidden", folded only.
    pub hidden: Option<String>,
    /// Unfolded.
    pub expanded: bool,
}

/// One line of the trace, top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub enum WhyLine {
    /// A node.
    Node(Box<WhyNode>),
    /// An edge label.
    Edge(WhyEdge),
    /// A group header.
    Group(WhyGroup),
}

/// "Autres pistes (n)" of a chain of the core (rule R2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherLeads {
    /// "Other leads (2)".
    pub label: String,
    /// The badge of the first one, shown folded.
    pub summary: String,
    /// Unfolded.
    pub open: bool,
    /// One row per other track.
    pub rows: Vec<OtherRow>,
}

/// One row of "Autres pistes (n)".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherRow {
    /// The id of its track ([`ChainFocus::OtherTrack`]).
    pub id: u32,
    /// `crit` or `warn`.
    pub severity: &'static str,
    /// The rule sentence.
    pub sentence: String,
    /// The kind and `ns/name` of its cause.
    pub who: Option<(String, String)>,
    /// "likely lead" when the track is probable.
    pub probable: Option<String>,
}

/// The live indicator at the right of the "Why" rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    /// "Live · 21:47", "based on the state at 21:40".
    pub text: String,
    /// Every input is live (a green dot).
    pub on: bool,
}

/// A quiet line under the trace ("No ACME Order for this request…", "Argo CD also
/// reports OrphanedResourceWarning: …").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhyNote {
    /// Its text.
    pub text: String,
    /// The cluster values in it: the copy puts them in code ([`cluster_copy`]).
    pub cluster: Vec<String>,
    /// The command that checks the right a refused step misses, to copy.
    pub command: Option<String>,
    /// The Service whose page "Who can talk to whom" the end of the line opens (rule W4).
    pub service: Option<ObjectKey>,
}

impl WhyNote {
    /// A line of the app's own words.
    fn plain(text: String) -> WhyNote {
        WhyNote {
            text,
            cluster: Vec::new(),
            command: None,
            service: None,
        }
    }
}

/// A second trace under the chain, without a cause: the issuance under way of a
/// Certificate that is its own cause (it expires soon, its renewal runs), so that the
/// cause stays on top of the chain and every step keeps its state and its message.
#[derive(Debug, Clone, PartialEq)]
pub struct Aside {
    /// Its section title ("Issuance under way").
    pub title: String,
    /// A line under the title (the `Issuing` condition of the Certificate).
    pub note: Option<WhyNote>,
    /// Its lines, top to bottom (the deepest step first, as in the chain).
    pub lines: Vec<WhyLine>,
}

/// A key/value block under the chain ("Where it comes from").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// Its title.
    pub title: String,
    /// Label, value, value in mono.
    pub rows: Vec<(String, String, bool)>,
}

/// The primary action: "Open <kind> ↵".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAction {
    /// "Open SecretStore".
    pub label: String,
    /// The object it opens.
    pub target: ObjectKey,
}

/// The "Why?" of one object.
#[derive(Debug, Clone, PartialEq)]
pub struct WhyChain {
    /// The object asked about (the start).
    pub start: ObjectKey,
    /// The header.
    pub header: WhyHeader,
    /// The trace, cause first.
    pub lines: Vec<WhyLine>,
    /// "Autres pistes (n)", a chain of the core only.
    pub others: Option<OtherLeads>,
    /// The live indicator, a chain of the core only.
    pub live: Option<Live>,
    /// "Conclusion updated at HH:MM".
    pub updated: Option<String>,
    /// The line of an outcome without track, or of a deleted start.
    pub outcome: Option<String>,
    /// The start was deleted: the trace is greyed.
    pub deleted: bool,
    /// One quiet line instead of a chain ("Synced and healthy: nothing to report.").
    pub quiet: Option<String>,
    /// A second trace without cause (the issuance under way of a Certificate).
    pub aside: Option<Aside>,
    /// Quiet lines under the trace ("No ACME Order for this request…", a condition of
    /// an Application that is not the cause).
    pub notes: Vec<WhyNote>,
    /// A key/value block under the chain.
    pub facts: Option<Facts>,
    /// "Open <kind> ↵"; `None` where it would open the object already shown (the Why
    /// tab of the detail of that object).
    pub open: Option<OpenAction>,
    /// The lines remount (and replay their reveal) when this key changes: once per
    /// conclusion, never on a live update of the same one.
    pub reveal_key: u64,
    /// "Copy as JSON" applies (a chain of the core).
    pub json: bool,
    /// Enter and a double click on a node open that node (a chain of the core). On an
    /// adapter, Enter is "Open <kind> ↵" (the cause) and a double click does nothing:
    /// its nodes are read from a detail, and opening one is a request to the cluster. What
    /// keeps an object that is being deleted is the exception: each step is an object to
    /// look at.
    pub nodes_open: bool,
    /// What "Copy chain" writes ([`kd_catalog::write_markdown`]).
    pub copy: CopyChain,
}

impl WhyChain {
    /// The cause node, when the chain has one.
    pub fn cause(&self) -> Option<&WhyNode> {
        self.nodes().find(|node| node.place == Place::Cause)
    }

    /// The nodes drawn, top to bottom (the chain, then its aside).
    pub fn nodes(&self) -> impl Iterator<Item = &WhyNode> {
        self.drawn_lines().filter_map(|line| match line {
            WhyLine::Node(node) => Some(node.as_ref()),
            _ => None,
        })
    }

    /// The lines drawn, top to bottom: the chain, then its aside.
    pub fn drawn_lines(&self) -> impl Iterator<Item = &WhyLine> {
        self.lines
            .iter()
            .chain(self.aside.iter().flat_map(|aside| aside.lines.iter()))
    }

    /// The Markdown of "Copy chain".
    pub fn markdown(&self) -> String {
        kd_catalog::write_markdown(&self.copy)
    }
}

/// The most steps a chain draws from left to right; a longer one keeps its vertical rail.
pub const STEPS_ACROSS: usize = 4;

/// One step of a chain, cause first: what stands between two named edges. Most hold one
/// node; siblings (the resources of an Application, a group and its members) share one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WhyStep<'a> {
    /// Its nodes and the header of its group, top to bottom.
    pub lines: Vec<&'a WhyLine>,
    /// The edge to the step after it.
    pub out: Option<&'a WhyEdge>,
}

impl WhyStep<'_> {
    /// Its first node: the one its number stands for.
    pub fn first_node(&self) -> Option<&WhyNode> {
        self.lines.iter().find_map(|line| match line {
            WhyLine::Node(node) => Some(node.as_ref()),
            _ => None,
        })
    }

    /// Where the keyboard stops in it, top to bottom.
    pub fn stops(&self) -> Vec<ChainFocus> {
        self.lines
            .iter()
            .filter_map(|line| match line {
                WhyLine::Node(node) => Some(ChainFocus::Node(node.id)),
                WhyLine::Group(group) => Some(ChainFocus::Group(group.id)),
                WhyLine::Edge(_) => None,
            })
            .collect()
    }
}

/// The steps of a trace. The edge of each member of an unfolded group says the same words:
/// the first one is the edge to the step of the group, the others are left out.
pub fn steps(lines: &[WhyLine]) -> Vec<WhyStep<'_>> {
    let mut steps = Vec::new();
    let mut current = WhyStep::default();
    for (index, line) in lines.iter().enumerate() {
        match line {
            WhyLine::Edge(edge) if !edge.member => {
                current.out = Some(edge);
                steps.push(std::mem::take(&mut current));
            }
            WhyLine::Edge(_) => {}
            WhyLine::Group(_) => {
                if let Some(WhyLine::Edge(edge)) = lines.get(index + 1)
                    && edge.member
                    && !current.lines.is_empty()
                {
                    current.out = Some(edge);
                    steps.push(std::mem::take(&mut current));
                }
                current.lines.push(line);
            }
            WhyLine::Node(_) => current.lines.push(line),
        }
    }
    if !current.lines.is_empty() {
        steps.push(current);
    }
    steps
}

/// What j/k move through, top to bottom: the nodes and group headers, each once, then
/// "Autres pistes (n)" and, unfolded, its rows (rule R3).
pub fn focus_order(chain: &WhyChain) -> Vec<ChainFocus> {
    let mut order: Vec<ChainFocus> = Vec::new();
    for line in chain.drawn_lines() {
        let focus = match line {
            WhyLine::Node(node) => ChainFocus::Node(node.id),
            WhyLine::Group(group) => ChainFocus::Group(group.id),
            WhyLine::Edge(_) => continue,
        };
        if !order.contains(&focus) {
            order.push(focus);
        }
    }
    if let Some(others) = &chain.others {
        order.push(ChainFocus::OtherLeads);
        if others.open {
            order.extend(others.rows.iter().map(|row| ChainFocus::OtherTrack(row.id)));
        }
    }
    order
}

/// What Enter opens on each node: on a chain of the core, the object of the node; on an
/// adapter, the target of "Open <kind> ↵" (the cause), whatever node has the cursor, so
/// that ↵ does what its button says and nothing else. Nothing where "Open" is not
/// offered.
pub fn node_objects(chain: &WhyChain) -> Vec<(ChainFocus, ObjectKey)> {
    chain
        .nodes()
        .filter_map(|node| {
            let object = if chain.nodes_open {
                // The start of an adapter and a cause that does not exist have no object to
                // open: Enter there is the button.
                let open = || chain.open.as_ref().map(|open| open.target.clone());
                (node.object.clone()).or_else(|| (node.place != Place::Link).then(open)?)
            } else {
                chain.open.as_ref().map(|open| open.target.clone())
            };
            object.map(|object| (ChainFocus::Node(node.id), object))
        })
        .collect()
}

/// What a double click on node `id` opens: its object on a chain of the core, nothing
/// on an adapter.
pub fn double_click_object(chain: &WhyChain, id: u32) -> Option<ObjectKey> {
    if !chain.nodes_open {
        return None;
    }
    chain
        .nodes()
        .find(|node| node.id == id)
        .and_then(|node| node.object.clone())
}

/// `text` for the copy: the cluster values in it (`values`) that are not plain words
/// go in code spans, the rest is text (escaped by the writer). A plain word (ASCII
/// letters and digits) cannot turn into a link, a mention or an emoji where the copy is
/// pasted; anything else from the cluster could, outside code.
pub fn cluster_copy(text: &str, values: &[String]) -> CopyText {
    let mut copy = CopyText::default();
    let mut rest = text;
    loop {
        // The value found first in what is left, the longest at the same place.
        let next = values
            .iter()
            .filter(|value| !value.is_empty() && !is_plain_word(value))
            .filter_map(|value| rest.find(value.as_str()).map(|at| (at, value)))
            .min_by_key(|(at, value)| (*at, std::cmp::Reverse(value.len())));
        let Some((at, value)) = next else {
            break;
        };
        if at > 0 {
            copy.push_text(&rest[..at]);
        }
        copy.push_code(value.clone());
        rest = &rest[at + value.len()..];
    }
    if !rest.is_empty() || copy.0.is_empty() {
        copy.push_text(rest);
    }
    copy
}

/// ASCII letters and digits only (`Degraded`, `Deployment`, `invalid`).
fn is_plain_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
}

/// A node id from what the node stands for (its kind and name), at `base` or above:
/// stable across live updates, so that the cursor stays on its object.
fn stable_id(base: u32, parts: &[&str]) -> u32 {
    base + (reveal_key_of(parts) % 1_000_000_000) as u32
}

/// Makes the ids of `nodes` unique (two objects of the same hash: the second moves up).
fn unique_ids(nodes: &mut [WhyNode], taken: &[u32]) {
    let mut seen: BTreeSet<u32> = taken.iter().copied().collect();
    for node in nodes {
        while !seen.insert(node.id) {
            node.id = node.id.wrapping_add(1).max(100);
        }
    }
}

/// The first letter in capital ("store in error" reads "Store in error" next to "Not
/// ready" and "Degraded").
fn capitalized(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// `text` opens with the word `word`, ignoring case ("Renewing certificate…" opens
/// with "Renewing", not "Renew").
fn starts_with_word(text: &str, word: &str) -> bool {
    let word = word.trim();
    !word.is_empty()
        && text
            .get(..word.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(word))
        && text[word.len()..]
            .chars()
            .next()
            .is_none_or(|next| !next.is_alphanumeric())
}

/// A cluster string, cleaned for display.
fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

/// The text of a key cut at its placeholders, the values named in `mono` drawn in
/// mono, the others as text.
fn segments(
    catalog: &Catalog,
    key: &str,
    values: &[(&str, &str)],
    mono: &[&str],
) -> Vec<TextSegment> {
    let mono_values: Vec<&str> = values
        .iter()
        .filter(|(name, _)| mono.contains(name))
        .map(|(_, value)| *value)
        .collect();
    catalog
        .text_segments(key, values)
        .into_iter()
        .map(|segment| TextSegment {
            mono: segment.mono && mono_values.contains(&segment.text.as_str()),
            text: segment.text,
        })
        .collect()
}

/// One segment of plain text.
fn plain(text: String) -> Vec<TextSegment> {
    vec![TextSegment { text, mono: false }]
}

/// The first sentence of a message (up to the first ". "), at most 160 characters.
pub fn first_sentence(message: &str) -> String {
    let message = message.trim();
    let end = message.find(". ").map_or(message.len(), |at| at + 1);
    let sentence = &message[..end];
    const MAX: usize = 160;
    if sentence.chars().count() <= MAX {
        return sentence.to_string();
    }
    let cut: String = sentence.chars().take(MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// A UTC time as kd-core writes it in a summary (`2026-11-21 21:08:47 UTC`, or RFC 3339
/// `2026-11-13T18:20:00Z`), in milliseconds since the epoch.
pub fn parse_utc(text: &str) -> Option<UnixMillis> {
    let text = text.trim();
    let text = text
        .strip_suffix(" UTC")
        .or_else(|| text.strip_suffix('Z'))
        .unwrap_or(text);
    let (date, time) = text.split_once([' ', 'T'])?;
    let mut date_parts = date.splitn(3, '-').map(str::parse::<i64>);
    let (year, month, day) = (
        date_parts.next()?.ok()?,
        date_parts.next()?.ok()?,
        date_parts.next()?.ok()?,
    );
    let time = time.split(['.', '+']).next()?;
    let mut time_parts = time.splitn(3, ':').map(str::parse::<i64>);
    let (hour, minute, second) = (
        time_parts.next()?.ok()?,
        time_parts.next()?.ok()?,
        time_parts.next().unwrap_or(Ok(0)).ok()?,
    );
    let valid = (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..61).contains(&second);
    if !valid {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1_000)
}

/// "Kind name": the value of "Root cause".
fn cause_text(node: &WhyNode) -> String {
    format!("{} {}", node.kind, node.name)
}

/// "4 objects · Certificate Not ready": `count` objects under the cause and a phrase
/// about the start. `None` when nothing else is affected.
fn affected_text(catalog: &Catalog, count: u64, phrase: &str) -> Option<String> {
    (count > 0).then(|| {
        let objects = catalog.text_count(why_keys::OBJECTS, count, &[]);
        if phrase.is_empty() {
            objects
        } else {
            format!("{objects} · {phrase}")
        }
    })
}

/// The gravity of a cause of this tone.
fn gravity_of(tone: Tone) -> Option<Gravity> {
    match tone {
        Tone::Critical => Some(Gravity::Critical),
        Tone::Warning | Tone::Probable => Some(Gravity::Attention),
        Tone::Good | Tone::Neutral => None,
    }
}

/// "since 06:05".
fn since_text(catalog: &Catalog, at: UnixMillis, now: UnixMillis) -> String {
    catalog.text_with(why_keys::SINCE, &[("time", &catalog.date_time(at, now))])
}

/// The root-cause tag of a step of `tone`: red only when something fails.
fn root_tag(catalog: &Catalog, tone: Tone) -> WhyTag {
    WhyTag {
        class: if tone == Tone::Critical {
            "root"
        } else {
            "root warn"
        },
        text: catalog.text(keys::CHAIN_ROOT_CAUSE),
    }
}

/// The start tag.
fn start_tag(catalog: &Catalog) -> WhyTag {
    WhyTag {
        class: "start",
        text: catalog.text(why_keys::START),
    }
}

// ------------------------------------------------------------------ the core's chain

/// What the UI owns about a chain of the core: its unfolded groups and "Autres pistes".
#[derive(Debug, Clone, Copy)]
pub struct DocumentView<'a> {
    /// The sibling groups the user unfolded.
    pub expanded: &'a BTreeSet<u32>,
    /// "Autres pistes (n)" is unfolded.
    pub others_open: bool,
    /// The start stands for the object that is said to be the cause (the Pod of a Deployment,
    /// in the pane of the Issues screen): it is not tagged as one.
    pub stands_in: bool,
    /// The headline of the chain is drawn over it: the cause does not say it again. The pane
    /// of a problem has the title of the problem there instead.
    pub headed: bool,
}

/// The chain the core computed ([`ChainDocument`]). `context` is the context in use (the
/// copy names it), `now` the clock of the panel.
pub fn document_chain(
    catalog: &Catalog,
    document: &ChainDocument,
    view: DocumentView<'_>,
    context: Option<&str>,
    now: UnixMillis,
) -> WhyChain {
    let track = main_track(document);
    let cause_id = track.and_then(|track| track.nodes.first().copied());
    let cause = cause_id.and_then(|id| node(document, id));
    let mut lines = Vec::new();
    for item in main_items(document, view.expanded) {
        match item {
            ChainItem::Node { id, member } => {
                if let Some(found) = node(document, id) {
                    lines.push(WhyLine::Node(Box::new(document_node(
                        catalog, document, found, member, cause_id, view, now,
                    ))));
                }
            }
            ChainItem::Edge {
                edge,
                upward,
                member,
            } => {
                if let Some(found) = document.edges.get(edge) {
                    lines.push(WhyLine::Edge(WhyEdge {
                        key: format!("e{edge}-{member}"),
                        label: safe(&catalog.edge_label(found)),
                        upward,
                        member,
                    }));
                }
            }
            ChainItem::Group { group, expanded } => {
                let Some(found) = document.groups.iter().find(|found| found.id == group) else {
                    continue;
                };
                let kind = found
                    .members
                    .first()
                    .and_then(|id| node(document, *id))
                    .map_or(Kind::Pod, |member| member.object.kind);
                lines.push(WhyLine::Group(WhyGroup {
                    id: group,
                    summary: safe(&catalog.sibling_summary(found, kind)),
                    hidden: (!expanded)
                        .then(|| catalog.group_hidden(found.members.len().saturating_sub(1))),
                    expanded,
                }));
            }
        }
    }
    let header = document_header(catalog, document, cause, now);
    let others = document_others(catalog, document, view.others_open, now);
    let live = match (document.label.all_live, document.label.based_on) {
        (false, Some(at)) => Live {
            text: catalog.text_with(
                keys::CHAIN_BASED_ON,
                &[("time", &catalog.date_time(at, now))],
            ),
            on: false,
        },
        _ => Live {
            text: catalog.text_with(
                keys::CHAIN_LIVE_AT,
                &[("time", &catalog.time(document.computed_at))],
            ),
            on: true,
        },
    };
    let updated = document.label.conclusion_updated_at.map(|at| {
        catalog.text_with(
            keys::CHAIN_CONCLUSION_UPDATED,
            &[("time", &catalog.date_time(at, now))],
        )
    });
    let open = (!cause.is_some_and(is_missing)).then(|| OpenAction {
        label: safe(&catalog.open_button(cause)),
        target: cause.map_or_else(|| document.start.clone(), |cause| cause.object.clone()),
    });
    WhyChain {
        start: document.start.clone(),
        header,
        lines,
        others,
        live: Some(live),
        updated,
        outcome: catalog.outcome_text(document, now).map(|text| safe(&text)),
        deleted: matches!(document.outcome, ChainOutcome::StartDeleted { .. }),
        quiet: None,
        aside: None,
        notes: Vec::new(),
        facts: None,
        open,
        reveal_key: conclusion_key(document),
        json: true,
        nodes_open: true,
        copy: catalog.chain_copy(document, view.stands_in, context, now),
    }
}

/// One node of a chain of the core.
fn document_node(
    catalog: &Catalog,
    document: &ChainDocument,
    found: &ChainNode,
    member: bool,
    cause_id: Option<u32>,
    view: DocumentView<'_>,
    now: UnixMillis,
) -> WhyNode {
    let place = if cause_id == Some(found.id) {
        Place::Cause
    } else if found.role == NodeRole::Start {
        Place::Start
    } else {
        Place::Link
    };
    let tags = node_tags(document, found, view.stands_in)
        .into_iter()
        .map(|tag| match tag {
            NodeTag::RootCause => root_tag(catalog, node_tone(document, found)),
            NodeTag::ProbableLead if place == Place::Cause || found.role == NodeRole::Cause => {
                WhyTag {
                    class: "prob",
                    text: catalog.text(why_keys::PROBABLE_CAUSE),
                }
            }
            NodeTag::ProbableLead => WhyTag {
                class: "prob",
                text: catalog.text(keys::CHAIN_PROBABLE_LEAD),
            },
            NodeTag::StartingPoint => document_start_tag(catalog, document, found, view, member),
        })
        .collect();
    let label = capitalized(&safe(&catalog.node_label(found, now)));
    // The cause says its own state in its sentence ("The store reports an error"): its
    // rule sentence is the headline already. Nothing when that would repeat the
    // headline or the state.
    let sentence = if place == Place::Cause {
        let own = ChainNode {
            rule: None,
            ..found.clone()
        };
        let sentence = safe(&catalog.node_sentence(&own, now));
        let headline = safe(&catalog.cause_sentence(document, found, now));
        // A headline may put words of its own before it ("Untracked cause: ").
        let is_said = view.headed && headline.to_lowercase().ends_with(&sentence.to_lowercase());
        if is_said || sentence == headline || sentence.to_lowercase() == label.to_lowercase() {
            String::new()
        } else {
            sentence
        }
    } else {
        safe(&catalog.node_sentence(found, now))
    };
    let (state, state_parts) = state_of(vec![part(
        label,
        kd_catalog::chain_look::reason_tone(found.reason),
    )]);
    WhyNode {
        id: found.id,
        kind: safe(kind_label(found)),
        icon: NodeIcon::Kind,
        object: (!is_missing(found)).then(|| found.object.clone()),
        name: safe(&qualified_name(found)),
        sentence,
        state,
        state_parts,
        tone: node_tone(document, found),
        place,
        tags,
        raw: found.raw_message.as_deref().map(|message| WhyRaw {
            head: safe(&catalog.raw_box_head(found, now)),
            message: safe(message),
        }),
        absent: is_absent(found),
        member,
        badge: catalog.node_badge(found, now).map(|badge| safe(&badge)),
        // The copy of a chain of the core is written by kd-catalog from the document.
        cluster: Vec::new(),
    }
}

/// "Start", or "Start · +2 Pods" while the siblings of the start are folded.
fn document_start_tag(
    catalog: &Catalog,
    document: &ChainDocument,
    start: &ChainNode,
    view: DocumentView<'_>,
    member: bool,
) -> WhyTag {
    let hidden = start
        .group
        .filter(|group| !view.expanded.contains(group) && !member)
        .and_then(|group| document.groups.iter().find(|found| found.id == group))
        .map_or(0, |group| group.members.len().saturating_sub(1));
    if hidden == 0 {
        return start_tag(catalog);
    }
    WhyTag {
        class: "start",
        text: catalog.text_with(
            why_keys::START_MORE,
            &[
                ("count", &catalog.count(hidden as u64)),
                (
                    "kinds",
                    if hidden == 1 {
                        kind_label(start)
                    } else {
                        catalog.kind_plural(start.object.kind)
                    },
                ),
            ],
        ),
    }
}

/// The header of a chain of the core.
fn document_header(
    catalog: &Catalog,
    document: &ChainDocument,
    cause: Option<&ChainNode>,
    now: UnixMillis,
) -> WhyHeader {
    let track = main_track(document);
    let Some(cause) = cause else {
        let heading = catalog.chain_heading(document);
        let headline = [
            (heading.before, false),
            (heading.mono, true),
            (heading.after, false),
        ]
        .into_iter()
        .filter(|(text, _)| !text.is_empty())
        .map(|(text, mono)| TextSegment {
            text: safe(&text),
            mono,
        })
        .collect();
        return WhyHeader {
            headline,
            ..WhyHeader::default()
        };
    };
    // What was read a while ago is less sure, not less serious.
    let gravity = track.map(|track| match (track.severity, track.certainty) {
        (TrackSeverity::Error, Certainty::Certain) => Gravity::Critical,
        (TrackSeverity::Error, Certainty::Probable) if track.dated => Gravity::Critical,
        _ => Gravity::Attention,
    });
    // Under the cause: the other nodes of the main track and the hidden siblings of
    // their groups.
    let below: u64 = track.map_or(0, |track| {
        let nodes = track.nodes.len().saturating_sub(1);
        let siblings: usize = track
            .nodes
            .iter()
            .skip(1)
            .filter_map(|id| node(document, *id))
            .filter_map(|found| found.group)
            .collect::<BTreeSet<u32>>()
            .into_iter()
            .filter_map(|group| document.groups.iter().find(|found| found.id == group))
            .map(|group| group.members.len().saturating_sub(1))
            .sum();
        (nodes + siblings) as u64
    });
    let phrase = start_node(document)
        .map(|start| {
            let group = start
                .group
                .and_then(|group| document.groups.iter().find(|found| found.id == group))
                .filter(|group| group.members.len() > 1);
            match group {
                Some(group) => catalog.sibling_summary(group, start.object.kind),
                None => format!("{} {}", kind_label(start), catalog.node_label(start, now)),
            }
        })
        .unwrap_or_default();
    WhyHeader {
        gravity,
        probable: cause.certainty == Certainty::Probable
            || track.is_some_and(|track| track.certainty == Certainty::Probable),
        since: cause.message_at.map(|at| since_text(catalog, at, now)),
        headline: plain(safe(&catalog.cause_sentence(document, cause, now))),
        cause: Some(safe(&format!(
            "{} {}",
            kind_label(cause),
            qualified_name(cause)
        ))),
        affected: affected_text(catalog, below, &safe(&phrase)),
        rows: Vec::new(),
        cluster: Vec::new(),
    }
}

/// "Autres pistes (n)" of a chain of the core.
fn document_others(
    catalog: &Catalog,
    document: &ChainDocument,
    open: bool,
    now: UnixMillis,
) -> Option<OtherLeads> {
    let others = other_tracks(document);
    if others.is_empty() {
        return None;
    }
    let badge = |track: &kd_api::chain::ChainTrack| {
        let empty = kd_api::Params::new();
        let params = track
            .nodes
            .first()
            .and_then(|id| node(document, *id))
            .map_or(&empty, |cause| &cause.params);
        safe(&catalog.label(track.rule, params, now))
    };
    let rows = others
        .iter()
        .map(|track| {
            let cause = track.nodes.first().and_then(|id| node(document, *id));
            OtherRow {
                id: track.id,
                severity: match track.severity {
                    TrackSeverity::Error => "crit",
                    TrackSeverity::Warning => "warn",
                },
                sentence: safe(&catalog.track_sentence(document, track, now)),
                who: cause.map(|cause| {
                    (
                        safe(kd_catalog::node_kind_name(cause)),
                        safe(&qualified_name(cause)),
                    )
                }),
                probable: (track.certainty == Certainty::Probable)
                    .then(|| catalog.text(keys::CHAIN_PROBABLE_LEAD)),
            }
        })
        .collect();
    Some(OtherLeads {
        label: catalog.other_leads(others.len()),
        summary: others.first().map(badge).unwrap_or_default(),
        open,
        rows,
    })
}

/// The heading of a chain asked for and not there yet, from its start alone.
pub fn waiting_heading(catalog: &Catalog, start: &ObjectKey) -> Vec<TextSegment> {
    let heading = catalog.start_heading(start);
    [
        (heading.before, false),
        (heading.mono, true),
        (heading.after, false),
    ]
    .into_iter()
    .filter(|(text, _)| !text.is_empty())
    .map(|(text, mono)| TextSegment {
        text: safe(&text),
        mono,
    })
    .collect()
}

// ------------------------------------------------------------------ the adapters' copy

/// The copy of a chain of an adapter: its headline, its eyebrow and "Root cause", every
/// node (folded ones too) with its raw message, the edges, the notes and the facts.
fn summary_copy(
    catalog: &Catalog,
    chain: &WhyChain,
    all_lines: &[WhyLine],
    aside_lines: &[WhyLine],
    context: Option<&str>,
) -> CopyChain {
    let mut heading = CopyText::default();
    for segment in &chain.header.headline {
        if segment.mono {
            heading.push_code(segment.text.clone());
        } else {
            heading.append(cluster_copy(&segment.text, &chain.header.cluster));
        }
    }
    let mut summary = Vec::new();
    if let Some(context) = context {
        summary.push(catalog.copy_context(context));
    }
    let mut parts = Vec::new();
    if let Some(gravity) = chain.header.gravity {
        parts.push(CopyText::text(gravity_text(catalog, gravity)));
    }
    if let Some(since) = &chain.header.since {
        parts.push(CopyText::text(since.clone()));
    }
    if let Some(affected) = &chain.header.affected {
        parts.push(cluster_copy(
            &catalog.text_with(
                why_keys::LABEL_VALUE,
                &[
                    ("label", &catalog.text(why_keys::AFFECTED)),
                    ("value", affected),
                ],
            ),
            &chain.header.cluster,
        ));
    }
    for (label, value) in &chain.header.rows {
        parts.push(CopyText::text(catalog.text_with(
            why_keys::LABEL_VALUE,
            &[("label", label), ("value", value)],
        )));
    }
    // A quiet "Why?" names its object in its heading and says nothing more: no line
    // repeats it.
    if parts.is_empty()
        && chain.quiet.is_none()
        && let Some(start) = all_lines.iter().rev().find_map(|line| match line {
            WhyLine::Node(node) => node.state.as_ref().map(|state| (state, &node.cluster)),
            _ => None,
        })
    {
        parts.push(cluster_copy(start.0, start.1));
    }
    if !parts.is_empty() {
        summary.push(CopyText::joined(parts, " · "));
    }
    let copy_lines = |lines: &[WhyLine]| -> Vec<CopyLine> {
        lines
            .iter()
            .filter_map(|line| match line {
                WhyLine::Node(node) => Some(CopyLine::Node(copy_node(node))),
                WhyLine::Edge(edge) => Some(CopyLine::Edge {
                    upward: edge.upward,
                    label: CopyText::text(edge.label.clone()),
                }),
                WhyLine::Group(_) => None,
            })
            .collect()
    };
    let note_copy = |note: &WhyNote| {
        let mut line = cluster_copy(&note.text, &note.cluster);
        if let Some(command) = &note.command {
            line.push_text(" ");
            line.push_code(command.clone());
        }
        CopyLine::Note(line)
    };
    let mut lines = copy_lines(all_lines);
    // The aside: its title, its line, its steps (numbered after the chain).
    if let Some(aside) = &chain.aside {
        lines.push(CopyLine::Note(CopyText::text(aside.title.clone())));
        lines.extend(aside.note.iter().map(note_copy));
        lines.extend(copy_lines(aside_lines));
    }
    lines.extend(chain.notes.iter().map(note_copy));
    let lists = chain
        .facts
        .iter()
        .map(|facts| CopyList {
            title: CopyText::text(facts.title.clone()),
            items: facts
                .rows
                .iter()
                .map(|(label, value, _)| {
                    let mut item = CopyText::default();
                    for segment in catalog
                        .text_segments(why_keys::LABEL_VALUE, &[("label", label), ("value", value)])
                    {
                        if segment.mono && segment.text == *value {
                            item.push_code(segment.text);
                        } else {
                            item.push_text(segment.text);
                        }
                    }
                    item
                })
                .collect(),
        })
        .collect();
    CopyChain {
        heading,
        summary,
        lines,
        lists,
    }
}

/// One node in the copy: kind, `ns/name`, tags and state; its sentence; its raw message.
/// What comes from the cluster is in code unless it is a plain word ([`cluster_copy`]).
fn copy_node(node: &WhyNode) -> CopyNode {
    let mut header = cluster_copy(&node.kind, &node.cluster);
    header.push_text(" ");
    header.push_code(node.name.clone());
    for tag in &node.tags {
        header.push_text(" · ");
        header.push_text(tag.text.clone());
    }
    if let Some(state) = &node.state {
        header.push_text(" · ");
        header.append(cluster_copy(state, &node.cluster));
    }
    CopyNode {
        header,
        sentence: cluster_copy(&node.sentence, &node.cluster),
        codes: None,
        raw: node.raw.as_ref().map(|raw| CopyRaw {
            head: raw.head.clone(),
            message: raw.message.clone(),
        }),
    }
}

/// "Critical", "Needs attention".
pub fn gravity_text(catalog: &Catalog, gravity: Gravity) -> String {
    catalog.text(match gravity {
        Gravity::Critical => why_keys::CRITICAL,
        Gravity::Attention => why_keys::ATTENTION,
    })
}

/// The lines of an adapter from its blocks, top to bottom: the edges between two
/// blocks, the folded group, the members of an unfolded one. `edge` names the edge
/// between an upper and a lower block, and says whether its arrow points up.
fn adapter_lines(
    blocks: &[Block],
    expanded: bool,
    edge: impl Fn(BlockKind, BlockKind) -> Option<(String, bool)>,
) -> Vec<WhyLine> {
    let mut lines = Vec::new();
    let mut upper: Option<(BlockKind, u32)> = None;
    for block in blocks {
        let (kind, first_id) = block.head();
        if let Some((upper_kind, upper_id)) = upper
            && let Some((label, upward)) = edge(upper_kind, kind)
        {
            lines.push(WhyLine::Edge(WhyEdge {
                key: format!("e{upper_id}-{first_id}"),
                label,
                upward,
                member: false,
            }));
        }
        match block {
            Block::Node(_, node) => lines.push(WhyLine::Node(node.clone())),
            Block::Group {
                summary, members, ..
            } => {
                lines.push(WhyLine::Group(WhyGroup {
                    id: SIBLINGS_GROUP,
                    summary: summary.clone(),
                    hidden: None,
                    expanded: expanded && !members.is_empty(),
                }));
                if expanded {
                    for member in members {
                        let mut member = member.clone();
                        member.member = true;
                        lines.push(WhyLine::Node(Box::new(member)));
                    }
                }
            }
        }
        upper = Some((kind, block.last_id()));
    }
    lines
}

/// The lines of an adapter with every group unfolded (the copy).
fn all_lines(
    blocks: &[Block],
    edge: impl Fn(BlockKind, BlockKind) -> Option<(String, bool)>,
) -> Vec<WhyLine> {
    adapter_lines(blocks, true, edge)
        .into_iter()
        .filter(|line| !matches!(line, WhyLine::Group(_)))
        .collect()
}

/// What a block of an adapter is, for its edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    /// A resource of an Application.
    Resource,
    /// The last sync of an Application.
    Sync,
    /// A condition of an Application that is not about its sync.
    Condition,
    /// The Application.
    Application,
    /// A Challenge.
    Challenge,
    /// The Order.
    Order,
    /// The CertificateRequest.
    Request,
    /// The Certificate.
    Certificate,
    /// The class of an Ingress.
    IngressClass,
    /// The TLS Secret of an Ingress.
    TlsSecret,
    /// A Pod a Service selects.
    Pod,
    /// The EndpointSlice of a Service.
    EndpointSlice,
    /// The workload whose Pods a Service selects.
    Workload,
    /// A Service.
    Service,
    /// An Ingress.
    Ingress,
    /// The class of a Gateway.
    GatewayClass,
    /// A Gateway.
    Gateway,
    /// An HTTPRoute.
    HttpRoute,
    /// What keeps an object that is being deleted.
    Keeper,
    /// A finalizer of it.
    Finalizer,
    /// The object that is being deleted.
    Leaving,
    /// The NodePool that is full, or the NodeClaim that does not arrive.
    NodeSource,
    /// The HorizontalPodAutoscaler of a workload.
    Scaler,
    /// Another autoscaler on the same Pods.
    OtherScaler,
    /// The ScaledObject, or the ScaledJob, of KEDA.
    Keda,
    /// The API that serves the metrics of an autoscaler.
    MetricsApi,
    /// What refuses the Pods of a workload: a quota, a webhook, the level of a Namespace.
    Refuser,
    /// The ServiceAccount the Pods name.
    Account,
}

/// A block of an adapter: one node, or the folded group of siblings.
#[derive(Debug, Clone)]
enum Block {
    /// One node.
    Node(BlockKind, Box<WhyNode>),
    /// The siblings past [`SHOWN_SIBLINGS`].
    Group {
        /// Their kind.
        kind: BlockKind,
        /// "+2 more resources out of sync".
        summary: String,
        /// The members the app holds.
        members: Vec<WhyNode>,
    },
}

impl Block {
    /// Its kind and the id that starts it (the group id for a group).
    fn head(&self) -> (BlockKind, u32) {
        match self {
            Block::Node(kind, node) => (*kind, node.id),
            Block::Group { kind, .. } => (*kind, 1_000 + SIBLINGS_GROUP),
        }
    }

    /// The id that ends it.
    fn last_id(&self) -> u32 {
        match self {
            Block::Node(_, node) => node.id,
            Block::Group { .. } => 1_000 + SIBLINGS_GROUP,
        }
    }
}

/// The blocks of siblings: the first [`SHOWN_SIBLINGS`] minus `taken` as nodes, the
/// rest in a group ("+n more").
fn sibling_blocks(
    kind: BlockKind,
    siblings: Vec<WhyNode>,
    taken: usize,
    extra: u32,
    summary: impl Fn(u64) -> String,
) -> Vec<Block> {
    let shown = SHOWN_SIBLINGS.saturating_sub(taken);
    let mut blocks: Vec<Block> = Vec::new();
    let mut rest = Vec::new();
    for (index, node) in siblings.into_iter().enumerate() {
        if index < shown {
            blocks.push(Block::Node(kind, Box::new(node)));
        } else {
            rest.push(node);
        }
    }
    let hidden = rest.len() as u64 + u64::from(extra);
    if hidden > 0 {
        blocks.push(Block::Group {
            kind,
            summary: summary(hidden),
            members: rest,
        });
    }
    blocks
}

// ------------------------------------------------------------------ one node

/// What the one-node "Why?" of an issue reads: its cause as the issue knows it (a
/// Deployment, a Node, a claim, an Application or a Certificate before its detail is
/// read, a resolved issue).
#[derive(Debug, Clone)]
pub struct NodeInput<'a> {
    /// The cause.
    pub key: &'a ObjectKey,
    /// Its Kubernetes kind (`Deployment`).
    pub kind: &'a str,
    /// Its state as the cluster spells it (`4/6`, `NotReady`, `OutOfSync`, the `Ready`
    /// of a Certificate).
    pub state: Option<&'a str>,
    /// Its raw message.
    pub message: Option<&'a str>,
    /// The time of the message.
    pub message_at: Option<UnixMillis>,
    /// How bad (the eyebrow and the point).
    pub gravity: Option<Gravity>,
    /// The title of the issue: the headline (and the heading of the copy).
    pub headline: &'a str,
    /// "6 objects · 3 Pods can't start".
    pub affected: Option<&'a str>,
    /// "since 06:05".
    pub since: Option<String>,
    /// The id the reveal is keyed on (the issue).
    pub reveal: &'a str,
}

/// The one-node "Why?" of an issue: its cause, its state, its raw message in the box of
/// the cause. Enter (and "Open <kind> ↵") opens the cause; nothing here is asked for.
pub fn node_chain(catalog: &Catalog, input: NodeInput<'_>, context: Option<&str>) -> WhyChain {
    let tone = match input.gravity {
        Some(Gravity::Critical) => Tone::Critical,
        Some(Gravity::Attention) => Tone::Warning,
        None => Tone::Neutral,
    };
    let state = input.state.map(|state| match input.kind {
        // The `Ready` cell of a Certificate reads as a state, never as `False`.
        "Certificate" => ready_text(catalog, state),
        _ => safe(state),
    });
    let raw = input
        .message
        .filter(|message| !message.trim().is_empty())
        .map(|message| {
            let head = state.clone().unwrap_or_else(|| safe(input.kind));
            WhyRaw {
                head: match input.message_at {
                    Some(at) => catalog.text_with(
                        keys::CHAIN_STATE_AT,
                        &[("state", &head), ("time", &catalog.time(at))],
                    ),
                    None => head,
                },
                message: safe(message),
            }
        });
    let (state_text, state_parts) = state_of(vec![part(state.clone().unwrap_or_default(), tone)]);
    let name = safe(&qualified_key(input.key));
    let mut cluster = vec![safe(input.kind)];
    cluster.extend(state.clone());
    let node = WhyNode {
        id: 0,
        kind: safe(input.kind),
        icon: NodeIcon::Kind,
        object: Some(input.key.clone()),
        name: name.clone(),
        sentence: String::new(),
        state: state_text,
        state_parts,
        tone,
        place: Place::Cause,
        // "Root cause" only for an object that fails or needs attention: a watched or a
        // resolved issue draws its object neutral, with no tag.
        tags: input
            .gravity
            .map(|_| root_tag(catalog, tone))
            .into_iter()
            .collect(),
        raw,
        absent: false,
        member: false,
        badge: None,
        cluster,
    };
    let lines = vec![WhyLine::Node(Box::new(node))];
    let open = (input.key.kind != Kind::Owner).then(|| OpenAction {
        label: safe(&catalog.open_kind(input.kind)),
        target: input.key.clone(),
    });
    let mut chain = WhyChain {
        start: input.key.clone(),
        header: WhyHeader {
            gravity: input.gravity,
            since: input.since,
            headline: plain(safe(input.headline)),
            cause: Some(format!("{} {name}", safe(input.kind))),
            probable: false,
            affected: input.affected.map(safe),
            rows: Vec::new(),
            cluster: Vec::new(),
        },
        lines,
        others: None,
        live: None,
        updated: None,
        outcome: None,
        deleted: false,
        quiet: None,
        aside: None,
        notes: Vec::new(),
        facts: None,
        open,
        reveal_key: reveal_key_of(&["issue", input.reveal]),
        json: false,
        nodes_open: false,
        copy: CopyChain::default(),
    };
    chain.copy = summary_copy(catalog, &chain, &chain.lines, &[], context);
    chain
}

// ------------------------------------------------------------------ Argo CD

/// A managed resource of an Application that is not synced or not healthy, read from
/// its summary line (`Deployment payments/api · OutOfSync · Degraded : message`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgoResource {
    /// Its kind.
    pub kind: String,
    /// Its namespace.
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
    /// Its sync and health statuses that are not fine.
    pub statuses: Vec<String>,
    /// The message of its health.
    pub message: Option<String>,
}

/// Reads a resource line of the summary of an Application (kd-core writes
/// `Kind ns/name · status… : message`; a kind, a name and a status hold no space).
pub fn parse_resource(line: &str) -> Option<ArgoResource> {
    let (head, message) = match line.split_once(" : ") {
        Some((head, message)) => (head, Some(message.trim()).filter(|text| !text.is_empty())),
        None => (line, None),
    };
    let mut parts = head.split(" · ");
    let (kind, qualified) = parts.next()?.trim().split_once(' ')?;
    let (namespace, name) = match qualified.split_once('/') {
        Some((namespace, name)) => (Some(namespace.to_string()), name.to_string()),
        None => (None, qualified.to_string()),
    };
    Some(ArgoResource {
        kind: kind.to_string(),
        namespace,
        name,
        statuses: parts.map(|status| status.trim().to_string()).collect(),
        message: message.map(str::to_string),
    })
}

/// The tone of one Argo CD status.
fn argo_status_tone(status: &str) -> Tone {
    match status {
        "Degraded" | "Missing" => Tone::Critical,
        "OutOfSync" | "Suspended" => Tone::Warning,
        "Synced" | "Healthy" => Tone::Good,
        _ => Tone::Neutral,
    }
}

/// The tone of the statuses of an Argo CD object: the worst of them.
fn argo_tone(statuses: &[&str]) -> Tone {
    let tones: Vec<Tone> = statuses
        .iter()
        .map(|status| argo_status_tone(status))
        .collect();
    if tones.contains(&Tone::Critical) {
        Tone::Critical
    } else if tones.contains(&Tone::Warning) {
        Tone::Warning
    } else if !tones.is_empty() && tones.iter().all(|tone| *tone == Tone::Good) {
        Tone::Good
    } else {
        Tone::Neutral
    }
}

/// The statuses of an Argo CD object as the parts of its state, each in its tone.
fn argo_state(statuses: &[&str]) -> (Option<String>, Vec<StatePart>) {
    state_of(
        statuses
            .iter()
            .map(|status| part(safe(status), argo_status_tone(status)))
            .collect(),
    )
}

/// A condition of an Application, read from its summary line (kd-core writes
/// `Type : message`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgoCondition {
    /// Its type (`SyncError`, `InvalidSpecError`, `OrphanedResourceWarning`).
    pub kind: String,
    /// Its message.
    pub message: String,
    /// The summary line as kd-core wrote it.
    pub line: String,
}

impl ArgoCondition {
    /// Reads a condition line.
    pub fn parse(line: &str) -> ArgoCondition {
        let (kind, message) = match line.split_once(" : ") {
            Some((kind, message)) => (kind.trim(), message.trim()),
            None => (line.trim(), ""),
        };
        ArgoCondition {
            kind: kind.to_string(),
            message: message.to_string(),
            line: line.trim().to_string(),
        }
    }

    /// A condition about the sync: the node of the last sync carries it.
    fn is_sync(&self) -> bool {
        matches!(self.kind.as_str(), "SyncError" | "ComparisonError")
    }

    /// An `…Error` fails; any other condition (`…Warning`) needs attention.
    fn tone(&self) -> Tone {
        if self.kind.ends_with("Error") {
            Tone::Critical
        } else {
            Tone::Warning
        }
    }
}

/// What the Argo CD adapter reads: the Application, its summary lines (`None` while
/// its detail is read), and the statuses of its row.
#[derive(Debug, Clone, Copy)]
pub struct ArgoInput<'a> {
    /// The Application.
    pub key: &'a ObjectKey,
    /// The summary lines of its detail.
    pub fields: Option<&'a [SummaryField]>,
    /// What it deploys: only the host knows which of these resources are in this cluster.
    pub depth: Option<&'a ApplicationDepth>,
    /// `Sync Status` of its row.
    pub row_sync: Option<&'a str>,
    /// `Health Status` of its row.
    pub row_health: Option<&'a str>,
}

/// The node ids of the Argo CD adapter: the Application, its last sync, and the base
/// of the ids of its resources and conditions ([`stable_id`]).
const APP_ID: u32 = 0;
const SYNC_ID: u32 = 1;
const RESOURCE_ID: u32 = 100;

/// The last operation of an Application, read from its summary.
struct LastSync<'a> {
    /// Its phase (`Failed`, `Succeeded`, `Running`).
    phase: Option<String>,
    /// The phase says it failed.
    failed: bool,
    /// The phase says it runs (`Running`, `Terminating`): its message says what it
    /// waits on.
    running: bool,
    /// When it ended.
    finished: Option<UnixMillis>,
    /// Its message.
    message: Option<String>,
    /// The `SyncError` and `ComparisonError` conditions.
    conditions: Vec<&'a ArgoCondition>,
    /// The revision synced.
    revision: Option<String>,
}

/// The "Why?" of an Application. `expanded` says whether the folded resources are
/// unfolded.
pub fn argo_chain(
    catalog: &Catalog,
    input: ArgoInput<'_>,
    expanded: bool,
    context: Option<&str>,
    now: UnixMillis,
) -> WhyState {
    let Some(lines) = input.fields else {
        return WhyState::Waiting {
            heading: vec![TextSegment {
                text: safe(&input.key.name),
                mono: true,
            }],
            line: catalog.text(argo_keys::WHY_LOADING),
        };
    };
    let all = |label: &str| -> Vec<&str> {
        lines
            .iter()
            .filter(|line| line.label == label)
            .map(|line| line.value.as_str())
            .collect()
    };
    let one = |label: &str| all(label).first().map(|value| value.to_string());
    // The statuses of the summary are newer than those of the row.
    let sync = one(argo_fields::SYNC)
        .or(input.row_sync.map(str::to_string))
        .unwrap_or_default();
    let health = one(argo_fields::HEALTH)
        .or(input.row_health.map(str::to_string))
        .unwrap_or_default();
    let mut resources: Vec<ArgoResource> = all(argo_fields::RESOURCE)
        .into_iter()
        .filter_map(parse_resource)
        .collect();
    // Worst first, in summary order otherwise.
    resources.sort_by_key(|resource| {
        let statuses: Vec<&str> = resource.statuses.iter().map(String::as_str).collect();
        match argo_tone(&statuses) {
            Tone::Critical => 0,
            Tone::Warning => 1,
            _ => 2,
        }
    });
    let extra: u32 = one(argo_fields::MORE_RESOURCES)
        .and_then(|count| count.parse().ok())
        .unwrap_or(0);
    let conditions: Vec<ArgoCondition> = all(argo_fields::CONDITION)
        .into_iter()
        .map(ArgoCondition::parse)
        .collect();
    let phase = one(argo_fields::OPERATION);
    let last_sync = LastSync {
        failed: matches!(phase.as_deref(), Some("Failed" | "Error")),
        running: matches!(phase.as_deref(), Some("Running" | "Terminating")),
        phase,
        finished: one(argo_fields::OPERATION_FINISHED).and_then(|at| parse_utc(&at)),
        message: one(argo_fields::OPERATION_MESSAGE),
        conditions: conditions.iter().filter(|found| found.is_sync()).collect(),
        revision: one(argo_fields::REVISION),
    };
    let failed = last_sync.failed;
    let running = last_sync.running;
    let health_message = one(argo_fields::HEALTH_MESSAGE);
    let app_name = safe(&input.key.name);
    let qualified_app = match &input.key.namespace {
        Some(namespace) => safe(&format!("{namespace}/{}", input.key.name)),
        None => app_name.clone(),
    };
    let app_statuses: Vec<&str> = [sync.as_str(), health.as_str()]
        .into_iter()
        .filter(|status| !status.is_empty())
        .collect();
    let (app_state, app_parts) = argo_state(&app_statuses);
    let app_state_text = app_state.clone().unwrap_or_default();
    let app_cluster: Vec<String> = app_statuses.iter().map(|status| safe(status)).collect();
    let facts = argo_facts(catalog, lines, now);
    let synced_and_healthy = sync == "Synced" && health == "Healthy";
    let fine = synced_and_healthy
        && resources.is_empty()
        && extra == 0
        && conditions.is_empty()
        && !failed
        && !running;
    let open_app = OpenAction {
        label: catalog.open_kind("Application"),
        target: input.key.clone(),
    };
    if fine {
        let mut chain = WhyChain {
            start: input.key.clone(),
            header: WhyHeader {
                headline: segments(
                    catalog,
                    why_keys::ARGO_FINE_HEADING,
                    &[("name", &app_name)],
                    &["name"],
                ),
                ..WhyHeader::default()
            },
            lines: Vec::new(),
            others: None,
            live: None,
            updated: None,
            outcome: None,
            deleted: false,
            quiet: Some(catalog.text(argo_keys::WHY_FINE)),
            aside: None,
            notes: Vec::new(),
            facts,
            open: Some(open_app),
            reveal_key: reveal_key_of(&[input.key.name.as_str(), "fine"]),
            json: false,
            nodes_open: false,
            copy: CopyChain::default(),
        };
        chain.copy = summary_copy(catalog, &chain, &[], &[], context);
        return WhyState::Shown(Box::new(chain));
    }
    // The nodes: the resources, the last sync, the other conditions, the Application.
    let mut resource_nodes: Vec<WhyNode> = resources
        .iter()
        .map(|resource| argo_resource_node(catalog, resource, deployed_key(input.depth, resource)))
        .collect();
    unique_ids(&mut resource_nodes, &[APP_ID, SYNC_ID]);
    let mut condition_nodes: Vec<WhyNode> = conditions
        .iter()
        .filter(|found| !found.is_sync())
        .map(|found| argo_condition_node(catalog, found))
        .collect();
    let taken: Vec<u32> = [APP_ID, SYNC_ID]
        .into_iter()
        .chain(resource_nodes.iter().map(|node| node.id))
        .collect();
    unique_ids(&mut condition_nodes, &taken);
    let mut sync_node = (failed || running || !last_sync.conditions.is_empty())
        .then(|| argo_sync_node(catalog, &last_sync, now));
    let count = resources.len() as u64 + u64::from(extra);
    let app_sentence = if count > 0 {
        catalog.text_count(why_keys::ARGO_APP, count, &[])
    } else if synced_and_healthy {
        catalog.text(why_keys::ARGO_APP_FINE)
    } else if app_statuses.iter().any(|status| {
        matches!(
            *status,
            "Missing" | "Degraded" | "Suspended" | "Progressing" | "OutOfSync"
        )
    }) {
        argo_state_sentence(catalog, &app_statuses)
    } else {
        let known = |status: &str| !matches!(status, "" | "Unknown");
        catalog.text(match (known(&sync), known(&health)) {
            (false, true) => why_keys::ARGO_APP_SYNC_UNKNOWN,
            (true, false) => why_keys::ARGO_APP_HEALTH_UNKNOWN,
            _ => why_keys::ARGO_APP_UNKNOWN,
        })
    };
    let mut app = WhyNode {
        id: APP_ID,
        kind: "Application".to_string(),
        icon: NodeIcon::Kind,
        object: Some(input.key.clone()),
        name: qualified_app,
        sentence: app_sentence,
        state: app_state,
        state_parts: app_parts,
        tone: argo_tone(&app_statuses),
        place: Place::Start,
        tags: vec![start_tag(catalog)],
        raw: health_message.as_deref().map(|message| WhyRaw {
            head: safe(&health),
            message: safe(message),
        }),
        absent: false,
        member: false,
        badge: None,
        cluster: app_cluster.clone(),
    };
    // The cause: the most specific red node with a message (a resource, the last sync,
    // an `…Error` condition); then, unless a sync runs (what it waits on is no cause
    // yet), a failing resource or sync with a message, any failing resource or sync, a
    // condition, the Application.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Cause {
        Resource(usize),
        Sync,
        Condition(usize),
        App,
    }
    let failing = |node: &WhyNode| matches!(node.tone, Tone::Critical | Tone::Warning);
    let cause = {
        let pick_main = |test: &dyn Fn(&WhyNode) -> bool| {
            resource_nodes
                .iter()
                .position(test)
                .map(Cause::Resource)
                .or_else(|| {
                    sync_node
                        .as_ref()
                        .filter(|node| test(node))
                        .map(|_| Cause::Sync)
                })
        };
        let pick_condition = |test: &dyn Fn(&WhyNode) -> bool| {
            condition_nodes.iter().position(test).map(Cause::Condition)
        };
        let red_with_message = |node: &WhyNode| node.tone == Tone::Critical && node.raw.is_some();
        pick_main(&red_with_message)
            .or_else(|| pick_condition(&red_with_message))
            .or_else(|| {
                if running {
                    return None;
                }
                pick_main(&|node| failing(node) && node.raw.is_some())
                    .or_else(|| pick_main(&failing))
                    .or_else(|| pick_condition(&failing))
                    .or_else(|| failing(&app).then_some(Cause::App))
            })
    };
    // The blocks, cause on top.
    let mut blocks: Vec<Block> = Vec::new();
    let mut taken = 0;
    match cause {
        Some(Cause::Resource(index)) => {
            let mut node = resource_nodes.remove(index);
            let statuses: Vec<&str> = resources[index]
                .statuses
                .iter()
                .map(String::as_str)
                .collect();
            mark_cause(
                catalog,
                &mut node,
                Some(argo_state_sentence(catalog, &statuses)),
            );
            blocks.push(Block::Node(BlockKind::Resource, Box::new(node)));
            taken = 1;
        }
        Some(Cause::Sync) => {
            if let Some(mut node) = sync_node.take() {
                // What the node is, never the headline again ("Argo CD reports
                // ComparisonError for …"): what the condition means.
                let plain = if failed {
                    node.sentence.clone()
                } else {
                    match last_sync
                        .conditions
                        .first()
                        .map(|found| found.kind.as_str())
                    {
                        Some("ComparisonError") => catalog.text(why_keys::ARGO_COMPARISON_ERROR),
                        Some("SyncError") => catalog.text(why_keys::ARGO_SYNC_ERROR),
                        _ => catalog.text_with(
                            why_keys::ARGO_SYNC_CONDITION,
                            &[("condition", node.state.as_deref().unwrap_or_default())],
                        ),
                    }
                };
                mark_cause(catalog, &mut node, Some(plain));
                blocks.push(Block::Node(BlockKind::Sync, Box::new(node)));
            }
        }
        Some(Cause::Condition(index)) => {
            let mut node = condition_nodes.remove(index);
            let plain = catalog.text(why_keys::ARGO_CONDITION_PLAIN);
            mark_cause(catalog, &mut node, Some(plain));
            blocks.push(Block::Node(BlockKind::Condition, Box::new(node)));
        }
        Some(Cause::App) => {
            app.place = Place::Cause;
            app.tags.insert(0, root_tag(catalog, app.tone));
        }
        None => {}
    }
    blocks.extend(sibling_blocks(
        BlockKind::Resource,
        resource_nodes,
        taken,
        extra,
        |hidden| catalog.text_count(argo_keys::WHY_MORE, hidden, &[]),
    ));
    if let Some(node) = sync_node {
        blocks.push(Block::Node(BlockKind::Sync, Box::new(node)));
    }
    // A condition that is not the cause is a line under the chain: on the rail it would
    // cut the "manages" and "last sync" edges of the Application.
    let notes: Vec<WhyNote> = condition_nodes
        .iter()
        .map(|node| argo_condition_note(catalog, node))
        .collect();
    blocks.push(Block::Node(BlockKind::Application, Box::new(app)));
    let edge = |upper: BlockKind, lower: BlockKind| -> Option<(String, bool)> {
        let text = |key: &str| catalog.text(key);
        match (upper, lower) {
            (BlockKind::Resource, BlockKind::Application) => {
                Some((text(why_keys::ARGO_EDGE_MANAGES), true))
            }
            (BlockKind::Sync, BlockKind::Application) => {
                Some((text(why_keys::ARGO_EDGE_LAST_SYNC), true))
            }
            (BlockKind::Condition, BlockKind::Application) => {
                Some((text(why_keys::ARGO_EDGE_REPORTS), true))
            }
            (BlockKind::Resource, BlockKind::Sync) => {
                Some((text(why_keys::ARGO_EDGE_APPLIES), true))
            }
            (BlockKind::Sync, BlockKind::Resource) => {
                Some((text(why_keys::ARGO_EDGE_APPLIES), false))
            }
            _ => None,
        }
    };
    let shown = adapter_lines(&blocks, expanded, edge);
    let every = all_lines(&blocks, edge);
    let cause_node = shown.iter().find_map(|line| match line {
        WhyLine::Node(node) if node.place == Place::Cause => Some(node.as_ref().clone()),
        _ => None,
    });
    let headline = match (&cause, &cause_node) {
        (Some(Cause::Resource(_)), Some(node)) => segments(
            catalog,
            why_keys::ARGO_HEADLINE_RESOURCE,
            &[
                ("kind", &node.kind),
                ("name", &node.name),
                ("state", node.state.as_deref().unwrap_or_default()),
            ],
            &["name"],
        ),
        (Some(Cause::Sync), _) if failed => segments(
            catalog,
            why_keys::ARGO_HEADLINE_SYNC,
            &[("name", &app_name)],
            &["name"],
        ),
        (Some(Cause::Sync | Cause::Condition(_)), Some(node)) => segments(
            catalog,
            why_keys::ARGO_HEADLINE_CONDITION,
            &[
                (
                    "condition",
                    if node.icon == NodeIcon::Condition {
                        node.name.as_str()
                    } else {
                        node.state.as_deref().unwrap_or_default()
                    },
                ),
                ("name", &app_name),
            ],
            &["name"],
        ),
        (None, _) if running => segments(
            catalog,
            why_keys::ARGO_HEADLINE_RUNNING,
            &[("name", &app_name)],
            &["name"],
        ),
        _ => segments(
            catalog,
            why_keys::ARGO_HEADLINE_APP,
            &[("name", &app_name), ("state", &app_state_text)],
            &["name"],
        ),
    };
    let since = (failed && matches!(cause, Some(Cause::Sync)))
        .then_some(last_sync.finished)
        .flatten()
        .map(|at| since_text(catalog, at, now));
    let mut cluster = cause_node
        .as_ref()
        .map(|node| node.cluster.clone())
        .unwrap_or_default();
    cluster.extend(app_cluster);
    let header = WhyHeader {
        gravity: cause_node.as_ref().and_then(|node| gravity_of(node.tone)),
        probable: false,
        since,
        headline,
        cause: cause_node.as_ref().map(cause_text),
        affected: cause_node
            .as_ref()
            .filter(|node| node.id != APP_ID)
            .and_then(|_| affected_text(catalog, 1, &format!("Application {app_state_text}"))),
        rows: Vec::new(),
        cluster,
    };
    let open = match cause_node.as_ref() {
        Some(node) => match &node.object {
            Some(object) => OpenAction {
                label: catalog.open_kind(&node.kind),
                target: object.clone(),
            },
            None => open_app,
        },
        None => open_app,
    };
    let keys: Vec<String> = every
        .iter()
        .filter_map(|line| match line {
            WhyLine::Node(node) if node.place == Place::Cause => {
                Some(format!("{}:{}", node.id, node.name))
            }
            _ => None,
        })
        .collect();
    let mut chain = WhyChain {
        start: input.key.clone(),
        header,
        lines: shown,
        others: None,
        live: None,
        updated: None,
        outcome: None,
        deleted: false,
        quiet: None,
        aside: None,
        notes,
        facts,
        open: Some(open),
        reveal_key: reveal_key_of(
            &std::iter::once(input.key.name.as_str())
                .chain(keys.iter().map(String::as_str))
                .collect::<Vec<_>>(),
        ),
        json: false,
        nodes_open: false,
        copy: CopyChain::default(),
    };
    chain.copy = summary_copy(catalog, &chain, &every, &[], context);
    WhyState::Shown(Box::new(chain))
}

/// Makes `node` the cause: its place and its tag. A cause draws its raw message in a
/// box: its sentence becomes `plain` (what the node is), so that the box is not said
/// twice.
fn mark_cause(catalog: &Catalog, node: &mut WhyNode, plain: Option<String>) {
    node.place = Place::Cause;
    node.tags.insert(0, root_tag(catalog, node.tone));
    if node.raw.is_some()
        && let Some(plain) = plain
    {
        node.sentence = plain;
    }
}

/// A step of the issuance that is the cause needs attention: a neutral one (a Challenge
/// "pending" while the issuance fails) turns amber, and its state with it.
fn needs_attention(node: &mut WhyNode) {
    if node.tone == Tone::Neutral {
        node.tone = Tone::Warning;
        for part in &mut node.state_parts {
            if part.tone == Tone::Neutral {
                part.tone = Tone::Warning;
            }
        }
    }
}

/// The key of `resource` among what the Application deploys: none on another cluster (rule
/// G4), nor when two groups have an object of this kind and name, since its line does not
/// say the group.
fn deployed_key(depth: Option<&ApplicationDepth>, resource: &ArgoResource) -> Option<ObjectKey> {
    let mut keys = (depth?.resources.iter())
        .filter(|deployed| {
            deployed.kind == resource.kind
                && deployed.namespace == resource.namespace
                && deployed.name == resource.name
        })
        .map(|deployed| deployed.key.as_ref());
    let key = keys.next()??;
    keys.all(|other| other == Some(key)).then(|| key.clone())
}

/// One resource of an Application; `object` is what opens.
fn argo_resource_node(
    catalog: &Catalog,
    resource: &ArgoResource,
    object: Option<ObjectKey>,
) -> WhyNode {
    let statuses: Vec<&str> = resource.statuses.iter().map(String::as_str).collect();
    let (state, state_parts) = argo_state(&statuses);
    let excerpt = resource
        .message
        .as_deref()
        .map(|message| safe(&first_sentence(message)));
    let sentence = excerpt
        .clone()
        .unwrap_or_else(|| argo_state_sentence(catalog, &statuses));
    let name = match &resource.namespace {
        Some(namespace) => format!("{namespace}/{}", resource.name),
        None => resource.name.clone(),
    };
    let mut cluster = vec![safe(&resource.kind)];
    cluster.extend(statuses.iter().map(|status| safe(status)));
    cluster.extend(excerpt);
    WhyNode {
        id: stable_id(
            RESOURCE_ID,
            &[
                "resource",
                &resource.kind,
                resource.namespace.as_deref().unwrap_or_default(),
                &resource.name,
            ],
        ),
        kind: safe(&resource.kind),
        icon: NodeIcon::Kind,
        object,
        name: safe(&name),
        sentence,
        raw: resource.message.as_deref().map(|message| WhyRaw {
            head: state.clone().unwrap_or_default(),
            message: safe(message),
        }),
        state,
        state_parts,
        tone: argo_tone(&statuses),
        place: Place::Link,
        tags: Vec::new(),
        absent: false,
        member: false,
        badge: None,
        cluster,
    }
}

/// The last sync of an Application: its operation when it failed or runs (its phase,
/// when it ended, its message: what a running sync waits on) and its `SyncError` /
/// `ComparisonError` conditions, all in its raw message. Red when it failed or a
/// condition is an error, amber for another condition, neutral while it runs.
fn argo_sync_node(catalog: &Catalog, last: &LastSync<'_>, now: UnixMillis) -> WhyNode {
    let state = if last.failed || last.conditions.is_empty() {
        last.phase.clone().unwrap_or_default()
    } else {
        last.conditions
            .first()
            .map(|found| found.kind.clone())
            .unwrap_or_default()
    };
    let state = safe(&state);
    let tone = if last.failed
        || last
            .conditions
            .iter()
            .any(|found| found.tone() == Tone::Critical)
    {
        Tone::Critical
    } else if !last.conditions.is_empty() {
        Tone::Warning
    } else {
        Tone::Neutral
    };
    // The message: the operation's, then the conditions (their own line when there is
    // more than one message, so that each says which it is).
    let operation = last
        .message
        .clone()
        .filter(|message| (last.failed || last.running) && !message.trim().is_empty());
    let conditions: Vec<&ArgoCondition> = last
        .conditions
        .iter()
        .copied()
        .filter(|found| !found.message.is_empty())
        .collect();
    let alone = usize::from(operation.is_some()) + conditions.len() == 1;
    let mut messages: Vec<String> = operation.clone().into_iter().collect();
    messages.extend(conditions.iter().map(|found| {
        if alone {
            found.message.clone()
        } else {
            found.line.clone()
        }
    }));
    let head = match (last.failed, last.finished) {
        (true, Some(at)) => catalog.text_with(
            keys::CHAIN_STATE_AT,
            &[("state", &state), ("time", &catalog.date_time(at, now))],
        ),
        _ => state.clone(),
    };
    // A condition says what it is in its first sentence; a running sync, what it
    // waits on.
    let excerpt = if last.failed {
        None
    } else if let Some(found) = conditions.first() {
        Some(safe(&first_sentence(&found.message)))
    } else if last.conditions.is_empty() {
        operation
            .as_deref()
            .map(|message| safe(&first_sentence(message)))
    } else {
        None
    };
    let sentence = if last.failed {
        match last.finished {
            Some(at) => catalog.text_with(
                why_keys::ARGO_SYNC_FAILED_AT,
                &[("time", &catalog.date_time(at, now))],
            ),
            None => catalog.text(why_keys::ARGO_SYNC_FAILED),
        }
    } else if let Some(excerpt) = &excerpt {
        excerpt.clone()
    } else if last.conditions.is_empty() {
        catalog.text(why_keys::ARGO_SYNC_RUNNING)
    } else {
        catalog.text_with(why_keys::ARGO_SYNC_CONDITION, &[("condition", &state)])
    };
    let (state_text, state_parts) = state_of(vec![part(state.clone(), tone)]);
    let mut cluster = vec![state];
    cluster.extend(excerpt);
    WhyNode {
        id: SYNC_ID,
        kind: catalog.text(why_keys::ARGO_SYNC),
        icon: NodeIcon::Sync,
        object: None,
        name: safe(last.revision.as_deref().unwrap_or("—")),
        sentence,
        state: state_text,
        state_parts,
        tone,
        place: Place::Link,
        tags: Vec::new(),
        raw: (!messages.is_empty()).then(|| WhyRaw {
            head: safe(&head),
            message: safe(&messages.join("\n")),
        }),
        absent: false,
        member: false,
        badge: None,
        cluster,
    }
}

/// A condition of an Application that is not about its sync (`InvalidSpecError`,
/// `OrphanedResourceWarning`): red for an error, amber otherwise; a node when it is the
/// cause, else a line under the chain ([`argo_condition_note`]).
fn argo_condition_node(catalog: &Catalog, condition: &ArgoCondition) -> WhyNode {
    let kind = safe(&condition.kind);
    let excerpt =
        (!condition.message.is_empty()).then(|| safe(&first_sentence(&condition.message)));
    let sentence = excerpt.clone().unwrap_or_else(|| {
        catalog.text_with(why_keys::ARGO_SYNC_CONDITION, &[("condition", &kind)])
    });
    let mut cluster = vec![kind.clone()];
    cluster.extend(excerpt);
    WhyNode {
        id: stable_id(RESOURCE_ID, &["condition", &condition.kind]),
        kind: catalog.text(why_keys::ARGO_CONDITION),
        icon: NodeIcon::Condition,
        object: None,
        name: kind.clone(),
        sentence,
        state: None,
        state_parts: Vec::new(),
        tone: condition.tone(),
        place: Place::Link,
        tags: Vec::new(),
        raw: (!condition.message.is_empty()).then(|| WhyRaw {
            head: kind,
            message: safe(&condition.message),
        }),
        absent: false,
        member: false,
        badge: None,
        cluster,
    }
}

/// A condition that is not the cause, as a line under the chain: "Argo CD also reports
/// OrphanedResourceWarning: Application has 2 orphaned resources".
fn argo_condition_note(catalog: &Catalog, node: &WhyNode) -> WhyNote {
    let reports = catalog.text_with(why_keys::ARGO_ALSO_REPORTS, &[("condition", &node.name)]);
    let mut cluster = vec![node.name.clone()];
    let text = match &node.raw {
        Some(raw) => {
            cluster.push(raw.message.clone());
            catalog.text_with(
                why_keys::LABEL_VALUE,
                &[("label", &reports), ("value", &raw.message)],
            )
        }
        None => reports,
    };
    WhyNote {
        text,
        cluster,
        command: None,
        service: None,
    }
}

/// What the statuses of a resource say: "Not in the cluster", "Not healthy"…
fn argo_state_sentence(catalog: &Catalog, statuses: &[&str]) -> String {
    let key = if statuses.contains(&"Missing") {
        why_keys::ARGO_RES_MISSING
    } else if statuses.contains(&"Degraded") {
        why_keys::ARGO_RES_DEGRADED
    } else if statuses.contains(&"Suspended") {
        why_keys::ARGO_RES_SUSPENDED
    } else if statuses.contains(&"Progressing") {
        why_keys::ARGO_RES_PROGRESSING
    } else {
        why_keys::ARGO_RES_OUT_OF_SYNC
    };
    catalog.text(key)
}

/// "Where it comes from": project, source, revision, destination, auto sync, and the
/// last operation (its phase and when it ended), whatever its phase.
fn argo_facts(catalog: &Catalog, lines: &[SummaryField], now: UnixMillis) -> Option<Facts> {
    let one = |label: &str| {
        lines
            .iter()
            .find(|line| line.label == label)
            .map(|line| line.value.clone())
    };
    let mut rows: Vec<(String, String, bool)> = [
        (argo_fields::PROJECT, false),
        (argo_fields::SOURCE, true),
        (argo_fields::REVISION, true),
        (argo_fields::DESTINATION, true),
        (argo_fields::AUTO_SYNC, false),
    ]
    .into_iter()
    .filter_map(|(label, mono)| {
        let value = one(label)?;
        let value = if label == argo_fields::AUTO_SYNC {
            crate::argo::auto_sync(catalog, &value)
        } else {
            value
        };
        Some((catalog.text(label), safe(&value), mono))
    })
    .collect();
    if let Some(phase) = one(argo_fields::OPERATION) {
        // The Sync node carries the message of a sync that failed or runs; the row
        // carries that of any other phase ("successfully synced (all tasks run)").
        let carried = matches!(
            phase.as_str(),
            "Failed" | "Error" | "Running" | "Terminating"
        );
        let phase = safe(&phase);
        let mut value = match one(argo_fields::OPERATION_FINISHED).and_then(|at| parse_utc(&at)) {
            Some(at) => catalog.text_with(
                keys::CHAIN_STATE_AT,
                &[("state", &phase), ("time", &catalog.date_time(at, now))],
            ),
            None => phase,
        };
        if let Some(message) = one(argo_fields::OPERATION_MESSAGE)
            .filter(|message| !carried && !message.trim().is_empty())
        {
            value.push_str(" · ");
            value.push_str(&safe(&message));
        }
        rows.push((catalog.text(argo_fields::OPERATION), value, false));
    }
    (!rows.is_empty()).then(|| Facts {
        title: catalog.text(argo_keys::WHY_SOURCE),
        rows,
    })
}

/// A reveal key from the parts of a conclusion.
fn reveal_key_of(parts: &[&str]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

// ------------------------------------------------------------------ cert-manager

/// What the cert-manager adapter reads: the Certificate, its summary lines (`None`
/// while its detail is read) and issuance chain, and what its row says.
#[derive(Debug, Clone, Copy)]
pub struct CertInput<'a> {
    /// The Certificate.
    pub key: &'a ObjectKey,
    /// The summary lines of its detail.
    pub fields: Option<&'a [SummaryField]>,
    /// Its issuance chain.
    pub issuance: Option<&'a IssuanceChain>,
    /// `Ready` of its row.
    pub row_ready: Option<&'a str>,
    /// When it expires (its row; its summary when the list shown has no row of it).
    pub expires: Option<UnixMillis>,
    /// When cert-manager renews it (its row; else its summary).
    pub renews: Option<UnixMillis>,
}

/// The node ids of the cert-manager adapter: the Certificate, its request, its Order,
/// and the base of the ids of its Challenges ([`stable_id`]).
const CERT_ID: u32 = 0;
const REQUEST_ID: u32 = 1;
const ORDER_ID: u32 = 2;
const CHALLENGE_ID: u32 = 100;

/// The tone of a step of the issuance chain.
fn step_tone(severity: Severity) -> Tone {
    match severity {
        Severity::Failing => Tone::Critical,
        Severity::Warning => Tone::Warning,
        Severity::Healthy => Tone::Good,
        Severity::Progressing | Severity::Unknown => Tone::Neutral,
    }
}

/// "Ready", "Not ready", "Ready · unknown".
fn ready_text(catalog: &Catalog, ready: &str) -> String {
    catalog.text(match ready {
        "True" => cert_keys::READY_TRUE,
        "False" => cert_keys::READY_FALSE,
        _ => cert_keys::READY_UNKNOWN,
    })
}

/// `ns/name` of a key.
fn qualified_key(key: &ObjectKey) -> String {
    match &key.namespace {
        Some(namespace) => format!("{namespace}/{}", key.name),
        None => key.name.clone(),
    }
}

/// A node for a table of the chain that was not read (rule: shown as an absent node).
fn unread_node(
    catalog: &Catalog,
    id: u32,
    kind: &str,
    read: &ChainRead,
    namespace: &str,
    context: Option<&str>,
) -> Option<WhyNode> {
    let (state, sentence, raw, resource) = match read {
        ChainRead::Listed => return None,
        ChainRead::Loading => (
            catalog.text(why_keys::READ_LOADING),
            catalog.text(cert_keys::CHAIN_LOADING),
            None,
            String::new(),
        ),
        ChainRead::Forbidden { verb, resource } => {
            let command = catalog.text_with(
                cert_keys::CHAIN_FORBIDDEN_COMMAND,
                &[
                    ("verb", verb.as_str()),
                    ("resource", resource.as_str()),
                    ("namespace", &safe(namespace)),
                ],
            );
            (
                catalog.text(why_keys::READ_FORBIDDEN),
                catalog.text_with(
                    kd_catalog::kinds::keys::FORBIDDEN,
                    &[("verb", verb.as_str()), ("resource", resource.as_str())],
                ),
                Some(with_context(command, context)),
                resource.clone(),
            )
        }
        ChainRead::Failed { code } => (
            catalog.text(why_keys::READ_FAILED),
            catalog.text_with(kd_catalog::kinds::keys::FAILED, &[("code", code.as_str())]),
            None,
            String::new(),
        ),
        ChainRead::Unavailable { resource } => (
            catalog.text(why_keys::READ_UNAVAILABLE),
            catalog.text_with(
                cert_keys::CHAIN_UNAVAILABLE,
                &[("resource", resource.as_str())],
            ),
            None,
            resource.clone(),
        ),
    };
    let state = safe(&state);
    let (state_text, state_parts) = state_of(vec![part(state.clone(), Tone::Probable)]);
    Some(WhyNode {
        id,
        kind: kind.to_string(),
        icon: NodeIcon::Kind,
        object: None,
        name: if resource.is_empty() {
            "—".to_string()
        } else {
            safe(&resource)
        },
        sentence: safe(&sentence),
        state: state_text,
        state_parts,
        tone: Tone::Probable,
        place: Place::Link,
        tags: Vec::new(),
        raw: raw.map(|command| WhyRaw {
            head: state,
            message: safe(&command),
        }),
        absent: true,
        member: false,
        badge: None,
        cluster: Vec::new(),
    })
}

/// The "Why?" of a Certificate. `expanded` says whether the folded Challenges are
/// unfolded.
pub fn cert_chain(
    catalog: &Catalog,
    input: CertInput<'_>,
    expanded: bool,
    context: Option<&str>,
    now: UnixMillis,
) -> WhyState {
    // A Certificate read always has lines (its Secret): none yet is still loading.
    let Some(lines) = input.fields.filter(|lines| !lines.is_empty()) else {
        return WhyState::Waiting {
            heading: vec![TextSegment {
                text: safe(&input.key.name),
                mono: true,
            }],
            line: catalog.text(cert_keys::WHY_LOADING),
        };
    };
    let one = |label: &str| {
        lines
            .iter()
            .find(|line| line.label == label)
            .map(|line| line.value.clone())
    };
    let name = safe(&input.key.name);
    let namespace = input.key.namespace.clone().unwrap_or_default();
    // The `Ready` of the summary ("False (Expired)") is newer than that of the row.
    let ready_line = one(cert_fields::READY);
    let ready = ready_line
        .as_deref()
        .and_then(|line| line.split(' ').next().map(str::to_string))
        .or_else(|| input.row_ready.map(str::to_string))
        .unwrap_or_default();
    let issuing = one(cert_fields::ISSUING);
    let (issuing_reason, issuing_message) = match issuing.as_deref() {
        Some(line) => match line.split_once(" : ") {
            Some((reason, message)) => (Some(reason.trim().to_string()), Some(message.to_string())),
            None => (None, Some(line.to_string())),
        },
        None => (None, None),
    };
    let failed: u64 = one(cert_fields::FAILED_ATTEMPTS)
        .and_then(|count| count.parse().ok())
        .unwrap_or(0);
    // The issuance fails: issuances failed in a row (kd-core keeps the `Issuing` line
    // only while an issuance runs), or the one that runs failed or leaves it not ready.
    let issuing_fails = failed > 0
        || (issuing.is_some() && (ready != "True" || issuing_reason.as_deref() == Some("Failed")));
    // When it expires and renews: its row, else its summary (a detail opened over
    // another list has no row of it).
    let expires = input
        .expires
        .or_else(|| one(cert_fields::NOT_AFTER).and_then(|at| parse_utc(&at)));
    let renews = input
        .renews
        .or_else(|| one(cert_fields::RENEWAL).and_then(|at| parse_utc(&at)));
    let expiry = Expiry::of(expires, now);
    let chain = input.issuance;
    let worst = chain.map_or(Severity::Healthy, IssuanceChain::worst);
    let facts = cert_facts(catalog, lines);
    // A renewal time passed while the Certificate is still far from expiry: cert-manager
    // does not renew it (a long-lived certificate of an internal CA).
    let renewal_late =
        renews.filter(|at| *at <= now && matches!(expiry, Expiry::Month | Expiry::Later));
    let fine = ready == "True"
        && issuing.is_none()
        && failed == 0
        && expiry == Expiry::Later
        && renewal_late.is_none()
        && worst < Severity::Warning;
    let open_cert = OpenAction {
        label: catalog.open_kind("Certificate"),
        target: input.key.clone(),
    };
    if fine {
        let mut whole = WhyChain {
            start: input.key.clone(),
            header: WhyHeader {
                headline: segments(
                    catalog,
                    why_keys::CERT_FINE_HEADING,
                    &[("name", &name)],
                    &["name"],
                ),
                ..WhyHeader::default()
            },
            lines: Vec::new(),
            others: None,
            live: None,
            updated: None,
            outcome: None,
            deleted: false,
            quiet: Some(catalog.text(cert_keys::WHY_FINE)),
            aside: None,
            notes: Vec::new(),
            facts,
            open: Some(open_cert),
            reveal_key: reveal_key_of(&[input.key.name.as_str(), "fine"]),
            json: false,
            nodes_open: false,
            copy: CopyChain::default(),
        };
        whole.copy = summary_copy(catalog, &whole, &[], &[], context);
        return WhyState::Shown(Box::new(whole));
    }
    // The Certificate.
    let ready_tone = if ready == "True" {
        Tone::Good
    } else {
        Tone::Critical
    };
    let expiry_tone = match expiry {
        Expiry::Past | Expiry::Week => Tone::Critical,
        Expiry::Month => Tone::Warning,
        Expiry::Later | Expiry::Unknown => Tone::Good,
    };
    let cert_tone = [ready_tone, expiry_tone]
        .into_iter()
        .find(|tone| *tone == Tone::Critical)
        .or_else(|| {
            [ready_tone, expiry_tone]
                .into_iter()
                .find(|tone| *tone == Tone::Warning)
        })
        .or_else(|| (issuing_fails || renewal_late.is_some()).then_some(Tone::Warning))
        .unwrap_or(ready_tone);
    let expiry_sentence = match (expires, renewal_late) {
        (None, _) => catalog.text(cert_keys::EXPIRY_NONE),
        (Some(at), _) if at <= now => catalog.text_with(
            cert_keys::EXPIRED_SINCE,
            &[("duration", &human_duration(now - at))],
        ),
        (Some(_), Some(late)) => catalog.text_with(
            cert_keys::RENEWAL_LATE,
            &[("duration", &human_duration(now - late))],
        ),
        (Some(at), None) => catalog.text_with(
            cert_keys::EXPIRES_IN,
            &[("duration", &human_duration(at - now))],
        ),
    };
    let mut sentence = vec![expiry_sentence];
    if failed > 0 {
        sentence.push(catalog.text_count(cert_keys::WHY_FAILED, failed, &[]));
        if let Some(at) = one(cert_fields::LAST_FAILURE).and_then(|at| parse_utc(&at)) {
            sentence.push(catalog.text_with(
                why_keys::CERT_LAST,
                &[("time", &catalog.date_time(at, now))],
            ));
        }
    }
    let cert_raw = if issuing_fails {
        issuing_message.as_deref().map(|message| WhyRaw {
            head: safe(issuing_reason.as_deref().unwrap_or("Issuing")),
            message: safe(message),
        })
    } else if ready != "True" {
        one(cert_fields::READY_MESSAGE).map(|message| WhyRaw {
            head: safe(ready_line.as_deref().unwrap_or(&ready)),
            message: safe(&message),
        })
    } else {
        None
    };
    let (cert_state, cert_parts) = state_of(vec![part(ready_text(catalog, &ready), ready_tone)]);
    let mut certificate = WhyNode {
        id: CERT_ID,
        kind: "Certificate".to_string(),
        icon: NodeIcon::Kind,
        object: Some(input.key.clone()),
        name: safe(&qualified_key(input.key)),
        sentence: sentence.join(" · "),
        state: cert_state,
        state_parts: cert_parts,
        tone: cert_tone,
        place: Place::Start,
        tags: vec![start_tag(catalog)],
        raw: cert_raw,
        absent: false,
        member: false,
        badge: None,
        cluster: Vec::new(),
    };
    // The steps, deepest first.
    let request = chain.and_then(|chain| chain.request.as_ref());
    let request_ready = request.and_then(|step| step.ready.as_deref()) == Some("True");
    let request_denied = request.and_then(|step| step.denied.as_deref()) == Some("True");
    let mut request_node = request.map(|step| {
        let tone = step_tone(step.severity);
        let state = if request_denied {
            catalog.text(why_keys::CERT_DENIED)
        } else {
            ready_text(catalog, step.ready.as_deref().unwrap_or("Unknown"))
        };
        let approval = if request_denied {
            Some(why_keys::CERT_DENIED)
        } else if step.approved.as_deref() == Some("True") {
            Some(why_keys::CERT_APPROVED)
        } else if step.ready.as_deref() != Some("True") {
            Some(why_keys::CERT_UNAPPROVED)
        } else {
            None
        };
        let mut parts: Vec<String> = approval.map(|key| catalog.text(key)).into_iter().collect();
        if let Some(at) = step.created_at {
            parts.push(catalog.text_with(
                cert_keys::CHAIN_AGO,
                &[("duration", &human_duration(now.saturating_sub(at)))],
            ));
        }
        let older = chain.map_or(0, |chain| chain.older_requests);
        if older > 0 {
            parts.push(catalog.text_count(cert_keys::CHAIN_OLDER, u64::from(older), &[]));
        }
        let state = safe(&state);
        let (state_text, state_parts) = state_of(vec![part(state.clone(), tone)]);
        WhyNode {
            id: REQUEST_ID,
            kind: "CertificateRequest".to_string(),
            icon: NodeIcon::Kind,
            object: Some(step.key.clone()),
            name: safe(&qualified_key(&step.key)),
            sentence: parts.join(" · "),
            state: state_text,
            state_parts,
            tone,
            place: Place::Link,
            tags: Vec::new(),
            raw: step
                .message
                .as_deref()
                .filter(|_| step.ready.as_deref() != Some("True"))
                .map(|message| WhyRaw {
                    head: state.clone(),
                    message: safe(message),
                }),
            absent: false,
            member: false,
            badge: None,
            cluster: Vec::new(),
        }
    });
    if request_node.is_none()
        && let Some(chain) = chain
    {
        request_node = unread_node(
            catalog,
            REQUEST_ID,
            "CertificateRequest",
            &chain.requests_read,
            &namespace,
            context,
        );
    }
    let order = chain.and_then(|chain| chain.order.as_ref());
    let mut order_node = order.map(|step| {
        let state = step.state.as_deref().map(safe);
        let tone = step_tone(step.severity);
        let excerpt = step
            .reason
            .as_deref()
            .filter(|reason| !reason.is_empty() && tone != Tone::Good)
            .map(|reason| safe(&first_sentence(reason)));
        let (state_text, state_parts) = state_of(
            state
                .iter()
                .map(|state| part(capitalized(state), tone))
                .collect(),
        );
        let mut cluster: Vec<String> = state.iter().cloned().collect();
        cluster.extend(excerpt.clone());
        WhyNode {
            id: ORDER_ID,
            kind: "Order".to_string(),
            icon: NodeIcon::Kind,
            object: Some(step.key.clone()),
            name: safe(&qualified_key(&step.key)),
            sentence: excerpt.unwrap_or_else(|| catalog.text(why_keys::CERT_ORDER)),
            state: state_text,
            state_parts,
            tone,
            place: Place::Link,
            tags: Vec::new(),
            raw: step
                .reason
                .as_deref()
                .filter(|reason| !reason.is_empty())
                .map(|reason| WhyRaw {
                    head: state.clone().unwrap_or_default(),
                    message: safe(reason),
                }),
            absent: false,
            member: false,
            badge: None,
            cluster,
        }
    });
    if order_node.is_none()
        && request.is_some()
        && !request_ready
        && let Some(chain) = chain
    {
        order_node = unread_node(
            catalog,
            ORDER_ID,
            "Order",
            &chain.orders_read,
            &namespace,
            context,
        );
    }
    let mut challenge_nodes: Vec<WhyNode> = chain
        .map(|chain| chain.challenges.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|step| {
            let tone = step_tone(step.severity);
            let state = step.state.as_deref().map(safe);
            let domain = safe(step.domain.as_deref().unwrap_or(&step.key.name));
            let excerpt = step
                .reason
                .as_deref()
                .filter(|reason| !reason.is_empty() && tone != Tone::Good)
                .map(|reason| safe(&first_sentence(reason)));
            let (state_text, state_parts) = state_of(
                state
                    .iter()
                    .map(|state| part(capitalized(state), tone))
                    .collect(),
            );
            let mut cluster: Vec<String> = state.iter().cloned().collect();
            cluster.push(domain.clone());
            cluster.extend(excerpt.clone());
            WhyNode {
                id: stable_id(
                    CHALLENGE_ID,
                    &[
                        "challenge",
                        step.key.namespace.as_deref().unwrap_or_default(),
                        &step.key.name,
                    ],
                ),
                kind: "Challenge".to_string(),
                icon: NodeIcon::Kind,
                object: Some(step.key.clone()),
                name: safe(&qualified_key(&step.key)),
                sentence: excerpt.unwrap_or_else(|| {
                    catalog.text_with(why_keys::CERT_CHALLENGE, &[("domain", &domain)])
                }),
                state: state_text,
                state_parts,
                tone,
                place: Place::Link,
                tags: Vec::new(),
                raw: step
                    .reason
                    .as_deref()
                    .filter(|reason| !reason.is_empty())
                    .map(|reason| WhyRaw {
                        head: state.clone().unwrap_or_default(),
                        message: safe(reason),
                    }),
                absent: false,
                member: false,
                badge: None,
                cluster,
            }
        })
        .collect();
    unique_ids(&mut challenge_nodes, &[CERT_ID, REQUEST_ID, ORDER_ID]);
    if challenge_nodes.is_empty()
        && order.is_some()
        && !request_ready
        && let Some(node) = chain.and_then(|chain| {
            unread_node(
                catalog,
                CHALLENGE_ID,
                "Challenge",
                &chain.challenges_read,
                &namespace,
                context,
            )
        })
    {
        challenge_nodes.push(node);
    }
    let more_challenges = chain.map_or(0, |chain| chain.more_challenges);
    // The cause: the deepest red step with a message, then the deepest red step, then
    // (while the issuance fails) the deepest step that is not fine and carries a
    // message (a Challenge pending on "wrong status code '404'", a CertificateRequest
    // "Failed to sign…"); else the Certificate when its issuance fails, it is not
    // ready, it expires soon or its renewal is overdue. A step that was not read is
    // never the cause.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Cause {
        Challenge(usize),
        Order,
        Request,
        Certificate,
    }
    let cause = {
        let pick = |test: &dyn Fn(&WhyNode) -> bool| {
            challenge_nodes
                .iter()
                .position(test)
                .map(Cause::Challenge)
                .or_else(|| {
                    order_node
                        .as_ref()
                        .filter(|node| test(node))
                        .map(|_| Cause::Order)
                })
                .or_else(|| {
                    request_node
                        .as_ref()
                        .filter(|node| test(node))
                        .map(|_| Cause::Request)
                })
        };
        let red = |node: &WhyNode| node.tone == Tone::Critical && !node.absent;
        pick(&|node| red(node) && node.raw.is_some())
            .or_else(|| pick(&red))
            .or_else(|| {
                pick(&|node| {
                    !node.absent
                        && matches!(node.tone, Tone::Warning | Tone::Neutral)
                        && node.raw.is_some()
                })
                .filter(|_| issuing_fails)
            })
            .or_else(|| {
                (issuing_fails || matches!(cert_tone, Tone::Critical | Tone::Warning))
                    .then_some(Cause::Certificate)
            })
    };
    // A step under the cause that is not fine and says why (its message), or that was
    // not read (dashed), stays above it: what it says is never dropped. The steps
    // between it and the cause stay too, so that the edges hold.
    let kept = |node: &WhyNode| node.absent || (node.tone != Tone::Good && node.raw.is_some());
    // The blocks, cause on top. When the Certificate is its own cause it is the only
    // node of the chain: the steps of the issuance under way (read or not) go to the
    // aside under it, each with its state and its message.
    let mut blocks: Vec<Block> = Vec::new();
    let mut aside_blocks: Vec<Block> = Vec::new();
    let challenge_summary =
        |hidden| catalog.text_count(cert_keys::CHAIN_MORE_CHALLENGES, hidden, &[]);
    match cause {
        Some(Cause::Challenge(index)) => {
            let mut node = challenge_nodes.remove(index);
            let domain = chain
                .and_then(|chain| {
                    chain
                        .challenges
                        .iter()
                        .find(|step| Some(&step.key) == node.object.as_ref())
                })
                .map(|step| safe(step.domain.as_deref().unwrap_or(&step.key.name)))
                .unwrap_or_default();
            needs_attention(&mut node);
            mark_cause(
                catalog,
                &mut node,
                Some(catalog.text_with(why_keys::CERT_CHALLENGE, &[("domain", &domain)])),
            );
            blocks.push(Block::Node(BlockKind::Challenge, Box::new(node)));
            blocks.extend(sibling_blocks(
                BlockKind::Challenge,
                challenge_nodes,
                1,
                more_challenges,
                challenge_summary,
            ));
            if let Some(node) = order_node.take() {
                blocks.push(Block::Node(BlockKind::Order, Box::new(node)));
            }
        }
        Some(Cause::Order) => {
            challenge_nodes.retain(|node| kept(node));
            let more = if challenge_nodes.is_empty() {
                0
            } else {
                more_challenges
            };
            blocks.extend(sibling_blocks(
                BlockKind::Challenge,
                challenge_nodes,
                0,
                more,
                challenge_summary,
            ));
            if let Some(mut node) = order_node.take() {
                needs_attention(&mut node);
                mark_cause(catalog, &mut node, Some(catalog.text(why_keys::CERT_ORDER)));
                blocks.push(Block::Node(BlockKind::Order, Box::new(node)));
            }
        }
        Some(Cause::Request) => {
            challenge_nodes.retain(|node| kept(node));
            let more = if challenge_nodes.is_empty() {
                0
            } else {
                more_challenges
            };
            let keep_order = !challenge_nodes.is_empty() || order_node.as_ref().is_some_and(kept);
            blocks.extend(sibling_blocks(
                BlockKind::Challenge,
                challenge_nodes,
                0,
                more,
                challenge_summary,
            ));
            if let Some(node) = order_node.take().filter(|_| keep_order) {
                blocks.push(Block::Node(BlockKind::Order, Box::new(node)));
            }
        }
        Some(Cause::Certificate) => {
            aside_blocks.extend(sibling_blocks(
                BlockKind::Challenge,
                challenge_nodes,
                0,
                more_challenges,
                challenge_summary,
            ));
            if let Some(node) = order_node.take() {
                aside_blocks.push(Block::Node(BlockKind::Order, Box::new(node)));
            }
            if let Some(node) = request_node.take() {
                aside_blocks.push(Block::Node(BlockKind::Request, Box::new(node)));
            }
        }
        None => {
            blocks.extend(sibling_blocks(
                BlockKind::Challenge,
                challenge_nodes,
                0,
                more_challenges,
                challenge_summary,
            ));
            if let Some(node) = order_node.take() {
                blocks.push(Block::Node(BlockKind::Order, Box::new(node)));
            }
        }
    }
    if let Some(mut node) = request_node {
        if cause == Some(Cause::Request) {
            needs_attention(&mut node);
            mark_cause(catalog, &mut node, None);
        }
        blocks.push(Block::Node(BlockKind::Request, Box::new(node)));
    }
    if cause == Some(Cause::Certificate) {
        certificate.place = Place::Cause;
        let tag = root_tag(catalog, certificate.tone);
        certificate.tags.insert(0, tag);
    }
    let cert_state = certificate.state.clone().unwrap_or_default();
    blocks.push(Block::Node(BlockKind::Certificate, Box::new(certificate)));
    let edge = |upper: BlockKind, lower: BlockKind| -> Option<(String, bool)> {
        match (upper, lower) {
            (BlockKind::Challenge, BlockKind::Order) => {
                Some((catalog.text(cert_keys::CHAIN_EDGE_CHALLENGES), true))
            }
            (BlockKind::Order, BlockKind::Request) => {
                Some((catalog.text(cert_keys::CHAIN_EDGE_ORDER), true))
            }
            (BlockKind::Request, BlockKind::Certificate) => {
                Some((catalog.text(why_keys::CERT_EDGE_REQUESTS), true))
            }
            _ => None,
        }
    };
    let shown = adapter_lines(&blocks, expanded, edge);
    let every = all_lines(&blocks, edge);
    // The `Issuing` condition of an issuance that runs without failing ("Renewing
    // certificate as renewal was scheduled…"): a line of the aside.
    let issuing_note = issuing_message
        .as_deref()
        .filter(|_| cause == Some(Cause::Certificate) && !issuing_fails)
        .map(|message| {
            let message = safe(message);
            let mut cluster = vec![message.clone()];
            // A message that already opens with its reason ("Renewing: Renewing
            // certificate…") reads once.
            let text = match issuing_reason
                .as_deref()
                .filter(|reason| !starts_with_word(&message, reason))
            {
                Some(reason) => {
                    let reason = safe(reason);
                    cluster.push(reason.clone());
                    catalog.text_with(
                        why_keys::LABEL_VALUE,
                        &[("label", &reason), ("value", &message)],
                    )
                }
                None => message,
            };
            WhyNote {
                text,
                cluster,
                command: None,
                service: None,
            }
        });
    let aside_every = all_lines(&aside_blocks, edge);
    let aside = (!aside_blocks.is_empty() || issuing_note.is_some()).then(|| Aside {
        title: catalog.text(why_keys::CERT_ISSUANCE),
        note: issuing_note,
        lines: adapter_lines(&aside_blocks, expanded, edge),
    });
    let cause_node = shown.iter().find_map(|line| match line {
        WhyLine::Node(node) if node.place == Place::Cause => Some(node.as_ref().clone()),
        _ => None,
    });
    let expired_at = expires.filter(|at| *at <= now);
    let headline = match cause {
        Some(Cause::Challenge(_)) => {
            let domain = cause_node
                .as_ref()
                .and_then(|node| node.object.as_ref())
                .and_then(|object| {
                    chain?
                        .challenges
                        .iter()
                        .find(|step| &step.key == object)
                        .and_then(|step| step.domain.clone())
                })
                .unwrap_or_else(|| {
                    cause_node
                        .as_ref()
                        .map(|node| node.name.clone())
                        .unwrap_or_default()
                });
            segments(
                catalog,
                why_keys::CERT_HEADLINE_CHALLENGE,
                &[("domain", &safe(&domain))],
                &["domain"],
            )
        }
        Some(Cause::Order) => segments(
            catalog,
            why_keys::CERT_HEADLINE_ORDER,
            &[("name", &name)],
            &["name"],
        ),
        Some(Cause::Request) => segments(
            catalog,
            if request_denied {
                why_keys::CERT_HEADLINE_REQUEST
            } else {
                why_keys::CERT_HEADLINE_REQUEST_NOT_READY
            },
            &[(
                "name",
                &request.map(|step| safe(&step.key.name)).unwrap_or_default(),
            )],
            &["name"],
        ),
        // Expired first: cert-manager also sets it not ready ("False (Expired)").
        _ if expired_at.is_some() => segments(
            catalog,
            why_keys::CERT_HEADLINE_EXPIRED,
            &[
                ("name", &name),
                ("duration", &human_duration(now - expired_at.unwrap_or(now))),
            ],
            &["name"],
        ),
        _ if issuing_fails => segments(
            catalog,
            why_keys::CERT_HEADLINE_ISSUING,
            &[("name", &name)],
            &["name"],
        ),
        _ if ready != "True" => segments(
            catalog,
            why_keys::CERT_HEADLINE_NOT_READY,
            &[("name", &name)],
            &["name"],
        ),
        _ if expiry == Expiry::Later && renewal_late.is_some() => segments(
            catalog,
            why_keys::CERT_HEADLINE_RENEWAL_LATE,
            &[
                ("name", &name),
                (
                    "duration",
                    &human_duration(now - renewal_late.unwrap_or(now)),
                ),
            ],
            &["name"],
        ),
        _ => match expires {
            Some(at) => segments(
                catalog,
                why_keys::CERT_HEADLINE_EXPIRES,
                &[("name", &name), ("duration", &human_duration(at - now))],
                &["name"],
            ),
            None => segments(
                catalog,
                why_keys::CERT_HEADLINE_READY,
                &[("name", &name)],
                &["name"],
            ),
        },
    };
    // Since: the start of the issuance that fails.
    let since = (cause.is_some() && (issuing_fails || cause != Some(Cause::Certificate)))
        .then(|| request.and_then(|step| step.created_at))
        .flatten()
        .map(|at| since_text(catalog, at, now));
    let below = match cause {
        Some(Cause::Challenge(_)) => 1 + u64::from(order.is_some()) + u64::from(request.is_some()),
        Some(Cause::Order) => 1 + u64::from(request.is_some()),
        Some(Cause::Request) => 1,
        _ => 0,
    };
    // How bad is the Certificate, not the step that holds it, which may only wait (I3).
    let fails = certificate_fails(Some(&ready), expires.map(|at| at - now));
    let header = WhyHeader {
        gravity: (cause_node.as_ref()).and_then(|node| match fails {
            true => Some(Gravity::Critical),
            false => gravity_of(node.tone),
        }),
        probable: false,
        since,
        headline,
        cause: cause_node.as_ref().map(cause_text),
        affected: affected_text(catalog, below, &format!("Certificate {cert_state}")),
        rows: Vec::new(),
        cluster: cause_node
            .as_ref()
            .map(|node| node.cluster.clone())
            .unwrap_or_default(),
    };
    let open = match cause_node.as_ref().and_then(|node| {
        node.object
            .clone()
            .map(|object| (catalog.open_kind(&node.kind), object))
    }) {
        Some((label, target)) => OpenAction { label, target },
        None => open_cert,
    };
    let mut notes = Vec::new();
    if let Some(chain) = chain {
        if chain.request.is_none() && chain.requests_read == ChainRead::Listed {
            notes.push(WhyNote::plain(catalog.text(cert_keys::CHAIN_NONE)));
        }
        if chain.request.is_some()
            && !request_ready
            && chain.order.is_none()
            && chain.orders_read == ChainRead::Listed
        {
            notes.push(WhyNote::plain(catalog.text(cert_keys::CHAIN_NO_ORDER)));
        }
    }
    let cause_key = cause_node
        .as_ref()
        .map(|node| format!("{}:{}", node.id, node.name))
        .unwrap_or_default();
    let mut whole = WhyChain {
        start: input.key.clone(),
        header,
        lines: shown,
        others: None,
        live: None,
        updated: None,
        outcome: None,
        deleted: false,
        quiet: None,
        aside,
        notes,
        facts,
        open: Some(open),
        reveal_key: reveal_key_of(&[input.key.name.as_str(), &cause_key]),
        json: false,
        nodes_open: false,
        copy: CopyChain::default(),
    };
    whole.copy = summary_copy(catalog, &whole, &every, &aside_every, context);
    WhyState::Shown(Box::new(whole))
}

/// "Certificate": issuer, Secret, common name, DNS names, validity, renewal, revision.
fn cert_facts(catalog: &Catalog, lines: &[SummaryField]) -> Option<Facts> {
    let rows: Vec<(String, String, bool)> = [
        (cert_fields::ISSUER, true),
        (cert_fields::SECRET, true),
        (cert_fields::COMMON_NAME, true),
        (cert_fields::DNS_NAMES, true),
        (cert_fields::NOT_BEFORE, false),
        (cert_fields::NOT_AFTER, false),
        (cert_fields::RENEWAL, false),
        (cert_fields::REVISION, false),
    ]
    .into_iter()
    .filter_map(|(label, mono)| {
        lines
            .iter()
            .find(|line| line.label == label)
            .map(|line| (catalog.text(label), safe(&line.value), mono))
    })
    .collect();
    (!rows.is_empty()).then(|| Facts {
        title: catalog.text(cert_keys::WHY_CERTIFICATE),
        rows,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use kd_api::application::DeployedResource;
    use kd_api::codes::param;
    use kd_api::resources::ResourceId;
    use kd_api::{Code, Freshness, Kind};
    use kd_catalog::{Catalog, Locale};

    use super::*;
    use crate::fixture;

    const DAY: i64 = 86_400_000;

    fn catalog() -> Catalog {
        Catalog::french_utc()
    }

    fn document(chain: &ChainDocument, expanded: &BTreeSet<u32>, others_open: bool) -> WhyChain {
        document_chain(
            &catalog(),
            chain,
            DocumentView {
                expanded,
                others_open,
                stands_in: false,
                headed: true,
            },
            Some("kind-s1"),
            chain.computed_at,
        )
    }

    fn shown(state: WhyState) -> WhyChain {
        match state {
            WhyState::Shown(chain) => *chain,
            other => panic!("no chain: {other:?}"),
        }
    }

    /// What the host says of the resources of `fields`: a Deployment opens.
    fn deployed(fields: &[SummaryField]) -> ApplicationDepth {
        let resources = (fields.iter())
            .filter(|line| line.label == argo_fields::RESOURCE)
            .filter_map(|line| parse_resource(&line.value))
            .map(|found| DeployedResource {
                key: (found.kind == "Deployment").then(|| ObjectKey {
                    kind: Kind::Resource(ResourceId::of("apps", "deployments")),
                    namespace: found.namespace.clone(),
                    name: found.name.clone(),
                }),
                kind: found.kind,
                namespace: found.namespace,
                name: found.name,
                ..DeployedResource::default()
            })
            .collect();
        ApplicationDepth {
            resources,
            ..ApplicationDepth::default()
        }
    }

    fn argo(fields: &[SummaryField], expanded: bool) -> WhyChain {
        argo_with(fields, &deployed(fields), expanded)
    }

    fn argo_with(fields: &[SummaryField], depth: &ApplicationDepth, expanded: bool) -> WhyChain {
        let key = fixture::argo_app("payments-api");
        shown(argo_chain(
            &catalog(),
            ArgoInput {
                key: &key,
                fields: Some(fields),
                depth: Some(depth),
                row_sync: None,
                row_health: None,
            },
            expanded,
            None,
            fixture::NOW,
        ))
    }

    fn cert(
        fields: &[SummaryField],
        issuance: Option<&IssuanceChain>,
        expires_in: i64,
        expanded: bool,
    ) -> WhyChain {
        let key = fixture::certificate("shop-tls");
        shown(cert_chain(
            &catalog(),
            CertInput {
                key: &key,
                fields: Some(fields),
                issuance,
                row_ready: Some("True"),
                expires: Some(fixture::NOW + expires_in),
                renews: Some(fixture::NOW + expires_in - 30 * DAY),
            },
            expanded,
            Some("kind-dev"),
            fixture::NOW,
        ))
    }

    fn node_names(chain: &WhyChain) -> Vec<String> {
        chain.nodes().map(|node| node.name.clone()).collect()
    }

    fn node_kinds(chain: &WhyChain) -> Vec<String> {
        chain.nodes().map(|node| node.kind.clone()).collect()
    }

    fn tones(node: &WhyNode) -> Vec<(&str, Tone)> {
        node.state_parts
            .iter()
            .map(|part| (part.text.as_str(), part.tone))
            .collect()
    }

    fn field(label: &str, value: &str) -> SummaryField {
        SummaryField {
            label: label.to_string(),
            value: value.to_string(),
        }
    }

    fn headline(chain: &WhyChain) -> String {
        chain
            .header
            .headline
            .iter()
            .map(|segment| segment.text.as_str())
            .collect()
    }

    // ------------------------------------------------------------ the core's chain

    #[test]
    fn the_core_chain_keeps_the_lines_and_the_keyboard_order_of_the_panel() {
        for (chain, others) in [
            (fixture::s1_pod_chain(), false),
            (fixture::multi_track_pod_chain(), false),
            (fixture::multi_track_pod_chain(), true),
            (fixture::s4_pod_chain(), false),
            (fixture::healthy_external_secret_chain(), false),
            (fixture::s1_external_secret_chain(), false),
        ] {
            for expanded in [BTreeSet::new(), BTreeSet::from([0])] {
                let why = document(&chain, &expanded, others);
                let items = crate::chain::main_items(&chain, &expanded);
                assert_eq!(
                    focus_order(&why),
                    crate::chain::focus_order(&chain, &items, others),
                    "{}",
                    chain.start.name
                );
                assert_eq!(why.lines.len(), items.len());
                assert_eq!(why.reveal_key, conclusion_key(&chain));
            }
        }
    }

    #[test]
    fn the_core_chain_copy_is_the_markdown_of_the_panel_byte_for_byte() {
        for chain in [
            fixture::s1_pod_chain(),
            fixture::multi_track_pod_chain(),
            fixture::s4_pod_chain(),
            fixture::healthy_external_secret_chain(),
        ] {
            for locale in Locale::ALL {
                let catalog = Catalog::french_utc().with_locale(locale);
                let why = document_chain(
                    &catalog,
                    &chain,
                    DocumentView {
                        expanded: &BTreeSet::from([0]),
                        others_open: true,
                        stands_in: false,
                        headed: true,
                    },
                    Some("kind-s1"),
                    chain.computed_at,
                );
                assert_eq!(
                    why.markdown(),
                    catalog.chain_markdown(&chain, Some("kind-s1"), chain.computed_at)
                );
                assert!(why.json);
            }
        }
    }

    #[test]
    fn the_header_says_the_cause_and_what_it_affects() {
        let chain = fixture::s1_pod_chain();
        let why = document(&chain, &BTreeSet::new(), false);
        let cause = &chain.nodes[0];
        assert_eq!(why.header.gravity, Some(Gravity::Critical));
        assert_eq!(
            headline(&why),
            catalog().cause_sentence(&chain, cause, chain.computed_at)
        );
        assert_eq!(
            why.header.cause.as_deref(),
            Some("SecretStore checkout/aws-sm-checkout")
        );
        assert_eq!(
            why.header.affected.as_deref(),
            Some("5 objets · 3 Pods · 3 CreateContainerConfigError")
        );
        assert!(why.header.since.is_some());
        assert_eq!(why.open.as_ref().unwrap().target, cause.object);
        // The cause node says its own state, not the headline again.
        let cause_node = why.cause().unwrap();
        assert_eq!(cause_node.sentence, "Le store est en erreur");
        assert_ne!(cause_node.sentence, headline(&why));
        assert_eq!(cause_node.state.as_deref(), Some("Store en erreur"));
        assert_eq!(tones(cause_node), vec![("Store en erreur", Tone::Critical)]);
        // The cause draws its raw box; every other node keeps its message for its
        // tooltip and the copy.
        let causes: Vec<&WhyNode> = why
            .nodes()
            .filter(|node| node.place == Place::Cause)
            .collect();
        assert_eq!(causes.len(), 1);
        assert!(causes[0].raw.is_some());
        let start = why.nodes().last().unwrap();
        assert_eq!(start.place, Place::Start);
        assert!(start.raw.is_some());
        assert_eq!(start.tags[0].text, "Départ · +2 Pods");
        // Unfolded, the siblings are drawn: the start is "Départ".
        let open = document(&chain, &BTreeSet::from([0]), false);
        assert_eq!(open.nodes().last().unwrap().tags[0].text, "Départ");
    }

    /// What a Pod that is its own cause says: the gravity, its state, its tags, its words.
    fn own_cause(chain: &ChainDocument) -> (Option<Gravity>, WhyNode, String) {
        let why = document(chain, &BTreeSet::new(), false);
        let node = why.cause().expect("the Pod").clone();
        (why.header.gravity, node, headline(&why))
    }

    /// The words of the cause of `chain`, under its headline or in the pane of a problem.
    fn cause_words(chain: &ChainDocument, headed: bool) -> String {
        let view = DocumentView {
            expanded: &BTreeSet::new(),
            others_open: false,
            stands_in: false,
            headed,
        };
        let why = document_chain(&catalog(), chain, view, None, chain.computed_at);
        why.cause().expect("the cause").sentence.clone()
    }

    #[test]
    fn a_pod_that_fails_says_its_status_and_how_its_container_ended() {
        let chain = fixture::own_cause_chain(
            Code::ReasonPodFailing,
            TrackSeverity::Error,
            &[
                ("container", "api"),
                ("state", "CrashLoopBackOff"),
                ("reason", "Error"),
                ("exit_code", "3"),
                ("status", "Error"),
            ],
        );
        let (gravity, node, said) = own_cause(&chain);
        assert_eq!(gravity, Some(Gravity::Critical));
        assert_eq!(tones(&node), [("CrashLoopBackOff", Tone::Critical)]);
        let stopped = "api s'est arrêté (Error, code 3)";
        assert!(said.ends_with(stopped), "{said}");
        // Said once: by the headline, or by the step where the title of the problem is.
        assert_eq!(cause_words(&chain, true), "");
        assert!(cause_words(&chain, false).ends_with(stopped));
        // With a message of the kubelet, the headline only sends to it.
        let mut sent = chain.clone();
        sent.nodes[0].params.remove(param::STATUS);
        sent.nodes[0].raw_message = Some("back-off 5m0s restarting failed container".to_string());
        assert!(cause_words(&sent, true).ends_with(stopped));
        // It is the cause and the start, as the head says.
        let tags = |node: &WhyNode| -> Vec<(&str, String)> {
            let tags = node.tags.iter();
            tags.map(|tag| (tag.class, tag.text.clone())).collect()
        };
        assert_eq!(
            tags(&node),
            [("root", "Cause racine".into()), ("start", "Départ".into())]
        );
        // Not the one that stands for its Deployment, which the head names.
        let stands_in = document_chain(
            &catalog(),
            &chain,
            DocumentView {
                expanded: &BTreeSet::new(),
                others_open: false,
                stands_in: true,
                headed: false,
            },
            None,
            chain.computed_at,
        );
        let node = stands_in.cause().expect("the Pod");
        assert_eq!(tags(node), [("start", "Départ".into())]);
        assert!(!stands_in.markdown().contains("Cause racine"));
    }

    #[test]
    fn a_pod_that_runs_without_being_ready_needs_attention() {
        let chain = fixture::own_cause_chain(
            Code::ReasonPodNotReady,
            TrackSeverity::Warning,
            &[("container", "api"), ("status", "Running")],
        );
        let (gravity, node, _) = own_cause(&chain);
        assert_eq!(gravity, Some(Gravity::Attention));
        assert_eq!(tones(&node), [("Pas Ready", Tone::Warning)]);
        assert_eq!(node.tags[0].class, "root warn");
    }

    #[test]
    fn an_object_that_does_not_exist_is_not_offered() {
        let mut chain = fixture::absent_secret_chain();
        let mut why = document(&chain, &BTreeSet::new(), false);
        let cause = why.cause().expect("the Secret");
        assert_eq!((cause.kind.as_str(), &cause.object), ("Secret", &None));
        assert_eq!(why.open, None);
        assert_eq!(double_click_object(&why, cause.id), None);
        let opens: Vec<Kind> = (node_objects(&why).iter())
            .map(|(_, object)| object.kind)
            .collect();
        assert_eq!(opens, [Kind::Pod], "Enter opens the start alone");
        // The pane of a problem has a button of its own: Enter does what it says.
        why.open = Some(OpenAction {
            label: "Ouvrir le Pod".to_string(),
            target: chain.start.clone(),
        });
        let opens = node_objects(&why);
        assert_eq!(opens.len(), 2);
        assert!(opens.iter().all(|(_, object)| *object == chain.start));
        // Nothing proves that this one is not there.
        chain.nodes[0].freshness = Freshness::AbsentUnconfirmed { list_at: None };
        let why = document(&chain, &BTreeSet::new(), false);
        let open = why.open.as_ref().expect("a way to look");
        assert_eq!(open.label, "Ouvrir le Secret");
        assert!(why.cause().expect("the Secret").object.is_some());
    }

    #[test]
    fn a_cause_without_a_rule_of_its_own_says_the_rule_of_its_track() {
        // A host may give the ExternalSecret that does not map the key no rule of its
        // own: its state would read "Synchronisé"; the headline, the cause node and
        // the cause banner say the rule of the main track instead.
        let mut chain = fixture::multi_track_pod_chain();
        chain.nodes[0].rule = None;
        let why = document(&chain, &BTreeSet::new(), false);
        let expected = catalog().track_sentence(&chain, &chain.tracks[0], chain.computed_at);
        assert_eq!(headline(&why), expected);
        assert_ne!(
            expected,
            catalog().node_sentence(&chain.nodes[0], chain.computed_at)
        );
        // The cause node does not say the headline again; its state ("Synchronisé")
        // is fine, so it is not red.
        let cause = why.cause().unwrap();
        assert_ne!(cause.sentence, expected);
        assert!(
            cause.state_parts.iter().all(|part| part.tone == Tone::Good),
            "{:?}",
            cause.state_parts
        );
        assert_eq!(cause.tone, Tone::Critical, "its point stays red");
    }

    #[test]
    fn a_probable_cause_says_so_and_a_chain_without_track_has_no_cause() {
        let mut chain = fixture::s1_external_secret_chain();
        chain.tracks[0].certainty = Certainty::Probable;
        chain.nodes[0].certainty = Certainty::Probable;
        chain.nodes[0].freshness = kd_api::Freshness::Forbidden { at: 1 };
        let why = document(&chain, &BTreeSet::new(), false);
        let cause = why.cause().expect("a cause");
        assert_eq!(cause.tags[0].text, "Cause probable");
        assert!(why.header.probable);
        assert_eq!(why.header.gravity, Some(Gravity::Attention));

        // Less sure because it was read a while ago: as serious as when it was read.
        chain.tracks[0].dated = true;
        let why = document(&chain, &BTreeSet::new(), false);
        assert!(why.header.probable);
        assert_eq!(why.header.gravity, Some(Gravity::Critical));

        // An old cause that something else already made uncertain does not get worse.
        chain.tracks[0].dated = false;
        chain.nodes[0].freshness = Freshness::PossiblyStale { last_proof: 1 };
        let why = document(&chain, &BTreeSet::new(), false);
        assert_eq!(why.header.gravity, Some(Gravity::Attention));

        let healthy = fixture::healthy_external_secret_chain();
        let why = document(&healthy, &BTreeSet::new(), false);
        assert!(why.cause().is_none());
        assert_eq!(why.header.gravity, None);
        assert!(why.header.headline.iter().any(|segment| segment.mono));
        assert!(why.outcome.is_some());
    }

    // ------------------------------------------------------------ Argo CD

    #[test]
    fn a_resource_line_is_read_back() {
        assert_eq!(
            parse_resource("Deployment payments/api · OutOfSync · Degraded : it : failed"),
            Some(ArgoResource {
                kind: "Deployment".to_string(),
                namespace: Some("payments".to_string()),
                name: "api".to_string(),
                statuses: vec!["OutOfSync".to_string(), "Degraded".to_string()],
                message: Some("it : failed".to_string()),
            })
        );
        let cluster = parse_resource("ClusterRole viewer · OutOfSync").unwrap();
        assert_eq!(cluster.namespace, None);
        assert_eq!(cluster.message, None);
        assert_eq!(parse_resource("garbage"), None);
    }

    #[test]
    fn a_degraded_application_has_its_resource_as_cause_and_its_sync() {
        let why = argo(&fixture::argo_degraded_fields(), false);
        // Cause on top (the Deployment, it has a message), two more resources, the
        // folded group, the sync, the Application at the bottom.
        assert_eq!(
            node_names(&why),
            vec![
                "payments/payments-api",
                "payments/api",
                "payments/migrate",
                "e181967",
                "argocd/payments-api"
            ]
        );
        let cause = why.cause().expect("a cause");
        assert_eq!(cause.kind, "Deployment");
        assert_eq!(cause.name, "payments/payments-api");
        assert_eq!(
            cause.raw.as_ref().unwrap().message,
            fixture::ARGO_DEPLOYMENT_MESSAGE
        );
        assert_eq!(
            cause.sentence, "En mauvaise santé",
            "the box is not said twice"
        );
        assert_eq!(
            cause.object.as_ref().map(|object| object.name.as_str()),
            Some("payments-api")
        );
        assert_eq!(
            headline(&why),
            "Deployment payments/payments-api est Degraded"
        );
        assert_eq!(why.header.gravity, Some(Gravity::Critical));
        assert_eq!(why.open.as_ref().unwrap().label, "Ouvrir le Deployment");
        let group = why
            .lines
            .iter()
            .find_map(|line| match line {
                WhyLine::Group(group) => Some(group.clone()),
                _ => None,
            })
            .expect("the folded resources");
        assert_eq!(group.summary, "+3 autres ressources en écart");
        assert!(!group.expanded);
        let edges: Vec<&str> = why
            .lines
            .iter()
            .filter_map(|line| match line {
                WhyLine::Edge(edge) => Some(edge.label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(edges, vec!["applique", "dernière synchro"]);
        let start = why.nodes().last().unwrap();
        assert_eq!(start.state.as_deref(), Some("Synced · Degraded"));
        // Each status in its tone: "Synced" is fine, only "Degraded" is red.
        assert_eq!(
            tones(start),
            vec![("Synced", Tone::Good), ("Degraded", Tone::Critical)]
        );
        assert_eq!(start.place, Place::Start);
        // The last sync keeps the message of its `SyncError` with its own, and says
        // when it ended.
        let sync = why
            .nodes()
            .find(|node| node.icon == NodeIcon::Sync)
            .unwrap();
        let raw = sync.raw.as_ref().unwrap();
        assert!(raw.head.starts_with("Failed · "), "{}", raw.head);
        assert!(
            raw.message
                .contains("SyncError : Failed sync attempt to main")
        );
        assert!(
            sync.sentence.starts_with("La dernière synchro a échoué · "),
            "{}",
            sync.sentence
        );
        // "Where it comes from", and the last operation with its time.
        let facts = why.facts.as_ref().unwrap();
        let last = facts.rows.last().unwrap();
        assert!(last.1.starts_with("Failed · "), "{:?}", facts.rows);
        // Unfolded: the hidden resource is drawn as a member.
        let open = argo(&fixture::argo_degraded_fields(), true);
        assert_eq!(
            node_names(&open),
            vec![
                "payments/payments-api",
                "payments/api",
                "payments/migrate",
                "payments/api-config",
                "e181967",
                "argocd/payments-api"
            ]
        );
        assert!(open.nodes().any(|node| node.member));
        // The keyboard stops on every node and on the group header.
        assert!(focus_order(&why).contains(&ChainFocus::Group(SIBLINGS_GROUP)));
    }

    /// Rule G4: an object of the same name here is another one.
    #[test]
    fn a_resource_opens_only_by_the_key_the_host_gave() {
        let fields = fixture::argo_degraded_fields();
        let here = deployed(&fields);
        let key = here.resources[0].key.clone();
        assert!(key.is_some());
        let why = argo_with(&fields, &here, false);
        assert_eq!(why.cause().expect("the Deployment").object, key);
        assert_eq!(why.open.map(|open| open.target), key);

        // On another cluster, no resource has a key: "Open" is the Application.
        let mut elsewhere = here.clone();
        elsewhere.other_cluster = Some("prod-eu-west".to_string());
        elsewhere.resources[0].key = None;
        // Two groups serve a Deployment of this name: the line does not say which it is.
        let mut twice = here.clone();
        twice.resources.push(DeployedResource {
            group: "example.com".to_string(),
            key: key.map(|key| ObjectKey {
                kind: Kind::Resource(ResourceId::of("example.com", "deployments")),
                ..key
            }),
            ..here.resources[0].clone()
        });
        for depth in [elsewhere, twice] {
            let why = argo_with(&fields, &depth, false);
            let cause = why.cause().expect("the Deployment");
            assert_eq!(cause.name, "payments/payments-api");
            assert_eq!(cause.object, None);
            let open = why.open.as_ref().expect("it opens");
            assert_eq!(open.target, fixture::argo_app("payments-api"));
            assert_eq!(open.label, "Ouvrir l'Application");
        }
    }

    #[test]
    fn the_sync_is_the_cause_when_no_resource_says_why() {
        let fields: Vec<SummaryField> = fixture::argo_degraded_fields()
            .into_iter()
            .filter(|line| {
                line.label != kd_api::resources::argo::fields::RESOURCE
                    && line.label != kd_api::resources::argo::fields::MORE_RESOURCES
            })
            .chain(std::iter::once(SummaryField {
                label: kd_api::resources::argo::fields::RESOURCE.to_string(),
                value: "Service payments/api · OutOfSync · Missing".to_string(),
            }))
            .collect();
        let why = argo(&fields, false);
        let cause = why.cause().unwrap();
        assert_eq!(cause.id, 1);
        assert!(
            cause
                .sentence
                .starts_with("La dernière synchro a échoué · "),
            "{}",
            cause.sentence
        );
        assert_eq!(
            headline(&why),
            "La dernière synchro de payments-api a échoué"
        );
        assert!(
            why.header.since.is_some(),
            "the end of the failed operation"
        );
        assert_eq!(
            node_names(&why),
            vec!["e181967", "payments/api", "argocd/payments-api"]
        );
    }

    #[test]
    fn a_synced_and_healthy_application_has_one_quiet_line() {
        let why = argo(&fixture::argo_healthy_fields(), false);
        assert!(why.lines.is_empty());
        assert_eq!(
            why.quiet.as_deref(),
            Some("Synchronisée et saine\u{a0}: rien à signaler.")
        );
        assert_eq!(why.header.gravity, None);
        assert_eq!(why.facts.as_ref().map(|facts| facts.rows.len()), Some(5));
        assert!(focus_order(&why).is_empty());
        assert!(!why.json);
        // Its copy names it and says it once.
        assert_eq!(
            why.markdown().lines().next(),
            Some("### `payments-api` est synchronisée et saine")
        );
        assert!(!why.markdown().contains("rien à signaler"));
        // Not read yet: the waiting line.
        let key = fixture::argo_app("x");
        let waiting = argo_chain(
            &catalog(),
            ArgoInput {
                key: &key,
                fields: None,
                depth: None,
                row_sync: None,
                row_health: None,
            },
            false,
            None,
            fixture::NOW,
        );
        assert!(matches!(waiting, WhyState::Waiting { .. }));
    }

    // ------------------------------------------------------------ cert-manager

    #[test]
    fn a_failing_challenge_is_the_cause_above_its_order_and_request() {
        let issuance = fixture::failing_issuance(fixture::NOW);
        let why = cert(
            &fixture::certificate_failing_fields(),
            Some(&issuance),
            5 * DAY,
            false,
        );
        assert_eq!(
            node_kinds(&why),
            vec!["Challenge", "Order", "CertificateRequest", "Certificate"]
        );
        let cause = why.cause().unwrap();
        assert_eq!(cause.kind, "Challenge");
        assert_eq!(cause.sentence, "Prouve le contrôle de shop.example.com");
        assert_eq!(
            cause.raw.as_ref().unwrap().message,
            fixture::CHALLENGE_REASON
        );
        assert_eq!(headline(&why), "Le défi ACME de shop.example.com échoue");
        assert_eq!(why.header.gravity, Some(Gravity::Critical));
        assert_eq!(
            why.header.affected.as_deref(),
            Some("3 objets · Certificate Prêt")
        );
        let request = why.nodes().find(|node| node.id == 1).unwrap();
        assert_eq!(
            request.sentence,
            "Approuvée · il y a 52m · 1 demande plus ancienne"
        );
        assert!(request.raw.is_some(), "its message, for its tooltip");
        let certificate = why.nodes().last().unwrap();
        assert!(
            certificate
                .sentence
                .starts_with("Expire dans 5d · 4 échecs d'émission d'affilée · dernier à "),
            "{}",
            certificate.sentence
        );
        let edges: Vec<&str> = why
            .lines
            .iter()
            .filter_map(|line| match line {
                WhyLine::Edge(edge) => Some(edge.label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            edges,
            vec!["défi de validation", "commande ACME", "demande"]
        );
    }

    #[test]
    fn an_order_cause_leaves_out_the_steps_under_it_that_do_not_fail() {
        let mut issuance = fixture::failing_issuance(fixture::NOW);
        issuance.order.as_mut().unwrap().reason = Some("Failed to finalize Order: 429".to_string());
        let challenge = &mut issuance.challenges[0];
        challenge.severity = Severity::Healthy;
        challenge.state = Some("valid".to_string());
        challenge.reason = None;
        let why = cert(
            &fixture::certificate_failing_fields(),
            Some(&issuance),
            5 * DAY,
            false,
        );
        assert_eq!(
            node_kinds(&why),
            vec!["Order", "CertificateRequest", "Certificate"]
        );
        assert_eq!(why.cause().unwrap().kind, "Order");
    }

    #[test]
    fn an_expiring_certificate_is_its_own_cause_without_a_box() {
        let mut issuance = fixture::failing_issuance(fixture::NOW);
        for challenge in &mut issuance.challenges {
            challenge.severity = Severity::Progressing;
            challenge.state = Some("pending".to_string());
            challenge.reason = Some(
                "Waiting for HTTP-01 challenge propagation: wrong status code '503', expected '200'"
                    .to_string(),
            );
        }
        issuance.older_requests = 2;
        let order = issuance.order.as_mut().unwrap();
        order.severity = Severity::Progressing;
        order.state = Some("pending".to_string());
        let why = cert(
            &fixture::certificate_renewing_fields(),
            Some(&issuance),
            21 * DAY,
            false,
        );
        let cause = why.cause().unwrap();
        assert_eq!(cause.id, 0);
        assert_eq!(cause.place, Place::Cause);
        assert!(cause.raw.is_none(), "expiring only: no raw box");
        assert_eq!(why.header.gravity, Some(Gravity::Attention));
        assert_eq!(headline(&why), "shop-tls expire dans 21d");
        // Cause on top: the chain is the Certificate alone; the steps of the issuance
        // under way, which do not fail, are the aside under it (the request that waits
        // is not blamed while the issuance does not fail), each with its state, its
        // sentence and its message, and the `Issuing` line of the renewal.
        let chain_kinds: Vec<&str> = why
            .lines
            .iter()
            .filter_map(|line| match line {
                WhyLine::Node(node) => Some(node.kind.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(chain_kinds, vec!["Certificate"]);
        let aside = why.aside.as_ref().expect("the issuance under way");
        assert_eq!(aside.title, "Émission en cours");
        let note = aside.note.as_ref().expect("the Issuing line");
        // The reason "Renewing" opens the message: it reads once.
        assert_eq!(note.text, "Renewing certificate as renewal was scheduled");
        let aside_kinds: Vec<&str> = aside
            .lines
            .iter()
            .filter_map(|line| match line {
                WhyLine::Node(node) => Some(node.kind.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            aside_kinds,
            vec!["Challenge", "Order", "CertificateRequest"]
        );
        assert!(aside.lines.iter().all(|line| match line {
            WhyLine::Node(node) => node.place == Place::Link && node.tags.is_empty(),
            _ => true,
        }));
        // The pending Challenge says why in its sentence; the request keeps its older
        // requests; every message is in the copy, fenced.
        let challenge = why.nodes().find(|node| node.kind == "Challenge").unwrap();
        assert!(challenge.sentence.contains("wrong status code '503'"));
        let request = why
            .nodes()
            .find(|node| node.kind == "CertificateRequest")
            .unwrap();
        assert!(
            request.sentence.contains("2 demandes plus anciennes"),
            "{}",
            request.sentence
        );
        let markdown = why.markdown();
        for text in [
            "Émission en cours",
            "Renewing certificate as renewal was scheduled",
            "wrong status code '503', expected '200'",
            "2 demandes plus anciennes",
        ] {
            assert!(markdown.contains(text), "{text}: {markdown}");
        }
        // The steps are not in the key/value block of the Certificate any more.
        let rows: Vec<&str> = why
            .facts
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|row| row.0.as_str())
            .collect();
        for kind in ["Challenge", "Order", "CertificateRequest"] {
            assert!(!rows.contains(&kind), "{rows:?}");
        }
        // They are in the keyboard order, after the Certificate.
        assert_eq!(focus_order(&why).len(), 4);
    }

    #[test]
    fn a_failing_issuance_without_a_failing_step_makes_the_certificate_the_cause() {
        let why = cert(
            &fixture::certificate_failing_fields(),
            None,
            60 * DAY,
            false,
        );
        let cause = why.cause().unwrap();
        assert_eq!(cause.id, 0);
        let raw = cause.raw.as_ref().expect("the Issuing message");
        assert_eq!(raw.head, "Failed");
        assert!(
            raw.message
                .starts_with("The certificate request has failed")
        );
        assert_eq!(headline(&why), "shop-tls ne peut pas être émis");
    }

    #[test]
    fn a_table_not_read_is_an_unknown_node_and_a_fine_certificate_is_quiet() {
        let mut issuance = fixture::failing_issuance(fixture::NOW);
        issuance.request = None;
        issuance.order = None;
        issuance.challenges.clear();
        issuance.requests_read = ChainRead::Forbidden {
            verb: "list".to_string(),
            resource: "certificaterequests.cert-manager.io".to_string(),
        };
        let why = cert(
            &fixture::certificate_failing_fields(),
            Some(&issuance),
            5 * DAY,
            false,
        );
        let unread = why.nodes().find(|node| node.id == 1).expect("the requests");
        assert!(unread.absent);
        assert_eq!(unread.tone, Tone::Probable);
        assert!(
            unread.raw.as_ref().unwrap().message
                == "kubectl auth can-i list certificaterequests.cert-manager.io -n web \
                    --context=kind-dev"
        );
        assert_ne!(why.cause().map(|node| node.id), Some(1), "never the cause");

        let fine = [SummaryField {
            label: kd_api::resources::cert_manager::fields::READY.to_string(),
            value: "True".to_string(),
        }];
        let why = cert(&fine, None, 60 * DAY, false);
        assert!(why.quiet.is_some());
        assert!(why.lines.is_empty());
    }

    // ------------------------------------------------------------ the adapters' copy

    #[test]
    fn the_copy_of_an_adapter_is_safe_markdown_with_every_node() {
        let mut fields = fixture::argo_degraded_fields();
        fields.push(SummaryField {
            label: kd_api::resources::argo::fields::RESOURCE.to_string(),
            value: "Secret payments/x · Degraded : ```\n# boom\u{202E} <img src=x> [a](b)"
                .to_string(),
        });
        let why = argo(&fields, false);
        let markdown = why.markdown();
        assert!(
            markdown.starts_with("### Deployment `payments/payments-api` est Degraded\n"),
            "{markdown}"
        );
        // Every node, numbered, the folded ones too; the raw messages in fenced blocks.
        for node in [
            "Job `payments/migrate`",
            "Secret `payments/x`",
            "Application `argocd/payments-api`",
        ] {
            assert!(markdown.contains(node), "{node} missing: {markdown}");
        }
        assert!(markdown.contains("\n7. "), "{markdown}");
        assert!(markdown.contains("↑ applique"));
        assert!(
            markdown.contains("D'où elle vient\n- Projet\u{a0}: `payments`"),
            "{markdown}"
        );
        // Cluster text cannot break out: no bidi control; in a sentence it is escaped
        // (no code, heading, HTML or link opened); a raw message is in a fenced block
        // longer than its backticks, indented under its item.
        assert!(!markdown.contains('\u{202E}'));
        assert!(
            markdown.contains("   ```` ``` # boom <img src=x> [a](b) ````\n"),
            "{markdown}"
        );
        assert!(
            markdown
                .contains("   ````\n   Degraded\n   ```\n   # boom <img src=x> [a](b)\n   ````")
        );
    }

    /// The Markdown outside its code spans and fenced blocks: what a paste renders as
    /// text (and where GitHub would make links, mentions and emojis).
    fn outside_code(markdown: &str) -> String {
        let mut outside = String::new();
        let mut fence: Option<String> = None;
        for line in markdown.lines() {
            let trimmed = line.trim_start();
            match &fence {
                Some(open) => {
                    if trimmed == open {
                        fence = None;
                    }
                    continue;
                }
                None if trimmed.starts_with("```") => {
                    let run: String = trimmed.chars().take_while(|c| *c == '`').collect();
                    if trimmed == run {
                        fence = Some(run);
                        continue;
                    }
                }
                None => {}
            }
            let mut rest = line;
            while let Some(at) = rest.find('`') {
                if rest[..at].ends_with('\\') {
                    outside.push_str(&rest[..=at]);
                    rest = &rest[at + 1..];
                    continue;
                }
                outside.push_str(&rest[..at]);
                let run: String = rest[at..].chars().take_while(|c| *c == '`').collect();
                let after = &rest[at + run.len()..];
                match after.find(run.as_str()) {
                    Some(end) => rest = &after[end + run.len()..],
                    None => {
                        rest = after;
                    }
                }
            }
            outside.push_str(rest);
            outside.push('\n');
        }
        outside
    }

    #[test]
    fn cluster_text_that_could_link_or_mention_is_copied_in_code() {
        // An Argo CD message and a cert-manager domain and reason with a mention, an
        // email, URLs: a paste on GitHub must not make them live.
        let mut fields = fixture::argo_degraded_fields();
        fields.push(field(
            kd_api::resources::argo::fields::RESOURCE,
            "Job payments/ping · Degraded : pinging @octocat at mail admin@evil.example",
        ));
        fields.push(field(
            kd_api::resources::argo::fields::CONDITION,
            "OrphanedResourceWarning : see https://evil.example/x and www.evil.example",
        ));
        let why = argo(&fields, true);
        let markdown = why.markdown();
        assert!(
            markdown.contains("`pinging @octocat at mail admin@evil.example`"),
            "{markdown}"
        );
        let mut issuance = fixture::failing_issuance(fixture::NOW);
        let challenge = &mut issuance.challenges[0];
        challenge.domain = Some("@octocat.evil.example".to_string());
        challenge.severity = Severity::Progressing;
        challenge.state = Some("pending".to_string());
        let mut second = issuance.challenges[0].clone();
        second.key.name = "shop-tls-4-2".to_string();
        second.severity = Severity::Failing;
        second.state = Some("errored".to_string());
        second.domain = Some("www.evil.example".to_string());
        second.reason = Some("see https://evil.example/p or mail a@b.co".to_string());
        issuance.challenges.push(second);
        let cert = cert(
            &fixture::certificate_failing_fields(),
            Some(&issuance),
            5 * DAY,
            true,
        );
        for markdown in [markdown, cert.markdown()] {
            let text = outside_code(&markdown);
            for live in ["@", "://", "www."] {
                assert!(
                    !text.contains(live),
                    "{live} outside code in:\n{text}\n---\n{markdown}"
                );
            }
        }
        // A plain word stays text: no code where nothing could link.
        assert!(
            why.markdown()
                .starts_with("### Deployment `payments/payments-api` est Degraded\n")
        );
    }

    /// The core writes a code; what Argo CD may do stays as Argo CD calls it.
    #[test]
    fn how_an_application_syncs_is_in_the_language_of_the_app() {
        use kd_api::resources::argo::fields as names;
        let says = |locale, value: &str| {
            let catalog = catalog().with_locale(locale);
            let fields = [field(names::AUTO_SYNC, value)];
            let facts = argo_facts(&catalog, &fields, fixture::NOW).expect("a fact");
            facts.rows[0].1.clone()
        };
        assert_eq!(says(Locale::Fr, "manual"), "manuelle");
        assert_eq!(says(Locale::En, "manual"), "manual");
        assert_eq!(says(Locale::Fr, "automated"), "automatique");
        assert_eq!(
            says(Locale::Fr, "automated (prune, selfHeal)"),
            "automatique (prune, selfHeal)"
        );
    }

    #[test]
    fn every_condition_of_an_application_is_drawn_and_copied() {
        use kd_api::resources::argo::fields as names;
        // Only an `InvalidSpecError`: it is the cause, with its message in the box.
        let message = "application destination {https://kubernetes.default.svc payments} do not \
                       match any of the allowed destinations in project payments";
        let fields = vec![
            field(names::SYNC, "Unknown"),
            field(names::HEALTH, "Unknown"),
            field(names::CONDITION, &format!("InvalidSpecError : {message}")),
        ];
        let why = argo(&fields, false);
        let cause = why.cause().expect("the condition");
        assert_eq!(cause.kind, "Condition");
        assert_eq!(cause.name, "InvalidSpecError");
        assert_eq!(cause.raw.as_ref().unwrap().message, message);
        assert_eq!(why.header.gravity, Some(Gravity::Critical));
        assert_eq!(
            headline(&why),
            "Argo CD signale InvalidSpecError pour payments-api"
        );
        let app = why.nodes().last().unwrap();
        assert_eq!(
            app.sentence,
            "Argo CD ne connaît pas sa synchro ni sa santé"
        );
        assert!(why.markdown().contains(message), "{}", why.markdown());
        // One of them is known: only the other one is not.
        for (sync, health, says) in [
            ("Unknown", "Healthy", "Argo CD ne connaît pas sa synchro"),
            ("Synced", "Unknown", "Argo CD ne connaît pas sa santé"),
        ] {
            let fields = [field(names::SYNC, sync), field(names::HEALTH, health)];
            let why = argo(&fields, false);
            assert_eq!(why.nodes().last().expect("the app").sentence, says);
        }
        // A warning condition on a synced and healthy Application: not quiet, it needs
        // attention.
        let fields = vec![
            field(names::SYNC, "Synced"),
            field(names::HEALTH, "Healthy"),
            field(
                names::CONDITION,
                "OrphanedResourceWarning : Application has 3 orphaned resources",
            ),
        ];
        let why = argo(&fields, false);
        assert!(why.quiet.is_none());
        assert_eq!(why.header.gravity, Some(Gravity::Attention));
        assert_eq!(why.cause().unwrap().name, "OrphanedResourceWarning");
        assert_eq!(
            why.nodes().last().unwrap().sentence,
            "Toutes les ressources gérées sont synchronisées et saines"
        );
        // Out of sync without a resource line: its state, not "all synced".
        let fields = vec![
            field(names::SYNC, "OutOfSync"),
            field(names::HEALTH, "Healthy"),
        ];
        let why = argo(&fields, false);
        assert_eq!(
            why.nodes().last().unwrap().sentence,
            "Diffère de ce que déclare Git"
        );
    }

    #[test]
    fn a_live_update_keeps_the_cursor_on_its_resource() {
        let id_of = |why: &WhyChain, name: &str| {
            why.nodes()
                .find(|node| node.name == name)
                .map(|node| node.id)
                .unwrap()
        };
        let before = argo(&fixture::argo_degraded_fields(), true);
        let mut fields = fixture::argo_degraded_fields();
        fields.insert(
            1,
            field(
                kd_api::resources::argo::fields::RESOURCE,
                "Service payments/web · OutOfSync · Missing",
            ),
        );
        let after = argo(&fields, true);
        for name in ["payments/api-config", "payments/migrate", "payments/api"] {
            assert_eq!(id_of(&before, name), id_of(&after, name), "{name}");
        }
        assert_eq!(before.reveal_key, after.reveal_key, "same conclusion");
        let ids: BTreeSet<u32> = after.nodes().map(|node| node.id).collect();
        assert_eq!(ids.len(), after.nodes().count(), "unique ids");
    }

    #[test]
    fn a_certificate_without_its_row_reads_its_summary() {
        use kd_api::resources::cert_manager::fields as names;
        let key = fixture::certificate("shop-tls");
        let read = |fields: &[SummaryField]| {
            shown(cert_chain(
                &catalog(),
                CertInput {
                    key: &key,
                    fields: Some(fields),
                    issuance: None,
                    row_ready: None,
                    expires: None,
                    renews: None,
                },
                false,
                None,
                fixture::NOW,
            ))
        };
        // Its expiry from its summary: ready and far from it, nothing to report.
        let why = read(&[
            field(names::READY, "True"),
            field(names::NOT_AFTER, "2027-02-01 08:00:00 UTC"),
        ]);
        assert!(why.quiet.is_some(), "{:?}", why.header);
        // No expiry known: never "isn't ready" of a ready Certificate.
        let why = read(&[
            field(names::READY, "True"),
            field(names::SECRET, "shop-tls"),
        ]);
        assert_eq!(headline(&why), "shop-tls est prêt");
    }

    #[test]
    fn failing_renewals_blame_the_request_that_says_why() {
        use kd_api::resources::cert_manager::fields as names;
        let mut issuance = fixture::failing_issuance(fixture::NOW);
        issuance.order = None;
        issuance.challenges.clear();
        let request = issuance.request.as_mut().unwrap();
        request.message = Some("Failed to sign certificate: vault: permission denied".to_string());
        // Four failed issuances, no `Issuing` line (kd-core keeps it only while one
        // runs), 60 days left.
        let fields = [
            field(names::READY, "True"),
            field(names::FAILED_ATTEMPTS, "4"),
            field(names::SECRET, "shop-tls"),
        ];
        let why = cert(&fields, Some(&issuance), 60 * DAY, false);
        let cause = why.cause().expect("a cause");
        assert_eq!(cause.kind, "CertificateRequest");
        assert_eq!(
            cause.raw.as_ref().unwrap().message,
            "Failed to sign certificate: vault: permission denied"
        );
        assert_eq!(why.header.gravity, Some(Gravity::Attention));
        assert_eq!(
            headline(&why),
            "La CertificateRequest shop-tls-4 n'est pas prête"
        );
        // Without a request that says why, the failing issuance makes the Certificate
        // the cause.
        let why = cert(&fields, None, 60 * DAY, false);
        assert_eq!(why.cause().map(|node| node.id), Some(0));
        assert_eq!(headline(&why), "shop-tls ne peut pas être émis");
    }

    /// "Problèmes" counts it as critical: nothing says that it is ready.
    #[test]
    fn a_certificate_whose_ready_is_unknown_or_absent_is_not_ready() {
        let key = fixture::certificate("shop-tls");
        let secret = field(cert_fields::SECRET, "shop-tls");
        let unknown = vec![
            field(cert_fields::READY, "Unknown (Pending)"),
            field(cert_fields::READY_MESSAGE, "Waiting for the issuer"),
            secret.clone(),
        ];
        for (fields, expires) in [
            (unknown.clone(), None),
            (unknown.clone(), Some(fixture::NOW + 60 * DAY)),
            (vec![secret], None),
        ] {
            let input = CertInput {
                key: &key,
                fields: Some(&fields),
                issuance: None,
                row_ready: None,
                expires,
                renews: None,
            };
            let why = shown(cert_chain(&catalog(), input, false, None, fixture::NOW));
            assert_eq!(why.header.gravity, Some(Gravity::Critical), "{fields:?}");
            assert_eq!(headline(&why), "shop-tls n'est pas prêt");
            let cause = why.cause().expect("a cause");
            assert_eq!(cause.kind, "Certificate");
            assert_eq!(tones(cause), vec![("Prêt · inconnu", Tone::Critical)]);
            let said = cause.raw.as_ref().map(|raw| raw.message.as_str());
            let expected = (fields.len() == unknown.len()).then_some("Waiting for the issuer");
            assert_eq!(said, expected);
        }
    }

    #[test]
    fn times_and_sentences_of_the_summaries_are_read() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("1970-01-02 00:00:01 UTC"), Some(86_401_000));
        assert_eq!(parse_utc("2026-11-14T09:12:00Z"), Some(1_794_647_520_000));
        assert_eq!(parse_utc("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_utc("soon"), None);
        assert_eq!(first_sentence("It failed. Retrying."), "It failed.");
        assert_eq!(
            first_sentence("a".repeat(200).as_str()).chars().count(),
            160
        );
    }

    /// A first issuance whose HTTP-01 Challenge is pending on its self check, and how
    /// its steps are read.
    fn pending_issuance() -> IssuanceChain {
        let mut issuance = fixture::failing_issuance(fixture::NOW);
        let request = issuance.request.as_mut().unwrap();
        request.severity = Severity::Warning;
        request.message = Some(
            "Waiting on certificate issuance from order web/shop-tls-4-2771503842: \"pending\""
                .to_string(),
        );
        let order = issuance.order.as_mut().unwrap();
        order.severity = Severity::Progressing;
        order.state = Some("pending".to_string());
        order.reason = None;
        let challenge = &mut issuance.challenges[0];
        challenge.severity = Severity::Progressing;
        challenge.state = Some("pending".to_string());
        challenge.reason = Some(
            "Waiting for HTTP-01 challenge propagation: wrong status code '404', expected '200'"
                .to_string(),
        );
        issuance
    }

    /// A Certificate never issued yet (no Secret).
    fn first_issuance_fields() -> Vec<SummaryField> {
        vec![
            field(cert_fields::READY, "False (DoesNotExist)"),
            field(
                cert_fields::ISSUING,
                "DoesNotExist : Issuing certificate as Secret does not exist",
            ),
            field(cert_fields::SECRET, "shop-tls"),
            field(cert_fields::ISSUER, "ClusterIssuer letsencrypt-prod"),
        ]
    }

    #[test]
    fn a_pending_challenge_that_says_why_is_the_cause_of_a_stuck_issuance() {
        let why = cert(
            &first_issuance_fields(),
            Some(&pending_issuance()),
            60 * DAY,
            false,
        );
        // The Challenge, not the request that only waits on it: it needs attention
        // (amber), with its self-check error in the box; the Order and the request stay
        // under it.
        let cause = why.cause().unwrap();
        assert_eq!(cause.kind, "Challenge");
        assert_eq!(cause.tone, Tone::Warning);
        assert_eq!(tones(cause), vec![("Pending", Tone::Warning)]);
        assert!(
            cause
                .raw
                .as_ref()
                .unwrap()
                .message
                .contains("wrong status code '404'")
        );
        // The Certificate is not ready: critical, as in "Problèmes" (I3).
        assert_eq!(why.header.gravity, Some(Gravity::Critical));
        assert_eq!(
            node_kinds(&why),
            vec!["Challenge", "Order", "CertificateRequest", "Certificate"]
        );
        assert!(why.markdown().contains("wrong status code '404'"));
    }

    #[test]
    fn a_step_not_read_or_saying_why_is_never_dropped_above_the_cause() {
        // The Orders may not be listed: the request is the cause as far as the app can
        // see, and the Order that could not be read stays above it, dashed, with the
        // command that checks the permission.
        let mut issuance = pending_issuance();
        issuance.order = None;
        issuance.challenges.clear();
        issuance.orders_read = ChainRead::Forbidden {
            verb: "list".to_string(),
            resource: "orders.acme.cert-manager.io".to_string(),
        };
        let why = cert(&first_issuance_fields(), Some(&issuance), 60 * DAY, false);
        assert_eq!(why.cause().unwrap().kind, "CertificateRequest");
        assert_eq!(
            node_kinds(&why),
            vec!["Order", "CertificateRequest", "Certificate"]
        );
        let order = why.nodes().next().unwrap();
        assert!(order.absent);
        assert!(
            why.markdown()
                .contains("can-i list orders.acme.cert-manager.io -n web --context=kind-dev")
        );
        // An Order that fails with its reason is the cause; a pending Challenge that
        // says why stays above it.
        let mut issuance = pending_issuance();
        let order = issuance.order.as_mut().unwrap();
        order.severity = Severity::Failing;
        order.state = Some("errored".to_string());
        order.reason = Some("Failed to finalize Order: 429 rateLimited".to_string());
        let why = cert(&first_issuance_fields(), Some(&issuance), 60 * DAY, false);
        assert_eq!(why.cause().unwrap().kind, "Order");
        assert_eq!(
            node_kinds(&why),
            vec!["Challenge", "Order", "CertificateRequest", "Certificate"]
        );
        assert!(why.markdown().contains("wrong status code '404'"));
    }

    #[test]
    fn an_overdue_renewal_is_never_quiet_and_the_facts_are_whole() {
        let fields = vec![
            field(cert_fields::READY, "True"),
            field(cert_fields::SECRET, "shop-tls"),
            field(cert_fields::ISSUER, "ClusterIssuer internal-ca"),
            field(cert_fields::COMMON_NAME, "shop.internal"),
            field(cert_fields::DNS_NAMES, "shop.internal"),
            field(cert_fields::NOT_BEFORE, "2026-03-03 08:00:00 UTC"),
            field(cert_fields::NOT_AFTER, "2027-03-03 08:00:00 UTC"),
            field(cert_fields::RENEWAL, "2026-11-09 08:00:00 UTC"),
            field(cert_fields::REVISION, "3"),
        ];
        let key = fixture::certificate("shop-tls");
        let why = shown(cert_chain(
            &catalog(),
            CertInput {
                key: &key,
                fields: Some(&fields),
                issuance: None,
                row_ready: Some("True"),
                expires: Some(fixture::NOW + 100 * DAY),
                renews: Some(fixture::NOW - 5 * DAY),
            },
            false,
            None,
            fixture::NOW,
        ));
        assert!(why.quiet.is_none());
        let cause = why.cause().unwrap();
        assert_eq!(cause.kind, "Certificate");
        assert_eq!(cause.tone, Tone::Warning);
        assert!(cause.sentence.contains("5d"), "{}", cause.sentence);
        assert_eq!(why.header.gravity, Some(Gravity::Attention));
        assert_eq!(
            headline(&why),
            "Le renouvellement de shop-tls a 5d de retard"
        );
        let labels: Vec<&str> = why
            .facts
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|row| row.0.as_str())
            .collect();
        for label in [
            cert_fields::NOT_BEFORE,
            cert_fields::COMMON_NAME,
            cert_fields::REVISION,
        ] {
            assert!(
                labels.contains(&catalog().text(label).as_str()),
                "{labels:?}"
            );
        }
    }

    #[test]
    fn an_expired_certificate_says_it_expired() {
        let fields = vec![
            field(cert_fields::READY, "False (Expired)"),
            field(
                cert_fields::READY_MESSAGE,
                "Certificate expired on Sun, 15 Nov 2026 08:00:00 UTC",
            ),
            field(cert_fields::SECRET, "shop-tls"),
        ];
        let why = cert(&fields, None, -3 * DAY, false);
        assert_eq!(why.cause().unwrap().kind, "Certificate");
        assert_eq!(headline(&why), "shop-tls a expiré il y a 3d");
        assert_eq!(why.header.gravity, Some(Gravity::Critical));
    }

    /// "Cause racine" has the tone of its step in every chain: red only when something fails.
    #[test]
    fn the_tag_of_a_certain_cause_has_the_tone_of_its_step() {
        use kd_api::resources::argo::fields as names;
        let tag = |chain: &WhyChain| {
            let cause = chain.cause().expect("a cause");
            assert_eq!(cause.tags[0].text, "Cause racine");
            (cause.tone, cause.tags[0].class)
        };
        let (red, amber) = ((Tone::Critical, "root"), (Tone::Warning, "root warn"));

        let mut lead = fixture::s1_external_secret_chain();
        assert_eq!(tag(&document(&lead, &BTreeSet::new(), false)), red);
        lead.tracks[0].severity = kd_api::chain::TrackSeverity::Warning;
        lead.nodes[0].reason = kd_api::Code::ReasonNotManagedByEso;
        assert_eq!(tag(&document(&lead, &BTreeSet::new(), false)), amber);

        let stuck = pending_issuance();
        let why = cert(&first_issuance_fields(), Some(&stuck), 60 * DAY, false);
        assert_eq!(why.cause().expect("a cause").kind, "Challenge");
        assert_eq!(tag(&why), amber);
        let why = cert(
            &fixture::certificate_renewing_fields(),
            None,
            21 * DAY,
            false,
        );
        assert_eq!(why.cause().expect("a cause").kind, "Certificate");
        assert_eq!(tag(&why), amber);

        let app = |sync: &str, health: &str| {
            let fields = [field(names::SYNC, sync), field(names::HEALTH, health)];
            tag(&argo(&fields, false))
        };
        assert_eq!(app("Synced", "Degraded"), red);
        assert_eq!(app("OutOfSync", "Healthy"), amber);

        let key = fixture::certificate("shop-tls");
        let alone = |gravity| {
            tag(&node_chain(
                &catalog(),
                NodeInput {
                    key: &key,
                    kind: "Certificate",
                    state: Some("False"),
                    message: None,
                    message_at: None,
                    gravity: Some(gravity),
                    headline: "shop-tls",
                    affected: None,
                    since: None,
                    reveal: "issue",
                },
                None,
            ))
        };
        assert_eq!(alone(Gravity::Critical), red);
        assert_eq!(alone(Gravity::Attention), amber);
    }

    #[test]
    fn a_running_sync_says_what_it_waits_on_and_names_no_cause() {
        use kd_api::resources::argo::fields as names;
        let fields = vec![
            field(names::SYNC, "OutOfSync"),
            field(names::HEALTH, "Progressing"),
            field(names::REVISION, "e181967"),
            field(names::OPERATION, "Running"),
            field(
                names::OPERATION_MESSAGE,
                "waiting for completion of hook batch/Job/db-migrate",
            ),
            field(
                names::RESOURCE,
                "Job payments/db-migrate · OutOfSync · Progressing",
            ),
            field(
                names::RESOURCE,
                "Deployment payments/api · OutOfSync · Progressing : Waiting for rollout to finish",
            ),
        ];
        let why = argo(&fields, false);
        // Nothing failed: no root cause, no eyebrow; the headline says it syncs.
        assert!(why.cause().is_none());
        assert_eq!(why.header.gravity, None);
        assert_eq!(headline(&why), "payments-api se synchronise");
        // The Sync node, neutral, says what the sync waits on, in its sentence, its
        // tooltip and the copy.
        let sync = why.nodes().find(|node| node.id == SYNC_ID).unwrap();
        assert_eq!(sync.tone, Tone::Neutral);
        assert_eq!(tones(sync), vec![("Running", Tone::Neutral)]);
        assert_eq!(
            sync.sentence,
            "waiting for completion of hook batch/Job/db-migrate"
        );
        assert!(sync.raw.is_some());
        assert!(
            why.markdown()
                .contains("waiting for completion of hook batch/Job/db-migrate")
        );
        // A resource that fails with its message is still the cause while it runs.
        let mut failing = fields.clone();
        failing.push(field(
            names::RESOURCE,
            "Job payments/seed · Degraded : Job has reached the specified backoff limit",
        ));
        let why = argo(&failing, false);
        assert_eq!(why.cause().unwrap().name, "payments/seed");
    }

    #[test]
    fn a_condition_that_is_not_the_cause_is_a_line_that_keeps_the_edges() {
        use kd_api::resources::argo::fields as names;
        let fields = vec![
            field(names::SYNC, "Synced"),
            field(names::HEALTH, "Degraded"),
            field(
                names::CONDITION,
                "OrphanedResourceWarning : Application has 2 orphaned resources",
            ),
            field(
                names::RESOURCE,
                "Deployment payments/api · Degraded : Deployment \"api\" exceeded its progress deadline",
            ),
            field(names::RESOURCE, "ConfigMap payments/api-config · OutOfSync"),
        ];
        let why = argo(&fields, false);
        assert_eq!(why.cause().unwrap().name, "payments/api");
        assert!(why.nodes().all(|node| node.icon != NodeIcon::Condition));
        // The resources keep their "manages" edge to the Application.
        let labels: Vec<&str> = why
            .lines
            .iter()
            .filter_map(|line| match line {
                WhyLine::Edge(edge) => Some(edge.label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, vec!["gère"]);
        // The condition is a line under the chain, and in the copy (in code).
        assert_eq!(why.notes.len(), 1);
        let note = &why.notes[0].text;
        assert!(note.contains("OrphanedResourceWarning"), "{note}");
        assert!(
            note.contains("Application has 2 orphaned resources"),
            "{note}"
        );
        assert!(
            why.markdown()
                .contains("`Application has 2 orphaned resources`"),
            "{}",
            why.markdown()
        );
        // A drifting resource is the cause before a warning condition that says why.
        let fields = vec![
            field(names::SYNC, "OutOfSync"),
            field(names::HEALTH, "Healthy"),
            field(
                names::CONDITION,
                "SharedResourceWarning : ConfigMap/api-config is part of applications a and b",
            ),
            field(names::RESOURCE, "ConfigMap payments/api-config · OutOfSync"),
        ];
        let why = argo(&fields, false);
        assert_eq!(why.cause().unwrap().name, "payments/api-config");
        assert_eq!(why.notes.len(), 1);
    }

    #[test]
    fn a_comparison_error_is_critical_and_says_what_it_means() {
        use kd_api::resources::argo::fields as names;
        let fields = vec![
            field(names::SYNC, "Unknown"),
            field(names::HEALTH, "Healthy"),
            field(names::REVISION, "e181967"),
            field(
                names::CONDITION,
                "ComparisonError : Failed to load target state: repository not found",
            ),
        ];
        let why = argo(&fields, false);
        let cause = why.cause().unwrap();
        assert_eq!(cause.id, SYNC_ID);
        assert_eq!(cause.tone, Tone::Critical);
        assert_eq!(why.header.gravity, Some(Gravity::Critical));
        assert_eq!(
            headline(&why),
            "Argo CD signale ComparisonError pour payments-api"
        );
        assert_eq!(
            cause.sentence,
            "Argo CD ne peut pas comparer l'application à sa source"
        );
        // The message of a last operation that no node carries is in its row.
        let fields = vec![
            field(names::SYNC, "OutOfSync"),
            field(names::HEALTH, "Healthy"),
            field(names::OPERATION, "Succeeded"),
            field(
                names::OPERATION_MESSAGE,
                "successfully synced (all tasks run)",
            ),
            field(names::RESOURCE, "ConfigMap payments/api-config · OutOfSync"),
        ];
        let why = argo(&fields, false);
        let row = why.facts.as_ref().unwrap().rows.last().unwrap();
        assert!(
            row.1.ends_with("successfully synced (all tasks run)"),
            "{row:?}"
        );
    }

    #[test]
    fn a_reason_that_opens_its_message_is_said_once() {
        assert!(starts_with_word(
            "Renewing certificate as renewal was scheduled",
            "Renewing"
        ));
        assert!(starts_with_word("renewing certificate", "Renewing"));
        assert!(!starts_with_word("Renewal is late", "Renew"));
        assert!(!starts_with_word("Issuing certificate", "Renewing"));
        assert!(!starts_with_word("Renewing", ""));
        assert!(starts_with_word("Renewing", "Renewing"));
        assert!(!starts_with_word("é", "e"));
    }
}
