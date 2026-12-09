//! The keys of the lists and of the peek (Triage, frame A2), on the reducer with the
//! screen 2 fixture: `1` to `4` show the saved views, a selection (j/k) opens the peek
//! and moves it, Escape closes it with the focus left on the row, Enter opens the full
//! page and ⌘[ comes back to the row with the peek open, `w` swaps the content of the
//! peek for the chain and back.

use kd_api::detail::DetailTab;
use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::view::{ListView, TableId, TableSnapshot};
use kd_api::{Command, Kind, ObjectKey};
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, handle_key,
};
use kd_ui_dioxus::state::{Region, Screen, UiState};

/// The screen 2 view without its published selection.
fn pods() -> TableSnapshot<PodRow> {
    let mut view = fixture::screen_two_pods();
    view.selected = None;
    view
}

/// The ESO view without its published selection.
fn external_secrets() -> TableSnapshot<ExternalSecretRow> {
    let mut view = fixture::eso_external_secrets();
    view.selected = None;
    view
}

fn press_on(
    ui: &mut UiState,
    table: &dyn kd_ui_dioxus::keys::NavTable,
    input: KeyInput,
) -> KeyOutcome {
    handle_key(
        ui,
        &input,
        &KeyContext {
            table,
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

fn press(ui: &mut UiState, view: &TableSnapshot<PodRow>, input: KeyInput) -> KeyOutcome {
    press_on(ui, view, input)
}

fn key(name: KeyName) -> KeyInput {
    KeyInput::plain(name)
}

fn sent(outcome: &KeyOutcome) -> Vec<Command> {
    outcome
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn row(view: &TableSnapshot<PodRow>, index: usize) -> ObjectKey {
    view.rows.get(index).expect("a row").key.clone()
}

#[test]
fn digits_show_the_saved_views_of_the_list() {
    let view = pods();
    let mut ui = UiState::default();
    // `2` is the second view of the Pods list, "Failing"; `4` the fourth.
    let outcome = press(&mut ui, &view, KeyInput::char("2"));
    assert!(outcome.handled);
    assert_eq!(
        sent(&outcome),
        vec![Command::SetView {
            table: TableId::Pods,
            view: ListView::Failing
        }]
    );
    assert_eq!(ui.pods.view, ListView::Failing);
    press(&mut ui, &view, KeyInput::char("4"));
    assert_eq!(ui.pods.view, ListView::Restarting);
    // The same view again sends nothing; `1` is "All".
    assert!(sent(&press(&mut ui, &view, KeyInput::char("4"))).is_empty());
    press(&mut ui, &view, KeyInput::char("1"));
    assert_eq!(ui.pods.view, ListView::All);
    // AZERTY: the physical digit key, whatever it produces without Shift.
    let azerty = KeyInput {
        digit: Some(3),
        ..KeyInput::char("\"")
    };
    press(&mut ui, &view, azerty);
    assert_eq!(ui.pods.view, ListView::Pending);

    // A list with fewer views takes the key and does nothing.
    let eso = external_secrets();
    let mut ui = UiState {
        screen: Screen::ExternalSecrets,
        ..UiState::default()
    };
    let outcome = press_on(&mut ui, &eso, KeyInput::char("4"));
    assert!(outcome.handled && outcome.effects.is_empty());
    assert_eq!(ui.external_secrets.view, ListView::All);
    press_on(&mut ui, &eso, KeyInput::char("3"));
    assert_eq!(ui.external_secrets.view, ListView::Late);

    // In the filter field the digits type; ⌘2 stays the region of the table.
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("/"));
    assert!(!press(&mut ui, &view, KeyInput::char("2")).handled);
    assert_eq!(ui.pods.view, ListView::All);
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::command_digit(2));
    assert_eq!(ui.pods.view, ListView::All);
    assert_eq!(ui.focus, Region::Table);
}

#[test]
fn a_selection_opens_the_peek_and_j_k_move_it_without_a_request() {
    let view = pods();
    let mut ui = UiState::default();
    assert!(!ui.peek_visible());
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert!(ui.peek_visible(), "the selection opens the peek");
    assert_eq!(ui.peek.key, Some(row(&view, 0)));
    assert_eq!(ui.focus, Region::Table, "the list keeps the focus");
    // Only the selection goes to the core (no chain asked for), and the row is
    // scrolled into view only if it left it: the list does not move.
    assert_eq!(
        sent(&outcome),
        vec![Command::Select {
            table: TableId::Pods,
            key: Some(row(&view, 0)),
        }]
    );
    assert!(outcome.effects.contains(&Effect::RevealRow {
        table: TableId::Pods,
        index: 0
    }));
    press(&mut ui, &view, KeyInput::char("j"));
    assert_eq!(ui.peek.key, Some(row(&view, 1)), "the peek follows");
    press(&mut ui, &view, KeyInput::char("k"));
    assert_eq!(ui.peek.key, Some(row(&view, 0)));
    assert!(
        !ui.chain.open,
        "a Pod shows its content, never its chain, on j/k"
    );
    assert_eq!(ui.chain.start, None, "no chain asked for");
}

#[test]
fn escape_closes_the_peek_and_the_focus_stays_on_the_row() {
    let view = pods();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("j"));
    ui.pods.filter_draft = "api".to_string();
    let outcome = press(&mut ui, &view, key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(!ui.peek_visible());
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);
    assert_eq!(
        ui.pods.displayed_selection(None),
        Some(row(&view, 0)),
        "the row stays selected"
    );
    assert_eq!(
        ui.pods.filter_draft, "api",
        "the filter is cleared only after"
    );
    // From the peek itself (⌘3), Escape gives the focus back to the row.
    press(&mut ui, &view, KeyInput::char("j"));
    press(&mut ui, &view, KeyInput::command_digit(3));
    assert_eq!(ui.focus, Region::Chain);
    let outcome = press(&mut ui, &view, key(KeyName::Escape));
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);
    assert_eq!(ui.focus, Region::Table);
    assert!(!ui.peek_visible());
}

