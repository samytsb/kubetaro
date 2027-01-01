//! The table screens: screen 2, the Pods table,
//! and the ExternalSecrets table of the ESO view ([`super::eso`]).
//!
//! Both share one virtualized table: the UI renders only the window of rows around the
//! scroll position, sliced synchronously from the published view
//! ([`kd_api::view::TableSnapshot::window`]), with 34 px rows under a 27 px header and
//! two spacer elements that give the scroll area its full height. Filter, saved view,
//! sort, freeze and reorder are computed by the core; the UI sends commands and shows
//! the published result. The columns are as wide as what they hold (the rows drawn);
//! a narrower table (a small window) gives up columns by priority before it
//! cuts a value, and cuts the names last ([`crate::table::fit_columns`]).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::detail::DetailTab;
use kd_api::rows::{EsoSyncState, ExternalSecretRow, PodRow};
use kd_api::usage::Resource;
use kd_api::view::{HasKey, SortColumn, TableId, TableSnapshot};
use kd_api::{Command, Freshness, Kind};
use kd_catalog::{EXTERNAL_SECRETS_COLUMNS, PODS_COLUMNS, keys};

use super::lists::{EmptyList, empty_list, ghost_rows, unread};
use super::usage::{self, Top};
use super::{View, checks, focus_table, group, icons, row_menu};
use crate::checks::RowPress;
use crate::issues::Unread;
use crate::keys::{Effect, note_row_click, open_detail};
use crate::row_menu::RowMenu;
use crate::shortcuts::Stroke;
use crate::source::Frame;
use crate::state::{Region, Screen};
use crate::table::{
    CELL_FONT_SIZE, ESO_HISTORY_WIDTH, Fit, Give, ListTotals, StaleScopes, StatusTone, Track, Want,
    age_width, cell_width, columns_width, fit_columns_hiding, header_width, is_long_status,
    list_key, list_totals, name_room, name_want, next_sort, pod_status_tone, row_window,
    sort_arrow, status_width, with_side_tracks,
};
use crate::text::{Face, display_safe, middle_fit};

/// What differs between the tables.
pub trait TableKind: 'static {
    /// The row type.
    type Row: HasKey + Clone + 'static;
    /// The table.
    const TABLE: TableId;
    /// The screen of the list (its column chooser, [`crate::columns`]).
    const SCREEN: Screen;
    /// The kind of its rows.
    const KIND: Kind;
    /// Its columns, in display order.
    const COLUMNS: &'static [SortColumn];
    /// The counted catalog key of "n Pods".
    const COUNT_KEY: &'static str;
    /// The catalog key of the empty state.
    const EMPTY_KEY: &'static str;
    /// The catalog key of a last column that is not sortable, after [`TableKind::COLUMNS`]
    /// (the "24 h" column of the ESO table).
    const EXTRA_COLUMN_KEY: Option<&'static str> = None;
    /// The columns, the extra one last, as they share the width.
    const TRACKS: &'static [Track];
    /// How the table gives room when it gets narrower.
    const GIVES: &'static [Give];
    /// How many of the first [`TableKind::GIVES`] apply as soon as the wanted widths do
    /// not fit (the others only when much more room is missing,
    /// [`crate::table::fit_columns`]).
    const EARLY_GIVES: usize;

    /// Whether the table has `column` now: CPU and memory come with the first reading of
    /// metrics-server.
    fn has(_frame: &Frame, _column: SortColumn) -> bool {
        true
    }

    /// The published view of this table in a frame.
    fn snapshot(frame: &Frame) -> &Arc<TableSnapshot<Self::Row>>;
    /// Whether a column holds numbers (right aligned).
    fn is_numeric(column: SortColumn) -> bool;
    /// The status text of a row, watched for the status wash.
    fn status_of(row: &Self::Row) -> &str;
    /// The row was deleted while the order is frozen.
    fn is_deleted(row: &Self::Row) -> bool;
    /// Widens `wants` (one per column, the name first, measured apart) for the values of
    /// `row`, as [`TableKind::cells`] draws them.
    fn measure(view: &View, row: &Self::Row, wants: &mut [Want]);
    /// The cells of a row (only the columns `fit` shows). A click on the name calls `open`
    /// (the detail view of the row).
    fn cells(view: &View, row: &Self::Row, fit: &Fit, open: OpenRow) -> Element;
}

