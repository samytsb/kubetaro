//! The column chooser of the lists ("Colonnes", `c`), without drawing.
//!
//! Every list with a table has one: the Pods, the External Secrets and each generic
//! kind. It lists the columns of the list in their order, each with a checkbox; the
//! name is always shown, and "Colonnes par défaut" goes back to the columns the list
//! shows at first (every column of the Pods and External Secrets tables; the columns
//! of priority 0 of a generic kind, and its namespace when several namespaces show).
//!
//! The choice is kept per list for the session ([`ColumnsUi`]): it stays across a
//! context switch, and it is not saved in a file. A column a list does not have any more
//! (a kind of another version) is ignored. The table lays out the columns shown only;
//! hiding one gives its room to the others. The search of the list is not changed: it
//! reads every column, shown or not ([`kd_api::search`]).
//!
//! Its keys ([`menu_key`]): ↑ ↓ (or j k) move, Space toggles the row, Enter, Escape and
//! `c` close it; a toggle applies at once.

use std::collections::HashMap;

use kd_api::resources::KindView;
use kd_api::view::SortColumn;
use kd_api::volume_usage::VolumesState;
use kd_catalog::kinds::keys as kind_keys;
use kd_catalog::{Catalog, EXTERNAL_SECRETS_COLUMNS, PODS_COLUMNS, keys};

use crate::keys::{Effect, KeyInput, KeyName, KeyOutcome};
use crate::source::Frame;
use crate::state::{Screen, UiState};
use crate::volume_usage::VolumesData;

/// A column a user can show or hide.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ColumnId {
    /// A column of the Pods or External Secrets table.
    Fixed(SortColumn),
    /// The "24 h" history of the External Secrets table.
    History,
    /// The namespace of a generic kind.
    Namespace,
    /// A column of the server (a generic kind), by its name.
    Server(String),
}

/// One column of a list in the chooser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// Which column.
    pub id: ColumnId,
    /// The list shows it at first.
    pub default: bool,
}

/// Whether `screen` is a list with a column chooser.
pub fn has_chooser(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Pods | Screen::ExternalSecrets | Screen::Kind(_)
    )
}

/// Whether a generic table has a namespace column: a namespaced kind, unless one
/// namespace alone is picked.
pub fn namespace_column(kind_view: &KindView, namespaced: bool) -> bool {
    namespaced && kind_view.namespace.single().is_none()
}

/// Whether the Pods list has `column` now: CPU and memory come with the first reading of
/// metrics-server, a cluster without it never shows two empty columns.
pub fn pods_have(frame: &Frame, column: SortColumn) -> bool {
    !matches!(column, SortColumn::Cpu | SortColumn::Memory) || frame.usage.measures_pods()
}

/// Whether the table of `kind_view` has the columns of CPU and memory: the Nodes, once
/// metrics-server was read.
pub fn usage_columns(frame: &Frame, kind_view: &KindView) -> bool {
    frame.usage.measures_nodes()
        && kind_view
            .kind
            .and_then(|kind| frame.kinds.get(kind))
            .is_some_and(|kind| kind.group.is_empty() && kind.plural == "nodes")
}

/// Whether the table of `kind_view` has the columns of how full the volumes are: the claims, once
/// a Prometheus is `picked` and answered, unless it measures no volume at all (M19, M20).
pub fn volume_columns(kind_view: &KindView, picked: bool, volumes: Option<&VolumesData>) -> bool {
    let measured = |data: &VolumesData| {
        matches!(
            data.state,
            VolumesState::Read {
                none_measured: false,
                ..
            }
        )
    };
    kind_view.kind == Some(crate::volume_usage::claims())
        && picked
        // The numbers read before stay for a while when a reading fails.
        && (volumes.is_some_and(measured)
            || kind_view.table.rows.iter().any(|row| row.volume.is_some()))
}

