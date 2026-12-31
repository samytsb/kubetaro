use kd_api::{Kind, ObjectKey};
use kd_catalog::Locale;

use super::*;
use crate::keys::KeyName;
use crate::state::Region;

fn tab(id: ShellId, pod: &str, state: ShellState) -> ShellSummary {
    ShellSummary {
        id,
        pod: ObjectKey::namespaced(Kind::Pod, "shop", pod),
        container: String::from("app"),
        program: String::from("sh"),
        debug: None,
        state,
    }
}

fn open(id: ShellId, pod: &str) -> ShellSummary {
    tab(id, pod, ShellState::Open)
}

/// The panel with three shells, the last one shown, its terminal with the keyboard.
fn three() -> UiState {
    let mut ui = UiState::default();
    let _ = take_list(&mut ui, vec![open(1, "api-0")]);
    let _ = take_list(&mut ui, vec![open(1, "api-0"), open(2, "api-1")]);
    let effects = take_list(
        &mut ui,
        vec![open(1, "api-0"), open(2, "api-1"), open(3, "worker-0")],
    );
    assert_eq!(effects, [Effect::Focus(FocusTarget::Shell)]);
    ui
}

/// A panel with one shell, the keyboard elsewhere.
pub(crate) fn one_open() -> ShellPanelUi {
    let mut ui = UiState::default();
    let _ = take_list(&mut ui, vec![open(1, "api-0")]);
    let _ = leave(&mut ui);
    ui.shells
}

fn back_to_the_list(ui: &UiState) -> Vec<Effect> {
    vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
}

#[test]
fn a_shell_that_opens_is_shown_and_takes_the_keyboard() {
    let mut ui = three();
    assert_eq!(ui.shells.active, Some(3));
    assert!(ui.shells.focused && ui.shells.open());

    // Folded, on another tab: the next one unfolds the panel.
    let _ = toggle_fold(&mut ui);
    assert!(!ui.shells.focused && !ui.shells.open());
    let mut tabs = ui.shells.tabs.clone();
    tabs.push(open(4, "worker-1"));
    let _ = take_list(&mut ui, tabs.clone());
    assert_eq!(ui.shells.active, Some(4));
    assert!(ui.shells.focused && ui.shells.open());

    // A change of state is no new shell.
    let _ = leave(&mut ui);
    tabs[0].state = ShellState::Ended(ShellEnd::ConnectionLost);
    assert_eq!(take_list(&mut ui, tabs), []);
    assert_eq!(ui.shells.active, Some(4));
    assert!(!ui.shells.focused);
}

/// The host lists a shell a moment before it closes the popup that asked for it, and what is
/// under a popup is inert: the terminal did not get the focus it was given.
#[test]
fn a_shell_that_opened_under_its_popup_gets_the_keyboard_once_the_popup_is_closed() {
    let mut ui = three();
    assert_eq!(under_popup(&ui), FocusTarget::Shell);
    let _ = leave(&mut ui);
    assert_eq!(under_popup(&ui), FocusTarget::of_region(ui.focus));
}

#[test]
fn closing_the_tab_shown_shows_its_neighbour() {
    let mut ui = three();
    let _ = show(&mut ui, 2);
    let effects = take_list(&mut ui, vec![open(1, "api-0"), open(3, "worker-0")]);
    // The terminal had the keyboard: so has the next one.
    assert_eq!(ui.shells.active, Some(3));
    assert_eq!(effects, [Effect::Focus(FocusTarget::Shell)]);

    let _ = leave(&mut ui);
    assert_eq!(take_list(&mut ui, vec![open(1, "api-0")]), []);
    assert_eq!(ui.shells.active, Some(1));
    assert!(!ui.shells.focused, "the keyboard stays where it was");
}

#[test]
fn closing_the_last_one_closes_the_panel_and_gives_the_keyboard_back() {
    let mut ui = three();
    let _ = toggle_tall(&mut ui);
    let effects = take_list(&mut ui, Vec::new());
    assert_eq!(effects, back_to_the_list(&ui));
    assert_eq!(ui.shells.shown(), None);
    assert!(!ui.shells.focused && !ui.shells.covers());
    // A shell seen before is not a new one.
    assert_eq!(take_list(&mut ui, vec![open(3, "worker-0")]), []);
    assert!(!ui.shells.focused);
}

#[test]
fn command_5_enters_then_goes_round_and_shift_escape_leaves() {
    let mut ui = three();
    let _ = leave(&mut ui);
    assert!(!ui.shells.focused);
    let _ = enter(&mut ui).expect("a shell");
    assert_eq!(ui.shells.active, Some(3), "the one shown first");
    let _ = enter(&mut ui).expect("a shell");
    assert_eq!(ui.shells.active, Some(1));
    let _ = enter(&mut ui).expect("a shell");
    assert_eq!(ui.shells.active, Some(2));

    let _ = toggle_tall(&mut ui);
    assert!(ui.shells.covers());
    let effects = leave(&mut ui);
    assert_eq!(effects, back_to_the_list(&ui));
    assert!(!ui.shells.covers(), "the list has the keyboard: it shows");

    assert_eq!(enter(&mut UiState::default()), None);
}

