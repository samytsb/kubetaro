//! The action bar of an object ([`crate::actions`]): the buttons of the header of the
//! detail drawer (the menu of a row draws the same actions as items,
//! [`super::row_menu`]). The kind's own buttons come first ("Logs l", "Shell s",
//! "Redirection de port… ⇧F", "Mettre à l'échelle…", "Redémarrer…", "Cordonner…" or
//! "Décordonner…" and "Drainer…" of a Node, "Déclencher…" and "Suspendre…" or
//! "Reprendre…" of a CronJob: the one that applies to the state the app holds,
//! [`crate::actions::state_of`]), then "Éditer ⌘E"
//! (the YAML tab in edit mode), then
//! "Supprimer… ⌘⌫" in the danger style (its label and trash icon in the critical text,
//! on the plain button face). A gated button is
//! disabled with its reason as its tooltip and the accessible description of the
//! button (a hidden element it points to). The row wraps in a narrow drawer.

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::detail::DetailTab;
use kd_catalog::keys;
use kd_catalog::operate::keys as operated;

use super::{View, icons};
use crate::actions::{ObjectAction, Place, Surface};

/// The id of the hidden reason of "Redirection de port…" on the bar of the detail.
pub const DETAIL_FORWARD_REASON_ID: &str = "detail-forward-reason";

/// The id of the hidden reason of "Mettre à l'échelle…" on the bar of the detail.
pub const DETAIL_SCALE_REASON_ID: &str = "detail-scale-reason";

/// The id of the hidden reason of "Redémarrer…" on the bar of the detail.
pub const DETAIL_RESTART_REASON_ID: &str = "detail-restart-reason";

/// The id of the hidden reason of "Cordonner…" or "Décordonner…" on the bar of the
/// detail.
pub const DETAIL_CORDON_REASON_ID: &str = "detail-cordon-reason";

/// The id of the hidden reason of "Drainer…" on the bar of the detail.
pub const DETAIL_DRAIN_REASON_ID: &str = "detail-drain-reason";

/// The id of the hidden reason of "Déclencher…" on the bar of the detail.
pub const DETAIL_TRIGGER_REASON_ID: &str = "detail-trigger-reason";

/// The id of the hidden reason of "Suspendre…" or "Reprendre…" on the bar of the
/// detail.
pub const DETAIL_SUSPEND_REASON_ID: &str = "detail-suspend-reason";

/// The id of the hidden reason of "Revenir en arrière…" on the bar of the detail.
pub const DETAIL_ROLLBACK_REASON_ID: &str = "detail-rollback-reason";

/// The id of the hidden reason of "Actualiser…" on the bar of the detail.
pub const DETAIL_REFRESH_REASON_ID: &str = "detail-refresh-reason";

/// The id of the hidden reason of "Synchroniser…" on the bar of the detail.
pub const DETAIL_SYNC_REASON_ID: &str = "detail-sync-reason";

/// The id of the hidden reason of "Resynchroniser…" on the bar of the detail.
pub const DETAIL_RESYNC_REASON_ID: &str = "detail-resync-reason";

/// The id of the hidden reason of "Renouveler…" on the bar of the detail.
pub const DETAIL_RENEW_REASON_ID: &str = "detail-renew-reason";

/// The id of the hidden reason of "Éditer" on the bar of the detail.
pub const DETAIL_EDIT_REASON_ID: &str = "detail-edit-reason";

/// The id of the hidden reason of "Supprimer…" on the bar of the detail.
pub const DETAIL_DELETE_REASON_ID: &str = "detail-delete-reason";

