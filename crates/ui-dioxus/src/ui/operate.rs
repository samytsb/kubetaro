//! The popup of a request an operator carries out ([`crate::operate`]): what it adds to
//! the popup of one object ([`super::protected`]) and of a group ([`super::group`]). The
//! rows of a sync (its source, the revision it targets, the one Argo CD compared last),
//! the box to tick, and under it what a prune would delete, or will.

use dioxus::prelude::*;
use kd_api::Command;
use kd_api::protected::{ConfirmationRequest, ProtectedAction, SyncFacts, SyncSource};
use kd_catalog::group::keys as group_keys;
use kd_catalog::keys;
use kd_catalog::operate::{Texts, keys as words};

use super::protected::{popup_blurred, popup_focused, remember_popup_button, send};
use super::row_menu::nav_table;
use super::{View, icons};
use crate::operate::{Tick, reads, tick};
use crate::protected::ConfirmButton;
use crate::text::display_safe;

/// Most sources of an Application written in the popup; the rest is counted.
const SOURCES: usize = 3;

/// The revision Argo CD takes when the spec sets none (never translated).
const HEAD: &str = "HEAD";

/// How many characters of a commit the popup shows: the tooltip has it whole.
const COMMIT_CHARS: usize = 12;

/// A value the popup waits for.
const WAITED: &str = "…";

/// The action button: its text, and the danger style when it deletes.
pub(super) fn submit(
    view: &View,
    texts: &Texts,
    action: &ProtectedAction,
) -> (String, &'static str) {
    let deletes = matches!(
        action,
        ProtectedAction::Sync { prune: true, .. }
            | ProtectedAction::RollBackApplication { prune: true, .. }
    );
    let class = if deletes { "btn danger" } else { "btn primary" };
    (view.catalog().text(texts.submit), class)
}

/// What a sync deploys, as rows of the recap: for each source its repository, the revision
/// its spec targets and the one Argo CD compared with last. The rows are there while the
/// host reads them, so that nothing moves when they come. Nothing for another action.
pub(super) fn sync_rows(view: &View, request: &ConfirmationRequest) -> Element {
    if !matches!(request.action, ProtectedAction::Sync { .. }) {
        return rsx! {};
    }
    let catalog = view.catalog();
    let labels =
        [words::SYNC_SOURCE, words::SYNC_TARGET, words::SYNC_COMPARED].map(|key| catalog.text(key));
    let empty = catalog.text(keys::TABLE_CELL_EMPTY);
    let facts = request.write.as_ref().and_then(|facts| facts.sync.as_ref());
    let values = |source: &SyncSource| {
        [
            display_safe(&source.repository).into_owned(),
            source.target.as_deref().map_or_else(
                || HEAD.to_string(),
                |target| display_safe(target).into_owned(),
            ),
            source
                .compared
                .as_deref()
                .map_or_else(|| empty.clone(), |commit| display_safe(commit).into_owned()),
        ]
    };
    let sources = match facts {
        Some(facts) => facts.sources.iter().take(SOURCES).map(values).collect(),
        None => vec![[(); 3].map(|()| WAITED.to_string())],
    };
    let rows: Vec<(usize, String, String, Option<String>)> = sources
        .into_iter()
        .flat_map(|source| labels.iter().cloned().zip(source))
        .enumerate()
        .map(|(index, (label, value))| match short_commit(&value) {
            Some(short) => (index, label, short, Some(value)),
            None => (index, label, value, None),
        })
        .collect();
    let more = facts
        .map(|facts| facts.sources.len().saturating_sub(SOURCES))
        .filter(|more| *more > 0)
        .map(|more| {
            let count = catalog.count(u64::try_from(more).unwrap_or(u64::MAX));
            catalog.text_with(group_keys::MORE, &[("count", &count)])
        });
    rsx! {
        for (index , label , value , whole) in rows {
            div { key: "{index}", class: "recap-row",
                dt { "{label}" }
                dd { title: whole, code { "{value}" } }
            }
        }
        if let Some(more) = more {
            div { class: "recap-row",
                dt { "{labels[0]}" }
                dd { "{more}" }
            }
        }
    }
}

/// The start of `value` when it is a commit (40 hexadecimal digits or more).
pub(super) fn short_commit(value: &str) -> Option<String> {
    let commit = value.len() >= 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
    commit.then(|| value.chars().take(COMMIT_CHARS).collect())
}

