//! The actions of an object ([`crate::actions`]) on the line of the name of its detail (the
//! menu of a row draws the same ones as items, [`super::row_menu`]). The kind's own come
//! first ("Logs l", "Shell s", "Redirection de port… ⇧F", "Mettre à l'échelle…",
//! "Redémarrer…", "Cordonner…" or "Décordonner…" and "Drainer…" of a Node, "Déclencher…"
//! and "Suspendre…" or "Reprendre…" of a CronJob: the one that applies to the state the app
//! holds, [`crate::actions::state_of`]), then "Éditer ⌘E" (the YAML tab in edit mode), then
//! "Supprimer… ⌘⌫" in the critical ink. A gated action is disabled with its reason as its
//! tooltip and its accessible description (a hidden element it points to).
//!
//! The line never wraps ([`bar`]): the actions it has no room for go into its "⋯", the
//! kind's own from the right, then "Éditer", then "Supprimer…", and the name takes what is
//! left.

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::argo_rollout::RolloutOrder;
use kd_api::detail::DetailTab;
use kd_catalog::keys;
use kd_catalog::operate::keys as operated;

use super::{View, icons};
use crate::actions::{ObjectAction, Place, Surface};
use crate::text::{Face, face_width};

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

/// The id of the hidden reason of "Mettre à jour…" on the bar of the detail.
pub const DETAIL_UPGRADE_REASON_ID: &str = "detail-upgrade-reason";

/// The id of the hidden reason of "Actualiser…" on the bar of the detail.
pub const DETAIL_REFRESH_REASON_ID: &str = "detail-refresh-reason";

/// The id of the hidden reason of "Synchroniser…" on the bar of the detail.
pub const DETAIL_SYNC_REASON_ID: &str = "detail-sync-reason";

/// The id of the hidden reason of "Resynchroniser…" on the bar of the detail.
pub const DETAIL_RESYNC_REASON_ID: &str = "detail-resync-reason";

/// The id of the hidden reason of "Renouveler…" on the bar of the detail.
pub const DETAIL_RENEW_REASON_ID: &str = "detail-renew-reason";

/// The id of the hidden reason of an order of a Rollout on the bar of the detail.
pub fn detail_rollout_reason_id(order: RolloutOrder) -> &'static str {
    match order {
        RolloutOrder::Promote => "detail-promote-reason",
        RolloutOrder::PromoteFull => "detail-promote-full-reason",
        RolloutOrder::Abort => "detail-abort-reason",
        RolloutOrder::Retry => "detail-retry-reason",
        RolloutOrder::Restart => "detail-restart-rollout-reason",
    }
}

/// The id of the hidden reason of "Changer le mode" on the bar of a rule.
pub const DETAIL_MODE_REASON_ID: &str = "detail-mode-reason";

/// The id of the hidden reason of "Faire une exception…" on the bar of a rule.
pub const DETAIL_EXCEPT_REASON_ID: &str = "detail-except-reason";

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
        (Surface::Detail, ObjectAction::Upgrade) => DETAIL_UPGRADE_REASON_ID,
        (Surface::Detail, ObjectAction::Refresh) => DETAIL_REFRESH_REASON_ID,
        (Surface::Detail, ObjectAction::Sync) => DETAIL_SYNC_REASON_ID,
        (Surface::Detail, ObjectAction::Resync) => DETAIL_RESYNC_REASON_ID,
        (Surface::Detail, ObjectAction::Renew) => DETAIL_RENEW_REASON_ID,
        (Surface::Detail, ObjectAction::Rollout(order)) => detail_rollout_reason_id(order),
        // Only the bar of the detail of a rule has them.
        (_, ObjectAction::PolicyMode) => DETAIL_MODE_REASON_ID,
        (_, ObjectAction::PolicyExcept) => DETAIL_EXCEPT_REASON_ID,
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
        (Surface::Row, ObjectAction::Upgrade) => super::row_menu::UPGRADE_REASON_ID,
        (Surface::Row, ObjectAction::Refresh) => super::row_menu::REFRESH_REASON_ID,
        (Surface::Row, ObjectAction::Sync) => super::row_menu::SYNC_REASON_ID,
        (Surface::Row, ObjectAction::Resync) => super::row_menu::RESYNC_REASON_ID,
        (Surface::Row, ObjectAction::Renew) => super::row_menu::RENEW_REASON_ID,
        (Surface::Row, ObjectAction::Rollout(order)) => super::row_menu::rollout_reason_id(order),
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
        ObjectAction::Upgrade => catalog.text(kd_catalog::release_changes::keys::UPGRADE),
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
        ObjectAction::Rollout(order) => catalog.text(kd_catalog::argo_rollout::order(order).action),
        ObjectAction::PolicyMode => catalog.text(kd_catalog::compliance::keys::ACTION_MODE),
        ObjectAction::PolicyExcept => catalog.text(kd_catalog::compliance::keys::ACTION_EXCEPT),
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
        ObjectAction::Upgrade => icons::upgrade,
        ObjectAction::Cordon => icons::ban,
        ObjectAction::Uncordon => icons::check_circle,
        ObjectAction::Drain => icons::arrow_out,
        ObjectAction::Trigger => icons::zap,
        ObjectAction::Suspend => icons::pause,
        ObjectAction::Resume => icons::play,
        ObjectAction::Refresh => icons::compare,
        ObjectAction::Sync | ObjectAction::Resync => icons::sync,
        ObjectAction::Renew => icons::stamp,
        ObjectAction::Rollout(order) => match order {
            RolloutOrder::Promote => icons::arrow_up,
            RolloutOrder::PromoteFull => icons::upgrade,
            RolloutOrder::Abort => icons::ban,
            RolloutOrder::Retry | RolloutOrder::Restart => icons::restart,
        },
        ObjectAction::PolicyMode => icons::shield,
        ObjectAction::PolicyExcept => icons::arrow_out,
        ObjectAction::Edit => icons::pencil,
        ObjectAction::Delete => icons::trash,
        ObjectAction::ShowValues | ObjectAction::CopyName | ObjectAction::CopyChain => {
            return None;
        }
    };
    Some(icon)
}

