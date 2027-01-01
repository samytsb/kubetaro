//! The list screens (Triage), without drawing: the saved views of each list (the tabs
//! of its main bar, keys `1` to `4`) and the filter tokens of its filter row.
//!
//! # Saved views
//!
//! Each list has "All" and the views its rows can be sorted into, counted by the core
//! from what it already holds (`TableSnapshot::view_counts`, no request):
//!
//! | List | Views after "All" |
//! |---|---|
//! | Pods | Failing, Pending, Restarting ([`ListView::PODS`]) |
//! | External Secrets | Failing, Late ([`ListView::EXTERNAL_SECRETS`]) |
//! | Argo CD, cert-manager, a generic kind | from the hook of the kind in kd-core (`KindView::views`): Degraded, Out of sync, Progressing; Not ready, Expiring; Unavailable, Progressing (Deployments); Failing, Pending (PersistentVolumeClaims); Failing and/or Warning, as the severity of the kind can give them; none otherwise |
//!
//! A list whose only view is "All" has no tabs. A view with no row keeps its tab (its
//! count is 0) and the list says so. The view is sent to the core (`SetView`), which
//! filters with the namespace and the filter text: switching views is a filter change
//! of the core, which takes milliseconds at 50 000 Pods
//! (`crates/core/tests/engine/table_view.rs`).
//!
//! # Tokens
//!
//! Everything that filters a list is visible in its filter row: the namespace token
//! (always there: "Namespace tous ▾", the one namespace picked, or "3 namespaces"; its ×
//! once a namespace is picked), the status token of a view other than "All" (its × goes
//! back to "All"), then the filter text.
//!
//! # One namespace choice for every list
//!
//! The namespaces are one choice ([`UiState::namespace`], a sorted set: empty is every
//! namespace), the same on every namespaced list: Pods, External Secrets, every generic
//! kind (Events included) and Issues. Every place that picks them (the popover of the
//! token, the palette, the namespace crumb of a detail, a namespace row of the
//! dashboard, "show in list" clearing it) goes through [`set_namespace`], which sends
//! one command per table of the host ([`namespace_commands`]): the core filters each
//! table in memory, and the issue list is narrowed by the UI
//! ([`crate::issues::narrowed`]). It stays when another kind opens.
//!
//! The choice belongs to the context: each pick is saved for it in `preferences.toml`
//! ([`Effect::SaveNamespaces`]), a context opened again (or at launch) gets its own
//! back ([`saved_namespaces`]), and a namespace the cluster no longer lists is dropped
//! quietly ([`drop_vanished_namespaces`]).
//!
//! # The popover of the token
//!
//! A click on the token, ⌘⇧N on a list or "Choisir…" of the namespace cap line opens it
//! ([`open_namespace_menu`]): "Tous les namespaces" on top, a search field, then one
//! checkbox per namespace, those chosen when it opened first ([`namespace_menu_rows`]).
//! Its keys ([`namespace_menu_key`]): the arrows move, Space toggles, Enter and Escape
//! close; each toggle applies at once. Its choices ([`namespace_choices`]) are the
//! namespaces of the cluster when the host may list them
//! (`KindList::namespaces`, a metadata-only list held by the host), else the default
//! namespace of the context and the namespaces seen in the rows.

use std::collections::BTreeSet;

use kd_api::resources::KindView;
use kd_api::rows::EsoSyncState;
use kd_api::search::ShownWords;
use kd_api::view::{ListView, NamespaceFilter, TableId};
use kd_api::{Command, Kind};
use kd_catalog::{Catalog, Locale};

use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, KeyOutcome};
use crate::source::Frame;
use crate::state::{Region, Screen, UiState};

/// The tables of the host a namespace pick goes to: every namespaced list it filters.
pub const NAMESPACED_TABLES: [TableId; 3] =
    [TableId::Pods, TableId::ExternalSecrets, TableId::Resources];