/// Where these columns go among those of the server: after the status.
pub fn volume_place(kind_view: &KindView) -> usize {
    kind_view
        .columns
        .iter()
        .position(|column| column.name.eq_ignore_ascii_case("status"))
        .map_or_else(|| usage_place(kind_view), |status| status + 1)
}

/// The columns of how full the volumes are.
pub const VOLUME_COLUMNS: [SortColumn; 2] = [SortColumn::Filled, SortColumn::FullIn];

/// Where the columns of CPU and memory go among those of the server: before the age.
pub fn usage_place(kind_view: &KindView) -> usize {
    kind_view
        .columns
        .iter()
        .position(|column| column.name.eq_ignore_ascii_case("age"))
        .unwrap_or(kind_view.columns.len())
}

/// The columns of the list of `screen` in their order, the name excepted (it is always
/// shown). A generic kind has none until its kind view is there (`kind_view`);
/// `namespace` says whether it has a namespace column ([`namespace_column`]).
pub fn columns(screen: Screen, kind_view: &KindView, namespace: bool) -> Vec<Column> {
    let fixed = |columns: &[SortColumn]| -> Vec<Column> {
        columns
            .iter()
            .skip(1)
            .map(|column| Column {
                id: ColumnId::Fixed(*column),
                default: true,
            })
            .collect()
    };
    match screen {
        Screen::Pods => fixed(&PODS_COLUMNS),
        Screen::ExternalSecrets => {
            let mut columns = fixed(&EXTERNAL_SECRETS_COLUMNS);
            columns.push(Column {
                id: ColumnId::History,
                default: true,
            });
            columns
        }
        Screen::Kind(kind) if kind_view.kind == Some(kind) => {
            let namespace = namespace.then_some(Column {
                id: ColumnId::Namespace,
                default: true,
            });
            let server = kind_view
                .columns
                .iter()
                .enumerate()
                .skip(1)
                .map(|(index, column)| server_column(kind_view, index, &column.name));
            namespace.into_iter().chain(server).collect()
        }
        _ => Vec::new(),
    }
}

/// The column of the server at `index` of a generic table.
fn server_column(kind_view: &KindView, index: usize, name: &str) -> Column {
    Column {
        id: ColumnId::Server(name.to_string()),
        default: index < kind_view.primary_columns,
    }
}

/// The columns of the list shown ([`columns`]), from the kinds of `frame`, with those of
/// CPU and memory once metrics-server was read, and those of the `volumes` once the Prometheus
/// was.
pub fn shown_list(ui: &UiState, frame: &Frame, volumes: Option<&VolumesData>) -> Vec<Column> {
    let kind_view = &frame.kind_view;
    let namespaced = match ui.screen {
        Screen::Kind(kind) => frame.kinds.get(kind).is_some_and(|kind| kind.namespaced),
        _ => false,
    };
    let namespace = namespace_column(kind_view, namespaced);
    let mut list = columns(ui.screen, kind_view, namespace);
    match ui.screen {
        Screen::Pods => list.retain(|column| match column.id {
            ColumnId::Fixed(column) => pods_have(frame, column),
            _ => true,
        }),
        Screen::Kind(_) => {
            let (place, added) = if usage_columns(frame, kind_view) {
                (usage_place(kind_view), USAGE_COLUMNS)
            } else if volume_columns(kind_view, ui.prometheus.is_some(), volumes) {
                (volume_place(kind_view), VOLUME_COLUMNS)
            } else {
                return list;
            };
            // The name is not in the list, the namespace is.
            let at = place.saturating_sub(1) + usize::from(namespace);
            let at = at.min(list.len());
            list.splice(at..at, added.map(usage_column));
        }
        _ => {}
    }
    list
}

/// The columns of CPU and memory of the Nodes.
const USAGE_COLUMNS: [SortColumn; 2] = [SortColumn::Cpu, SortColumn::Memory];

fn usage_column(column: SortColumn) -> Column {
    Column {
        id: ColumnId::Fixed(column),
        default: true,
    }
}

