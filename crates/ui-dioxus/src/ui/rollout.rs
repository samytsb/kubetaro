//! The "Versions" section of a Deployment in its detail, and what the popup of a rollback
//! adds to the popup of one object ([`super::protected`]).
//!
//! One row per version the Deployment keeps, the newest first: its number, "actuelle" for
//! the one it runs, its Pods, its age, its images and why it was made when somebody wrote
//! it. Under every other version, what a rollback to it changes in the Pod template
//! (folded, one at a time) and "Revenir à cette version…". Argo CD, when it manages the
//! Deployment, is said first: it would undo the rollback. A paused rollout too: Kubernetes
//! rolls nothing back until it is resumed.

use dioxus::prelude::*;
use kd_api::protected::{ConfirmationRequest, ProtectedAction};
use kd_api::rollout::{ArgoTracking, RollbackFacts, RolloutHistory, RolloutRevision, RolloutState};
use kd_api::{Code, ObjectKey, Params};
use kd_catalog::keys;
use kd_catalog::rollout::keys as words;

use super::protected::{change_list, guarded_class, reason_text};
use super::{View, icons};
use crate::actions::ObjectAction;
use crate::rollout::{is_open, request_click, state_of, toggle};
use crate::text::display_safe;

/// The id of the `kubectl auth can-i` command of a refused read ("Copier la commande"
/// copies its text).
const HISTORY_COMMAND_ID: &str = "kd-rollout-command";

/// The id of the line that says the rollout is paused: it describes the disabled buttons.
const PAUSED_ID: &str = "rollout-paused";

/// A value the popup waits for.
const WAITED: &str = "…";

/// The "Versions" section of the Overview of the Deployment `key`.
pub fn section(view: &View, key: &ObjectKey) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(words::VERSIONS);
    let body = match state_of(&view.data.rollout, key) {
        RolloutState::Reading => {
            let reading = catalog.text(words::READING);
            rsx! {
                p { class: "muted", role: "status", "{reading}" }
            }
        }
        RolloutState::Failed { code, params } => failure(view, *code, params),
        RolloutState::Read { history } => versions(view, key, history),
    };
    rsx! {
        section { class: "dsec versions-part",
            h3 { "{title}" }
            {body}
        }
    }
}

/// The versions read, after what to know before going back to one.
fn versions(view: &View, key: &ObjectKey, history: &RolloutHistory) -> Element {
    let catalog = view.catalog();
    if history.revisions.is_empty() {
        let none = catalog.text(words::NONE);
        return rsx! {
            p { class: "muted", "{none}" }
        };
    }
    let argo = history.argo_cd.as_ref().map(|argo| argo_text(view, argo));
    let name = display_safe(&key.name).into_owned();
    let paused = history
        .paused
        .then(|| catalog.text_with(words::PAUSED, &[("name", &name)]));
    // The reason of "Revenir en arrière…" on the bar, else the pause.
    let blocked = crate::actions::block(
        &view.frame,
        &view.data.protected,
        key,
        ObjectAction::Rollback,
    )
    .map(|(code, params)| {
        (
            reason_text(view, code, &params),
            super::actions::DETAIL_ROLLBACK_REASON_ID,
        )
    })
    .or_else(|| paused.clone().map(|reason| (reason, PAUSED_ID)));
    let rows: Vec<Element> = history
        .revisions
        .iter()
        .map(|version| row(view, key, version, blocked.as_ref()))
        .collect();
    let more =
        (history.more > 0).then(|| catalog.text_count(words::MORE, u64::from(history.more), &[]));
    rsx! {
        if let Some(argo) = argo {
            p { class: "version-note", role: "note", "{argo}" }
        }
        if let Some(paused) = paused {
            // The id is on the words: WebKitGTK reads nothing of an element with this role.
            p { class: "version-note", role: "note",
                span { id: PAUSED_ID, "{paused}" }
            }
        }
        ul { class: "versions", {rows.into_iter()} }
        if let Some(more) = more {
            p { class: "muted versions-more", "{more}" }
        }
    }
}

