//! The generic table page of one kind (Argo CD Applications and cert-manager
//! Certificates included, with the tones of their state columns): the header comes from
//! the `columnDefinitions` of the server (priority-0 columns by default, the others
//! through the column chooser, [`crate::columns`]), virtualized 34 px rows, the filter
//! row (the namespace token, the saved view token, `/` filter, "Colonnes", sort label),
//! sort on a header click, a click opens the detail drawer (j/k move it, Enter or `d`
//! give it the focus), and
//! the banner of a snapshot with "Rafraîchir". The columns are as wide as what they hold (the rows drawn); a
//! narrower table gives up its IP columns before it cuts a value, then its last columns
//! when much more room is missing than a few pixels, and cuts the names last.
//!
//! Filter, sort, freeze and selection are computed by the core (the host's
//! `KindBrowser`), as for the other tables; the UI sends the same commands with
//! [`TableId::Resources`].

use std::sync::Arc;

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindMode, KindStatus, KindView, ResourceId,
    ResourceKind, WATCH_ROW_LIMIT,
};
use kd_api::rows::Severity;
use kd_api::usage::Resource;
use kd_api::view::{SortColumn, TableId};
use kd_api::{Command, TableSnapshot};
use kd_catalog::kinds::helm::keys as helm_keys;
use kd_catalog::kinds::keys as kind_keys;
use kd_catalog::{keys, sort_arrow as arrow_of};

use crate::checks::RowPress;
use crate::keys::{Effect, note_row_click, open_detail};
use crate::row_menu::RowMenu;
use crate::state::Region;
use crate::table::{
    Fit, Give, NEVER_CUT, StatusTone, Track, Want, cell_width, columns_width, fit_columns,
    header_width, list_key, name_chars_in, name_want, next_sort, row_window, sort_arrow,
    status_width, with_side_tracks,
};
use crate::text::{display_safe, middle_truncate};
use crate::ui::usage::{self, Top};
use crate::ui::{View, checks, focus_table, group, icons, row_menu};

const TABLE: TableId = TableId::Resources;

/// One shown column: a column of the server, or the namespace of the key.
#[derive(Debug, Clone, PartialEq)]
enum Shown {
    /// The column of the server at this index of [`KindView::columns`].
    Server(usize, ColumnDef),
    /// The namespace (namespaced kinds, every namespace).
    Namespace,
    /// The CPU or the memory used (the Nodes, once metrics-server was read).
    Usage(Resource),
}

/// The sort column of a resource.
fn usage_sort(resource: Resource) -> SortColumn {
    match resource {
        Resource::Cpu => SortColumn::Cpu,
        Resource::Memory => SortColumn::Memory,
    }
}

/// The list page of `kind` (any kind of the generic browser): the main bar above it
/// carries the title, the count and the saved views.
pub fn list_page(view: &View, kind: ResourceId) -> Element {
    let catalog = view.catalog();
    let resource = view.frame.kinds.get(kind).cloned();
    let kind_view = Arc::clone(&view.frame.kind_view);
    let open = kind_view.kind == Some(kind);
    rsx! {
        main { class: "center list kinds",
            if open {
                {banner(view, &kind_view, resource.as_ref())}
                {table_bar(view, &kind_view, resource.as_ref())}
                {table(view, &kind_view, resource.as_ref())}
            } else {
                div { class: "fresh", role: "status",
                    {icons::sync(14)}
                    span { {catalog.text_with(kind_keys::LOADING, &[("count", "0")])} }
                }
            }
        }
    }
}

