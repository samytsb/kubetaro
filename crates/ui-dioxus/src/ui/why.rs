//! The shared "Why?" component: one look for the issue pane of the Issues screen and the
//! Why tab of a detail, whatever the object. It draws the model of [`crate::why_chain`], filled by one of
//! its six adapters: the chain of the core (a Pod, an ExternalSecret), an Argo CD
//! Application, a cert-manager Certificate, the way of a request (a Service, an Ingress, an
//! HTTPRoute), what keeps an object that is being deleted (any kind), the road of a scale-up (an
//! autoscaler, an object of KEDA, a workload they drive).
//!
//! Top to bottom: the header (an eyebrow with the severity and "since HH:MM", the cause
//! as a 17 px sentence, "Root cause" and "Affected"), a "Why" rule with the live
//! indicator at its right (a chain of the core), then the trace, cause first. In a detail
//! its steps ([`crate::why_chain::steps`]) stand from left to right, joined by a hairline
//! that carries the name of each edge; with more than four of them, on a narrow page and
//! in the issue pane they follow one vertical rail. A step has its number in a disc: the
//! cause filled, a failing link ringed in its tone, the start ringed in `--text-2`. Each
//! node is its kind (icon, kind, tag, the state at the right), its `ns/name` in mono and
//! one sentence; the raw message box only on the cause, the raw message of any other node
//! in its styled tooltip; sibling groups that unfold; "Autres pistes (n)". Under it the
//! aside of a Certificate that is its own cause (its issuance under way, a second trace
//! without cause), the notes and the key/value block of the adapter. The actions are one row at the bottom:
//! "Open <kind> ↵", "Copy chain y", and "⋯" ("Copy as JSON" on a chain of the core,
//! "Open a shell s" on a chain with a Pod, protected, disabled with its reason).
//!
//! Rules of `docs/behaviour.md`:
//! - R1: the raw box wraps inside long tokens and is clamped to 6 lines, its head line
//!   included; a clamped box ends with an ellipsis and shows its full message in a
//!   hover tooltip styled like the chart's (no `title` attribute); the tooltip of
//!   another node shows on hover and on the node the user moved the cursor to (class
//!   `moved`), never on the default cursor alone;
//! - R2: "Autres pistes (n)" unfolded is one compact row per other track;
//! - R3: the keyboard focus (a node, a group header, the "Autres pistes" header or one
//!   of its rows) is scrolled into view at the nearest edge ([`super::run_effects`]);
//! - R9: the shared component and its adapters.
//!
//! Movement: every line of the trace is keyed by the conclusion of the chain, so the
//! reveal (60 ms stagger, 180 ms ease-out) plays once per conclusion and never on a
//! live update of the same one. Every list here is keyed by an element (never an
//! `rsx!{}` item). Drawing it sends nothing.
//!
//! A click in the drawer is ignored for [`crate::state::CLICK_GUARD`] after the row
//! click that opened it ([`chain_click`]).

use dioxus::prelude::*;
use kd_api::chain::ChainDocument;
use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::resources::argo::{self, columns as argo_columns};
use kd_api::resources::cert_manager;
use kd_api::resources::{CellValue, KindView};
use kd_api::{Kind, ObjectKey};
use kd_catalog::TextSegment;
use kd_catalog::keys;
use kd_catalog::why::keys as why_keys;

use super::icons::frame::FrameIcon;
use super::{View, icons, remember_chain_item};
use crate::chain::{
    ChainFocus, CopyFormat, MEMBER_INDENT, RAW_TEXT_WIDTH, focused_item, raw_box_is_clamped,
    tone_class,
};
use crate::clipboard;
use crate::keys::{
    Effect, chain_click, focus_region, opened_tab, set_chain_cursor, summary_target,
    toggle_other_leads,
};
use crate::state::{Region, Screen};
use crate::why_chain::{
    ArgoInput, CertInput, DeletionInput, DocumentView, Gravity, HELD_CAUSE, NodeIcon, NodeInput,
    OtherLeads, OtherRow, Place, ReachInput, STEPS_ACROSS, ScalingInput, WhyChain, WhyEdge,
    WhyGroup, WhyLine, WhyNode, WhyState, WhyStep, argo_chain, cert_chain, deletion_chain,
    document_chain, double_click_object, focus_order, gravity_text, node_chain, node_objects,
    reach_chain, scaling_chain, steps, waiting_heading,
};

/// Where the component is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// The Why tab of the detail drawer.
    Detail,
    /// The pane of the Issues screen ([`super::issues`]): the "Why?" of the issue
    /// highlighted, from the issue list (the chain the core computed from its cached
    /// state, the full "Why?" of an Application or a Certificate once `w` asked for its
    /// detail, else one node).
    Issue,
}

/// What the chain of the core shows for this render.
#[derive(Debug, Clone, Copy)]
pub enum PanelState<'a> {
    /// Nothing selected.
    Empty,
    /// The chain was asked for and has not arrived.
    Computing,
    /// The chain of the selected object.
    Document(&'a ChainDocument),
}

/// What the chain of the core shows: the received chain only when it is the one asked
/// for (a late answer for another object is never drawn).
pub fn panel_state(view: &View) -> PanelState<'_> {
    let Some(start) = &view.ui.chain.start else {
        return PanelState::Empty;
    };
    match view.data.chain.as_deref() {
        Some(document) if &document.start == start => PanelState::Document(document),
        _ => PanelState::Computing,
    }
}

/// Which adapter the "Why?" of the surface reads.
enum Source {
    /// The chain of the core.
    Document,
    /// An Argo CD Application, from its detail.
    Argo(ObjectKey),
    /// A cert-manager Certificate, from its detail.
    Cert(ObjectKey),
    /// A Service, an Ingress or an HTTPRoute, from the way of a request the host followed.
    Reach(ObjectKey),
    /// An object that is being deleted, whatever its kind, from what the host read of it.
    Deletion(ObjectKey),
    /// An autoscaler, an object of KEDA or a workload, from the road of a scale-up the host
    /// followed; a Pod that waits for room, from its end.
    Scaling(ObjectKey),
    /// The issue highlighted on the Issues screen.
    Issue,
}

/// The adapter of an object read from its detail, by kind; `None` for any other.
fn summary_source(key: ObjectKey) -> Option<Source> {
    match key.kind {
        Kind::Resource(id) if id == argo::applications() => Some(Source::Argo(key)),
        Kind::Resource(id) if id == cert_manager::certificates() => Some(Source::Cert(key)),
        kind if kd_api::reach::has_reach(kind) => Some(Source::Reach(key)),
        kind if kd_api::scaling::has_scaling(kind) => Some(Source::Scaling(key)),
        _ => None,
    }
}

/// Whether the "Why?" of `key` comes with its detail (an Application, a Certificate, a
/// Service, an Ingress, an HTTPRoute, an autoscaler, an object of KEDA): the Why tab of its
/// detail draws it, with nothing asked for.
pub fn has_summary_why(key: &ObjectKey) -> bool {
    summary_source(key.clone()).is_some()
}

/// The surface of this render and its adapter: the Why tab when a drawer is open, the
/// issue pane on the Issues screen. `None`: no "Why?" here (a generic kind has none:
/// its relations are in "Related"). An object that is being deleted has one "Why?": what
/// keeps it. A workload has one once its scale-up is followed, and so has a Pod that waits for
/// room on a Node.
fn source(view: &View) -> Option<(Surface, Source)> {
    if let Some(detail) = &view.ui.detail {
        if super::detail::leaving(view) {
            return Some((Surface::Detail, Source::Deletion(detail.key.clone())));
        }
        if super::detail::scales(view) || super::detail::waits(view) {
            return Some((Surface::Detail, Source::Scaling(detail.key.clone())));
        }
        return match detail.key.kind {
            Kind::Resource(_) => summary_source(detail.key.clone()).map(|s| (Surface::Detail, s)),
            _ => Some((Surface::Detail, Source::Document)),
        };
    }
    (view.ui.screen == Screen::Issues).then_some((Surface::Issue, Source::Issue))
}

/// The summary lines of `key`, once its detail is there.
fn summary_of<'a>(
    view: &'a View,
    key: &ObjectKey,
) -> Option<&'a kd_api::resources::ResourceSummary> {
    view.data
        .detail
        .as_deref()
        .filter(|detail| detail.key == *key)
        .and_then(|detail| match &detail.summary {
            DetailSummary::Resource(summary) => Some(summary),
            _ => None,
        })
}

/// The text of a cell of the row of `key` in the generic table.
fn row_text<'a>(kind_view: &'a KindView, key: &ObjectKey, column: &str) -> Option<&'a str> {
    let at = kind_view
        .columns
        .iter()
        .position(|candidate| candidate.name.eq_ignore_ascii_case(column))?;
    let row = kind_view.table.rows.iter().find(|row| row.key == *key)?;
    match row.cells.get(at) {
        Some(CellValue::Text(text)) if !text.is_empty() => Some(text.as_str()),
        _ => None,
    }
}

/// The model of the "Why?" of this render, and its surface. `None` where there is none.
pub fn model(view: &View) -> Option<(Surface, WhyState)> {
    let (surface, source) = source(view)?;
    let catalog = view.catalog();
    let now = view.frame.now;
    let context = view.frame.context_name();
    let state = match source {
        Source::Document => match panel_state(view) {
            PanelState::Empty => WhyState::Empty(catalog.text(keys::CHAIN_EMPTY)),
            PanelState::Computing => match &view.ui.chain.start {
                Some(start) => WhyState::Waiting {
                    heading: waiting_heading(catalog, start),
                    line: catalog.text(keys::CHAIN_COMPUTING),
                },
                None => WhyState::Empty(catalog.text(keys::CHAIN_COMPUTING)),
            },
            PanelState::Document(document) => WhyState::Shown(Box::new(document_chain(
                catalog,
                document,
                DocumentView {
                    expanded: &view.ui.chain.expanded_groups,
                    others_open: view.ui.chain.other_leads_open,
                },
                context,
                now,
            ))),
        },
        Source::Argo(key) => {
            let kind_view = &view.frame.kind_view;
            let summary = summary_of(view, &key);
            argo_chain(
                catalog,
                ArgoInput {
                    key: &key,
                    fields: summary.map(|summary| summary.fields.as_slice()),
                    depth: summary.and_then(|summary| summary.application.as_deref()),
                    row_sync: row_text(kind_view, &key, argo_columns::SYNC),
                    row_health: row_text(kind_view, &key, argo_columns::HEALTH),
                },
                view.ui.why.expanded_for(&key),
                context,
                now,
            )
        }
        Source::Issue => issue_model(view)?,
        Source::Deletion(key) => deletion_chain(
            catalog,
            DeletionInput {
                key: &key,
                state: crate::deletion::state_of(&view.data.deletion, &key),
            },
            view.ui.why.expanded_for(&key),
            view.ui.why.leads_for(&key),
            context,
            now,
        ),
        Source::Scaling(key) => scaling_chain(
            catalog,
            ScalingInput {
                key: &key,
                state: crate::scaling::state_of(&view.data.scaling, &key),
            },
            view.ui.why.expanded_for(&key),
            view.ui.why.leads_for(&key),
            context,
            now,
        ),
        Source::Reach(key) => {
            let detail = view.data.detail.as_deref();
            let events = detail
                .filter(|detail| detail.key == key)
                .map_or(&[][..], |detail| detail.events.as_slice());
            reach_chain(
                catalog,
                ReachInput {
                    key: &key,
                    state: crate::reach::state_of(&view.data.reach, &key),
                    events,
                },
                view.ui.why.expanded_for(&key),
                view.ui.why.leads_for(&key),
                context,
                now,
            )
        }
        Source::Cert(key) => {
            let kind_view = &view.frame.kind_view;
            let columns = crate::cert_manager::Columns::of(kind_view);
            let row = kind_view.table.rows.iter().find(|row| row.key == key);
            let summary = summary_of(view, &key);
            cert_chain(
                catalog,
                CertInput {
                    key: &key,
                    fields: summary.map(|summary| summary.fields.as_slice()),
                    issuance: summary.and_then(|summary| summary.issuance.as_deref()),
                    row_ready: row
                        .map(|row| columns.ready(row))
                        .filter(|ready| !ready.is_empty()),
                    expires: row.and_then(|row| columns.expires(row)),
                    renews: row.and_then(|row| columns.renews(row)),
                },
                view.ui.why.expanded_for(&key),
                context,
                now,
            )
        }
    };
    // The Why tab of a detail never offers to open the object it is the detail of.
    let state = match state {
        WhyState::Shown(mut chain) if surface == Surface::Detail => {
            let own = view.ui.detail.as_ref().map(|detail| &detail.key);
            if chain.open.as_ref().map(|open| &open.target) == own {
                chain.open = None;
            }
            WhyState::Shown(chain)
        }
        other => other,
    };
    Some((surface, state))
}

