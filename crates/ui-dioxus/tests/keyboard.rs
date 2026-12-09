//! The keyboard rules and the filter rules, on the reducer, with
//! the screen 2 fixture view. Also the click guard of the peek drawer: a double click
//! on a row under 1 280 px opens that row's detail, not what the drawer opened by its
//! first click shows under the pointer.

use std::time::{Duration, Instant};

use kd_api::detail::DetailTab;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::view::{TableId, TableSnapshot};
use kd_api::{Command, Kind, ObjectKey};
use kd_ui_dioxus::chain::{ChainFocus, CopyFormat};
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, NavTable, chain_click,
    drawer_double_click, handle_key, note_row_click, open_detail, open_picker, request_chain,
    select_row,
};
use kd_ui_dioxus::picker::RowKey;
use kd_ui_dioxus::state::{CLICK_GUARD, Clock, Region, Screen, SidebarStop, UiState};
use kd_ui_dioxus::ui::kinds::sidebar_entries;

/// The screen 2 view without its published selection.
fn view() -> TableSnapshot<PodRow> {
    let mut view = fixture::screen_two_pods();
    view.selected = None;
    view
}

fn press(ui: &mut UiState, view: &TableSnapshot<PodRow>, input: KeyInput) -> KeyOutcome {
    handle_key(
        ui,
        &input,
        &KeyContext {
            table: view,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
        },
    )
}

fn key(input: KeyName) -> KeyInput {
    KeyInput::plain(input)
}

fn pod(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, namespace, name)
}

/// The key of the `Select` command among the effects.
fn selected(outcome: &KeyOutcome) -> Option<ObjectKey> {
    outcome.effects.iter().find_map(|effect| match effect {
        Effect::Send {
            command: Command::Select { key, .. },
            ..
        } => key.clone(),
        _ => None,
    })
}

#[test]
fn slash_focuses_the_filter_and_j_then_types_into_it() {
    let view = view();
    let mut ui = UiState::default();
    let outcome = press(&mut ui, &view, KeyInput::char("/"));
    assert!(outcome.handled);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Filter)]);
    assert!(ui.pods.filter_focused);

    // j/k are inactive while the filter has the focus: the key is not used.
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert!(!outcome.handled);
    assert!(outcome.effects.is_empty());
}

#[test]
fn escape_in_the_filter_clears_it_and_returns_to_the_table() {
    let view = view();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("/"));
    ui.pods.filter_draft = "checkout".to_string();
    let outcome = press(&mut ui, &view, key(KeyName::Escape));
    assert!(outcome.handled);
    assert_eq!(
        outcome.effects,
        vec![
            Effect::Send {
                table: TableId::Pods,
                command: Command::SetFilter {
                    table: TableId::Pods,
                    text: String::new(),
                },
            },
            Effect::Focus(FocusTarget::Table),
        ]
    );
    assert!(!ui.pods.filter_focused);
    assert!(ui.pods.filter_draft.is_empty());
}

#[test]
fn enter_in_the_filter_keeps_it_and_returns_to_the_table() {
    let view = view();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("/"));
    ui.pods.filter_draft = "checkout".to_string();
    let outcome = press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);
    assert_eq!(ui.pods.filter_draft, "checkout");
    assert!(!ui.pods.filter_focused);

    // On the table, Escape clears the filter.
    let outcome = press(&mut ui, &view, key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(ui.pods.filter_draft.is_empty());
    let outcome = press(&mut ui, &view, key(KeyName::Escape));
    assert!(!outcome.handled, "nothing left to clear");
}

#[test]
fn j_and_k_move_the_selection_and_stop_at_the_ends() {
    let view = view();
    let mut ui = UiState::default();

    // Nothing selected: j selects the first row.
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(
        selected(&outcome),
        Some(pod("checkout", "checkout-api-7f9c4d-m4q7r"))
    );
    assert!(outcome.effects.contains(&Effect::RevealRow {
        table: TableId::Pods,
        index: 0,
    }));

    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(
        selected(&outcome),
        Some(pod("checkout", fixture::SELECTED_POD))
    );
    let outcome = press(&mut ui, &view, key(KeyName::ArrowDown));
    assert_eq!(
        selected(&outcome),
        Some(pod("checkout", "checkout-api-7f9c4d-z9p2l"))
    );

    // k back to the top, then k does nothing more.
    press(&mut ui, &view, KeyInput::char("k"));
    let outcome = press(&mut ui, &view, key(KeyName::ArrowUp));
    assert_eq!(
        selected(&outcome),
        Some(pod("checkout", "checkout-api-7f9c4d-m4q7r"))
    );
    let outcome = press(&mut ui, &view, KeyInput::char("k"));
    assert!(outcome.handled);
    assert!(outcome.effects.is_empty());

    // End goes to the last row, and j stops there.
    let outcome = press(&mut ui, &view, key(KeyName::End));
    assert_eq!(
        selected(&outcome),
        Some(pod("batch", "report-gen-28841070-c4j8v"))
    );
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert!(outcome.effects.is_empty());
}