/// The id of the hidden reason of a disabled button (its accessible description).
pub fn reason_id(surface: Surface, action: ObjectAction) -> &'static str {
    match (surface, action) {
        (Surface::Detail, ObjectAction::Shell) => super::protected::DETAIL_EXEC_REASON_ID,
        (Surface::Detail, ObjectAction::PortForward) => DETAIL_FORWARD_REASON_ID,
        (Surface::Detail, ObjectAction::Scale) => DETAIL_SCALE_REASON_ID,
        (Surface::Detail, ObjectAction::Restart) => DETAIL_RESTART_REASON_ID,
        (Surface::Detail, ObjectAction::Cordon | ObjectAction::Uncordon) => DETAIL_CORDON_REASON_ID,
        (Surface::Detail, ObjectAction::Drain) => DETAIL_DRAIN_REASON_ID,
        (Surface::Detail, ObjectAction::Trigger) => DETAIL_TRIGGER_REASON_ID,
        (Surface::Detail, ObjectAction::Suspend | ObjectAction::Resume) => DETAIL_SUSPEND_REASON_ID,
        (Surface::Detail, ObjectAction::Rollback) => DETAIL_ROLLBACK_REASON_ID,
        (Surface::Detail, ObjectAction::Refresh) => DETAIL_REFRESH_REASON_ID,
        (Surface::Detail, ObjectAction::Sync) => DETAIL_SYNC_REASON_ID,
        (Surface::Detail, ObjectAction::Resync) => DETAIL_RESYNC_REASON_ID,
        (Surface::Detail, ObjectAction::Renew) => DETAIL_RENEW_REASON_ID,
        (Surface::Detail, ObjectAction::Edit) => DETAIL_EDIT_REASON_ID,
        (Surface::Detail, _) => DETAIL_DELETE_REASON_ID,
        (Surface::Row, ObjectAction::Shell) => super::row_menu::EXEC_REASON_ID,
        (Surface::Row, ObjectAction::PortForward) => super::row_menu::FORWARD_REASON_ID,
        (Surface::Row, ObjectAction::Scale) => super::row_menu::SCALE_REASON_ID,
        (Surface::Row, ObjectAction::Restart) => super::row_menu::RESTART_REASON_ID,
        (Surface::Row, ObjectAction::Cordon | ObjectAction::Uncordon) => {
            super::row_menu::CORDON_REASON_ID
        }
        (Surface::Row, ObjectAction::Drain) => super::row_menu::DRAIN_REASON_ID,
        (Surface::Row, ObjectAction::Trigger) => super::row_menu::TRIGGER_REASON_ID,
        (Surface::Row, ObjectAction::Suspend | ObjectAction::Resume) => {
            super::row_menu::SUSPEND_REASON_ID
        }
        (Surface::Row, ObjectAction::Rollback) => super::row_menu::ROLLBACK_REASON_ID,
        (Surface::Row, ObjectAction::Refresh) => super::row_menu::REFRESH_REASON_ID,
        (Surface::Row, ObjectAction::Sync) => super::row_menu::SYNC_REASON_ID,
        (Surface::Row, ObjectAction::Resync) => super::row_menu::RESYNC_REASON_ID,
        (Surface::Row, ObjectAction::Renew) => super::row_menu::RENEW_REASON_ID,
        (Surface::Row, ObjectAction::Edit) => super::row_menu::EDIT_REASON_ID,
        (Surface::Row, _) => super::row_menu::DELETE_REASON_ID,
    }
}

/// The label of a bar button (or of that item of the menu of a row) in the language
/// shown.
pub(super) fn label(view: &View, action: ObjectAction) -> String {
    let catalog = view.catalog();
    match action {
        ObjectAction::Logs => catalog.detail_tab(DetailTab::Logs).to_string(),
        ObjectAction::Shell => catalog.text(keys::EXEC_ACTION),
        ObjectAction::PortForward => catalog.text(keys::PORT_FORWARD_ACTION),
        ObjectAction::Scale => catalog.text(keys::SCALE_ACTION),
        ObjectAction::Restart => catalog.text(keys::RESTART_ACTION),
        ObjectAction::Rollback => catalog.text(kd_catalog::rollout::keys::ACTION),
        ObjectAction::Cordon => catalog.text(keys::CORDON_ACTION),
        ObjectAction::Uncordon => catalog.text(keys::UNCORDON_ACTION),
        ObjectAction::Drain => catalog.text(keys::DRAIN_ACTION),
        ObjectAction::Trigger => catalog.text(keys::TRIGGER_ACTION),
        ObjectAction::Suspend => catalog.text(keys::SUSPEND_ACTION),
        ObjectAction::Resume => catalog.text(keys::RESUME_ACTION),
        ObjectAction::Refresh => catalog.text(operated::REFRESH_ACTION),
        ObjectAction::Sync => catalog.text(operated::SYNC_ACTION),
        ObjectAction::Resync => catalog.text(operated::RESYNC_ACTION),
        ObjectAction::Renew => catalog.text(operated::RENEW_ACTION),
        ObjectAction::Edit => catalog.text(keys::EDIT_ACTION),
        ObjectAction::Delete => catalog.text(keys::DELETE_ACTION),
        ObjectAction::ShowValues => catalog.text(keys::SECRET_VALUES_SHOW),
        ObjectAction::CopyName => catalog.text(kd_catalog::detail::keys::MENU_COPY_NAME),
        ObjectAction::CopyChain => catalog.text(keys::ACTION_COPY_CHAIN),
    }
}

