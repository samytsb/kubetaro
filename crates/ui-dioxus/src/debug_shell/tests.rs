use std::time::{Duration, Instant};

use kd_api::Event;
use kd_api::debug_shell::{DebugPod, DebugShell};
use kd_api::protected::ExecFacts;
use kd_catalog::Locale;

use super::*;
use crate::protected::fixture::{debug_confirmation, exec_confirmation, popup_open};
use crate::protected::{ProtectedModal, modal, modal_key, press_action, reconcile_popup};
use crate::shell_panel::{end_line, tab_name, take_list};
use crate::state::{CLICK_GUARD, Clock};

const RUNS: &str = "debugger-ab12c";

/// The Pod can take one; `running` debug containers run in it.
fn ready(running: &[&str]) -> DebugRead {
    DebugRead::Ready(DebugPod {
        uid: String::from("pod-uid"),
        joins: true,
        user: 1000,
        running: running
            .iter()
            .map(|name| DebugContainer {
                name: name.to_string(),
                image: String::from("alpine:3.22"),
            })
            .collect(),
    })
}

fn asks(read: DebugRead) -> ProtectedData {
    ProtectedData {
        confirmation: Some(Box::new(debug_confirmation(1, read))),
        ..ProtectedData::default()
    }
}

fn stage_of(ui: &UiState, data: &ProtectedData) -> Option<Stage> {
    match modal(ui, data)? {
        ProtectedModal::Debug(stage) => Some(stage),
        _ => None,
    }
}

fn add(image: &str) -> Option<Command> {
    Some(Command::OpenDebugShell {
        request: 1,
        choice: DebugChoice::Add {
            image: image.to_string(),
        },
    })
}

#[test]
fn only_a_debug_container_of_the_app_has_this_popup() {
    let ui = popup_open(UiState::default(), 1);
    assert_eq!(stage_of(&ui, &asks(ready(&[]))), Some(Stage::Add));
    // The template of the settings, or no connection: the terminal opens it.
    let mut request = debug_confirmation(1, ready(&[]));
    request.exec = Some(ExecFacts {
        program: None,
        debug: None,
        connected: true,
        kubectl: true,
    });
    for request in [request, exec_confirmation(1)] {
        assert_eq!(stage(&request, &ConfirmPopup::default()), None);
    }
}

#[test]
fn nothing_can_be_pressed_before_the_pod_is_read() {
    let mut ui = popup_open(UiState::default(), 1);
    for (read, stage) in [
        (DebugRead::Waiting, Stage::Reading),
        (DebugRead::Refused(DebugEnd::StaticPod), Stage::Refused),
    ] {
        let data = asks(read);
        assert_eq!(stage_of(&ui, &data), Some(stage));
        assert_eq!(press_action(&mut ui, &data), None);
        assert!(!ui.protected.popup.sent);
    }
    let data = asks(ready(&[]));
    assert_eq!(press_action(&mut ui, &data), add(DEFAULT_IMAGE));
    assert!(ui.protected.popup.sent);
    assert_eq!(press_action(&mut ui, &data), None, "sent once");
}

#[test]
fn the_field_starts_with_the_last_image_and_sends_only_an_image() {
    let data = asks(ready(&[]));
    let mut ui = popup_open(UiState::default(), 1);
    assert_eq!(image(&ui), DEFAULT_IMAGE);
    ui.debug_image = Some(String::from("alpine:3.22"));
    assert_eq!(image(&ui), "alpine:3.22");

    for typed in ["", "busybox --privileged", "https://example.com/a"] {
        ui.protected.popup.debug.image = Some(typed.to_string());
        assert_eq!(image(&ui), typed, "the field keeps what is typed");
        assert_eq!(press_action(&mut ui, &data), None, "{typed:?}");
        assert!(!ui.protected.popup.sent);
    }
    // A name pasted with the end of its line.
    ui.protected.popup.debug.image = Some(String::from(" nicolaka/netshoot:v0.13\n"));
    assert_eq!(press_action(&mut ui, &data), add("nicolaka/netshoot:v0.13"));
}