#[test]
fn the_selection_starts_from_the_published_one() {
    let view = fixture::screen_two_pods();
    let mut ui = UiState::default();
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(
        selected(&outcome),
        Some(pod("checkout", "checkout-api-7f9c4d-z9p2l"))
    );
    // The selection in flight carries the generation of the shown view.
    let pending = ui.pods.pending_selection.clone().unwrap();
    assert_eq!(pending.sent_at_view_gen, view.view_gen);
}

#[test]
fn shift_r_reorders() {
    let view = view();
    let mut ui = UiState::default();
    let outcome = press(&mut ui, &view, KeyInput::char("R"));
    assert_eq!(
        outcome.effects,
        vec![Effect::Send {
            table: TableId::Pods,
            command: Command::Reorder {
                table: TableId::Pods,
            },
        }]
    );
    // A lowercase r is not a shortcut.
    assert!(!press(&mut ui, &view, KeyInput::char("r")).handled);
}

#[test]
fn command_digits_follow_the_physical_key() {
    let view = view();
    let mut ui = UiState::default();
    let outcome = press(&mut ui, &view, KeyInput::command_digit(1));
    assert!(outcome.handled);
    assert_eq!(ui.focus, Region::Sidebar);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Sidebar)]);

    // AZERTY: the Digit2 key produces "é"; Cmd+2 still means the table.
    let azerty = KeyInput {
        key: KeyName::Char("é".to_string()),
        ..KeyInput::command_digit(2)
    };
    press(&mut ui, &view, azerty);
    assert_eq!(ui.focus, Region::Table);

    // No peek yet: Cmd+3 is ours but moves nothing.
    let outcome = press(&mut ui, &view, KeyInput::command_digit(3));
    assert!(outcome.handled);
    assert!(outcome.effects.is_empty());
    assert_eq!(ui.focus, Region::Table);

    // Once a selection opened the peek, Cmd+3 reaches it.
    press(&mut ui, &view, KeyInput::char("j"));
    assert!(ui.peek_visible());
    press(&mut ui, &view, KeyInput::command_digit(3));
    assert_eq!(ui.focus, Region::Chain);
}

#[test]
fn tab_cycles_through_the_open_regions() {
    let view = view();
    let mut ui = UiState::default();
    press(&mut ui, &view, key(KeyName::Tab));
    assert_eq!(ui.focus, Region::Sidebar);
    press(&mut ui, &view, key(KeyName::Tab));
    assert_eq!(ui.focus, Region::Table);
    let back = KeyInput {
        shift: true,
        ..key(KeyName::Tab)
    };
    press(&mut ui, &view, back);
    assert_eq!(ui.focus, Region::Sidebar);

    // Tab from the filter leaves the filter.
    ui.focus = Region::Table;
    ui.pods.filter_focused = true;
    press(&mut ui, &view, key(KeyName::Tab));
    assert!(!ui.pods.filter_focused);
}

#[test]
fn the_sidebar_moves_with_j_k_and_opens_with_enter() {
    let view = view();
    let mut ui = UiState::default();
    // Pods is pinned under the dashboard, the External Secrets view (an add-on) under
    // it.
    press(&mut ui, &view, KeyInput::command_digit(1));
    press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(ui.sidebar_cursor, Screen::ExternalSecrets);
    assert_eq!(ui.screen, Screen::Pods, "j only moves the cursor");
    let outcome = press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(ui.screen, Screen::ExternalSecrets);
    assert_eq!(ui.focus, Region::Table);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);

    press(&mut ui, &view, KeyInput::command_digit(1));
    press(&mut ui, &view, KeyInput::char("k"));
    press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(ui.screen, Screen::Pods);
    press(&mut ui, &view, KeyInput::command_digit(1));
    press(&mut ui, &view, KeyInput::char("k"));
    assert_eq!(ui.sidebar_cursor, Screen::Overview);
}

