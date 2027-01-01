//! The menu of a row ([`crate::row_menu`]): the "⋮" at the right end of a row (seen on
//! hover, on the selected row, on the row whose menu is open and on keyboard focus), a
//! right-click on the row, and the menu itself. Its items are those of the action bar
//! of the object ([`crate::actions`]), with the same disabled reasons: a disabled item
//! says its reason in its tooltip and its accessible description. The copies follow,
//! then "Supprimer…" after a separator, in the danger style. In a table the menu is
//! drawn over the rows, under the row (over it near the bottom of the list), its right
//! edge under the "⋮"; on the Issues screen, under the "⋮" of the row. On a checked row,
//! with others checked, it is the menu of the group: its first line counts the objects
//! ("5 Pods sélectionnés"), so that nobody takes it for the menu of one row.

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::view::TableId;
use kd_catalog::lists::keys as list_keys;
use kd_tokens::layout;

use super::{View, icons};
use crate::actions::{ObjectAction, Surface};
use crate::keys::NavTable;
use crate::row_menu::{GatedItem, RowMenu};
use crate::source::Frame;
use crate::state::UiState;
use crate::table::ROW_HEIGHT;
use crate::text::display_safe;

/// The id of the open menu (the "⋮" of its row controls it).
pub const MENU_ID: &str = "row-menu";

/// The id of the hidden name "Copier le nom" copies where the webview copies.
pub const NAME_ELEMENT_ID: &str = "row-menu-name";

/// The id of the hidden reason of "Shell" in the menu.
pub const EXEC_REASON_ID: &str = "row-menu-exec-reason";

/// The id of the hidden reason of "Redirection de port…" in the menu.
pub const FORWARD_REASON_ID: &str = "row-menu-forward-reason";

/// The id of the hidden reason of "Supprimer…" in the menu.
pub const DELETE_REASON_ID: &str = "row-menu-delete-reason";

/// The id of the hidden reason of "Mettre à l'échelle…" in the menu of a row.
pub const SCALE_REASON_ID: &str = "row-menu-scale-reason";

/// The id of the hidden reason of "Redémarrer…" in the menu of a row.
pub const RESTART_REASON_ID: &str = "row-menu-restart-reason";

/// The id of the hidden reason of "Éditer" in the menu of a row.
pub const EDIT_REASON_ID: &str = "row-menu-edit-reason";

/// The id of the hidden reason of "Cordonner…" or "Décordonner…" in the menu of a row.
pub const CORDON_REASON_ID: &str = "row-menu-cordon-reason";

/// The id of the hidden reason of "Drainer…" in the menu of a row.
pub const DRAIN_REASON_ID: &str = "row-menu-drain-reason";

/// The id of the hidden reason of "Déclencher…" in the menu of a row.
pub const TRIGGER_REASON_ID: &str = "row-menu-trigger-reason";

/// The id of the hidden reason of "Suspendre…" or "Reprendre…" in the menu of a row.
pub const SUSPEND_REASON_ID: &str = "row-menu-suspend-reason";

/// The id of the hidden reason of "Revenir en arrière…" in the menu of a row.
pub const ROLLBACK_REASON_ID: &str = "row-menu-rollback-reason";

/// The id of the hidden reason of "Mettre à jour…" in the menu of a row.
pub const UPGRADE_REASON_ID: &str = "row-menu-upgrade-reason";

/// The id of the hidden reason of "Actualiser…" in the menu of a row.
pub const REFRESH_REASON_ID: &str = "row-menu-refresh-reason";

/// The id of the hidden reason of "Synchroniser…" in the menu of a row.
pub const SYNC_REASON_ID: &str = "row-menu-sync-reason";

/// The id of the hidden reason of "Resynchroniser…" in the menu of a row.
pub const RESYNC_REASON_ID: &str = "row-menu-resync-reason";

/// The id of the hidden reason of "Renouveler…" in the menu of a row.
pub const RENEW_REASON_ID: &str = "row-menu-renew-reason";