/// The box to tick of the popup on screen, with `label`. A button with the role of a
/// checkbox: Space ticks it, Enter does nothing ([`crate::protected::modal_key`]).
pub(super) fn option_box(view: &View, label: &str, on: bool) -> Element {
    option_button(view, view.catalog().text(label), on)
}

/// The same box, its label already written.
pub(super) fn option_button(view: &View, label: String, on: bool) -> Element {
    let sent = view.ui.protected.popup.sent;
    let handles = view.handles;
    let state = view.state;
    let tick_view = view.clone();
    rsx! {
        button {
            class: "opt-check",
            r#type: "button",
            role: "checkbox",
            "aria-checked": if on { "true" } else { "false" },
            disabled: sent,
            onmounted: move |event| {
                remember_popup_button(handles, ConfirmButton::Option, event.data());
            },
            onfocus: move |_| popup_focused(state, ConfirmButton::Option),
            onblur: move |_| popup_blurred(state, ConfirmButton::Option),
            onclick: move |_| ticked(&tick_view),
            span { class: if on { "box on" } else { "box" },
                if on {
                    {icons::check(12)}
                }
            }
            span { "{label}" }
        }
    }
}

/// The box was clicked, or Space pressed on it: the host is asked for the same popup with
/// the other choice ([`tick`]).
fn ticked(view: &View) {
    let data = view.host_data.peek().protected.clone();
    let asked = tick(&view.state.peek(), &data);
    match asked {
        Some(Tick::One(command @ Command::ChangeProtectedOption { .. })) => {
            send(&view.app.source, &view.frame, command);
        }
        Some(Tick::Group(table, action)) => {
            view.update(|ui| crate::group::request(ui, nav_table(&view.frame, table), action));
        }
        _ => {}
    }
}

/// The box to tick of the popup of one object, and what a sync or the way back of an
/// Application says under it: that the Application is being read, what stays on the
/// cluster, or what a prune deletes from it.
pub(super) fn option(view: &View, request: &ConfirmationRequest, texts: &Texts) -> Element {
    let (Some(label), Some(on)) = (texts.option, request.action.option()) else {
        return rsx! {};
    };
    let tick_box = option_box(view, label, on);
    let facts = request.write.as_ref().and_then(|facts| facts.sync.as_ref());
    let said = match (&request.action, facts) {
        (ProtectedAction::Sync { prune, .. }, Some(facts)) => prune_note(view, facts, *prune),
        (ProtectedAction::Sync { .. } | ProtectedAction::RollBackApplication { .. }, _)
            if reads(&view.data.protected) =>
        {
            let reading = view.catalog().text(words::SYNC_READING);
            rsx! {
                p { class: "note", role: "status", "{reading}" }
            }
        }
        (ProtectedAction::RollBackApplication { prune, .. }, _) => {
            super::argo_tabs::prune_note(view, *prune)
        }
        _ => rsx! {},
    };
    rsx! {
        {tick_box}
        {said}
    }
}

/// What is no longer in the source: it stays (a plain line), or the prune deletes it (the
/// red well of a delete). Argo CD said it when it compared last: with nothing then, a
/// prune still can delete what a newer revision dropped.
fn prune_note(view: &View, facts: &SyncFacts, prune: bool) -> Element {
    let catalog = view.catalog();
    let count = facts.prunable_count();
    if count == 0 {
        return match prune {
            true => {
                let line = catalog.text(words::SYNC_PRUNED_UNKNOWN);
                rsx! {
                    div { class: "write-notes", role: "note",
                        p { "{line}" }
                    }
                }
            }
            false => rsx! {},
        };
    }
    let mut names: Vec<String> = facts
        .prunable
        .iter()
        .map(|name| display_safe(name).into_owned())
        .collect::<Vec<_>>();
    let last = names.pop().unwrap_or_default();
    names.push(match facts.more {
        0 => last,
        more => {
            let more = catalog.count(u64::from(more));
            let more = catalog.text_with(group_keys::MORE, &[("count", &more)]);
            format!("{last} {more}")
        }
    });
    let names = names.join(", ");
    let key = if prune {
        words::SYNC_PRUNED
    } else {
        words::SYNC_KEPT
    };
    let line = catalog.text_count(key, u64::from(count), &[("names", &names)]);
    if !prune {
        return rsx! {
            div { class: "write-notes plain", role: "note",
                p { "{line}" }
            }
        };
    }
    let last = catalog.text(keys::DELETE_CONSEQUENCE_FINAL);
    rsx! {
        div { class: "delete-consequences", role: "note",
            p { "{line}" }
            p { class: "final", "{last}" }
        }
    }
}