/// The rows of the port-forwards follow the entries in the cursor of the sidebar: Enter
/// opens the popover of a row; while it is open the window shortcuts are held, ⌘1…⌘4
/// and Escape close it, and so does a dialog that shows.
#[test]
fn a_forward_row_opens_its_popover_from_the_keyboard() {
    use kd_api::port_forward::{ForwardKind, ForwardRequest, ForwardState, PortForward};
    use kd_ui_dioxus::port_forward::{PortForwardData, reconcile};

    let view = view();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::command_digit(1));
    let last = *ui.kinds.sidebar_entries.last().expect("entries");
    ui.kinds.sidebar_entries.push(SidebarStop::Forward(7));
    ui.sidebar_cursor = last;
    press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(ui.sidebar_cursor, SidebarStop::Forward(7));
    assert!(press(&mut ui, &view, key(KeyName::Enter)).handled);
    assert_eq!(ui.port_forward.popover, Some(7));
    press(&mut ui, &view, KeyInput::char("?"));
    assert!(!ui.shortcuts_open, "held while the popover is open");
    press(&mut ui, &view, KeyInput::command_digit(2));
    assert_eq!(ui.port_forward.popover, None, "⌘2 leaves it");
    ui.port_forward.popover = Some(7);
    assert!(press(&mut ui, &view, key(KeyName::Escape)).handled);
    assert_eq!(ui.port_forward.popover, None);

    let forward = PortForward {
        id: 7,
        object: pod("payments", "api-0"),
        kind: ForwardKind::Pod,
        local_port: 8080,
        remote_port: 8080,
        state: ForwardState::Active,
    };
    ui.port_forward.popover = Some(7);
    let mut data = PortForwardData::default();
    reconcile(
        &mut ui.port_forward,
        &data,
        std::slice::from_ref(&forward),
        false,
    );
    assert_eq!(ui.port_forward.popover, Some(7), "its row is there");
    reconcile(
        &mut ui.port_forward,
        &data,
        std::slice::from_ref(&forward),
        true,
    );
    assert_eq!(ui.port_forward.popover, None, "a protected dialog shows");
    ui.port_forward.popover = Some(7);
    data.dialog = Some(Box::new(ForwardRequest {
        request: 1,
        context: "prod".to_string(),
        identity: "jane".to_string(),
        object: forward.object.clone(),
        kind: ForwardKind::Pod,
        ports: Vec::new(),
        remote_port: None,
        local_port: None,
        free_local: 8081,
    }));
    reconcile(
        &mut ui.port_forward,
        &data,
        std::slice::from_ref(&forward),
        false,
    );
    assert_eq!(
        ui.port_forward.popover, None,
        "the port-forward dialog shows"
    );
}

/// The sections of "Resources" start folded (Triage), and every kind stays in reach of
/// the keyboard: the title of a section is a stop of the cursor, Enter opens it (the
/// screen does not change), j walks into its kinds, Enter shows one; ← folds the
/// section again and → opens it.
#[test]
fn a_folded_section_opens_from_the_keyboard() {
    let view = view();
    let services_id = ResourceId::of("", "services");
    let kinds = KindList {
        kinds: vec![ResourceKind {
            id: services_id,
            kind: Kind::Resource(services_id),
            name: "Service".to_string(),
            group: String::new(),
            version: "v1".to_string(),
            plural: "services".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Network,
            dedicated_page: false,
        }],
        ..KindList::default()
    };
    let services = Screen::Kind(services_id);
    // What the window does after every key: the stops follow the folded sections.
    let press_and_sync = |ui: &mut UiState, input: KeyInput| {
        let outcome = press(ui, &view, input);
        ui.kinds.sidebar_entries = sidebar_entries(&kinds, &ui.kinds, ui.screen);
        outcome
    };
    let mut ui = UiState::default();
    ui.kinds.sidebar_entries = sidebar_entries(&kinds, &ui.kinds, ui.screen);
    assert!(ui.kinds.folded.contains(&KindCategory::Network));
    assert!(!ui.kinds.sidebar_entries.contains(&services.into()));

    let title = SidebarStop::Section(KindCategory::Network);
    press_and_sync(&mut ui, KeyInput::command_digit(1));
    for _ in 0..ui.kinds.sidebar_entries.len() {
        if ui.sidebar_cursor == title {
            break;
        }
        press_and_sync(&mut ui, KeyInput::char("j"));
    }
    assert_eq!(ui.sidebar_cursor, title, "the section title is a stop");
    let outcome = press_and_sync(&mut ui, key(KeyName::Enter));
    assert!(outcome.handled && outcome.effects.is_empty());
    assert!(!ui.kinds.folded.contains(&KindCategory::Network), "opened");
    assert_eq!(ui.screen, Screen::Pods);
    assert_eq!(ui.focus, Region::Sidebar);
    press_and_sync(&mut ui, KeyInput::char("j"));
    assert_eq!(ui.sidebar_cursor, services);
    press_and_sync(&mut ui, key(KeyName::Enter));
    assert_eq!(ui.screen, services);

    // Back on the title: ← folds (the kind on screen keeps its entry), → opens.
    press_and_sync(&mut ui, KeyInput::command_digit(1));
    press_and_sync(&mut ui, KeyInput::char("k"));
    assert_eq!(ui.sidebar_cursor, title);
    press_and_sync(&mut ui, key(KeyName::ArrowLeft));
    assert!(ui.kinds.folded.contains(&KindCategory::Network));
    assert!(ui.kinds.sidebar_entries.contains(&services.into()));
    press_and_sync(&mut ui, key(KeyName::ArrowRight));
    assert!(!ui.kinds.folded.contains(&KindCategory::Network));
    // Enter folds an open section.
    press_and_sync(&mut ui, key(KeyName::Enter));
    assert!(ui.kinds.folded.contains(&KindCategory::Network));
}

