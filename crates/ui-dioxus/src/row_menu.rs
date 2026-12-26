//! The menu of a row, without drawing: "⋮" at the right end of every row of a list (the
//! generic tables, the Pods, the External Secrets, and the rows of the Issues screen
//! whose cause is an object the app can open), a right-click on the row, or ⇧F10 (or
//! the context-menu key) on the selected row. Drawn by [`crate::ui::row_menu`].
//!
//! # Rules
//!
//! - On a checked row, with two rows checked or more, it is the menu of the group
//!   ([`RowMenu::group`], [`crate::group`]): its first line counts the objects, its items
//!   are those of the bar of the checked rows. On any other row it is the menu of that
//!   row alone, below.
//! - It lists the actions of the action bar of the object ([`crate::actions`]: the
//!   same order, the same gates, the same disabled reasons), then the copies ("Copier
//!   le nom", and "Copier la chaîne" where the list shows a chain), then "Supprimer…"
//!   last, after a separator ([`items_in`]).
//! - An item runs what the button of the bar runs ([`run`], through
//!   [`crate::actions::click`] on [`Surface::Row`]): "Logs" opens the detail on its
//!   Logs tab, "Shell" starts the exec flow, "Éditer" opens the detail on its YAML tab
//!   in edit mode, "Mettre à l'échelle…" opens the dialog of the replicas,
//!   "Redirection de port…", "Redémarrer…", "Cordonner…" or "Décordonner…",
//!   "Drainer…", "Déclencher…", "Suspendre…" or "Reprendre…" and "Supprimer…" only ask
//!   the host (its dialog, its confirmation popup). Nothing changes in the cluster
//!   before that popup. The state that picks "Cordonner…" or "Décordonner…",
//!   "Suspendre…" or "Reprendre…" is the one of the row ([`crate::actions::state_of`]).
//! - One menu is open at a time in the app: opening it closes the "⋯" menus, the
//!   popovers of the filter row and the menus of the sidebar foot ([`open`]); opening
//!   one of those closes it. Opening it does not select the row. A drawer lying over the
//!   list (under 1 280 px: the detail, the issue pane) closes: it would cover the end
//!   of the rows.
//! - Its keys ([`menu_key`]): ↑ ↓ (or j k), Home and End move the cursor (a disabled
//!   item can hold it, as in a menu of the system: Enter does nothing there), Enter or
//!   Space runs the item under it, Escape, Tab, ⇧F10 or the context-menu key close it.
//!   The focus goes back to the rows of the list. The command shortcuts of the window
//!   are held while it is open.

use kd_api::issues::IssueId;
use kd_api::view::TableId;
use kd_api::{Code, ObjectKey, Params};

use crate::actions::{ObjectAction, ObjectState, Place, Surface};
use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, KeyOutcome, NavTable};
use crate::protected::ProtectedData;
use crate::source::Frame;
use crate::state::{Region, UiState};

/// The open menu of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowMenu {
    /// The object of the row.
    pub key: ObjectKey,
    /// The table whose generation its commands carry: the table of the list; on the
    /// Issues screen, the table of the kind of the cause
    /// ([`crate::issues::table_of`]).
    pub table: TableId,
    /// The issue of the row, on the Issues screen.
    pub issue: Option<IssueId>,
    /// The list shows a chain for the object ("Copier la chaîne"): a row of the Pods or
    /// External Secrets list, an issue whose pane shows the chain of its cause.
    pub chain: bool,
    /// The item under the keyboard cursor; `None` until an arrow key (a menu opened by
    /// the mouse), the first item for a menu opened from the keyboard.
    pub cursor: Option<usize>,
    /// Its items act on every checked row. Decided when it opens ([`is_group`]) and
    /// written on its first line; the menu closes if it stops being true
    /// ([`close_stale_group`]).
    pub group: bool,
}

impl RowMenu {
    /// The menu of `key` alone, a row of `table`, no issue, no chain, no cursor.
    pub fn new(key: ObjectKey, table: TableId) -> RowMenu {
        RowMenu {
            key,
            table,
            issue: None,
            chain: false,
            cursor: None,
            group: false,
        }
    }
}