/// The saved views of the list of `screen`, "All" first: the fixed views of the Pods and
/// ExternalSecrets lists, or those the core announces for the kind of a generic table
/// (`kind_views`, read from the kind view of that screen). The dashboard, Issues and
/// the port-forwards have none.
pub fn views(screen: Screen, kind_views: &[ListView]) -> Vec<ListView> {
    let more: &[ListView] = match screen {
        Screen::Issues
        | Screen::Changes
        | Screen::Access
        | Screen::Sizing
        | Screen::Scans
        | Screen::Compliance
        | Screen::Talk
        | Screen::Upgrade
        | Screen::Compare
        | Screen::Clusters
        | Screen::Overview
        | Screen::PortForwards => {
            return Vec::new();
        }
        Screen::Pods => &ListView::PODS,
        Screen::ExternalSecrets => &ListView::EXTERNAL_SECRETS,
        Screen::Kind(_) => kind_views,
    };
    std::iter::once(ListView::All)
        .chain(more.iter().copied().filter(|view| *view != ListView::All))
        .collect()
}

/// The views a generic table announces for `screen`: those of the kind view when it is
/// the kind of that screen (nothing while another kind, or none, is open).
pub fn kind_views(screen: Screen, kind_view: &KindView) -> Vec<ListView> {
    match screen.kind() {
        Some(kind) if kind_view.kind == Some(kind) => kind_view.views.clone(),
        _ => Vec::new(),
    }
}

/// Whether the list of `screen` shows view tabs: it has more views than "All".
pub fn has_tabs(views: &[ListView]) -> bool {
    views.len() > 1
}

/// The saved view of `key` pressed on a list: `1` to `4` by the produced character or
/// by the physical digit key (AZERTY gives `&`, `é`, `"`, `'` without Shift), with no
/// command or Alt modifier. The index is 0 for `1`.
pub fn digit(input: &KeyInput) -> Option<usize> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => match text.as_str() {
            "1" => Some(1),
            "2" => Some(2),
            "3" => Some(3),
            "4" => Some(4),
            _ => None,
        },
        _ => None,
    };
    let digit = produced.or(input.digit.filter(|digit| (1..=4).contains(digit)))?;
    Some(usize::from(digit) - 1)
}

/// Shows `view` of the list `table`: its tab at once, then the core filters
/// (`SetView`). Nothing when it is the view shown.
pub fn set_view(ui: &mut UiState, table: TableId, view: ListView) -> Vec<Effect> {
    let state = ui.table_mut(table);
    if state.view == view {
        return Vec::new();
    }
    state.view = view;
    ui.keep_limits();
    vec![Effect::Send {
        table,
        command: Command::SetView { table, view },
    }]
}

/// The `index`-th view of the list (`1` to `4`): nothing when the list has fewer views.
pub fn set_view_at(
    ui: &mut UiState,
    table: TableId,
    views: &[ListView],
    index: usize,
) -> Vec<Effect> {
    match views.get(index) {
        Some(view) if has_tabs(views) => set_view(ui, table, *view),
        _ => Vec::new(),
    }
}

/// The view to land on for a figure of the dashboard: the failing objects of a list.
pub fn failing_view(kind: Kind) -> ListView {
    match kind {
        Kind::Pod | Kind::ExternalSecret => ListView::Failing,
        _ => ListView::All,
    }
}

/// The views of the list shown, with the generic table of the frame.
pub fn shown_views(ui: &UiState, kind_view: &KindView) -> Vec<ListView> {
    views(ui.screen, &kind_views(ui.screen, kind_view))
}

/// The command that limits `table` to `namespace` (empty: every namespace): the
/// generic tables have their own ([`Command::SetKindNamespace`], kept by the host for
/// every kind it opens).
pub fn namespace_command(table: TableId, namespace: NamespaceFilter) -> Command {
    match table {
        TableId::Resources => Command::SetKindNamespace { namespace },
        TableId::Pods | TableId::ExternalSecrets => Command::SetNamespace { table, namespace },
    }
}

/// The commands that tell the host `namespace`: one per table of
/// [`NAMESPACED_TABLES`].
pub fn namespace_commands(namespace: &NamespaceFilter) -> Vec<(TableId, Command)> {
    NAMESPACED_TABLES
        .into_iter()
        .map(|table| (table, namespace_command(table, namespace.clone())))
        .collect()
}

