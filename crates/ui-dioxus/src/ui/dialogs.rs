//! The dialogs of live mode, over a scrim that covers the whole window:
//!
//! - the approval of an exec plugin on its first use (rule L4): the plugin, the program
//!   that will run and the kubeconfig file that defines it, then "Ne pas lancer" and
//!   "Approuver et se connecter". The plugin arguments and environment are part of the
//!   fingerprint but are never shown (they may hold secrets). Refused, the plugin never
//!   runs and the app stays offline on its cache;
//! - the confirmation of a context switch while a dialog, a chain or a changed draft of
//!   the editor is open (the draft: a line says it will be lost);
//! - "Abandonner les modifications ?" ([`super::edit::leave_dialog`]);
//! - "Quitter Kubetaro ?" while a shell runs ([`super::quit`]).
//!
//! Keys ([`crate::live::modal_key`]): on the approval, Escape is "Ne pas lancer" and
//! Enter does nothing ("Approuver" is a click only, so a plugin never runs on a stray
//! key; "Ne pas lancer" has the focus); on the confirmation, Enter is "Ouvrir" (it has
//! the focus) and Escape "Annuler"; on "Abandonner les modifications ?", Escape keeps
//! the draft and Enter activates the focused button ("Continuer l'édition" when it
//! opens).

use dioxus::prelude::*;
use kd_api::ConnectionCommand;
use kd_api::connection::PluginApprovalRequest;
use kd_catalog::keys;

use super::{View, open_context, picker};
use crate::live::{Modal, approval_to_show, context_named};
use crate::text::display_safe;

/// The dialog of the frame, if any.
pub fn render(view: &View) -> Element {
    match crate::live::modal(&view.ui, &view.frame) {
        Some(Modal::Approval(request)) => approval(view, &request),
        Some(Modal::ConfirmSwitch(name)) => confirm_switch(view, &name),
        Some(Modal::LeaveEdit(object)) => super::edit::leave_dialog(view, &object),
        Some(Modal::Quit) => super::quit::dialog(view),
        None => rsx! {},
    }
}

/// Answers the approval dialog: the host runs the plugin, or never runs it.
pub fn answer_approval(view: &View, fingerprint: &str, approve: bool) {
    let compared = crate::compare::approval(&view.state.peek())
        .is_some_and(|request| request.fingerprint == fingerprint);
    if compared && approval_to_show(&view.state.peek(), &view.frame).is_none() {
        view.update(|ui| crate::compare::answer(ui, approve));
        return;
    }
    let one_of_all = crate::clusters::approval(&view.state.peek())
        .is_some_and(|request| request.fingerprint == fingerprint);
    if one_of_all && approval_to_show(&view.state.peek(), &view.frame).is_none() {
        view.update(|ui| crate::clusters::answer(ui, approve));
        return;
    }
    let request = if approve {
        ConnectionCommand::ApprovePlugin {
            fingerprint: fingerprint.to_string(),
        }
    } else {
        ConnectionCommand::RejectPlugin {
            fingerprint: fingerprint.to_string(),
        }
    };
    // A stopped host shows in the sidebar foot.
    let _ = view.app.source.answer(request);
    let fingerprint = fingerprint.to_string();
    view.update(move |ui| {
        ui.live.answered_approval = Some(fingerprint);
        Vec::new()
    });
}

