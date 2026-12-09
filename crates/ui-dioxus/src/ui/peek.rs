//! The peek pane (Triage, frame A2): the selected row of a list, on the right of the
//! list (440 px, docked from 1 280 px, a drawer over the list below), in the slot the
//! chain panel had ([`crate::state::Region::Chain`]). The rules are in [`crate::peek`].
//!
//! Top to bottom: the eyebrow "Kind · namespace" with the `esc` keycap, the name in
//! mono (15 px), the status badge, the cause banner when the app already holds a chain
//! of the object with a cause ("Blocked by …", one sentence, "See why `w`"), then the
//! containers of a Pod (state, restarts, the raw message with the names of the objects
//! the app holds as links) or the fields of the kind, then "Properties". The actions
//! row at the bottom: "Open ↵" (primary), "Logs l" and "Shell s" for a Pod (Shell is
//! protected, disabled with its reason as the Shell button of the detail), and "⋯" with
//! "Copy chain y" where a chain applies.
//!
//! `w` swaps the content for the shared "Why?" ([`super::why`]) of its object: a Pod,
//! an ExternalSecret, an Application or a Certificate. Every list of items here is
//! keyed by an element (never an `rsx!{}` item).

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::detail::{
    ContainerStateView, ContainerView, DetailStatus, DetailSummary, DetailTab, DetailView,
};
use kd_api::resources::{CellValue, GenericRow, KindView};
use kd_api::rows::{ExternalSecretRow, PodRow, Severity};
use kd_api::view::{HasKey, TableId, TableSnapshot};
use kd_api::{Kind, ObjectKey};
use kd_catalog::keys;
use kd_catalog::lists::keys as list_keys;

use super::{View, icons};
use crate::keys::{
    Effect, FocusTarget, chain_click, drawer_double_click, focus_region, open_detail,
};
use crate::linkify::{Lookup, Segment, linkify};
use crate::peek::toggle_chain;
use crate::state::Region;
use crate::table::{ROW_HEIGHT, StatusTone, pod_status_tone};
use crate::text::display_safe;

/// The pane; `drawer` draws it over the list instead of docked in its column.
pub fn render(view: &View, drawer: bool) -> Element {
    let catalog = view.catalog();
    let table = view.ui.active_table();
    let object = crate::peek::object(&view.ui, table, published_selection(view, table));
    let Some(object) = object else {
        return rsx! {};
    };
    let label = catalog.text(list_keys::PEEK);
    let class = if drawer { "peek drawer" } else { "peek docked" };
    let mut handle = view.handles.chain;
    let focus_view = view.clone();
    let double_view = view.clone();
    let chain_view = view.ui.chain.open;
    let body = if chain_view {
        chain_body(view)
    } else {
        content(view, table, &object)
    };
    rsx! {
        aside {
            class: class,
            tabindex: "0",
            role: "region",
            "aria-label": "{label}",
            onmounted: move |event| handle.set(Some(event.data())),
            // The second half of a double click on the row that just opened the drawer
            // opens that row's detail (nothing once the guard has passed).
            ondoubleclick: move |_| double_view.update(drawer_double_click),
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        if ui.focus == Region::Chain {
                            return Vec::new();
                        }
                        let mut effects = focus_region(ui, Region::Chain);
                        effects.retain(|effect| *effect != Effect::Focus(FocusTarget::Chain));
                        effects
                    })
            },
            {body}
        }
    }
}

/// The selection the core published for `table`.
fn published_selection(view: &View, table: TableId) -> Option<&ObjectKey> {
    match table {
        TableId::Pods => view.frame.pods.selected.as_ref(),
        TableId::ExternalSecrets => view.frame.external_secrets.selected.as_ref(),
        TableId::Resources => view.frame.kind_view.table.selected.as_ref(),
    }
}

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

/// The detail of `key` the core sent, when it is there.
fn detail_of<'a>(view: &'a View, key: &ObjectKey) -> Option<&'a DetailView> {
    view.data
        .detail
        .as_deref()
        .filter(|detail| &detail.key == key)
}