/// The line over the table: loading, snapshot with "Rafraîchir", 406 fallback,
/// limited view, failure, offline.
pub(in crate::ui) fn banner(
    view: &View,
    kind_view: &KindView,
    resource: Option<&ResourceKind>,
) -> Element {
    let catalog = view.catalog();
    // The releases of Helm are read from the Secrets: the permission is theirs.
    let releases = resource.is_some_and(|resource| kd_api::helm::is_release(resource.kind));
    let plural = match resource {
        Some(_) if releases => "secrets",
        Some(resource) => resource.plural.as_str(),
        None => "",
    };
    let mut lines: Vec<(String, Option<String>)> = Vec::new();
    let mut refresh = false;
    match &kind_view.mode {
        KindMode::Loading { received } => lines.push((
            catalog.text_with(
                kind_keys::LOADING,
                &[("count", &catalog.count(u64::from(*received)))],
            ),
            None,
        )),
        KindMode::Snapshot {
            taken_at,
            truncated,
        } => {
            refresh = true;
            let count = catalog.count(u64::from(kind_view.table.unfiltered_count));
            let limit = catalog.count(u64::try_from(WATCH_ROW_LIMIT).unwrap_or(u64::MAX));
            lines.push((
                catalog.text_with(
                    kind_keys::SNAPSHOT,
                    &[
                        ("count", &count),
                        ("time", &catalog.time(*taken_at)),
                        ("limit", &limit),
                    ],
                ),
                None,
            ));
            if *truncated {
                lines.push((
                    catalog.text_with(kind_keys::SNAPSHOT_TRUNCATED, &[("count", &count)]),
                    None,
                ));
            }
        }
        KindMode::Watching | KindMode::Closed => {}
    }
    if !kind_view.table_format {
        lines.push((catalog.text(kind_keys::FALLBACK), None));
    }
    match &kind_view.status {
        KindStatus::Ok => {}
        KindStatus::Forbidden { verb } => {
            let values = [("verb", verb.as_str()), ("resource", plural)];
            let namespaced = resource.is_some_and(|resource| resource.namespaced);
            let picked = &kind_view.namespace;
            let line = match picked.single() {
                // Refused in every namespace: a namespace picked lists it there.
                _ if namespaced && picked.is_all() => (
                    catalog.text_with(kind_keys::FORBIDDEN_EVERY_NAMESPACE, &values),
                    Some(catalog.text_with(kind_keys::FORBIDDEN_COMMAND_EVERY_NAMESPACE, &values)),
                ),
                // Refused in the namespace picked too.
                Some(namespace) if crate::issues::is_label(namespace) => (
                    catalog.text_with(kind_keys::FORBIDDEN, &values),
                    Some(catalog.text_with(
                        kind_keys::FORBIDDEN_COMMAND_NAMESPACE,
                        &[
                            ("verb", verb.as_str()),
                            ("resource", plural),
                            ("namespace", namespace),
                        ],
                    )),
                ),
                // A cluster-scoped kind, or several namespaces picked (one of them
                // refused it): the plain command.
                _ => (
                    catalog.text_with(kind_keys::FORBIDDEN, &values),
                    Some(catalog.text_with(kind_keys::FORBIDDEN_COMMAND, &values)),
                ),
            };
            lines.push(line);
            if releases && picked.is_all() && kind_view.mode == KindMode::Watching {
                lines.push((catalog.text(helm_keys::FOLLOWED_ONLY), None));
            }
        }
        KindStatus::Offline => lines.push((catalog.text(kind_keys::OFFLINE), None)),
        KindStatus::Failed { code } => lines.push((
            catalog.text_with(kind_keys::FAILED, &[("code", code.as_str())]),
            None,
        )),
    }
    if lines.is_empty() {
        return rsx! {};
    }
    let refresh_label = catalog.text(kind_keys::REFRESH);
    let refresh_view = view.clone();
    rsx! {
        div { class: "fresh kind-banner", role: "status",
            {icons::sync(14)}
            for (index , (text , command)) in lines.into_iter().enumerate() {
                span { key: "{index}",
                    "{text}"
                    if let Some(command) = command {
                        code { class: "mono", " {command}" }
                    }
                }
            }
            if refresh {
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| {
                        refresh_view
                            .update(|_| {
                                vec![Effect::Send {
                                    table: TABLE,
                                    command: Command::Refresh,
                                }]
                            })
                    },
                    "{refresh_label}"
                }
            }
        }
    }
}