/// The chain shown, when there is one.
fn shown_chain(view: &View) -> Option<(Surface, Box<WhyChain>)> {
    match model(view)? {
        (surface, WhyState::Shown(chain)) => Some((surface, chain)),
        _ => None,
    }
}

/// What the keys read of the chain shown: nothing without one.
#[derive(Debug, Default)]
pub struct Keyboard {
    /// What j/k move through, top to bottom.
    pub focus: Vec<ChainFocus>,
    /// What Enter opens on each node ([`node_objects`]).
    pub objects: Vec<(ChainFocus, ObjectKey)>,
    /// A chain is shown (`y` copies it, a quiet one too).
    pub shown: bool,
    /// The stops of each step of a chain that stands from left to right (← and →).
    pub steps: Vec<Vec<ChainFocus>>,
}

/// What the keys read of the chain of this render.
pub fn keyboard(view: &View) -> Keyboard {
    let Some((surface, chain)) = shown_chain(view) else {
        return Keyboard::default();
    };
    Keyboard {
        focus: focus_order(&chain),
        objects: node_objects(&chain),
        shown: true,
        steps: across(view, surface, &chain)
            .unwrap_or_default()
            .iter()
            .map(WhyStep::stops)
            .collect(),
    }
}

/// The steps of a chain that stands from left to right: in a detail as wide as two
/// columns, up to [`STEPS_ACROSS`] of them. `None`: the vertical rail.
fn across<'a>(view: &View, surface: Surface, chain: &'a WhyChain) -> Option<Vec<WhyStep<'a>>> {
    if surface != Surface::Detail || !super::detail::two_columns(view) {
        return None;
    }
    few_steps(chain)
}

/// The steps of a chain that has some, and no more than [`STEPS_ACROSS`].
fn few_steps(chain: &WhyChain) -> Option<Vec<WhyStep<'_>>> {
    let steps = steps(&chain.lines);
    (1..=STEPS_ACROSS).contains(&steps.len()).then_some(steps)
}

/// The space between two steps that stand side by side, in pixels.
const STEP_GAP: f64 = 24.0;

/// The widest step of a chain of one or two.
const STEP_WIDTH_MAX: f64 = 480.0;

/// The shares of four steps: the cause is the widest, it has the raw message.
const FOUR_STEPS: [f64; STEPS_ACROSS] = [1.34, 1.0, 0.94, 1.14];

/// The width of step `index` of `count` on a page `width` wide (`.trace.across`, app.css).
fn step_width(width: f64, count: usize, index: usize) -> f64 {
    let gaps = STEP_GAP * count.saturating_sub(1) as f64;
    let room = (width - gaps).max(0.0);
    match FOUR_STEPS.get(index) {
        Some(share) if count == STEPS_ACROSS => room * share / FOUR_STEPS.iter().sum::<f64>(),
        _ if count <= 2 => (room / count.max(1) as f64).min(STEP_WIDTH_MAX),
        _ => room / count as f64,
    }
}

/// The keyboard cursor of the chain of this render.
fn cursor(view: &View) -> Option<ChainFocus> {
    if issue_document(&view.ui) {
        return view.ui.issues.cursor;
    }
    let comes_with_it = super::detail::leaving(view) || super::detail::waits(view);
    let own = view.ui.detail.as_ref().filter(|_| comes_with_it);
    match own
        .map(|detail| detail.key.clone())
        .or_else(|| summary_target(&view.ui))
    {
        Some(key) => view.ui.why.cursor_for(&key),
        None => view.ui.chain.cursor,
    }
}

/// Whether the Why tab of an Application, a Certificate, a Service, an Ingress, an HTTPRoute,
/// an autoscaler or an object of KEDA gets its red dot: its "Why?" has a cause (a proven one
/// for all but the first two, and for a scale-up a broken one). `None` for any other object.
pub fn summary_has_cause(view: &View) -> Option<bool> {
    let detail = view.ui.detail.as_ref()?;
    match summary_source(detail.key.clone())? {
        Source::Reach(key) => return Some(crate::reach::fails(&view.data.reach, &key)),
        Source::Scaling(key) => return Some(crate::scaling::fails(&view.data.scaling, &key)),
        _ => {}
    }
    Some(
        shown_chain(view)
            .is_some_and(|(_, chain)| chain.header.gravity.is_some() && chain.cause().is_some()),
    )
}

/// The component in the Why tab of the detail.
pub fn tab(view: &View) -> Element {
    rsx! {
        div { class: "chain inline", {body(view)} }
    }
}

/// The component: its state line, or the chain.
fn body(view: &View) -> Element {
    match model(view) {
        None => rsx! {},
        Some((_, WhyState::Empty(text))) => state_line(&text),
        Some((_, WhyState::Waiting { heading, line })) => rsx! {
            div { class: "why-scroll",
                h2 { class: "why-title", {headline(&heading)} }
                {state_line(&line)}
            }
        },
        Some((surface, WhyState::Shown(chain))) => {
            // What each finalizer waits for, under what keeps the object; else the road of a
            // scale-up, or the room a Pod waits for.
            let tail = (surface == Surface::Detail).then(|| {
                if super::detail::leaving(view) {
                    super::why_deletion::sections(view)
                } else {
                    super::why_scaling::sections(view)
                }
            });
            shown_with(view, surface, &chain, header(view, &chain), rsx! { {tail} })
        }
    }
}

/// A state line ("Computing the chain…").
fn state_line(text: &str) -> Element {
    rsx! {
        div { class: "chain-state", role: "status", "{text}" }
    }
}

/// A sentence with its names in mono.
fn headline(segments: &[TextSegment]) -> Element {
    let parts: Vec<Element> = segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let text = segment.text.clone();
            if segment.mono {
                rsx! {
                    code { key: "{index}", "{text}" }
                }
            } else {
                rsx! {
                    span { key: "{index}", "{text}" }
                }
            }
        })
        .collect();
    rsx! {
        {parts.into_iter()}
    }
}

/// A chain under `head` (its header, or the header of an issue), `tail` after the
/// trace (the "Check the permission" box of an issue), then the actions.
fn shown_with(
    view: &View,
    surface: Surface,
    chain: &WhyChain,
    head: Element,
    tail: Element,
) -> Element {
    let catalog = view.catalog();
    let order = focus_order(chain);
    let focused = focused_item(cursor(view), &order);
    // The cursor the user moved (j/k, a click): only its node shows its raw message
    // while the pane has the focus. The default cursor (the start) shows nothing on
    // its own, so that no tooltip covers the lines above it when the pane is focused.
    let moved = cursor(view).filter(|focus| order.contains(focus));
    let reveal = chain.reveal_key;
    let trace_class = if chain.deleted {
        "trace deleted"
    } else {
        "trace"
    };
    let why = catalog.detail_tab(DetailTab::Why);
    let live = chain.live.clone();
    let mut scroll_handle = view.handles.chain_scroll;
    let draw = |line: &WhyLine, place: Line| -> Element {
        match line {
            WhyLine::Node(node) => {
                let cursor = Cursor {
                    focused,
                    moved: moved == Some(ChainFocus::Node(node.id)),
                };
                node_element(view, chain, node, place, cursor)
            }
            WhyLine::Edge(edge) => edge_element(edge, place),
            WhyLine::Group(group) => group_element(view, group, place, focused),
        }
    };
    let rail_text = match surface {
        Surface::Detail => RAIL_WIDTH - RAIL_CHROME,
        Surface::Issue => RAW_TEXT_WIDTH,
    };
    let rail = |lines: &[WhyLine], offset: usize, numbers: &[(u32, usize)]| -> Vec<Element> {
        lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let node = match line {
                    WhyLine::Node(node) => Some(node.id),
                    _ => None,
                };
                let place = Line {
                    reveal,
                    index: offset + index,
                    first: index == 0,
                    across: false,
                    text_width: rail_text,
                    number: numbers
                        .iter()
                        .find(|(id, _)| Some(*id) == node)
                        .map(|(_, number)| *number),
                };
                draw(line, place)
            })
            .collect()
    };
    let steps = across(view, surface, chain);
    let lines: Vec<Element> = match &steps {
        Some(steps) => {
            let page = super::detail::page_width(view) - PAGE_CHROME;
            let mut drawn = 0;
            steps
                .iter()
                .enumerate()
                .map(|(at, step)| {
                    let text_width = step_width(page, steps.len(), at) - RAW_BOX_CHROME;
                    let place = |index: usize, first: bool| Line {
                        reveal,
                        index,
                        first,
                        across: true,
                        text_width,
                        number: None,
                    };
                    let lines: Vec<Element> = step
                        .lines
                        .iter()
                        .enumerate()
                        .map(|(index, line)| draw(line, place(drawn + index, true)))
                        .collect();
                    drawn += step.lines.len();
                    let edge = step.out.map(|edge| {
                        let edge = edge_element(edge, place(drawn, false));
                        drawn += 1;
                        edge
                    });
                    step_element(
                        step,
                        reveal,
                        (steps.len() > 1).then_some(at + 1),
                        lines,
                        edge,
                    )
                })
                .collect()
        }
        None => rail(&chain.lines, 0, &rail_numbers(chain)),
    };
    let trace_class = match &steps {
        Some(steps) => format!("{trace_class} across s{}", steps.len()),
        None => trace_class.to_string(),
    };
    let scroll_class = if steps.is_some() {
        "why-scroll wide"
    } else {
        "why-scroll"
    };
    // The aside (the issuance under way of a Certificate that is its own cause): its
    // rule, its line, its trace.
    let aside = chain.aside.as_ref().map(|aside| {
        let title = aside.title.clone();
        let note = aside.note.as_ref().map(|note| note.text.clone());
        let lines = rail(&aside.lines, chain.lines.len(), &[]);
        let class = if chain.deleted {
            "trace deleted"
        } else {
            "trace"
        };
        rsx! {
            div { class: "why-sec aside",
                span { "{title}" }
                i { class: "ln" }
            }
            if let Some(note) = note {
                p { class: "why-note aside-note", "{note}" }
            }
            if !lines.is_empty() {
                ol { class: class, {lines.into_iter()} }
            }
        }
    });
    let has_trace = !chain.lines.is_empty() && chain.quiet.is_none();
    // The "Why" rule, the live indicator and the outcome show whenever the chain is not
    // quiet, even without a node (a start not found has none).
    let has_section =
        chain.quiet.is_none() && (has_trace || chain.outcome.is_some() || live.is_some());
    rsx! {
        div {
            class: scroll_class,
            onmounted: move |event| scroll_handle.set(Some(event.data())),
            {head}
            if let Some(quiet) = &chain.quiet {
                p { class: "why-quiet", role: "status",
                    {icons::check_circle(15)}
                    span { "{quiet}" }
                }
            }
            if has_section {
                div { class: "why-sec",
                    span { "{why}" }
                    i { class: "ln" }
                    if let Some(live) = live {
                        span { class: if live.on { "live on" } else { "live" },
                            i {}
                            "{live.text}"
                        }
                    }
                }
                if let Some(updated) = &chain.updated {
                    p { class: "updated", role: "status", "{updated}" }
                }
                if let Some(outcome) = &chain.outcome {
                    p { class: if chain.deleted { "outcome deleted" } else { "outcome" }, "{outcome}" }
                }
                if has_trace {
                    ol { class: "{trace_class}", {lines.into_iter()} }
                }
            }
            {aside}
            if let Some(others) = &chain.others {
                {other_leads(view, others, focused)}
            }
            for (index , note) in chain.notes.iter().enumerate() {
                p { key: "{index}", class: "why-note",
                    "{note.text}"
                    if let Some(service) = &note.service {
                        {super::talk::why_link(view, service)}
                    }
                }
            }
            if let Some(facts) = &chain.facts {
                div { class: "why-sec facts",
                    span { "{facts.title}" }
                    i { class: "ln" }
                }
                dl { class: "why-kv",
                    // Two rows may have the same label: a path that goes to two Services.
                    for (index , (label , value , mono)) in facts.rows.iter().enumerate() {
                        div { key: "{index}", class: "why-kv-row",
                            dt { "{label}" }
                            dd { class: if *mono { "mono" } else { "" }, "{value}" }
                        }
                    }
                }
            }
            {tail}
        }
        {actions(view, surface, chain)}
    }
}