/// One version. `blocked`: why no version can be put back, and the id of the element that
/// says it.
fn row(
    view: &View,
    key: &ObjectKey,
    version: &RolloutRevision,
    blocked: Option<&(String, &'static str)>,
) -> Element {
    let catalog = view.catalog();
    let revision = version.revision;
    let word = catalog.text(words::VERSION);
    let current = version.current.then(|| catalog.text(words::CURRENT));
    let pods = if version.pods == 0 {
        catalog.text(words::NO_PODS)
    } else {
        let ready = catalog.count(u64::from(version.ready));
        catalog.text_count(words::PODS, u64::from(version.pods), &[("ready", &ready)])
    };
    let age = catalog.age(version.created_at, view.frame.now);
    let when = catalog.date_time(version.created_at, view.frame.now);
    let images: Vec<(usize, String)> = version
        .images
        .iter()
        .map(|image| display_safe(image).into_owned())
        .enumerate()
        .collect();
    let cause = version
        .change_cause
        .as_ref()
        .map(|cause| display_safe(cause).into_owned());
    // The version it runs, or another with the same template: nothing to go back to.
    let back = (!version.current && !version.changes.is_empty())
        .then(|| back(view, key, version, blocked));
    rsx! {
        li { key: "{revision}", class: if version.current { "rver current" } else { "rver" },
            div { class: "vhead",
                span { class: "vnum",
                    "{word} "
                    b { "{revision}" }
                }
                if let Some(current) = current {
                    span { class: "tag start", "{current}" }
                }
                span { class: "vpods", "{pods}" }
                span { class: "vage", title: "{when}", "{age}" }
            }
            for (index , image) in images {
                p { key: "{index}", class: "mono vimage", title: "{image}", "{image}" }
            }
            if let Some(cause) = cause {
                p { class: "vcause", "{cause}" }
            }
            if let Some(back) = back {
                {back}
            }
        }
    }
}

/// Under a version that is not the current one: what a rollback to it changes, folded, and
/// "Revenir à cette version…".
fn back(
    view: &View,
    key: &ObjectKey,
    version: &RolloutRevision,
    blocked: Option<&(String, &'static str)>,
) -> Element {
    let catalog = view.catalog();
    let revision = version.revision;
    let number = revision.to_string();
    let count = u64::try_from(version.changes.len()).unwrap_or(u64::MAX) + u64::from(version.more);
    let count = catalog.text_count(words::CHANGES, count, &[]);
    let open = is_open(&view.ui.rollout, key, revision);
    let compared = catalog.text_with(words::COMPARED, &[("revision", &number)]);
    let label = catalog.text(words::TO_VERSION);
    let spoken = catalog.text_with(words::TO_REVISION, &[("revision", &number)]);
    let (reason, described) = match blocked {
        Some((reason, id)) => (Some(reason.clone()), Some(*id)),
        None => (None, None),
    };
    let disabled = reason.is_some();
    let class = guarded_class(view, "btn small");
    let changes =
        open.then(|| change_list(view, Some(compared.clone()), &version.changes, version.more));
    let toggle_view = view.clone();
    let toggle_key = key.clone();
    let click_view = view.clone();
    let click_key = key.clone();
    rsx! {
        div { class: "vback",
            button {
                class: "vtoggle",
                r#type: "button",
                title: "{compared}",
                "aria-expanded": if open { "true" } else { "false" },
                onclick: move |_| {
                    let key = toggle_key.clone();
                    toggle_view
                        .update(move |ui| {
                            toggle(&mut ui.rollout, &key, revision);
                            Vec::new()
                        });
                },
                {icons::chevron_right(12)}
                "{count}"
            }
            span { class: "dact", title: reason,
                button {
                    class: "{class}",
                    r#type: "button",
                    "aria-disabled": if disabled { "true" },
                    "aria-label": "{spoken}",
                    "aria-describedby": described,
                    onclick: move |_| {
                        if disabled {
                            return;
                        }
                        let command = request_click(&click_view.state.peek(), &click_key, revision);
                        if let Some(command) = command {
                            super::protected::send(&click_view.app.source, &click_view.frame, command);
                        }
                    },
                    {icons::undo(14)}
                    "{label}"
                }
            }
        }
        if let Some(changes) = changes {
            {changes}
        }
    }
}

/// The versions could not be read: why, and for a 403 the command to copy.
fn failure(view: &View, code: Code, params: &Params) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(words::FAILED);
    let why = reason_text(view, code, params);
    let command = params
        .get(kd_api::codes::param::COMMAND)
        .map(|command| display_safe(command).into_owned());
    let copy_label = catalog.text(keys::ACTION_COPY_COMMAND);
    let copied = command
        .as_deref()
        .and_then(|command| super::banner::copied_text(view, HISTORY_COMMAND_ID, command));
    let copy_text = command.clone().unwrap_or_default();
    let has_command = command.is_some();
    let code_text = code.as_str();
    let copy_view = view.clone();
    rsx! {
        div { class: "banner critical inline", role: "alert",
            div { class: "banner-body",
                p { class: "banner-title", "{title}" }
                p { class: "banner-detail",
                    span { "{why}" }
                    " "
                    code { class: "banner-code", "{code_text}" }
                }
                if let Some(command) = command {
                    p { class: "banner-command",
                        code { id: HISTORY_COMMAND_ID, class: "selectable", "{command}" }
                    }
                }
            }
            if has_command {
                div { class: "banner-actions",
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| super::banner::copy_command(&copy_view, HISTORY_COMMAND_ID, &copy_text),
                        "{copy_label}"
                    }
                    if let Some(copied) = copied {
                        span { class: "copied", role: "status", "{copied}" }
                    }
                }
            }
        }
    }
}