/// Opens the detail of a row: a click on its name (mouse navigation).
pub type OpenRow = Rc<dyn Fn()>;

/// The first cell of a row: the dot of its state, if it has one, then its name, cut in its
/// middle when the column is `width` px wide. The name is a link to the detail view (the
/// click does not reach the row, which would only select it). With a modifier the click is
/// for the row, which checks it.
pub(super) fn name_cell(
    name: &str,
    tone: Option<StatusTone>,
    width: f64,
    open: OpenRow,
) -> Element {
    let short = middle_fit(name, name_room(width), CELL_FONT_SIZE, Face::Strong);
    let tone = tone.map(StatusTone::code);
    rsx! {
        div { class: "cell id", role: "gridcell", title: "{name}",
            if let Some(tone) = tone {
                i { class: "d0 {tone}", "aria-hidden": "true" }
            }
            span {
                class: "open",
                onclick: move |event: MouseEvent| {
                    if RowPress::with(event.modifiers()).checks() {
                        return;
                    }
                    event.stop_propagation();
                    open();
                },
                "{short}"
            }
        }
    }
}

/// A cell that says a state: a word in the colour of its tone, whole whatever its length, at
/// the end of its column when it is `numeric` (the date a Certificate expires).
pub(super) fn status_cell(text: &str, tone: StatusTone, numeric: bool) -> Element {
    let mut class = String::from(tone.css_class());
    if is_long_status(text) {
        class.push_str(" lg");
    }
    let cell = if numeric { "cell num" } else { "cell" };
    rsx! {
        div { class: cell, role: "gridcell", title: "{text}",
            span { class: "{class}", span { "{text}" } }
        }
    }
}

/// The Pods table (screen 2).
pub struct PodsTable;

impl TableKind for PodsTable {
    type Row = PodRow;
    const TABLE: TableId = TableId::Pods;
    const SCREEN: Screen = Screen::Pods;
    const KIND: Kind = Kind::Pod;
    const COLUMNS: &'static [SortColumn] = &PODS_COLUMNS;
    const COUNT_KEY: &'static str = keys::TABLE_POD_COUNT;
    const EMPTY_KEY: &'static str = keys::EMPTY_NO_PODS;
    const TRACKS: &'static [Track] = &crate::table::PODS_TRACKS;
    const GIVES: &'static [Give] = &crate::table::PODS_GIVES;
    const EARLY_GIVES: usize = crate::table::PODS_EARLY_GIVES;

    fn snapshot(frame: &Frame) -> &Arc<TableSnapshot<PodRow>> {
        &frame.pods
    }

    fn has(frame: &Frame, column: SortColumn) -> bool {
        crate::columns::pods_have(frame, column)
    }

    fn is_numeric(column: SortColumn) -> bool {
        matches!(
            column,
            SortColumn::Restarts | SortColumn::Cpu | SortColumn::Memory | SortColumn::Age
        )
    }

    fn status_of(row: &PodRow) -> &str {
        &row.status
    }

    fn is_deleted(row: &PodRow) -> bool {
        row.deleted
    }

    fn measure(view: &View, row: &PodRow, wants: &mut [Want]) {
        let catalog = view.catalog();
        let node = match row.node.as_deref() {
            Some(node) => cell_width(node),
            None => cell_width(&catalog.text(keys::TABLE_CELL_EMPTY)),
        };
        let widths = [
            cell_width(row.key.namespace.as_deref().unwrap_or_default()),
            cell_width(&catalog.ready(row.ready)),
            status_width(&row.status),
            cell_width(&catalog.count(u64::from(row.restarts))),
            usage::cell_width(catalog, Resource::Cpu, &row.meters.cpu),
            usage::cell_width(catalog, Resource::Memory, &row.meters.memory),
            node,
            age_width(&catalog.age(row.created_at, view.frame.now)),
        ];
        for (want, width) in wants.iter_mut().skip(1).zip(widths) {
            want.grow(width);
        }
    }