/// The columns shown, in order: the name, the namespace (unless one namespace alone is
/// picked), then the columns of the server the column chooser shows
/// ([`crate::columns`]: those of priority 0 by default), with the CPU and the memory of a
/// Node before its age.
fn shown_columns(view: &View, kind_view: &KindView, resource: Option<&ResourceKind>) -> Vec<Shown> {
    let chosen = &view.ui.columns;
    let mut shown: Vec<Shown> = kind_view
        .columns
        .iter()
        .enumerate()
        .filter(|(index, _)| chosen.server_shown(kind_view, *index))
        .map(|(index, column)| Shown::Server(index, column.clone()))
        .collect();
    if crate::columns::usage_columns(&view.frame, kind_view) {
        let place = crate::columns::usage_place(kind_view);
        let at = shown
            .iter()
            .position(|column| matches!(column, Shown::Server(index, _) if *index >= place))
            .unwrap_or(shown.len());
        let usage = Resource::ALL
            .into_iter()
            .filter(|resource| chosen.usage_shown(kind_view, usage_sort(*resource)))
            .map(Shown::Usage);
        shown.splice(at..at, usage);
    }
    let namespaced = resource.is_some_and(|resource| resource.namespaced);
    if crate::columns::namespace_column(kind_view, namespaced) && chosen.namespace_shown(kind_view)
    {
        let at = usize::from(!shown.is_empty());
        shown.insert(at, Shown::Namespace);
    }
    shown
}

/// What makes the shown columns another set for the memory of their widths: the
/// columns they sort by.
fn shown_ids(shown: &[Shown]) -> Vec<SortColumn> {
    shown.iter().map(sort_column).collect()
}

/// The column of the core a header sorts by.
fn sort_column(column: &Shown) -> SortColumn {
    match column {
        Shown::Namespace => SortColumn::Namespace,
        Shown::Usage(resource) => usage_sort(*resource),
        Shown::Server(index, _) => SortColumn::Cell(u16::try_from(*index).unwrap_or(u16::MAX)),
    }
}

/// Whether the cells of a column are drawn with a status dot (the sync and health of
/// an Application, the `Ready` of cert-manager).
fn has_dot(column: &str) -> bool {
    crate::argo::status_tone(column, "").is_some()
        || crate::cert_manager::ready_tone(column, "True").is_some()
}

/// The tracks of the shown columns: how narrow their values may be cut (the name the
/// widest; a status, a time or a number never: the column goes away instead; never past
/// a header, [`crate::table::fit_columns`]) and their share of the room to spare (the
/// name the largest, a number the smallest).
fn tracks(shown: &[Shown]) -> Vec<Track> {
    shown
        .iter()
        .enumerate()
        .map(|(index, column)| match (index, column) {
            (0, _) => Track::flexible(180.0, 2.2),
            (_, Shown::Namespace) => Track::flexible(96.0, 0.8),
            (_, Shown::Usage(_)) => Track::fixed(NEVER_CUT),
            (_, Shown::Server(_, def)) if is_numeric(def) => Track::flexible(NEVER_CUT, 0.6),
            (_, Shown::Server(_, def)) if has_dot(&def.name) => Track::flexible(NEVER_CUT, 0.8),
            (_, Shown::Server(..)) => Track::flexible(80.0, 1.0),
        })
        .collect()
}

/// Whether a column holds addresses (`Cluster-IP`, `External-IP`, `Pod IP`...).
fn is_ip(column: &Shown) -> bool {
    matches!(column, Shown::Server(_, def) if def.name.to_ascii_uppercase().contains("IP"))
}

/// How a narrower generic table gives room: its IP columns first, then its columns from
/// the right (never the name).
fn gives(shown: &[Shown]) -> Vec<Give> {
    let ips = (1..shown.len()).filter(|index| is_ip(&shown[*index]));
    let others = (1..shown.len())
        .rev()
        .filter(|index| !is_ip(&shown[*index]));
    ips.chain(others).map(Give::Drop).collect()
}

