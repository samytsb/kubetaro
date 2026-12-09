//! The cause banner (Triage, frames A2 and A3): one component for the peek and the
//! detail, drawn only from a chain the app already holds for the object (the last chain
//! the core sent, when it starts there) that found an anomaly ([`crate::peek::cause`]).
//! It never asks for a chain: with no known chain there is no banner until the user
//! presses `w` (rule V6).
//!
//! - In the peek: "Blocked by <kind> <name>", the sentence of the cause, "See why `w`".
//! - In the detail: the sentence of the cause as its title, the chain in one line
//!   ("SecretStore payments/vault-backend → ExternalSecret db-credentials → Secret
//!   db-credentials (key password missing) → this Pod."), "See the chain `w`" (the Why
//!   tab) and "Copy chain `y`".

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::chain::{ChainDocument, ChainNode, NodeRole};
use kd_catalog::detail::keys as dkeys;
use kd_catalog::keys;
use kd_catalog::lists::keys as list_keys;

use super::{View, icons};
use crate::chain::{Tone, kind_label, main_track, node, node_tone, qualified_name};
use crate::keys::{chain_click, copy_detail_chain, select_tab};
use crate::peek::{cause, known_chain, toggle_chain};
use crate::text::display_safe;

/// Where the banner is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The peek pane of a list.
    Peek,
    /// The Overview tab of the detail.
    Detail,
}

/// The banner of `object`, or nothing when the app holds no chain of it with a cause.
pub fn banner(view: &View, object: &ObjectKey, place: Place) -> Element {
    let Some(document) = known_chain(view.data.chain.as_deref(), object) else {
        return rsx! {};
    };
    let Some(cause_node) = cause(document) else {
        return rsx! {};
    };
    match place {
        Place::Peek => peek_banner(view, object, document, cause_node),
        Place::Detail => detail_banner(view, object, document, cause_node),
    }
}

/// The peek form: "Blocked by <kind> <name>", the sentence, "See why `w`".
fn peek_banner(
    view: &View,
    object: &ObjectKey,
    document: &ChainDocument,
    cause: &ChainNode,
) -> Element {
    let catalog = view.catalog();
    let kind = display_safe(kind_label(cause)).into_owned();
    let name = display_safe(&qualified_name(cause)).into_owned();
    let head = catalog.text_with(list_keys::PEEK_BLOCKED_BY, &[("cause", "\u{1}")]);
    let (before, after) = head.split_once('\u{1}').unwrap_or((head.as_str(), ""));
    let sentence =
        display_safe(&catalog.cause_sentence(document, cause, view.frame.now)).into_owned();
    let see_why = catalog.text(list_keys::PEEK_SEE_WHY);
    let why_view = view.clone();
    let key = object.clone();
    rsx! {
        div { class: "pbanner", role: "status",
            div { class: "h",
                {icons::alert_circle(16)}
                span {
                    "{before}"
                    "{kind} "
                    code { "{name}" }
                    "{after}"
                }
            }
            p { "{sentence}" }
            div { class: "go",
                button {
                    class: "lnk",
                    r#type: "button",
                    onclick: move |_| {
                        let key = key.clone();
                        why_view
                            .update(move |ui| {
                                chain_click(
                                    ui,
                                    |ui| {
                                        let table = ui.active_table();
                                        toggle_chain(ui, table, key)
                                    },
                                )
                            })
                    },
                    "{see_why}"
                    span { class: "kbd", "w" }
                }
            }
        }
    }
}

/// One step of the chain line: the kind, the name (`ns/name` for the cause and for an
/// object of another namespace than the start), and the state of a link that fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The kind, as the cluster writes it.
    pub kind: String,
    /// The name.
    pub name: String,
    /// The state of an intermediate object whose tone is critical (`key password
    /// missing`), else `None`.
    pub state: Option<String>,
}

/// The chain line of a document: the nodes of its main track from the cause to the
/// object before the start (the start is "this <kind>").
pub fn chain_steps(
    catalog: &kd_catalog::Catalog,
    document: &ChainDocument,
    now: kd_api::UnixMillis,
) -> Vec<Step> {
    let Some(track) = main_track(document) else {
        return Vec::new();
    };
    let start_namespace = document.start.namespace.as_deref();
    track
        .nodes
        .iter()
        .filter_map(|id| node(document, *id))
        .filter(|found| found.role != NodeRole::Start && found.object != document.start)
        .enumerate()
        .map(|(index, found)| {
            let qualified = index == 0 || found.object.namespace.as_deref() != start_namespace;
            let name = if qualified {
                qualified_name(found)
            } else {
                found.object.name.clone()
            };
            let state = (found.role != NodeRole::Cause
                && node_tone(document, found) == Tone::Critical)
                .then(|| catalog.node_label(found, now));
            Step {
                kind: display_safe(kind_label(found)).into_owned(),
                name: display_safe(&name).into_owned(),
                state: state.map(|state| display_safe(&state).into_owned()),
            }
        })
        .collect()
}

/// The detail form: the sentence of the cause as the title, the chain in one line,
/// "See the chain `w`" and "Copy chain `y`".
fn detail_banner(
    view: &View,
    object: &ObjectKey,
    document: &ChainDocument,
    cause: &ChainNode,
) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let title = display_safe(&catalog.cause_sentence(document, cause, now)).into_owned();
    let steps = chain_steps(catalog, document, now);
    let this = catalog.this_kind(object.kind.as_str());
    let see = catalog.text(dkeys::SEE_CHAIN);
    let copy = catalog.text(keys::ACTION_COPY_CHAIN);
    let copied = view
        .ui
        .detail
        .as_ref()
        .is_some_and(|detail| detail.copied)
        .then(|| catalog.text(keys::TOAST_COPIED));
    let why_view = view.clone();
    let copy_view = view.clone();
    let items: Vec<Element> = steps
        .into_iter()
        .enumerate()
        .map(|(index, step)| {
            rsx! {
                span { key: "{index}",
                    "{step.kind} "
                    code { "{step.name}" }
                    if let Some(state) = step.state {
                        " ({state})"
                    }
                    " → "
                }
            }
        })
        .collect();
    rsx! {
        div { class: "pbanner dbanner", role: "status",
            div { class: "h",
                {icons::alert_circle(16)}
                span { "{title}" }
            }
            p { class: "chainline",
                {items.into_iter()}
                span { "{this}." }
            }
            div { class: "go",
                button {
                    class: "lnk",
                    r#type: "button",
                    onclick: move |_| {
                        why_view
                            .update(|ui| {
                                let table = ui.active_table();
                                select_tab(ui, table, kd_api::detail::DetailTab::Why)
                            })
                    },
                    "{see}"
                    span { class: "kbd", "w" }
                }
                button {
                    class: "lnk",
                    r#type: "button",
                    onclick: move |_| copy_view.update(|ui| copy_detail_chain(ui, true)),
                    "{copy}"
                    span { class: "kbd", "y" }
                }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
            }
        }
    }
}