/// Whether the menu of the row `key` of `list` acts on the checked rows: it is one of
/// them, and there are two or more.
pub fn is_group(ui: &UiState, list: &dyn NavTable, key: &ObjectKey) -> bool {
    let checks = ui.table(list.table_id()).checks(list.checks());
    checks.many() && checks.contains(key)
}

/// Closes the menu of a group whose rows are not checked any more (the core drops the
/// check of an object that goes away): its first line would count what it does not hit.
pub fn close_stale_group(ui: &mut UiState, list: &dyn NavTable) {
    let stale = ui.row_menu.as_ref().is_some_and(|menu| {
        menu.group && menu.table == list.table_id() && !is_group(ui, list, &menu.key)
    });
    if stale {
        ui.row_menu = None;
    }
}

/// The items of the menu of `key` in `state`, in order: the actions of the action bar
/// of its kind but "Supprimer…" ("Logs", "Shell", "Redirection de port…", "Mettre à
/// l'échelle…", "Redémarrer…", "Cordonner…" or "Décordonner…", "Drainer…",
/// "Déclencher…", "Suspendre…" or "Reprendre…", "Éditer"), the copies ("Copier le
/// nom", then "Copier la chaîne" when `chain`), then "Supprimer…". An owner (a
/// name-only reference) has "Copier le nom" alone.
pub fn items_in(key: &ObjectKey, chain: bool, state: ObjectState) -> Vec<ObjectAction> {
    let all = crate::actions::of_in(key, state);
    let mut items: Vec<ObjectAction> = all
        .iter()
        .copied()
        .filter(|action| action.place() == Place::Bar && *action != ObjectAction::Delete)
        .collect();
    items.extend(all.iter().copied().filter(|action| {
        action.place() == Place::Menu && (chain || *action != ObjectAction::CopyChain)
    }));
    if all.contains(&ObjectAction::Delete) {
        items.push(ObjectAction::Delete);
    }
    items
}

/// An item of the menu, and why it is disabled; `None`: enabled.
pub type GatedItem = (ObjectAction, Option<(Code, Params)>);

/// The items of `menu` in the state of its row ([`crate::actions::state_of`]) and why
/// each is disabled ([`crate::actions::block`], the gate of the button of the bar);
/// `None`: enabled. The menu of a group has the ones of the `checked` rows.
pub fn gated(
    frame: &Frame,
    data: &ProtectedData,
    menu: &RowMenu,
    checked: usize,
) -> Vec<GatedItem> {
    if menu.group {
        return crate::group::actions(menu.key.kind)
            .into_iter()
            .map(|action| (action, crate::group::block(frame, action, checked)))
            .collect();
    }
    let state = crate::actions::state_of(frame, None, &menu.key);
    items_in(&menu.key, menu.chain, state)
        .into_iter()
        .map(|action| {
            let block = crate::actions::block(frame, data, &menu.key, action);
            (action, block)
        })
        .collect()
}

/// Whether `input` opens (or closes) the menu of a row: ⇧F10, or the context-menu key.
pub fn is_menu_key(input: &KeyInput) -> bool {
    if input.command || input.alt {
        return false;
    }
    match input.key {
        KeyName::F10 => input.shift,
        KeyName::ContextMenu => true,
        _ => false,
    }
}

/// Opens `menu`: the other menus close (one menu at a time), and so does the issue pane
/// lying over the end of the rows; the rows take the focus. The row is not selected.
pub fn open(ui: &mut UiState, menu: RowMenu) -> Vec<Effect> {
    close_other_menus(ui);
    let mut effects = Vec::new();
    if !ui.pane_docked() && ui.pane_visible() {
        effects = crate::issues::close_pane(ui);
    }
    ui.row_menu = Some(menu);
    ui.focus = Region::Table;
    effects.push(Effect::Focus(FocusTarget::Table));
    effects
}

/// A click on "⋮": opens `menu`, or closes it when it is open on that row.
pub fn toggle(ui: &mut UiState, menu: RowMenu) -> Vec<Effect> {
    if ui
        .row_menu
        .as_ref()
        .is_some_and(|open| open.key == menu.key)
    {
        return close(ui);
    }
    open(ui, menu)
}