/// The columns of the table laid out in `width` px for what they want (one [`Want`] per
/// shown column): its IP columns give way as soon as a value would be cut, its last
/// columns when much more room is missing ([`fit_columns`]).
fn fit(shown: &[Shown], wants: &[Want], width: f64) -> Fit {
    let early = shown.iter().skip(1).filter(|column| is_ip(column)).count();
    fit_columns(&tracks(shown), wants, &gives(shown), early, width)
}

/// What the shown columns want for the rows drawn (`len` rows from `start`), never less
/// than for the same list (its kind, columns, rows, sort, view, filter, namespace, width
/// and language) while it scrolls.
fn wants(
    view: &View,
    kind_view: &KindView,
    shown: &[Shown],
    start: usize,
    len: usize,
) -> Vec<Want> {
    let snapshot = &kind_view.table;
    let now = view.frame.now;
    let empty = view.catalog().text(keys::TABLE_CELL_EMPTY);
    let mut wants: Vec<Want> = shown
        .iter()
        .map(|column| {
            let (label, sort_column, _) = header_label(view, column);
            Want::new(header_width(
                &label,
                sort_arrow(snapshot.sort, sort_column).is_some(),
            ))
        })
        .collect();
    // The dot of a row with a tone takes room before its name.
    if let Some(name) = wants.first_mut() {
        name.value = name_want(snapshot.window(start, len).map(|row| {
            row.key.name.chars().count() + if name_tone(row).is_some() { 3 } else { 0 }
        }));
    }
    for row in snapshot.window(start, len) {
        for (column, want) in shown.iter().zip(wants.iter_mut()).skip(1) {
            if let Shown::Usage(resource) = column {
                let meter = row.meters.of(*resource);
                want.grow(usage::cell_width(view.catalog(), *resource, meter));
                continue;
            }
            let (text, tone) = cell_value(view, kind_view, column, row, &empty, now);
            want.grow(if tone.is_some() {
                status_width(&text)
            } else {
                cell_width(&text)
            });
        }
    }
    let width = view.ui.table_width(TABLE);
    let list = list_key((
        kind_view.kind,
        shown_ids(shown),
        snapshot.context_gen,
        snapshot.sort,
        snapshot.view,
        &snapshot.filter,
        &snapshot.namespace,
        width.to_bits(),
        view.catalog().locale(),
    ));
    let mut memory = view.handles.columns;
    memory.write().remember(TABLE, list, wants)
}

/// The text of the cell of `row` in `column`, and the tone it is drawn with: the sync
/// and health statuses of Argo CD Applications, the `Ready` states of cert-manager (and
/// of the CRDs that print `True` or `False`) and the expiry of a Certificate that comes
/// close, like the states of the ESO table.
fn cell_value(
    view: &View,
    kind_view: &KindView,
    column: &Shown,
    row: &GenericRow,
    empty: &str,
    now: kd_api::UnixMillis,
) -> (String, Option<StatusTone>) {
    match column {
        Shown::Namespace => (
            display_safe(row.key.namespace.as_deref().unwrap_or_default()).into_owned(),
            None,
        ),
        // Drawn with its bar ([`usage::cell`]).
        Shown::Usage(_) => (String::new(), None),
        Shown::Server(index, def) => {
            let text = cell_text(view, row.cells.get(*index), empty, now);
            let tone = crate::argo::status_tone(&def.name, &text)
                .or_else(|| crate::cert_manager::ready_tone(&def.name, &text))
                .or_else(|| expiry_tone(kind_view, def, row.cells.get(*index), now))
                .filter(|_| !text.is_empty());
            (text, tone)
        }
    }
}

/// The tone of the dot before the name of a row (its severity), none when healthy.
fn name_tone(row: &GenericRow) -> Option<StatusTone> {
    match row.severity {
        Severity::Failing => Some(StatusTone::Critical),
        Severity::Warning => Some(StatusTone::Warning),
        Severity::Progressing => Some(StatusTone::Progress),
        Severity::Healthy | Severity::Unknown => None,
    }
}

fn is_numeric(column: &ColumnDef) -> bool {
    matches!(
        column.column_type,
        ColumnType::Integer | ColumnType::Number | ColumnType::Date
    )
}

