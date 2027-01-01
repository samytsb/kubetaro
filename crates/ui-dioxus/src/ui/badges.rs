//! Small parts the detail drawer and the generic browser share: the status badge, the
//! badges of a row of a generic table, the row of an object in a list, and a raw
//! message with the names of the objects the app holds as links (a link opens the
//! drawer of its object, over its own list). Every list of items here is keyed by an
//! element (never an `rsx!{}` item).

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::detail::DetailTab;
use kd_api::resources::cert_manager::columns;
use kd_api::resources::{CellValue, GenericRow, KindView};
use kd_api::rows::Severity;
use kd_api::view::{HasKey, TableSnapshot};
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_catalog::detail::keys as dkeys;

use super::View;
use crate::keys::chain_click;
use crate::linkify::{Lookup, Segment, linkify};
use crate::table::{ROW_HEIGHT, StatusTone};
use crate::text::display_safe;

/// The row of `key` in `snapshot`: the rows around the scroll position first (the
/// selected row is usually on screen), then the whole view.
pub(crate) fn find_row<'a, R: HasKey + Clone>(
    snapshot: &'a TableSnapshot<R>,
    key: &ObjectKey,
    scroll_top: f64,
) -> Option<&'a R> {
    let around = (scroll_top / ROW_HEIGHT).max(0.0) as usize;
    let start = around.saturating_sub(40);
    snapshot
        .window(start, 120)
        .find(|row| row.key() == key)
        .or_else(|| snapshot.rows.iter().find(|row| row.key() == key))
}

/// A status badge: the dot and the text in the tone of the status.
pub(crate) fn badge(tone: StatusTone, text: &str) -> Element {
    let class = match tone {
        StatusTone::Critical => "pbadge bad",
        StatusTone::Warning => "pbadge warn",
        StatusTone::Progress => "pbadge prog",
        StatusTone::Good => "pbadge ok",
        StatusTone::Done => "pbadge done",
    };
    rsx! {
        span { class: class,
            i {}
            "{text}"
        }
    }
}

/// The text of a cell of a generic row (ages and times as the table writes them).
fn cell_text(view: &View, cell: Option<&CellValue>) -> Option<String> {
    let now = view.frame.now;
    match cell? {
        CellValue::Empty => None,
        CellValue::Text(text) if text.trim().is_empty() => None,
        CellValue::Text(text) => Some(display_safe(text).into_owned()),
        CellValue::Integer(value) => Some(value.to_string()),
        CellValue::Number(value) => Some(format!("{value}")),
        CellValue::Bool(value) => Some(value.to_string()),
        CellValue::Date(at) => Some(view.catalog().date_cell(*at, now)),
    }
}

/// The badges of a Certificate: its `Ready` as a state, then its expiry, as its "Pourquoi ?"
/// says it ("Expire dans 4d23h", red under 7 days, as its row and its "Expiring" view). Its page
/// has the same ones whether its list holds its row or not.
pub(crate) fn certificate_badges(
    view: &View,
    ready: &str,
    severity: Severity,
    expires: Option<UnixMillis>,
) -> Element {
    let now = view.frame.now;
    let catalog = view.catalog();
    // Without a `Ready` condition nobody knows, as when it says so.
    let ready = if ready.is_empty() { "Unknown" } else { ready };
    let state = crate::cert_manager::ready_tone(columns::READY, ready, severity).map(|tone| {
        let word = super::why::status_word(catalog, columns::READY, ready);
        badge(tone, &word.unwrap_or_else(|| ready.to_string()))
    });
    let tone = crate::cert_manager::Expiry::of(expires, now)
        .tone()
        .unwrap_or(StatusTone::Done);
    let expiry = super::cert_manager::expiry_text(catalog, expires, now);
    rsx! {
        {state}
        {badge(tone, &expiry)}
    }
}