/// "Argo CD gère ce Deployment (Application shop) : il remettra la version de Git…".
pub(super) fn argo_text(view: &View, argo: &ArgoTracking) -> String {
    let catalog = view.catalog();
    match &argo.application {
        Some(application) => {
            let application = display_safe(application).into_owned();
            catalog.text_with(words::ARGO, &[("application", &application)])
        }
        None => catalog.text(words::ARGO_UNNAMED),
    }
}

/// What the popup of a rollback says, once the host read it. None for another action.
fn facts(request: &ConfirmationRequest) -> Option<Option<&RollbackFacts>> {
    matches!(request.action, ProtectedAction::Rollback { .. }).then(|| {
        request
            .write
            .as_ref()
            .and_then(|write| write.rollback.as_deref())
    })
}

/// The rows of the recap of a rollback: the versions ("4 → 2" and the age of the one put
/// back) and its images. They are there while the host reads them, so that nothing moves
/// when they come. Nothing for another action.
pub(super) fn recap_rows(view: &View, request: &ConfirmationRequest) -> Element {
    let Some(facts) = facts(request) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let version = catalog.text(words::VERSION);
    let images_label = catalog.text(words::IMAGES);
    let asked = match &request.action {
        ProtectedAction::Rollback { revision, .. } => *revision,
        _ => None,
    };
    let number = |revision: Option<u64>, none: &str| {
        revision.map_or_else(|| none.to_string(), |revision| revision.to_string())
    };
    let from = match facts {
        Some(facts) => number(facts.from, &catalog.text(keys::TABLE_CELL_EMPTY)),
        None => WAITED.to_string(),
    };
    let to = number(facts.map(|facts| facts.to).or(asked), WAITED);
    let when = facts.map(|facts| {
        (
            catalog.age(facts.created_at, view.frame.now),
            catalog.date_time(facts.created_at, view.frame.now),
        )
    });
    let images: Vec<(usize, String)> = match facts {
        Some(facts) => facts
            .images
            .iter()
            .map(|image| display_safe(image).into_owned())
            .enumerate()
            .collect(),
        None => vec![(0, WAITED.to_string())],
    };
    rsx! {
        div { class: "recap-row",
            dt { "{version}" }
            dd { class: "replicas",
                code { class: "before", "{from}" }
                span { class: "arrow", " → " }
                code { class: "after", "{to}" }
                if let Some((age, date)) = when {
                    span { class: "muted", title: "{date}", " · {age}" }
                }
            }
        }
        div { class: "recap-row",
            dt { "{images_label}" }
            dd {
                for (index , image) in images {
                    div { key: "{index}", code { "{image}" } }
                }
            }
        }
    }
}

/// What a rollback changes in the Pod template, or that the host is reading it. Nothing
/// for another action.
pub(super) fn changes(view: &View, request: &ConfirmationRequest) -> Element {
    match facts(request) {
        None => rsx! {},
        Some(Some(facts)) => change_list(view, None, &facts.changes, facts.more),
        Some(None) => {
            let heading = view.catalog().text(keys::CONFIRM_CHANGES);
            let reading = view.catalog().text(words::READING);
            rsx! {
                div { class: "edit-changes",
                    p { class: "edit-changes-title", "{heading}" }
                    p { class: "note", role: "status", "{reading}" }
                }
            }
        }
    }
}