/// The filter row of the table ([`crate::ui::lists::filter_row`]).
pub(in crate::ui) fn table_bar(
    view: &View,
    kind_view: &KindView,
    resource: Option<&ResourceKind>,
) -> Element {
    let catalog = view.catalog();
    let snapshot = &kind_view.table;
    let sort = snapshot.sort;
    let (sort_label, sort_title) = match sort.column {
        SortColumn::Cell(index) => {
            let name = kind_view
                .columns
                .get(usize::from(index))
                .map_or_else(String::new, |column| column.name.clone());
            let label = format!("{name} {}", arrow_of(sort.direction));
            (label.clone(), label)
        }
        _ => (catalog.sort_label_short(sort), catalog.sort_label(sort)),
    };
    let pending = (snapshot.frozen && snapshot.pending_updates > 0)
        .then(|| catalog.pending_updates(snapshot.pending_updates));
    crate::ui::lists::filter_row(
        view,
        crate::ui::lists::FilterRow {
            table: TABLE,
            namespaced: resource.is_some_and(|resource| resource.namespaced),
            view: snapshot.view,
            sort_label,
            sort_title,
            sort,
            pending,
        },
    )
}

/// The header row and the virtualized rows.
pub(in crate::ui) fn table(
    view: &View,
    kind_view: &Arc<KindView>,
    resource: Option<&ResourceKind>,
) -> Element {
    let catalog = view.catalog();
    let snapshot = &kind_view.table;
    let table_ui = view.ui.table(TABLE).clone();
    let all_shown = shown_columns(view, kind_view, resource);
    let window = row_window(
        snapshot.row_count(),
        table_ui.scroll_top,
        table_ui.viewport_height,
    );
    let wants = wants(view, kind_view, &all_shown, window.start, window.len);
    // The box of the rows takes its track at the start, their "⋮" at the end.
    let fit = with_side_tracks(fit(
        &all_shown,
        &wants,
        columns_width(view.ui.table_width(TABLE)),
    ));
    let shown: Vec<Shown> = all_shown
        .into_iter()
        .enumerate()
        .filter(|(index, _)| fit.shown.get(*index).copied().unwrap_or(true))
        .map(|(_, column)| column)
        .collect();
    let template = fit.template.clone();
    // A row with a tone draws its severity dot before the name: fewer characters fit.
    let name_chars = NameChars {
        plain: name_chars_in(fit.first_width),
        toned: name_chars_in(fit.first_width - NAME_DOT_WIDTH),
    };
    let selected = table_ui.displayed_selection(snapshot.selected.as_ref());
    let checked = table_ui.checks(&snapshot.checks);
    let checking = checked.any();
    // The row of the open menu, among the rows drawn.
    let menu_key = view.ui.row_menu.as_ref().map(|menu| &menu.key);
    let mut menu_index = None;
    let rows: Vec<Element> = snapshot
        .window(window.start, window.len)
        .enumerate()
        .map(|(offset, row)| {
            let index = window.start + offset;
            if menu_key == Some(&row.key) {
                menu_index = Some(index);
            }
            let marks = RowMarks {
                selected: selected.as_ref() == Some(&row.key),
                checked: checking && checked.contains(&row.key),
            };
            row_element(
                view, kind_view, &shown, &template, index, row, marks, name_chars,
            )
        })
        .collect();
    let headers: Vec<Element> = shown
        .iter()
        .map(|column| header_cell(view, snapshot, column))
        .collect();
    let menu = row_menu::table_menu(view, TABLE, menu_index);
    let check_all = checks::header_box(view, TABLE);
    let bar = group::selection_bar(view, TABLE);
    let top = window.top_spacer();
    let bottom = window.bottom_spacer();
    let releases = resource.is_some_and(|resource| kd_api::helm::is_release(resource.kind));
    let empty = (snapshot.row_count() == 0).then(|| {
        if let KindMode::Loading { received } = kind_view.mode {
            catalog.text_with(
                kind_keys::LOADING,
                &[("count", &catalog.count(u64::from(received)))],
            )
        } else if !snapshot.filter.is_empty() {
            catalog.filter_no_result(&snapshot.filter)
        } else if let Some(text) = crate::ui::lists::empty_view_text(view, snapshot.view) {
            text
        } else if let Some(text) =
            crate::ui::lists::empty_namespace_text(catalog, &kind_view.namespace)
        {
            text
        } else if releases {
            catalog.text(helm_keys::EMPTY)
        } else {
            catalog.text(kind_keys::EMPTY)
        }
    });
    // An application Argo CD deploys has no release: nothing is broken.
    let empty_argo = (releases
        && empty.is_some()
        && snapshot.filter.is_empty()
        && snapshot.view == kd_api::view::ListView::All
        && !matches!(kind_view.mode, KindMode::Loading { .. }))
    .then(|| {
        let argo = catalog.text(helm_keys::EMPTY_ARGO);
        let here = view
            .frame
            .kinds
            .get(kd_api::resources::argo::applications())
            .is_some_and(|kind| kind.can_list);
        if here {
            format!("{argo} {}", catalog.text(helm_keys::EMPTY_ARGO_HERE))
        } else {
            argo
        }
    });
    let mut table_handle = view.handles.table;
    let focus_on_mount =
        view.ui.focus == Region::Table && !table_ui.filter_focused && !view.ui.picker.open;
    let restore_top = table_ui.scroll_top;
    let scroll_view = view.clone();
    let resize_view = view.clone();
    let focus_view = view.clone();
    rsx! {
        div { class: if checking { "table checking" } else { "table" },
            div {
                class: "thead grid",
                role: "row",
                grid_template_columns: "{template}",
                {check_all}
                {headers.into_iter()}
                div { class: "th static", "aria-hidden": "true" }
            }
            div {
                class: "table-scroll",
                tabindex: "0",
                role: "grid",
                onmounted: move |event| {
                    let element = event.data();
                    table_handle.set(Some(element.clone()));
                    // A new element starts at the top: back to the offset of the state
                    // (the rows are drawn for it), then the focus when the list had it.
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
                onscroll: move |event| on_scroll(&scroll_view, event.scroll_top(), event.client_height()),
                onresize: move |event| {
                    event.stop_propagation();
                    if let Ok(size) = event.get_content_box_size() {
                        on_resize(&resize_view, size.width, size.height);
                    }
                },
                onfocus: move |_| {
                    focus_view
                        .update(|ui| {
                            ui.focus = Region::Table;
                            ui.table_mut(TABLE).filter_focused = false;
                            Vec::new()
                        })
                },
                if let Some(empty) = empty {
                    div { class: "empty",
                        "{empty}"
                        if let Some(argo) = empty_argo {
                            p { class: "empty-note", "{argo}" }
                        }
                    }
                }
                div { class: "spacer", height: "{top}px" }
                {rows.into_iter()}
                div { class: "spacer", height: "{bottom}px" }
            }
            {bar}
            {menu}
        }
    }
}

/// The header of a column: its label, the column it sorts and whether it holds numbers.
fn header_label(view: &View, column: &Shown) -> (String, SortColumn, bool) {
    let sort = sort_column(column);
    match column {
        Shown::Namespace => (
            view.catalog().text(kind_keys::COLUMN_NAMESPACE),
            sort,
            false,
        ),
        Shown::Usage(_) => (view.catalog().column(sort), sort, true),
        Shown::Server(_, def) => (display_safe(&def.name).into_owned(), sort, is_numeric(def)),
    }
}

/// One header cell: a click sorts by the column.
fn header_cell(view: &View, snapshot: &TableSnapshot<GenericRow>, column: &Shown) -> Element {
    let (label, sort_column, numeric) = header_label(view, column);
    let arrow = sort_arrow(snapshot.sort, sort_column);
    let class = if numeric { "th num" } else { "th" };
    let current = snapshot.sort;
    let click_view = view.clone();
    rsx! {
        button {
            key: "{label}",
            class: class,
            r#type: "button",
            role: "columnheader",
            onclick: move |_| {
                click_view
                    .update(move |_| {
                        vec![Effect::Send {
                            table: TABLE,
                            command: Command::SetSort {
                                table: TABLE,
                                sort: next_sort(current, sort_column),
                            },
                        }]
                    })
            },
            span { class: "label", title: "{label}", "{label}" }
            if let Some(arrow) = arrow {
                span { class: "arrow", "{arrow}" }
            }
        }
    }
}

/// How many mono characters of a name fit in the name column: alone, or after the
/// severity dot of a row with a tone ([`NAME_DOT_WIDTH`]).
#[derive(Debug, Clone, Copy)]
struct NameChars {
    plain: usize,
    toned: usize,
}

/// The width the severity dot takes before a name (7 px and its 8 px margin, `.cell.id >
/// .st` in app.css).
const NAME_DOT_WIDTH: f64 = 15.0;

/// How a row is drawn.
#[derive(Debug, Clone, Copy)]
struct RowMarks {
    /// It is the current row.
    selected: bool,
    /// Its box is checked.
    checked: bool,
}

/// One row.
#[allow(clippy::too_many_arguments)]
fn row_element(
    view: &View,
    kind_view: &Arc<KindView>,
    shown: &[Shown],
    template: &str,
    index: usize,
    row: &GenericRow,
    marks: RowMarks,
    name_chars: NameChars,
) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let empty = catalog.text(keys::TABLE_CELL_EMPTY);
    let key = row.key.clone();
    let dom_key = format!(
        "{}/{}",
        key.namespace.as_deref().unwrap_or_default(),
        key.name
    );
    let mut class = String::from("row grid");
    if marks.selected {
        class.push_str(" sel");
    }
    if marks.checked && !row.deleted {
        class.push_str(" checked");
    }
    if row.deleted {
        class.push_str(" deleted");
    }
    let tone = name_tone(row).map(StatusTone::css_class);
    let name_chars = if tone.is_some() {
        name_chars.toned
    } else {
        name_chars.plain
    };
    let name_view = view.clone();
    let name_key = key.clone();
    let cells: Vec<Element> = shown
        .iter()
        .enumerate()
        .map(|(position, column)| {
            if let Shown::Usage(resource) = column {
                let meter = row.meters.of(*resource);
                return usage::cell(catalog, *resource, meter, Top::Allocatable);
            }
            let (text, status) = cell_value(view, kind_view, column, row, &empty, now);
            let numeric = matches!(column, Shown::Server(_, def) if is_numeric(def));
            let first = position == 0;
            let short = if first {
                middle_truncate(&text, name_chars).into_owned()
            } else {
                text.clone()
            };
            let class = match (first, numeric) {
                (true, _) => "cell id",
                (false, true) => "cell num",
                (false, false) => "cell",
            };
            if first {
                // The name opens the detail (mouse navigation); the click does
                // not reach the row, which would only select it.
                let open_view = name_view.clone();
                let open_key = name_key.clone();
                return rsx! {
                    div { key: "{position}", class: class, title: "{text}",
                        if let Some(tone) = tone {
                            span { class: tone, i {} }
                        }
                        span {
                            class: "open",
                            onclick: move |event: MouseEvent| {
                                // With a modifier the click is for the row, which
                                // checks it.
                                if RowPress::with(event.modifiers()).checks() {
                                    return;
                                }
                                event.stop_propagation();
                                let key = open_key.clone();
                                open_view
                                    .update(move |ui| {
                                        open_detail(ui, TABLE, key, kd_api::detail::DetailTab::Overview)
                                    });
                            },
                            "{short}"
                        }
                    }
                };
            }
            // A status is drawn with its tone ([`cell_value`]).
            if let Some(status) = status {
                let tone = status.css_class();
                return rsx! {
                    div { key: "{position}", class: class, title: "{text}",
                        span { class: tone,
                            i {}
                            span { "{short}" }
                        }
                    }
                };
            }
            rsx! {
                div { key: "{position}", class: class, title: "{text}",
                    span { "{short}" }
                }
            }
        })
        .collect();
    let aria_selected = if marks.selected { "true" } else { "false" };
    let click_view = view.clone();
    let open_view = view.clone();
    let context_view = view.clone();
    let click_snapshot = Arc::clone(kind_view);
    let click_key = key.clone();
    let menu = RowMenu::new(key.clone(), TABLE);
    let context_menu = menu.clone();
    let more = row_menu::button(view, menu);
    let check = checks::row_box(
        view,
        TABLE,
        index,
        &key,
        (!row.deleted).then_some(marks.checked),
    );
    rsx! {
        div {
            key: "{dom_key}",
            class: "{class}",
            role: "row",
            grid_template_columns: "{template}",
            "aria-selected": aria_selected,
            oncontextmenu: move |event: MouseEvent| {
                row_menu::open_on_right_click(&context_view, &event, context_menu.clone())
            },
            onclick: move |event: MouseEvent| {
                let press = RowPress::with(event.modifiers());
                if checks::press(&click_view, TABLE, index, &click_key, press) {
                    return;
                }
                let key = click_key.clone();
                let snapshot = Arc::clone(&click_snapshot);
                click_view
                    .update(move |ui| {
                        // The drawer opens on the row, or follows it (over the list under
                        // 1 280 px); a click asks for its detail at once.
                        let mut effects = crate::drawer::click_row(
                            ui,
                            &snapshot.table,
                            index,
                            key.clone(),
                        );
                        note_row_click(ui, TABLE, key);
                        effects.extend(focus_table(ui));
                        effects
                    })
            },
            ondoubleclick: move |event: MouseEvent| {
                if RowPress::with(event.modifiers()).checks() {
                    return;
                }
                let key = key.clone();
                open_view.update(move |ui| open_detail(ui, TABLE, key, kd_api::detail::DetailTab::Overview))
            },
            {check}
            {cells.into_iter()}
            {more}
        }
    }
}