#[test]
fn a_container_that_runs_is_entered_and_another_one_is_a_second_choice() {
    let data = asks(ready(&["debugger-old", RUNS]));
    let mut ui = popup_open(UiState::default(), 1);
    assert_eq!(stage_of(&ui, &data), Some(Stage::Enter));
    let enter = Command::OpenDebugShell {
        request: 1,
        choice: DebugChoice::Enter {
            container: RUNS.to_string(),
        },
    };
    assert_eq!(press_action(&mut ui.clone(), &data), Some(enter));

    add_another(&mut ui, &data);
    assert_eq!(stage_of(&ui, &data), Some(Stage::Add));
    assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Cancel));
    // The button under the pointer adds a container now: its guard starts again.
    assert_eq!(press_action(&mut ui, &data), None);
    ui.clock = Clock::Fixed(ui.clock.now() + CLICK_GUARD);
    assert_eq!(press_action(&mut ui, &data), add(DEFAULT_IMAGE));
}

/// A second click of the one that opened the popup changes nothing.
#[test]
fn another_one_waits_for_the_guard_too() {
    let data = asks(ready(&[RUNS]));
    let mut ui = popup_open(UiState::default(), 1);
    ui.protected.popup.opened_at = Some(ui.clock.now());
    add_another(&mut ui, &data);
    assert_eq!(stage_of(&ui, &data), Some(Stage::Enter));
}

#[test]
fn what_is_typed_stays_when_the_pod_was_read() {
    let mut data = asks(DebugRead::Waiting);
    let mut ui = UiState::default();
    let t0 = Instant::now();
    reconcile_popup(&mut ui.protected, &data, t0);
    ui.protected.popup.debug.image = Some(String::from("alpine:3.22"));
    ui.protected.popup.focus = Some(ConfirmButton::Image);
    let mut read = debug_confirmation(2, ready(&[]));
    read.request = 2;
    data.apply(Event::ConfirmationRequired {
        request: Box::new(read),
    });
    reconcile_popup(&mut ui.protected, &data, t0 + Duration::from_secs(1));
    assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Image));
    assert_eq!(image(&ui), "alpine:3.22");
}

/// "Change the image…" gives the one that failed back, to correct it; the next popup does not
/// have it any more.
#[test]
fn the_image_that_failed_is_in_the_field_of_the_next_popup_only() {
    let t0 = Instant::now();
    let mut ui = UiState::default();
    ui.protected.debug_retry = Some(String::from("busybx:1.36"));
    reconcile_popup(&mut ui.protected, &asks(DebugRead::Waiting), t0);
    assert_eq!(image(&ui), "busybx:1.36");
    reconcile_popup(&mut ui.protected, &ProtectedData::default(), t0);
    reconcile_popup(&mut ui.protected, &asks(DebugRead::Waiting), t0);
    assert_eq!(image(&ui), DEFAULT_IMAGE);

    // A popup about something else takes it away.
    ui.protected.debug_retry = Some(String::from("busybx:1.36"));
    let mut other = asks(DebugRead::Waiting);
    other.confirmation = Some(Box::new(exec_confirmation(9)));
    reconcile_popup(&mut ui.protected, &other, t0);
    assert_eq!(ui.protected.debug_retry, None);
}

fn plain(name: KeyName) -> KeyInput {
    KeyInput::plain(name)
}

#[test]
fn the_field_types_every_key_and_enter_only_goes_to_the_button() {
    use ConfirmButton::{Action, Another, Cancel, Image};
    let on = |stage, focus, input: &KeyInput| {
        modal_key(&ProtectedModal::Debug(stage), Some(focus), input)
    };
    for text in ["a", "d", "j", "/", ":", " "] {
        let typed = on(Stage::Add, Image, &KeyInput::char(text));
        assert_eq!(typed, ProtectedKey::Pass, "{text:?}");
    }
    let held = KeyInput {
        repeat: true,
        ..plain(KeyName::Backspace)
    };
    assert_eq!(on(Stage::Add, Image, &held), ProtectedKey::Pass);
    let enter = plain(KeyName::Enter);
    assert_eq!(
        on(Stage::Add, Image, &enter),
        ProtectedKey::Focus(Action),
        "a container is never added from the field"
    );
    assert_eq!(on(Stage::Add, Action, &enter), ProtectedKey::Press);
    assert_eq!(on(Stage::Add, Cancel, &enter), ProtectedKey::Cancel);
    assert_eq!(
        on(Stage::Enter, Another, &enter),
        ProtectedKey::PressAnother
    );
    let held = KeyInput {
        repeat: true,
        ..enter.clone()
    };
    for focus in [Image, Action, Another] {
        assert_eq!(on(Stage::Add, focus, &held), ProtectedKey::Hold);
    }
    // A letter elsewhere is nobody's.
    assert_eq!(
        on(Stage::Add, Cancel, &KeyInput::char("d")),
        ProtectedKey::Hold
    );
    assert_eq!(
        on(Stage::Add, Image, &plain(KeyName::Escape)),
        ProtectedKey::Cancel
    );
}