/// An action of the bar, and the reason it is disabled with.
pub(super) type Offered = (ObjectAction, Option<String>);

/// The actions of the line of a detail: those it has room for, and those that go into its
/// "⋯".
pub(super) struct Bar {
    /// On the line, in order.
    shown: Vec<Offered>,
    /// In the menu, in order.
    pub folded: Vec<Offered>,
    /// The width the name of the object has left.
    pub name_room: f64,
}

impl Bar {
    /// Whether `action` left the line for the "⋯".
    pub fn folds(&self, action: ObjectAction) -> bool {
        self.folded.iter().any(|(folded, _)| *folded == action)
    }
}

/// The least a name keeps before an action leaves the line for it (about 28 letters of the
/// title of a detail); a shorter name keeps its own width.
const NAME_FLOOR: f64 = 300.0;

/// The font size of an action of a detail (the role `nav`; `.dactions .btn`, app.css).
const ACTION_FONT_SIZE: f64 = 12.8;

/// The width the chevron of an action that opens a menu adds to it.
const MENU_CHEVRON: f64 = 17.0;

/// The width of an action on the line: its paddings, its icon, its word, its keycap and the
/// gaps between them (`.dactions .btn` and `.kbd`, app.css).
fn action_width(text: &str, keycap: Option<&str>) -> f64 {
    let keycap = keycap.map_or(0.0, |keycap| {
        let least = f64::from(kd_tokens::layout::KEYCAP_SIZE);
        6.0 + (8.0 + face_width(keycap, 11.0, Face::Strong)).max(least)
    });
    16.0 + 14.0 + 6.0 + face_width(text, ACTION_FONT_SIZE, Face::Cell) + keycap + 1.0
}

/// Which of the actions `widths` wide stay on a line of `room` px. The last `common` ones
/// are those every kind has (Edit, Delete): the others leave first, from the right, then
/// Edit, then Delete. Returns the positions that stay.
fn stay(widths: &[f64], common: usize, room: f64) -> Vec<usize> {
    let mut kept: Vec<usize> = (0..widths.len()).collect();
    while !kept.is_empty() && kept.iter().map(|index| widths[*index]).sum::<f64>() > room {
        let own = kept.len().saturating_sub(common);
        kept.remove(own.saturating_sub(1));
    }
    kept
}