#[test]
fn the_shortcut_is_command_and_the_physical_5() {
    let command = KeyInput {
        command: true,
        digit: Some(5),
        ..KeyInput::char("(")
    };
    assert!(enters(&command));
    assert!(!enters(&KeyInput {
        shift: true,
        ..command.clone()
    }));
    assert!(!enters(&KeyInput {
        digit: Some(4),
        ..command.clone()
    }));
    assert!(!enters(&KeyInput {
        command: false,
        ..command
    }));
    assert!(!enters(&KeyInput::plain(KeyName::Escape)));
}

#[test]
fn a_move_to_a_region_shows_it_again() {
    let mut ui = three();
    let _ = toggle_tall(&mut ui);
    let _ = crate::keys::focus_region(&mut ui, Region::Table);
    assert!(!ui.shells.covers());
    assert!(ui.shells.open(), "the shells stay under the list");
}

#[test]
fn the_arrows_on_the_tabs_go_round_without_the_keyboard() {
    let mut ui = three();
    let _ = leave(&mut ui);
    step_tab(&mut ui, true);
    assert_eq!(ui.shells.active, Some(1));
    step_tab(&mut ui, false);
    assert_eq!(ui.shells.active, Some(3));
    assert!(!ui.shells.focused);
}

#[test]
fn a_new_context_starts_without_a_shell() {
    let mut ui = three();
    let _ = toggle_tall(&mut ui);
    ui.reset_for_new_context();
    assert!(ui.shells.tabs.is_empty());
    assert!(!ui.shells.covers() && !ui.shells.focused);
}

#[test]
fn quitting_asks_only_while_a_shell_runs() {
    let mut ui = three();
    assert!(ask_quit(&mut ui, 0), "nothing to ask");
    assert_eq!(ui.shells.quitting, None);

    assert!(!ask_quit(&mut ui, 3));
    assert!(!ask_quit(&mut ui, 3), "asked twice, the same question");
    assert!(!ui.shells.focused, "the dialog has the keyboard");
    assert_eq!(stay(&mut ui), [Effect::Focus(FocusTarget::Shell)]);
    assert_eq!(ui.shells.quitting, None);
    assert!(ui.shells.focused, "the terminal had it: it gets it back");

    let _ = leave(&mut ui);
    assert!(!ask_quit(&mut ui, 3));
    assert_eq!(stay(&mut ui), back_to_the_list(&ui));
}

#[test]
fn the_question_names_three_shells_at_most() {
    let catalog = Catalog::new(Locale::En);
    let mut panel = ShellPanelUi::default();
    assert_eq!(closing_note(&catalog, &panel), None);
    panel.tabs = vec![
        open(1, "api-0"),
        tab(2, "gone-0", ShellState::Ended(ShellEnd::Exited { code: 0 })),
    ];
    assert_eq!(
        closing_note(&catalog, &panel).as_deref(),
        Some("A shell is still running and will close: api-0 · app.")
    );
    panel.tabs = (1..=5).map(|id| open(id, &format!("api-{id}"))).collect();
    assert_eq!(
        closing_note(&catalog, &panel).as_deref(),
        Some(
            "5 shells are still running and will close: api-1 · app, api-2 · app, api-3 · app and 2 more."
        )
    );
}

#[test]
fn each_end_is_said_in_plain_words() {
    let catalog = Catalog::new(Locale::En);
    let line = |end: ShellEnd| {
        end_line(&catalog, &tab(1, "api-0", ShellState::Ended(end))).expect("it ended")
    };
    assert_eq!(end_line(&catalog, &open(1, "api-0")), None);

    let done = line(ShellEnd::Exited { code: 0 });
    assert_eq!(done.text, "The shell is closed.");
    assert!(!done.failed);
    assert!(!line(ShellEnd::Exited { code: 2 }).failed);

    let refused = line(ShellEnd::Forbidden {
        message: String::from("pods \"api-0\" is forbidden"),
    });
    assert!(refused.text.contains("403") && refused.text.contains("pods/exec"));
    assert_eq!(
        refused.detail.as_deref(),
        Some("pods \"api-0\" is forbidden")
    );

    let dialing = "error dialing backend: No agent available";
    let failed = |status| {
        line(ShellEnd::Failed {
            status,
            message: String::from(dialing),
        })
    };
    let said = failed(Some(500));
    assert_eq!(said.text, "The cluster could not run the shell (HTTP 500).");
    assert_eq!(said.detail.as_deref(), Some(dialing));
    assert_eq!(failed(None).text, "The shell could not open.");

    assert!(line(ShellEnd::NoProgram).text.contains("no sh"));
    for end in [
        ShellEnd::Killed,
        ShellEnd::ConnectionLost,
        ShellEnd::NoProgram,
        ShellEnd::NotRunning,
        ShellEnd::Unreachable,
        ShellEnd::Refused {
            message: String::new(),
        },
        ShellEnd::Failed {
            status: Some(502),
            message: String::new(),
        },
    ] {
        let line = line(end.clone());
        assert!(line.failed, "{end:?}");
        assert_eq!(line.detail, None, "{end:?}");
        assert!(!line.text.contains('{'), "{end:?}: {}", line.text);
    }
}