    fn cells(view: &View, row: &PodRow, fit: &Fit, open: OpenRow) -> Element {
        let catalog = view.catalog();
        let shown = |index: usize| fit.shown.get(index).copied().unwrap_or(true);
        let name = display_safe(&row.key.name).into_owned();
        let namespace = display_safe(row.key.namespace.as_deref().unwrap_or_default()).into_owned();
        let ready = catalog.ready(row.ready);
        let ready_class = if row.ready.ready < row.ready.total {
            "cell ready partial"
        } else {
            "cell ready"
        };
        let status = display_safe(&row.status).into_owned();
        let tone = pod_status_tone(&row.status, row.severity);
        let restarts = catalog.count(u64::from(row.restarts));
        let restarts_class = if row.restarts == 0 {
            "cell num z"
        } else {
            "cell num"
        };
        let node = row
            .node
            .as_deref()
            .map(|node| display_safe(node).into_owned())
            .unwrap_or_else(|| catalog.text(keys::TABLE_CELL_EMPTY));
        let age = catalog.age(row.created_at, view.frame.now);
        rsx! {
            {name_cell(&name, Some(tone), fit.first_width, open)}
            if shown(1) {
                div { class: "cell", role: "gridcell", span { "{namespace}" } }
            }
            if shown(2) {
                div { class: ready_class, role: "gridcell", "{ready}" }
            }
            if shown(3) {
                {status_cell(&status, tone, false)}
            }
            if shown(4) {
                div { class: restarts_class, role: "gridcell", "{restarts}" }
            }
            if shown(5) {
                {usage::cell(catalog, Resource::Cpu, &row.meters.cpu, Top::Limit)}
            }
            if shown(6) {
                {usage::cell(catalog, Resource::Memory, &row.meters.memory, Top::Limit)}
            }
            if shown(7) {
                div { class: "cell", role: "gridcell", title: "{node}", span { "{node}" } }
            }
            if shown(8) {
                div { class: "cell num z", role: "gridcell", "{age}" }
            }
        }
    }
}

/// The ExternalSecrets table of the ESO view.
pub struct ExternalSecretsTable;

impl TableKind for ExternalSecretsTable {
    type Row = ExternalSecretRow;
    const TABLE: TableId = TableId::ExternalSecrets;
    const SCREEN: Screen = Screen::ExternalSecrets;
    const KIND: Kind = Kind::ExternalSecret;
    const COLUMNS: &'static [SortColumn] = &EXTERNAL_SECRETS_COLUMNS;
    const COUNT_KEY: &'static str = keys::TABLE_EXTERNAL_SECRET_COUNT;
    const EMPTY_KEY: &'static str = keys::EMPTY_NO_EXTERNAL_SECRETS;
    const EXTRA_COLUMN_KEY: Option<&'static str> = Some(keys::HISTORY_COLUMN);
    const TRACKS: &'static [Track] = &crate::table::ESO_TRACKS;
    const GIVES: &'static [Give] = &crate::table::ESO_GIVES;
    const EARLY_GIVES: usize = crate::table::ESO_EARLY_GIVES;

    fn snapshot(frame: &Frame) -> &Arc<TableSnapshot<ExternalSecretRow>> {
        &frame.external_secrets
    }

    fn is_numeric(column: SortColumn) -> bool {
        matches!(column, SortColumn::LastSuccess)
    }

    fn status_of(row: &ExternalSecretRow) -> &str {
        kd_api::catalog::eso_state_key(row.state)
    }

    fn is_deleted(row: &ExternalSecretRow) -> bool {
        row.deleted
    }

    fn measure(view: &View, row: &ExternalSecretRow, wants: &mut [Want]) {
        let catalog = view.catalog();
        let widths = [
            cell_width(row.key.namespace.as_deref().unwrap_or_default()),
            cell_width(&row.store.name),
            status_width(&catalog.eso_state(row.state)),
            age_width(&catalog.last_success(row.last_success_at, view.frame.now)),
            // The "24 h" strip draws the hours, whatever the row.
            ESO_HISTORY_WIDTH,
        ];
        for (want, width) in wants.iter_mut().skip(1).zip(widths) {
            want.grow(width);
        }
    }