/// The actions of `key` (its kind's own, in the state the app holds,
/// [`crate::actions::state_of`]; then Edit, then Delete, always last) shared between a line
/// of `room` px, which starts with a name `name_width` px wide, and its "⋯". `logs`: "Logs"
/// is one of them (not on the Logs tab).
pub(super) fn bar(view: &View, key: &ObjectKey, logs: bool, room: f64, name_width: f64) -> Bar {
    let held = crate::actions::of_held(&view.frame, view.data.detail.as_deref(), key);
    // The change of a release being prepared has its own buttons.
    let prepared = crate::release_changes::change(&view.ui).is_some();
    let offered: Vec<Offered> = held
        .into_iter()
        .filter(|_| !prepared)
        .filter(|action| action.place() == Place::Bar)
        .filter(|action| *action != ObjectAction::Logs || logs)
        .map(|action| {
            let reason = crate::actions::block(&view.frame, &view.data.protected, key, action)
                .map(|(code, params)| super::protected::reason_text(view, code, &params));
            (action, reason)
        })
        .collect();
    let offered = super::compliance::offered(view, key, offered);
    // Some orders of a Rollout are never on the line.
    let own: Vec<ObjectAction> = offered.iter().map(|(action, _)| *action).collect();
    let on_line: Vec<usize> = (0..offered.len())
        .filter(|index| !crate::argo_rollout::stays_folded(own[*index], &own))
        .collect();
    let widths: Vec<f64> = own
        .iter()
        .map(|action| {
            let menu = *action == ObjectAction::PolicyMode;
            let chevron = if menu { MENU_CHEVRON } else { 0.0 };
            let keycap = action.stroke().map(|stroke| view.cap(stroke));
            action_width(&label(view, *action), keycap.as_deref()) + chevron
        })
        .collect();
    let line_widths: Vec<f64> = on_line.iter().map(|index| widths[*index]).collect();
    let common = offered
        .iter()
        .rev()
        .take_while(|(action, _)| matches!(action, ObjectAction::Edit | ObjectAction::Delete))
        .count();
    let kept: Vec<usize> = stay(&line_widths, common, room - name_width.min(NAME_FLOOR))
        .into_iter()
        .map(|place| on_line[place])
        .collect();
    let taken: f64 = kept.iter().map(|index| widths[*index]).sum();
    let mut shown = Vec::new();
    let mut folded = Vec::new();
    for (index, action) in offered.into_iter().enumerate() {
        if kept.contains(&index) {
            shown.push(action);
        } else {
            folded.push(action);
        }
    }
    Bar {
        shown,
        folded,
        name_room: room - taken,
    }
}

/// The buttons of the line of `bar`, on the detail of `key`.
pub(super) fn buttons(view: &View, key: &ObjectKey, bar: &Bar) -> Element {
    let drawn = &bar.shown;
    let button_for = |wanted: ObjectAction| {
        drawn
            .iter()
            .find(|(action, _)| *action == wanted)
            .map(|(action, reason)| button(view, key, *action, reason.clone()))
    };
    let logs = button_for(ObjectAction::Logs);
    let shell = button_for(ObjectAction::Shell);
    let forward = button_for(ObjectAction::PortForward);
    let scale = button_for(ObjectAction::Scale);
    let restart = button_for(ObjectAction::Restart);
    let upgrade = button_for(ObjectAction::Upgrade);
    let rollback = button_for(ObjectAction::Rollback);
    // One of each pair is drawn: the one of the state held.
    let cordon = button_for(ObjectAction::Cordon).or_else(|| button_for(ObjectAction::Uncordon));
    let drain = button_for(ObjectAction::Drain);
    let trigger = button_for(ObjectAction::Trigger);
    let suspend = button_for(ObjectAction::Suspend).or_else(|| button_for(ObjectAction::Resume));
    let refresh = button_for(ObjectAction::Refresh);
    let sync = button_for(ObjectAction::Sync).or_else(|| button_for(ObjectAction::Resync));
    let renew = button_for(ObjectAction::Renew);
    let order = |order| button_for(ObjectAction::Rollout(order));
    // The one a Rollout needs now, then the one that ends it.
    let promote = order(RolloutOrder::Promote).or_else(|| order(RolloutOrder::Retry));
    let abort = order(RolloutOrder::Abort).or_else(|| order(RolloutOrder::Restart));
    let mode = button_for(ObjectAction::PolicyMode);
    let except = button_for(ObjectAction::PolicyExcept);
    let edit = button_for(ObjectAction::Edit);
    let delete = button_for(ObjectAction::Delete);
    rsx! {
        {logs}
        {shell}
        {forward}
        {scale}
        {restart}
        {upgrade}
        {rollback}
        {cordon}
        {drain}
        {trigger}
        {suspend}
        {refresh}
        {sync}
        {renew}
        {promote}
        {abort}
        {mode}
        {except}
        {edit}
        {delete}
    }
}