/// The label of a column in the chooser: the header of its table.
pub fn label(catalog: &Catalog, column: &ColumnId) -> String {
    match column {
        ColumnId::Fixed(column) => catalog.column(*column),
        ColumnId::History => catalog.text(keys::HISTORY_COLUMN),
        ColumnId::Namespace => catalog.text(kind_keys::COLUMN_NAMESPACE),
        ColumnId::Server(name) => crate::text::display_safe(name).into_owned(),
    }
}

/// The label of the name column of the list of `screen`.
pub fn name_label(catalog: &Catalog, screen: Screen, kind_view: &KindView) -> String {
    match screen {
        Screen::Kind(_) => kind_view.columns.first().map_or_else(
            || catalog.column(SortColumn::Name),
            |column| crate::text::display_safe(&column.name).into_owned(),
        ),
        _ => catalog.column(SortColumn::Name),
    }
}

/// The columns chosen by hand and the chooser.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColumnsUi {
    /// The columns shown (`true`) or hidden (`false`) by hand, per list, for the
    /// session; the others follow the default of their list.
    choices: HashMap<Screen, Vec<(ColumnId, bool)>>,
    /// The keyboard row of the chooser, while it is open ([`menu_rows`]).
    pub menu: Option<usize>,
}

impl ColumnsUi {
    /// Whether the list of `screen` shows `column`.
    pub fn shown(&self, screen: Screen, column: &Column) -> bool {
        self.choices
            .get(&screen)
            .and_then(|choices| choices.iter().find(|(id, _)| *id == column.id))
            .map_or(column.default, |(_, shown)| *shown)
    }

    /// Whether the generic table of `kind_view` shows its column of the server at
    /// `index` (the name, at 0, always).
    pub fn server_shown(&self, kind_view: &KindView, index: usize) -> bool {
        let (Some(kind), Some(column)) = (kind_view.kind, kind_view.columns.get(index)) else {
            return false;
        };
        index == 0
            || self.shown(
                Screen::Kind(kind),
                &server_column(kind_view, index, &column.name),
            )
    }

    /// Whether the generic table of `kind_view` shows its column of CPU, memory or how full a
    /// volume is, when it has it ([`usage_columns`], [`volume_columns`]).
    pub fn usage_shown(&self, kind_view: &KindView, column: SortColumn) -> bool {
        kind_view
            .kind
            .is_some_and(|kind| self.shown(Screen::Kind(kind), &usage_column(column)))
    }

    /// Whether the generic table of `kind_view` shows its namespace column, when it has
    /// one.
    pub fn namespace_shown(&self, kind_view: &KindView) -> bool {
        let namespace = Column {
            id: ColumnId::Namespace,
            default: true,
        };
        kind_view
            .kind
            .is_none_or(|kind| self.shown(Screen::Kind(kind), &namespace))
    }

    /// Shows `column` in the list of `screen` when it is hidden, hides it otherwise. A
    /// column back to its default is no longer a choice.
    pub fn toggle(&mut self, screen: Screen, column: &Column) {
        let shown = !self.shown(screen, column);
        let choices = self.choices.entry(screen).or_default();
        choices.retain(|(id, _)| *id != column.id);
        if shown != column.default {
            choices.push((column.id.clone(), shown));
        }
        if choices.is_empty() {
            self.choices.remove(&screen);
        }
    }

    /// The list of `screen` goes back to its default columns.
    pub fn reset(&mut self, screen: Screen) {
        self.choices.remove(&screen);
    }

    /// Whether the list of `screen` shows its default columns.
    pub fn is_default(&self, screen: Screen) -> bool {
        !self.choices.contains_key(&screen)
    }

    /// For the name, then each column of `columns` ([`columns`], in order), whether the
    /// list of `screen` hides it; the name never is.
    pub fn hidden(&self, screen: Screen, columns: &[Column]) -> Vec<bool> {
        std::iter::once(false)
            .chain(columns.iter().map(|column| !self.shown(screen, column)))
            .collect()
    }
}