/// Picks `namespace` for every namespaced list (empty: every namespace): every token
/// shows it at once, the host hears it, one command per table
/// ([`namespace_commands`]), and the choice is saved for the context
/// ([`Effect::SaveNamespaces`]). The same choice again sends it again (the host ignores
/// it, the file is not written): every place that picks namespaces calls this, and
/// only this.
pub fn set_namespace(ui: &mut UiState, namespace: NamespaceFilter) -> Vec<Effect> {
    let mut effects: Vec<Effect> = namespace_commands(&namespace)
        .into_iter()
        .map(|(table, command)| Effect::Send { table, command })
        .collect();
    effects.push(Effect::SaveNamespaces(namespace.clone()));
    if ui.namespace != namespace {
        // "Copied" was about what the other namespaces showed.
        ui.live.copied = None;
        ui.keep_limits();
    }
    ui.namespace = namespace;
    effects
}

/// The namespaces saved for `context` in the preferences (every namespace when none
/// are, or without preferences). A name that is not a namespace name was skipped when
/// the file was read.
pub fn saved_namespaces(
    preferences: Option<&kd_shell::settings::PreferencesWriter>,
    context: &str,
) -> NamespaceFilter {
    preferences.map_or_else(NamespaceFilter::all, |writer| {
        NamespaceFilter::from_names(writer.namespaces(context))
    })
}

/// Drops quietly from the choice the namespaces the cluster no longer lists
/// (`listed`: `KindList::namespaces`, sorted; `None` when the host may not list them or has
/// not listed them yet: nothing is dropped then). Returns the effects of the new
/// choice ([`set_namespace`]), none when nothing was dropped.
pub fn drop_vanished_namespaces(ui: &mut UiState, listed: Option<&[String]>) -> Vec<Effect> {
    let Some(listed) = listed else {
        return Vec::new();
    };
    if ui.namespace.is_all() {
        return Vec::new();
    }
    // The list is sorted: a lookup per namespace picked, nothing per namespace listed.
    let mut kept = ui.namespace.clone();
    let listed = |namespace: &str| {
        listed
            .binary_search_by(|name| name.as_str().cmp(namespace))
            .is_ok()
    };
    if !kept.retain(listed) {
        return Vec::new();
    }
    set_namespace(ui, kept)
}

/// The namespaces the token offers, sorted, with the namespaces picked (they stay a
/// choice when their last row went away). The namespaces of the cluster when the host
/// lists them (`KindList::namespaces`); else those of the rows of every list the host
/// publishes (Pods, External Secrets, the generic table open) and the default
/// namespace of the context. Each list counts its namespaces as its rows change: this
/// only merges them.
pub fn namespace_choices(frame: &Frame, picked: &NamespaceFilter) -> Vec<String> {
    let mut choices: BTreeSet<&str> = match frame.kinds.namespaces.as_deref() {
        Some(listed) => listed.iter().map(String::as_str).collect(),
        None => {
            let mut seen: BTreeSet<&str> = frame
                .pods
                .namespaces
                .iter()
                .chain(&frame.external_secrets.namespaces)
                .chain(&frame.kind_view.namespaces)
                .map(String::as_str)
                .collect();
            if let Some(namespace) = frame
                .current_context()
                .and_then(|context| context.namespace.as_deref())
            {
                seen.insert(namespace);
            }
            seen
        }
    };
    choices.extend(picked.iter());
    choices
        .into_iter()
        .filter(|namespace| !namespace.is_empty())
        .map(str::to_string)
        .collect()
}

/// The popover of the namespace token, while it is open ([`open_namespace_menu`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NamespaceMenu {
    /// The text of its search field.
    pub query: String,
    /// The keyboard row: 0 is "Tous les namespaces", then the namespaces shown.
    pub cursor: usize,
    /// The namespaces chosen when it opened, listed first in this order: a toggle never
    /// moves a row.
    pub first: Vec<String>,
    /// Where the focus goes back when it closes: [`FocusTarget::Filter`] when the
    /// filter field of the list (on Issues, its search field) had it as the popover
    /// opened (⌘⇧N while typing); `None`, the region of the focus.
    pub return_focus: Option<FocusTarget>,
}

/// Opens the popover of the namespace token on its first row; its search field takes
/// the focus when it mounts. Nothing is sent. It remembers whether the filter field
/// had the focus, to give it back when it closes ([`close_namespace_menu`]).
pub fn open_namespace_menu(ui: &mut UiState) -> Vec<Effect> {
    ui.columns.menu = None;
    ui.row_menu = None;
    let return_focus = match ui.namespace_menu.as_ref() {
        Some(menu) => menu.return_focus,
        None => (ui.focus == Region::Table && ui.table(ui.active_table()).filter_focused)
            .then_some(FocusTarget::Filter),
    };
    ui.namespace_menu = Some(NamespaceMenu {
        query: String::new(),
        cursor: 0,
        first: ui.namespace.iter().map(str::to_string).collect(),
        return_focus,
    });
    Vec::new()
}