/// Closes the menu; the focus goes back to the rows of the list.
pub fn close(ui: &mut UiState) -> Vec<Effect> {
    ui.row_menu = None;
    ui.focus = Region::Table;
    vec![Effect::Focus(FocusTarget::Table)]
}

/// Closes every other menu of the app: the "⋯" menus of the issue pane, of the drawer
/// and of its Why tab, the popovers of the namespace token and of the columns, the menus of
/// the sidebar foot, the unfolded row of a port-forward (also used by
/// [`crate::edit::hold_leave`]).
pub(crate) fn close_other_menus(ui: &mut UiState) {
    ui.pane.menu = false;
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu = false;
        detail.why_menu = false;
        detail.mode_menu = false;
    }
    ui.namespace_menu = None;
    ui.access.menu = None;
    ui.talk.menu = None;
    ui.columns.menu = None;
    ui.more_menu = false;
    ui.language_menu.open = false;
    ui.port_forward.open = None;
}

/// A key while the menu is open: `drawn` is the items as drawn, each with whether it
/// can run ([`gated`]); `list` is the list shown (a "Copier la chaîne" selects the
/// row). The command shortcuts are not taken here (the window holds them while a menu
/// is open).
pub fn menu_key(
    ui: &mut UiState,
    input: &KeyInput,
    drawn: &[(ObjectAction, bool)],
    list: &dyn NavTable,
) -> KeyOutcome {
    let Some(menu) = ui.row_menu.as_ref() else {
        return KeyOutcome::ignored();
    };
    if input.command || input.alt {
        return KeyOutcome::ignored();
    }
    if input.is(&KeyName::Escape) || input.is(&KeyName::Tab) || is_menu_key(input) {
        return KeyOutcome::handled(close(ui));
    }
    let last = drawn.len().saturating_sub(1);
    let cursor = menu.cursor.map(|cursor| cursor.min(last));
    let moved = if input.is(&KeyName::ArrowDown) || input.is_char("j") {
        Some(cursor.map_or(0, |cursor| (cursor + 1).min(last)))
    } else if input.is(&KeyName::ArrowUp) || input.is_char("k") {
        Some(cursor.map_or(last, |cursor| cursor.saturating_sub(1)))
    } else if input.is(&KeyName::Home) {
        Some(0)
    } else if input.is(&KeyName::End) {
        Some(last)
    } else {
        None
    };
    if let Some(moved) = moved {
        if let Some(menu) = ui.row_menu.as_mut() {
            menu.cursor = Some(moved);
        }
        return KeyOutcome::handled(Vec::new());
    }
    if input.is(&KeyName::Enter) || input.is_char(" ") {
        let action = cursor
            .and_then(|cursor| drawn.get(cursor))
            .filter(|(_, enabled)| *enabled)
            .map(|(action, _)| *action);
        return KeyOutcome::handled(match action {
            Some(action) => run(ui, action, list),
            None => Vec::new(),
        });
    }
    KeyOutcome::handled(Vec::new())
}

/// Runs the item `action` of the open menu (a click, Enter), as the button of the bar
/// runs it; the menu closes. "Copier le nom" copies the name (a name, never a value);
/// "Copier la chaîne" asks for the chain of the row (its drawer, the pane of its issue)
/// and copies it once it is there.
pub fn run(ui: &mut UiState, action: ObjectAction, list: &dyn NavTable) -> Vec<Effect> {
    let Some(menu) = ui.row_menu.clone() else {
        return Vec::new();
    };
    if menu.group {
        let mut effects = close(ui);
        effects.extend(crate::group::run_group(ui, list, action));
        return effects;
    }
    match action {
        ObjectAction::CopyName => {
            let name = crate::text::display_safe(&menu.key.name).into_owned();
            let mut effects = close(ui);
            effects.insert(0, Effect::CopyName(name));
            effects
        }
        ObjectAction::CopyChain => copy_chain(ui, &menu, list),
        _ => crate::actions::click(ui, Surface::Row, &menu.key, action),
    }
}

