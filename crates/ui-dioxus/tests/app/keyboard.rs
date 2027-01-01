//! The keyboard rules and the filter rules, on the reducer, with the screen 2 fixture
//! view. Also the click guard of the detail drawer over the list: a double click on a
//! row under 1 280 px focuses that row's drawer, and does not click what the drawer
//! opened by its first click shows under the pointer.

use std::time::{Duration, Instant};

use kd_api::detail::DetailTab;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::view::{TableId, TableSnapshot};
use kd_api::{Command, Kind, ObjectKey};
use kd_shell::settings::SidebarPref;
use kd_ui_dioxus::access::{AccessTab, set_tab};
use kd_ui_dioxus::chain::{ChainFocus, CopyFormat};
use kd_ui_dioxus::changes::open_around;
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::frame;
use kd_ui_dioxus::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, NavTable, chain_click,
    drawer_double_click, go_to, handle_key, note_row_click, open_detail, open_picker,
    request_chain,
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
            namespace_token: false,
            kinds: &kd_api::resources::KindList::default(),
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
                    words: Default::default(),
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

/// The current row was deleted, and is still there, greyed: the keys of its actions say why they
/// do nothing, as those of its page. `l` still reads what the app can.
#[test]
fn the_keys_of_a_deleted_row_say_that_it_is_gone() {
    let mut view = view();
    let mut row = view.rows.first().expect("a row").clone();
    row.deleted = true;
    view.selected = Some(row.key.clone());
    view.rows.set_mut(0, row);
    view.greyed = 1;
    let command = |name: KeyName| KeyInput {
        command: true,
        ..KeyInput::plain(name)
    };
    let said = Effect::ProtectedReason {
        code: kd_api::Code::ProtectedObjectGone,
        params: kd_api::Params::new(),
    };
    for input in [
        KeyInput::char("s"),
        KeyInput {
            shift: true,
            ..KeyInput::char("F")
        },
        command(KeyName::Char("e".to_string())),
        command(KeyName::Backspace),
    ] {
        let mut ui = UiState::default();
        let outcome = press(&mut ui, &view, input.clone());
        assert_eq!(outcome.effects, std::slice::from_ref(&said), "{input:?}");
        assert!(ui.detail.is_none(), "{input:?}");
    }
    let mut ui = UiState::default();
    let _ = press(&mut ui, &view, KeyInput::char("l"));
    assert!(ui.detail.is_some_and(|detail| detail.logs.start_pending));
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

/// `b` folds and unfolds the sidebar, and saves the choice; a text field keeps its letter.
#[test]
fn b_folds_the_sidebar_and_the_filter_keeps_its_letter() {
    let view = view();
    let mut ui = UiState::default();
    assert!(!frame::folded(&ui));
    let outcome = press(&mut ui, &view, KeyInput::char("b"));
    assert!(outcome.handled && frame::folded(&ui));
    assert_eq!(
        outcome.effects,
        [Effect::SaveSidebar(Some(SidebarPref::Folded))]
    );
    press(&mut ui, &view, KeyInput::char("b"));
    assert!(!frame::folded(&ui));

    ui.show_screen(Screen::Pods);
    press(&mut ui, &view, KeyInput::char("/"));
    press(&mut ui, &view, KeyInput::char("b"));
    assert!(!frame::folded(&ui));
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

    // No detail yet: Cmd+4 is ours but moves nothing; so is Cmd+3 without the issue
    // pane.
    for digit in [3, 4] {
        let outcome = press(&mut ui, &view, KeyInput::command_digit(digit));
        assert!(outcome.handled);
        assert!(outcome.effects.is_empty());
        assert_eq!(ui.focus, Region::Table);
    }

    // Once Enter opened the detail in the place of the list, Cmd+2 and Cmd+4 both go to
    // it.
    press(&mut ui, &view, KeyInput::char("j"));
    press(&mut ui, &view, key(KeyName::Enter));
    for digit in [2, 4] {
        press(&mut ui, &view, KeyInput::command_digit(1));
        assert_eq!(ui.focus, Region::Sidebar);
        press(&mut ui, &view, KeyInput::command_digit(digit));
        assert_eq!(ui.focus, Region::Detail, "Cmd+{digit}");
    }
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

/// The cursor of the sidebar walks the tree of Lens with j and k: each section title,
/// then its entries ("Cluster": the dashboard, Issues; "Workloads": the sizing, Pods; "Network":
/// who can talk to whom, the port-forwards; "Access control": the access rights, before the discovery); j only moves the cursor, Enter shows the
/// entry under it.
#[test]
fn the_sidebar_cursor_walks_the_tree_with_j_k_and_opens_with_enter() {
    let view = view();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::command_digit(1));
    assert_eq!(
        ui.sidebar_cursor,
        Screen::Pods,
        "the cursor starts on the screen"
    );
    press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(
        ui.sidebar_cursor,
        SidebarStop::Section(KindCategory::Network)
    );
    press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(ui.sidebar_cursor, Screen::Talk);
    press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(ui.sidebar_cursor, Screen::PortForwards);
    assert_eq!(ui.screen, Screen::Pods, "j only moves the cursor");
    for _ in 0..3 {
        press(&mut ui, &view, KeyInput::char("j"));
    }
    assert_eq!(ui.sidebar_cursor, Screen::Access, "stops at the end");
    for _ in 0..2 {
        press(&mut ui, &view, KeyInput::char("k"));
    }
    let outcome = press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(ui.screen, Screen::PortForwards);
    assert_eq!(ui.focus, Region::Table);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);

    press(&mut ui, &view, KeyInput::command_digit(1));
    let mut walked = vec![ui.sidebar_cursor.clone()];
    for _ in 0..11 {
        press(&mut ui, &view, KeyInput::char("k"));
        walked.push(ui.sidebar_cursor.clone());
    }
    assert_eq!(
        walked,
        vec![
            Screen::PortForwards.into(),
            Screen::Talk.into(),
            SidebarStop::Section(KindCategory::Network),
            Screen::Pods.into(),
            Screen::Sizing.into(),
            SidebarStop::Section(KindCategory::Workloads),
            Screen::Changes.into(),
            Screen::Issues.into(),
            Screen::Overview.into(),
            SidebarStop::Section(KindCategory::Cluster),
            SidebarStop::Section(KindCategory::Cluster),
            SidebarStop::Section(KindCategory::Cluster),
        ]
    );
    press(&mut ui, &view, KeyInput::char("j"));
    press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(ui.screen, Screen::Overview);
}

