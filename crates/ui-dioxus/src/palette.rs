//! The command palette (⌘K), without drawing: its state, its rows and its keys.
//!
//! # Rows
//!
//! With an empty query: "Aller à" (the screens of the sidebar that hold a list or the
//! dashboard) and "Actions" (change the context, the namespace, open a kubeconfig file,
//! the diagnostic report, the language, the shortcuts sheet). With a query:
//! "Ressources" (the best [`RESOURCE_LIMIT`] objects of the host index,
//! [`crate::matcher`]), "Actions sur <name>" for the highlighted object, the screens
//! whose label matches, "Contextes" (the contexts whose name or host matches, every
//! context when the query matches "Changer de contexte…": Enter opens one through the
//! pick of the context picker, rule L2), then the actions whose label matches. Before
//! a context is open (no-context start), only the contexts (all of them with an empty
//! query) and the actions that need no cluster are listed. In
//! namespace mode (⌘⇧N, "Changer de namespace…"): "Tous les namespaces" and the
//! namespaces the selector of the list shown offers, filtered by the query; a screen
//! without that selector says so instead ([`NamespaceTarget`]).
//!
//! # Actions
//!
//! An object has only the actions of its kind, and each calls what the button or key
//! of the window calls: "Ouvrir" ([`crate::keys::open_detail`], Enter), "Pourquoi ça
//! échoue ?" (`w`: [`crate::keys::open_chain`] for a Pod or an ExternalSecret,
//! [`crate::why::ask_why`] for an Argo CD Application or a Certificate, in its list),
//! "Logs" (`l`, a Pod), "Shell" (`s`, a Pod: [`crate::keys::start_exec`], so the
//! container chooser, the plugin approval and the typed cluster name all follow; the
//! row is disabled with the reason of the Shell button when exec cannot run), "Révéler
//! une clé…" (a Secret: its detail opens on its keys and the first "Révéler…" takes the
//! focus; nothing is revealed here; the row is disabled with the reason of the
//! "Révéler…" buttons when they are), "Copier la chaîne en Markdown" (`y`: the chain is
//! shown, then copied once it is there). ⌘↵ shows the object in its list
//! ([`show_in_list`]): its screen, its row selected once the list shows it (the side
//! panel opens as a row selection opens it). A Secret has no list from the palette: it
//! would list the Secrets of every namespace (rule S1/ENG-24).
//!
//! # Keys
//!
//! The palette keeps the keys while it is open (the focus stays in it): ↑ ↓ move over
//! every row, ⇥ goes to the first action of the highlighted object and ⇧⇥ back to it,
//! Enter runs the row, ⌘↵ shows the object in its list, Escape or ⌘K closes it and the
//! focus goes back where it was. The other window shortcuts (⌘O, ⌘⇧N, ⌘[, ⌘0 to ⌘9)
//! wait for it to close. Letters, `?` included, and every other command chord (⌘A,
//! ⌘⌫, ⌘←…) go to its field.
//!
//! The highlight follows a row by what it is (its group and its action), not by its
//! place: when the host rebuilds the index and the results move, it stays on the same
//! object or action; when that row is gone, the first row is highlighted.
//!
//! Pure: the reducer is tested without a webview.

use kd_api::detail::DetailTab;
use kd_api::view::TableId;
use kd_api::{Code, Command, Kind, ObjectKey, Params};
use kd_shell::palette::PaletteIndex;

use crate::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, NavTable, focus_region, go_to,
    open_chain, open_detail, open_picker, select_row, start_exec,
};
use crate::matcher::{self, Found};
use crate::state::{Region, Screen, ShowPending, UiState};

/// How many objects the "Ressources" group shows at most.
pub const RESOURCE_LIMIT: usize = 8;

/// What the palette searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaletteMode {
    /// Objects, screens and actions.
    #[default]
    Search,
    /// The namespaces of the list shown.
    Namespace,
}

/// What the UI owns about the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteUi {
    /// It is open.
    pub open: bool,
    /// What it searches.
    pub mode: PaletteMode,
    /// The text typed.
    pub query: String,
    /// The highlighted row, by what it is ([`cursor`] finds it in [`rows`]); `None`:
    /// the first row.
    pub highlighted: Option<RowId>,
    /// The object whose actions are listed; `None`, or an object no longer found: the
    /// first object found.
    pub resource: Option<ObjectKey>,
    /// Where the focus goes back when it closes (also when the shortcuts sheet
    /// closes).
    pub return_focus: FocusTarget,
}

impl Default for PaletteUi {
    fn default() -> Self {
        PaletteUi {
            open: false,
            mode: PaletteMode::Search,
            query: String::new(),
            highlighted: None,
            resource: None,
            return_focus: FocusTarget::Table,
        }
    }
}

/// The groups of rows, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    /// "Ressources".
    Resources,
    /// "Actions sur <name>".
    ActionsOn,
    /// "Aller à".
    GoTo,
    /// "Contextes".
    Contexts,
    /// "Actions".
    Actions,
    /// "Namespace de <list>".
    Namespaces,
}

