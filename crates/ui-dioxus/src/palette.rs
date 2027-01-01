//! The command palette (⌘K), without drawing: its state, its rows and its keys.
//!
//! # Rows
//!
//! With an empty query: "Aller à" (the suggested screens: the dashboard, Issues, Pods,
//! Deployments, the External Secrets view, Applications and Certificates when served,
//! the port-forwards) and "Actions" (change the context, the namespace, open a
//! kubeconfig file, the diagnostic report, the language, the light, the shortcuts sheet).
//! With a query: "Ressources" (the best [`RESOURCE_LIMIT`] objects of the host index,
//! [`crate::matcher`]), "Actions sur <name>" for the highlighted object, the screens
//! whose label matches (every entry of the sidebar: each kind the user can list), "Contextes" (the contexts whose name or host matches, every
//! context when the query matches "Changer de contexte…": Enter opens one through the
//! pick of the context picker, rule L2), then the actions whose label matches. Before
//! a context is open (no-context start), only the contexts (all of them with an empty
//! query) and the actions that need no cluster are listed. In
//! namespace mode ("Changer de namespace…", ⌘⇧N where no namespace token shows; on a
//! list ⌘⇧N opens the popover of its token): "Tous les namespaces" and the namespaces
//! the namespace token offers, filtered by the query; picking one sets that namespace
//! alone for every list ([`crate::lists::set_namespace`]); a screen without the token
//! says so instead ([`NamespaceTarget`]).
//!
//! # Actions
//!
//! An object has only the actions of its kind (the model of the action bar,
//! [`crate::actions`], with "Ouvrir" and "Pourquoi" added), and each calls what the
//! button or key of the window calls: "Ouvrir" (the detail drawer over its own list,
//! [`crate::drawer::open_object`], Enter; a Secret over the screen shown), "Pourquoi ça échoue ?" (only for an object
//! whose severity in the index is failing; `w`: the Why tab of its drawer),
//! "Logs" (`l`, a Pod or a workload), "Shell" (`s`, a Pod: [`crate::keys::start_exec`], so the
//! container chooser, the plugin approval and the confirmation popup all follow; the
//! row is disabled with the reason of the Shell button when exec cannot run), "Afficher
//! les valeurs" (a Secret: its detail opens on its Overview, then its values are read
//! once, as its button does; never disabled: a read that cannot run says why in the
//! detail), "Éditer" (⌘E: the drawer on its YAML tab in edit mode, [`crate::edit`];
//! disabled with the reason of the Éditer button), "Copier la chaîne en Markdown" (`y`:
//! the drawer asks for the chain, which is copied once it is there). ⌘↵ shows the object in its list ([`show_in_list`]):
//! its screen, its row selected once the list shows it. A Secret and an Event show in their
//! generic tables, as their sidebar entries open them (the Secrets table reads the
//! metadata only, never a value); an owner placeholder has no list.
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
use kd_api::rows::Severity;
use kd_api::view::{ListView, NamespaceFilter, TableId, TableSnapshot};
use kd_api::{Code, Command, Kind, ObjectKey, Params};
use kd_shell::palette::PaletteIndex;
use kd_tokens::room::Light;

use crate::drawer::{one_place, open_object, show_list_of};
use crate::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, NavTable, focus_region, go_to,
    open_picker, select_row, start_exec,
};
use crate::matcher::{self, Found};
use crate::release_changes::Wanted;
use crate::source::Frame;
use crate::state::{DetailUi, Region, Screen, ShowPending, UiState};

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
    /// "Logs": the detail of the Pod or of the workload on its Logs tab.
    Logs(ObjectKey),
    /// "Shell": the exec of the `s` key.
    Shell(ObjectKey),
    /// "Afficher les valeurs": the detail of the Secret, then one read of its values.
    ShowValues(ObjectKey),
    /// "Copier la chaîne en Markdown".
    CopyChain(ObjectKey),
    /// "Rapport d'incident…" of the problem the object is part of ([`crate::incident`]).
    Incident(ObjectKey),
    /// "Redirection de port…": the request of `⇧F` (the host answers with the dialog).
    PortForward(ObjectKey),
    /// "Mettre à l'échelle…": the drawer of the workload and the dialog of its replicas.
    Scale(ObjectKey),
    /// "Redémarrer…": the request of the restart (the host answers with its confirmation
    /// popup).
    Restart(ObjectKey),
    /// "Cordonner…", "Décordonner…", "Drainer…", "Déclencher…", "Suspendre…" or
    /// "Reprendre…": the request of the action (the host answers with its confirmation
    /// popup), as its button on the action bar.
    Ask(ObjectKey, crate::actions::ObjectAction),
    /// "Éditer": the YAML tab of the object in edit mode, as ⌘E.
    Edit(ObjectKey),
    /// "Supprimer…": the request of ⌘⌫ (the host answers with its confirmation popup).
    Delete(ObjectKey),
    /// A screen.
    GoTo(Screen),
    /// "Changer de contexte…": the context picker.
    SwitchContext,
    /// A context of "Contextes": opens it as a pick of the context picker does.
    OpenContext(String),
    /// "Ouvrir un fichier kubeconfig…": the picker, and the open panel.
    OpenKubeconfigFile,
    /// "Créer depuis un YAML…": its editor opens ([`crate::create`]).
    Create,
    /// "Langue…": the language menu of the sidebar foot.
    Language,
    /// "Mode clair", "Mode sombre", or "Mode automatique" (`None`: the one of the system).
    Light(Option<Light>),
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
    /// "Historique Prometheus…" ([`crate::prometheus_setting`]).
    PrometheusHistory,
    /// A namespace of the list shown (`None`: every namespace).
    Namespace(Option<String>),
}