#[test]
fn tab_goes_round_what_each_form_has() {
    use ConfirmButton::{Action, Another, Cancel, Image};
    let tab = plain(KeyName::Tab);
    for (stage, stops) in [
        (Stage::Add, vec![Image, Cancel, Action]),
        (Stage::Enter, vec![Cancel, Another, Action]),
        (Stage::Reading, vec![Cancel]),
    ] {
        for (index, from) in stops.iter().enumerate() {
            let to = stops[(index + 1) % stops.len()];
            assert_eq!(
                key(stage, Some(*from), &tab),
                ProtectedKey::Focus(to),
                "{stage:?}"
            );
        }
    }
    // The command of a refusal can be copied: the webview goes to its button.
    assert_eq!(key(Stage::Refused, Some(Cancel), &tab), ProtectedKey::Pass);
}

// ------------------------------------------------------------------ the panel

fn shell(ours: bool, state: ShellState) -> ShellSummary {
    ShellSummary {
        id: 1,
        pod: kd_api::ObjectKey::namespaced(kd_api::Kind::Pod, "shop", "api-0"),
        container: String::from("debugger-x1"),
        program: String::from("sh"),
        debug: Some(DebugShell {
            target: String::from("app"),
            image: String::from("alpine:3.22"),
            restricted: false,
            ours,
        }),
        state,
    }
}

fn ended(end: DebugEnd) -> ShellSummary {
    shell(true, ShellState::Ended(ShellEnd::Debug(end)))
}

#[test]
fn its_tab_has_the_name_of_the_container_it_is_beside() {
    let tab = shell(true, ShellState::Connecting);
    assert_eq!(tab_name(&tab), "api-0 · app · debug");
}

#[test]
fn the_image_that_started_is_the_next_one_proposed() {
    let mut ui = UiState::default();
    let starting = shell(true, ShellState::Starting(DebugStep::Starting));
    let saved = |effects: Vec<Effect>| {
        effects.into_iter().find_map(|effect| match effect {
            Effect::SaveDebugImage(image) => Some(image),
            _ => None,
        })
    };
    assert_eq!(saved(take_list(&mut ui, vec![starting])), None);
    assert_eq!(ui.debug_image, None, "it may never start");
    let open = shell(true, ShellState::Open);
    let effects = take_list(&mut ui, vec![open.clone()]);
    assert_eq!(saved(effects).as_deref(), Some("alpine:3.22"));
    assert_eq!(ui.debug_image.as_deref(), Some("alpine:3.22"));
    // Said once, however the list changes then.
    let mut other = open.clone();
    other.id = 2;
    other.debug = None;
    assert_eq!(saved(take_list(&mut ui, vec![open, other])), None);
}

/// Someone else's image is not the choice of this user.
#[test]
fn the_image_of_a_container_entered_is_not_remembered() {
    let mut ui = UiState::default();
    let _ = take_list(&mut ui, vec![shell(false, ShellState::Open)]);
    assert_eq!(ui.debug_image, None);
}

#[test]
fn each_step_says_what_is_going_on() {
    let catalog = Catalog::new(Locale::En);
    let tab = shell(true, ShellState::Starting(DebugStep::Adding));
    assert_eq!(
        step_line(&catalog, &tab, DebugStep::Adding),
        "Adding a debug container to api-0…"
    );
    assert!(step_line(&catalog, &tab, DebugStep::Starting).contains("downloading alpine:3.22"));
}

fn all_ends() -> Vec<(DebugEnd, &'static str)> {
    let text = |text: &str| text.to_string();
    let image = || text("busybx:1.36");
    let message = || text("the node said so");
    vec![
        (
            DebugEnd::Image {
                image: image(),
                message: message(),
            },
            "could not download busybx:1.36",
        ),
        (
            DebugEnd::NoShell { image: image() },
            "busybx:1.36 has no sh",
        ),
        (
            DebugEnd::Forbidden {
                verb: text("patch"),
                resource: text("pods/ephemeralcontainers"),
                message: message(),
                command: Some(text("kubectl auth can-i patch pods")),
            },
            "cannot patch pods/ephemeralcontainers here (403)",
        ),
        (
            DebugEnd::Policy {
                message: message(),
                restricted: false,
            },
            "refuses this container.",
        ),
        (
            DebugEnd::Policy {
                message: message(),
                restricted: true,
            },
            "even with restricted rights",
        ),
        (DebugEnd::TooOld, "Kubernetes 1.23"),
        (DebugEnd::StaticPod, "is static"),
        (DebugEnd::PodEnded, "has ended"),
        (DebugEnd::PodGone, "is gone"),
        (
            DebugEnd::CannotStart { message: message() },
            "could not start",
        ),
        (DebugEnd::Stopped { code: 137 }, "code 137"),
        (DebugEnd::Timeout { message: message() }, "within 5 minutes"),
        (DebugEnd::NoAnswer, "may have been added"),
        (DebugEnd::Unreachable, "does not answer"),
        (DebugEnd::Refused { message: message() }, "refused"),
        (
            DebugEnd::Failed {
                status: Some(500),
                message: message(),
            },
            "could not open the debug container (HTTP 500)",
        ),
        (
            DebugEnd::Failed {
                status: None,
                message: message(),
            },
            "The debug container could not open.",
        ),
    ]
}

