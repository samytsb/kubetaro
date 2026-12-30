//! What stands under the "Pourquoi ?" of an object that is being deleted
//! ([`crate::why_chain::deletion_chain`]): a section for each finalizer (who removes it, what
//! would remain if it were taken away by hand), and for a Pod whose Node does not answer the
//! way to delete it at once.
//!
//! Each one gives its `kubectl` command to copy, never run, and the action itself, in red: it
//! asks the host, whose popup says what it does before anything is sent (rules L8 and B7). An
//! object that is not stuck yet offers neither.

use std::hash::{DefaultHasher, Hash, Hasher};

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::deletion::{ControllerSeen, Deletion, FinalizerHop, KnownFinalizer};
use kd_api::protected::{ConfirmationRequest, DeleteConsequence, ProtectedAction};
use kd_catalog::deletion::{by_hand_key, keys, waits_key};

use super::protected::{guarded_class, reason_text};
use super::{View, banner};
use crate::deletion::{force_command, read_of, remove_command, request_click};
use crate::protected::{ActionKind, block_reason, gone_block};
use crate::text::display_safe;

/// A value the popup waits for.
const WAITED: &str = "…";

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

/// The id of the element that holds the command about `finalizer` of `object` ("" for the one
/// that forces a Pod): a number, so that no text of the cluster goes into the script that
/// copies it, and "Copié" never shows beside the command of another object.
fn command_id(object: &ObjectKey, finalizer: &str) -> String {
    let mut hasher = DefaultHasher::new();
    (object, finalizer).hash(&mut hasher);
    format!("kd-deletion-{:x}", hasher.finish())
}

/// The sections under the chain of the object of the detail. Nothing before it is read.
pub(super) fn sections(view: &View) -> Element {
    let Some(detail) = &view.ui.detail else {
        return rsx! {};
    };
    let Some(deletion) = read_of(&view.data.deletion, &detail.key) else {
        return rsx! {};
    };
    let hops: Vec<Element> = (deletion.finalizers.iter())
        .enumerate()
        // Nobody removes the one a Namespace keeps in its spec: it goes with what it holds.
        .filter(|(_, hop)| hop.known != Some(KnownFinalizer::NamespaceContent))
        .map(|(index, hop)| finalizer(view, deletion, index, hop))
        .collect();
    let force = deletion.can_force().then(|| force(view, deletion));
    rsx! {
        {hops.into_iter()}
        {force}
    }
}

/// One finalizer: what it waits for when no step says it, who removes it, what taking it away
/// by hand leaves behind.
fn finalizer(view: &View, deletion: &Deletion, index: usize, hop: &FinalizerHop) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::FINALIZER);
    let name = safe(&hop.name);
    // The finalizers are steps of the chain, unless what keeps the object goes around them.
    let drawn = (deletion.blocks.first()).is_some_and(|main| !main.finalizers.is_empty());
    let role = hop.known.filter(|_| !drawn);
    let role = role.map(|known| {
        (
            catalog.text(keys::WAITS_FOR),
            catalog.text(waits_key(known)),
        )
    });
    let removed = (catalog.text(keys::REMOVED_BY), removed_by(view, hop));
    let by_hand = catalog.text(hop.known.map_or(keys::BY_HAND_UNKNOWN, by_hand_key));
    let action = ProtectedAction::RemoveFinalizer {
        object: deletion.object.clone(),
        finalizer: hop.name.clone(),
    };
    let hand = Hand {
        said: by_hand,
        id: command_id(&deletion.object, &hop.name),
        command: remove_command(deletion, hop, view.frame.context_name()),
        action: deletion.can_remove(hop).then_some((
            catalog.text(keys::REMOVE_ACTION),
            action,
            ActionKind::Rollback,
        )),
    };
    rsx! {
        div { key: "{index}", class: "why-sec facts dl-title",
            span {
                "{title} "
                code { "{name}" }
            }
            i { class: "ln" }
        }
        dl { class: "why-kv dl-kv",
            if let Some((label, value)) = role {
                div { class: "why-kv-row",
                    dt { "{label}" }
                    dd { "{value}" }
                }
            }
            div { class: "why-kv-row",
                dt { "{removed.0}" }
                dd { "{removed.1}" }
            }
            {by_hand_row(view, hand)}
        }
    }
}