/// What a row does.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowAction {
    /// The detail of the object (an object row, "Ouvrir").
    Open(ObjectKey),
    /// "Pourquoi ça échoue ?": the chain or the "Pourquoi ?" panel, in its list.
    Why(ObjectKey),
    /// "Logs": the detail of the Pod on its Logs tab.
    Logs(ObjectKey),
    /// "Shell": the exec of the `s` key.
    Shell(ObjectKey),
    /// "Révéler une clé…": the keys of the Secret, the focus on the first "Révéler…".
    Reveal(ObjectKey),
    /// "Copier la chaîne en Markdown".
    CopyChain(ObjectKey),
    /// "Redirection de port…": the request of `⇧F` (the host answers with the dialog).
    PortForward(ObjectKey),
    /// "Supprimer…": the request of ⌘⌫ (the host asks for the object name).
    Delete(ObjectKey),
    /// A screen.
    GoTo(Screen),
    /// "Changer de contexte…": the context picker.
    SwitchContext,
    /// A context of "Contextes": opens it as a pick of the context picker does.
    OpenContext(String),
    /// "Ouvrir un fichier kubeconfig…": the picker, and the open panel.
    OpenKubeconfigFile,
    /// "Langue…": the language menu of the sidebar foot.
    Language,
    /// "Changer de namespace…": the namespace mode.
    SwitchNamespace,
    /// "Rapport de diagnostic…".
    Diagnostic,
    /// "Raccourcis clavier": the sheet.
    Shortcuts,
    /// "Assistant": the assistant panel (⌘J), the focus in its composer.
    Assistant,
    /// "Réglages de l'assistant…": its settings dialog.
    AssistantSettings,
    /// A namespace of the list shown (`None`: every namespace).
    Namespace(Option<String>),
}

/// What a row is, whatever its place: its group and its action (an object row and the
/// "Ouvrir" of the same object differ by their group).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RowId {
    /// The group.
    pub group: Group,
    /// The action.
    pub action: RowAction,
}

/// One row of the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteRow {
    /// Its group.
    pub group: Group,
    /// What Enter does.
    pub action: RowAction,
    /// The object of an object row or of its actions (⌘↵ shows it in its list).
    pub object: Option<ObjectKey>,
    /// The position of an object row among the objects found.
    pub found: Option<usize>,
    /// The list screen of the object, `None` when it has none from the palette (a
    /// Secret).
    pub list: Option<Screen>,
    /// Why the row cannot run, with the reason of the button it stands for.
    pub disabled: Option<(Code, Params)>,
}

impl PaletteRow {
    /// What this row is.
    pub fn id(&self) -> RowId {
        RowId {
            group: self.group,
            action: self.action.clone(),
        }
    }

    /// Whether this row is `id`.
    pub fn is(&self, id: &RowId) -> bool {
        self.group == id.group && self.action == id.action
    }

    fn plain(group: Group, action: RowAction) -> PaletteRow {
        PaletteRow {
            group,
            action,
            object: None,
            found: None,
            list: None,
            disabled: None,
        }
    }
}

/// A screen of "Aller à", with its label in the language shown (matched by the query).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoToItem {
    /// The screen.
    pub screen: Screen,
    /// Its label.
    pub label: String,
}

/// An action of "Actions", with its label in the language shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionItem {
    /// What it does.
    pub action: RowAction,
    /// Its label.
    pub label: String,
}

/// A context of "Contextes": its name and server host (both matched by the query).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextItem {
    /// The context name.
    pub name: String,
    /// The host and port of its API server.
    pub host: String,
}

/// Where the namespace mode sets the namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamespaceTarget {
    /// The screen shown has no namespace selector (the dashboard, a detail, a kind
    /// without namespaces).
    None,
    /// The selector of the list shown offers these namespaces.
    List(Vec<String>),
}

/// What the rows are built from (the UI gathers it from the frame and the catalog).
pub struct RowSources<'a> {
    /// The host index.
    pub index: &'a PaletteIndex,
    /// The objects found for the query ([`matcher::best`]).
    pub found: &'a [Found],
    /// The screens of "Aller à", in order.
    pub go_to: &'a [GoToItem],
    /// The actions of "Actions", in order.
    pub actions: &'a [ActionItem],
    /// The namespaces of the namespace mode.
    pub namespaces: &'a NamespaceTarget,
    /// The list screen of an object ([`list_screen`]).
    pub list_of: &'a dyn Fn(&ObjectKey) -> Option<Screen>,
    /// Why the exec of a Pod cannot run ([`crate::protected::exec_block`]).
    pub exec_block: &'a dyn Fn(&ObjectKey) -> Option<(Code, Params)>,
    /// The block of the actions that need the cluster: reveal, delete and port-forward
    /// ([`crate::protected::block_reason`]: an identity not confirmed, offline).
    pub reveal_block: Option<(Code, Params)>,
    /// The contexts of the kubeconfig, in order.
    pub contexts: &'a [ContextItem],
    /// List every context with an empty query (no context open yet).
    pub all_contexts: bool,
}