    fn cells(view: &View, row: &ExternalSecretRow, fit: &Fit, open: OpenRow) -> Element {
        let catalog = view.catalog();
        let shown = |index: usize| fit.shown.get(index).copied().unwrap_or(true);
        let name = display_safe(&row.key.name).into_owned();
        let namespace = display_safe(row.key.namespace.as_deref().unwrap_or_default()).into_owned();
        let store = display_safe(&row.store.name).into_owned();
        let state = catalog.eso_state(row.state);
        let tone = eso_state_tone(row.state);
        let last_success = catalog.last_success(row.last_success_at, view.frame.now);
        rsx! {
            {name_cell(&name, Some(tone), fit.first_width, open)}
            if shown(1) {
                div { class: "cell", role: "gridcell", span { "{namespace}" } }
            }
            if shown(2) {
                div { class: "cell", role: "gridcell", span { "{store}" } }
            }
            if shown(3) {
                {status_cell(&state, tone, false)}
            }
            if shown(4) {
                div { class: "cell num z", role: "gridcell", "{last_success}" }
            }
            if shown(5) {
                {super::eso_history::history_cell(view, &row.key)}
            }
        }
    }
}

/// The tone of an ExternalSecret state.
pub fn eso_state_tone(state: EsoSyncState) -> StatusTone {
    match state {
        EsoSyncState::Failing => StatusTone::Critical,
        EsoSyncState::Late => StatusTone::Warning,
        EsoSyncState::Synced => StatusTone::Good,
        EsoSyncState::Unknown => StatusTone::Done,
    }
}

/// Screen 2: the Pods page.
pub fn pods_screen(view: &View) -> Element {
    table_page::<PodsTable>(view)
}

/// A list page (the main bar above it carries the title, the count and the saved
/// views): the freshness header and the access lines when they apply, the filter row,
/// then the table, edge to edge.
pub fn table_page<T: TableKind>(view: &View) -> Element {
    rsx! {
        main { class: "center list on-slab",
            {freshness_header::<T>(view)}
            {super::banner::access(view, T::TABLE)}
            {filter_row::<T>(view)}
            {table::<T>(view)}
        }
    }
}

/// Keys that do the same thing, then the catalog key of what they do.
pub type KeyHint = (&'static [Stroke], &'static str);

/// A row of key hints: the keycaps of each hint side by side, then its label from the
/// catalog. The context picker draws its footer hints with it (the lists have none:
/// their keys are on their buttons and in the shortcuts sheet).
pub fn key_hints(view: &View, hints: &[KeyHint]) -> Element {
    let catalog = view.catalog();
    let hints: Vec<(Vec<String>, String)> = hints
        .iter()
        .map(|(strokes, label)| {
            let caps = strokes.iter().map(|stroke| view.cap(*stroke)).collect();
            (caps, catalog.text(label))
        })
        .collect();
    rsx! {
        div { class: "hints",
            for (index , (keycaps , label)) in hints.into_iter().enumerate() {
                span { key: "{index}",
                    for keycap in keycaps.iter() {
                        span { class: "kbd", "{keycap}" }
                    }
                    "{label}"
                }
            }
        }
    }
}

/// The freshness header, shown while the list streams in or while cached data is
/// shown: "état du 13/11 18:31 · Chargement des Pods · 12 000 / ~50 000", with a 2 px
/// progress bar. Cached rows stay at full intensity. A list that failed from the start says only
/// that it could not be read.
pub fn freshness_header<T: TableKind>(view: &View) -> Element {
    let catalog = view.catalog();
    let snapshot = T::snapshot(&view.frame);
    let failed = crate::live::failed_source(view.data.issues.as_deref(), T::KIND, snapshot);
    if let Some(source) = failed {
        let unread = Unread {
            source: Some(source),
            refused: false,
        };
        let text = crate::issues::not_read(catalog, &[unread]);
        return rsx! {
            div { class: "fresh", role: "status",
                {icons::alert_circle(14)}
                span { "{text}" }
            }
        };
    }
    let loading = list_totals(&view.frame.status, T::KIND).filter(|totals| !totals.done);
    let cached_at = snapshot
        .sections
        .iter()
        .filter_map(|section| match section.freshness {
            Freshness::Cache { at } => Some(at),
            _ => None,
        })
        .min();
    if loading.is_none() && cached_at.is_none() {
        return rsx! {};
    }
    let dated = cached_at.map(|at| {
        catalog.text_with(
            keys::HEADER_STATE_OF,
            &[("datetime", &catalog.date_time(at, view.frame.now))],
        )
    });
    let progress = loading.map(|totals| loading_text(view, T::KIND, totals));
    let separator = if dated.is_some() && progress.is_some() {
        " · "
    } else {
        ""
    };
    let percent = loading.map(|totals| totals.fraction() * 100.0);
    rsx! {
        div { class: "fresh", role: "status",
            if percent.is_some() {
                {icons::sync(14)}
            } else {
                {icons::clock(14)}
            }
            span {
                if let Some(dated) = dated {
                    b { "{dated}" }
                }
                "{separator}"
                if let Some(progress) = progress {
                    span { class: "num", "{progress}" }
                }
            }
            if let Some(percent) = percent {
                div { class: "bar", "aria-hidden": "true",
                    div { class: "fill", width: "{percent:.1}%" }
                }
            }
        }
    }
}