/// The id of the hidden reason of an order of a Rollout in the menu of a row.
pub fn rollout_reason_id(order: kd_api::argo_rollout::RolloutOrder) -> &'static str {
    use kd_api::argo_rollout::RolloutOrder;
    match order {
        RolloutOrder::Promote => "row-menu-promote-reason",
        RolloutOrder::PromoteFull => "row-menu-promote-full-reason",
        RolloutOrder::Abort => "row-menu-abort-reason",
        RolloutOrder::Retry => "row-menu-retry-reason",
        RolloutOrder::Restart => "row-menu-restart-rollout-reason",
    }
}

/// The height of an item (`.pmenu-item`, overlays.css).
const ITEM_HEIGHT: f64 = kd_tokens::room::size::MENU_ITEM as f64;

/// The room of the separator before "Supprimer…": its line and its margins
/// (`.pmenu-sep`, overlays.css).
const SEPARATOR_HEIGHT: f64 = (layout::BORDER_WIDTH + 2.0 * layout::SPACE_1) as f64;

/// The padding of the menu, above its first item and under its last (`.pmenu`).
const PADDING: f64 = 6.0;

/// The first line of the menu of a group, which counts its objects (`.pmenu-cap`,
/// overlays.css).
const CAP_HEIGHT: f64 = 28.0;

/// The gap between the row and its menu.
const GAP: f64 = layout::SPACE_1 as f64;

/// The list a row of `table` belongs to, for "Copier la chaîne" (it selects the row).
pub(super) fn nav_table(frame: &Frame, table: TableId) -> &dyn NavTable {
    match table {
        TableId::Pods => frame.pods.as_ref(),
        TableId::ExternalSecrets => frame.external_secrets.as_ref(),
        TableId::Resources => &frame.kind_view.table,
    }
}

/// "Actions sur {name}": the name of the "⋮" of the row of `key` and of its menu.
fn label(view: &View, key: &ObjectKey) -> String {
    let name = display_safe(&key.name);
    view.catalog()
        .text_with(list_keys::ROW_MENU, &[("name", name.as_ref())])
}

/// The "⋮" at the end of the row of `menu`: a click opens its menu, or closes it. Its
/// clicks never reach the row (no selection, no detail). The open menu of an issue is
/// drawn under it.
pub(super) fn button(view: &View, menu: RowMenu) -> Element {
    let open = view
        .ui
        .row_menu
        .as_ref()
        .filter(|open| open.key == menu.key && open.issue == menu.issue);
    let in_row = open
        .filter(|open| open.issue.is_some())
        .map(|open| issue_menu(view, open));
    let open = open.is_some();
    let label = label(view, &menu.key);
    let click_view = view.clone();
    rsx! {
        div {
            class: if open { "rmenu open" } else { "rmenu" },
            onclick: move |event: MouseEvent| event.stop_propagation(),
            ondoubleclick: move |event: MouseEvent| event.stop_propagation(),
            button {
                class: "icon-btn",
                r#type: "button",
                tabindex: "-1",
                title: "{label}",
                "aria-label": "{label}",
                "aria-haspopup": "menu",
                "aria-expanded": if open { "true" } else { "false" },
                "aria-controls": if open { Some(MENU_ID) } else { None },
                onclick: move |event: MouseEvent| {
                    event.stop_propagation();
                    let menu = menu.clone();
                    let list = nav_table(&click_view.frame, menu.table);
                    click_view
                        .update(|ui| {
                            let menu = with_group(ui, list, menu);
                            crate::row_menu::toggle(ui, menu)
                        });
                },
                {icons::more_vertical(16)}
            }
            {in_row}
        }
    }
}

/// A right-click on a row: its menu opens (the menu of the webview never shows).
pub(super) fn open_on_right_click(view: &View, event: &MouseEvent, menu: RowMenu) {
    event.prevent_default();
    event.stop_propagation();
    let list = nav_table(&view.frame, menu.table);
    view.update(|ui| {
        let menu = with_group(ui, list, menu);
        crate::row_menu::open(ui, menu)
    });
}

/// `menu`, as the one of the group when its row is one of the checked ones. Never the
/// menu of an issue: its row is not in the list.
fn with_group(ui: &UiState, list: &dyn NavTable, menu: RowMenu) -> RowMenu {
    let group = menu.issue.is_none() && crate::row_menu::is_group(ui, list, &menu.key);
    RowMenu { group, ..menu }
}