#[test]
fn enter_opens_the_full_page_and_command_bracket_comes_back_to_the_row_and_its_peek() {
    let view = pods();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("j"));
    press(&mut ui, &view, KeyInput::char("j"));
    let picked = row(&view, 1);
    let outcome = press(&mut ui, &view, key(KeyName::Enter));
    assert!(sent(&outcome).contains(&Command::OpenDetail {
        key: picked.clone()
    }));
    assert_eq!(ui.detail.as_ref().map(|detail| &detail.key), Some(&picked));
    assert!(!ui.peek_visible(), "the detail takes the place of the list");
    // ⌘[: the list again, the same row selected, its peek open.
    let back = KeyInput {
        command: true,
        ..KeyInput::char("[")
    };
    let outcome = press(&mut ui, &view, back);
    assert!(outcome.handled);
    assert!(ui.detail.is_none());
    assert_eq!(ui.screen, Screen::Pods);
    assert!(ui.peek_visible());
    assert_eq!(ui.peek.key, Some(picked.clone()));
    assert_eq!(ui.pods.displayed_selection(None), Some(picked));
    assert!(sent(&outcome).contains(&Command::CloseDetail));

    // Enter in the peek opens the full page too, `l` its logs.
    press(&mut ui, &view, KeyInput::command_digit(3));
    assert_eq!(ui.focus, Region::Chain);
    press(&mut ui, &view, KeyInput::char("l"));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Logs)
    );
    assert!(
        ui.detail
            .as_ref()
            .is_some_and(|detail| detail.logs.start_pending),
        "the logs open once the detail is there"
    );
    // Escape from that detail goes back to the peek.
    press(&mut ui, &view, key(KeyName::Escape));
    assert!(ui.peek_visible());
    assert_eq!(ui.focus, Region::Chain);
}

#[test]
fn w_swaps_the_peek_for_the_chain_and_back() {
    let view = pods();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("j"));
    let first = row(&view, 0);
    let outcome = press(&mut ui, &view, KeyInput::char("w"));
    assert_eq!(
        sent(&outcome),
        vec![Command::RequestChain {
            start: first.clone()
        }]
    );
    assert!(ui.chain_visible());
    // `w` again: the content, nothing asked.
    assert!(sent(&press(&mut ui, &view, KeyInput::char("w"))).is_empty());
    assert!(!ui.chain_visible() && ui.peek_visible());
    // From the peek: `w` then Escape.
    press(&mut ui, &view, KeyInput::command_digit(3));
    assert!(sent(&press(&mut ui, &view, KeyInput::char("w"))).is_empty());
    assert!(
        ui.chain_visible(),
        "the chain of this Pod is known: shown again"
    );
    let outcome = press(&mut ui, &view, key(KeyName::Escape));
    assert!(outcome.effects.is_empty());
    assert!(!ui.chain_visible() && ui.peek_visible());
    assert_eq!(ui.focus, Region::Chain);
    // j in the peek moves the selection of the list; the peek shows its content.
    press(&mut ui, &view, KeyInput::char("w"));
    press(&mut ui, &view, key(KeyName::Escape));
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert!(sent(&outcome).contains(&Command::Select {
        table: TableId::Pods,
        key: Some(row(&view, 1)),
    }));
    assert_eq!(ui.focus, Region::Chain);
    assert!(!ui.chain.open);
    // A generic list has no chain: `w` does nothing there.
    let deployments = kd_api::resources::ResourceId::of("apps", "deployments");
    let mut ui = UiState::default();
    ui.show_screen(Screen::Kind(deployments));
    ui.peek.open = true;
    ui.peek.key = Some(ObjectKey::namespaced(
        Kind::Resource(deployments),
        "web",
        "api",
    ));
    ui.focus = Region::Chain;
    assert!(!press(&mut ui, &view, KeyInput::char("w")).handled);
    assert!(!ui.chain.open);
}

/// An overlay that a change closes without saying where the focus goes gives it back
/// to the region of the state (the window then falls back on `.app` when that element
/// is gone): the focus never stays on an element that left the page.
#[test]
fn an_overlay_closed_without_a_focus_move_gives_the_focus_back() {
    use kd_ui_dioxus::ui::refocus_after_overlay;
    let before = UiState {
        more_menu: true,
        ..UiState::default()
    };
    let mut after = before.clone();
    after.more_menu = false;
    let mut effects = Vec::new();
    refocus_after_overlay(&before, &after, &mut effects);
    assert_eq!(effects, vec![Effect::Focus(FocusTarget::Table)]);
    // A change that says where the focus goes keeps it.
    let mut effects = vec![Effect::Focus(FocusTarget::Sidebar)];
    refocus_after_overlay(&before, &after, &mut effects);
    assert_eq!(effects, vec![Effect::Focus(FocusTarget::Sidebar)]);
    // The peek closed by a screen switch: the region of the state.
    let mut before = UiState {
        focus: Region::Chain,
        ..UiState::default()
    };
    before.peek.open = true;
    let mut after = before.clone();
    after.show_screen(Screen::Overview);
    let mut effects = Vec::new();
    refocus_after_overlay(&before, &after, &mut effects);
    assert_eq!(effects, vec![Effect::Focus(FocusTarget::Table)]);
    // Nothing closed: nothing added.
    let mut effects = Vec::new();
    refocus_after_overlay(&after, &after, &mut effects);
    assert!(effects.is_empty());
}
