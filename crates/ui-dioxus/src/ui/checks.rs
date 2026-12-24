//! The boxes of the checked rows ([`crate::checks`]): one before the name of each row of
//! a list, one in its header. A click on a box checks and does nothing else: the row
//! under it is not selected and its drawer does not open. A row under ⌘click or ⇧click
//! checks too ([`press`]).

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::view::TableId;
use kd_catalog::group::keys;

use super::row_menu::nav_table;
use super::{View, focus_table, icons};
use crate::checks::{HeaderBox, RowPress};
use crate::text::display_safe;

/// A click on the row `index` of `table`, whose object is `key`. Returns whether it only
/// checked: the caller then does nothing more.
pub(super) fn press(
    view: &View,
    table: TableId,
    index: usize,
    key: &ObjectKey,
    press: RowPress,
) -> bool {
    if !press.checks() {
        return false;
    }
    let list = nav_table(&view.frame, table);
    view.update(|ui| {
        let mut effects =
            crate::checks::click(ui, list, index, key.clone(), press).unwrap_or_default();
        effects.extend(focus_table(ui));
        effects
    });
    true
}

/// The box of a row. The whole cell takes the click; a deleted row keeps the place empty
/// (`checked`: `None`).
pub(super) fn row_box(
    view: &View,
    table: TableId,
    index: usize,
    key: &ObjectKey,
    checked: Option<bool>,
) -> Element {
    let Some(checked) = checked else {
        return rsx! {
            div { class: "rcheck none", "aria-hidden": "true" }
        };
    };
    let name = display_safe(&key.name);
    let label = view
        .catalog()
        .text_with(keys::CHECK_ROW, &[("name", name.as_ref())]);
    let click_view = view.clone();
    let key = key.clone();
    let state = if checked {
        HeaderBox::All
    } else {
        HeaderBox::None
    };
    check_box(state, label, move |event: MouseEvent| {
        press(
            &click_view,
            table,
            index,
            &key,
            RowPress::with(event.modifiers()).on_box(),
        );
    })
}

/// The box of the header: every row shown.
pub(super) fn header_box(view: &View, table: TableId) -> Element {
    let list = nav_table(&view.frame, table);
    let state = view.ui.table(table).checks(list.checks()).header();
    let label = view.catalog().text(keys::CHECK_ALL);
    let click_view = view.clone();
    check_box(state, label, move |_| {
        let list = nav_table(&click_view.frame, table);
        click_view.update(|ui| {
            let mut effects = crate::checks::toggle_shown(ui, list);
            effects.extend(focus_table(ui));
            effects
        });
    })
}

/// A box, whose clicks never reach what is under it.
fn check_box(
    state: HeaderBox,
    label: String,
    mut click: impl FnMut(MouseEvent) + 'static,
) -> Element {
    let class = match state {
        HeaderBox::None => "box",
        HeaderBox::Some => "box some",
        HeaderBox::All => "box on",
    };
    let sign = match state {
        HeaderBox::None => rsx! {},
        HeaderBox::Some => icons::dash(12),
        HeaderBox::All => icons::check(12),
    };
    rsx! {
        button {
            class: "rcheck",
            r#type: "button",
            role: "checkbox",
            tabindex: "-1",
            title: "{label}",
            "aria-label": "{label}",
            "aria-checked": state.aria(),
            onclick: move |event: MouseEvent| {
                event.stop_propagation();
                click(event);
            },
            ondoubleclick: move |event: MouseEvent| event.stop_propagation(),
            span { class: "{class}", {sign} }
        }
    }
}