/// Enter on an entry does what a click on it does: the whole page of what changed again
/// from the one around a failure (J5), and the first tab of the access rights (Q1).
#[test]
fn enter_in_the_sidebar_shows_the_page_as_a_click_on_its_entry_does() {
    let view = view();
    let mut ui = UiState::default();
    open_around(&mut ui, fixture::changes::api_failure());
    press(&mut ui, &view, KeyInput::command_digit(1));
    assert_eq!(ui.sidebar_cursor, Screen::Changes);
    let outcome = press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(ui.screen, Screen::Changes);
    assert_eq!(ui.changes.focus, None);
    assert_eq!(outcome.effects, [Effect::Focus(FocusTarget::Table)]);

    let mut ui = UiState::default();
    go_to(&mut ui, Screen::Access);
    set_tab(&mut ui, AccessTab::Account);
    press(&mut ui, &view, KeyInput::command_digit(1));
    assert_eq!(ui.sidebar_cursor, Screen::Access);
    press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(ui.screen, Screen::Access);
    assert_eq!(ui.access.tab, AccessTab::Who);
    assert_eq!(ui.focus, Region::Table);
}

/// The page of the port-forwards ("Network" → "Redirections de port"): j/k walk its
/// rows, Enter unfolds the row under the cursor; while it is unfolded the window
/// shortcuts are held, ⌘1…⌘4 and Escape fold it, and so does a dialog that shows or the
/// row going away.
#[test]
fn the_page_of_the_port_forwards_walks_its_rows_and_unfolds_one() {
    use kd_api::port_forward::{ForwardKind, ForwardRequest, ForwardState, PortForward};
    use kd_ui_dioxus::port_forward::{PortForwardData, reconcile};

    let view = view();
    let forward = |id: u64, name: &str| PortForward {
        id,
        object: pod("payments", name),
        kind: ForwardKind::Pod,
        local_port: 8080,
        remote_port: 8080,
        state: ForwardState::Active,
    };
    let forwards = vec![forward(7, "api-0"), forward(9, "api-1")];
    let mut data = PortForwardData::default();
    let mut ui = UiState::default();
    ui.show_screen(Screen::PortForwards);
    ui.focus = Region::Table;
    reconcile(&mut ui.port_forward, &data, &forwards, false);
    assert_eq!(ui.port_forward.cursor_row(), Some(7), "the first row");
    press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(ui.port_forward.cursor_row(), Some(9));
    press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(ui.port_forward.cursor_row(), Some(9), "stops at the end");
    assert!(press(&mut ui, &view, key(KeyName::Enter)).handled);
    assert_eq!(ui.port_forward.open, Some(9));
    press(&mut ui, &view, KeyInput::char("?"));
    assert!(!ui.shortcuts_open, "held while the row is unfolded");
    assert!(press(&mut ui, &view, key(KeyName::Escape)).handled);
    assert_eq!(ui.port_forward.open, None);
    press(&mut ui, &view, KeyInput::char("k"));
    press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(ui.port_forward.open, Some(7));
    press(&mut ui, &view, KeyInput::command_digit(1));
    assert_eq!(ui.port_forward.open, None, "⌘1 leaves it");

    // The row goes away, or a dialog shows: it folds.
    ui.port_forward.open = Some(7);
    reconcile(&mut ui.port_forward, &data, &forwards[1..], false);
    assert_eq!(ui.port_forward.open, None, "its row is gone");
    ui.port_forward.open = Some(9);
    reconcile(&mut ui.port_forward, &data, &forwards, true);
    assert_eq!(ui.port_forward.open, None, "a protected dialog shows");
    ui.port_forward.open = Some(9);
    data.dialog = Some(Box::new(ForwardRequest {
        request: 1,
        context: "prod".to_string(),
        identity: "jane".to_string(),
        object: forwards[0].object.clone(),
        kind: ForwardKind::Pod,
        ports: Vec::new(),
        remote_port: None,
        local_port: None,
        free_local: 8081,
    }));
    reconcile(&mut ui.port_forward, &data, &forwards, false);
    assert_eq!(ui.port_forward.open, None, "the port-forward dialog shows");
}