/// The badges of a generic row: those of a Certificate, the statuses its columns carry with a
/// tone (the sync and health of an Application, the `Ready` of an issuer), else its `Status`
/// cell in the tone of its severity.
pub(crate) fn generic_badges(
    view: &View,
    kind_view: &KindView,
    row: Option<&GenericRow>,
) -> Element {
    let Some(row) = row else {
        return rsx! {};
    };
    if kind_view.kind == Some(kd_api::resources::cert_manager::certificates()) {
        let columns = crate::cert_manager::Columns::of(kind_view);
        let expires = columns.expires(row);
        return certificate_badges(view, columns.ready(row), row.severity, expires);
    }
    let mut badges: Vec<(String, StatusTone, String)> = Vec::new();
    for (index, column) in kind_view.columns.iter().enumerate() {
        let Some(text) = cell_text(view, row.cells.get(index)) else {
            continue;
        };
        let tone = crate::argo::status_tone(&column.name, &text)
            .or_else(|| crate::cert_manager::ready_tone(&column.name, &text, row.severity));
        if let Some(tone) = tone {
            // A `Ready` condition reads as its state ("Ready", "Not ready"), never as
            // the column name and the raw cell ("Ready True").
            let shown =
                super::why::status_word(view.catalog(), &column.name, &text).unwrap_or(text);
            badges.push((column.name.clone(), tone, shown));
        }
    }
    if badges.is_empty()
        && let Some(text) = row
            .cell_named(&kind_view.columns, "Status")
            .and_then(|cell| cell_text(view, Some(cell)))
    {
        let tone = match row.severity {
            Severity::Failing => StatusTone::Critical,
            Severity::Warning => StatusTone::Warning,
            Severity::Progressing => StatusTone::Progress,
            Severity::Healthy => StatusTone::Good,
            Severity::Unknown => StatusTone::Done,
        };
        badges.push(("Status".to_string(), tone, text));
    }
    rsx! {
        for (column , tone , text) in badges {
            span { key: "{column}", {badge(tone, &text)} }
        }
    }
}

/// What the linkify helper may know in this render: the kinds of the kind list, and
/// the objects of the index of the host (kept up to date while the drawer is open) and
/// of the chain it already holds.
pub(crate) struct Known<'a> {
    pub(crate) view: &'a View,
    pub(crate) index: Arc<kd_shell::palette::PaletteIndex>,
}

impl Lookup for Known<'_> {
    fn kind_of(&self, word: &str) -> Option<Kind> {
        if let Some(kind) = self
            .view
            .frame
            .kinds
            .kinds
            .iter()
            .find(|kind| kind.name.eq_ignore_ascii_case(word))
        {
            return Some(kind.kind);
        }
        [
            Kind::Pod,
            Kind::Secret,
            Kind::ConfigMap,
            Kind::ExternalSecret,
            Kind::SecretStore,
            Kind::ClusterSecretStore,
        ]
        .into_iter()
        .find(|kind| kind.as_str().eq_ignore_ascii_case(word))
    }

    fn holds(&self, key: &ObjectKey) -> bool {
        let in_chain = self
            .view
            .data
            .chain
            .as_deref()
            .is_some_and(|chain| chain.nodes.iter().any(|node| &node.object == key));
        in_chain || self.index.entries.iter().any(|entry| &entry.key == key)
    }
}

/// A raw message with the names of the objects the app holds as links.
pub(crate) fn linked_message(view: &View, owner: &ObjectKey, message: &str) -> Element {
    let known = Known {
        view,
        index: view.app.source.palette(),
    };
    let segments = linkify(message, owner.namespace.as_deref(), &known);
    let catalog = view.catalog();
    let items: Vec<Element> = segments
        .into_iter()
        .enumerate()
        .map(|(index, segment)| match segment {
            Segment::Text(text) => rsx! {
                span { key: "{index}", "{text}" }
            },
            Segment::Link { text, key } => {
                let kind = super::kinds::kind_name(view, key.kind);
                let title =
                    catalog.text_with(dkeys::LINK_TITLE, &[("object", &format!("{kind} {text}"))]);
                let open_view = view.clone();
                let list = crate::palette::list_screen(&key, &view.frame.kinds);
                rsx! {
                    a {
                        key: "{index}",
                        class: "plink",
                        href: "#",
                        title: "{title}",
                        onclick: move |event: MouseEvent| {
                            event.prevent_default();
                            let key = key.clone();
                            open_view
                                .update(move |ui| {
                                    chain_click(
                                        ui,
                                        |ui| crate::drawer::open_object(ui, list, key, DetailTab::Overview),
                                    )
                                })
                        },
                        "{text}"
                    }
                }
            }
        })
        .collect();
    rsx! {
        div { class: "msg", {items.into_iter()} }
    }
}

/// Opens the drawer of `key` from a link inside the drawer or a card (a related object,
/// a Pod of a Node, a subject of a binding): over its own list when its kind has one,
/// its row selected there ([`crate::drawer::open_object`]); ⌘[ comes back. A click
/// that follows the click on a row too closely does nothing ([`chain_click`]).
pub(crate) fn open_in_drawer(view: &View, key: ObjectKey) {
    let list = crate::palette::list_screen(&key, &view.frame.kinds);
    view.update(move |ui| {
        chain_click(ui, |ui| {
            crate::drawer::open_object(ui, list, key, DetailTab::Overview)
        })
    });
}