#[test]
fn the_open_picker_takes_every_key_it_needs() {
    let view = view();
    let rows: Vec<RowKey> = (0..12)
        .map(|index| RowKey {
            name: format!("ctx-{index}"),
            supported: true,
            open: index == 5,
            env_choice: 0,
        })
        .collect();
    let press = |ui: &mut UiState, input: KeyInput| {
        handle_key(
            ui,
            &input,
            &KeyContext {
                table: &view,
                picker: &rows,
                picker_files: &[],
                chain_focus: &[],
                chain_objects: &[],
                chain_shown: false,
                logs: Default::default(),
                known_chain: false,
                exec_block: None,
                dialog_open: false,
                current_context: Some("ctx-5"),
                palette: &[],
                kind_views: &[],
                issues: None,
            },
        )
    };
    let mut ui = UiState::default();
    let effects = open_picker(&mut ui, Some("ctx-5".to_string()));
    assert_eq!(effects, vec![Effect::Focus(FocusTarget::PickerSearch)]);

    let outcome = press(&mut ui, key(KeyName::ArrowDown));
    assert_eq!(ui.picker.highlighted.as_deref(), Some("ctx-6"));
    assert_eq!(
        outcome.effects,
        vec![Effect::RevealPickerRow("ctx-6".to_string())]
    );
    for _ in 0..20 {
        press(&mut ui, key(KeyName::ArrowDown));
    }
    assert_eq!(
        ui.picker.highlighted.as_deref(),
        Some("ctx-11"),
        "the highlight stops on the last row"
    );

    // Letters type into the search field, j included; table shortcuts are off.
    let outcome = press(&mut ui, KeyInput::char("j"));
    assert!(!outcome.handled);
    assert!(press(&mut ui, KeyInput::command_digit(1)).handled);
    assert_eq!(ui.focus, Region::Table);

    // Enter opens the highlighted context through the pick path.
    let outcome = press(&mut ui, key(KeyName::Enter));
    assert_eq!(
        outcome.effects,
        vec![Effect::PickContext("ctx-11".to_string())]
    );

    // Escape closes the picker and gives the focus back.
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert!(!ui.picker.open);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);
}

/// A key press with a table view and what j/k move through in the chain panel.
fn press_with(
    ui: &mut UiState,
    table: &dyn NavTable,
    chain_focus: &[ChainFocus],
    input: KeyInput,
) -> KeyOutcome {
    handle_key(
        ui,
        &input,
        &KeyContext {
            table,
            picker: &[],
            picker_files: &[],
            chain_focus,
            chain_objects: &[],
            chain_shown: !chain_focus.is_empty(),
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
        },
    )
}

/// The chain request among the effects.
fn requested_chain(outcome: &KeyOutcome) -> Option<ObjectKey> {
    outcome.effects.iter().find_map(|effect| match effect {
        Effect::Send {
            command: Command::RequestChain { start },
            ..
        } => Some(start.clone()),
        _ => None,
    })
}

/// The ESO view without its published selection.
fn eso_view() -> TableSnapshot<ExternalSecretRow> {
    let mut view = fixture::eso_external_secrets();
    view.selected = None;
    view
}

#[test]
fn w_on_a_pod_row_opens_its_chain() {
    let view = view();
    let mut ui = UiState::default();
    // Nothing selected: `w` has nothing to explain.
    assert!(!press(&mut ui, &view, KeyInput::char("w")).handled);

    press(&mut ui, &view, KeyInput::char("j"));
    let outcome = press(&mut ui, &view, KeyInput::char("w"));
    assert!(outcome.handled);
    let first = view.rows.get(0).unwrap().key.clone();
    assert_eq!(requested_chain(&outcome), Some(first.clone()));
    assert!(ui.chain.open && ui.chain.request_sent);
    assert_eq!(ui.chain.start, Some(first));
    assert!(ui.available_regions().contains(&Region::Chain));
    // The command carries the Pods view generation.
    assert!(matches!(
        outcome.effects[0],
        Effect::Send {
            table: TableId::Pods,
            ..
        }
    ));
    // Asking again for the same chain sends nothing.
    assert_eq!(
        requested_chain(&press(&mut ui, &view, KeyInput::char("w"))),
        None
    );
}

#[test]
fn selecting_an_external_secret_asks_for_its_chain() {
    let view = eso_view();
    let mut ui = UiState {
        screen: Screen::ExternalSecrets,
        ..UiState::default()
    };
    let outcome = press_with(&mut ui, &view, &[], KeyInput::char("j"));
    let first = view.rows.get(0).unwrap().key.clone();
    assert_eq!(selected(&outcome), Some(first.clone()));
    assert_eq!(requested_chain(&outcome), Some(first));
    let outcome = press_with(&mut ui, &view, &[], KeyInput::char("j"));
    let second = view.rows.get(1).unwrap().key.clone();
    assert_eq!(requested_chain(&outcome), Some(second.clone()));
    assert_eq!(ui.chain.start, Some(second));
    // j/k open the peek on the row (its content: the cause banner reads the chain);
    // the chain view stays closed.
    assert!(ui.peek_visible());
    assert!(!ui.chain.open);
    // `w` swaps the content of the peek for the chain, without asking again.
    let outcome = press_with(&mut ui, &view, &[], KeyInput::char("w"));
    assert!(outcome.handled);
    assert!(ui.chain.open && ui.chain_visible());
    assert_eq!(requested_chain(&outcome), None);
    // The chain view follows the selection on this list, as the docked panel did.
    let outcome = press_with(&mut ui, &view, &[], KeyInput::char("k"));
    assert_eq!(
        requested_chain(&outcome),
        view.rows.get(0).map(|row| row.key.clone())
    );
    assert!(ui.chain.open);
}