impl RowAction {
    /// The action of the shared model this row stands for ([`crate::actions`]), for an
    /// action of an object.
    pub fn object_action(&self) -> Option<crate::actions::ObjectAction> {
        use crate::actions::ObjectAction;
        match self {
            RowAction::Logs(_) => Some(ObjectAction::Logs),
            RowAction::Shell(_) => Some(ObjectAction::Shell),
            RowAction::PortForward(_) => Some(ObjectAction::PortForward),
            RowAction::Scale(_) => Some(ObjectAction::Scale),
            RowAction::Restart(_) => Some(ObjectAction::Restart),
            RowAction::Ask(_, action) => Some(*action),
            RowAction::ShowValues(_) => Some(ObjectAction::ShowValues),
            RowAction::Edit(_) => Some(ObjectAction::Edit),
            RowAction::Delete(_) => Some(ObjectAction::Delete),
            RowAction::CopyChain(_) => Some(ObjectAction::CopyChain),
            _ => None,
        }
    }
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
    /// The list screen of the object, `None` when it has none from the palette (an
    /// owner placeholder, a kind the sidebar does not offer).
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
    /// It is listed with an empty query too (the other screens wait for a query that
    /// matches their label).
    pub suggested: bool,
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
    /// The screen shown has no namespace token (the dashboard, the port-forwards, a
    /// detail, a kind without namespaces).
    None,
    /// The namespace token offers these namespaces (the same on every list).
    List(Vec<String>),
}