/// Closes the popover of the namespace token (Escape, Enter, ⌘⇧N, a click outside or
/// on the token): the filter field takes the focus again when it had it as the popover
/// opened, as after the palette; otherwise the focus goes back to its region
/// ([`crate::ui::refocus_after_overlay`]).
pub fn close_namespace_menu(ui: &mut UiState) -> Vec<Effect> {
    let Some(menu) = ui.namespace_menu.take() else {
        return Vec::new();
    };
    match menu.return_focus {
        Some(FocusTarget::Filter) => {
            let table = ui.active_table();
            ui.focus = Region::Table;
            ui.table_mut(table).filter_focused = true;
            vec![Effect::Focus(FocusTarget::Filter)]
        }
        Some(target) => vec![Effect::Focus(target)],
        None => Vec::new(),
    }
}

/// The rows of the popover: `None` is "Tous les namespaces" (always on top), then the
/// namespaces whose name holds the search text (any case): those chosen when it opened
/// first, then the other `choices` in order.
pub fn namespace_menu_rows(menu: &NamespaceMenu, choices: &[String]) -> Vec<Option<String>> {
    let query = menu.query.trim().to_lowercase();
    let shown = |namespace: &str| query.is_empty() || namespace.contains(query.as_str());
    let first: BTreeSet<&str> = menu.first.iter().map(String::as_str).collect();
    std::iter::once(None)
        .chain(
            menu.first
                .iter()
                .chain(
                    choices
                        .iter()
                        .filter(|namespace| !first.contains(namespace.as_str())),
                )
                .filter(|namespace| shown(namespace))
                .map(|namespace| Some(namespace.clone())),
        )
        .collect()
}

/// The search text of the popover changed: the keyboard row goes to the first
/// namespace it shows ("Tous les namespaces" when none).
pub fn set_namespace_query(ui: &mut UiState, query: String, choices: &[String]) {
    let Some(menu) = ui.namespace_menu.as_mut() else {
        return;
    };
    menu.query = query;
    menu.cursor = usize::from(namespace_menu_rows(menu, choices).len() > 1);
}

/// A row of the popover picked (a click, Space): "Tous les namespaces" clears the
/// choice, a namespace is added to it or removed from it ([`set_namespace`]). The
/// popover stays open.
pub fn toggle_namespace_row(ui: &mut UiState, row: Option<&str>) -> Vec<Effect> {
    let namespace = match row {
        None => NamespaceFilter::all(),
        Some(namespace) => {
            let mut namespaces = ui.namespace.clone();
            namespaces.toggle(namespace);
            namespaces
        }
    };
    set_namespace(ui, namespace)
}

/// A key while the popover of the namespace token is open (it keeps every key; the
/// others type in its search field): ↑ ↓ move the keyboard row, Space toggles it,
/// Enter, Escape and ⌘⇧N close it, Tab stays in it.
pub fn namespace_menu_key(ui: &mut UiState, input: &KeyInput, choices: &[String]) -> KeyOutcome {
    let Some(menu) = ui.namespace_menu.as_ref() else {
        return KeyOutcome::ignored();
    };
    let rows = namespace_menu_rows(menu, choices);
    let cursor = menu.cursor.min(rows.len().saturating_sub(1));
    let modified = input.command || input.alt;
    match &input.key {
        KeyName::Escape | KeyName::Enter => KeyOutcome::handled(close_namespace_menu(ui)),
        _ if crate::keys::is_namespace_chord(input) => {
            KeyOutcome::handled(close_namespace_menu(ui))
        }
        KeyName::ArrowDown | KeyName::ArrowUp if !modified => {
            let next = if input.key == KeyName::ArrowDown {
                (cursor + 1).min(rows.len().saturating_sub(1))
            } else {
                cursor.saturating_sub(1)
            };
            if let Some(menu) = ui.namespace_menu.as_mut() {
                menu.cursor = next;
            }
            KeyOutcome::handled(vec![Effect::RevealNamespaceRow(next)])
        }
        KeyName::Char(text) if text == " " && !modified => {
            let row = rows.get(cursor).cloned().flatten();
            if let Some(menu) = ui.namespace_menu.as_mut() {
                menu.cursor = cursor;
            }
            KeyOutcome::handled(toggle_namespace_row(ui, row.as_deref()))
        }
        KeyName::Tab => KeyOutcome::handled(Vec::new()),
        _ => KeyOutcome::ignored(),
    }
}