/// Who removes `hop`, and whether the app sees it run.
fn removed_by(view: &View, hop: &FinalizerHop) -> String {
    let catalog = view.catalog();
    let Some(controller) = &hop.controller else {
        return match hop.domain() {
            Some(domain) => catalog.text_with(keys::BY_DOMAIN, &[("domain", &safe(domain))]),
            None => catalog.text(keys::BY_NOBODY),
        };
    };
    let name = safe(&controller.name);
    let named = ("controller", name.as_str());
    match &controller.seen {
        ControllerSeen::ControlPlane => catalog.text_with(keys::BY_KUBERNETES, &[named]),
        ControllerSeen::Unknown => catalog.text_with(keys::BY_UNSEEN, &[named]),
        ControllerSeen::NotFound { label } => {
            catalog.text_with(keys::BY_MISSING, &[named, ("label", &safe(label))])
        }
        ControllerSeen::Pods { ready, total, .. } => catalog.text_count(
            keys::BY_PODS,
            u64::from(*ready),
            &[named, ("total", &catalog.count(u64::from(*total)))],
        ),
    }
}

/// "Forcer la suppression": what it risks, its command and its action.
fn force(view: &View, deletion: &Deletion) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::FORCE);
    let object = deletion.object.clone();
    let hand = Hand {
        said: catalog.text(keys::FORCE_RISK),
        id: command_id(&deletion.object, ""),
        command: force_command(&deletion.object, view.frame.context_name()),
        action: Some((
            catalog.text(keys::FORCE_ACTION),
            ProtectedAction::ForceDelete { object },
            ActionKind::Delete,
        )),
    };
    rsx! {
        div { class: "why-sec facts dl-title",
            span { "{title}" }
            i { class: "ln" }
        }
        dl { class: "why-kv dl-kv", {by_hand_row(view, hand)} }
    }
}

/// What the row "À la main" shows.
struct Hand {
    /// What stays behind.
    said: String,
    /// The id of the command.
    id: String,
    /// The command to copy.
    command: Option<String>,
    /// The action, its text and its gate.
    action: Option<(String, ProtectedAction, ActionKind)>,
}

/// "À la main": what stays behind, "Copier la commande" and the action.
fn by_hand_row(view: &View, hand: Hand) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::BY_HAND);
    let Hand {
        said,
        id,
        command,
        action,
    } = hand;
    let copied = command
        .as_deref()
        .and_then(|command| banner::copied_text(view, &id, command));
    let command = command.map(|command| copy_link(view, id, command));
    let action = action.map(|(text, action, kind)| action_link(view, text, action, kind));
    rsx! {
        div { class: "why-kv-row",
            dt { "{label}" }
            dd {
                p { "{said}" }
                div { class: "dl-links",
                    {command}
                    if let Some(copied) = copied {
                        span { class: "copied", role: "status", "{copied}" }
                    }
                    {action}
                }
            }
        }
    }
}

/// "Copier la commande", the whole command in its tooltip.
fn copy_link(view: &View, id: String, command: String) -> Element {
    let label = view.catalog().text(keys::COPY);
    let click_view = view.clone();
    let click_id = id.clone();
    let text = command.clone();
    rsx! {
        button {
            class: "dl-link",
            r#type: "button",
            title: "{command}",
            onclick: move |_| copy(&click_view, &click_id, &text),
            "{label}"
        }
        // Where the webview copies: its text, by its id.
        pre { id: "{id}", class: "copy-source selectable", "aria-hidden": "true", "{command}" }
    }
}