/// The header: eyebrow, headline, root cause, affected.
fn header(view: &View, chain: &WhyChain) -> Element {
    let catalog = view.catalog();
    let head = &chain.header;
    let eyebrow = head.gravity.map(|gravity| {
        let mut text = gravity_text(catalog, gravity);
        if let Some(since) = &head.since {
            text.push_str(" · ");
            text.push_str(since);
        }
        (gravity, text)
    });
    let root = if head.probable {
        catalog.text(why_keys::PROBABLE_CAUSE)
    } else {
        catalog.text(keys::CHAIN_ROOT_CAUSE)
    };
    let affected = catalog.text(why_keys::AFFECTED);
    let kv = head.cause.is_some() || head.affected.is_some() || !head.rows.is_empty();
    rsx! {
        div { class: "why-head",
            if let Some((gravity, text)) = eyebrow {
                div { class: "why-eyebrow",
                    if gravity == Gravity::Critical {
                        span { class: "sev crit", "aria-hidden": "true" }
                    } else {
                        span { class: "sev warn", "aria-hidden": "true" }
                    }
                    span { "{text}" }
                }
            }
            if chain.quiet.is_none() {
                h2 { class: "why-title", {headline(&head.headline)} }
            }
            if kv {
                dl { class: "why-kv",
                    if let Some(cause) = &head.cause {
                        div { class: "why-kv-row",
                            dt { "{root}" }
                            dd { class: "mono", "{cause}" }
                        }
                    }
                    if let Some(count) = &head.affected {
                        div { class: "why-kv-row",
                            dt { "{affected}" }
                            dd { "{count}" }
                        }
                    }
                    for (index , (label , value)) in head.rows.iter().enumerate() {
                        div { key: "{index}", class: "why-kv-row",
                            dt { "{label}" }
                            dd { "{value}" }
                        }
                    }
                }
            }
        }
    }
}

/// Where a line of the trace sits: the conclusion it belongs to and its position.
///
/// Every line's Dioxus key starts with `reveal` ([`WhyChain::reveal_key`]): Dioxus only
/// diffs the keys of the items of a list, so this is what remounts every line, and
/// replays the reveal, when the conclusion changes. The position is never part of a
/// key: unfolding a group shifts the lines below it without replaying their reveal.
#[derive(Debug, Clone, Copy)]
struct Line {
    /// The conclusion key.
    reveal: u64,
    /// The position, top to bottom (the reveal delay).
    index: usize,
    /// The top line (its tooltip opens below).
    first: bool,
    /// In a step that stands beside the others: an arrow points left or right.
    across: bool,
    /// The width of the text of a raw box, in pixels.
    text_width: f64,
    /// The number of its step, on the rail: the first node of each step has it.
    number: Option<usize>,
}

/// What a detail keeps beside its steps: the paddings of its body (`.detail-body`).
const PAGE_CHROME: f64 = 52.0;

/// The paddings of a raw box.
const RAW_BOX_CHROME: f64 = 20.0;

/// The width of the rail in a detail (`.chain.inline .trace`, app.css).
const RAIL_WIDTH: f64 = 640.0;

/// What a node of the rail keeps beside the text of its raw box.
const RAIL_CHROME: f64 = 30.0 + RAW_BOX_CHROME;

/// The number of each step on the rail, by the id of its first node. None for one step:
/// a number says a place in a row.
fn rail_numbers(chain: &WhyChain) -> Vec<(u32, usize)> {
    let steps = steps(&chain.lines);
    if steps.len() < 2 {
        return Vec::new();
    }
    steps
        .iter()
        .enumerate()
        .filter_map(|(at, step)| step.first_node().map(|node| (node.id, at + 1)))
        .collect()
}

/// The tone and the place of a node, as classes: they colour its disc.
fn node_tone(node: &WhyNode) -> String {
    let place = match node.place {
        Place::Cause => "cause",
        Place::Link => "link",
        Place::Start => "start",
    };
    let absent = if node.absent { " absent" } else { "" };
    format!("{} {place}{absent}", tone_class(node.tone))
}

/// One step of a chain that stands from left to right: its disc, the hairline to the next
/// one with the name of the edge on it, then its nodes.
fn step_element(
    step: &WhyStep<'_>,
    reveal: u64,
    number: Option<usize>,
    lines: Vec<Element>,
    edge: Option<Element>,
) -> Element {
    let key = match step.lines.first() {
        Some(WhyLine::Node(node)) => format!("n{}", node.id),
        Some(WhyLine::Group(group)) => format!("g{}", group.id),
        Some(WhyLine::Edge(edge)) => edge.key.clone(),
        None => String::new(),
    };
    let class = if step.lines.len() > 1 {
        "step many"
    } else {
        "step"
    };
    let tone = step.first_node().map(node_tone).unwrap_or_default();
    let number = number.map(|number| number.to_string()).unwrap_or_default();
    rsx! {
        li { key: "{reveal}-s-{key}", class: class,
            span { class: "num {tone}", "aria-hidden": "true", "{number}" }
            ol { class: "lines",
                {lines.into_iter()}
                {edge}
            }
        }
    }
}

/// Where the keyboard cursor of a render is: the item it is on (the default start when
/// the user did not move it), and whether the user moved it to this node.
#[derive(Debug, Clone, Copy)]
struct Cursor {
    /// The item with the cursor ([`focused_item`]).
    focused: Option<ChainFocus>,
    /// The user moved the cursor to this node: its raw message shows while the pane has
    /// the focus (rule R1).
    moved: bool,
}

/// The class of a part of a state: red or amber text when it fails, `--text-2` when it
/// is fine or unknown.
fn state_class(tone: kd_catalog::Tone) -> &'static str {
    match tone {
        kd_catalog::Tone::Critical => "crit",
        kd_catalog::Tone::Warning => "warn",
        _ => "ok",
    }
}

/// The CSS delay of the reveal of line `index` (zero under reduce motion).
fn reveal_delay(index: usize) -> String {
    format!("calc(var(--dur-chain-stagger) * {index})")
}

/// The icon of a node: its own, else the one its kind has in the sidebar.
fn node_icon(view: &View, node: &WhyNode) -> Element {
    match node.icon {
        NodeIcon::Pod => icons::pod(13),
        NodeIcon::ExternalSecret => icons::sync_object(13),
        NodeIcon::Secret => icons::key(13),
        NodeIcon::Store => icons::database(13),
        NodeIcon::ConfigMap => icons::config(13),
        NodeIcon::Application => icons::argo(13),
        NodeIcon::Sync => icons::sync(13),
        NodeIcon::Condition => icons::alert_triangle(13),
        NodeIcon::Certificate => icons::certificate(13),
        NodeIcon::Acme => icons::file_text(13),
        NodeIcon::Finalizer => icons::lock(13),
        NodeIcon::Scaler => icons::scale(13),
        NodeIcon::Other => kind_icon(view, node).draw(13),
    }
}

/// The icon of the kind of `node` in the sidebar, by its object, else by the name of its kind;
/// the one of a custom resource for a kind the app does not know.
fn kind_icon(view: &View, node: &WhyNode) -> FrameIcon {
    let kinds = &view.frame.kinds;
    let known = node.object.as_ref().map(|object| object.kind);
    let named = || {
        let mut named = kinds.kinds.iter();
        named
            .find(|kind| kind.name == node.kind)
            .map(|kind| kind.kind)
    };
    known
        .or_else(named)
        .map_or(FrameIcon::Custom, |kind| FrameIcon::of_object(kind, kinds))
}

/// Moves the keyboard cursor of the chain to `focus` (a click), and the focus to the
/// issue pane when it is the surface.
fn focus_item(ui: &mut crate::state::UiState, focus: ChainFocus) -> Vec<Effect> {
    set_chain_cursor(ui, focus);
    if ui.detail.is_none() && ui.focus != Region::Chain {
        focus_region(ui, Region::Chain)
    } else {
        Vec::new()
    }
}