/// The translated words the list of `table` shows in place of a name its search reads,
/// in `language` ([`kd_api::search::ShownWords`]): the states of the External Secrets
/// list ("En échec" for `failing`), so that the word the user reads finds its rows.
/// None for the other lists: they show the text the search reads.
pub fn shown_words(table: TableId, language: Locale) -> ShownWords {
    if table != TableId::ExternalSecrets {
        return ShownWords::default();
    }
    let catalog = Catalog::english_utc().with_locale(language);
    ShownWords::new(
        EsoSyncState::ALL
            .into_iter()
            .map(|state| (state.name(), catalog.eso_state(state))),
    )
}

/// The filter of `table` set to `text` (the search of the list, [`kd_api::search`]),
/// with the words it shows in `language` ([`shown_words`]; none for an empty text).
pub fn filter_command(table: TableId, text: String, language: Locale) -> Command {
    let words = if text.trim().is_empty() {
        ShownWords::default()
    } else {
        shown_words(table, language)
    };
    Command::SetFilter { table, text, words }
}

/// Whether `screen` draws the namespace token (a namespaced list, Issues), with no
/// detail in its place (`covered`): the dashboard, the page of the port-forwards and a
/// kind without namespaces have none. `namespaced` says whether a generic kind has
/// namespaces (`None`: not known yet, the token shows), and whether the page of what
/// changed is the whole one (around a failure it has another token) and the one of the access
/// rights asks who has a right (an account has its rights wherever they are).
pub fn shows_namespace_token(screen: Screen, covered: bool, namespaced: Option<bool>) -> bool {
    if covered {
        return false;
    }
    match screen {
        // The two ends of the page "Who can talk to whom" and the two sides of "Compare" say
        // their namespace.
        Screen::Overview
        | Screen::PortForwards
        | Screen::Talk
        | Screen::Upgrade
        | Screen::Compare
        | Screen::Clusters => false,
        Screen::Issues
        | Screen::Sizing
        | Screen::Scans
        | Screen::Compliance
        | Screen::Pods
        | Screen::ExternalSecrets => true,
        Screen::Changes | Screen::Access | Screen::Kind(_) => namespaced.unwrap_or(true),
    }
}