/// Copies a command as the app copies plain text, then says so.
fn copy(view: &View, id: &str, text: &str) {
    let (shown, copied) = (id.to_string(), text.to_string());
    banner::copy_text(view, id, text, move |view| {
        banner::note_copied(view, &shown, &copied);
    });
}

/// The action, in red: it asks the host, whose popup opens. Disabled with its reason as every
/// protected action.
fn action_link(view: &View, text: String, action: ProtectedAction, kind: ActionKind) -> Element {
    let refused = || {
        let unavailable = view.data.protected.unavailable.as_ref()?;
        (unavailable.action == action).then(|| (unavailable.code, unavailable.params.clone()))
    };
    let blocked = gone_block(&view.frame, &view.data.protected, action.object())
        .or_else(|| block_reason(&view.frame, kind))
        .or_else(refused);
    let reason = blocked.map(|(code, params)| reason_text(view, code, &params));
    let disabled = reason.is_some();
    let class = guarded_class(view, "dl-link hot");
    let click_view = view.clone();
    rsx! {
        span { class: "dact", title: reason,
            button {
                class: "{class}",
                r#type: "button",
                "aria-disabled": if disabled { "true" },
                onclick: move |_| {
                    if disabled {
                        return;
                    }
                    if let Some(command) = request_click(&click_view.state.peek(), &action) {
                        super::protected::send(&click_view.app.source, &click_view.frame, command);
                    }
                },
                "{text}"
            }
        }
    }
}

// ------------------------------------------------------------------ the popup

/// The rows of the recap: the finalizer, and what keeps the object after it. They are there
/// while the host reads them, so that nothing moves when they come. Nothing for another
/// action.
pub(super) fn recap_rows(view: &View, request: &ConfirmationRequest) -> Element {
    let ProtectedAction::RemoveFinalizer { finalizer, .. } = &request.action else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let facts = (request.write.as_ref()).and_then(|write| write.finalizer.as_ref());
    let labels = [keys::FINALIZER, keys::REMOVE_LEFT].map(|key| catalog.text(key));
    let name = safe(finalizer);
    let left = match facts.map(|facts| facts.others) {
        None => WAITED.to_string(),
        Some(0) => catalog.text(keys::REMOVE_NONE),
        Some(others) => catalog.text_count(keys::REMOVE_OTHERS, u64::from(others), &[]),
    };
    rsx! {
        div { class: "recap-row",
            dt { "{labels[0]}" }
            dd { code { "{name}" } }
        }
        div { class: "recap-row",
            dt { "{labels[1]}" }
            dd { "{left}" }
        }
    }
}

/// What a finalizer taken away leaves behind, and that it cannot be put back.
pub(super) fn popup_note(view: &View, request: &ConfirmationRequest) -> Element {
    let ProtectedAction::RemoveFinalizer { .. } = &request.action else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let facts = (request.write.as_ref()).and_then(|write| write.finalizer.as_ref());
    let Some(facts) = facts else {
        let reading = catalog.text(keys::REMOVE_READING);
        return rsx! {
            p { class: "note", role: "status", "{reading}" }
        };
    };
    let left = catalog.text(facts.known.map_or(keys::BY_HAND_UNKNOWN, by_hand_key));
    let last = catalog.text(keys::REMOVE_FINAL);
    rsx! {
        div { class: "delete-consequences", role: "note",
            p { "{left}" }
            p { class: "final", "{last}" }
        }
    }
}

/// What forcing a Pod does: its Node said nothing, and a second one may run on the same disk.
pub(super) fn forced_lines(view: &View, consequence: &DeleteConsequence) -> Vec<String> {
    let DeleteConsequence::Forced { node } = consequence else {
        return Vec::new();
    };
    let catalog = view.catalog();
    vec![
        catalog.text_with(keys::FORCE_NODE, &[("node", &safe(node))]),
        catalog.text(keys::FORCE_RISK),
    ]
}