/// A node: the point on the rail; its kind, tags and state; `ns/name`; the sentence;
/// the raw box on the cause (rule R1), the tooltip of its raw message elsewhere; the
/// freshness badge of a node that is not live.
fn node_element(
    view: &View,
    chain: &WhyChain,
    node: &WhyNode,
    line: Line,
    cursor: Cursor,
) -> Element {
    let id = node.id;
    let is_focused = cursor.focused == Some(ChainFocus::Node(id));
    let mut class = format!("node reveal {}", node_tone(node));
    if is_focused {
        class.push_str(" sel");
    }
    if node.member {
        class.push_str(" member");
    }
    let boxed = node.place == Place::Cause && node.raw.is_some();
    if node.raw.is_some() && !boxed {
        class.push_str(" has-raw");
        if cursor.moved {
            class.push_str(" moved");
        }
    }
    let raw = node
        .raw
        .as_ref()
        .filter(|_| boxed)
        .map(|raw| raw_box(&raw.head, &raw.message, node, line));
    let tip = node.raw.as_ref().filter(|_| !boxed).map(|raw| {
        let head = raw.head.clone();
        let message = raw.message.clone();
        let tip_class = if line.first {
            "tip node-tip below"
        } else {
            "tip node-tip"
        };
        rsx! {
            div { class: tip_class, role: "tooltip",
                b { "{head}" }
                span { "{message}" }
            }
        }
    });
    let delay = reveal_delay(line.index);
    let reveal = line.reveal;
    let number = line.number.map(|number| number.to_string());
    let disc = if number.is_some() { "pt num" } else { "pt" };
    let kind = node.kind.clone();
    let name = node.name.clone();
    let sentence = node.sentence.clone();
    // Each part of the state in its own tone: a fine part in --text-2, never red.
    let state_parts: Vec<(usize, &'static str, String)> = node
        .state_parts
        .iter()
        .enumerate()
        .map(|(index, part)| (index, state_class(part.tone), part.text.clone()))
        .collect();
    let tags: Vec<(&'static str, String)> = node
        .tags
        .iter()
        .map(|tag| (tag.class, tag.text.clone()))
        .collect();
    let badge = node.badge.clone();
    let handles = view.handles;
    let click_view = view.clone();
    let open_view = view.clone();
    let object = double_click_object(chain, id);
    rsx! {
        li {
            key: "{reveal}-n{id}",
            class: "{class}",
            animation_delay: "{delay}",
            "aria-current": if is_focused { "true" } else { "false" },
            onmounted: move |event| {
                remember_chain_item(handles, ChainFocus::Node(id), event.data());
            },
            onclick: move |_| {
                click_view.update(move |ui| chain_click(ui, |ui| focus_item(ui, ChainFocus::Node(id))))
            },
            // A double click on a node of a chain of the core is "Open", as Enter: its
            // detail (while the drawer's click guard runs, the drawer opens the row's
            // detail instead). On an adapter it does nothing.
            ondoubleclick: move |_| {
                let Some(key) = object.clone() else {
                    return;
                };
                open_view
                    .update(move |ui| {
                        chain_click(
                            ui,
                            |ui| {
                                let table = ui.active_table();
                                crate::keys::open_detail(ui, table, key, DetailTab::Overview)
                            },
                        )
                    })
            },
            span {
                class: disc, "aria-hidden": "true", {number} }
            div { class: "body",
                div { class: "k",
                    {node_icon(view, node)}
                    span { class: "kn", "{kind}" }
                    for (tag_class , text) in tags {
                        span { key: "{text}", class: "tag {tag_class}", "{text}" }
                    }
                    if !state_parts.is_empty() {
                        // One element per part; the " · " between two parts is drawn
                        // by the style sheet.
                        span { class: "nst",
                            for (index , class , text) in state_parts {
                                span { key: "{index}", class: "{class}", "{text}" }
                            }
                        }
                    }
                }
                div { class: "nm2", "{name}" }
                if !sentence.is_empty() {
                    div { class: "rs", "{sentence}" }
                }
                {raw}
                {tip}
                if let Some(badge) = badge {
                    div { class: "badges",
                        span { class: "badge",
                            i {}
                            "{badge}"
                        }
                    }
                }
            }
        }
    }
}

/// The raw message box of the cause (rule R1): the head line, then the message, wrapped
/// inside long tokens and clamped to 6 lines in all; a clamped box carries the full
/// message in a hover tooltip.
fn raw_box(head: &str, message: &str, node: &WhyNode, line: Line) -> Element {
    let indent = if node.member && !line.across {
        MEMBER_INDENT
    } else {
        0.0
    };
    let clamped = raw_box_is_clamped(message, line.text_width - indent);
    let tip_class = if line.first {
        "tip raw-tip below"
    } else {
        "tip raw-tip"
    };
    let mut class = String::from("raw");
    // A limit, or somebody's choice, is no error: neither are its words.
    let is_held = node.tags.iter().any(|tag| tag.class == HELD_CAUSE);
    if is_held
        || matches!(
            node.tone,
            kd_catalog::Tone::Good | kd_catalog::Tone::Neutral
        )
    {
        class.push_str(" neutral");
    }
    if clamped {
        class.push_str(" clamped");
    }
    let head = head.to_string();
    let message = message.to_string();
    rsx! {
        div { class: "{class}",
            span { class: "cond", "{head}" }
            span { class: "msg", "{message}" }
            if clamped {
                div { class: tip_class, role: "tooltip",
                    span { "{message}" }
                }
            }
        }
    }
}

/// An edge label, its arrow from the referencing object to the referenced one.
fn edge_element(edge: &WhyEdge, line: Line) -> Element {
    let class = if edge.member {
        "edge reveal member"
    } else {
        "edge reveal"
    };
    let delay = reveal_delay(line.index);
    let reveal = line.reveal;
    let key = edge.key.clone();
    let label = edge.label.clone();
    let arrow = match (line.across, edge.upward) {
        (false, true) => icons::arrow_up(12),
        (false, false) => icons::arrow_down(12),
        (true, true) => icons::arrow_left(12),
        (true, false) => icons::arrow_right(12),
    };
    rsx! {
        li { key: "{reveal}-{key}", class: class, animation_delay: "{delay}",
            {arrow}
            span { class: "el", title: "{label}", "{label}" }
        }
    }
}

/// The header of a group: a click (or Enter with the keyboard focus on it) unfolds or
/// folds it. Folded, it says how many members are not drawn. It is in the j/k order
/// (rule R3).
fn group_element(
    view: &View,
    group: &WhyGroup,
    line: Line,
    focused: Option<ChainFocus>,
) -> Element {
    let id = group.id;
    let is_focused = focused == Some(ChainFocus::Group(id));
    let mut class = String::from(if group.expanded {
        "ghead open"
    } else {
        "ghead"
    });
    if is_focused {
        class.push_str(" sel");
    }
    let delay = reveal_delay(line.index);
    let reveal = line.reveal;
    let summary = group.summary.clone();
    let hidden = group.hidden.clone();
    let expanded = group.expanded;
    let handles = view.handles;
    let click_view = view.clone();
    rsx! {
        li { key: "{reveal}-g{id}", class: "group reveal", animation_delay: "{delay}",
            button {
                class: "{class}",
                r#type: "button",
                "aria-expanded": if expanded { "true" } else { "false" },
                "aria-current": if is_focused { "true" } else { "false" },
                onmounted: move |event| remember_chain_item(handles, ChainFocus::Group(id), event.data()),
                onclick: move |_| {
                    let issue = issue_document(&click_view.ui);
                    let document = if issue {
                        issue_chain(&click_view).cloned()
                    } else {
                        click_view.data.chain.as_deref().cloned()
                    };
                    click_view
                        .update(move |ui| {
                            chain_click(
                                ui,
                                |ui| {
                                    match summary_target(ui) {
                                        Some(key) => ui.why.toggle_group(&key),
                                        None if issue => {
                                            if let Some(document) = &document {
                                                toggle_issue_group(document, ui, id);
                                            }
                                        }
                                        None => {
                                            if let Some(document) = &document {
                                                crate::chain::toggle_group(document, &mut ui.chain, id);
                                            }
                                        }
                                    }
                                    focus_item(ui, ChainFocus::Group(id))
                                },
                            )
                        })
                },
                span { class: "chev-r", {icons::chevron_right(13)} }
                span { class: "gsum", "{summary}" }
                if let Some(hidden) = hidden {
                    span { class: "more", "{hidden}" }
                }
            }
        }
    }
}

/// "Autres pistes (n)", folded by default; open, one compact row per other track
/// (rule R2). The header and the rows are in the j/k order.
fn other_leads(view: &View, others: &OtherLeads, focused: Option<ChainFocus>) -> Element {
    let open = others.open;
    let mut class = String::from(if open { "others open" } else { "others" });
    if focused == Some(ChainFocus::OtherLeads) {
        class.push_str(" sel");
    }
    let label = others.label.clone();
    let summary = others.summary.clone();
    let handles = view.handles;
    let click_view = view.clone();
    let rows: Vec<Element> = others
        .rows
        .iter()
        .map(|row| other_track_row(view, row, focused == Some(ChainFocus::OtherTrack(row.id))))
        .collect();
    rsx! {
        button {
            class: "{class}",
            r#type: "button",
            "aria-expanded": if open { "true" } else { "false" },
            onmounted: move |event| remember_chain_item(handles, ChainFocus::OtherLeads, event.data()),
            onclick: move |_| {
                click_view
                    .update(|ui| {
                        chain_click(
                            ui,
                            |ui| {
                                if issue_document(ui) {
                                    ui.issues.other_leads_open = !ui.issues.other_leads_open;
                                } else {
                                    toggle_other_leads(ui);
                                }
                                focus_item(ui, ChainFocus::OtherLeads)
                            },
                        )
                    })
            },
            span { class: "chev-r", {icons::chevron_right(13)} }
            "{label}"
            if !open {
                span { class: "sum", "{summary}" }
            }
        }
        if open {
            div { class: "other-rows", role: "list", {rows.into_iter()} }
        }
    }
}

/// One compact row of another track (rule R2).
fn other_track_row(view: &View, row: &OtherRow, focused: bool) -> Element {
    let class = if focused {
        "other-row sel"
    } else {
        "other-row"
    };
    let id = row.id;
    let severity = row.severity;
    let sentence = row.sentence.clone();
    let who = row.who.clone();
    let probable = row.probable.clone();
    let handles = view.handles;
    let click_view = view.clone();
    rsx! {
        div {
            key: "t{id}",
            class: class,
            role: "listitem",
            "aria-current": if focused { "true" } else { "false" },
            onmounted: move |event| remember_chain_item(handles, ChainFocus::OtherTrack(id), event.data()),
            onclick: move |_| {
                click_view.update(move |ui| chain_click(ui, |ui| focus_item(ui, ChainFocus::OtherTrack(id))))
            },
            span { class: "sev {severity}", "aria-hidden": "true" }
            div { class: "other-body",
                span { class: "rs", "{sentence}" }
                div { class: "who",
                    if let Some((kind, name)) = who {
                        span { class: "kind", "{kind}" }
                        span { class: "mono", "{name}" }
                    }
                    if let Some(probable) = probable {
                        span { class: "tag prob", "{probable}" }
                    }
                }
            }
        }
    }
}

/// Whether the "⋯" menu of the actions is open, on this surface.
fn menu_open(view: &View, surface: Surface) -> bool {
    match surface {
        Surface::Issue => view.ui.pane.menu,
        Surface::Detail => view
            .ui
            .detail
            .as_ref()
            .is_some_and(|detail| detail.why_menu),
    }
}

/// The Pod "Open a shell" opens: the one `s` opens from the same place. In the issue
/// pane: the focused node when it is a Pod, the start without a node focused
/// ([`crate::keys::chain_exec_target`]). In the Why tab of a drawer: the Pod of the
/// drawer.
fn exec_pod(view: &View, surface: Surface, chain: &WhyChain) -> Option<ObjectKey> {
    match surface {
        Surface::Detail => view
            .ui
            .detail
            .as_ref()
            .map(|detail| detail.key.clone())
            .filter(|key| key.kind == Kind::Pod),
        // The issue pane: as `s` there (a Pod node, else a Pod start; the one node of a
        // bare Pod).
        Surface::Issue => crate::keys::chain_exec_target(
            view.ui.issues.cursor,
            &focus_order(chain),
            &node_objects(chain),
            Some(&chain.start),
        ),
    }
}

/// The actions, one row: "Open <kind> ↵" (primary), "Copy chain y", and "⋯" with "Copy
/// as JSON" (a chain of the core) and "Open a shell s" (a chain with a Pod; protected,
/// disabled with its reason as everywhere). The menu locks the window shortcuts while
/// it is open, Escape closes it first, and it closes when the focus leaves.
fn actions(view: &View, surface: Surface, chain: &WhyChain) -> Element {
    let catalog = view.catalog();
    let open = chain
        .open
        .as_ref()
        .map(|open| (open.label.clone(), open.target.clone()));
    let copy = catalog.text(keys::ACTION_COPY_CHAIN);
    let json = catalog.text(keys::ACTION_COPY_JSON);
    let more = catalog.text(kd_catalog::detail::keys::MORE);
    let copied_text = catalog.text(keys::TOAST_COPIED);
    let copied = match surface {
        Surface::Detail => view.ui.detail.as_ref().is_some_and(|detail| detail.copied),
        Surface::Issue => view.ui.issues.copied.is_some(),
    };
    let pod = exec_pod(view, surface, chain);
    let has_menu = chain.json || pod.is_some();
    let menu = menu_open(view, surface) && has_menu;
    let shell = pod.map(|pod| super::protected::exec_menu_item(view, &pod, why_keys::OPEN_SHELL));
    let sources = clipboard::COPIES_IN_WEBVIEW.then(|| copy_sources(view, chain));
    let open_view = view.clone();
    let copy_view = view.clone();
    let json_view = view.clone();
    let menu_view = view.clone();
    let with_json = chain.json;
    // The cause of an issue about an object that does not go away: what keeps it.
    let issue_tab = (surface == Surface::Issue)
        .then(|| shown_issue(view).map(crate::issues::opened_on))
        .flatten();
    // ↵ says what Enter does on a node; a quiet "Why?" has no node to take the cursor.
    let enter = chain.nodes().next().is_some();
    rsx! {
        div { class: "why-actions",
            if let Some((open_label, target)) = open {
                button {
                    class: "btn primary",
                    r#type: "button",
                    "aria-label": "{open_label}",
                    onclick: move |_| {
                        let target = target.clone();
                        open_view
                            .update(move |ui| {
                                chain_click(
                                    ui,
                                    |ui| {
                                        let table = if surface == Surface::Issue {
                                            crate::issues::table_of(&target)
                                        } else {
                                            ui.active_table()
                                        };
                                        let tab = issue_tab
                                            .unwrap_or_else(|| opened_tab(ui, &target));
                                        crate::keys::open_detail(ui, table, target, tab)
                                    },
                                )
                            })
                    },
                    // A long kind ("MutatingWebhookConfiguration") ends with an ellipsis;
                    // the ↵ keycap stays.
                    span { class: "open-label", "{open_label}" }
                    if enter {
                        span { class: "kbd", "↵" }
                    }
                }
            }
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| {
                    copy_view
                        .update(|ui| chain_click(ui, |_| vec![Effect::CopyChain(CopyFormat::Markdown)]))
                },
                {icons::copy(14)}
                "{copy}"
                span { class: "kbd", "y" }
            }
            if copied {
                span { class: "copied", role: "status", "{copied_text}" }
            }
            if has_menu {
                div { class: "pmore",
                    button {
                        class: "icon-btn",
                        r#type: "button",
                        title: "{more}",
                        "aria-label": "{more}",
                        "aria-haspopup": "menu",
                        "aria-expanded": if menu { "true" } else { "false" },
                        onclick: move |_| {
                            menu_view
                                .update(move |ui| {
                                    ui.row_menu = None;
                                    match surface {
                                        Surface::Issue => ui.pane.menu = !ui.pane.menu,
                                        Surface::Detail => {
                                            if let Some(detail) = ui.detail.as_mut() {
                                                detail.why_menu = !detail.why_menu;
                                                detail.menu = false;
                                            }
                                        }
                                    }
                                    Vec::new()
                                })
                        },
                        {icons::more(16)}
                    }
                    if menu {
                        div { class: "pmenu on-slab", role: "menu",
                            if with_json {
                                button {
                                    class: "pmenu-item",
                                    r#type: "button",
                                    role: "menuitem",
                                    onclick: move |_| {
                                        json_view
                                            .update(|ui| {
                                                ui.pane.menu = false;
                                                if let Some(detail) = ui.detail.as_mut() {
                                                    detail.why_menu = false;
                                                    detail.mode_menu = false;
                                                }
                                                chain_click(ui, |_| vec![Effect::CopyChain(CopyFormat::Json)])
                                            })
                                    },
                                    {icons::copy(14)}
                                    "{json}"
                                }
                            }
                            {shell}
                        }
                    }
                }
            }
        }
        {sources}
    }
}

/// The off-screen elements the webview copies from, one per form, with their fixed
/// ids ([`CopyFormat::element_id`]): visually hidden but laid out and selectable. Their
/// text is set as text nodes, never parsed as HTML nor put into a script. The JSON is
/// there for a chain of the core only.
pub(crate) fn copy_sources(view: &View, chain: &WhyChain) -> Element {
    let mut texts = vec![(CopyFormat::Markdown.element_id(), chain.markdown())];
    if chain.json
        && let Some(document) =
            shown_document(view).filter(|document| document.start == chain.start)
    {
        texts.push((
            CopyFormat::Json.element_id(),
            kd_catalog::chain_json(document),
        ));
    }
    rsx! {
        for (id , text) in texts {
            pre {
                key: "{id}",
                id: id,
                class: "copy-source selectable",
                "aria-hidden": "true",
                "{text}"
            }
        }
    }
}

/// The copy sources of a chain of the core the app holds (the detail outside its Why
/// tab, where the cause banner and the menu copy it).
pub(crate) fn document_copy_sources(view: &View, document: &ChainDocument) -> Element {
    let chain = document_chain(
        view.catalog(),
        document,
        DocumentView {
            expanded: &Default::default(),
            others_open: false,
        },
        view.frame.context_name(),
        view.frame.now,
    );
    copy_sources(view, &chain)
}

/// Runs "Copy chain" ([`Effect::CopyChain`]) on the "Why?" shown: on macOS the text goes
/// to the general pasteboard from Rust ([`clipboard::copy_text`], plain text: no Secret
/// value in it); elsewhere the webview copies the off-screen element of that form
/// ([`copy_sources`]), and only its fixed id goes into the script. Then "Copied" shows
/// next to the buttons.
pub fn copy_chain(view: &View, format: CopyFormat) {
    let mut fresh = view.clone();
    fresh.ui = view.state.peek().clone();
    let Some((surface, chain)) = shown_chain(&fresh) else {
        return;
    };
    let text = match format {
        CopyFormat::Markdown => Some(chain.markdown()),
        CopyFormat::Json if chain.json => shown_document(&fresh)
            .filter(|document| document.start == chain.start)
            .map(kd_catalog::chain_json),
        CopyFormat::Json => None,
    };
    let Some(text) = text else {
        return;
    };
    let copied = if clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_element_text(format.element_id());
        true
    } else {
        clipboard::copy_text(&text)
    };
    if copied {
        let mut state = view.state;
        state.with_mut(|ui| match surface {
            Surface::Detail => {
                if let Some(detail) = ui.detail.as_mut() {
                    detail.copied = true;
                }
            }
            Surface::Issue => ui.issues.copied = Some(format),
        });
    }
}