/// The content of the pane for `object`.
fn content(view: &View, table: TableId, object: &ObjectKey) -> Element {
    let catalog = view.catalog();
    let scroll_top = view.ui.table(table).scroll_top;
    let detail = detail_of(view, object);
    let kind_name = super::kinds::kind_name(view, object.kind);
    let namespace = object
        .namespace
        .as_deref()
        .map(|namespace| display_safe(namespace).into_owned());
    let eyebrow = match &namespace {
        Some(namespace) => format!("{kind_name} · {namespace}"),
        None => kind_name.clone(),
    };
    let name = display_safe(&object.name).into_owned();
    let close_label = catalog.text(list_keys::PEEK_CLOSE);
    let close_view = view.clone();
    // By list, not by kind: an ExternalSecret of the generic table (custom resources)
    // shows its cells, as its detail is not asked on a selection (`crate::peek`).
    let (badges, sections) = match table {
        TableId::Pods => {
            let row = find_row(&view.frame.pods, object, scroll_top);
            (
                pod_badge(view, row, detail),
                pod_sections(view, object, row, detail),
            )
        }
        TableId::ExternalSecrets => {
            let row = find_row(&view.frame.external_secrets, object, scroll_top);
            (
                eso_badge(view, row),
                eso_sections(view, object, row, detail),
            )
        }
        TableId::Resources => {
            let kind_view = Arc::clone(&view.frame.kind_view);
            let row = find_row(&kind_view.table, object, scroll_top).cloned();
            (
                generic_badges(view, &kind_view, row.as_ref()),
                generic_sections(view, &kind_view, object, row.as_ref()),
            )
        }
    };
    let banner = super::cause::banner(view, object, super::cause::Place::Peek);
    rsx! {
        div { class: "pscroll",
            div { class: "eyebrow",
                {super::palette::object_icon(object)}
                span { class: "ew", title: "{eyebrow}", "{eyebrow}" }
                button {
                    class: "kbd esc",
                    r#type: "button",
                    title: "{close_label}",
                    "aria-label": "{close_label}",
                    onclick: move |_| close_view.update(|ui| chain_click(ui, crate::peek::close)),
                    "esc"
                }
            }
            h2 { class: "pname", title: "{name}", "{name}" }
            div { class: "pbadges", {badges} }
            {banner}
            {sections}
        }
        {actions(view, table, object)}
    }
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

/// The status of a Pod: the detail's when there, else its row's.
fn pod_badge(view: &View, row: Option<&PodRow>, detail: Option<&DetailView>) -> Element {
    let _ = view;
    let status = match detail.map(|detail| &detail.header.status) {
        Some(DetailStatus::Pod {
            status, severity, ..
        }) => Some((status.clone(), *severity)),
        _ => row.map(|row| (row.status.clone(), row.severity)),
    };
    match status {
        Some((status, severity)) => {
            badge(pod_status_tone(&status, severity), &display_safe(&status))
        }
        None => rsx! {},
    }
}

/// The state of an ExternalSecret.
fn eso_badge(view: &View, row: Option<&ExternalSecretRow>) -> Element {
    match row {
        Some(row) => badge(
            super::tables::eso_state_tone(row.state),
            &view.catalog().eso_state(row.state),
        ),
        None => rsx! {},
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

/// The badges of a generic row: the statuses its columns carry with a tone (the sync
/// and health of an Application, the `Ready` of a Certificate and its expiry), else
/// its `Status` cell in the tone of its severity.
pub(crate) fn generic_badges(
    view: &View,
    kind_view: &KindView,
    row: Option<&GenericRow>,
) -> Element {
    let Some(row) = row else {
        return rsx! {};
    };
    let mut badges: Vec<(String, StatusTone, String)> = Vec::new();
    for (index, column) in kind_view.columns.iter().enumerate() {
        let Some(text) = cell_text(view, row.cells.get(index)) else {
            continue;
        };
        let tone = crate::argo::status_tone(&column.name, &text)
            .or_else(|| crate::cert_manager::ready_tone(&column.name, &text));
        if let Some(tone) = tone {
            // A `Ready` condition reads as its state ("Ready", "Not ready"), never as
            // the column name and the raw cell ("Ready True").
            let shown =
                super::why::status_word(view.catalog(), &column.name, &text).unwrap_or(text);
            badges.push((column.name.clone(), tone, shown));
        }
    }
    // A Certificate: its expiry, as its "Pourquoi ?" says it ("Expire dans 4d23h", red
    // under 7 days, as its row and its "Expiring" view).
    if kind_view.kind == Some(kd_api::resources::cert_manager::certificates()) {
        let now = view.frame.now;
        let expires = crate::cert_manager::Columns::of(kind_view).expires(row);
        let tone = crate::cert_manager::Expiry::of(expires, now)
            .tone()
            .unwrap_or(StatusTone::Done);
        badges.push((
            "expiry".to_string(),
            tone,
            super::cert_manager::expiry_text(view.catalog(), expires, now),
        ));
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

/// A titled section with its rule.
fn section(title: String, body: Element) -> Element {
    rsx! {
        div { class: "psec",
            span { "{title}" }
            i {}
        }
        {body}
    }
}

/// The properties: a label and a value per line (values in mono when they are names).
fn properties(view: &View, lines: Vec<(String, String, bool)>) -> Element {
    if lines.is_empty() {
        return rsx! {};
    }
    let title = view.catalog().text(list_keys::PEEK_PROPERTIES);
    section(
        title,
        rsx! {
            dl { class: "pkv",
                for (label , value , mono) in lines {
                    div { key: "{label}", class: "pkv-row",
                        dt { title: "{label}", "{label}" }
                        dd { class: if mono { "mono" } else { "" }, title: "{value}", "{value}" }
                    }
                }
            }
        },
    )
}

/// "06:05 · 2h 41m ago".
fn time_ago(view: &View, at: kd_api::UnixMillis) -> String {
    let catalog = view.catalog();
    catalog.text_with(
        list_keys::PEEK_TIME_AGO,
        &[
            ("time", &catalog.date_time(at, view.frame.now)),
            ("age", &catalog.age(at, view.frame.now)),
        ],
    )
}

/// The containers and the properties of a Pod.
fn pod_sections(
    view: &View,
    object: &ObjectKey,
    row: Option<&PodRow>,
    detail: Option<&DetailView>,
) -> Element {
    let catalog = view.catalog();
    let summary = detail.and_then(|detail| match &detail.summary {
        DetailSummary::Pod(summary) => Some(summary),
        _ => None,
    });
    let containers = match summary {
        Some(summary) => {
            let list: Vec<Element> = summary
                .containers
                .iter()
                .map(|container| container_element(view, object, container))
                .collect();
            rsx! {
                div { class: "pctrs", {list.into_iter()} }
            }
        }
        None => rsx! {
            p { class: "pmuted", {catalog.text(list_keys::PEEK_LOADING)} }
        },
    };
    let mut lines: Vec<(String, String, bool)> = Vec::new();
    let node = summary
        .and_then(|summary| summary.node.clone())
        .or_else(|| row.and_then(|row| row.node.clone()));
    if let Some(node) = node {
        lines.push((
            catalog.text(list_keys::PEEK_NODE),
            display_safe(&node).into_owned(),
            true,
        ));
    }
    if let Some(owner) = detail.and_then(|detail| detail.metadata.owner.as_ref()) {
        lines.push((
            catalog.text(list_keys::PEEK_OWNER),
            display_safe(&format!("{} {}", owner.kind, owner.name)).into_owned(),
            true,
        ));
    }
    if let Some(row) = row {
        lines.push((
            catalog.text(list_keys::PEEK_READY),
            catalog.ready(row.ready),
            true,
        ));
    }
    if let Some(phase) = summary.and_then(|summary| summary.phase.clone()) {
        lines.push((
            catalog.text(list_keys::PEEK_PHASE),
            display_safe(&phase).into_owned(),
            false,
        ));
    }
    let created = detail
        .map(|detail| detail.metadata.created_at)
        .or_else(|| row.map(|row| row.created_at));
    if let Some(created) = created.filter(|at| *at > 0) {
        lines.push((
            catalog.text(list_keys::PEEK_CREATED),
            time_ago(view, created),
            false,
        ));
    }
    let title = catalog.text(keys::DETAIL_CONTAINERS);
    rsx! {
        {section(title, containers)}
        {properties(view, lines)}
    }
}

/// What the linkify helper may know in this render: the kinds of the kind list, and
/// the objects of the index of the host (kept up to date while the peek is open) and of
/// the chain it already holds.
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
                let title = catalog.text_with(
                    list_keys::PEEK_LINK_TITLE,
                    &[("object", &format!("{} {}", key.kind.as_str(), text))],
                );
                let open_view = view.clone();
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
                                    let table = ui.active_table();
                                    chain_click(ui, |ui| open_detail(ui, table, key, DetailTab::Overview))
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

/// One container of a Pod: name, state, restarts, the message of its state.
fn container_element(view: &View, pod: &ObjectKey, container: &ContainerView) -> Element {
    let catalog = view.catalog();
    let name = display_safe(&container.name).into_owned();
    let state = catalog.text(kd_api::catalog::container_state_key(&container.state));
    let (message, tone) = match &container.state {
        ContainerStateView::Waiting { message, reason } => (
            message.clone().or_else(|| reason.clone()),
            if container.restart_count > 0 {
                StatusTone::Critical
            } else {
                StatusTone::Warning
            },
        ),
        ContainerStateView::Running => (
            None,
            if container.ready {
                StatusTone::Good
            } else {
                StatusTone::Warning
            },
        ),
        ContainerStateView::Terminated {
            reason, exit_code, ..
        } => (
            reason
                .as_deref()
                .map(|reason| format!("{reason} ({exit_code})")),
            if *exit_code == 0 {
                StatusTone::Done
            } else {
                StatusTone::Critical
            },
        ),
        ContainerStateView::Unknown => (None, StatusTone::Done),
    };
    let restarts = catalog.text_count(
        keys::DETAIL_RESTARTS,
        u64::from(container.restart_count),
        &[],
    );
    let message = message.map(|message| display_safe(&message).into_owned());
    let tone = tone.css_class();
    rsx! {
        div { key: "{name}", class: "pctr",
            div { class: "top",
                span { class: "mono nm", "{name}" }
                span { class: tone,
                    i {}
                    span { "{state}" }
                }
                span { class: "rs", "{restarts}" }
            }
            if let Some(message) = message {
                {linked_message(view, pod, &message)}
            }
        }
    }
}

/// The properties of an ExternalSecret: its store, the Secret it writes, its last
/// sync and since when it fails.
fn eso_sections(
    view: &View,
    object: &ObjectKey,
    row: Option<&ExternalSecretRow>,
    detail: Option<&DetailView>,
) -> Element {
    let _ = object;
    let catalog = view.catalog();
    let now = view.frame.now;
    let summary = detail.and_then(|detail| match &detail.summary {
        DetailSummary::ExternalSecret(summary) => Some(summary),
        _ => None,
    });
    let mut lines: Vec<(String, String, bool)> = Vec::new();
    if let Some(row) = row {
        lines.push((
            catalog.text(list_keys::PEEK_STORE),
            display_safe(&format!("{} {}", row.store.kind, row.store.name)).into_owned(),
            true,
        ));
    }
    if let Some(summary) = summary.filter(|summary| !summary.target_secret.is_empty()) {
        lines.push((
            Kind::Secret.as_str().to_string(),
            display_safe(&summary.target_secret).into_owned(),
            true,
        ));
    }
    if let Some(row) = row {
        lines.push((
            catalog.text(list_keys::PEEK_LAST_SYNC),
            catalog.last_success(row.last_success_at, now),
            false,
        ));
        if let Some(since) = row.failing_since {
            lines.push((
                catalog.text(list_keys::PEEK_FAILING_SINCE),
                time_ago(view, since),
                false,
            ));
        }
    }
    if let Some(created) = detail
        .map(|detail| detail.metadata.created_at)
        .filter(|at| *at > 0)
    {
        lines.push((
            catalog.text(list_keys::PEEK_CREATED),
            time_ago(view, created),
            false,
        ));
    }
    properties(view, lines)
}

/// The properties of a row of a generic table: the cells of its columns (the name and
/// the namespace are above), or the summary lines its kind's hook gave when the app
/// already holds its detail (the click on an Argo CD or cert-manager row asks for it).
fn generic_sections(
    view: &View,
    kind_view: &KindView,
    object: &ObjectKey,
    row: Option<&GenericRow>,
) -> Element {
    let catalog = view.catalog();
    let mut lines: Vec<(String, String, bool)> = Vec::new();
    // The summary lines of the hook of the kind, once the app holds them (a click on an
    // Argo CD or cert-manager row asks for them); the cells of the row until then.
    if let Some(DetailSummary::Resource(summary)) =
        detail_of(view, object).map(|detail| &detail.summary)
        && !summary.fields.is_empty()
    {
        for field in &summary.fields {
            let label = catalog.text(&field.label);
            if lines.iter().any(|(existing, _, _)| *existing == label) {
                continue;
            }
            lines.push((label, display_safe(&field.value).into_owned(), false));
        }
        return properties(view, lines);
    }
    if let Some(row) = row {
        let shown = if view.ui.kinds.all_columns {
            kind_view.columns.len()
        } else {
            kind_view.primary_columns.min(kind_view.columns.len())
        };
        for (index, column) in kind_view.columns.iter().enumerate().take(shown).skip(1) {
            if let Some(text) = cell_text(view, row.cells.get(index)) {
                lines.push((display_safe(&column.name).into_owned(), text, false));
            }
        }
    }
    properties(view, lines)
}

/// The actions row: "Open ↵", "Logs l" and "Shell s" for a Pod, "⋯" with "Copy chain
/// y" where a chain applies.
fn actions(view: &View, table: TableId, object: &ObjectKey) -> Element {
    let catalog = view.catalog();
    let open = catalog.text(keys::ACTION_OPEN);
    let logs = catalog.text(kd_api::catalog::detail_tab_key(DetailTab::Logs));
    let more = catalog.text(list_keys::PEEK_MORE);
    let copy = catalog.text(keys::ACTION_COPY_CHAIN);
    let pod = object.kind == Kind::Pod;
    let chain = view.ui.screen.has_chain();
    let open_view = view.clone();
    let logs_view = view.clone();
    let menu_view = view.clone();
    let copy_view = view.clone();
    let open_key = object.clone();
    let logs_key = object.clone();
    let copy_key = object.clone();
    let shell = pod.then(|| super::protected::exec_button(view, object, keys::EXEC_ACTION));
    let menu_open = view.ui.peek.menu;
    rsx! {
        div { class: "pactions",
            button {
                class: "btn primary",
                r#type: "button",
                onclick: move |_| {
                    let key = open_key.clone();
                    open_view
                        .update(move |ui| {
                            chain_click(ui, |ui| open_detail(ui, table, key, DetailTab::Overview))
                        })
                },
                "{open}"
                span { class: "kbd", "↵" }
            }
            if pod {
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| {
                        let key = logs_key.clone();
                        logs_view
                            .update(move |ui| {
                                chain_click(ui, |ui| open_detail(ui, table, key, DetailTab::Logs))
                            })
                    },
                    "{logs}"
                    span { class: "kbd", "l" }
                }
            }
            {shell}
            if chain {
                div { class: "pmore",
                    button {
                        class: "icon-btn",
                        r#type: "button",
                        title: "{more}",
                        "aria-label": "{more}",
                        "aria-expanded": if menu_open { "true" } else { "false" },
                        onclick: move |_| {
                            menu_view
                                .update(|ui| {
                                    ui.peek.menu = !ui.peek.menu;
                                    Vec::new()
                                })
                        },
                        {icons::more(16)}
                    }
                    if menu_open {
                        div { class: "pmenu", role: "menu",
                            button {
                                class: "pmenu-item",
                                r#type: "button",
                                role: "menuitem",
                                onclick: move |_| {
                                    let key = copy_key.clone();
                                    copy_view
                                        .update(move |ui| {
                                            ui.peek.menu = false;
                                            let mut effects = Vec::new();
                                            if !ui.chain_visible() {
                                                effects = toggle_chain(ui, table, key.clone());
                                            }
                                            ui.chain_copy_pending = Some(key);
                                            effects
                                        })
                                },
                                {icons::copy(14)}
                                "{copy}"
                                span { class: "kbd", "y" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The chain view of the pane: the back button, then the shared "Why?"
/// ([`super::why`]): the chain of a Pod or an ExternalSecret, the "Why?" of an
/// Application or a Certificate.
fn chain_body(view: &View) -> Element {
    let catalog = view.catalog();
    let back = catalog.text(list_keys::PEEK_BACK);
    let back_view = view.clone();
    rsx! {
        div { class: "ptop",
            button {
                class: "btn ghost small back",
                r#type: "button",
                onclick: move |_| back_view.update(|ui| chain_click(ui, crate::keys::close_chain)),
                {icons::arrow_left(14)}
                "{back}"
            }
            span { class: "kbd", "w" }
        }
        div { class: "pchain", {super::why::pane(view)} }
    }
}