/// The rows of the palette in `ui`, in order (see the module documentation).
pub fn rows(ui: &PaletteUi, sources: &RowSources<'_>) -> Vec<PaletteRow> {
    let query = matcher::normalize(&ui.query);
    if ui.mode == PaletteMode::Namespace {
        return namespace_rows(&query, sources.namespaces);
    }
    let mut rows = Vec::new();
    if !query.is_empty() {
        for (position, found) in sources.found.iter().enumerate() {
            let Some(entry) = sources.index.entries.get(found.entry) else {
                continue;
            };
            rows.push(PaletteRow {
                group: Group::Resources,
                action: RowAction::Open(entry.key.clone()),
                object: Some(entry.key.clone()),
                found: Some(position),
                list: (sources.list_of)(&entry.key),
                disabled: None,
            });
        }
        let objects = || {
            sources
                .found
                .iter()
                .filter_map(|found| sources.index.entries.get(found.entry))
        };
        let highlighted = objects()
            .find(|entry| ui.resource.as_ref() == Some(&entry.key))
            .or_else(|| objects().next());
        if let Some(entry) = highlighted {
            let list = (sources.list_of)(&entry.key);
            for action in object_actions(&entry.key, list) {
                let disabled = match &action {
                    RowAction::Shell(pod) => (sources.exec_block)(pod),
                    RowAction::Reveal(_) | RowAction::Delete(_) | RowAction::PortForward(_) => {
                        sources.reveal_block.clone()
                    }
                    _ => None,
                };
                rows.push(PaletteRow {
                    group: Group::ActionsOn,
                    action,
                    object: Some(entry.key.clone()),
                    found: None,
                    list,
                    disabled,
                });
            }
        }
    }
    let matches = |label: &str| {
        query.is_empty() || matcher::rank(&matcher::normalize(label), &query).is_some()
    };
    for item in sources.go_to.iter().filter(|item| matches(&item.label)) {
        rows.push(PaletteRow::plain(Group::GoTo, RowAction::GoTo(item.screen)));
    }
    for name in context_matches(&query, sources) {
        rows.push(PaletteRow::plain(
            Group::Contexts,
            RowAction::OpenContext(name.to_string()),
        ));
    }
    for item in sources.actions.iter().filter(|item| matches(&item.label)) {
        rows.push(PaletteRow::plain(Group::Actions, item.action.clone()));
    }
    rows
}