/// The open menu of a row of `table`, over the rows, when its row is drawn at `index`
/// (an index of the list: the window of the rows is known, no search). A click outside
/// closes it. Nothing when no menu of that table is open, or its row is not drawn.
pub(super) fn table_menu(view: &View, table: TableId, index: Option<usize>) -> Element {
    let Some(menu) = view
        .ui
        .row_menu
        .as_ref()
        .filter(|menu| menu.table == table && menu.issue.is_none())
    else {
        return rsx! {};
    };
    let catcher = catcher(view);
    let Some(index) = index else {
        return catcher;
    };
    let checked = checked(view, menu);
    let items = crate::row_menu::gated(&view.frame, &view.data.protected, menu, checked);
    let height = 2.0 * PADDING
        + if menu.group { CAP_HEIGHT } else { 0.0 }
        + ITEM_HEIGHT * items.len() as f64
        + if separated(&items) {
            SEPARATOR_HEIGHT
        } else {
            0.0
        };
    let table_ui = view.ui.table(table);
    let header = f64::from(layout::TABLE_HEADER_HEIGHT);
    let row_top = header + index as f64 * ROW_HEIGHT - table_ui.scroll_top;
    let row_bottom = row_top + ROW_HEIGHT;
    let room_below = header + table_ui.viewport_height - row_bottom;
    let top = if room_below >= height + GAP || row_top - header < height + GAP {
        row_bottom + GAP
    } else {
        row_top - GAP - height
    }
    .max(0.0);
    let list = menu_list(view, menu, checked, items, Some(top));
    rsx! {
        {catcher}
        {list}
    }
}

/// The open menu of the row of an issue, under its "⋮"; a click outside closes it.
fn issue_menu(view: &View, menu: &RowMenu) -> Element {
    let checked = checked(view, menu);
    let items = crate::row_menu::gated(&view.frame, &view.data.protected, menu, checked);
    let list = menu_list(view, menu, checked, items, None);
    let catcher = catcher(view);
    rsx! {
        {catcher}
        {list}
    }
}

/// The click catcher of the open menu: a click (or a right-click) outside closes it.
fn catcher(view: &View) -> Element {
    let click_view = view.clone();
    let context_view = view.clone();
    rsx! {
        div {
            class: "menu-catcher",
            onclick: move |event: MouseEvent| {
                event.stop_propagation();
                click_view.update(crate::row_menu::close);
            },
            oncontextmenu: move |event: MouseEvent| {
                event.prevent_default();
                event.stop_propagation();
                context_view.update(crate::row_menu::close);
            },
        }
    }
}

/// The number of checked rows in the list of `menu`.
fn checked(view: &View, menu: &RowMenu) -> usize {
    let list = nav_table(&view.frame, menu.table);
    view.ui.table(menu.table).checks(list.checks()).count()
}

/// Whether a separator comes before "Supprimer…", the last of `items`.
fn separated(items: &[GatedItem]) -> bool {
    items.len() > 1 && items.iter().any(|(item, _)| *item == ObjectAction::Delete)
}