/// Whether the page `ui` shows has its namespace token, for the pages that have it in one of
/// their states only (the `namespaced` of [`shows_namespace_token`]); `None` for the others.
pub fn token_of_page(ui: &UiState) -> Option<bool> {
    match ui.screen {
        // Around a failure, the page of what changed has its token instead.
        Screen::Changes => Some(ui.changes.focus.is_none()),
        // The rights of an account are shown wherever they hold.
        Screen::Access => Some(ui.access.tab == crate::access::AccessTab::Who),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The commands of `effects`, with their table.
    fn sent(effects: &[Effect]) -> Vec<(TableId, Command)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send { table, command } => Some((*table, command.clone())),
                _ => None,
            })
            .collect()
    }

    /// One pick, from any place (the popover of the token, the palette, a crumb, a
    /// dashboard row): one command per table of the host, the namespaces of every list,
    /// the choice saved for the context, and nothing else; an empty name is every
    /// namespace.
    #[test]
    fn a_pick_sends_one_command_per_table_and_sets_the_namespace_of_every_list() {
        let web = NamespaceFilter::from_names(["web", "api"]);
        let mut ui = UiState::default();
        let effects = set_namespace(&mut ui, web.clone());
        assert_eq!(ui.namespace, web);
        assert_eq!(
            sent(&effects),
            [
                (
                    TableId::Pods,
                    Command::SetNamespace {
                        table: TableId::Pods,
                        namespace: web.clone(),
                    }
                ),
                (
                    TableId::ExternalSecrets,
                    Command::SetNamespace {
                        table: TableId::ExternalSecrets,
                        namespace: web.clone(),
                    }
                ),
                (
                    TableId::Resources,
                    Command::SetKindNamespace {
                        namespace: web.clone(),
                    }
                ),
            ]
        );
        assert_eq!(
            effects.last(),
            Some(&Effect::SaveNamespaces(web.clone())),
            "saved for the context"
        );
        assert_eq!(effects.len(), NAMESPACED_TABLES.len() + 1, "nothing else");

        // Every place goes through it: the namespace of a drawer, a namespace row of the
        // dashboard (that namespace alone).
        let mut ui = UiState::default();
        let pod = kd_api::ObjectKey::namespaced(Kind::Pod, "shop", "api");
        ui.detail = Some(crate::state::DetailUi::new(
            pod,
            kd_api::detail::DetailTab::Overview,
            crate::state::Region::Table,
        ));
        let effects = crate::keys::drawer_namespace(&mut ui, Screen::Pods, "shop".to_string());
        assert_eq!(ui.namespace.single(), Some("shop"));
        let namespaces = sent(&effects)
            .into_iter()
            .filter(|(_, command)| {
                matches!(
                    command,
                    Command::SetNamespace { .. } | Command::SetKindNamespace { .. }
                )
            })
            .count();
        assert_eq!(namespaces, NAMESPACED_TABLES.len());
        let deployments = kd_api::resources::ResourceId::of("apps", "deployments");
        let effects = crate::overview::open(
            &mut ui,
            crate::overview::Target::Kind {
                kind: deployments,
                namespace: Some("web".to_string()),
            },
        );
        let one = NamespaceFilter::one("web");
        assert_eq!(ui.namespace, one);
        assert!(sent(&effects).contains(&(
            TableId::Pods,
            Command::SetNamespace {
                table: TableId::Pods,
                namespace: one.clone(),
            }
        )));

        // An empty choice is every namespace.
        let effects = set_namespace(&mut ui, NamespaceFilter::one(""));
        assert!(ui.namespace.is_all());
        assert_eq!(
            sent(&effects)[2],
            (
                TableId::Resources,
                Command::SetKindNamespace {
                    namespace: NamespaceFilter::all()
                }
            )
        );
    }

    /// The popover of the token, at the keyboard: ⌘⇧N opens it on a list, "Tous les
    /// namespaces" on top, then the namespaces chosen when it opened, then the others;
    /// the arrows move, Space toggles at once (the commands of every list), the search
    /// narrows the rows, Enter closes. Where no token shows, ⌘⇧N is the namespace mode
    /// of the palette.
    #[test]
    fn the_popover_of_the_token_picks_several_namespaces_at_the_keyboard() {
        let choices: Vec<String> = ["api", "batch", "payments", "web"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let mut ui = UiState {
            screen: Screen::Pods,
            namespace: NamespaceFilter::one("web"),
            ..UiState::default()
        };
        let chord = KeyInput {
            command: true,
            shift: true,
            ..KeyInput::char("N")
        };
        let table = kd_api::view::TableSnapshot::<kd_api::rows::PodRow>::empty(TableId::Pods);
        let kinds = kd_api::resources::KindList::default();
        let cx = |namespace_token| crate::keys::KeyContext {
            table: &table,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            chain_steps: &[],
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            edit_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
            namespace_token,
            kinds: &kinds,
        };
        let outcome = crate::keys::handle_key(&mut ui, &chord, &cx(true));
        assert!(outcome.handled && !ui.palette.open);
        let menu = ui.namespace_menu.clone().expect("the popover");
        assert_eq!(
            namespace_menu_rows(&menu, &choices),
            [
                None,
                Some("web".to_string()),
                Some("api".to_string()),
                Some("batch".to_string()),
                Some("payments".to_string()),
            ],
            "the namespaces chosen first"
        );
        // ↓ ↓ Space: `api` joins `web`, at once, for every list.
        let key = |name| KeyInput {
            key: name,
            ..KeyInput::char("x")
        };
        namespace_menu_key(&mut ui, &key(KeyName::ArrowDown), &choices);
        namespace_menu_key(&mut ui, &key(KeyName::ArrowDown), &choices);
        let outcome = namespace_menu_key(&mut ui, &KeyInput::char(" "), &choices);
        assert!(outcome.handled);
        let two = NamespaceFilter::from_names(["api", "web"]);
        assert_eq!(ui.namespace, two);
        assert_eq!(sent(&outcome.effects).len(), NAMESPACED_TABLES.len());
        assert!(outcome.effects.contains(&Effect::SaveNamespaces(two)));
        // The rows do not move under the cursor.
        let menu = ui.namespace_menu.clone().expect("still open");
        assert_eq!(
            namespace_menu_rows(&menu, &choices)[2].as_deref(),
            Some("api")
        );
        // The search narrows the rows; the cursor goes to the first match.
        set_namespace_query(&mut ui, "PAY".to_string(), &choices);
        let menu = ui.namespace_menu.clone().expect("still open");
        assert_eq!(
            namespace_menu_rows(&menu, &choices),
            [None, Some("payments".to_string())]
        );
        assert_eq!(menu.cursor, 1);
        // A letter types in the search field: not a key of the popover.
        assert!(!namespace_menu_key(&mut ui, &KeyInput::char("a"), &choices).handled);
        // Up to "Tous les namespaces", Space: every namespace again.
        namespace_menu_key(&mut ui, &key(KeyName::ArrowUp), &choices);
        namespace_menu_key(&mut ui, &KeyInput::char(" "), &choices);
        assert!(ui.namespace.is_all());
        // Enter closes it; the rows had the focus, the region takes it back.
        let outcome = namespace_menu_key(&mut ui, &key(KeyName::Enter), &choices);
        assert!(outcome.handled && outcome.effects.is_empty());
        assert_eq!(ui.namespace_menu, None);

        // ⌘⇧N while typing in the filter of the list, or in the search of Issues: the
        // field takes the focus back when the popover closes (Escape or ⌘⇧N), not the
        // rows.
        for screen in [Screen::Pods, Screen::Issues] {
            ui.screen = screen;
            ui.focus = crate::state::Region::Table;
            let table = ui.active_table();
            ui.table_mut(table).filter_focused = true;
            assert!(crate::keys::handle_key(&mut ui, &chord, &cx(true)).handled);
            // The search of the popover takes the focus: the filter field blurs.
            ui.table_mut(table).filter_focused = false;
            for close in [key(KeyName::Escape), chord.clone()] {
                let outcome = namespace_menu_key(&mut ui, &close, &choices);
                assert_eq!(
                    outcome.effects,
                    [Effect::Focus(FocusTarget::Filter)],
                    "{screen:?}"
                );
                assert!(ui.namespace_menu.is_none() && ui.table(table).filter_focused);
                crate::lists::open_namespace_menu(&mut ui);
                ui.table_mut(table).filter_focused = false;
            }
            close_namespace_menu(&mut ui);
            ui.table_mut(table).filter_focused = false;
        }
        ui.screen = Screen::Pods;

        // No token on the screen: the namespace mode of the palette.
        let outcome = crate::keys::handle_key(&mut ui, &chord, &cx(false));
        assert!(outcome.handled && ui.palette.open && ui.namespace_menu.is_none());
    }

    /// The filter of the External Secrets list goes with the words its State column
    /// shows in the language of the UI, so that "échec" finds the failing ones; the
    /// other lists, and an empty filter, send none.
    #[test]
    fn the_filter_of_the_external_secrets_sends_the_words_of_its_states() {
        let Command::SetFilter { text, words, .. } =
            filter_command(TableId::ExternalSecrets, "échec".to_string(), Locale::Fr)
        else {
            panic!("a filter");
        };
        assert_eq!(text, "échec");
        assert_eq!(
            words,
            ShownWords::new([
                ("failing", "En échec"),
                ("late", "En retard"),
                ("synced", "Synchronisé"),
                ("unknown", "Inconnu"),
            ])
        );
        let failing = kd_api::search::SearchQuery::parse_with(&text, &words);
        let row = crate::fixture::eso_external_secrets()
            .rows
            .iter()
            .find(|row| row.state == EsoSyncState::Failing)
            .cloned()
            .expect("a failing ExternalSecret");
        assert!(failing.matches(&row));
        for (table, text) in [
            (TableId::Pods, "échec"),
            (TableId::Resources, "échec"),
            (TableId::ExternalSecrets, " "),
        ] {
            assert!(
                matches!(
                    filter_command(table, text.to_string(), Locale::Fr),
                    Command::SetFilter { words, .. } if words.is_empty()
                ),
                "{table:?} {text:?}"
            );
        }
        // A context switch sends the filter of the list with its words again.
        let mut ui = UiState {
            language: Locale::Fr,
            ..UiState::default()
        };
        ui.table_mut(TableId::ExternalSecrets).filter_draft = "retard".to_string();
        assert!(ui.commands_for_new_context().iter().any(|(_, command)| {
            matches!(command, Command::SetFilter { words, .. } if !words.is_empty())
        }));
    }

    /// A namespace the cluster no longer lists leaves the choice quietly (and the new
    /// choice is sent and saved); nothing changes while the list is not known.
    #[test]
    fn a_namespace_that_vanished_leaves_the_choice() {
        let mut ui = UiState {
            namespace: NamespaceFilter::from_names(["gone", "web"]),
            ..UiState::default()
        };
        assert!(drop_vanished_namespaces(&mut ui, None).is_empty());
        let listed = ["api".to_string(), "web".to_string()];
        let effects = drop_vanished_namespaces(&mut ui, Some(&listed));
        let web = NamespaceFilter::one("web");
        assert_eq!(ui.namespace, web);
        assert!(effects.contains(&Effect::SaveNamespaces(web)));
        assert!(drop_vanished_namespaces(&mut ui, Some(&listed)).is_empty());
    }

    #[test]
    fn every_list_has_its_views_and_all_comes_first() {
        assert_eq!(
            views(Screen::Pods, &[]),
            [
                ListView::All,
                ListView::Failing,
                ListView::Pending,
                ListView::Restarting
            ]
        );
        assert_eq!(
            views(Screen::ExternalSecrets, &[]),
            [ListView::All, ListView::Failing, ListView::Late]
        );
        assert!(views(Screen::Overview, &[ListView::Failing]).is_empty());
        let argo = [
            ListView::Degraded,
            ListView::OutOfSync,
            ListView::Progressing,
        ];
        let applications = kd_api::resources::argo::applications();
        assert_eq!(views(Screen::Kind(applications), &argo)[1..], argo);
        assert!(views(Screen::PortForwards, &argo).is_empty());
        let id = kd_api::resources::ResourceId::of("", "configmaps");
        assert_eq!(views(Screen::Kind(id), &[]), [ListView::All]);
        assert!(!has_tabs(&views(Screen::Kind(id), &[])));
    }

    #[test]
    fn a_kind_view_announces_views_for_its_own_screen_only() {
        let deployments = kd_api::resources::ResourceId::of("apps", "deployments");
        let mut kind_view = KindView::closed();
        kind_view.kind = Some(deployments);
        kind_view.views = vec![ListView::Unavailable, ListView::Progressing];
        assert_eq!(
            kind_views(Screen::Kind(deployments), &kind_view),
            kind_view.views
        );
        let applications = kd_api::resources::argo::applications();
        assert!(kind_views(Screen::Kind(applications), &kind_view).is_empty());
        assert!(kind_views(Screen::Pods, &kind_view).is_empty());
    }

    #[test]
    fn digits_pick_a_view_by_character_or_physical_key() {
        assert_eq!(digit(&KeyInput::char("1")), Some(0));
        assert_eq!(digit(&KeyInput::char("4")), Some(3));
        assert_eq!(digit(&KeyInput::char("5")), None);
        // AZERTY: the Digit2 key produces "é" without Shift.
        let azerty = KeyInput {
            digit: Some(2),
            ..KeyInput::char("é")
        };
        assert_eq!(digit(&azerty), Some(1));
        assert_eq!(digit(&KeyInput::command_digit(1)), None, "⌘1 is a region");
    }

    #[test]
    fn a_view_is_sent_once_and_a_missing_one_does_nothing() {
        let mut ui = UiState::default();
        let pods = views(Screen::Pods, &[]);
        let effects = set_view_at(&mut ui, TableId::Pods, &pods, 1);
        assert_eq!(ui.pods.view, ListView::Failing);
        assert_eq!(
            effects,
            vec![Effect::Send {
                table: TableId::Pods,
                command: Command::SetView {
                    table: TableId::Pods,
                    view: ListView::Failing
                }
            }]
        );
        assert!(set_view_at(&mut ui, TableId::Pods, &pods, 1).is_empty());
        let eso = views(Screen::ExternalSecrets, &[]);
        assert!(set_view_at(&mut ui, TableId::ExternalSecrets, &eso, 3).is_empty());
        assert_eq!(ui.external_secrets.view, ListView::All);
    }
}