/// "Copier la chaîne" of a row: the row is selected (its issue highlighted) and its
/// drawer opens and asks for its chain ([`crate::keys::copy_detail_chain`]), copied once
/// it is there ([`UiState::chain_copy_pending`]).
fn copy_chain(ui: &mut UiState, menu: &RowMenu, list: &dyn NavTable) -> Vec<Effect> {
    let key = menu.key.clone();
    let mut effects = close(ui);
    match &menu.issue {
        // The pane of the issue shows the chain of its cause.
        Some(issue) => crate::issues::select(ui, issue.clone()),
        None => {
            effects.extend(crate::keys::open_detail(
                ui,
                menu.table,
                key.clone(),
                kd_api::detail::DetailTab::Overview,
            ));
            if let Some(index) = list.index_of(&key) {
                effects.extend(crate::keys::select_row(ui, list, index, key.clone()));
            }
            effects.extend(crate::keys::copy_detail_chain(ui, false));
            return effects;
        }
    }
    ui.chain_copy_pending = Some(key);
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;
    use kd_api::resources::ResourceId;

    use crate::keys::{KeyContext, handle_key};

    /// A press of `key`, with Shift when `shift`.
    fn press(key: KeyName, shift: bool) -> KeyInput {
        KeyInput {
            shift,
            ..KeyInput::plain(key)
        }
    }

    /// The items of the menu of `key` when its row says nothing of its state.
    fn items(key: &ObjectKey, chain: bool) -> Vec<ObjectAction> {
        items_in(key, chain, ObjectState::default())
    }

    /// The reducer of the window over `list` (and the issues of the Issues screen).
    fn window_key(
        ui: &mut UiState,
        input: &KeyInput,
        list: &dyn NavTable,
        issues: Option<&kd_api::IssueList>,
    ) -> KeyOutcome {
        handle_key(
            ui,
            input,
            &KeyContext {
                table: list,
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
                issues,
                namespace_token: true,
                kinds: &kd_api::resources::KindList::default(),
            },
        )
    }

    fn service() -> ObjectKey {
        ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("", "services")),
            "payments",
            "api",
        )
    }

    #[test]
    fn the_items_are_the_bar_then_the_copies_then_delete() {
        use ObjectAction::*;
        let pod = ObjectKey::namespaced(Kind::Pod, "web", "api-0");
        assert_eq!(
            items(&pod, true),
            vec![Logs, Shell, PortForward, Edit, CopyName, CopyChain, Delete]
        );
        // A list without a chain view: no "Copier la chaîne".
        assert_eq!(
            items(&pod, false),
            vec![Logs, Shell, PortForward, Edit, CopyName, Delete]
        );
        assert_eq!(
            items(&service(), false),
            vec![PortForward, Edit, CopyName, Delete]
        );
        let deployment = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("apps", "deployments")),
            "web",
            "api",
        );
        assert_eq!(
            items(&deployment, false),
            vec![
                Logs,
                PortForward,
                Scale,
                Restart,
                Rollback,
                Edit,
                CopyName,
                Delete
            ]
        );
        let daemon_set = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("apps", "daemonsets")),
            "web",
            "agent",
        );
        assert_eq!(
            items(&daemon_set, false),
            vec![Logs, Restart, Edit, CopyName, Delete]
        );
        let config_map = ObjectKey::namespaced(Kind::ConfigMap, "web", "settings");
        assert_eq!(items(&config_map, false), vec![Edit, CopyName, Delete]);
        // A Secret: its values stay in its detail (one read on demand).
        let secret = ObjectKey::namespaced(Kind::Secret, "web", "token");
        assert_eq!(items(&secret, false), vec![Edit, CopyName, Delete]);
        let owner = ObjectKey::namespaced(Kind::Owner, "web", "api-7d9f8c6b5");
        assert_eq!(items(&owner, false), vec![CopyName]);
    }

    #[test]
    fn opening_one_menu_closes_the_others_and_never_selects_the_row() {
        let mut ui = UiState::default();
        ui.show_screen(crate::state::Screen::Kind(ResourceId::of("", "services")));
        ui.pane.menu = true;
        ui.more_menu = true;
        ui.columns.menu = Some(1);
        ui.focus = Region::Sidebar;
        let effects = open(&mut ui, RowMenu::new(service(), TableId::Resources));
        assert!(!ui.pane.menu && !ui.more_menu && ui.columns.menu.is_none());
        assert_eq!(ui.focus, Region::Table);
        assert_eq!(effects, vec![Effect::Focus(FocusTarget::Table)]);
        assert!(ui.resources.pending_selection.is_none(), "no selection");
        // "⋮" of the same row closes it; of another row moves it there.
        let other = ObjectKey::namespaced(service().kind, "payments", "web");
        toggle(&mut ui, RowMenu::new(other.clone(), TableId::Resources));
        assert_eq!(ui.row_menu.as_ref().map(|menu| &menu.key), Some(&other));
        toggle(&mut ui, RowMenu::new(other, TableId::Resources));
        assert!(ui.row_menu.is_none());
        // Opening a menu of the filter row closes it.
        open(&mut ui, RowMenu::new(service(), TableId::Resources));
        crate::columns::open_menu(&mut ui);
        assert!(ui.row_menu.is_none());
    }

    #[test]
    fn shift_f10_opens_the_menu_of_the_selected_row_and_its_keys_run_an_item() {
        let pods = crate::fixture::screen_two_pods();
        let pod = pods.selected.clone().expect("a selected Pod");
        let mut ui = UiState::default();
        let outcome = window_key(&mut ui, &press(KeyName::F10, true), &pods, None);
        assert!(outcome.handled);
        let menu = ui.row_menu.clone().expect("the menu of the row");
        assert_eq!(
            (&menu.key, menu.table, menu.cursor),
            (&pod, TableId::Pods, Some(0))
        );
        assert!(menu.chain, "the Pods list shows chains");
        // The command shortcuts of the window are held while it is open.
        let delete = KeyInput {
            command: true,
            ..KeyInput::plain(KeyName::Backspace)
        };
        let held = window_key(&mut ui, &delete, &pods, None);
        assert!(held.handled && held.effects.is_empty());
        // Logs, Shell, Redirection de port…: two steps down, Enter asks the host.
        let enabled: Vec<(ObjectAction, bool)> = items(&pod, true)
            .into_iter()
            .map(|action| (action, true))
            .collect();
        for _ in 0..2 {
            menu_key(&mut ui, &press(KeyName::ArrowDown, false), &enabled, &pods);
        }
        let outcome = menu_key(&mut ui, &press(KeyName::Enter, false), &enabled, &pods);
        let command =
            crate::actions::command(&pod, ObjectAction::PortForward, kd_catalog::Locale::Fr)
                .expect("a request");
        assert!(
            outcome.effects.contains(&Effect::Send {
                table: TableId::Pods,
                command
            }),
            "{:?}",
            outcome.effects
        );
        assert!(ui.row_menu.is_none());
        // The context-menu key opens it too; End goes to "Supprimer…": disabled, Enter
        // does nothing; Escape closes and gives the focus back to the rows.
        window_key(&mut ui, &press(KeyName::ContextMenu, false), &pods, None);
        menu_key(&mut ui, &press(KeyName::End, false), &enabled, &pods);
        let last = enabled.len() - 1;
        let mut gated = enabled.clone();
        gated[last].1 = false;
        let outcome = menu_key(&mut ui, &press(KeyName::Enter, false), &gated, &pods);
        assert!(outcome.handled && outcome.effects.is_empty());
        assert_eq!(
            ui.row_menu.as_ref().and_then(|menu| menu.cursor),
            Some(last)
        );
        let outcome = menu_key(&mut ui, &press(KeyName::Escape, false), &enabled, &pods);
        assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);
        assert!(ui.row_menu.is_none() && ui.focus == Region::Table);
    }

    #[test]
    fn on_the_issues_screen_it_is_the_menu_of_the_cause_of_the_issue() {
        let issues = crate::fixture::issue_list();
        let mut ui = crate::fixture::issues_ui();
        let issue = crate::issues::shown(Some(&issues), &ui.issues)
            .expect("an issue highlighted")
            .clone();
        let pods = crate::fixture::screen_two_pods();
        window_key(&mut ui, &press(KeyName::F10, true), &pods, Some(&issues));
        let menu = ui.row_menu.clone().expect("the menu of the issue");
        assert_eq!(menu.key, issue.cause.key);
        assert_eq!(menu.issue, Some(issue.id.clone()));
        assert_eq!(menu.table, crate::issues::table_of(&issue.cause.key));
    }
}