/// The icon of an action on the bar, in the menu of a row and in the palette; `None`
/// for the copies and "Afficher les valeurs".
pub(super) fn icon_of(action: ObjectAction) -> Option<fn(u32) -> Element> {
    let icon: fn(u32) -> Element = match action {
        ObjectAction::Logs => icons::file_text,
        ObjectAction::Shell => icons::terminal,
        ObjectAction::PortForward => icons::forward,
        ObjectAction::Scale => icons::scale,
        ObjectAction::Restart => icons::restart,
        ObjectAction::Rollback => icons::undo,
        ObjectAction::Cordon => icons::ban,
        ObjectAction::Uncordon => icons::check_circle,
        ObjectAction::Drain => icons::arrow_out,
        ObjectAction::Trigger => icons::zap,
        ObjectAction::Suspend => icons::pause,
        ObjectAction::Resume => icons::play,
        ObjectAction::Refresh => icons::compare,
        ObjectAction::Sync | ObjectAction::Resync => icons::sync,
        ObjectAction::Renew => icons::stamp,
        ObjectAction::Edit => icons::pencil,
        ObjectAction::Delete => icons::trash,
        ObjectAction::ShowValues | ObjectAction::CopyName | ObjectAction::CopyChain => {
            return None;
        }
    };
    Some(icon)
}

/// The bar buttons of `key` on `surface`: its kind's own (in the state the app holds,
/// [`crate::actions::state_of`]), then Edit, then Delete (always last). `logs`: "Logs"
/// is drawn (the drawer hides it on its Logs tab).
pub fn buttons(view: &View, key: &ObjectKey, surface: Surface, logs: bool) -> Element {
    let mut drawn: Vec<(ObjectAction, Option<String>)> = Vec::new();
    let held = crate::actions::of_held(&view.frame, view.data.detail.as_deref(), key);
    for action in held
        .into_iter()
        .filter(|action| action.place() == Place::Bar)
    {
        if action == ObjectAction::Logs && !logs {
            continue;
        }
        let reason = crate::actions::block(&view.frame, &view.data.protected, key, action)
            .map(|(code, params)| super::protected::reason_text(view, code, &params));
        drawn.push((action, reason));
    }
    let button_for = |wanted: ObjectAction| {
        drawn
            .iter()
            .find(|(action, _)| *action == wanted)
            .map(|(action, reason)| button(view, key, surface, *action, reason.clone()))
    };
    let logs = button_for(ObjectAction::Logs);
    let shell = button_for(ObjectAction::Shell);
    let forward = button_for(ObjectAction::PortForward);
    let scale = button_for(ObjectAction::Scale);
    let restart = button_for(ObjectAction::Restart);
    let rollback = button_for(ObjectAction::Rollback);
    // One of each pair is drawn: the one of the state held.
    let cordon = button_for(ObjectAction::Cordon).or_else(|| button_for(ObjectAction::Uncordon));
    let drain = button_for(ObjectAction::Drain);
    let trigger = button_for(ObjectAction::Trigger);
    let suspend = button_for(ObjectAction::Suspend).or_else(|| button_for(ObjectAction::Resume));
    let refresh = button_for(ObjectAction::Refresh);
    let sync = button_for(ObjectAction::Sync).or_else(|| button_for(ObjectAction::Resync));
    let renew = button_for(ObjectAction::Renew);
    let edit = button_for(ObjectAction::Edit);
    let delete = button_for(ObjectAction::Delete);
    rsx! {
        {logs}
        {shell}
        {forward}
        {scale}
        {restart}
        {rollback}
        {cordon}
        {drain}
        {trigger}
        {suspend}
        {refresh}
        {sync}
        {renew}
        {edit}
        {delete}
    }
}

/// One bar button: its icon, label and keycap; disabled with `reason`, which is its
/// tooltip and its accessible description. The buttons that act on the cluster take no
/// pointer event while the click guard of a drawer just opened runs.
fn button(
    view: &View,
    key: &ObjectKey,
    surface: Surface,
    action: ObjectAction,
    reason: Option<String>,
) -> Element {
    let text = label(view, action);
    let class = match action {
        ObjectAction::Shell => "btn exec",
        ObjectAction::Delete => "btn delete",
        _ => "btn",
    };
    // "Logs" has no icon on the bar.
    let icon = icon_of(action)
        .filter(|_| action != ObjectAction::Logs)
        .map(|icon| icon(14));
    let class = if action.gate().is_some() {
        super::protected::guarded_class(view, class)
    } else {
        class.to_string()
    };
    let keycap = action.keycap();
    let disabled = reason.is_some();
    let id = reason_id(surface, action);
    let described = reason.as_ref().map(|_| id);
    let title = reason.clone();
    let click_view = view.clone();
    let target = key.clone();
    rsx! {
        span { class: "dact", title: title,
            button {
                class: "{class}",
                r#type: "button",
                disabled: disabled,
                "aria-describedby": described,
                onclick: move |_| {
                    let key = target.clone();
                    click_view.update(move |ui| crate::actions::click(ui, surface, &key, action))
                },
                {icon}
                "{text}"
                if let Some(keycap) = keycap {
                    span { class: "kbd", "{keycap}" }
                }
            }
            if let Some(reason) = reason {
                span { id: id, class: "protected-reason vh", "{reason}" }
            }
        }
    }
}