/// "Chargement des Pods · 12 000 / ~50 000".
fn loading_text(view: &View, kind: Kind, totals: ListTotals) -> String {
    let catalog = view.catalog();
    let progress = catalog.list_progress(
        u64::try_from(totals.received).unwrap_or(u64::MAX),
        Some(u64::try_from(totals.expected).unwrap_or(u64::MAX)),
    );
    catalog.text_with(
        keys::TABLE_LOADING,
        &[("kind", catalog.kind_plural(kind)), ("progress", &progress)],
    )
}

/// The filter row of the list ([`super::lists::filter_row`]).
pub fn filter_row<T: TableKind>(view: &View) -> Element {
    let catalog = view.catalog();
    let snapshot = T::snapshot(&view.frame);
    let pending = (snapshot.frozen && snapshot.pending_updates > 0)
        .then(|| catalog.pending_updates(snapshot.pending_updates));
    super::lists::filter_row(
        view,
        super::lists::FilterRow {
            table: T::TABLE,
            namespaced: true,
            view: snapshot.view,
            // "Tri : gravité" under the default sort (the whole order in its
            // tooltip), "Tri : nom ↑" otherwise (from the catalog).
            sort_label: catalog.sort_label_short(snapshot.sort),
            sort_title: catalog.sort_label(snapshot.sort),
            sort: snapshot.sort,
            pending,
        },
    )
}