/// Why an action of an object is disabled, `None` when it is enabled
/// ([`crate::actions::block`]).
pub type ActionBlock<'a> =
    dyn Fn(&ObjectKey, crate::actions::ObjectAction) -> Option<(Code, Params)> + 'a;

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
    /// Why an action of an object is disabled: the gate of the button it stands for
    /// on the action bar of the drawer ([`crate::actions::block`]), a refusal of the host for
    /// this object included. Asked only for an action that has a gate.
    pub block: &'a ActionBlock<'a>,
    /// The state the app holds of an object ([`crate::actions::state_of`]): it picks
    /// "Cordonner…" or "Décordonner…", "Suspendre…" or "Reprendre…".
    pub state: &'a dyn Fn(&ObjectKey) -> crate::actions::ObjectState,
    /// Whether the object is part of a problem ([`crate::incident::issue_about`]).
    pub in_problem: &'a dyn Fn(&ObjectKey) -> bool,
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
            let failing = entry.severity == Severity::Failing;
            let state = (sources.state)(&entry.key);
            let mut actions = object_actions_in(&entry.key, list, failing, state);
            if (sources.in_problem)(&entry.key) {
                // After "Open" and "Why?", before the actions of its kind.
                let after =
                    |action: &RowAction| !matches!(action, RowAction::Open(_) | RowAction::Why(_));
                let at = actions.iter().position(after).unwrap_or(actions.len());
                actions.insert(at, RowAction::Incident(entry.key.clone()));
            }
            for action in actions {
                // The gate of the shared model: the reason of the button it stands for.
                let disabled = action
                    .object_action()
                    .filter(|action| action.gate().is_some())
                    .and_then(|action| (sources.block)(&entry.key, action));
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
    let go_to = sources.go_to.iter().filter(|item| {
        if query.is_empty() {
            item.suggested
        } else {
            matches(&item.label)
        }
    });
    for item in go_to {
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

/// The actions of an object, in order: "Ouvrir", "Pourquoi ça échoue ?" when it fails
/// (`failing`: its severity in the index) and its kind has a "Why?" (a Pod or an
/// ExternalSecret in its list, an Application or a Certificate in its detail), then the
/// actions of its kind from the shared model ([`crate::actions::of`]: Logs, Shell,
/// "Redirection de port…", "Mettre à l'échelle…", "Redémarrer…", "Cordonner…" and
/// "Drainer…" of a Node, "Déclencher…" and "Suspendre…" of a CronJob, "Afficher les
/// valeurs", "Éditer", "Copier la chaîne"), and "Supprimer…" last. "Copier le nom" is
/// not a row: the palette has the name in its field already.
pub fn object_actions(key: &ObjectKey, list: Option<Screen>, failing: bool) -> Vec<RowAction> {
    object_actions_in(key, list, failing, crate::actions::ObjectState::default())
}

/// The actions of an object in `state` ([`object_actions`]; "Décordonner…" for a
/// cordoned Node, "Reprendre…" for a suspended CronJob).
pub fn object_actions_in(
    key: &ObjectKey,
    list: Option<Screen>,
    failing: bool,
    state: crate::actions::ObjectState,
) -> Vec<RowAction> {
    use crate::actions::ObjectAction;
    let mut actions = vec![RowAction::Open(key.clone())];
    let why = failing
        && match key.kind {
            Kind::Pod | Kind::ExternalSecret => list.is_some(),
            kind => DetailTab::has_why(kind),
        };
    if why {
        actions.push(RowAction::Why(key.clone()));
    }
    let model = crate::actions::of_in(key, state);
    for action in &model {
        let row = match action {
            ObjectAction::Logs => RowAction::Logs(key.clone()),
            ObjectAction::Shell => RowAction::Shell(key.clone()),
            ObjectAction::PortForward => RowAction::PortForward(key.clone()),
            ObjectAction::Scale => RowAction::Scale(key.clone()),
            ObjectAction::Restart => RowAction::Restart(key.clone()),
            ObjectAction::Cordon
            | ObjectAction::Uncordon
            | ObjectAction::Drain
            | ObjectAction::Trigger
            | ObjectAction::Suspend
            | ObjectAction::Resume
            | ObjectAction::Refresh
            | ObjectAction::Sync
            | ObjectAction::Resync
            | ObjectAction::Renew
            | ObjectAction::Rollout(_)
            | ObjectAction::Rollback
            | ObjectAction::Upgrade => RowAction::Ask(key.clone(), *action),
            ObjectAction::ShowValues => RowAction::ShowValues(key.clone()),
            ObjectAction::Edit => RowAction::Edit(key.clone()),
            ObjectAction::CopyChain => RowAction::CopyChain(key.clone()),
            ObjectAction::Delete
            | ObjectAction::CopyName
            // The bar of a rule has them: they need what the page read.
            | ObjectAction::PolicyMode
            | ObjectAction::PolicyExcept => continue,
        };
        actions.push(row);
    }
    if model.contains(&ObjectAction::Delete) {
        actions.push(RowAction::Delete(key.clone()));
    }
    actions
}

/// The list screen of an object, from the kinds the cluster serves: the screen of its
/// sidebar entry (Pods, the External Secrets view, the generic table of its kind; a
/// Secret its generic table, which reads the metadata only). `None` for an owner
/// placeholder and for a kind the sidebar does not offer.
pub fn list_screen(key: &ObjectKey, kinds: &kd_api::resources::KindList) -> Option<Screen> {
    match key.kind {
        Kind::Pod => Some(Screen::Pods),
        Kind::ExternalSecret => Some(Screen::ExternalSecrets),
        Kind::Owner => None,
        Kind::Resource(id) => kinds.get(id).map(|kind| Screen::Kind(kind.id)),
        other => kinds
            .by_kind(other)
            .filter(|kind| !kind.dedicated_page)
            .map(|kind| Screen::Kind(kind.id)),
    }
}

/// The focus target of the place the keyboard is now: the field of the context picker
/// while it is open, the question field of the assistant, the filter of the list or a field
/// of the drawer when they have it, else the region.
pub fn focus_target(ui: &UiState) -> FocusTarget {
    if ui.picker.open {
        return FocusTarget::PickerSearch;
    }
    if ui.assistant.focused {
        return FocusTarget::Composer;
    }
    let field = match ui.focus {
        Region::Table if ui.table(ui.active_table()).filter_focused => Some(FocusTarget::Filter),
        Region::Detail => ui.detail.as_ref().and_then(field_of_drawer),
        _ => None,
    };
    field.unwrap_or(FocusTarget::of_region(ui.focus))
}

/// The text field of the tab shown that has the keyboard, as [`DetailUi::typing`] reads it.
fn field_of_drawer(detail: &DetailUi) -> Option<FocusTarget> {
    let (field, focused) = match detail.tab {
        DetailTab::Logs => (FocusTarget::LogSearch, detail.logs.search.focused),
        DetailTab::Yaml => (
            FocusTarget::Editor,
            detail.edit.as_ref().is_some_and(|edit| edit.focused),
        ),
        DetailTab::Files => (FocusTarget::FilesPath, detail.files.path_focused),
        DetailTab::Resources => (FocusTarget::ArgoFilter, detail.argo.filter_focused),
        _ => return None,
    };
    focused.then_some(field)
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
    if !ui.picker.pinned {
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

/// Closes the palette without moving the focus (an action moves it; so does
/// "Continuer l'édition", [`crate::edit::hold_leave`]).
pub(crate) fn close_quietly(ui: &mut UiState) -> Vec<Effect> {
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
/// shortcuts sheet): the filter of the list and the search of the logs take it again at
/// once, the other fields when the webview gives it to them.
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
/// an object without list, an owner placeholder).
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
        RowAction::Open(key) => open_object(ui, row.list, key, DetailTab::Overview),
        RowAction::Logs(key) => open_object(ui, row.list, key, DetailTab::Logs),
        RowAction::Shell(pod) => one_place(ui, |ui| {
            let mut acted = show_list_of(ui, row.list, &pod);
            let table = ui.active_table();
            acted.extend(start_exec(ui, table, pod));
            acted
        }),
        RowAction::ShowValues(secret) => {
            // The drawer first: the host reads only the Secret open in the drawer.
            let command = crate::secret_values::show(&secret);
            let mut acted = open_object(ui, row.list, secret, DetailTab::Overview);
            let table = ui.active_table();
            acted.push(Effect::Send { table, command });
            acted
        }
        RowAction::Why(key) => open_object(ui, row.list, key, DetailTab::Why),
        // The drawer asks for the chain (its Why tab), copied once it is there.
        RowAction::CopyChain(key) => match row.list {
            Some(_) => {
                let mut acted = open_object(ui, row.list, key, DetailTab::Overview);
                acted.extend(crate::keys::copy_detail_chain(ui, false));
                acted
            }
            None => Vec::new(),
        },
        RowAction::PortForward(key) => shared(
            table,
            &key,
            crate::actions::ObjectAction::PortForward,
            ui.language,
        ),
        RowAction::Restart(key) => shared(
            table,
            &key,
            crate::actions::ObjectAction::Restart,
            ui.language,
        ),
        // The drawer over its list, with the change to prepare.
        RowAction::Ask(key, action) if kd_api::helm::is_release(key.kind) => {
            let mut acted = open_object(ui, row.list, key.clone(), DetailTab::Overview);
            let wanted = match action {
                crate::actions::ObjectAction::Upgrade => Wanted::Upgrade,
                _ => Wanted::Rollback { to: None },
            };
            acted.extend(crate::release_changes::start(ui, table, key, wanted));
            acted
        }
        RowAction::Ask(key, action) => shared(table, &key, action, ui.language),
        RowAction::Delete(key) => shared(
            table,
            &key,
            crate::actions::ObjectAction::Delete,
            ui.language,
        ),
        // The drawer over its list (its detail brings the replicas the dialog starts
        // from), then the dialog.
        RowAction::Scale(key) => {
            let mut acted = open_object(ui, row.list, key.clone(), DetailTab::Overview);
            acted.extend(crate::protected::open_scale(ui, &key));
            acted
        }
        // The drawer over its list, its YAML tab in edit mode (a Secret over the screen
        // shown, as "Ouvrir").
        RowAction::Edit(key) => {
            let mut acted = open_object(ui, row.list, key.clone(), DetailTab::Yaml);
            let table = crate::drawer::table_of(&key);
            acted.extend(crate::edit::start(ui, table, key));
            acted
        }
        RowAction::GoTo(screen) => go_to(ui, screen),
        RowAction::SwitchContext => open_picker(ui, current_context.map(str::to_string)),
        RowAction::OpenContext(name) => vec![Effect::PickContext(name)],
        RowAction::Create => crate::create::open(ui),
        RowAction::OpenKubeconfigFile => {
            let mut acted = if ui.picker.open {
                Vec::new()
            } else {
                open_picker(ui, current_context.map(str::to_string))
            };
            acted.extend(crate::picker::open_file());
            acted
        }
        RowAction::Language => Vec::new(),
        RowAction::Light(chosen) => {
            ui.light.chosen = chosen;
            vec![Effect::SaveLight(chosen)]
        }
        RowAction::SwitchNamespace => Vec::new(),
        RowAction::Diagnostic => vec![Effect::OpenDiagnostic],
        RowAction::Incident(key) => vec![Effect::OpenIncident(Some(key))],
        RowAction::Assistant => crate::assistant::open(ui),
        RowAction::AssistantSettings => vec![Effect::OpenAssistantSettings],
        RowAction::PrometheusHistory => crate::prometheus_setting::open(ui),
        // The focus the palette came from stays where the sheet gives it back.
        RowAction::Shortcuts => crate::shortcuts::show_sheet(ui),
        RowAction::Namespace(namespace) => set_namespace(ui, namespace),
    };
    // The settings dialog of the assistant gives the focus to its first empty field, the
    // editor of a creation to its text, the setting of Prometheus to its field.
    let moves_focus = matches!(row.action, RowAction::Create | RowAction::PrometheusHistory)
        || acted
            .iter()
            .any(|effect| matches!(effect, Effect::Focus(_) | Effect::OpenAssistantSettings));
    effects.extend(acted);
    if !moves_focus {
        effects.extend(return_focus(ui));
    }
    effects
}

/// The request of an action of the shared model that asks the host
/// ([`crate::actions::command`]): the port-forward dialog, the popup of a restart, a
/// cordon, a drain (its script in `language`), a trigger, a suspend or a delete.
fn shared(
    table: TableId,
    key: &ObjectKey,
    action: crate::actions::ObjectAction,
    language: kd_catalog::Locale,
) -> Vec<Effect> {
    crate::actions::command(key, action, language)
        .map(|command| vec![Effect::Send { table, command }])
        .unwrap_or_default()
}

/// Shows `key` in its list `screen` (⌘↵, "Voir dans la liste"): the screen as its
/// sidebar entry shows it, then its row is selected once the list holds it
/// ([`resolve_show_pending`]).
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

/// Selects the row of a pending "Voir dans la liste" (or of an object opened in its
/// drawer from elsewhere) once `view`, the list shown, holds it. `filtered`: the list
/// hides some rows (a filter text, a namespace or a saved view); they are cleared once,
/// so that the row can show, unless the user has limited the list since. `alone`: the list was
/// read in each namespace picked alone (V3), and what the others hold is not known. Dropped after
/// [`crate::state::SHOW_PENDING_TIMEOUT`], or once another screen or the drawer of
/// another object is shown.
pub fn resolve_show_pending(
    ui: &mut UiState,
    view: &dyn NavTable,
    filtered: bool,
    alone: bool,
) -> Vec<Effect> {
    let Some(pending) = ui.show_pending.clone() else {
        return Vec::new();
    };
    let other_drawer = ui
        .detail
        .as_ref()
        .is_some_and(|detail| detail.key != pending.key);
    if ui.screen != pending.screen || other_drawer {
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
    let mut effects = crate::lists::set_view(ui, table, ListView::All);
    effects.push(Effect::Send {
        table,
        command: Command::SetFilter {
            table,
            text: String::new(),
            words: Default::default(),
        },
    });
    // The namespace is the one of every list, and it is saved: it stays unless it hides the row.
    // It never hides an object that is in none.
    if let Some(namespace) = pending.key.namespace.as_deref()
        && !ui.namespace.allows(Some(namespace))
    {
        let mut shown = NamespaceFilter::all();
        // The list of every namespace may be refused: the one of the object comes beside them.
        if alone {
            shown = ui.namespace.clone();
            shown.insert(namespace);
        }
        effects.extend(crate::lists::set_namespace(ui, shown));
    }
    effects
}

/// [`resolve_show_pending`] over the list that `frame` has for the screen shown.
pub fn resolve_in_frame(ui: &mut UiState, frame: &Frame) -> Vec<Effect> {
    // An object without a list of its own (a Secret) opens over another one, whose filters do
    // not speak of it.
    let Some(pending) = ui.show_pending.as_ref() else {
        return Vec::new();
    };
    let own = list_screen(&pending.key, &frame.kinds) == Some(pending.screen);
    let namespace = pending.key.namespace.clone();
    match ui.screen.table() {
        TableId::Pods => {
            let view = frame.pods.as_ref();
            resolve_show_pending(ui, view, own && hides_rows(view), false)
        }
        TableId::ExternalSecrets => {
            let view = frame.external_secrets.as_ref();
            resolve_show_pending(ui, view, own && hides_rows(view), false)
        }
        TableId::Resources => {
            let kind_view = frame.kind_view.as_ref();
            // The table of another kind, until the host has opened this one.
            let same_kind = kind_view.kind.is_some() && kind_view.kind == ui.screen.kind();
            let view = &kind_view.table;
            // Its count is the one of the namespaces it was read in.
            let namespace = namespace.as_deref();
            let alone = !kind_view.scope.allows(namespace) && !ui.namespace.allows(namespace);
            let filtered = own && same_kind && (alone || hides_rows(view));
            resolve_show_pending(ui, view, filtered, alone)
        }
    }
}

/// Whether the filter text, the namespaces or the saved view of `table` hide some of its rows.
fn hides_rows<R>(table: &TableSnapshot<R>) -> bool {
    let limited =
        !table.filter.is_empty() || !table.namespace.is_all() || table.view != ListView::All;
    limited && table.rows.len() < table.unfiltered_count as usize + table.greyed as usize
}

/// Sets the namespace of every list from the list shown (that one namespace alone, or
/// every namespace), as the popover of its namespace token does
/// ([`crate::lists::set_namespace`]); nothing on a screen without that token.
fn set_namespace(ui: &mut UiState, namespace: Option<String>) -> Vec<Effect> {
    let of_page = crate::lists::token_of_page(ui);
    if !crate::lists::shows_namespace_token(ui.screen, ui.list_covered(), of_page) {
        return Vec::new();
    }
    let namespace = NamespaceFilter::from_names(namespace);
    let mut effects = crate::lists::set_namespace(ui, namespace);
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
            block: &|_: &ObjectKey, _: crate::actions::ObjectAction| {
                Some((Code::ProtectedIdentityUnconfirmed, Params::new()))
            },
            state: &|_: &ObjectKey| crate::actions::ObjectState::default(),
            in_problem: &|_: &ObjectKey| false,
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
            suggested: true,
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
        // The failing ExternalSecret first, its actions (Open, Why, Resync, Edit, Copy,
        // Delete), nothing else matches "db".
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
                Group::ActionsOn,
                Group::ActionsOn,
            ]
        );
        assert_eq!(
            shown[0].object.as_ref().map(|key| key.kind),
            Some(Kind::ExternalSecret)
        );
        assert!(matches!(shown[4].action, RowAction::Why(_)));
        // The healthy Pod highlighted: Open, Logs, Shell (disabled with its reason),
        // Port-forward, Edit (disabled with the same reason), Copy, then Delete, last.
        // No "Pourquoi": it does not fail.
        ui.resource = Some(ObjectKey::namespaced(Kind::Pod, "payments", "db-proxy-0"));
        let shown = rows(&ui, &source);
        let actions: Vec<&RowAction> = shown
            .iter()
            .filter(|row| row.group == Group::ActionsOn)
            .map(|row| &row.action)
            .collect();
        assert_eq!(actions.len(), 7);
        assert!(matches!(actions[1], RowAction::Logs(_)));
        assert!(matches!(actions[4], RowAction::Edit(_)));
        assert!(
            !actions
                .iter()
                .any(|action| matches!(action, RowAction::Why(_)))
        );
        assert!(matches!(actions[6], RowAction::Delete(_)));
        // The same Pod failing: "Pourquoi" right after "Ouvrir".
        let failing = object_actions(
            &ObjectKey::namespaced(Kind::Pod, "payments", "db-proxy-0"),
            Some(Screen::Pods),
            true,
        );
        assert!(matches!(failing[1], RowAction::Why(_)));
        assert_eq!(failing.len(), 8);
        // Shell and Edit: disabled with the reason of their buttons.
        let gated: Vec<&PaletteRow> = shown
            .iter()
            .filter(|row| matches!(row.action, RowAction::Shell(_) | RowAction::Edit(_)))
            .collect();
        assert_eq!(gated.len(), 2);
        for row in gated {
            assert_eq!(
                row.disabled,
                Some((Code::ProtectedIdentityUnconfirmed, Params::new()))
            );
        }
        // A Secret: Open, "Afficher les valeurs", "Éditer" and "Supprimer…" only, and no
        // list (no ⌘↵). The edit and the delete are disabled with the reason of ⌘E and
        // ⌘⌫; reading the values never is (a read that cannot run says why in the
        // detail).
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
        assert_eq!(secret_rows.len(), 4);
        assert!(matches!(secret_rows[1].action, RowAction::ShowValues(_)));
        assert!(matches!(secret_rows[2].action, RowAction::Edit(_)));
        assert!(matches!(secret_rows[3].action, RowAction::Delete(_)));
        for row in &secret_rows[2..] {
            assert_eq!(
                row.disabled,
                Some((Code::ProtectedIdentityUnconfirmed, Params::new()))
            );
        }
        assert_eq!(secret_rows[1].list, None);
        assert_eq!(
            secret_rows[1].disabled, None,
            "reading the values is never disabled"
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

    /// A row of "Actions sur …" is disabled by the gate of its action for its object,
    /// as the button it stands for: a refusal of the host for the delete of this Pod
    /// disables its "Supprimer…" only.
    #[test]
    fn an_action_row_takes_the_gate_of_its_object_and_action() {
        use crate::actions::ObjectAction;
        let index = index();
        let found = matcher::best(&index.entries, "db", RESOURCE_LIMIT);
        let namespaces = NamespaceTarget::None;
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "db-proxy-0");
        let refused = (Code::RbacForbidden, Params::new());
        let block = |key: &ObjectKey, action: ObjectAction| {
            (key == &pod && action == ObjectAction::Delete).then(|| refused.clone())
        };
        let source = RowSources {
            block: &block,
            ..sources(&index, &found, &[], &[], &namespaces)
        };
        let ui = PaletteUi {
            query: "db".to_string(),
            resource: Some(pod.clone()),
            ..PaletteUi::default()
        };
        let shown = rows(&ui, &source);
        let disabled = |wanted: fn(&RowAction) -> bool| {
            shown
                .iter()
                .find(|row| row.group == Group::ActionsOn && wanted(&row.action))
                .map(|row| row.disabled.clone())
                .expect("the row")
        };
        assert_eq!(
            disabled(|action| matches!(action, RowAction::Delete(_))),
            Some(refused.clone())
        );
        assert_eq!(
            disabled(|action| matches!(action, RowAction::Shell(_))),
            None
        );
        assert_eq!(
            disabled(|action| matches!(action, RowAction::PortForward(_))),
            None
        );
    }

    /// "Incident report…" is on an object that is part of a problem only, after "Open" and
    /// "Why?".
    #[test]
    fn an_object_of_a_problem_has_its_incident_report() {
        let index = index();
        let found = matcher::best(&index.entries, "db", RESOURCE_LIMIT);
        let namespaces = NamespaceTarget::None;
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "db-proxy-0");
        let mut ui = UiState::default();
        ui.palette.query = "db".to_string();
        ui.palette.resource = Some(pod.clone());
        let in_problem = |key: &ObjectKey| key == &pod;
        let source = RowSources {
            in_problem: &in_problem,
            ..sources(&index, &found, &[], &[], &namespaces)
        };
        let shown = rows(&ui.palette, &source);
        let actions: Vec<_> = shown
            .iter()
            .filter(|row| row.group == Group::ActionsOn)
            .collect();
        let report = RowAction::Incident(pod.clone());
        let at = actions.iter().position(|row| row.action == report);
        let at = at.expect("the row of the report");
        assert!(matches!(
            actions[at - 1].action,
            RowAction::Open(_) | RowAction::Why(_)
        ));
        let effects = run_row(&mut ui, actions[at], None);
        assert!(effects.contains(&Effect::OpenIncident(Some(pod.clone()))));
        let calm = sources(&index, &found, &[], &[], &namespaces);
        assert!(
            !rows(&ui.palette, &calm)
                .iter()
                .any(|row| row.action == report)
        );
    }

    /// A Deployment has "Mettre à l'échelle…" and "Redémarrer…" before "Éditer", with
    /// "Supprimer…" last; the scale opens its drawer and its dialog (nothing sent), the
    /// restart only asks the host.
    #[test]
    fn a_workload_has_its_scale_and_restart_rows() {
        let id = kd_api::resources::ResourceId::of("apps", "deployments");
        let deployment = ObjectKey::namespaced(Kind::Resource(id), "payments", "api");
        let list = Some(Screen::Kind(id));
        let actions = object_actions(&deployment, list, false);
        let at = |wanted: fn(&RowAction) -> bool| {
            actions
                .iter()
                .position(wanted)
                .expect("the row of the action")
        };
        let scale = at(|action| matches!(action, RowAction::Scale(_)));
        let restart = at(|action| matches!(action, RowAction::Restart(_)));
        let edit = at(|action| matches!(action, RowAction::Edit(_)));
        assert!(scale < restart && restart < edit);
        assert!(matches!(actions.last(), Some(RowAction::Delete(_))));
        let daemon_set = ObjectKey::namespaced(
            Kind::Resource(kd_api::resources::ResourceId::of("apps", "daemonsets")),
            "payments",
            "agent",
        );
        let actions = object_actions(&daemon_set, None, false);
        assert!(actions.contains(&RowAction::Restart(daemon_set.clone())));
        assert!(!actions.contains(&RowAction::Scale(daemon_set)));

        let row = |action: RowAction| PaletteRow {
            group: Group::ActionsOn,
            action,
            object: Some(deployment.clone()),
            found: None,
            list,
            disabled: None,
        };
        let mut ui = UiState::default();
        let effects = run_row(&mut ui, &row(RowAction::Scale(deployment.clone())), None);
        assert!(
            !effects.iter().any(|effect| matches!(
                effect,
                Effect::Send {
                    command: Command::RequestProtectedAction { .. },
                    ..
                }
            )),
            "{effects:?}"
        );
        assert_eq!(
            ui.detail.as_ref().map(|detail| &detail.key),
            Some(&deployment)
        );
        assert_eq!(
            ui.protected.scale.as_ref().map(|dialog| &dialog.object),
            Some(&deployment)
        );
        let mut ui = UiState::default();
        let effects = run_row(&mut ui, &row(RowAction::Restart(deployment.clone())), None);
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::Send {
                command: Command::RequestProtectedAction {
                    action: kd_api::protected::ProtectedAction::Restart { object }
                },
                ..
            } if object == &deployment
        )));
        // A disabled row does nothing.
        let mut ui = UiState::default();
        let disabled = PaletteRow {
            disabled: Some((Code::ProtectedOffline, Params::new())),
            ..row(RowAction::Scale(deployment.clone()))
        };
        assert!(run_row(&mut ui, &disabled, None).is_empty());
        assert!(ui.protected.scale.is_none());
    }

    /// A Node has "Cordonner…" (or "Décordonner…" in the state held) and "Drainer…", a
    /// CronJob "Déclencher…" and "Suspendre…" (or "Reprendre…"), before "Éditer"; each
    /// only asks the host, the drain in the language of the UI.
    #[test]
    fn a_node_and_a_cron_job_have_the_rows_of_their_state() {
        use crate::actions::{ObjectAction, ObjectState};
        use kd_api::resources::ResourceId;
        let node = ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), "worker-1");
        let cron_job = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("batch", "cronjobs")),
            "payments",
            "backup",
        );
        let ask = |key: &ObjectKey, action| RowAction::Ask(key.clone(), action);
        let cordoned = ObjectState {
            cordoned: true,
            ..ObjectState::default()
        };
        assert_eq!(
            object_actions(&node, None, false),
            vec![
                RowAction::Open(node.clone()),
                ask(&node, ObjectAction::Cordon),
                ask(&node, ObjectAction::Drain),
                RowAction::Edit(node.clone()),
                RowAction::Delete(node.clone()),
            ]
        );
        assert_eq!(
            object_actions_in(&node, None, false, cordoned)[1],
            ask(&node, ObjectAction::Uncordon)
        );
        let suspended = ObjectState {
            suspended: true,
            ..ObjectState::default()
        };
        assert_eq!(
            object_actions_in(&cron_job, None, false, suspended),
            vec![
                RowAction::Open(cron_job.clone()),
                ask(&cron_job, ObjectAction::Trigger),
                ask(&cron_job, ObjectAction::Resume),
                RowAction::Edit(cron_job.clone()),
                RowAction::Delete(cron_job.clone()),
            ]
        );
        // Run: the request of the host only (its popup comes before anything is sent).
        let row = |action: RowAction| PaletteRow {
            group: Group::ActionsOn,
            action,
            object: None,
            found: None,
            list: None,
            disabled: None,
        };
        let mut ui = UiState {
            language: kd_catalog::Locale::Fr,
            ..UiState::default()
        };
        let table = ui.active_table();
        let effects = run_row(&mut ui, &row(ask(&node, ObjectAction::Drain)), None);
        let sent: Vec<&Command> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send { command, .. } => Some(command),
                _ => None,
            })
            .collect();
        assert_eq!(
            sent,
            vec![&Command::RequestProtectedAction {
                action: kd_api::protected::ProtectedAction::Drain {
                    object: node.clone(),
                    language: "fr".to_string(),
                },
            }]
        );
        let effects = run_row(&mut ui, &row(ask(&cron_job, ObjectAction::Trigger)), None);
        assert!(effects.contains(&Effect::Send {
            table,
            command: Command::RequestProtectedAction {
                action: kd_api::protected::ProtectedAction::Trigger {
                    object: cron_job.clone()
                },
            },
        }));
        // Disabled: nothing.
        let disabled = PaletteRow {
            disabled: Some((Code::ProtectedOffline, Params::new())),
            ..row(ask(&node, ObjectAction::Cordon))
        };
        assert!(run_row(&mut ui, &disabled, None).is_empty());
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
                block: &|_: &ObjectKey, _: crate::actions::ObjectAction| None,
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

    /// A Secret and an Event show in the generic table of their kind, as their sidebar
    /// entries open them (the Secrets table reads the metadata only); a kind the
    /// discovery does not serve has no list.
    #[test]
    fn secrets_and_events_have_their_generic_tables() {
        use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
        let kind = |plural: &str, kind: Kind, category| {
            let id = ResourceId::of("", plural);
            ResourceKind {
                id,
                kind,
                name: plural.to_string(),
                group: String::new(),
                version: "v1".to_string(),
                plural: plural.to_string(),
                namespaced: true,
                can_list: true,
                can_watch: true,
                category,
                dedicated_page: false,
            }
        };
        let kinds = KindList {
            kinds: vec![
                kind("secrets", Kind::Secret, KindCategory::Config),
                kind("events", Kind::Event, KindCategory::Cluster),
            ],
            ..KindList::default()
        };
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "db-credentials");
        let event = ObjectKey::namespaced(Kind::Event, "payments", "api.1");
        assert_eq!(
            list_screen(&secret, &kinds),
            Some(Screen::Kind(ResourceId::of("", "secrets")))
        );
        assert_eq!(
            list_screen(&event, &kinds),
            Some(Screen::Kind(ResourceId::of("", "events")))
        );
        assert_eq!(list_screen(&secret, &KindList::default()), None);
    }

    #[test]
    fn an_empty_query_lists_the_screens_and_the_actions() {
        let index = index();
        let go_to = vec![
            GoToItem {
                screen: Screen::Overview,
                label: "Overview".to_string(),
                suggested: true,
            },
            GoToItem {
                screen: Screen::Pods,
                label: "Pods".to_string(),
                suggested: true,
            },
            GoToItem {
                screen: Screen::Kind(kd_api::resources::ResourceId::of("", "podtemplates")),
                label: "PodTemplates".to_string(),
                suggested: false,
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
        // "pod" keeps the screens whose label matches, the one not suggested too.
        let ui = PaletteUi {
            query: "pod".to_string(),
            ..PaletteUi::default()
        };
        let shown = rows(&ui, &source);
        assert_eq!(
            shown.iter().map(|row| &row.action).collect::<Vec<_>>(),
            [
                &RowAction::GoTo(Screen::Pods),
                &RowAction::GoTo(Screen::Kind(kd_api::resources::ResourceId::of(
                    "",
                    "podtemplates"
                ))),
            ]
        );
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