/// One row of the chooser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuRow {
    /// "Colonnes par défaut".
    Default,
    /// The name: checked, never unchecked.
    Name,
    /// A column of the list.
    Column(Column),
}

/// The rows of the chooser: "Colonnes par défaut", the name, then the columns.
pub fn menu_rows(columns: Vec<Column>) -> Vec<MenuRow> {
    [MenuRow::Default, MenuRow::Name]
        .into_iter()
        .chain(columns.into_iter().map(MenuRow::Column))
        .collect()
}

/// The row of the chooser the keyboard opens it on: its first column.
const FIRST_COLUMN_ROW: usize = 2;

/// Opens the chooser of the list shown, on its first column; none on a screen without one,
/// nor under a detail, which stands in the place of the list. Nothing is sent.
pub fn open_menu(ui: &mut UiState) -> Vec<Effect> {
    if has_chooser(ui.screen) && !ui.list_covered() {
        ui.namespace_menu = None;
        ui.row_menu = None;
        ui.columns.menu = Some(FIRST_COLUMN_ROW);
    }
    Vec::new()
}

/// Closes the chooser; the focus goes back to its region
/// ([`crate::ui::refocus_after_overlay`]).
pub fn close_menu(ui: &mut UiState) -> Vec<Effect> {
    ui.columns.menu = None;
    Vec::new()
}

/// A row of the chooser picked (a click, Space): "Colonnes par défaut" resets the
/// list, a column is shown or hidden, the name stays. The chooser stays open.
pub fn pick_row(ui: &mut UiState, row: &MenuRow) -> Vec<Effect> {
    let screen = ui.screen;
    match row {
        MenuRow::Default => ui.columns.reset(screen),
        MenuRow::Name => {}
        MenuRow::Column(column) => ui.columns.toggle(screen, column),
    }
    Vec::new()
}

/// A key while the chooser is open (it keeps every key but the shortcuts of the
/// window): ↑ ↓ (j k) move the keyboard row, Space picks it, Enter, Escape and `c` close
/// it.
pub fn menu_key(ui: &mut UiState, input: &KeyInput, rows: &[MenuRow]) -> KeyOutcome {
    let Some(cursor) = ui.columns.menu else {
        return KeyOutcome::ignored();
    };
    if input.command || input.alt {
        // The shortcuts of the window (⌘K...) go on.
        return KeyOutcome::ignored();
    }
    let last = rows.len().saturating_sub(1);
    let cursor = cursor.min(last);
    if input.is(&KeyName::Escape) || input.is(&KeyName::Enter) || input.is_char("c") {
        return KeyOutcome::handled(close_menu(ui));
    }
    if input.is(&KeyName::ArrowDown) || input.is_char("j") {
        ui.columns.menu = Some((cursor + 1).min(last));
    } else if input.is(&KeyName::ArrowUp) || input.is_char("k") {
        ui.columns.menu = Some(cursor.saturating_sub(1));
    } else if input.is_char(" ") {
        ui.columns.menu = Some(cursor);
        let effects = rows
            .get(cursor)
            .map(|row| pick_row(ui, row))
            .unwrap_or_default();
        return KeyOutcome::handled(effects);
    }
    KeyOutcome::handled(Vec::new())
}

#[cfg(test)]
mod tests {
    use kd_api::resources::{ColumnDef, ColumnType, ResourceId};

    use super::*;

