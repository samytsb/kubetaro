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

use std::rc::Rc;
use std::sync::Arc;

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindMode, KindStatus, KindView, ResourceId,
    ResourceKind, WATCH_ROW_LIMIT, argo,
};
use kd_api::rows::Severity;
use kd_api::usage::Resource;
use kd_api::view::{ListView, SortColumn, TableId};
use kd_api::{Command, TableSnapshot};
use kd_catalog::kinds::helm::keys as helm_keys;
use kd_catalog::kinds::keys as kind_keys;
use kd_catalog::{keys, sort_arrow as arrow_of};

use crate::checks::RowPress;
use crate::keys::{Effect, FocusTarget, note_row_click, open_detail};
use crate::row_menu::RowMenu;
use crate::state::Region;
use crate::table::{
    Fit, Give, NEVER_CUT, StatusTone, Track, Want, age_width, cell_width, columns_width,
    fit_columns, header_width, list_key, name_want, next_sort, row_window, sort_arrow,
    status_width, with_side_tracks,
};
use crate::text::display_safe;
use crate::ui::banner::{copied_text, copy_command};
use crate::ui::lists::{EmptyList, empty_list, ghost_rows};
use crate::ui::operate::short_commit;
use crate::ui::tables::{OpenRow, header_class, name_cell, status_cell};
use crate::ui::usage::{self, Top};
use crate::ui::{View, checks, focus_table, group, icons, offline_reason, row_menu, volume_usage};

const TABLE: TableId = TableId::Resources;