#[test]
fn escape_in_the_table_leaves_the_chain_then_the_peek_before_the_filter() {
    let view = eso_view();
    let mut ui = fixture::eso_ui();
    ui.window.width = 1_200.0;
    ui.focus = Region::Table;
    ui.external_secrets.filter_draft = "db".to_string();
    assert!(ui.chain_visible());
    let outcome = press_with(&mut ui, &view, &[], key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(!ui.chain_visible(), "the chain view goes first");
    assert!(ui.peek_visible(), "back to the content of the peek");
    let outcome = press_with(&mut ui, &view, &[], key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(!ui.peek_visible(), "then the peek (the drawer) closes");
    assert_eq!(ui.focus, Region::Table, "the focus stays on the row");
    assert_eq!(ui.external_secrets.filter_draft, "db");
    press_with(&mut ui, &view, &[], key(KeyName::Escape));
    assert!(ui.external_secrets.filter_draft.is_empty());
}

#[test]
fn the_chain_panel_moves_between_its_nodes() {
    use ChainFocus::Node;
    let view = eso_view();
    let mut ui = fixture::eso_ui();
    let nodes = [Node(0), Node(1), Node(2), Node(3)];
    let outcome = press_with(&mut ui, &view, &nodes, KeyInput::command_digit(3));
    // Entering the panel also scrolls its cursor (the start node) into view.
    assert_eq!(
        outcome.effects,
        vec![
            Effect::Focus(FocusTarget::Chain),
            Effect::RevealChainItem(Node(3))
        ]
    );
    assert_eq!(ui.focus, Region::Chain);

    // The focus starts on the starting point, at the bottom: k goes up, j stops at
    // the bottom. Every move scrolls the new focus into view (rule R3).
    let outcome = press_with(&mut ui, &view, &nodes, KeyInput::char("k"));
    assert_eq!(ui.chain.cursor, Some(Node(2)));
    assert_eq!(outcome.effects, vec![Effect::RevealChainItem(Node(2))]);
    press_with(&mut ui, &view, &nodes, key(KeyName::Home));
    assert_eq!(ui.chain.cursor, Some(Node(0)));
    let outcome = press_with(&mut ui, &view, &nodes, KeyInput::char("k"));
    assert_eq!(ui.chain.cursor, Some(Node(0)), "k stops at the top");
    // No move, but the item is scrolled back into view (after a mouse scroll).
    assert!(outcome.handled);
    assert_eq!(outcome.effects, vec![Effect::RevealChainItem(Node(0))]);
    for _ in 0..6 {
        press_with(&mut ui, &view, &nodes, KeyInput::char("j"));
    }
    assert_eq!(ui.chain.cursor, Some(Node(3)), "j stops at the bottom");

    // Enter is "Ouvrir" (no detail in this fixture). `s` ("Terminal") is v0.1: not a
    // shortcut, even on a Pod node.
    assert!(!press_with(&mut ui, &view, &nodes, KeyInput::char("s")).handled);
    press_with(&mut ui, &view, &nodes, KeyInput::char("k"));
    assert!(press_with(&mut ui, &view, &nodes, key(KeyName::Enter)).handled);

    // j/k act in the focused region only: the table selection did not move.
    assert!(ui.external_secrets.pending_selection.is_none());

    // Escape leaves the chain view: the content of the peek shows, the focus stays in
    // it. Escape again closes the peek and gives the focus back to the row.
    let outcome = press_with(&mut ui, &view, &nodes, key(KeyName::Escape));
    assert!(outcome.handled && outcome.effects.is_empty());
    assert_eq!(ui.focus, Region::Chain);
    assert!(!ui.chain.open && !ui.chain_visible() && ui.peek_visible());
    let outcome = press_with(&mut ui, &view, &nodes, key(KeyName::Escape));
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);
    assert_eq!(ui.focus, Region::Table);
    assert!(!ui.peek_visible());
}

#[test]
fn y_in_the_chain_panel_copies_the_chain_in_markdown() {
    use ChainFocus::Node;
    let view = eso_view();
    let mut ui = fixture::eso_ui();
    let nodes = [Node(0), Node(1), Node(2), Node(3)];
    // In the table, `y` is not a shortcut.
    let outcome = press_with(&mut ui, &view, &nodes, KeyInput::char("y"));
    assert!(!outcome.handled && outcome.effects.is_empty());

    press_with(&mut ui, &view, &nodes, KeyInput::command_digit(3));
    assert_eq!(ui.focus, Region::Chain);
    let before = ui.clone();
    let outcome = press_with(&mut ui, &view, &nodes, KeyInput::char("y"));
    assert!(outcome.handled);
    assert_eq!(
        outcome.effects,
        vec![Effect::CopyChain(CopyFormat::Markdown)]
    );
    // The note comes once the UI has copied: the key itself changes nothing.
    assert_eq!(ui, before);
    // Cmd+y is not the shortcut.
    let mut command_y = KeyInput::char("y");
    command_y.command = true;
    assert!(!press_with(&mut ui, &view, &nodes, command_y).handled);
    // No chain shown yet (computing): nothing to copy.
    let outcome = press_with(&mut ui, &view, &[], KeyInput::char("y"));
    assert!(!outcome.handled && outcome.effects.is_empty());

    // The "Copié" note goes away with the panel, and with another start.
    ui.chain.copied = Some(CopyFormat::Markdown);
    press_with(&mut ui, &view, &nodes, key(KeyName::Escape));
    assert_eq!(ui.chain.copied, None);
    ui.chain.copied = Some(CopyFormat::Json);
    let other = ObjectKey::namespaced(Kind::ExternalSecret, "web", "other");
    request_chain(&mut ui, TableId::ExternalSecrets, other);
    assert_eq!(ui.chain.copied, None, "a new ExternalSecret, a new chain");
}

#[test]
fn j_reaches_the_other_leads_and_their_rows() {
    use ChainFocus::{Node, OtherLeads, OtherTrack};
    let view = view();
    let mut ui = fixture::pod_chain_ui(&kd_api::ObjectKey::namespaced(
        Kind::Pod,
        "payments",
        fixture::MULTI_START_POD,
    ));
    ui.focus = Region::Chain;
    let folded = [Node(0), Node(1), Node(2), OtherLeads];
    // From the start node (bottom of the main track), j goes to the header.
    let outcome = press_with(&mut ui, &view, &folded, KeyInput::char("j"));
    assert_eq!(ui.chain.cursor, Some(OtherLeads));
    assert_eq!(outcome.effects, vec![Effect::RevealChainItem(OtherLeads)]);
    // Enter on the header opens it; the focus stays on the header.
    assert!(press_with(&mut ui, &view, &folded, key(KeyName::Enter)).handled);
    assert!(ui.chain.other_leads_open);
    let open = [
        Node(0),
        Node(1),
        Node(2),
        OtherLeads,
        OtherTrack(1),
        OtherTrack(2),
    ];
    let outcome = press_with(&mut ui, &view, &open, KeyInput::char("j"));
    assert_eq!(ui.chain.cursor, Some(OtherTrack(1)));
    assert_eq!(
        outcome.effects,
        vec![Effect::RevealChainItem(OtherTrack(1))]
    );
    press_with(&mut ui, &view, &open, key(KeyName::ArrowDown));
    assert_eq!(ui.chain.cursor, Some(OtherTrack(2)));
    // Enter on a row does nothing in this fixture, but the key is the panel's.
    let outcome = press_with(&mut ui, &view, &open, key(KeyName::Enter));
    assert!(outcome.handled && outcome.effects.is_empty());
    assert!(ui.chain.other_leads_open, "Enter on a row does not fold");
    // k climbs back to the header, then into the main track.
    press_with(&mut ui, &view, &open, KeyInput::char("k"));
    press_with(&mut ui, &view, &open, KeyInput::char("k"));
    assert_eq!(ui.chain.cursor, Some(OtherLeads));
    press_with(&mut ui, &view, &open, key(KeyName::Enter));
    assert!(!ui.chain.other_leads_open, "Enter on the header folds it");
    press_with(&mut ui, &view, &folded, KeyInput::char("k"));
    assert_eq!(ui.chain.cursor, Some(Node(2)));
}

#[test]
fn k_reaches_a_sibling_group_header_and_enter_unfolds_it() {
    use kd_ui_dioxus::chain::{focus_order, main_items, start_node, toggle_group};
    let view = view();
    let document = fixture::s1_pod_chain();
    let mut ui = fixture::pod_chain_ui(&document.start);
    ui.focus = Region::Chain;
    let order_of = |ui: &UiState| {
        let items = main_items(&document, &ui.chain.expanded_groups);
        focus_order(&document, &items, ui.chain.other_leads_open)
    };
    let start = ChainFocus::Node(start_node(&document).map(|node| node.id).unwrap());
    let folded = order_of(&ui);
    // The folded header sits right above the start node, once in the order.
    let start_at = folded.iter().position(|focus| *focus == start).unwrap();
    let header = folded[start_at - 1];
    assert!(matches!(header, ChainFocus::Group(_)), "{folded:?}");
    assert_eq!(
        folded.iter().filter(|focus| **focus == header).count(),
        1,
        "each focus once"
    );
    let ChainFocus::Group(group) = header else {
        unreachable!()
    };
    // From the start (the default focus), k reaches the header and scrolls it in.
    let outcome = press_with(&mut ui, &view, &folded, KeyInput::char("k"));
    assert_eq!(ui.chain.cursor, Some(header));
    assert_eq!(outcome.effects, vec![Effect::RevealChainItem(header)]);
    // Enter unfolds the group: its members join the j/k order, below the header.
    assert!(press_with(&mut ui, &view, &folded, key(KeyName::Enter)).handled);
    assert!(ui.chain.expanded_groups.contains(&group));
    let open = order_of(&ui);
    assert_eq!(open.len(), folded.len() + 2, "two hidden members drawn");
    assert_eq!(
        ui.chain.cursor,
        Some(header),
        "the focus stays on the header"
    );
    // j goes to the first member; folding the group (a click on the header) gives
    // the focus back to the header instead of the start node.
    press_with(&mut ui, &view, &open, KeyInput::char("j"));
    let member = ui.chain.cursor;
    assert!(matches!(member, Some(ChainFocus::Node(_))) && member != Some(start));
    toggle_group(&document, &mut ui.chain, group);
    assert!(!ui.chain.expanded_groups.contains(&group));
    assert_eq!(ui.chain.cursor, Some(header));
    // Enter on the header unfolds it again.
    let refolded = order_of(&ui);
    press_with(&mut ui, &view, &refolded, key(KeyName::Enter));
    assert!(ui.chain.expanded_groups.contains(&group));
}

#[test]
fn a_drawer_closes_with_escape_and_leaves_the_tab_order() {
    let view = eso_view();
    let mut ui = fixture::eso_ui();
    ui.window.width = 1_200.0;
    assert!(ui.chain_visible());
    press_with(&mut ui, &view, &[], key(KeyName::Tab));
    assert_eq!(
        ui.focus,
        Region::Chain,
        "Tab goes from the table to the drawer"
    );
    // Escape in the chain view goes back to the content of the peek, the focus
    // stays there; Escape again closes the peek and gives the focus to the row.
    press_with(&mut ui, &view, &[], key(KeyName::Escape));
    assert!(!ui.chain_visible() && ui.peek_visible());
    assert_eq!(ui.focus, Region::Chain);
    press_with(&mut ui, &view, &[], key(KeyName::Escape));
    assert!(!ui.peek_visible());
    assert_eq!(ui.available_regions(), vec![Region::Sidebar, Region::Table]);
    let outcome = press_with(&mut ui, &view, &[], KeyInput::command_digit(3));
    assert!(outcome.handled && outcome.effects.is_empty());
    assert_eq!(ui.focus, Region::Table);
}

/// Moves the sidebar cursor to `screen` and presses Enter on it.
fn enter_screen(ui: &mut UiState, view: &TableSnapshot<PodRow>, screen: Screen) {
    press(ui, view, KeyInput::command_digit(1));
    assert_eq!(ui.focus, Region::Sidebar);
    // j and k walk the entries in sidebar order: the dashboard, Pods, then the
    // add-ons.
    let entries = ui.kinds.sidebar_entries.clone();
    let at = |target: SidebarStop| entries.iter().position(|entry| *entry == target);
    let (Some(from), Some(to)) = (at(ui.sidebar_cursor), at(screen.into())) else {
        panic!("{screen:?} is not in the sidebar");
    };
    let step = if to > from { "j" } else { "k" };
    for _ in 0..from.abs_diff(to) {
        press(ui, view, KeyInput::char(step));
    }
    assert_eq!(ui.sidebar_cursor, screen);
    press(ui, view, key(KeyName::Enter));
    assert_eq!(ui.screen, screen);
}

#[test]
fn each_screen_keeps_its_own_chain() {
    let pods = view();
    let mut ui = UiState::default();
    press(&mut ui, &pods, KeyInput::char("j"));
    press(&mut ui, &pods, KeyInput::char("w"));
    let pod_start = pods.rows.get(0).unwrap().key.clone();
    assert_eq!(ui.chain.start, Some(pod_start.clone()));

    // On the ESO view, the peek never shows the Pod's chain: there is none until an
    // ExternalSecret is selected.
    enter_screen(&mut ui, &pods, Screen::ExternalSecrets);
    assert_eq!(ui.chain.start, None);
    assert!(!ui.chain.open && !ui.peek_visible());

    // Selecting an ExternalSecret asks for its chain there.
    let eso = eso_view();
    press_with(&mut ui, &eso, &[], KeyInput::char("j"));
    let es_start = eso.rows.get(0).unwrap().key.clone();
    assert_eq!(ui.chain.start, Some(es_start.clone()));

    // Back on Pods: the Pod's chain is kept but closed, and the
    // ExternalSecret's does not take space next to the Pods table. `w` opens it again
    // and asks for it again, since the host keeps one chain at a time.
    enter_screen(&mut ui, &pods, Screen::Pods);
    assert_eq!(ui.chain.start, Some(pod_start.clone()));
    assert!(!ui.chain.open);
    assert!(!ui.chain_visible());
    let outcome = press(&mut ui, &pods, KeyInput::char("w"));
    assert_eq!(requested_chain(&outcome), Some(pod_start));
    assert!(ui.chain.open && ui.chain_visible());

    // And the ESO view still has the ExternalSecret's chain.
    enter_screen(&mut ui, &pods, Screen::ExternalSecrets);
    assert_eq!(ui.chain.start, Some(es_start));
}

#[test]
fn an_external_secret_chain_does_not_follow_to_the_pods_screen() {
    let pods = view();
    let mut ui = fixture::eso_ui();
    assert!(ui.chain.open);
    enter_screen(&mut ui, &pods, Screen::Pods);
    assert_eq!(ui.chain.start, None);
    assert!(!ui.chain_visible(), "no chain next to the Pods table");
    assert!(!ui.peek_visible());
    assert_eq!(ui.available_regions(), vec![Region::Sidebar, Region::Table]);
}

// ------------------------------------------------------------------ drawer click guard

/// The ESO view at `width` px, after a click at `t0` on its first row, as
/// `ui::tables` handles it: the row is selected and the peek opens on it.
fn clicked_eso_row(width: f64, t0: Instant) -> (UiState, ObjectKey) {
    let view = eso_view();
    let mut ui = UiState {
        screen: Screen::ExternalSecrets,
        clock: Clock::Fixed(t0),
        ..UiState::default()
    };
    ui.window.width = width;
    let row = view.rows.first().expect("a row").key.clone();
    select_row(&mut ui, &view, 0, row.clone());
    note_row_click(&mut ui, TableId::ExternalSecrets, row.clone());
    (ui, row)
}

/// The store of the chain the drawer shows (the node under the pointer).
fn store() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::SecretStore,
        fixture::ESO_NAMESPACE,
        fixture::FAILING_STORE,
    )
}