/// The header row and the virtualized rows.
pub fn table<T: TableKind>(view: &View) -> Element {
    let snapshot = Arc::clone(T::snapshot(&view.frame));
    let table_ui = view.ui.table(T::TABLE).clone();
    let window = row_window(
        snapshot.row_count(),
        table_ui.scroll_top,
        table_ui.viewport_height,
    );
    let fit = fit::<T>(view, &snapshot, window.start, window.len);
    let selected = table_ui.displayed_selection(snapshot.selected.as_ref());
    let checked = table_ui.checks(&snapshot.checks);
    let checking = checked.any();
    // The row of the open menu, among the rows drawn.
    let menu_key = view.ui.row_menu.as_ref().map(|menu| &menu.key);
    let mut menu_index = None;
    let in_block = |index: usize| {
        checking
            && snapshot.rows.get(index).is_some_and(|row| {
                checked.contains(row.key())
                    && !T::is_deleted(row)
                    && selected.as_ref() != Some(row.key())
            })
    };
    let stale = StaleScopes::from_sections(&snapshot.sections);
    let now = Instant::now();
    let mut wash = view.wash.borrow_mut();
    wash.begin_frame();
    let rows: Vec<Element> = snapshot
        .window(window.start, window.len)
        .enumerate()
        .map(|(offset, row)| {
            let index = window.start + offset;
            if menu_key == Some(row.key()) {
                menu_index = Some(index);
            }
            let marks = RowMarks {
                selected: selected.as_ref() == Some(row.key()),
                checked: checking && checked.contains(row.key()),
                joined: in_block(index) && in_block(index + 1),
                stale: stale.contains(row.key().namespace.as_deref()),
                washed: snapshot.highlight_changes
                    && wash.observe(row.key(), T::status_of(row), now),
            };
            row_element::<T>(view, &snapshot, index, row, marks, &fit)
        })
        .collect();
    wash.end_frame();
    drop(wash);
    let menu = row_menu::table_menu(view, T::TABLE, menu_index);
    let check_all = checks::header_box(view, T::TABLE);
    let bar = group::selection_bar(view, T::TABLE);
    let top = window.top_spacer();
    let bottom = window.bottom_spacer();
    let empty = (snapshot.row_count() == 0).then(|| empty_state::<T>(view));
    let unread = unread(view, T::KIND, &snapshot);
    let mut table_handle = view.handles.table;
    let focus_on_mount =
        view.ui.focus == Region::Table && !table_ui.filter_focused && !view.ui.picker.open;
    let restore_top = table_ui.scroll_top;
    let scroll_view = view.clone();
    let resize_view = view.clone();
    let focus_view = view.clone();
    let template = fit.template.clone();
    let extra_shown = fit.shown.get(T::COLUMNS.len()).copied().unwrap_or(true);
    let extra_label = T::EXTRA_COLUMN_KEY
        .filter(|_| extra_shown)
        .map(|key| view.catalog().text(key));
    let headers: Vec<Element> = T::COLUMNS
        .iter()
        .copied()
        .enumerate()
        .filter(|(index, _)| fit.shown.get(*index).copied().unwrap_or(true))
        .map(|(index, column)| {
            let short = fit.short.get(index).copied().unwrap_or(false);
            header_cell::<T>(view, column, short)
        })
        .collect();
    rsx! {
        div { class: if checking { "table checking" } else { "table" },
            // A list that could not be read says why, and nothing else (V1).
            if !unread {
                div {
                    class: "thead grid",
                    role: "row",
                    grid_template_columns: "{template}",
                    {check_all}
                    {headers.into_iter()}
                    if let Some(label) = extra_label {
                        div { class: "th static", role: "columnheader",
                            span { class: "label", title: "{label}", "{label}" }
                        }
                    }
                    div { class: "th static", "aria-hidden": "true" }
                }
            }
            div {
                class: "table-scroll",
                tabindex: "0",
                role: "grid",
                onmounted: move |event| {
                    let element = event.data();
                    table_handle.set(Some(element.clone()));
                    // Back from the detail view (⌘[, Escape) or another screen: a new
                    // element starts at the top, while the rows are drawn for the offset
                    // kept in the state; it scrolls back there (the selected row shows
                    // again), then takes the focus when the list had it.
                    spawn(async move {
                        if restore_top > 0.0 {
                            let _ = element
                                .scroll(
                                    PixelsVector2D::new(0.0, restore_top),
                                    ScrollBehavior::Instant,
                                )
                                .await;
                        }
                        if focus_on_mount {
                            let _ = element.set_focus(true).await;
                        }
                    });
                },
                onscroll: move |event| {
                    on_scroll::<T>(
                        &scroll_view,
                        event.scroll_top(),
                        event.client_height(),
                    )
                },
                onresize: move |event| {
                    // Dioxus 0.7.10 desktop also hands this event to the resize
                    // listener of the window root: it stops here.
                    event.stop_propagation();
                    if let Ok(size) = event.get_content_box_size() {
                        on_resize::<T>(&resize_view, size.width, size.height);
                    }
                },
                onfocus: move |_| {
                    focus_view
                        .update(|ui| {
                            ui.focus = Region::Table;
                            ui.table_mut(T::TABLE).filter_focused = false;
                            Vec::new()
                        })
                },
                {empty}
                div { class: "spacer", height: "{top}px" }
                {rows.into_iter()}
                div { class: "spacer", height: "{bottom}px" }
            }
            {bar}
            {menu}
        }
    }
}