/// An action that left the line, as an item of its "⋯": what the button does, with its key
/// and its reason.
pub(super) fn folded_item(
    view: &View,
    key: &ObjectKey,
    action: ObjectAction,
    reason: Option<String>,
) -> Element {
    let text = label(view, action);
    let icon = icon_of(action).map(|icon| icon(14));
    let class = if action == ObjectAction::Delete {
        "pmenu-item danger"
    } else {
        "pmenu-item"
    };
    let keycap = action.stroke().map(|stroke| view.cap(stroke));
    let disabled = reason.is_some();
    let id = reason_id(Surface::Detail, action);
    let described = reason.as_ref().map(|_| id);
    let title = reason.clone();
    let click_view = view.clone();
    let target = key.clone();
    rsx! {
        span { key: "{id}", class: "pmenu-exec", title: title,
            button {
                class: class,
                r#type: "button",
                role: "menuitem",
                "aria-disabled": if disabled { "true" },
                "aria-describedby": described,
                onclick: move |_| {
                    if disabled {
                        return;
                    }
                    let key = target.clone();
                    if super::compliance_orders::clicked(&click_view, &key, action) {
                        return;
                    }
                    click_view
                        .update(move |ui| {
                            crate::actions::click(ui, Surface::Detail, &key, action)
                        })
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

/// One button of the line: its icon, label and keycap; disabled with `reason`, which is
/// its tooltip and its accessible description. The buttons that act on the cluster take no
/// pointer event while the click guard of a detail just opened runs.
fn button(view: &View, key: &ObjectKey, action: ObjectAction, reason: Option<String>) -> Element {
    let text = label(view, action);
    let class = match action {
        ObjectAction::Shell => "btn exec",
        ObjectAction::Delete => "btn delete",
        _ => "btn",
    };
    let icon = icon_of(action).map(|icon| icon(14));
    let class = if action.gate().is_some() {
        super::protected::guarded_class(view, class)
    } else {
        class.to_string()
    };
    let keycap = action.stroke().map(|stroke| view.cap(stroke));
    let disabled = reason.is_some();
    let id = reason_id(Surface::Detail, action);
    let described = reason.as_ref().map(|_| id);
    let title = reason.clone();
    let click_view = view.clone();
    let target = key.clone();
    // Its menu opens under it ([`super::compliance_orders::mode_menu`]).
    let menu = action == ObjectAction::PolicyMode;
    let detail = view.ui.detail.as_ref();
    let open = menu && detail.is_some_and(|detail| detail.mode_menu);
    let expanded = menu.then_some(if open { "true" } else { "false" });
    let modes = open.then(|| super::compliance_orders::mode_menu(view, key));
    rsx! {
        span { class: if menu { "dact rul-modes" } else { "dact" }, title: title,
            button {
                class: "{class}",
                r#type: "button",
                "aria-disabled": if disabled { "true" },
                "aria-expanded": expanded,
                "aria-describedby": described,
                onclick: move |_| {
                    if disabled {
                        return;
                    }
                    let key = target.clone();
                    if super::compliance_orders::clicked(&click_view, &key, action) {
                        return;
                    }
                    click_view
                        .update(move |ui| {
                            crate::actions::click(ui, Surface::Detail, &key, action)
                        })
                },
                {icon}
                "{text}"
                if menu {
                    {icons::chevron(12)}
                }
                if let Some(keycap) = keycap {
                    span { class: "kbd", "{keycap}" }
                }
            }
            if let Some(reason) = reason {
                span { id: id, class: "protected-reason vh", "{reason}" }
            }
            {modes}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The actions of the kind leave the line first, from the right; then Edit, then Delete.
    #[test]
    fn actions_leave_a_full_line_from_the_right_then_edit_then_delete() {
        let widths = [70.0, 80.0, 180.0, 90.0, 120.0];
        assert_eq!(stay(&widths, 2, 540.0), [0, 1, 2, 3, 4]);
        assert_eq!(stay(&widths, 2, 539.0), [0, 1, 3, 4], "Edit stays");
        assert_eq!(stay(&widths, 2, 300.0), [0, 3, 4]);
        assert_eq!(stay(&widths, 2, 210.0), [3, 4]);
        assert_eq!(stay(&widths, 2, 209.0), [4], "Delete stays the longest");
        assert!(stay(&widths, 2, 100.0).is_empty());
        assert!(stay(&widths, 2, -10.0).is_empty());
        assert_eq!(
            stay(&widths, 1, 539.0),
            [0, 1, 2, 4],
            "no Edit on this kind"
        );
        assert_eq!(stay(&widths, 0, 420.0), [0, 1, 2, 3]);
        assert!(stay(&[], 0, 0.0).is_empty());
    }
}