/// The text of a cell: ages for times, numbers as they are, text sanitized.
fn cell_text(
    view: &View,
    cell: Option<&CellValue>,
    empty: &str,
    now: kd_api::UnixMillis,
) -> String {
    match cell {
        None | Some(CellValue::Empty) => empty.to_string(),
        Some(CellValue::Text(text)) => display_safe(text).into_owned(),
        Some(CellValue::Integer(value)) => value.to_string(),
        Some(CellValue::Number(value)) => format!("{value}"),
        Some(CellValue::Bool(value)) => value.to_string(),
        Some(CellValue::Date(at)) => view.catalog().date_cell(*at, now),
    }
}

/// The tone of the `Expires` cell of a Certificate: red when expired or under 7 days,
/// amber under 30 days, none further.
fn expiry_tone(
    kind_view: &KindView,
    def: &kd_api::resources::ColumnDef,
    cell: Option<&CellValue>,
    now: kd_api::UnixMillis,
) -> Option<StatusTone> {
    use kd_api::resources::cert_manager;
    if kind_view.kind != Some(cert_manager::certificates())
        || !def
            .name
            .eq_ignore_ascii_case(cert_manager::columns::EXPIRES)
    {
        return None;
    }
    let Some(CellValue::Date(at)) = cell else {
        return None;
    };
    crate::cert_manager::Expiry::of(Some(*at), now)
        .tone()
        .filter(|tone| *tone != StatusTone::Good)
}

/// A scroll of the rows.
fn on_scroll(view: &View, scroll_top: f64, client_height: i32) {
    view.update(|ui| {
        let table = ui.table_mut(TABLE);
        table.scroll_top = scroll_top.max(0.0);
        if client_height > 0 {
            table.viewport_height = f64::from(client_height);
        }
        let mut effects = Vec::new();
        let scrolled = table.scroll_top > 0.5;
        if scrolled != table.scrolled_sent {
            table.scrolled_sent = scrolled;
            effects.push(Effect::Send {
                table: TABLE,
                command: Command::ScrollStateChanged {
                    table: TABLE,
                    scrolled,
                },
            });
        }
        effects
    });
}

/// A new size of the rows area.
fn on_resize(view: &View, width: f64, height: f64) {
    view.update(|ui| {
        let table = ui.table_mut(TABLE);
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