/// The columns laid out for the rows drawn (`len` rows from `start`), without those the
/// user hid ([`crate::columns`]): each as wide as its header and its values, never
/// narrower than it was for the same list (its rows, columns, sort, view, filter,
/// namespace, width and language) while it scrolls.
fn fit<T: TableKind>(
    view: &View,
    snapshot: &TableSnapshot<T::Row>,
    start: usize,
    len: usize,
) -> Fit {
    let catalog = view.catalog();
    let sort = snapshot.sort;
    let mut wants: Vec<Want> = T::COLUMNS
        .iter()
        .map(|column| {
            let sorted = sort_arrow(sort, *column).is_some();
            Want {
                short_header: header_width(short_header(*column), sorted),
                ..Want::new(header_width(&catalog.column(*column), sorted))
            }
        })
        .collect();
    if let Some(key) = T::EXTRA_COLUMN_KEY {
        wants.push(Want::new(header_width(&catalog.text(key), false)));
    }
    if let Some(name) = wants.first_mut() {
        name.value = name_want(
            snapshot
                .window(start, len)
                .map(|row| row.key().name.as_ref()),
        );
    }
    for row in snapshot.window(start, len) {
        T::measure(view, row, &mut wants);
    }
    // The box of the rows takes its track at the start, their "⋮" at the end.
    let width = columns_width(view.ui.table_width(T::TABLE));
    // The columns hidden by hand ([`crate::columns`]): the others share their room.
    let columns = crate::columns::columns(T::SCREEN, &view.frame.kind_view, false);
    let mut hidden = view.ui.columns.hidden(T::SCREEN, &columns);
    for (hidden, column) in hidden.iter_mut().zip(T::COLUMNS) {
        *hidden |= !T::has(&view.frame, *column);
    }
    let list = list_key((
        T::TABLE,
        &hidden,
        snapshot.context_gen,
        sort,
        snapshot.view,
        &snapshot.filter,
        &snapshot.namespace,
        width.to_bits(),
        catalog.locale(),
    ));
    let mut memory = view.handles.columns;
    let wants = memory.write().remember(T::TABLE, list, wants);
    with_side_tracks(fit_columns_hiding(
        T::TRACKS,
        &wants,
        T::GIVES,
        T::EARLY_GIVES,
        width,
        &hidden,
    ))
}

/// How a row is drawn.
#[derive(Debug, Clone, Copy)]
struct RowMarks {
    selected: bool,
    checked: bool,
    /// Checked, as the row under it: they are one block.
    joined: bool,
    stale: bool,
    washed: bool,
}

/// One row.
fn row_element<T: TableKind>(
    view: &View,
    snapshot: &Arc<TableSnapshot<T::Row>>,
    index: usize,
    row: &T::Row,
    marks: RowMarks,
    fit: &Fit,
) -> Element {
    let key = row.key().clone();
    let dom_key = format!(
        "{}/{}",
        key.namespace.as_deref().unwrap_or_default(),
        key.name
    );
    let mut class = String::from("row grid");
    if marks.selected {
        class.push_str(" sel");
    }
    let deleted = T::is_deleted(row);
    if marks.checked && !deleted {
        class.push_str(" checked");
    }
    if marks.joined {
        class.push_str(" joined");
    }
    if marks.stale {
        class.push_str(" stale");
    }
    if deleted {
        class.push_str(" deleted");
    }
    if marks.washed {
        class.push_str(" wash");
    }
    let deleted_title = deleted.then(|| view.catalog().text(keys::TABLE_ROW_DELETED));
    let aria_selected = if marks.selected { "true" } else { "false" };
    let click_view = view.clone();
    let click_snapshot = Arc::clone(snapshot);
    let open_key = key.clone();
    let open_view = view.clone();
    let open: OpenRow = Rc::new(move || {
        let key = open_key.clone();
        open_view.update(move |ui| open_detail(ui, T::TABLE, key, DetailTab::Overview));
    });
    let double_click = Rc::clone(&open);
    let template = fit.template.clone();
    let menu = RowMenu {
        chain: T::SCREEN.has_chain(),
        ..RowMenu::new(key.clone(), T::TABLE)
    };
    let context_menu = menu.clone();
    let context_view = view.clone();
    let more = row_menu::button(view, menu);
    let check = checks::row_box(
        view,
        T::TABLE,
        index,
        &key,
        (!deleted).then_some(marks.checked),
    );
    rsx! {
        div {
            key: "{dom_key}",
            class: "{class}",
            role: "row",
            title: deleted_title,
            grid_template_columns: "{template}",
            "aria-selected": aria_selected,
            oncontextmenu: move |event: MouseEvent| {
                row_menu::open_on_right_click(&context_view, &event, context_menu.clone())
            },
            onclick: move |event: MouseEvent| {
                let press = RowPress::with(event.modifiers());
                if checks::press(&click_view, T::TABLE, index, &key, press) {
                    return;
                }
                let key = key.clone();
                let snapshot = Arc::clone(&click_snapshot);
                click_view
                    .update(move |ui| {
                        let table = snapshot.table;
                        // The detail of the row takes the place of the list (the second click
                        // of a double click lands on it).
                        let mut effects = crate::drawer::click_row(
                            ui,
                            snapshot.as_ref(),
                            index,
                            key.clone(),
                        );
                        note_row_click(ui, table, key);
                        effects.extend(focus_table(ui));
                        effects
                    })
            },
            ondoubleclick: move |event: MouseEvent| {
                if !RowPress::with(event.modifiers()).checks() {
                    double_click();
                }
            },
            {check}
            {T::cells(view, row, fit, open)}
            {more}
        }
    }
}