/// The chain of the core this render draws: the chain of the issue highlighted on the
/// Issues screen, else the last chain the core sent.
fn shown_document(view: &View) -> Option<&ChainDocument> {
    if view.ui.detail.is_none() && view.ui.screen == Screen::Issues {
        return issue_chain(view);
    }
    view.data.chain.as_deref()
}

/// The issue pane draws a chain of the core or a one-node "Why?" (not the full "Why?"
/// of an Application or a Certificate): its cursor, groups and "Other leads" are those
/// of the Issues screen.
fn issue_document(ui: &crate::state::UiState) -> bool {
    ui.detail.is_none() && ui.screen == Screen::Issues && ui.issues.why.is_none()
}

/// The issue highlighted on the Issues screen.
fn shown_issue(view: &View) -> Option<&kd_api::issues::Issue> {
    crate::issues::shown(view.data.shown_issues(), &view.ui.issues)
}

/// The chain of the core of the issue highlighted.
fn issue_chain(view: &View) -> Option<&ChainDocument> {
    shown_issue(view)?.chain.as_deref()
}

/// Folds or unfolds a sibling group of the chain of the issue pane.
fn toggle_issue_group(document: &ChainDocument, ui: &mut crate::state::UiState, group: u32) {
    let mut chain = crate::state::ChainUi {
        expanded_groups: std::mem::take(&mut ui.issues.expanded_groups),
        other_leads_open: ui.issues.other_leads_open,
        cursor: ui.issues.cursor,
        ..crate::state::ChainUi::default()
    };
    crate::chain::toggle_group(document, &mut chain, group);
    ui.issues.expanded_groups = chain.expanded_groups;
    ui.issues.cursor = chain.cursor;
}

/// What the issue pane shows under the one-node "Why?" of an Application or a
/// Certificate: "See the full why `w`", or the line of its detail being read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FullWhy {
    /// Nothing (another cause, or the full "Why?" is drawn).
    None,
    /// "See the full why `w`": its detail was not asked for.
    Offer,
    /// Its detail was asked for and is not there yet ("Reading the Application…").
    Reading(String),
}