#[test]
fn each_failure_is_said_for_what_it_is() {
    let catalog = Catalog::new(Locale::En);
    for (end, words) in all_ends() {
        let said = end_said(&catalog, &end);
        assert!(said.text.contains(words), "{end:?}: {}", said.text);
        assert!(!said.text.contains('{'), "{}", said.text);
        let quotes = format!("{end:?}").contains("the node said so");
        assert_eq!(
            said.detail.as_deref(),
            quotes.then_some("the node said so"),
            "{end:?}"
        );
        assert_eq!(
            said.command.is_some(),
            matches!(end, DebugEnd::Forbidden { .. })
        );
        let line = end_line(&catalog, &ended(end)).expect("it ended");
        assert_eq!((line.text, line.detail), (said.text, said.detail));
        assert_eq!(line.command, said.command);
        assert!(line.failed);
    }
}

#[test]
fn the_button_after_a_failure_is_the_one_that_can_help() {
    use ExecShellChoice::{DebugRestricted, KubectlDebug};
    for (end, _) in all_ends() {
        let expected = match &end {
            DebugEnd::Image { .. } | DebugEnd::NoShell { .. } => {
                Some((KubectlDebug, texts::CHANGE_IMAGE))
            }
            DebugEnd::Policy {
                restricted: false, ..
            } => Some((DebugRestricted, texts::RESTRICTED)),
            DebugEnd::Policy { .. }
            | DebugEnd::TooOld
            | DebugEnd::StaticPod
            | DebugEnd::PodEnded
            | DebugEnd::PodGone => None,
            _ => Some((KubectlDebug, shell_texts::REOPEN)),
        };
        assert_eq!(next(&ended(end.clone())), expected, "{end:?}");
    }
    // The restricted form stays the one asked for.
    let mut tab = ended(DebugEnd::CannotStart {
        message: String::new(),
    });
    if let Some(debug) = tab.debug.as_mut() {
        debug.restricted = true;
    }
    assert_eq!(next(&tab), Some((DebugRestricted, shell_texts::REOPEN)));
}

#[test]
fn a_shell_without_a_program_leads_to_a_debug_container() {
    let mut tab = shell(true, ShellState::Ended(ShellEnd::NoProgram));
    tab.debug = None;
    let debug = Some((ExecShellChoice::KubectlDebug, texts::BESIDE));
    assert_eq!(next(&tab), debug);
    tab.state = ShellState::Ended(ShellEnd::ConnectionLost);
    let again = Some((ExecShellChoice::Sh, shell_texts::REOPEN));
    assert_eq!(next(&tab), again);
    tab.state = ShellState::Ended(ShellEnd::Forbidden {
        message: String::new(),
    });
    let elsewhere = Some((ExecShellChoice::Sh, shell_texts::OTHER_WAY));
    assert_eq!(next(&tab), elsewhere);
    // The popup of a debug container never opens the terminal: it is only asked again.
    let refused = shell(true, tab.state.clone());
    let again = Some((ExecShellChoice::KubectlDebug, shell_texts::REOPEN));
    assert_eq!(next(&refused), again);
    assert_eq!(next(&shell(true, ShellState::Open)), None);
}

/// T10: what ran in a container of the app ends with it. In someone else's it may go on.
#[test]
fn a_lost_connection_says_what_becomes_of_the_container() {
    let catalog = Catalog::new(Locale::En);
    let lost = |ours| {
        let tab = shell(ours, ShellState::Ended(ShellEnd::ConnectionLost));
        end_line(&catalog, &tab).expect("it ended").text
    };
    assert!(lost(true).contains("ends by itself"));
    assert!(lost(false).contains("may still run"));
}