/// "Ouvrir" or a double click on the store node, through the drawer's guard.
fn open_store(ui: &mut UiState) -> Vec<Effect> {
    chain_click(ui, |ui| {
        open_detail(ui, TableId::ExternalSecrets, store(), DetailTab::Overview)
    })
}

#[test]
fn a_double_click_on_an_external_secret_row_opens_its_detail_not_the_drawer_node() {
    let t0 = Instant::now();
    let (mut ui, row) = clicked_eso_row(1_200.0, t0);
    assert!(
        ui.peek_visible() && !ui.chain_docked(),
        "the drawer is open"
    );
    // The second click and the dblclick land in the drawer 150 ms later.
    ui.clock = Clock::Fixed(t0 + Duration::from_millis(150));
    assert_eq!(ui.drawer_click_origin().map(|click| &click.key), Some(&row));
    assert!(open_store(&mut ui).is_empty(), "the node does not open");
    let copy = chain_click(&mut ui, |_| vec![Effect::CopyChain(CopyFormat::Json)]);
    assert!(copy.is_empty(), "the clipboard is left alone");
    assert!(ui.detail.is_none());
    // The dblclick of the drawer opens the row's detail, as the row's own would, and
    // Escape goes back to the row.
    let outcome = drawer_double_click(&mut ui);
    assert!(outcome.contains(&Effect::Send {
        table: TableId::ExternalSecrets,
        command: Command::OpenDetail { key: row.clone() },
    }));
    let detail = ui.detail.as_ref().expect("the detail opens");
    assert_eq!(detail.key, row);
    assert_eq!(detail.return_focus, Region::Table);
}