/// The full "Why?" row of the issue pane ([`FullWhy`]).
pub fn issue_full_why(view: &View) -> FullWhy {
    let Some(issue) = shown_issue(view) else {
        return FullWhy::None;
    };
    let key = &issue.cause.key;
    // What keeps an object from going is read in its own detail.
    if crate::issues::opened_on(issue) == DetailTab::Why {
        return match view.ui.issues.tab {
            crate::issues::IssueTab::Resolved => FullWhy::None,
            _ => FullWhy::Offer,
        };
    }
    if issue.chain.is_some() || !crate::issues::has_full_why(key) {
        return FullWhy::None;
    }
    if view.ui.issues.why.as_ref() != Some(key) {
        return FullWhy::Offer;
    }
    if summary_of(view, key).is_some() {
        return FullWhy::None;
    }
    match full_why(view, issue) {
        WhyState::Waiting { line, .. } => FullWhy::Reading(line),
        _ => FullWhy::None,
    }
}

/// The full "Why?" of the cause of `issue` (an Application, a Certificate), from its
/// detail and what the issue knows of its row.
fn full_why(view: &View, issue: &kd_api::issues::Issue) -> WhyState {
    let catalog = view.catalog();
    let now = view.frame.now;
    let context = view.frame.context_name();
    let key = issue.cause.key.clone();
    let summary = summary_of(view, &key);
    let fields = summary.map(|summary| summary.fields.as_slice());
    if matches!(key.kind, Kind::Resource(id) if id == argo::applications()) {
        return argo_chain(
            catalog,
            ArgoInput {
                key: &key,
                fields,
                depth: summary.and_then(|summary| summary.application.as_deref()),
                row_sync: issue.facts.sync.as_deref(),
                row_health: issue.facts.health.as_deref(),
            },
            view.ui.why.expanded_for(&key),
            context,
            now,
        );
    }
    cert_chain(
        catalog,
        CertInput {
            key: &key,
            fields,
            issuance: summary.and_then(|summary| summary.issuance.as_deref()),
            row_ready: issue.cause.state.as_deref(),
            expires: issue.facts.expires_at,
            renews: issue.facts.renewal_at,
        },
        view.ui.why.expanded_for(&key),
        context,
        now,
    )
}

/// The "Why?" of the issue highlighted on the Issues screen: the chain the core
/// computed (in the list), the full "Why?" of an Application or a Certificate once its
/// detail is there (`w`), else one node; its "Open" opens the cause of the issue.
fn issue_model(view: &View) -> Option<WhyState> {
    // A resolved issue is drawn as it was last seen, without its tone: it no longer
    // fails.
    let resolved = view.ui.issues.tab == crate::issues::IssueTab::Resolved;
    Some(issue_why(view, shown_issue(view)?, resolved))
}

/// The "Why?" of `issue`, as [`issue_model`] draws it.
fn issue_why(view: &View, issue: &kd_api::issues::Issue, resolved: bool) -> WhyState {
    let catalog = view.catalog();
    let now = view.frame.now;
    let context = view.frame.context_name();
    let node = || {
        let gravity = match issue.severity {
            _ if resolved => None,
            kd_api::issues::IssueSeverity::Critical => Some(Gravity::Critical),
            kd_api::issues::IssueSeverity::NeedsAttention => Some(Gravity::Attention),
            kd_api::issues::IssueSeverity::Watching => None,
        };
        let headline = crate::issues::title(catalog, issue, now);
        let affected = crate::issues::affected_text(catalog, &issue.affected);
        // The cluster gives no word for a volume nearly full: its amounts are its state.
        let filled = issue
            .facts
            .volume
            .map(|fill| crate::volume_words::amounts(catalog, fill.limit, &fill.filled));
        node_chain(
            catalog,
            NodeInput {
                key: &issue.cause.key,
                kind: &issue.cause.kind,
                state: filled.as_deref().or(issue.cause.state.as_deref()),
                message: issue.cause.message.as_deref(),
                message_at: issue.cause.message_at,
                gravity,
                headline: &headline,
                affected: Some(&affected),
                since: issue.since.map(|since| {
                    catalog.text_with(why_keys::SINCE, &[("time", &catalog.date_time(since, now))])
                }),
                reveal: issue.id.as_str(),
            },
            context,
        )
    };
    let mut chain = match issue.chain.as_deref() {
        Some(document) => document_chain(
            catalog,
            document,
            DocumentView {
                expanded: &view.ui.issues.expanded_groups,
                others_open: view.ui.issues.other_leads_open,
            },
            context,
            now,
        ),
        None if view.ui.issues.why.as_ref() == Some(&issue.cause.key) => {
            match full_why(view, issue) {
                WhyState::Shown(chain) => *chain,
                _ => node(),
            }
        }
        None => node(),
    };
    if issue.cause.key.kind != Kind::Owner {
        chain.open = Some(crate::why_chain::OpenAction {
            label: crate::text::display_safe(&catalog.open_kind(&issue.cause.kind)).into_owned(),
            target: issue.cause.key.clone(),
        });
    }
    WhyState::Shown(Box::new(chain))
}

/// The "Why?" of `issue` for the incident report, as "Copy chain" writes it.
pub(super) fn issue_copy(
    view: &View,
    issue: &kd_api::issues::Issue,
    resolved: bool,
) -> Option<crate::incident::Chain> {
    copy_of(issue_why(view, issue, resolved))
}

/// The "Why?" of the object of the detail for the incident report: the chain the app holds,
/// nothing is asked for.
pub(super) fn detail_copy(view: &View) -> Option<crate::incident::Chain> {
    if let Some(document) = super::detail::known_detail_chain(view) {
        let catalog = view.catalog();
        let now = view.frame.now;
        return Some(crate::incident::Chain {
            outcome: catalog.outcome_text(document, now),
            copy: catalog.chain_copy(document, view.frame.context_name(), now),
        });
    }
    copy_of(model(view)?.1)
}

/// The text of a "Why?" that is shown.
fn copy_of(why: WhyState) -> Option<crate::incident::Chain> {
    match why {
        WhyState::Shown(chain) => Some(crate::incident::Chain {
            outcome: chain.outcome.or(chain.quiet),
            copy: chain.copy,
        }),
        _ => None,
    }
}

/// The "Why?" of the issue pane under the header of the issue (`head`), the "Check the
/// permission" box after its trace (`tail`), then its actions. Nothing without an issue.
pub fn issue_pane(view: &View, head: Element, tail: Element) -> Element {
    match model(view) {
        Some((Surface::Issue, WhyState::Shown(chain))) => {
            shown_with(view, Surface::Issue, &chain, head, tail)
        }
        _ => rsx! {},
    }
}