/// One shown column: a column of the server, or the namespace of the key.
#[derive(Debug, Clone, PartialEq)]
enum Shown {
    /// The column of the server at this index of [`KindView::columns`], an integer one when
    /// it holds only numbers ([`typed`]).
    Server(usize, ColumnDef),
    /// The namespace (namespaced kinds, every namespace).
    Namespace,
    /// The CPU or the memory used (the Nodes, once metrics-server was read).
    Usage(Resource),
    /// How full the volume is (the claims, once the Prometheus was read).
    Filled,
    /// In how long it is full.
    FullIn,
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
        main { class: "center list kinds on-slab",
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
        // The line of its status alone.
        _ if kind_view.unread() => {}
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
            let (text, command) = line;
            lines.push((text, command.map(|command| with_context(view, command))));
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
    let icon = match (&kind_view.status, &kind_view.mode) {
        (KindStatus::Forbidden { .. }, _) => icons::lock(14),
        (KindStatus::Offline | KindStatus::Failed { .. }, _) => icons::alert_circle(14),
        (KindStatus::Ok, KindMode::Loading { .. }) => icons::sync(14),
        (KindStatus::Ok, KindMode::Snapshot { .. }) => icons::clock(14),
        // The columns the cluster could not give.
        (KindStatus::Ok, _) => icons::alert_circle(14),
    };
    let refresh_label = catalog.text(kind_keys::REFRESH);
    let refresh_view = view.clone();
    let offline = offline_reason(view);
    let dimmed = offline.is_some();
    rsx! {
        div { class: "fresh kind-banner", role: "status",
            {icon}
            for (index , (text , command)) in lines.into_iter().enumerate() {
                Fragment { key: "{index}",
                    span { "{text}" }
                    if let Some(command) = command {
                        {can_i(view, command)}
                    }
                }
            }
            if refresh {
                button {
                    class: "btn small",
                    r#type: "button",
                    title: offline,
                    "aria-disabled": if dimmed { "true" },
                    onclick: move |_| {
                        if dimmed {
                            return;
                        }
                        refresh_view
                            .update(|_| {
                                vec![
                                    Effect::Send {
                                        table: TABLE,
                                        command: Command::Refresh,
                                    },
                                    Effect::Focus(FocusTarget::Table),
                                ]
                            })
                    },
                    "{refresh_label}"
                }
            }
        }
    }
}

/// The command that checks a refused list, on the context it was refused by.
fn with_context(view: &View, command: String) -> String {
    match view.frame.context_name().and_then(kd_api::text::shell_word) {
        Some(context) => format!("{command} --context={context}"),
        None => command,
    }
}

/// The element of the command of a refused list.
const KIND_COMMAND_ID: &str = "kd-kind-command";

/// The command of a refused list, "Copy the command", then the note that it was copied.
fn can_i(view: &View, command: String) -> Element {
    let copy_label = view.catalog().text(keys::ACTION_COPY_COMMAND);
    let copied = copied_text(view, KIND_COMMAND_ID, &command);
    let click_view = view.clone();
    let text = command.clone();
    rsx! {
        // One piece of the strip, which wraps. The note stays out of it: it comes after the
        // click, and would send the button to the next line under the pointer.
        span { class: "can-i",
            code { id: KIND_COMMAND_ID, class: "mono selectable", "{command}" }
            button {
                class: "btn small",
                r#type: "button",
                onclick: move |_| copy_command(&click_view, KIND_COMMAND_ID, &text),
                "{copy_label}"
            }
        }
        if let Some(copied) = copied {
            span { class: "copied", role: "status", "{copied}" }
        }
    }
}

/// The columns shown, in order: the name, the namespace (unless one namespace alone is
/// picked), then the columns of the server the column chooser shows
/// ([`crate::columns`]: those of priority 0 by default), with the CPU and the memory of a
/// Node before its age, and how full the volume of a claim is after its status.
fn shown_columns(view: &View, kind_view: &KindView, resource: Option<&ResourceKind>) -> Vec<Shown> {
    let chosen = &view.ui.columns;
    let mut shown: Vec<Shown> = kind_view
        .columns
        .iter()
        .enumerate()
        .filter(|(index, _)| chosen.server_shown(kind_view, *index))
        .map(|(index, column)| Shown::Server(index, typed(kind_view, index, column)))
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
    let picked = view.ui.prometheus.is_some();
    if crate::columns::volume_columns(kind_view, picked, view.data.volumes.as_ref()) {
        let place = crate::columns::volume_place(kind_view);
        let at = shown
            .iter()
            .position(|column| matches!(column, Shown::Server(index, _) if *index >= place))
            .unwrap_or(shown.len());
        let volumes = [Shown::Filled, Shown::FullIn]
            .into_iter()
            .filter(|column| chosen.usage_shown(kind_view, sort_column(column)));
        shown.splice(at..at, volumes);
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
        Shown::Filled => SortColumn::Filled,
        Shown::FullIn => SortColumn::FullIn,
        Shown::Server(index, _) => SortColumn::Cell(u16::try_from(*index).unwrap_or(u16::MAX)),
    }
}

/// Whether the cells of a column are drawn in the tone of a status (the sync and health of
/// an Application, the `Ready` of cert-manager, the word a row is severe by).
fn has_tone(kind_view: &KindView, column: &str) -> bool {
    crate::argo::status_tone(column, "").is_some()
        || crate::cert_manager::ready_tone(column, "True").is_some()
        || says_severity(kind_view, column)
}

/// Whether `column` holds the word the severity of a row was read from: the phase of a Rollout,
/// the state of an ACME Order or Challenge, the status of the kinds the core reads it of. The
/// "Status" of any other kind may be a sentence.
fn says_severity(kind_view: &KindView, column: &str) -> bool {
    use kd_api::{application_set, argo_rollout, helm, resources::cert_manager};
    const BY_STATUS: [(&str, &str); 7] = [
        ("", "nodes"),
        ("", "namespaces"),
        ("", "persistentvolumes"),
        ("", "persistentvolumeclaims"),
        ("batch", "jobs"),
        (argo::GROUP, application_set::APPLICATION_SETS),
        (helm::GROUP, helm::RELEASES),
    ];
    let is = |name: &str| column.eq_ignore_ascii_case(name);
    let of = |kind: ResourceId| kind_view.kind == Some(kind);
    if is("Status") {
        let mut kinds = BY_STATUS.iter();
        kinds.any(|(group, plural)| of(ResourceId::of(group, plural)))
    } else if is("Phase") {
        of(ResourceId::of(argo::GROUP, argo_rollout::ROLLOUTS))
    } else {
        is("State") && (of(cert_manager::orders()) || of(cert_manager::challenges()))
    }
}

/// The tracks of the shown columns: how narrow their values may be cut (the name the
/// widest; a status, a time or a number never: the column goes away instead; never past
/// a header, [`crate::table::fit_columns`]) and their share of the room to spare (a
/// message and the name the largest, a number the smallest). An Event starts with its
/// type, a word that needs no more than its width.
fn tracks(kind_view: &KindView, shown: &[Shown]) -> Vec<Track> {
    shown
        .iter()
        .enumerate()
        .map(|(index, column)| match (index, column) {
            (0, Shown::Server(_, def)) if !def.name.eq_ignore_ascii_case("Name") => {
                Track::flexible(80.0, 0.0)
            }
            (0, _) => Track::flexible(180.0, 2.2),
            (_, Shown::Namespace) => Track::flexible(96.0, 0.8),
            (_, Shown::Usage(_) | Shown::Filled | Shown::FullIn) => Track::fixed(NEVER_CUT),
            (_, Shown::Server(_, def)) if is_numeric(def) => Track::flexible(NEVER_CUT, 0.6),
            (_, Shown::Server(_, def)) if has_tone(kind_view, &def.name) => {
                Track::flexible(NEVER_CUT, 0.8)
            }
            (_, Shown::Server(_, def)) if def.name.eq_ignore_ascii_case("Message") => {
                Track::flexible(80.0, 4.0)
            }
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
fn fit(kind_view: &KindView, shown: &[Shown], wants: &[Want], width: f64) -> Fit {
    let early = shown.iter().skip(1).filter(|column| is_ip(column)).count();
    fit_columns(
        &tracks(kind_view, shown),
        wants,
        &gives(shown),
        early,
        width,
    )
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
    if let Some((column, want)) = shown.first().zip(wants.first_mut()) {
        let names: Vec<String> = snapshot
            .window(start, len)
            .map(|row| cell_value(view, kind_view, column, row, &empty, now).0)
            .collect();
        want.value = name_want(names.iter().map(String::as_str));
    }
    for row in snapshot.window(start, len) {
        for (column, want) in shown.iter().zip(wants.iter_mut()).skip(1) {
            if let Shown::Usage(resource) = column {
                let meter = row.meters.of(*resource);
                want.grow(usage::cell_width(view.catalog(), *resource, meter));
                continue;
            }
            if *column == Shown::Filled {
                let volume = row.volume.as_ref();
                want.grow(volume_usage::cell_width(view.catalog(), volume));
                continue;
            }
            let (text, tone) = cell_value(view, kind_view, column, row, &empty, now);
            want.grow(if tone.is_some() {
                status_width(&text)
            } else if is_date(column) {
                age_width(&text)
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
/// of the CRDs that print `True` or `False`), the expiry of a Certificate that comes
/// close, and the word a row is severe by ([`says_severity`]), like the states of the ESO
/// table.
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
        // Drawn with its bar ([`usage::cell`], [`volume_usage::cell`]).
        Shown::Usage(_) | Shown::Filled => (String::new(), None),
        Shown::FullIn => (
            crate::volume_words::soon(view.catalog(), row.volume.as_ref()),
            None,
        ),
        Shown::Server(index, def) => {
            let mut text = cell_text(view, row.cells.get(*index), empty, now);
            let tone = crate::argo::status_tone(&def.name, &text)
                .or_else(|| crate::cert_manager::ready_tone(&def.name, &text))
                .or_else(|| expiry_tone(kind_view, def, row.cells.get(*index), now))
                .or_else(|| {
                    let said = says_severity(kind_view, &def.name);
                    said.then(|| name_tone(row)).flatten()
                })
                .filter(|_| !text.is_empty());
            // A commit, whole in the tooltip of the cell.
            if def.name == argo::columns::REVISION {
                text = short_commit(&text).unwrap_or(text);
            }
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

/// The column at `index`, an integer one when every value it holds is a number: the server
/// says "string" of many of them (`Data` of the ConfigMaps, `Available` of the Deployments).
/// A snapshot has more rows than a drawing may walk: its first ones answer for it. Without a
/// value to look at, the columns known to hold numbers do ([`holds_numbers`]). A name is one,
/// also when it is made of digits.
fn typed(kind_view: &KindView, index: usize, column: &ColumnDef) -> ColumnDef {
    let mut column = column.clone();
    if !is_numeric(&column) && column.format != "name" {
        let table = &kind_view.table;
        let mut values = table
            .window(0, WATCH_ROW_LIMIT)
            .filter_map(|row| row.cells.get(index))
            .filter(|cell| !is_unset(cell))
            .peekable();
        let numbers = if values.peek().is_some() {
            values.all(is_number)
        } else {
            holds_numbers(kind_view.kind, &column.name)
        };
        if numbers {
            column.column_type = ColumnType::Integer;
        }
    }
    column
}

/// Whether a cell holds no value: empty, or one of the words the server writes for it.
fn is_unset(cell: &CellValue) -> bool {
    match cell {
        CellValue::Empty => true,
        CellValue::Text(text) => {
            matches!(text.as_str(), "<none>" | "<unset>" | "<unknown>" | "N/A")
        }
        _ => false,
    }
}

fn is_number(cell: &CellValue) -> bool {
    match cell {
        CellValue::Integer(_) | CellValue::Number(_) => true,
        CellValue::Text(text) => text.parse::<i64>().is_ok(),
        _ => false,
    }
}

/// Whether `column` is one of those the API server calls text and fills with numbers: a list
/// without a row has its headers where the first one puts them.
fn holds_numbers(kind: Option<ResourceId>, column: &str) -> bool {
    const NUMBERS: [(&str, &str, &[&str]); 5] = [
        ("apps", "deployments", &["Up-to-date", "Available"]),
        ("", "configmaps", &["Data"]),
        ("", "secrets", &["Data"]),
        ("", "serviceaccounts", &["Secrets"]),
        (
            "autoscaling",
            "horizontalpodautoscalers",
            &["MinPods", "MaxPods", "Replicas"],
        ),
    ];
    NUMBERS.iter().any(|(group, plural, columns)| {
        kind == Some(ResourceId::of(group, plural)) && columns.contains(&column)
    })
}

/// Whether a column holds times, shown as ages.
fn is_date(column: &Shown) -> bool {
    matches!(column, Shown::Server(_, def) if def.column_type == ColumnType::Date)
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
            let label = catalog.text_with(
                keys::TABLE_SORT_BY,
                &[("column", &name), ("arrow", arrow_of(sort.direction))],
            );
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
        kind_view,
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
            row_element(view, kind_view, &shown, &fit, index, row, marks)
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
    let unread = kind_view.unread();
    let empty = (snapshot.row_count() == 0 && !unread).then(|| {
        if matches!(kind_view.mode, KindMode::Loading { .. }) {
            return ghost_rows();
        }
        let nothing = catalog.text(if releases {
            helm_keys::EMPTY
        } else {
            kind_keys::EMPTY
        });
        let (filter, namespace) = (&snapshot.filter, &kind_view.namespace);
        // Read in some namespaces only, it does not know what the others hold.
        let none = snapshot.unfiltered_count == 0 && kind_view.scope.is_all();
        let mut empty = if none {
            EmptyList::nothing(nothing)
        } else {
            EmptyList::of(view, filter, snapshot.view, namespace, nothing)
        };
        // An application Argo CD deploys has no release: nothing is broken.
        if releases && (none || filter.is_empty() && snapshot.view == ListView::All) {
            empty.note = Some(argo_note(view));
        }
        empty_list(view, TABLE, empty)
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
            // A list that could not be read says why, and nothing else (V1).
            if !unread {
                div {
                    class: "thead grid",
                    role: "row",
                    grid_template_columns: "{template}",
                    {check_all}
                    {headers.into_iter()}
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

/// Why the list of releases may be empty while the cluster runs applications: Argo CD
/// deploys them without a release, and where to look when the cluster has it.
fn argo_note(view: &View) -> String {
    let catalog = view.catalog();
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
        Shown::Usage(_) | Shown::Filled | Shown::FullIn => {
            (view.catalog().column(sort), sort, true)
        }
        Shown::Server(_, def) => (display_safe(&def.name).into_owned(), sort, is_numeric(def)),
    }
}

/// One header cell: a click sorts by the column.
fn header_cell(view: &View, snapshot: &TableSnapshot<GenericRow>, column: &Shown) -> Element {
    let (label, sort_column, numeric) = header_label(view, column);
    let arrow = sort_arrow(snapshot.sort, sort_column);
    let class = header_class(numeric, arrow.is_some());
    let current = snapshot.sort;
    let click_view = view.clone();
    rsx! {
        button {
            // Two columns of the server may have one name.
            key: "{sort_column:?}",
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

/// How a row is drawn.
#[derive(Debug, Clone, Copy)]
struct RowMarks {
    /// It is the current row.
    selected: bool,
    /// Its box is checked.
    checked: bool,
}

/// One row.
fn row_element(
    view: &View,
    kind_view: &Arc<KindView>,
    shown: &[Shown],
    fit: &Fit,
    index: usize,
    row: &GenericRow,
    marks: RowMarks,
) -> Element {
    let empty = view.catalog().text(keys::TABLE_CELL_EMPTY);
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
    let template = &fit.template;
    let name_view = view.clone();
    let name_key = key.clone();
    let open: OpenRow = Rc::new(move || {
        let key = name_key.clone();
        name_view
            .update(move |ui| open_detail(ui, TABLE, key, kd_api::detail::DetailTab::Overview));
    });
    let cells: Vec<Element> = shown
        .iter()
        .enumerate()
        .map(|(position, column)| {
            let cell = if position == 0 {
                let name = cell_value(view, kind_view, column, row, &empty, view.frame.now).0;
                name_cell(&name, name_tone(row), fit.first_width, Rc::clone(&open))
            } else {
                value_cell(view, kind_view, column, row, &empty)
            };
            rsx! {
                Fragment { key: "{position}", {cell} }
            }
        })
        .collect();
    let deleted_title = row
        .deleted
        .then(|| view.catalog().text(keys::TABLE_ROW_DELETED));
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
            title: deleted_title,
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
                        // The detail of the row takes the place of the list; a click asks for
                        // it at once.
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

/// A cell after the name: an amount with its bar, a status in its tone ([`cell_value`]),
/// or a text; ages and zeros are quieter than what one reads first.
fn value_cell(
    view: &View,
    kind_view: &KindView,
    column: &Shown,
    row: &GenericRow,
    empty: &str,
) -> Element {
    if let Shown::Usage(resource) = column {
        let meter = row.meters.of(*resource);
        return usage::cell(view.catalog(), *resource, meter, Top::Allocatable);
    }
    match column {
        Shown::Filled => return volume_usage::cell(view.catalog(), row.volume.as_ref()),
        Shown::FullIn => return volume_usage::soon_cell(view.catalog(), row.volume.as_ref()),
        _ => {}
    }
    let (text, tone) = cell_value(view, kind_view, column, row, empty, view.frame.now);
    let (numeric, age) = match column {
        Shown::Server(_, def) => (is_numeric(def), def.column_type == ColumnType::Date),
        _ => (false, false),
    };
    if let Some(tone) = tone {
        return status_cell(&text, tone, numeric);
    }
    let class = match (numeric, age || text == "0") {
        (true, true) => "cell num z",
        (true, false) => "cell num",
        (false, _) => "cell",
    };
    let whole = match column {
        Shown::Server(index, _) => cell_text(view, row.cells.get(*index), empty, view.frame.now),
        _ => text.clone(),
    };
    rsx! {
        div { class: class, role: "gridcell", title: "{whole}",
            span { "{text}" }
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