/// "Lancer le plugin d'authentification ?".
fn approval(view: &View, request: &PluginApprovalRequest) -> Element {
    let catalog = view.catalog();
    let plugin = display_safe(&request.plugin).into_owned();
    let context = display_safe(&request.context).into_owned();
    let title = catalog.text(keys::APPROVAL_TITLE);
    let body = catalog.text_with(
        keys::APPROVAL_BODY,
        &[("plugin", &plugin), ("context", &context)],
    );
    let program = catalog.text_parts(
        keys::APPROVAL_PROGRAM,
        "program",
        &display_safe(&request.program),
    );
    let kubeconfig = catalog.text_parts(
        keys::APPROVAL_KUBECONFIG,
        "path",
        &display_safe(&request.kubeconfig_file),
    );
    let note = catalog.text(keys::APPROVAL_NOTE);
    let approve = catalog.text(keys::APPROVAL_APPROVE);
    // For a cluster of the page "All my clusters", the others go on without it.
    let one_of_all = crate::clusters::approval(&view.ui)
        .is_some_and(|own| own.fingerprint == request.fingerprint);
    let others = one_of_all
        .then(|| crate::clusters::others_wait(catalog, &view.ui.clusters))
        .flatten();
    let reject = catalog.text(if one_of_all {
        kd_catalog::clusters::keys::SKIP
    } else {
        keys::APPROVAL_REJECT
    });
    let approve_view = view.clone();
    let reject_view = view.clone();
    let approve_print = request.fingerprint.clone();
    let reject_print = request.fingerprint.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog approval on-slab",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            p { "{body}" }
            dl {
                dd {
                    "{program.before}"
                    code { class: "selectable", "{program.mono}" }
                    "{program.after}"
                }
                dd {
                    "{kubeconfig.before}"
                    code { class: "selectable", "{kubeconfig.mono}" }
                    "{kubeconfig.after}"
                }
            }
            if let Some(others) = others {
                p { "{others}" }
            }
            p { class: "note", "{note}" }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    onmounted: move |event| {
                        let element = event.data();
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    onclick: move |_| answer_approval(&reject_view, &reject_print, false),
                    "{reject}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    onclick: move |_| answer_approval(&approve_view, &approve_print, true),
                    "{approve}"
                }
            }
        }
    }
}

/// The confirmation of a switch to `name`: the context name and server in mono, its
/// auth type and when it was last opened as in the picker, then "Annuler" and
/// "Ouvrir". The name of a look-alike shows its hidden characters as their code, as in
/// the picker.
fn confirm_switch(view: &View, name: &str) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::CONTEXT_TITLE);
    let cancel = catalog.text(keys::ACTION_CANCEL);
    let open = catalog.text(keys::ACTION_OPEN);
    let context = context_named(&view.frame.contexts, name);
    let twin = crate::picker::has_look_alike(&view.frame.contexts, name);
    let shown = picker::name_element(name, twin);
    let host = context
        .map(|context| display_safe(&context.server).into_owned())
        .unwrap_or_default();
    let auth = context
        .map(|context| picker::auth_label(view, &context.auth))
        .unwrap_or_default();
    let cache = context
        .map(|context| picker::last_opened_label(view, context))
        .unwrap_or_default();
    // A changed draft of the editor goes with the context.
    let draft = view
        .ui
        .detail
        .as_ref()
        .filter(|_| crate::edit::changed(&view.ui))
        .map(|detail| {
            let kind = super::kinds::kind_name(view, detail.key.kind);
            let name = display_safe(&detail.key.name).into_owned();
            catalog.text_with(keys::EDIT_LEAVE_BODY, &[("kind", &kind), ("name", &name)])
        });
    // The rest of a group that runs is never sent after the switch.
    let group = view
        .data
        .protected
        .group
        .runs()
        .then(|| catalog.text(kd_catalog::group::keys::SWITCH_NOTE));
    // A shell belongs to the context: it closes with it.
    let shells = crate::shell_panel::closing_note(catalog, &view.ui.shells);
    // So does a copy of the files of a container.
    let copy = crate::pod_files::closing_note(catalog, &view.app.source);
    // `helm` goes on, but nothing here will say how it ends.
    let helm = (!view.frame.changing.is_empty())
        .then(|| catalog.text(kd_catalog::release_changes::keys::SWITCH_NOTE));
    // The text of a creation, or its objects not sent yet, go with the context too.
    let create = super::create::switch_note(view);
    let cancel_view = view.clone();
    let open_view = view.clone();
    let target = name.to_string();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog confirm-switch on-slab",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            div { class: "switch-target",
                span { class: "cname mono", {shown} }
                span { class: "chost mono", "{host}" }
                span { class: "auth", "{auth}" }
                span { class: "cache", "{cache}" }
            }
            if let Some(draft) = draft {
                p { class: "note", "{draft}" }
            }
            if let Some(group) = group {
                p { class: "note", "{group}" }
            }
            if let Some(shells) = shells {
                p { class: "note", "{shells}" }
            }
            if let Some(copy) = copy {
                p { class: "note", "{copy}" }
            }
            if let Some(helm) = helm {
                p { class: "note", "{helm}" }
            }
            if let Some(create) = create {
                p { class: "note", "{create}" }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| {
                        cancel_view
                            .update(|ui| {
                                ui.live.confirm_switch = None;
                                Vec::new()
                            })
                    },
                    "{cancel}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    onmounted: move |event| {
                        let element = event.data();
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    onclick: move |_| open_context(&open_view, &target),
                    "{open}"
                }
            }
        }
    }
}