/// Every section starts open (as Lens), and stays in reach of the keyboard: the title
/// of a section is a stop of the cursor, Enter folds it (the screen does not change)
/// and opens it again, j walks into its kinds, Enter shows one; ← folds the section
/// again (the kind on screen keeps its entry) and → opens it.
#[test]
fn a_section_folds_and_opens_from_the_keyboard() {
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
    assert!(ui.kinds.folded.is_empty(), "every section starts open");
    assert!(ui.kinds.sidebar_entries.contains(&services.into()));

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
    assert!(ui.kinds.folded.contains(&KindCategory::Network), "folded");
    assert!(!ui.kinds.sidebar_entries.contains(&services.into()));
    assert_eq!(ui.screen, Screen::Pods);
    assert_eq!(ui.focus, Region::Sidebar);
    press_and_sync(&mut ui, key(KeyName::Enter));
    assert!(!ui.kinds.folded.contains(&KindCategory::Network), "opened");
    press_and_sync(&mut ui, KeyInput::char("j"));
    assert_eq!(
        ui.sidebar_cursor,
        Screen::Talk,
        "the page comes before the kinds"
    );
    press_and_sync(&mut ui, KeyInput::char("j"));
    assert_eq!(ui.sidebar_cursor, services);
    press_and_sync(&mut ui, key(KeyName::Enter));
    assert_eq!(ui.screen, services);

    // Back on the title: ← folds (the kind on screen keeps its entry), → opens.
    press_and_sync(&mut ui, KeyInput::command_digit(1));
    press_and_sync(&mut ui, KeyInput::char("k"));
    press_and_sync(&mut ui, KeyInput::char("k"));
    assert_eq!(ui.sidebar_cursor, title);
    press_and_sync(&mut ui, key(KeyName::ArrowLeft));
    assert!(ui.kinds.folded.contains(&KindCategory::Network));
    assert!(ui.kinds.sidebar_entries.contains(&services.into()));
    press_and_sync(&mut ui, key(KeyName::ArrowRight));
    assert!(!ui.kinds.folded.contains(&KindCategory::Network));
}