/// The `items` of the menu ([`crate::row_menu::gated`]): the actions of the bar of the
/// object, the copies, then "Supprimer…" after a separator; the item under the keyboard
/// cursor highlighted. `top`: its place over the rows of a table, in px from the top of the
/// table.
fn menu_list(
    view: &View,
    menu: &RowMenu,
    checked: usize,
    gated: Vec<GatedItem>,
    top: Option<f64>,
) -> Element {
    let cap = menu
        .group
        .then(|| super::group::count_text(view, menu.key.kind, checked));
    let label = cap.clone().unwrap_or_else(|| label(view, &menu.key));
    let separator = separated(&gated);
    let mut items: Vec<Element> = Vec::new();
    let mut delete: Option<Element> = None;
    for (position, (action, block)) in gated.into_iter().enumerate() {
        let reason = block.map(|(code, params)| super::protected::reason_text(view, code, &params));
        let item = item(view, menu, position, action, reason);
        if action == ObjectAction::Delete {
            delete = Some(item);
        } else {
            items.push(item);
        }
    }
    let active = menu.cursor.map(item_id);
    let name = display_safe(&menu.key.name).into_owned();
    let top = top.map(|top| format!("{top}px"));
    rsx! {
        div {
            id: MENU_ID,
            class: "pmenu rowmenu on-slab",
            role: "menu",
            top: top,
            "aria-label": "{label}",
            "aria-activedescendant": active,
            onmousedown: move |event: MouseEvent| event.prevent_default(),
            if let Some(cap) = cap {
                div { class: "pmenu-cap", role: "presentation", "{cap}" }
            }
            {items.into_iter()}
            if let Some(delete) = delete {
                if separator {
                    div { class: "pmenu-sep", role: "separator" }
                }
                {delete}
            }
            span { id: NAME_ELEMENT_ID, class: "copy-source selectable", "aria-hidden": "true", "{name}" }
        }
    }
}

/// The id of the item at `position`, for `aria-activedescendant`.
fn item_id(position: usize) -> String {
    format!("row-menu-item-{position}")
}

/// One item: its icon and label; disabled with `reason`, its tooltip and accessible
/// description. A click runs what the button of the bar runs.
fn item(
    view: &View,
    menu: &RowMenu,
    position: usize,
    action: ObjectAction,
    reason: Option<String>,
) -> Element {
    let text = if menu.group {
        super::group::label(view, action)
    } else {
        super::actions::label(view, action)
    };
    let icon = super::actions::icon_of(action).map_or_else(|| icons::copy(14), |icon| icon(14));
    let mut class = String::from("pmenu-item");
    if action == ObjectAction::Delete {
        class.push_str(" danger");
    }
    if menu.cursor == Some(position) {
        class.push_str(" on");
    }
    let disabled = reason.is_some();
    let id = item_id(position);
    // The menu of a group of Nodes has "Cordonner…" and "Décordonner…": one id each.
    let reason_id = if menu.group {
        format!("{id}-reason")
    } else {
        super::actions::reason_id(Surface::Row, action).to_string()
    };
    let described = reason.as_ref().map(|_| reason_id.clone());
    let click_view = view.clone();
    let table = menu.table;
    let title = reason.clone();
    rsx! {
        span { key: "{id}", class: "pmenu-exec", title: title,
            button {
                id: "{id}",
                class: "{class}",
                r#type: "button",
                role: "menuitem",
                tabindex: "-1",
                "aria-disabled": if disabled { "true" },
                "aria-describedby": described,
                onclick: move |event: MouseEvent| {
                    event.stop_propagation();
                    if disabled {
                        return;
                    }
                    let list = nav_table(&click_view.frame, table);
                    click_view.update(|ui| crate::row_menu::run(ui, action, list));
                },
                {icon}
                span { "{text}" }
            }
            if let Some(reason) = reason {
                span { id: "{reason_id}", class: "protected-reason vh", "{reason}" }
            }
        }
    }
}

/// "Copier le nom" of the menu of a row: the name of the object (never a value).
pub(super) fn copy_name(view: &View, name: &str) {
    super::banner::copy_text(view, NAME_ELEMENT_ID, name, super::banner::say_copied);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menu goes over its row when it does not fit under it: its height is computed
    /// here and drawn by the style sheet, from one token.
    #[test]
    fn an_item_is_as_high_as_the_style_sheet_draws_it() {
        assert_eq!(ITEM_HEIGHT, 32.0);
        let rule = |selector: &str| -> &str {
            let css = crate::page::APP_CSS;
            let start = css.find(selector).expect("the rule");
            let end = css[start..].find('}').expect("its end");
            &css[start..start + end]
        };
        assert!(rule("\n.pmenu-item {").contains(" height: var(--r-size-menu-item);"));
        assert!(rule("\n.pmenu {").contains(&format!(" padding: {PADDING}px;")));
        assert!(rule("\n.pmenu-cap {").contains(&format!(" height: {CAP_HEIGHT}px;")));
    }
}