#[test]
fn the_drawer_takes_clicks_after_the_guard_and_a_docked_panel_has_none() {
    let t0 = Instant::now();
    let (mut ui, _) = clicked_eso_row(1_200.0, t0);
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    assert!(ui.drawer_click_origin().is_none());
    assert!(drawer_double_click(&mut ui).is_empty());
    let copy = chain_click(&mut ui, |_| vec![Effect::CopyChain(CopyFormat::Markdown)]);
    assert_eq!(copy, vec![Effect::CopyChain(CopyFormat::Markdown)]);
    assert!(open_store(&mut ui).contains(&Effect::Send {
        table: TableId::ExternalSecrets,
        command: Command::OpenDetail { key: store() },
    }));

    // From 1 280 px the peek is docked next to the table: no guard at all.
    let (mut ui, _) = clicked_eso_row(1_440.0, t0);
    assert!(ui.chain_docked());
    assert!(ui.chain.row_click.is_none());
    ui.clock = Clock::Fixed(t0 + Duration::from_millis(150));
    assert!(ui.drawer_click_origin().is_none());
    assert!(drawer_double_click(&mut ui).is_empty());
    assert!(!open_store(&mut ui).is_empty());

    // A drawer closed and opened again with `w` is not guarded.
    let (mut ui, _) = clicked_eso_row(1_200.0, t0);
    kd_ui_dioxus::peek::close(&mut ui);
    assert!(ui.chain.row_click.is_none());
}