/// In the rail the custom resources are one icon (O9): Enter unfolds the sidebar on their
/// section, open, as a click does, and the width chosen is saved.
#[test]
fn enter_on_a_section_of_the_rail_unfolds_the_sidebar_on_it() {
    let mut ui = UiState::default();
    ui.window.width = 1100.0;
    assert!(frame::folded(&ui));
    ui.focus = Region::Sidebar;
    ui.sidebar_cursor = SidebarStop::Section(KindCategory::Custom);
    let outcome = press(&mut ui, &view(), key(KeyName::Enter));
    let saved = Effect::SaveSidebar(Some(SidebarPref::Open));
    assert!(outcome.effects.contains(&saved));
    assert!(!frame::folded(&ui));
    assert!(!ui.kinds.folded.contains(&KindCategory::Custom));
    assert_eq!(ui.focus, Region::Sidebar);
}

/// The caption of a custom resource group is a stop of the sidebar cursor, so that its
/// kinds are in reach of the keyboard: Enter opens the group (its kinds become stops),
/// ← folds it and → opens it, as a click does, and the screen does not change; j then
/// walks into its kinds and Enter shows one.
#[test]
fn a_group_caption_opens_and_folds_from_the_keyboard() {
    let view = view();
    let kinds = eso_kinds();
    let press_and_sync = |ui: &mut UiState, input: KeyInput| {
        let outcome = press(ui, &view, input);
        ui.kinds.sidebar_entries = sidebar_entries(&kinds, &ui.kinds, ui.screen);
        outcome
    };
    let mut ui = UiState::default();
    ui.kinds.sidebar_entries = sidebar_entries(&kinds, &ui.kinds, ui.screen);
    let caption = SidebarStop::Group("external-secrets.io".to_string());
    let eso = SidebarStop::from(Screen::ExternalSecrets);
    assert!(ui.kinds.sidebar_entries.contains(&caption));
    assert!(
        !ui.kinds.sidebar_entries.contains(&eso),
        "the group starts folded"
    );
    press_and_sync(&mut ui, KeyInput::command_digit(1));
    for _ in 0..ui.kinds.sidebar_entries.len() {
        if ui.sidebar_cursor == caption {
            break;
        }
        press_and_sync(&mut ui, KeyInput::char("j"));
    }
    assert_eq!(ui.sidebar_cursor, caption, "the caption is a stop");
    let outcome = press_and_sync(&mut ui, key(KeyName::Enter));
    assert!(outcome.handled && outcome.effects.is_empty());
    assert!(ui.kinds.sidebar_entries.contains(&eso), "Enter opens it");
    assert_eq!(ui.screen, Screen::Pods);
    press_and_sync(&mut ui, key(KeyName::ArrowLeft));
    assert!(!ui.kinds.sidebar_entries.contains(&eso), "← folds it");
    assert_eq!(ui.sidebar_cursor, caption);
    press_and_sync(&mut ui, key(KeyName::ArrowRight));
    assert!(ui.kinds.sidebar_entries.contains(&eso), "→ opens it");
    press_and_sync(&mut ui, KeyInput::char("j"));
    assert_eq!(ui.sidebar_cursor, eso);
    press_and_sync(&mut ui, key(KeyName::Enter));
    assert_eq!(ui.screen, Screen::ExternalSecrets);
}