/// The contexts of "Contextes" for `query` (normalized): every one with an empty query
/// before a context is open, or when the query matches "Changer de contexte…"; else
/// those whose name or host holds the query (a subsequence is not enough), best first,
/// then by name.
fn context_matches<'a>(query: &str, sources: &'a RowSources<'_>) -> Vec<&'a str> {
    let switch_matches = !query.is_empty()
        && sources.actions.iter().any(|item| {
            item.action == RowAction::SwitchContext
                && matcher::rank(&matcher::normalize(&item.label), query).is_some()
        });
    if (query.is_empty() && sources.all_contexts) || switch_matches {
        return sources
            .contexts
            .iter()
            .map(|context| context.name.as_str())
            .collect();
    }
    if query.is_empty() {
        return Vec::new();
    }
    let close = |key: &str| {
        matcher::rank(&matcher::normalize(key), query)
            .filter(|rank| *rank != matcher::Rank::Subsequence)
    };
    let mut found: Vec<(matcher::Rank, &str)> = sources
        .contexts
        .iter()
        .filter_map(|context| {
            let rank = close(&context.name).or_else(|| close(&context.host))?;
            Some((rank, context.name.as_str()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, name)| name).collect()
}

/// The rows of the namespace mode: every namespace, then each one the query matches.
fn namespace_rows(query: &str, target: &NamespaceTarget) -> Vec<PaletteRow> {
    let NamespaceTarget::List(namespaces) = target else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    if query.is_empty() {
        rows.push(PaletteRow::plain(
            Group::Namespaces,
            RowAction::Namespace(None),
        ));
    }
    for namespace in namespaces {
        if query.is_empty() || matcher::rank(&matcher::normalize(namespace), query).is_some() {
            rows.push(PaletteRow::plain(
                Group::Namespaces,
                RowAction::Namespace(Some(namespace.clone())),
            ));
        }
    }
    rows
}

/// The actions of an object, in order: only those its kind has. "Redirection de
/// port…" comes after Shell for a Pod, after the others for a Service, Deployment or
/// StatefulSet, and always before Delete.
pub fn object_actions(key: &ObjectKey, list: Option<Screen>) -> Vec<RowAction> {
    let mut actions = vec![RowAction::Open(key.clone())];
    match key.kind {
        Kind::Pod => {
            actions.push(RowAction::Why(key.clone()));
            actions.push(RowAction::Logs(key.clone()));
            actions.push(RowAction::Shell(key.clone()));
            actions.push(RowAction::PortForward(key.clone()));
            actions.push(RowAction::CopyChain(key.clone()));
        }
        Kind::ExternalSecret => {
            actions.push(RowAction::Why(key.clone()));
            actions.push(RowAction::CopyChain(key.clone()));
        }
        Kind::Secret => actions.push(RowAction::Reveal(key.clone())),
        // An Argo CD Application or a Certificate: the "Pourquoi ?" panel of its view.
        Kind::Resource(_) if list.is_some_and(Screen::has_why) => {
            actions.push(RowAction::Why(key.clone()));
        }
        _ => {}
    }
    if key.kind != Kind::Pod && crate::port_forward::offered(key) {
        actions.push(RowAction::PortForward(key.clone()));
    }
    // Every object the app lists can be deleted (an owner has no API path); last.
    if key.kind != Kind::Owner {
        actions.push(RowAction::Delete(key.clone()));
    }
    actions
}

/// The list screen of an object, from the kinds the cluster serves: Pods, the
/// External Secrets view, the Argo CD and cert-manager views, the generic table of its
/// kind. `None` for a Secret (its list would read the Secrets of every namespace) and
/// for a kind the sidebar does not offer.
pub fn list_screen(key: &ObjectKey, kinds: &kd_api::resources::KindList) -> Option<Screen> {
    match key.kind {
        Kind::Pod => Some(Screen::Pods),
        Kind::ExternalSecret => Some(Screen::ExternalSecrets),
        Kind::Secret | Kind::Event | Kind::Owner => None,
        Kind::Resource(id) => {
            if Screen::Argo.kind() == Some(id) {
                Some(Screen::Argo)
            } else if Screen::CertManager.kind() == Some(id) {
                Some(Screen::CertManager)
            } else {
                kinds.get(id).map(|kind| Screen::Kind(kind.id))
            }
        }
        other => kinds
            .by_kind(other)
            .filter(|kind| !kind.dedicated_page)
            .map(|kind| Screen::Kind(kind.id)),
    }
}

/// The focus target of the place the keyboard is now: the field of the context picker
/// while it is open, the filter of the list or the search of the logs when they have
/// it, else the region.
pub fn focus_target(ui: &UiState) -> FocusTarget {
    if ui.picker.open {
        return FocusTarget::PickerSearch;
    }
    match ui.focus {
        Region::Table if ui.table(ui.active_table()).filter_focused => FocusTarget::Filter,
        Region::Detail
            if ui.detail.as_ref().is_some_and(|detail| {
                detail.tab == DetailTab::Logs && detail.logs.search.focused
            }) =>
        {
            FocusTarget::LogSearch
        }
        region => FocusTarget::of_region(region),
    }
}

/// Opens the palette in `mode` (⌘K, ⌘⇧N, the "Rechercher ou lancer…" row): its field
/// takes the focus, the host keeps its index up to date while it is open. The context
/// picker and the menus close; a pinned picker (no context open) stays under the
/// palette, and gets the focus back when it closes.
pub fn open_palette(ui: &mut UiState, mode: PaletteMode) -> Vec<Effect> {
    let return_focus = if ui.palette.open {
        ui.palette.return_focus
    } else if ui.picker.open && !ui.picker.pinned {
        FocusTarget::of_region(ui.picker.return_focus)
    } else {
        focus_target(ui)
    };
    if ui.picker.pinned {
        ui.picker.env_menu = None;
    } else {
        ui.picker = crate::state::PickerState::default();
    }
    ui.language_menu.open = false;
    ui.more_menu = false;
    ui.shortcuts_open = false;
    ui.palette = PaletteUi {
        open: true,
        mode,
        query: String::new(),
        highlighted: None,
        resource: None,
        return_focus,
    };
    vec![
        Effect::PaletteIndex(true),
        Effect::Focus(FocusTarget::PaletteInput),
    ]
}

/// Closes the palette without moving the focus (an action moves it).
fn close_quietly(ui: &mut UiState) -> Vec<Effect> {
    ui.palette.open = false;
    ui.palette.query.clear();
    ui.palette.highlighted = None;
    ui.palette.resource = None;
    vec![Effect::PaletteIndex(false)]
}

/// Closes the palette (Escape, ⌘K, a click on the scrim): the focus goes back where it
/// was.
pub fn close_palette(ui: &mut UiState) -> Vec<Effect> {
    let mut effects = close_quietly(ui);
    effects.extend(return_focus(ui));
    effects
}

/// "Tous les raccourcis" (the footer) or "Raccourcis clavier" (a row): the palette
/// closes and the shortcuts sheet opens; closing the sheet gives the focus back where
/// it was before the palette opened.
pub fn open_sheet_from_palette(ui: &mut UiState) -> Vec<Effect> {
    let mut effects = close_quietly(ui);
    effects.extend(crate::shortcuts::show_sheet(ui));
    effects
}

/// The focus goes back to where it was before the palette opened (or, after it, the
/// shortcuts sheet): the filter of the list and the search of the logs take it again.
pub(crate) fn return_focus(ui: &mut UiState) -> Vec<Effect> {
    let target = ui.palette.return_focus;
    match target {
        FocusTarget::Filter => {
            let table = ui.active_table();
            ui.focus = Region::Table;
            ui.table_mut(table).filter_focused = true;
        }
        FocusTarget::LogSearch => {
            if let Some(detail) = ui.detail.as_mut() {
                detail.logs.search.focused = true;
            }
        }
        _ => {}
    }
    vec![Effect::Focus(target)]
}

/// The text of the field changed: the first row is highlighted again.
pub fn set_query(ui: &mut UiState, text: String) {
    ui.palette.query = text;
    ui.palette.highlighted = None;
    ui.palette.resource = None;
}

/// The position of the highlighted row in `rows`: the row it was put on, wherever it
/// is now; the first row when there is none, or when that row is gone.
pub fn cursor(palette: &PaletteUi, rows: &[PaletteRow]) -> usize {
    palette
        .highlighted
        .as_ref()
        .and_then(|id| rows.iter().position(|row| row.is(id)))
        .unwrap_or(0)
}

/// Moves the highlight to `row` of `rows`: on an object row, its actions are listed.
pub fn highlight(ui: &mut UiState, rows: &[PaletteRow], row: usize) {
    let Some(last) = rows.len().checked_sub(1) else {
        ui.palette.highlighted = None;
        return;
    };
    let target = &rows[row.min(last)];
    ui.palette.highlighted = Some(target.id());
    if target.group == Group::Resources {
        ui.palette.resource = target.object.clone();
    }
}

/// The keys while the palette is open (see the module documentation).
pub fn palette_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    let rows = cx.palette;
    let is_k = matches!(&input.key, KeyName::Char(text) if text.eq_ignore_ascii_case("k"));
    if input.is(&KeyName::Escape) || (input.command && !input.shift && !input.alt && is_k) {
        return KeyOutcome::handled(close_palette(ui));
    }
    let cursor = cursor(&ui.palette, rows);
    let moved = |ui: &mut UiState, row: usize| {
        highlight(ui, rows, row);
        let now = crate::palette::cursor(&ui.palette, rows);
        KeyOutcome::handled(vec![Effect::RevealPaletteRow(now)])
    };
    if input.key == KeyName::ArrowDown && !input.command {
        return moved(ui, cursor + 1);
    }
    if input.key == KeyName::ArrowUp && !input.command {
        return moved(ui, cursor.saturating_sub(1));
    }
    if input.key == KeyName::Tab {
        let first_action = rows.iter().position(|row| row.group == Group::ActionsOn);
        let target = if input.shift {
            // Back to the object whose actions are listed.
            let object = first_action.and_then(|action| rows[action].object.as_ref());
            rows.iter()
                .position(|row| row.group == Group::Resources && row.object.as_ref() == object)
        } else {
            first_action
        };
        // The focus stays in the palette either way.
        let Some(target) = target else {
            return KeyOutcome::handled(Vec::new());
        };
        return moved(ui, target);
    }
    if input.key == KeyName::Enter && !input.alt {
        let Some(row) = rows.get(cursor).cloned() else {
            return KeyOutcome::handled(Vec::new());
        };
        let effects = if input.command {
            show_row_in_list(ui, &row)
        } else {
            run_row(ui, &row, cx.current_context)
        };
        return KeyOutcome::handled(effects);
    }
    if crate::keys::is_window_chord(input) {
        // The window shortcuts wait for the palette to close.
        return KeyOutcome::handled(Vec::new());
    }
    // Everything else goes to the field: `?` and the letters type, the editing chords
    // (⌘A, ⌘C, ⌘V, ⌘⌫, ⌘←, ⌘⇧←…) edit.
    KeyOutcome::ignored()
}

/// ⌘↵ on a row: its object is shown in its list (nothing for a row without object or
/// an object without list, a Secret).
fn show_row_in_list(ui: &mut UiState, row: &PaletteRow) -> Vec<Effect> {
    let (Some(key), Some(screen)) = (row.object.clone(), row.list) else {
        return Vec::new();
    };
    let mut effects = close_quietly(ui);
    effects.extend(show_in_list(ui, key, screen));
    effects
}

/// Runs a row (Enter or a click). A disabled row does nothing (it says why).
/// `current_context`: the context the picker highlights when it opens
/// ([`crate::picker::default_highlight`]).
pub fn run_row(ui: &mut UiState, row: &PaletteRow, current_context: Option<&str>) -> Vec<Effect> {
    if row.disabled.is_some() {
        return Vec::new();
    }
    if row.action == RowAction::SwitchNamespace {
        ui.palette.mode = PaletteMode::Namespace;
        ui.palette.query.clear();
        ui.palette.highlighted = None;
        ui.palette.resource = None;
        return Vec::new();
    }
    let mut effects = close_quietly(ui);
    if row.action == RowAction::Language {
        // The listbox of the language menu takes the focus when it mounts; its button
        // holds it until then.
        effects.extend(crate::language::open_menu(ui));
        effects.push(Effect::Focus(FocusTarget::LanguageButton));
        return effects;
    }
    let table = ui.active_table();
    let acted = match row.action.clone() {
        RowAction::Open(key) => open_detail(ui, table, key, DetailTab::Overview),
        RowAction::Logs(key) => open_detail(ui, table, key, DetailTab::Logs),
        RowAction::Shell(pod) => start_exec(ui, table, pod),
        RowAction::Reveal(secret) => {
            let mut acted = open_detail(ui, table, secret, DetailTab::Overview);
            if let Some(detail) = ui.detail.as_mut() {
                detail.focus_reveal = true;
            }
            acted.push(Effect::Focus(FocusTarget::FirstReveal));
            acted
        }
        RowAction::Why(key) => match row.list {
            Some(screen) => why(ui, key, screen),
            None => Vec::new(),
        },
        RowAction::CopyChain(key) => match row.list {
            Some(screen) => {
                let acted = why(ui, key.clone(), screen);
                ui.chain_copy_pending = Some(key);
                acted
            }
            None => Vec::new(),
        },
        RowAction::PortForward(key) => vec![Effect::Send {
            table,
            command: crate::port_forward::request(&key, None, None),
        }],
        RowAction::Delete(key) => vec![Effect::Send {
            table,
            command: crate::protected::delete_request(&key),
        }],
        RowAction::GoTo(screen) => go_to(ui, screen),
        RowAction::SwitchContext => open_picker(ui, current_context.map(str::to_string)),
        RowAction::OpenContext(name) => vec![Effect::PickContext(name)],
        RowAction::OpenKubeconfigFile => {
            let mut acted = if ui.picker.open {
                Vec::new()
            } else {
                open_picker(ui, current_context.map(str::to_string))
            };
            acted.push(Effect::OpenKubeconfigFile);
            acted.push(Effect::Focus(FocusTarget::PickerSearch));
            acted
        }
        RowAction::Language => Vec::new(),
        RowAction::SwitchNamespace => Vec::new(),
        RowAction::Diagnostic => vec![Effect::OpenDiagnostic],
        RowAction::Assistant => crate::assistant::open(ui),
        RowAction::AssistantSettings => vec![Effect::OpenAssistantSettings],
        // The focus the palette came from stays where the sheet gives it back.
        RowAction::Shortcuts => crate::shortcuts::show_sheet(ui),
        RowAction::Namespace(namespace) => set_namespace(ui, namespace),
    };
    // The settings dialog of the assistant gives the focus to its first empty field.
    let moves_focus = acted
        .iter()
        .any(|effect| matches!(effect, Effect::Focus(_) | Effect::OpenAssistantSettings));
    effects.extend(acted);
    if !moves_focus {
        effects.extend(return_focus(ui));
    }
    effects
}

/// "Pourquoi ça échoue ?": the object in its list, and its chain (a Pod, an
/// ExternalSecret) or its "Pourquoi ?" panel (an Application, a Certificate), as `w`
/// on its row.
fn why(ui: &mut UiState, key: ObjectKey, screen: Screen) -> Vec<Effect> {
    let mut effects = show_in_list(ui, key.clone(), screen);
    if screen.has_why() {
        effects.extend(crate::why::ask_why(ui, key.clone()));
        crate::peek::follow(ui, &key);
        ui.chain.open = true;
    } else {
        effects.extend(open_chain(ui, screen.table(), key));
    }
    effects
}

/// Shows `key` in its list `screen` (⌘↵, "open in peek"): the screen as its sidebar
/// entry shows it, then its row is selected once the list holds it, and the selection
/// opens the peek on it ([`resolve_show_pending`]).
pub fn show_in_list(ui: &mut UiState, key: ObjectKey, screen: Screen) -> Vec<Effect> {
    let effects = go_to(ui, screen);
    ui.show_pending = Some(ShowPending {
        key,
        screen,
        since: ui.clock.now(),
        cleared: false,
    });
    effects
}

/// Selects the row of a pending "Voir dans la liste" once `view`, the list shown,
/// holds it: the peek opens on it as a selection opens it. `filtered`: the list hides
/// some rows (a filter text, a namespace or a saved view); they are cleared once, so
/// that the row can show. Dropped after
/// [`crate::state::SHOW_PENDING_TIMEOUT`], or once another screen or a detail is shown.
pub fn resolve_show_pending(ui: &mut UiState, view: &dyn NavTable, filtered: bool) -> Vec<Effect> {
    let Some(pending) = ui.show_pending.clone() else {
        return Vec::new();
    };
    if ui.screen != pending.screen || ui.detail.is_some() {
        ui.show_pending = None;
        return Vec::new();
    }
    let table = view.table_id();
    if table != pending.screen.table() {
        return Vec::new();
    }
    if let Some(index) = view.index_of(&pending.key) {
        ui.show_pending = None;
        return select_row(ui, view, index, pending.key);
    }
    if ui.clock.now().saturating_duration_since(pending.since) > crate::state::SHOW_PENDING_TIMEOUT
    {
        ui.show_pending = None;
        return Vec::new();
    }
    if !filtered || pending.cleared {
        return Vec::new();
    }
    if let Some(pending) = ui.show_pending.as_mut() {
        pending.cleared = true;
    }
    ui.table_mut(table).filter_draft.clear();
    let mut effects = crate::lists::set_view(ui, table, kd_api::view::ListView::All);
    let namespace = match table {
        TableId::Resources => Command::SetKindNamespace { namespace: None },
        _ => Command::SetNamespace {
            table,
            namespace: None,
        },
    };
    effects.extend([
        Effect::Send {
            table,
            command: Command::SetFilter {
                table,
                text: String::new(),
            },
        },
        Effect::Send {
            table,
            command: namespace,
        },
    ]);
    effects
}

/// Sets the namespace of the list shown, as its own namespace selector does.
fn set_namespace(ui: &mut UiState, namespace: Option<String>) -> Vec<Effect> {
    if ui.detail.is_some() {
        return Vec::new();
    }
    let table = ui.active_table();
    let command = match ui.screen {
        Screen::Issues | Screen::Overview => return Vec::new(),
        Screen::Pods | Screen::ExternalSecrets => Command::SetNamespace { table, namespace },
        Screen::Argo | Screen::CertManager | Screen::Kind(_) => {
            Command::SetKindNamespace { namespace }
        }
    };
    let mut effects = vec![Effect::Send { table, command }];
    if ui.focus != Region::Table {
        effects.extend(focus_region(ui, Region::Table));
    }
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::rows::Severity;
    use kd_shell::palette::PaletteEntry;

    fn index() -> PaletteIndex {
        let entry = |kind, namespace, name, severity| {
            PaletteEntry::new(
                ObjectKey::namespaced(kind, namespace, name),
                String::new(),
                severity,
            )
        };
        PaletteIndex {
            revision: 1,
            entries: vec![
                entry(
                    Kind::Secret,
                    "payments",
                    "db-credentials",
                    Severity::Unknown,
                ),
                entry(
                    Kind::ExternalSecret,
                    "payments",
                    "db-credentials",
                    Severity::Failing,
                ),
                entry(Kind::Pod, "payments", "db-proxy-0", Severity::Healthy),
            ],
        }
    }

    fn sources<'a>(
        index: &'a PaletteIndex,
        found: &'a [Found],
        go_to: &'a [GoToItem],
        actions: &'a [ActionItem],
        namespaces: &'a NamespaceTarget,
    ) -> RowSources<'a> {
        RowSources {
            index,
            found,
            go_to,
            actions,
            namespaces,
            list_of: &|key: &ObjectKey| match key.kind {
                Kind::Pod => Some(Screen::Pods),
                Kind::ExternalSecret => Some(Screen::ExternalSecrets),
                _ => None,
            },
            exec_block: &|_: &ObjectKey| Some((Code::ProtectedIdentityUnconfirmed, Params::new())),
            reveal_block: Some((Code::ProtectedIdentityUnconfirmed, Params::new())),
            contexts: &[],
            all_contexts: false,
        }
    }

    /// "Contextes": the contexts whose name or host holds the query (not a mere
    /// subsequence), every context when the query matches "Changer de contexte…" or,
    /// before a context is open, when it is empty; Enter opens one through the pick
    /// of the context picker.
    #[test]
    fn the_contexts_group_lists_what_the_query_matches() {
        let index = PaletteIndex::default();
        let contexts: Vec<ContextItem> = [
            ("prod-eu-west", "api.prod-eu-west.example.internal"),
            ("staging-eu", "api.staging-eu.example.internal"),
            ("kind-kwok-bench", "127.0.0.1:6443"),
            ("prod-us-east", "api.prod-us-east.example.internal"),
        ]
        .into_iter()
        .map(|(name, host)| ContextItem {
            name: name.to_string(),
            host: host.to_string(),
        })
        .collect();
        let actions = vec![ActionItem {
            action: RowAction::SwitchContext,
            label: "Switch context…".to_string(),
        }];
        let namespaces = NamespaceTarget::None;
        let shown = |query: &str, all_contexts: bool| -> Vec<RowAction> {
            let ui = PaletteUi {
                query: query.to_string(),
                ..PaletteUi::default()
            };
            let source = RowSources {
                contexts: &contexts,
                all_contexts,
                ..sources(&index, &[], &[], &actions, &namespaces)
            };
            rows(&ui, &source)
                .into_iter()
                .filter(|row| row.group == Group::Contexts)
                .map(|row| row.action)
                .collect()
        };
        let open = |name: &str| RowAction::OpenContext(name.to_string());
        assert_eq!(
            shown("prod", false),
            [open("prod-eu-west"), open("prod-us-east")]
        );
        assert_eq!(shown("127.0.0", false), [open("kind-kwok-bench")]);
        assert!(
            shown("pde", false).is_empty(),
            "a subsequence is not enough"
        );
        assert!(shown("", false).is_empty());
        assert_eq!(shown("", true).len(), 4);
        assert_eq!(shown("switch", false).len(), 4);
        // Enter on a context: the palette closes, the pick follows.
        let mut ui = UiState::default();
        ui.palette.open = true;
        let row = PaletteRow::plain(Group::Contexts, open("staging-eu"));
        let effects = run_row(&mut ui, &row, None);
        assert!(!ui.palette.open);
        assert!(effects.contains(&Effect::PickContext("staging-eu".to_string())));
    }

    #[test]
    fn a_query_lists_objects_then_the_actions_of_the_highlighted_one() {
        let index = index();
        let found = matcher::best(&index.entries, "db", RESOURCE_LIMIT);
        let go_to = vec![GoToItem {
            screen: Screen::ExternalSecrets,
            label: "External Secrets".to_string(),
        }];
        let actions = vec![ActionItem {
            action: RowAction::Diagnostic,
            label: "Diagnostic report…".to_string(),
        }];
        let namespaces = NamespaceTarget::None;
        let mut ui = PaletteUi {
            query: "db".to_string(),
            ..PaletteUi::default()
        };
        let source = sources(&index, &found, &go_to, &actions, &namespaces);
        let shown = rows(&ui, &source);
        let groups: Vec<Group> = shown.iter().map(|row| row.group).collect();
        // The failing ExternalSecret first, its actions (Open, Why, Copy, Delete),
        // nothing else matches "db".
        assert_eq!(
            groups,
            [
                Group::Resources,
                Group::Resources,
                Group::Resources,
                Group::ActionsOn,
                Group::ActionsOn,
                Group::ActionsOn,
                Group::ActionsOn,
            ]
        );
        assert_eq!(
            shown[0].object.as_ref().map(|key| key.kind),
            Some(Kind::ExternalSecret)
        );
        assert!(matches!(shown[4].action, RowAction::Why(_)));
        // The Pod highlighted: Open, Why, Logs, Shell (disabled with its reason),
        // Port-forward, Copy, then Delete, last.
        ui.resource = Some(ObjectKey::namespaced(Kind::Pod, "payments", "db-proxy-0"));
        let shown = rows(&ui, &source);
        let actions: Vec<&RowAction> = shown
            .iter()
            .filter(|row| row.group == Group::ActionsOn)
            .map(|row| &row.action)
            .collect();
        assert_eq!(actions.len(), 7);
        assert!(matches!(actions[6], RowAction::Delete(_)));
        let shell = shown
            .iter()
            .find(|row| matches!(row.action, RowAction::Shell(_)))
            .expect("a Shell row");
        assert_eq!(
            shell.disabled,
            Some((Code::ProtectedIdentityUnconfirmed, Params::new()))
        );
        // A Secret: Open, "Révéler une clé…" and "Supprimer…" only, and no list (no
        // ⌘↵). The reveal and the delete are disabled with the reason of the
        // "Révéler…" buttons.
        ui.resource = Some(ObjectKey::namespaced(
            Kind::Secret,
            "payments",
            "db-credentials",
        ));
        let shown = rows(&ui, &source);
        let secret_rows: Vec<&PaletteRow> = shown
            .iter()
            .filter(|row| row.group == Group::ActionsOn)
            .collect();
        assert_eq!(secret_rows.len(), 3);
        assert!(matches!(secret_rows[1].action, RowAction::Reveal(_)));
        assert!(matches!(secret_rows[2].action, RowAction::Delete(_)));
        assert_eq!(
            secret_rows[2].disabled,
            Some((Code::ProtectedIdentityUnconfirmed, Params::new()))
        );
        assert_eq!(secret_rows[1].list, None);
        assert_eq!(
            secret_rows[1].disabled,
            Some((Code::ProtectedIdentityUnconfirmed, Params::new()))
        );
        assert_eq!(secret_rows[0].disabled, None, "Open stays");
        // An object no longer found: the actions of the first one.
        ui.resource = Some(ObjectKey::namespaced(Kind::Pod, "payments", "gone"));
        let shown = rows(&ui, &source);
        assert_eq!(
            shown
                .iter()
                .find(|row| row.group == Group::ActionsOn)
                .and_then(|row| row.object.as_ref())
                .map(|key| key.kind),
            Some(Kind::ExternalSecret)
        );
    }

    /// The highlight stays on its object and its action when the index is rebuilt and
    /// the results move; when its row is gone, the first row is highlighted.
    #[test]
    fn the_highlight_follows_its_row_when_the_results_move() {
        let pod = |name: &str, severity| {
            PaletteEntry::new(
                ObjectKey::namespaced(Kind::Pod, "web", name),
                String::new(),
                severity,
            )
        };
        let build = |entries: Vec<PaletteEntry>| PaletteIndex {
            revision: 1,
            entries,
        };
        let before = build(vec![
            pod("api-a", Severity::Healthy),
            pod("api-b", Severity::Healthy),
            pod("api-c", Severity::Healthy),
        ]);
        let namespaces = NamespaceTarget::None;
        let mut state = UiState::default();
        state.palette.open = true;
        state.palette.query = "api".to_string();
        let shown_for = |state: &UiState, index: &PaletteIndex| {
            let found = matcher::best(&index.entries, "api", RESOURCE_LIMIT);
            let source = RowSources {
                exec_block: &|_: &ObjectKey| None,
                reveal_block: None,
                ..sources(index, &found, &[], &[], &namespaces)
            };
            rows(&state.palette, &source)
        };
        let api_b = ObjectKey::namespaced(Kind::Pod, "web", "api-b");
        // api-b, then its Shell.
        let shown = shown_for(&state, &before);
        highlight(&mut state, &shown, 1);
        assert_eq!(state.palette.resource, Some(api_b.clone()));
        let shown = shown_for(&state, &before);
        let shell = shown
            .iter()
            .position(|row| row.action == RowAction::Shell(api_b.clone()))
            .expect("the Shell of api-b");
        highlight(&mut state, &shown, shell);
        // api-c fails now: it comes first, api-b moves down; the Shell stays api-b's.
        let after = build(vec![
            pod("api-a", Severity::Healthy),
            pod("api-b", Severity::Healthy),
            pod("api-c", Severity::Failing),
        ]);
        let shown = shown_for(&state, &after);
        assert_eq!(
            shown[0].object.as_ref().map(|key| key.name.as_str()),
            Some("api-c")
        );
        let at = cursor(&state.palette, &shown);
        assert_eq!(shown[at].action, RowAction::Shell(api_b.clone()));
        let mut ran = state.clone();
        run_row(&mut ran, &shown[at], None);
        assert_eq!(ran.protected.exec_pending, Some(api_b));
        // api-b is gone: the first row is highlighted, with the first object's actions.
        let gone = build(vec![pod("api-a", Severity::Healthy)]);
        let shown = shown_for(&state, &gone);
        assert_eq!(cursor(&state.palette, &shown), 0);
        assert!(
            shown
                .iter()
                .filter(|row| row.group == Group::ActionsOn)
                .all(|row| row.object.as_ref().map(|key| key.name.as_str()) == Some("api-a"))
        );
    }

    #[test]
    fn an_empty_query_lists_the_screens_and_the_actions() {
        let index = index();
        let go_to = vec![
            GoToItem {
                screen: Screen::Overview,
                label: "Overview".to_string(),
            },
            GoToItem {
                screen: Screen::Pods,
                label: "Pods".to_string(),
            },
        ];
        let actions = vec![ActionItem {
            action: RowAction::SwitchContext,
            label: "Switch context…".to_string(),
        }];
        let namespaces = NamespaceTarget::None;
        let source = sources(&index, &[], &go_to, &actions, &namespaces);
        let shown = rows(&PaletteUi::default(), &source);
        assert_eq!(
            shown.iter().map(|row| &row.action).collect::<Vec<_>>(),
            [
                &RowAction::GoTo(Screen::Overview),
                &RowAction::GoTo(Screen::Pods),
                &RowAction::SwitchContext,
            ]
        );
        // "pod" keeps the screen whose label matches.
        let ui = PaletteUi {
            query: "pod".to_string(),
            ..PaletteUi::default()
        };
        let shown = rows(&ui, &source);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].action, RowAction::GoTo(Screen::Pods));
    }

    #[test]
    fn the_namespace_mode_lists_every_namespace_then_the_matching_ones() {
        let index = index();
        let list = NamespaceTarget::List(vec!["payments".to_string(), "web".to_string()]);
        let source = sources(&index, &[], &[], &[], &list);
        let mut ui = PaletteUi {
            mode: PaletteMode::Namespace,
            ..PaletteUi::default()
        };
        let shown = rows(&ui, &source);
        assert_eq!(shown.len(), 3);
        assert_eq!(shown[0].action, RowAction::Namespace(None));
        ui.query = "pay".to_string();
        let shown = rows(&ui, &source);
        assert_eq!(
            shown.iter().map(|row| &row.action).collect::<Vec<_>>(),
            [&RowAction::Namespace(Some("payments".to_string()))]
        );
        let none = NamespaceTarget::None;
        let source = sources(&index, &[], &[], &[], &none);
        assert!(rows(&ui, &source).is_empty());
    }
}