/// The badges of an Application or a Certificate (the header of its drawer): its sync
/// and health, its `Ready` as a state ("Ready", "Not ready", "Ready · unknown"), never
/// the column name and the raw cell. `None` when the column is not one of them.
pub fn status_word(catalog: &kd_catalog::Catalog, column: &str, text: &str) -> Option<String> {
    if column.eq_ignore_ascii_case(cert_manager::columns::READY)
        && matches!(text, "True" | "False" | "Unknown")
    {
        return Some(catalog.text(match text {
            "True" => kd_catalog::kinds::cert_manager::keys::READY_TRUE,
            "False" => kd_catalog::kinds::cert_manager::keys::READY_FALSE,
            _ => kd_catalog::kinds::cert_manager::keys::READY_UNKNOWN,
        }));
    }
    None
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use dioxus::dioxus_core::{Mutation, ScopeId};
    use kd_api::chain::ChainOutcome;
    use kd_api::detail::DetailView;
    use kd_api::resources::SummaryField;
    use kd_api::rows::Severity;
    use kd_catalog::Catalog;

    use super::*;
    use crate::fixture;
    use crate::source::Source;
    use crate::state::{Screen, UiState};
    use crate::ui::{AppContext, Handles, WashTracker};

    /// What the harness draws; a test changes it between two renders.
    #[derive(Clone)]
    struct Shown {
        chain: Rc<RefCell<Option<ChainDocument>>>,
        detail: Rc<RefCell<Option<DetailView>>>,
        ui: Rc<RefCell<UiState>>,
    }

    /// Draws the component alone (the Why tab of the drawer).
    #[component]
    fn Harness() -> Element {
        rsx! {
            div { class: "harness", {tab(&harness_view())} }
        }
    }

    /// Draws only the off-screen copy sources of the chain shown, whatever the OS.
    #[component]
    fn SourcesHarness() -> Element {
        let view = harness_view();
        match shown_chain(&view) {
            Some((_, chain)) => copy_sources(&view, &chain),
            None => rsx! {},
        }
    }

    /// The view of a harness render: the launch context, what [`Shown`] holds.
    fn harness_view() -> View {
        let app = use_context::<AppContext>();
        let shown = use_context::<Shown>();
        let ui = shown.ui.borrow().clone();
        let state = use_signal(|| ui.clone());
        let handles = use_hook(Handles::new);
        let wash = use_hook(|| Rc::new(RefCell::new(WashTracker::default())));
        let mut data = app.source.initial_data();
        data.chain = shown.chain.borrow().clone().map(Box::new);
        data.detail = shown.detail.borrow().clone().map(Box::new);
        let host_data = use_signal(|| data.clone());
        View {
            frame: app.source.frame(),
            ui,
            data,
            host_data,
            app,
            state,
            handles,
            wash,
        }
    }

    /// A virtual DOM (not SSR: it keeps its nodes between renders) of `root`.
    fn mounted(root: fn() -> Element, shown: &Shown) -> VirtualDom {
        let context = AppContext {
            source: Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: shown.ui.borrow().clone(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(root)
            .with_root_context(context)
            .with_root_context(shown.clone());
        let _ = dom.rebuild_to_vec();
        dom
    }

    /// Renders again and counts the elements created from a template (a remounted line
    /// creates its element again).
    fn created(dom: &mut VirtualDom) -> usize {
        dom.mark_dirty(ScopeId::APP);
        dom.render_immediate_to_vec()
            .edits
            .iter()
            .filter(|edit| matches!(edit, Mutation::LoadTemplate { .. }))
            .count()
    }

    /// The chain of the core, in the Why tab of the drawer of its start.
    fn document_shown(document: &ChainDocument) -> Shown {
        let mut ui = fixture::detail_ui(document.start.clone(), kd_api::detail::DetailTab::Why);
        ui.chain.start = Some(document.start.clone());
        ui.chain.request_sent = true;
        Shown {
            chain: Rc::new(RefCell::new(Some(document.clone()))),
            detail: Rc::new(RefCell::new(None)),
            ui: Rc::new(RefCell::new(ui)),
        }
    }

    /// The "Why?" of an Application or a Certificate in the Why tab of its detail, over
    /// the table of its kind.
    fn summary_shown(detail: DetailView) -> Shown {
        let key = detail.key.clone();
        let mut ui = fixture::detail_ui(key.clone(), kd_api::detail::DetailTab::Why);
        if let Kind::Resource(id) = key.kind {
            ui.screen = Screen::Kind(id);
        }
        Shown {
            chain: Rc::new(RefCell::new(None)),
            detail: Rc::new(RefCell::new(Some(detail))),
            ui: Rc::new(RefCell::new(ui)),
        }
    }

    /// The elements a first render of what [`Shown`] holds now creates from a template:
    /// what a remount of everything would create.
    fn fresh(root: fn() -> Element, shown: &Shown) -> usize {
        let context = AppContext {
            source: Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: shown.ui.borrow().clone(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(root)
            .with_root_context(context)
            .with_root_context(shown.clone());
        dom.rebuild_to_vec()
            .edits
            .iter()
            .filter(|edit| matches!(edit, Mutation::LoadTemplate { .. }))
            .count()
    }

    /// The number of lines of the trace drawn now.
    fn lines(dom: &VirtualDom) -> usize {
        let html = dioxus_ssr::render(dom);
        html.matches("class=\"node reveal").count()
            + html.matches("class=\"edge reveal").count()
            + html.matches("class=\"group reveal").count()
    }

    // ------------------------------------------------------------ the core's chain

    #[test]
    fn the_copy_sources_hold_both_forms_as_text() {
        let mut document = fixture::s1_pod_chain();
        document.nodes[0].raw_message = Some("<b>x</b>\u{202E}".to_string());
        let shown = document_shown(&document);
        let context = AppContext {
            source: Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: shown.ui.borrow().clone(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(SourcesHarness)
            .with_root_context(context)
            .with_root_context(shown);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        for format in CopyFormat::ALL {
            let open = format!(
                "<pre id=\"{}\" class=\"copy-source selectable\" aria-hidden=\"true\">",
                format.element_id()
            );
            assert!(html.contains(&open), "{html}");
        }
        // The Markdown, then the JSON, as text: the markup of a raw message is escaped
        // by the renderer, the bidi override is gone (kd-catalog cleaned it).
        let markdown = html.find("### Pourquoi").expect("the Markdown");
        let json = html.find("&#34;schema_version&#34;: 1").expect("the JSON");
        assert!(markdown < json);
        assert_eq!(
            html.matches("&#60;b&#62;x&#60;/b&#62;").count(),
            2,
            "{html}"
        );
        assert!(!html.contains("<b>x"));
        assert!(!html.contains('\u{202E}'));
    }

    /// The chain of the core, its groups in `expanded` unfolded.
    fn core_chain(document: &ChainDocument, expanded: &[u32]) -> WhyChain {
        document_chain(
            &Catalog::french_utc(),
            document,
            DocumentView {
                expanded: &expanded.iter().copied().collect(),
                others_open: false,
            },
            None,
            document.computed_at,
        )
    }

    #[test]
    fn a_chain_is_cut_at_its_named_edges() {
        let document = fixture::s1_pod_chain();
        let folded = core_chain(&document, &[]);
        let words = |chain: &WhyChain| -> Vec<(usize, Option<String>)> {
            steps(&chain.lines)
                .iter()
                .map(|step| (step.stops().len(), step.out.map(|edge| edge.label.clone())))
                .collect()
        };
        let edge = |label: &str| Some(label.to_string());
        // The store, the ExternalSecret, the Secret, then the group and its Pod.
        assert_eq!(
            words(&folded),
            [
                (1, edge("lit depuis le store")),
                (1, edge("écrit")),
                (1, edge("lit la clé password via secretKeyRef")),
                (2, None),
            ]
        );
        // Unfolded, the three Pods share the step of the group, their edge said once.
        let open = core_chain(&document, &[0]);
        assert_eq!(
            words(&open),
            [
                (1, edge("lit depuis le store")),
                (1, edge("écrit")),
                (1, edge("lit la clé password via secretKeyRef")),
                (4, None),
            ]
        );
        // Every stop of the keyboard on the trace is in one step.
        let stops: Vec<ChainFocus> = steps(&open.lines).iter().flat_map(WhyStep::stops).collect();
        assert_eq!(stops, focus_order(&open)[..stops.len()]);
        assert_eq!(rail_numbers(&open).len(), 4);
    }

    #[test]
    fn a_long_chain_and_a_narrow_page_keep_the_rail() {
        let document = fixture::s1_pod_chain();
        let shown = document_shown(&document);
        let dom = mounted(Harness, &shown);
        assert!(dioxus_ssr::render(&dom).contains("class=\"trace across s4\""));
        // The smallest window with its sidebar open: one column, one rail, its numbers.
        {
            let mut ui = shown.ui.borrow_mut();
            ui.window.width = f64::from(kd_tokens::layout::WINDOW_MIN_WIDTH);
            ui.fold = crate::frame::SidebarFold::Open;
        }
        let dom = mounted(Harness, &shown);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("class=\"trace\""), "{html}");
        assert_eq!(html.matches("class=\"pt num\"").count(), 4);
        // A fifth step.
        let mut long = core_chain(&document, &[]);
        assert!(few_steps(&long).is_some());
        let edge = long
            .lines
            .iter()
            .find(|line| matches!(line, WhyLine::Edge(_)))
            .cloned()
            .expect("an edge");
        let node = long.lines[0].clone();
        long.lines.extend([edge, node]);
        assert_eq!(steps(&long.lines).len(), STEPS_ACROSS + 1);
        assert!(few_steps(&long).is_none());
    }

    #[test]
    fn the_steps_have_the_widths_of_the_stylesheet() {
        let css = crate::page::APP_CSS;
        assert!(css.contains(
            ".trace.across.s4 { grid-template-columns: minmax(0, 1.34fr) minmax(0, 1fr) minmax(0, 0.94fr) minmax(0, 1.14fr); }"
        ));
        assert!(css.contains(".trace.across { display: grid; column-gap: 24px;"));
        let four: Vec<f64> = (0..4).map(|at| step_width(1172.0, 4, at)).collect();
        assert!((four.iter().sum::<f64>() + 3.0 * STEP_GAP - 1172.0).abs() < 1e-6);
        assert!(four[0] > four[3] && four[3] > four[1] && four[1] > four[2]);
        assert_eq!(step_width(1172.0, 1, 0), STEP_WIDTH_MAX);
        assert_eq!(step_width(1172.0, 2, 1), STEP_WIDTH_MAX);
        assert_eq!(step_width(900.0, 3, 0), 284.0);
    }

    #[test]
    fn a_live_update_keeps_the_trace_mounted() {
        let document = fixture::s1_pod_chain();
        let shown = document_shown(&document);
        let mut dom = mounted(Harness, &shown);
        let mut refreshed = document.clone();
        refreshed.computed_at += 60_000;
        refreshed.nodes[1].raw_message = Some("new message".to_string());
        *shown.chain.borrow_mut() = Some(refreshed);
        assert_eq!(created(&mut dom), 0);
    }

    #[test]
    fn a_new_conclusion_remounts_every_line_of_the_trace() {
        let document = fixture::s1_pod_chain();
        let shown = document_shown(&document);
        let mut dom = mounted(Harness, &shown);
        let drawn = lines(&dom);
        assert_eq!(drawn, 8, "4 nodes, 3 edges and the group header");
        let mut deleted = document.clone();
        deleted.outcome = ChainOutcome::StartDeleted {
            at: document.computed_at,
        };
        *shown.chain.borrow_mut() = Some(deleted);
        let created = created(&mut dom);
        assert!(
            created >= drawn,
            "{created} elements created for {drawn} lines: the reveal would not replay"
        );
    }

    #[test]
    fn a_sibling_group_opens_in_place() {
        let document = fixture::s1_pod_chain();
        let shown = document_shown(&document);
        let mut dom = mounted(Harness, &shown);
        let before = lines(&dom);
        shown.ui.borrow_mut().chain.expanded_groups.insert(0);
        let created = created(&mut dom);
        let after = lines(&dom);
        assert_eq!(after, before + 2, "2 more Pods in the step of the group");
        let all = fresh(Harness, &shown);
        assert!(
            created > 0 && created < all / 2,
            "only the new lines mount: {created} of {all}"
        );
        assert!(dioxus_ssr::render(&dom).contains("checkout/checkout-api-7f9c4d-m4q7r"));
    }

    #[test]
    fn a_node_that_appears_in_the_same_conclusion_mounts_alone() {
        let document = fixture::s1_pod_chain();
        let shown = document_shown(&document);
        shown.ui.borrow_mut().chain.expanded_groups.insert(0);
        let mut dom = mounted(Harness, &shown);
        let before = lines(&dom);
        // A fourth Pod in the same state joins the group of the start: same tracks,
        // same conclusion.
        let mut next = document.clone();
        let id = next.nodes.len() as u32;
        let mut pod = next.nodes[4].clone();
        pod.id = id;
        pod.object.name = "checkout-api-7f9c4d-q1w2e".to_string();
        next.nodes.push(pod);
        next.groups[0].members.push(id);
        let mut edge = next.edges[3].clone();
        edge.from = id;
        next.edges.push(edge);
        assert_eq!(
            crate::chain::conclusion_key(&next),
            crate::chain::conclusion_key(&document)
        );
        *shown.chain.borrow_mut() = Some(next);
        let made = created(&mut dom);
        let all = fresh(Harness, &shown);
        assert_eq!(lines(&dom), before + 1, "the Pod, its edge is said once");
        assert!(
            made > 0 && made < all / 2,
            "only the new lines mount: {made} of {all}"
        );
        assert!(dioxus_ssr::render(&dom).contains("checkout/checkout-api-7f9c4d-q1w2e"));
    }

    #[test]
    fn a_cause_that_moves_remounts_the_trace_and_takes_the_root_tag() {
        let document = fixture::s1_pod_chain();
        let shown = document_shown(&document);
        let mut dom = mounted(Harness, &shown);
        let html = dioxus_ssr::render(&dom);
        let cause = html.find(" cause\"").unwrap();
        assert!(html[cause..].contains("aws-sm-checkout"), "the store first");
        // The ExternalSecret becomes the cause: the store leaves the main track.
        let mut moved = document.clone();
        moved.nodes[0].role = kd_api::chain::NodeRole::Link;
        moved.nodes[1].role = kd_api::chain::NodeRole::Cause;
        moved.tracks[0].nodes = vec![1, 2, 3];
        *shown.chain.borrow_mut() = Some(moved);
        let drawn = lines(&dom);
        let made = created(&mut dom);
        assert!(
            made >= lines(&dom).min(drawn),
            "{made} created: the reveal replays"
        );
        let html = dioxus_ssr::render(&dom);
        let cause = html.find(" cause\"").unwrap();
        let first_node = &html[cause..];
        let end = first_node.find("</li>").unwrap();
        assert!(
            first_node[..end].contains("ExternalSecret") && first_node[..end].contains("tag root"),
            "{}",
            &first_node[..end]
        );
    }

    #[test]
    fn a_start_not_found_still_says_so_and_how_fresh() {
        let mut document = fixture::s1_pod_chain();
        document.nodes.clear();
        document.edges.clear();
        document.tracks.clear();
        document.groups.clear();
        document.outcome = ChainOutcome::StartNotFound;
        let shown = document_shown(&document);
        let dom = mounted(Harness, &shown);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("class=\"outcome\""), "{html}");
        assert!(html.contains("class=\"live on\""), "{html}");
        assert!(!html.contains("<ol"), "no trace: {html}");
    }

    #[test]
    fn the_shell_entry_opens_the_pod_s_opens() {
        let document = fixture::s1_pod_chain();
        let shown = document_shown(&document);
        if let Some(detail) = shown.ui.borrow_mut().detail.as_mut() {
            detail.why_menu = true;
        }
        // The Why tab of the drawer of a Pod: the shell of that Pod, whatever the node
        // focused, as `s` there.
        let dom = mounted(Harness, &shown);
        assert!(dioxus_ssr::render(&dom).contains("pmenu-item exec"));
        shown.ui.borrow_mut().chain.cursor = Some(ChainFocus::Node(0));
        let dom = mounted(Harness, &shown);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("class=\"pmenu on-slab\""), "{html}");
        assert!(html.contains("pmenu-item exec"), "{html}");
        assert_eq!(
            crate::keys::chain_exec_target(
                Some(ChainFocus::Node(0)),
                &crate::chain::focus_order(
                    &document,
                    &crate::chain::main_items(&document, &Default::default()),
                    false
                ),
                &[(ChainFocus::Node(0), document.nodes[0].object.clone())],
                Some(&document.start),
            ),
            None
        );
    }

    // ------------------------------------------------------------ Argo CD

    fn argo_detail(fields: Vec<SummaryField>) -> DetailView {
        fixture::resource_detail(fixture::argo_app("payments-api"), fields, None)
    }

    #[test]
    fn the_why_of_an_application_changes_in_place() {
        let shown = summary_shown(argo_detail(fixture::argo_degraded_fields()));
        let mut dom = mounted(Harness, &shown);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("class=\"node reveal crit cause\""), "{html}");
        let drawn = lines(&dom);
        // A live update of the same conclusion: the message of the cause changes.
        let mut fields = fixture::argo_degraded_fields();
        for line in &mut fields {
            line.value = line
                .value
                .replace("exceeded its progress deadline", "is still failing");
        }
        *shown.detail.borrow_mut() = Some(argo_detail(fields.clone()));
        assert_eq!(created(&mut dom), 0, "nothing remounts");
        // A node appears: one more failing resource, drawn right under the cause (the
        // Job goes to the folded group).
        let at = fields
            .iter()
            .position(|line| line.value.starts_with("Deployment payments/payments-api"))
            .unwrap();
        fields.insert(
            at + 1,
            SummaryField {
                label: kd_api::resources::argo::fields::RESOURCE.to_string(),
                value: "Ingress payments/web · Degraded : no endpoints".to_string(),
            },
        );
        *shown.detail.borrow_mut() = Some(argo_detail(fields.clone()));
        let made = created(&mut dom);
        let all = fresh(Harness, &shown);
        assert!(
            made > 0 && made < all / 2,
            "{made} created of {all}, {drawn} lines"
        );
        assert!(dioxus_ssr::render(&dom).contains(">payments/web<"));
        // The group opens: its members are drawn below its header.
        shown
            .ui
            .borrow_mut()
            .why
            .toggle_group(&fixture::argo_app("payments-api"));
        let before = lines(&dom);
        let made = created(&mut dom);
        let all = fresh(Harness, &shown);
        assert!(lines(&dom) > before, "the members are drawn");
        assert!(
            made > 0 && made < all / 2,
            "only the members mount: {made} of {all}"
        );
        assert!(dioxus_ssr::render(&dom).contains("class=\"ghead open\""));
        // The cause moves: the Deployment no longer says why, the Job does.
        let fields: Vec<SummaryField> = fields
            .into_iter()
            .map(|mut line| {
                if line.value.starts_with("Deployment payments/payments-api") {
                    line.value = "Deployment payments/payments-api · Degraded".to_string();
                }
                line
            })
            .collect();
        *shown.detail.borrow_mut() = Some(argo_detail(fields));
        let drawn = lines(&dom);
        let made = created(&mut dom);
        assert!(made >= drawn, "a new conclusion replays the reveal");
        let html = dioxus_ssr::render(&dom);
        let cause = html.find(" cause\"").unwrap();
        assert!(
            html[cause..].contains("payments/migrate"),
            "the Job is the cause"
        );
    }

    // ------------------------------------------------------------ cert-manager

    fn cert_detail(issuance: kd_api::resources::cert_manager::IssuanceChain) -> DetailView {
        fixture::resource_detail(
            fixture::certificate("shop-tls"),
            fixture::certificate_failing_fields(),
            Some(issuance),
        )
    }

    #[test]
    fn the_why_of_a_certificate_changes_in_place() {
        let issuance = fixture::failing_issuance(fixture::NOW);
        let shown = summary_shown(cert_detail(issuance.clone()));
        let mut dom = mounted(Harness, &shown);
        assert!(dioxus_ssr::render(&dom).contains(">Le défi ACME de <"));
        let drawn = lines(&dom);
        // A live update of the same conclusion: one more older request.
        let mut next = issuance.clone();
        next.older_requests = 2;
        *shown.detail.borrow_mut() = Some(cert_detail(next.clone()));
        assert_eq!(created(&mut dom), 0, "nothing remounts");
        // Nodes appear: three more Challenges, the last one folded.
        for index in 2..5 {
            let mut challenge = next.challenges[0].clone();
            challenge.key.name = format!("shop-tls-4-2771503842-{index}");
            challenge.severity = Severity::Progressing;
            challenge.state = Some("pending".to_string());
            challenge.reason = None;
            next.challenges.push(challenge);
        }
        *shown.detail.borrow_mut() = Some(cert_detail(next.clone()));
        let made = created(&mut dom);
        let all = fresh(Harness, &shown);
        assert!(
            made > 0 && made < all / 2,
            "{made} created of {all}, {drawn} lines"
        );
        assert!(dioxus_ssr::render(&dom).contains("+1 Challenge non affiché"));
        // The group opens.
        shown
            .ui
            .borrow_mut()
            .why
            .toggle_group(&fixture::certificate("shop-tls"));
        let _ = created(&mut dom);
        assert!(dioxus_ssr::render(&dom).contains("shop-tls-4-2771503842-4"));
        // The cause moves: the Challenge is valid again, the Order fails alone.
        let first = &mut next.challenges[0];
        first.severity = Severity::Healthy;
        first.state = Some("valid".to_string());
        first.reason = None;
        *shown.detail.borrow_mut() = Some(cert_detail(next));
        let drawn = lines(&dom);
        let made = created(&mut dom);
        assert!(
            made >= drawn.min(lines(&dom)),
            "a new conclusion replays the reveal"
        );
        let html = dioxus_ssr::render(&dom);
        let cause = html.find(" cause\"").unwrap();
        assert!(html[cause..].contains(">Order<"), "the Order is the cause");
    }

    #[test]
    fn the_default_cursor_shows_no_tooltip_until_the_user_moves_it() {
        let document = fixture::s1_pod_chain();
        let shown = document_shown(&document);
        let dom = mounted(Harness, &shown);
        let html = dioxus_ssr::render(&dom);
        // The start has the cursor by default (its ring when the pane has the focus),
        // but its raw message is not shown on its own: it would cover the lines above.
        assert!(html.contains(" start sel has-raw\""), "{html}");
        assert!(!html.contains(" moved\""), "{html}");
        // Once the user moves the cursor (here back to the start), its tooltip shows.
        let chain = document_chain(
            &Catalog::french_utc(),
            &document,
            DocumentView {
                expanded: &Default::default(),
                others_open: false,
            },
            None,
            document.computed_at,
        );
        let start = focused_item(None, &focus_order(&chain)).unwrap();
        shown.ui.borrow_mut().chain.cursor = Some(start);
        let dom = mounted(Harness, &shown);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains(" start sel has-raw moved\""), "{html}");
        // The style sheet keys the keyboard tooltip on the moved cursor only.
        let css = include_str!("../../assets/app.css");
        assert!(css.contains(".drawer:focus-within .node.has-raw.moved .node-tip"));
        assert!(!css.contains(".node.has-raw.sel .node-tip"));
    }

    /// In the detail of an Application, a quiet "Why?" offers no "Open" (it would open
    /// the Application itself) and no ↵; "Copy chain" stays.
    #[test]
    fn a_quiet_why_in_the_detail_offers_no_open_button() {
        let quiet = summary_shown(argo_detail(fixture::argo_healthy_fields()));
        let html = dioxus_ssr::render(&mounted(Harness, &quiet));
        assert!(html.contains("why-quiet"), "{html}");
        assert!(!html.contains("open-label"), "{html}");
        assert!(!html.contains(">↵<"), "{html}");
        assert!(html.contains(">Copier la chaîne<"), "{html}");
    }

    #[test]
    fn the_issuance_under_way_of_an_expiring_certificate_changes_in_place() {
        let mut fields = fixture::certificate_renewing_fields();
        fields.push(SummaryField {
            label: kd_api::resources::cert_manager::fields::NOT_AFTER.to_string(),
            value: "2026-11-20 08:00:00 UTC".to_string(),
        });
        let mut issuance = fixture::failing_issuance(fixture::NOW);
        issuance.order.as_mut().unwrap().severity = Severity::Progressing;
        issuance.order.as_mut().unwrap().state = Some("pending".to_string());
        let challenge = &mut issuance.challenges[0];
        challenge.severity = Severity::Progressing;
        challenge.state = Some("pending".to_string());
        challenge.reason = Some("wrong status code '503', expected '200'".to_string());
        let detail = |issuance: &kd_api::resources::cert_manager::IssuanceChain| {
            fixture::resource_detail(
                fixture::certificate("shop-tls"),
                fields.clone(),
                Some(issuance.clone()),
            )
        };
        let shown = summary_shown(detail(&issuance));
        let mut dom = mounted(Harness, &shown);
        let html = dioxus_ssr::render(&dom);
        // The Certificate alone is the chain, its issuance under way the aside.
        assert!(html.contains("why-sec aside"), "{html}");
        assert!(html.contains(">Émission en cours<"), "{html}");
        assert!(html.contains("wrong status code"), "{html}");
        let drawn = lines(&dom);
        // A live update of the same conclusion: nothing remounts.
        let mut next = issuance.clone();
        next.older_requests = 1;
        *shown.detail.borrow_mut() = Some(detail(&next));
        assert_eq!(created(&mut dom), 0, "nothing remounts");
        // A Challenge appears in the aside: it mounts alone.
        let mut second = next.challenges[0].clone();
        second.key.name = "shop-tls-4-2771503842-2".to_string();
        next.challenges.push(second);
        *shown.detail.borrow_mut() = Some(detail(&next));
        let made = created(&mut dom);
        let all = fresh(Harness, &shown);
        assert!(lines(&dom) > drawn);
        assert!(
            made > 0 && made < all / 2,
            "{made} created of {all}, {drawn} lines"
        );
        assert!(dioxus_ssr::render(&dom).contains("shop-tls-4-2771503842-2"));
    }
}