/// One header cell: a click sorts by this column (SetSort). A `short` header gives up
/// its text for a symbol (its label in the tooltip): the table is narrow.
fn header_cell<T: TableKind>(view: &View, column: SortColumn, short: bool) -> Element {
    let snapshot = T::snapshot(&view.frame);
    let label = view.catalog().column(column);
    let shown = if short {
        short_header(column).to_string()
    } else {
        label.clone()
    };
    let arrow = sort_arrow(snapshot.sort, column);
    let class = header_class(T::is_numeric(column), arrow.is_some());
    let current = snapshot.sort;
    let click_view = view.clone();
    rsx! {
        button {
            key: "{column:?}",
            class: class,
            r#type: "button",
            role: "columnheader",
            onclick: move |_| {
                click_view
                    .update(move |_| {
                        vec![Effect::Send {
                            table: T::TABLE,
                            command: Command::SetSort {
                                table: T::TABLE,
                                sort: next_sort(current, column),
                            },
                        }]
                    })
            },
            span { class: "label", title: "{label}", "{shown}" }
            if let Some(arrow) = arrow {
                span { class: "arrow", "{arrow}" }
            }
        }
    }
}

/// The class of a header: right over the numbers, in the first ink when it sorts.
pub(super) fn header_class(numeric: bool, sorted: bool) -> &'static str {
    match (numeric, sorted) {
        (true, true) => "th num sorted",
        (true, false) => "th num",
        (false, true) => "th sorted",
        (false, false) => "th",
    }
}

/// The symbol a short header shows (a narrow table): `↻` for the restarts.
fn short_header(column: SortColumn) -> &'static str {
    match column {
        SortColumn::Restarts => "↻",
        _ => "·",
    }
}

/// What a table without a row shows: the rows to come while they are read, else why there
/// is none.
fn empty_state<T: TableKind>(view: &View) -> Element {
    let snapshot = T::snapshot(&view.frame);
    // The line over the table says why.
    if unread(view, T::KIND, snapshot) {
        return rsx! {};
    }
    if let Some(totals) = list_totals(&view.frame.status, T::KIND)
        && !totals.done
    {
        return ghost_rows();
    }
    let nothing = view.catalog().text(T::EMPTY_KEY);
    let (filter, namespace) = (&snapshot.filter, &snapshot.namespace);
    let empty = if snapshot.unfiltered_count == 0 {
        EmptyList::nothing(nothing)
    } else {
        EmptyList::of(view, filter, snapshot.view, namespace, nothing)
    };
    empty_list(view, T::TABLE, empty)
}

/// A scroll of the rows: new window, and `ScrollStateChanged` when leaving or reaching
/// the top (a scrolled table freezes the order).
fn on_scroll<T: TableKind>(view: &View, scroll_top: f64, client_height: i32) {
    view.update(|ui| {
        let table = ui.table_mut(T::TABLE);
        table.scroll_top = scroll_top.max(0.0);
        if client_height > 0 {
            table.viewport_height = f64::from(client_height);
        }
        let mut effects = Vec::new();
        let scrolled = table.scroll_top > 0.5;
        if scrolled != table.scrolled_sent {
            table.scrolled_sent = scrolled;
            effects.push(Effect::Send {
                table: T::TABLE,
                command: Command::ScrollStateChanged {
                    table: T::TABLE,
                    scrolled,
                },
            });
        }
        effects
    });
}

/// A new size of the rows area.
fn on_resize<T: TableKind>(view: &View, width: f64, height: f64) {
    view.update(|ui| {
        let table = ui.table_mut(T::TABLE);
        if width > 0.0 {
            table.viewport_width = width;
        }
        if height > 0.0 {
            table.viewport_height = height;
        }
        if width > 0.0 && height > 0.0 {
            table.resized = true;
        }
        Vec::new()
    });
}