#[test]
fn the_open_picker_takes_every_key_it_needs() {
    let view = view();
    let rows: Vec<RowKey> = (0..12)
        .map(|index| RowKey {
            name: format!("ctx-{index}"),
            supported: true,
            open: index == 5,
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
                chain_steps: &[],
                logs: Default::default(),
                known_chain: false,
                exec_block: None,
                edit_block: None,
                dialog_open: false,
                current_context: Some("ctx-5"),
                palette: &[],
                kind_views: &[],
                issues: None,
                namespace_token: false,
                kinds: &kd_api::resources::KindList::default(),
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
            namespace_token: false,
            kinds: &kd_api::resources::KindList::default(),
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
fn w_on_a_pod_row_opens_its_drawer_on_why() {
    let view = view();
    let mut ui = UiState::default();
    // Nothing selected: `w` has nothing to explain.
    assert!(!press(&mut ui, &view, KeyInput::char("w")).handled);

    press(&mut ui, &view, KeyInput::char("j"));
    assert!(ui.detail.is_none(), "j/k open no drawer");
    let outcome = press(&mut ui, &view, KeyInput::char("w"));
    assert!(outcome.handled);
    let first = view.rows.get(0).unwrap().key.clone();
    assert_eq!(
        ui.detail.as_ref().map(|detail| (&detail.key, detail.tab)),
        Some((&first, DetailTab::Why))
    );
    assert_eq!(requested_chain(&outcome), Some(first.clone()));
    assert!(ui.chain.request_sent);
    assert_eq!(ui.chain.start, Some(first));
    assert_eq!(ui.focus, Region::Detail);
    // The commands carry the Pods view generation.
    assert!(outcome.effects.iter().all(|effect| !matches!(
        effect,
        Effect::Send { table, .. } if *table != TableId::Pods
    )));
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
    assert_eq!(requested_chain(&outcome), Some(first.clone()));
    let outcome = press_with(&mut ui, &view, &[], KeyInput::char("j"));
    let second = view.rows.get(1).unwrap().key.clone();
    assert_eq!(requested_chain(&outcome), Some(second.clone()));
    assert_eq!(ui.chain.start, Some(second.clone()));
    assert!(ui.detail.is_none(), "j/k open no drawer");
    // `w` opens the drawer on its Why tab, without asking again.
    let outcome = press_with(&mut ui, &view, &[], KeyInput::char("w"));
    assert!(outcome.handled);
    assert_eq!(
        ui.detail.as_ref().map(|detail| (&detail.key, detail.tab)),
        Some((&second, DetailTab::Why))
    );
    assert_eq!(requested_chain(&outcome), None);
    // On its Overview, k goes to the previous row: the chain is asked for the new object
    // (its cause banner reads it), which opens on its Overview too.
    press_with(&mut ui, &view, &[], KeyInput::char("o"));
    let outcome = press_with(&mut ui, &view, &[], KeyInput::char("k"));
    assert_eq!(requested_chain(&outcome), Some(first.clone()));
    assert_eq!(
        ui.detail.as_ref().map(|detail| (&detail.key, detail.tab)),
        Some((&first, DetailTab::Overview))
    );
}

#[test]
fn escape_goes_back_to_the_list_before_it_clears_the_filter() {
    let view = eso_view();
    let mut ui = fixture::eso_ui();
    ui.focus = Region::Table;
    ui.external_secrets.filter_draft = "db".to_string();
    assert!(ui.chain_shown());
    let outcome = press_with(&mut ui, &view, &[], key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(ui.detail.is_none(), "back to the list first");
    assert_eq!(ui.focus, Region::Table, "the focus is on the list");
    assert_eq!(ui.external_secrets.filter_draft, "db");
    press_with(&mut ui, &view, &[], key(KeyName::Escape));
    assert!(ui.external_secrets.filter_draft.is_empty());
}

#[test]
fn the_why_tab_of_the_drawer_moves_between_its_nodes() {
    use ChainFocus::Node;
    let view = eso_view();
    let mut ui = fixture::eso_ui();
    ui.focus = Region::Table;
    let nodes = [Node(0), Node(1), Node(2), Node(3)];
    let outcome = press_with(&mut ui, &view, &nodes, KeyInput::command_digit(4));
    // Entering the drawer on its Why tab also scrolls its cursor (the start node) into
    // view.
    assert_eq!(
        outcome.effects,
        vec![
            Effect::Focus(FocusTarget::Detail),
            Effect::RevealChainItem(Node(3))
        ]
    );
    assert_eq!(ui.focus, Region::Detail);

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

    // Enter is "Ouvrir" (no object behind the nodes of this fixture).
    press_with(&mut ui, &view, &nodes, KeyInput::char("k"));
    assert!(press_with(&mut ui, &view, &nodes, key(KeyName::Enter)).handled);

    // j/k act in the focused region only: the selection of the list did not move.
    assert!(ui.external_secrets.pending_selection.is_none());

    // Escape closes the drawer and gives the focus back to the list.
    let outcome = press_with(&mut ui, &view, &nodes, key(KeyName::Escape));
    assert!(outcome.effects.contains(&Effect::Focus(FocusTarget::Table)));
    assert_eq!(ui.focus, Region::Table);
    assert!(ui.detail.is_none());
}

#[test]
fn y_in_the_why_tab_copies_the_chain_in_markdown() {
    use ChainFocus::Node;
    let view = eso_view();
    let nodes = [Node(0), Node(1), Node(2), Node(3)];
    // In the list, `y` is not a shortcut.
    let mut list = UiState {
        screen: Screen::ExternalSecrets,
        ..UiState::default()
    };
    let outcome = press_with(&mut list, &view, &[], KeyInput::char("y"));
    assert!(!outcome.handled && outcome.effects.is_empty());

    let mut ui = fixture::eso_ui();
    press_with(&mut ui, &view, &nodes, KeyInput::command_digit(4));
    assert_eq!(ui.focus, Region::Detail);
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
    assert!(outcome.effects.is_empty());

    // The "Copié" note goes away with another start.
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
    ui.focus = Region::Detail;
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
    ui.focus = Region::Table;
    press_with(&mut ui, &view, &[], key(KeyName::Tab));
    assert_eq!(
        ui.focus,
        Region::Detail,
        "Tab goes from the list to the drawer"
    );
    press_with(&mut ui, &view, &[], key(KeyName::Escape));
    assert!(ui.detail.is_none());
    assert_eq!(ui.focus, Region::Table);
    assert_eq!(ui.available_regions(), vec![Region::Sidebar, Region::Table]);
    let outcome = press_with(&mut ui, &view, &[], KeyInput::command_digit(4));
    assert!(outcome.handled && outcome.effects.is_empty());
    assert_eq!(ui.focus, Region::Table);
}

/// The kinds of a cluster that serves ESO: the ExternalSecrets entry opens the External
/// Secrets view.
fn eso_kinds() -> KindList {
    let id = ResourceId::of("external-secrets.io", "externalsecrets");
    KindList {
        kinds: vec![ResourceKind {
            id,
            kind: Kind::ExternalSecret,
            name: "ExternalSecret".to_string(),
            group: "external-secrets.io".to_string(),
            version: "v1".to_string(),
            plural: "externalsecrets".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Custom,
            dedicated_page: false,
        }],
        ..KindList::default()
    }
}

/// Moves the sidebar cursor to `screen` with j and k and presses Enter on it. On a
/// cluster that serves ESO, the External Secrets view sits under the caption of its
/// folded group: the cursor walks to the caption, Enter opens the group, then j reaches
/// the entry.
fn enter_screen(ui: &mut UiState, view: &TableSnapshot<PodRow>, screen: Screen) {
    let kinds = eso_kinds();
    // What the window does after every key: the stops follow the folds.
    let press_and_sync = |ui: &mut UiState, input: KeyInput| {
        press(ui, view, input);
        ui.kinds.sidebar_entries = sidebar_entries(&kinds, &ui.kinds, ui.screen);
    };
    press_and_sync(ui, KeyInput::command_digit(1));
    assert_eq!(ui.focus, Region::Sidebar);
    let group = SidebarStop::Group("external-secrets.io".to_string());
    let target = SidebarStop::from(screen);
    for _ in 0..32 {
        if ui.sidebar_cursor == target {
            break;
        }
        let entries = ui.kinds.sidebar_entries.clone();
        if ui.sidebar_cursor == group && !entries.contains(&target) {
            press_and_sync(ui, key(KeyName::Enter));
            assert!(
                ui.kinds.open_groups.contains("external-secrets.io"),
                "Enter on the caption opens the group"
            );
            continue;
        }
        // The entry when it shows, else the caption of its group.
        let aim = if entries.contains(&target) {
            &target
        } else {
            &group
        };
        let at = |stop: &SidebarStop| entries.iter().position(|entry| entry == stop);
        let (Some(from), Some(to)) = (at(&ui.sidebar_cursor), at(aim)) else {
            panic!("{screen:?} is not in the sidebar");
        };
        press_and_sync(ui, KeyInput::char(if to > from { "j" } else { "k" }));
    }
    assert_eq!(ui.sidebar_cursor, screen);
    press_and_sync(ui, key(KeyName::Enter));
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

    // The sidebar closes the drawer. On the ESO view there is no chain until an
    // ExternalSecret is selected.
    enter_screen(&mut ui, &pods, Screen::ExternalSecrets);
    assert_eq!(ui.chain.start, None);
    assert!(ui.detail.is_none());

    // Selecting an ExternalSecret asks for its chain there.
    let eso = eso_view();
    press_with(&mut ui, &eso, &[], KeyInput::char("j"));
    let es_start = eso.rows.get(0).unwrap().key.clone();
    assert_eq!(ui.chain.start, Some(es_start.clone()));

    // Back on Pods: the Pod's chain went with its drawer (the Pods list has none). `w`
    // opens the drawer on its Why tab and asks for it again.
    enter_screen(&mut ui, &pods, Screen::Pods);
    assert_eq!(ui.chain.start, None);
    assert!(ui.detail.is_none());
    let outcome = press(&mut ui, &pods, KeyInput::char("w"));
    assert_eq!(requested_chain(&outcome), Some(pod_start));
    assert!(ui.chain_shown());

    // And the ESO view still has the ExternalSecret's chain.
    enter_screen(&mut ui, &pods, Screen::ExternalSecrets);
    assert_eq!(ui.chain.start, Some(es_start));
}

#[test]
fn an_external_secret_chain_does_not_follow_to_the_pods_screen() {
    let pods = view();
    let mut ui = fixture::eso_ui();
    assert!(ui.chain_shown());
    enter_screen(&mut ui, &pods, Screen::Pods);
    assert_eq!(ui.chain.start, None);
    assert!(ui.detail.is_none(), "no drawer over the Pods list");
    assert_eq!(ui.available_regions(), vec![Region::Sidebar, Region::Table]);
}

// ------------------------------------------------------------------ drawer click guard

/// The ESO view after a click at `t0` on its first row, as `ui::tables` handles it: the row
/// is selected and its detail opens in the place of the list.
fn clicked_eso_row(t0: Instant) -> (UiState, ObjectKey) {
    let view = eso_view();
    let mut ui = UiState {
        screen: Screen::ExternalSecrets,
        clock: Clock::Fixed(t0),
        ..UiState::default()
    };
    let row = view.rows.first().expect("a row").key.clone();
    kd_ui_dioxus::drawer::click_row(&mut ui, &view, 0, row.clone());
    note_row_click(&mut ui, TableId::ExternalSecrets, row.clone());
    (ui, row)
}

/// The store of the chain of the ExternalSecret (a link under the pointer).
fn store() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::SecretStore,
        fixture::ESO_NAMESPACE,
        fixture::FAILING_STORE,
    )
}

/// A click on a link to the store in the drawer, through the drawer's guard.
fn open_store(ui: &mut UiState) -> Vec<Effect> {
    chain_click(ui, |ui| {
        open_detail(ui, TableId::ExternalSecrets, store(), DetailTab::Overview)
    })
}

#[test]
fn a_double_click_on_a_row_opens_its_detail_and_clicks_nothing_in_it() {
    let t0 = Instant::now();
    let (mut ui, row) = clicked_eso_row(t0);
    assert_eq!(ui.detail.as_ref().map(|detail| &detail.key), Some(&row));
    assert_eq!(ui.focus, Region::Detail);
    // The second click and the dblclick land in the detail 150 ms later.
    ui.clock = Clock::Fixed(t0 + Duration::from_millis(150));
    assert_eq!(ui.drawer_click_origin().map(|click| &click.key), Some(&row));
    assert!(open_store(&mut ui).is_empty(), "the link does not open");
    let copy = chain_click(&mut ui, |_| vec![Effect::CopyChain(CopyFormat::Json)]);
    assert!(copy.is_empty(), "the clipboard is left alone");
    assert_eq!(ui.detail.as_ref().map(|detail| &detail.key), Some(&row));
    // The dblclick keeps the detail of the row, and Escape goes back to the row.
    let outcome = drawer_double_click(&mut ui);
    assert!(outcome.contains(&Effect::Focus(FocusTarget::Detail)));
    assert_eq!(ui.focus, Region::Detail);
    let detail = ui.detail.as_ref().expect("the drawer stays");
    assert_eq!(detail.key, row);
    assert_eq!(detail.return_focus, Region::Table);
}

#[test]
fn the_detail_takes_clicks_after_the_guard() {
    let t0 = Instant::now();
    let (mut ui, _) = clicked_eso_row(t0);
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    assert!(ui.drawer_click_origin().is_none());
    assert!(drawer_double_click(&mut ui).is_empty());
    let copy = chain_click(&mut ui, |_| vec![Effect::CopyChain(CopyFormat::Markdown)]);
    assert_eq!(copy, vec![Effect::CopyChain(CopyFormat::Markdown)]);
    assert!(open_store(&mut ui).contains(&Effect::Send {
        table: TableId::ExternalSecrets,
        command: Command::OpenDetail { key: store() },
    }));

    // A detail left and opened again with `w` is not guarded.
    let (mut ui, _) = clicked_eso_row(t0);
    kd_ui_dioxus::keys::close_detail(&mut ui);
    assert!(ui.row_click.is_none());
}