    fn deployments_view(kind: ResourceId) -> KindView {
        let column = |name: &str, priority: u32| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority,
        };
        KindView {
            kind: Some(kind),
            columns: vec![
                column("Name", 0),
                column("Ready", 0),
                column("Age", 0),
                column("Containers", 1),
            ],
            primary_columns: 3,
            ..KindView::closed()
        }
    }

    /// The chooser of a generic kind lists its namespace and its columns (those of
    /// priority 0 shown at first); a toggle shows a hidden column or hides a shown one,
    /// the name never; "Colonnes par défaut" goes back; each list keeps its own choice
    /// for the session.
    #[test]
    fn the_chooser_shows_and_hides_the_columns_of_each_list() {
        let kind = ResourceId::of("apps", "deployments");
        let screen = Screen::Kind(kind);
        let view = deployments_view(kind);
        let columns = columns(screen, &view, true);
        let ids: Vec<(ColumnId, bool)> = columns
            .iter()
            .map(|column| (column.id.clone(), column.default))
            .collect();
        assert_eq!(
            ids,
            [
                (ColumnId::Namespace, true),
                (ColumnId::Server("Ready".to_string()), true),
                (ColumnId::Server("Age".to_string()), true),
                (ColumnId::Server("Containers".to_string()), false),
            ]
        );
        // Another kind open: no column yet.
        let pods_kind = Screen::Kind(ResourceId::of("", "pods"));
        assert!(super::columns(pods_kind, &view, true).is_empty());

        let mut ui = UiState::default();
        ui.show_screen(screen);
        assert_eq!(
            ui.columns.hidden(screen, &columns),
            [false, false, false, false, true]
        );
        assert!(!ui.columns.server_shown(&view, 3));
        let rows = menu_rows(columns.clone());
        open_menu(&mut ui);
        assert_eq!(ui.columns.menu, Some(2), "on the first column");
        // ↓ ↓ ↓ Space: "Containers" shows; k k Space: "Ready" hides.
        for _ in 0..3 {
            menu_key(&mut ui, &KeyInput::plain(KeyName::ArrowDown), &rows);
        }
        assert!(menu_key(&mut ui, &KeyInput::char(" "), &rows).handled);
        menu_key(&mut ui, &KeyInput::char("k"), &rows);
        menu_key(&mut ui, &KeyInput::char("k"), &rows);
        menu_key(&mut ui, &KeyInput::char(" "), &rows);
        assert_eq!(
            ui.columns.hidden(screen, &columns),
            [false, false, true, false, false]
        );
        assert!(ui.columns.server_shown(&view, 3));
        assert!(!ui.columns.server_shown(&view, 1));
        assert!(ui.columns.server_shown(&view, 0), "the name");
        // The name stays: its row does nothing.
        pick_row(&mut ui, &MenuRow::Name);
        assert!(!ui.columns.hidden(screen, &columns)[0]);
        // The Pods keep their own columns.
        let pods = super::columns(Screen::Pods, &view, false);
        assert_eq!(pods.len(), PODS_COLUMNS.len() - 1);
        assert!(
            ui.columns
                .hidden(Screen::Pods, &pods)
                .iter()
                .all(|hidden| !hidden)
        );
        // A column toggled twice is no longer a choice; then "Colonnes par défaut".
        ui.columns.toggle(screen, &columns[3]);
        ui.columns.toggle(screen, &columns[3]);
        assert!(!ui.columns.is_default(screen));
        pick_row(&mut ui, &MenuRow::Default);
        assert!(ui.columns.is_default(screen));
        // A letter does nothing while it is open; ⌘K goes on; `c` closes it.
        assert!(menu_key(&mut ui, &KeyInput::char("x"), &rows).handled);
        assert_eq!(ui.columns.menu, Some(3));
        let command_k = KeyInput {
            command: true,
            ..KeyInput::char("k")
        };
        assert!(!menu_key(&mut ui, &command_k, &rows).handled);
        assert!(menu_key(&mut ui, &KeyInput::char("c"), &rows).handled);
        assert_eq!(ui.columns.menu, None);
        // No chooser on the dashboard.
        ui.show_screen(Screen::Overview);
        open_menu(&mut ui);
        assert_eq!(ui.columns.menu, None);
    }
}
