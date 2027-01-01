//! The command palette (⌘K), the shortcuts sheet (`?`) and the window keys of step 2,
//! on the reducer with fixtures, and the palette re-rendered in place:
//! - ⌘K opens and closes the palette, Escape gives the focus back where it was (the
//!   filter field too); `?` opens the sheet, Escape or `?` closes it;
//! - G then P, E or O within one second (an injected clock), never after;
//! - single letters and `?` type in text fields (the filter, the log search, the
//!   palette field);
//! - ⌘[ goes back one place of a bounded history; `e` and `v` show the Events and
//!   YAML tabs; ⌘O opens the context picker; ⌘⇧N lists the namespaces of every list
//!   and sets the one of every list as the namespace token does;
//! - every window shortcut is locked during a protected flow and under a dialog;
//! - safety: the Shell of the palette is the exec of `s` (same detail, chooser and
//!   request, which the host answers with its confirmation popup); "Afficher les
//!   valeurs" opens the detail of the Secret, then asks its values once, as its button
//!   does, and is never disabled (no confirmation: a read that cannot run says why);
//! - the editing chords reach the palette field; ⌘[ works on a French Mac layout; a
//!   lone modifier does not end a G sequence; the sheet opened from the palette gives
//!   the focus back where the palette was opened;
//! - the result list diffs in place while the query changes (keyed items only), and
//!   only the highlighted row shows ↵.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dioxus::dioxus_core::ScopeId;
use dioxus::prelude::*;
use dioxus::prelude::{Code as KeyCode, Key, Modifiers};
use kd_api::detail::DetailTab;
use kd_api::resources::{KindView, ResourceId};
use kd_api::rows::{EsoSyncState, ExternalSecretRow, PodRow, Severity, StoreRefRow};
use kd_api::view::{NamespaceFilter, TableId, TableSnapshot};
use kd_api::{Code, Command, Kind, ObjectKey, Params};
use kd_catalog::{Catalog, Locale, keys};
use kd_shell::palette::{PaletteCell, PaletteEntry, PaletteIndex};
use kd_tokens::room::{Light, size};
use kd_ui_dioxus::access::AccessTab;
use kd_ui_dioxus::actions::ObjectAction;
use kd_ui_dioxus::drawer::open_object;
use kd_ui_dioxus::fixture::fleet::dump_page;
use kd_ui_dioxus::fixture::{detail_pod, detail_ui, pod_detail, screen_two_pods};
use kd_ui_dioxus::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, handle_key, open_detail,
};
use kd_ui_dioxus::matcher;
use kd_ui_dioxus::palette::{
    ActionItem, GoToItem, Group, NamespaceTarget, PaletteMode, PaletteRow, RESOURCE_LIMIT,
    RowAction, RowId, RowSources, cursor, highlight, resolve_in_frame, resolve_show_pending, rows,
};
use kd_ui_dioxus::protected::fixture::{FAKE_VALUE, secret_fixture, secret_key};
use kd_ui_dioxus::protected::{ActionKind, exec_request, open_pending_exec};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Clock, HISTORY_LIMIT, Region, Screen, UiState};
use kd_ui_dioxus::text::{Weight, ui_text_width};
use kd_ui_dioxus::ui::{App, AppContext};

// ------------------------------------------------------------------ helpers

fn entry(kind: Kind, namespace: &str, name: &str, state: &str, severity: Severity) -> PaletteEntry {
    PaletteEntry::new(
        ObjectKey::namespaced(kind, namespace, name),
        state.to_string(),
        severity,
    )
}

/// An index as a host builds it: the S1 story and a few Pods.
fn index() -> PaletteIndex {
    PaletteIndex {
        revision: 1,
        entries: vec![
            entry(
                Kind::Pod,
                "payments",
                "api-7d9f8c6b5-x2k8q",
                "CrashLoopBackOff",
                Severity::Failing,
            ),
            entry(Kind::Pod, "web", "web-0", "Running", Severity::Healthy),
            entry(
                Kind::ExternalSecret,
                "payments",
                "db-credentials",
                "SecretSyncedError",
                Severity::Failing,
            ),
            entry(
                Kind::Secret,
                "payments",
                "db-credentials",
                "",
                Severity::Unknown,
            ),
            entry(
                Kind::Secret,
                "reporting",
                "db-credentials-ro",
                "",
                Severity::Unknown,
            ),
        ],
    }
}

fn list_of(key: &ObjectKey) -> Option<Screen> {
    match key.kind {
        Kind::Pod => Some(Screen::Pods),
        Kind::ExternalSecret => Some(Screen::ExternalSecrets),
        _ => None,
    }
}

/// The rows of the palette in `ui`, from `index`.
fn palette_rows(
    ui: &UiState,
    index: &PaletteIndex,
    namespaces: &NamespaceTarget,
    exec_block: Option<(Code, Params)>,
) -> Vec<PaletteRow> {
    palette_rows_blocked(ui, index, namespaces, exec_block, None)
}

/// [`palette_rows`] with the reason the actions that act on the cluster (delete,
/// port-forward) are disabled.
fn palette_rows_blocked(
    ui: &UiState,
    index: &PaletteIndex,
    namespaces: &NamespaceTarget,
    exec_block: Option<(Code, Params)>,
    cluster_block: Option<(Code, Params)>,
) -> Vec<PaletteRow> {
    let found = matcher::best(
        &index.entries,
        &matcher::normalize(&ui.palette.query),
        RESOURCE_LIMIT,
    );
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
            screen: Screen::ExternalSecrets,
            label: "External Secrets".to_string(),
            suggested: true,
        },
    ];
    let actions = vec![
        ActionItem {
            action: RowAction::SwitchContext,
            label: "Switch context…".to_string(),
        },
        ActionItem {
            action: RowAction::SwitchNamespace,
            label: "Switch namespace…".to_string(),
        },
        ActionItem {
            action: RowAction::Shortcuts,
            label: "Keyboard shortcuts".to_string(),
        },
    ];
    let block = move |_: &ObjectKey, action: ObjectAction| match action.gate() {
        Some(ActionKind::Exec) => exec_block.clone(),
        _ => cluster_block.clone(),
    };
    rows(
        &ui.palette,
        &RowSources {
            index,
            found: &found,
            go_to: &go_to,
            actions: &actions,
            namespaces,
            list_of: &list_of,
            block: &block,
            state: &|_: &ObjectKey| kd_ui_dioxus::actions::ObjectState::default(),
            in_problem: &|_: &ObjectKey| false,
            contexts: &[],
            all_contexts: false,
        },
    )
}

/// What a key press may change around the reducer.
#[derive(Default)]
struct Around {
    rows: Vec<PaletteRow>,
    dialog_open: bool,
    exec_block: Option<(Code, Params)>,
    current_context: Option<&'static str>,
}

fn press_with(ui: &mut UiState, input: KeyInput, around: &Around) -> KeyOutcome {
    let view = screen_two_pods();
    handle_key(
        ui,
        &input,
        &KeyContext {
            table: &view,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            chain_steps: &[],
            logs: Default::default(),
            known_chain: false,
            exec_block: around.exec_block.clone(),
            edit_block: None,
            dialog_open: around.dialog_open,
            current_context: around.current_context,
            palette: &around.rows,
            kind_views: &[],
            issues: None,
            namespace_token: false,
            kinds: &kd_api::resources::KindList::default(),
        },
    )
}

fn press(ui: &mut UiState, input: KeyInput) -> KeyOutcome {
    press_with(ui, input, &Around::default())
}

/// Presses `input` with the rows of the open palette.
fn press_palette(ui: &mut UiState, input: KeyInput, namespaces: &NamespaceTarget) -> KeyOutcome {
    let around = Around {
        rows: palette_rows(ui, &index(), namespaces, None),
        ..Around::default()
    };
    press_with(ui, input, &around)
}

fn command(text: &str) -> KeyInput {
    KeyInput {
        command: true,
        ..KeyInput::char(text)
    }
}

fn command_shift(text: &str) -> KeyInput {
    KeyInput {
        command: true,
        shift: true,
        ..KeyInput::char(text)
    }
}

fn key(name: KeyName) -> KeyInput {
    KeyInput::plain(name)
}

/// The command modifier of this system: ⌘ on macOS, Ctrl elsewhere.
fn command_modifier() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    }
}

/// A key event as the webview sends it.
fn event(key: Key, code: KeyCode, modifiers: Modifiers) -> KeyInput {
    KeyInput::from_dioxus(&key, code, modifiers)
}

fn with_clock(ui: UiState, at: Instant) -> UiState {
    UiState {
        clock: Clock::Fixed(at),
        ..ui
    }
}

fn sent(effects: &[Effect]) -> Vec<Command> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command.clone()),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------------ ⌘K, ?, Escape

#[test]
fn cmd_k_opens_the_palette_and_cmd_k_or_escape_closes_it_with_the_focus_back() {
    let mut ui = UiState::default();
    let outcome = press(&mut ui, command("k"));
    assert!(outcome.handled && ui.palette.open);
    assert_eq!(ui.palette.mode, PaletteMode::Search);
    assert_eq!(
        outcome.effects,
        vec![
            Effect::PaletteIndex(true),
            Effect::Focus(FocusTarget::PaletteInput)
        ]
    );
    let outcome = press_palette(&mut ui, command("k"), &NamespaceTarget::None);
    assert!(outcome.handled && !ui.palette.open);
    assert_eq!(
        outcome.effects,
        vec![
            Effect::PaletteIndex(false),
            Effect::Focus(FocusTarget::Table)
        ]
    );

    // From the filter field (a text field: ⌘K still works), Escape gives the focus back
    // to the field.
    let mut ui = UiState::default();
    ui.pods.filter_focused = true;
    assert!(press(&mut ui, command("k")).handled);
    assert_eq!(ui.palette.return_focus, FocusTarget::Filter);
    ui.pods.filter_focused = false; // the field lost the DOM focus to the palette
    let outcome = press_palette(&mut ui, key(KeyName::Escape), &NamespaceTarget::None);
    assert!(!ui.palette.open);
    assert_eq!(
        outcome.effects.last(),
        Some(&Effect::Focus(FocusTarget::Filter))
    );
    assert!(ui.pods.filter_focused);

    // From the search of the logs.
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    if let Some(detail) = ui.detail.as_mut() {
        detail.logs.search.focused = true;
    }
    press(&mut ui, command("k"));
    assert_eq!(ui.palette.return_focus, FocusTarget::LogSearch);
    let outcome = press_palette(&mut ui, key(KeyName::Escape), &NamespaceTarget::None);
    assert_eq!(
        outcome.effects.last(),
        Some(&Effect::Focus(FocusTarget::LogSearch))
    );
}

/// The palette gives the focus back to the field that had it: the question of the
/// assistant, the search of the logs, the editor, the path of the files, the filter of the
/// resources.
#[test]
fn closing_the_palette_gives_the_focus_back_to_the_field_it_was_opened_from() {
    /// The field has the keyboard, or lost it.
    type Set = fn(&mut UiState, bool);
    fn detail(ui: &mut UiState) -> &mut kd_ui_dioxus::state::DetailUi {
        ui.detail.as_mut().expect("a detail")
    }
    let fields: [(DetailTab, FocusTarget, Set); 5] = [
        (DetailTab::Overview, FocusTarget::Composer, |ui, focused| {
            ui.assistant.focused = focused
        }),
        (DetailTab::Logs, FocusTarget::LogSearch, |ui, focused| {
            detail(ui).logs.search.focused = focused;
        }),
        (DetailTab::Yaml, FocusTarget::Editor, |ui, focused| {
            detail(ui).edit.get_or_insert_default().focused = focused;
        }),
        (DetailTab::Files, FocusTarget::FilesPath, |ui, focused| {
            detail(ui).files.path_focused = focused;
        }),
        (
            DetailTab::Resources,
            FocusTarget::ArgoFilter,
            |ui, focused| detail(ui).argo.filter_focused = focused,
        ),
    ];
    for (tab, target, set) in fields {
        let mut ui = detail_ui(detail_pod(), tab);
        // No field has it: the drawer gets it back. Then the field.
        for (focused, back) in [(false, FocusTarget::Detail), (true, target)] {
            set(&mut ui, focused);
            assert!(press(&mut ui, command("k")).handled && ui.palette.open);
            set(&mut ui, false); // the field lost the DOM focus to the palette
            let outcome = press_palette(&mut ui, key(KeyName::Escape), &NamespaceTarget::None);
            assert!(!ui.palette.open);
            assert_eq!(
                outcome.effects.last(),
                Some(&Effect::Focus(back)),
                "{tab:?}"
            );
        }
    }
}

#[test]
fn question_mark_opens_the_sheet_and_escape_or_question_mark_closes_it() {
    let mut ui = UiState {
        focus: Region::Sidebar,
        ..UiState::default()
    };
    let outcome = press(&mut ui, KeyInput::char("?"));
    assert!(outcome.handled && ui.shortcuts_open);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Sheet)]);
    // The sheet keeps the keys: j does not move the sidebar.
    let cursor = ui.sidebar_cursor.clone();
    assert!(press(&mut ui, KeyInput::char("j")).handled);
    assert_eq!(ui.sidebar_cursor, cursor);
    let outcome = press(&mut ui, KeyInput::char("?"));
    assert!(!ui.shortcuts_open);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Sidebar)]);
    press(&mut ui, KeyInput::char("?"));
    press(&mut ui, key(KeyName::Escape));
    assert!(!ui.shortcuts_open);
}

// ------------------------------------------------------------------ G then P, E, O

#[test]
fn g_then_p_e_or_o_within_one_second_shows_the_screen_and_never_after() {
    let start = Instant::now();
    let mut ui = with_clock(
        UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        },
        start,
    );
    assert!(press(&mut ui, KeyInput::char("g")).handled);
    ui.clock = Clock::Fixed(start + Duration::from_millis(900));
    let outcome = press(&mut ui, KeyInput::char("p"));
    assert!(outcome.handled);
    assert_eq!(ui.screen, Screen::Pods);
    assert_eq!(ui.focus, Region::Table);
    assert!(ui.go_pending.is_none());

    // G then E, G then O.
    press(&mut ui, KeyInput::char("g"));
    press(&mut ui, KeyInput::char("e"));
    assert_eq!(ui.screen, Screen::ExternalSecrets);
    press(&mut ui, KeyInput::char("g"));
    press(&mut ui, KeyInput::char("o"));
    assert_eq!(ui.screen, Screen::Overview);

    // After the window: P alone does nothing, the screen stays.
    ui.clock = Clock::Fixed(start + Duration::from_secs(10));
    press(&mut ui, KeyInput::char("g"));
    ui.clock = Clock::Fixed(start + Duration::from_millis(11_100));
    press(&mut ui, KeyInput::char("p"));
    assert_eq!(ui.screen, Screen::Overview, "1.1 s after G: no sequence");

    // Typed as drawn (capitals): Shift pressed alone before each letter does not end
    // the sequence; neither do the other modifiers.
    let mut ui = with_clock(
        UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        },
        start,
    );
    let shift = || event(Key::Shift, KeyCode::ShiftLeft, Modifiers::SHIFT);
    for input in [
        shift(),
        event(
            Key::Character("G".to_string()),
            KeyCode::KeyG,
            Modifiers::SHIFT,
        ),
        shift(),
        event(
            Key::Character("P".to_string()),
            KeyCode::KeyP,
            Modifiers::SHIFT,
        ),
    ] {
        press(&mut ui, input);
    }
    assert_eq!(ui.screen, Screen::Pods, "⇧G then ⇧P");
    // g, Shift, Shift+E; g, Caps Lock, Alt, Ctrl, ⌘ alone, o.
    press(&mut ui, KeyInput::char("g"));
    let outcome = press(&mut ui, shift());
    assert!(
        !outcome.handled && outcome.effects.is_empty(),
        "a lone modifier"
    );
    press(
        &mut ui,
        event(
            Key::Character("E".to_string()),
            KeyCode::KeyE,
            Modifiers::SHIFT,
        ),
    );
    assert_eq!(ui.screen, Screen::ExternalSecrets, "g then ⇧E");
    press(&mut ui, KeyInput::char("g"));
    for (lone, code, modifiers) in [
        (Key::CapsLock, KeyCode::CapsLock, Modifiers::empty()),
        (Key::Alt, KeyCode::AltLeft, Modifiers::ALT),
        (Key::Control, KeyCode::ControlLeft, Modifiers::CONTROL),
        (Key::Meta, KeyCode::MetaLeft, Modifiers::META),
    ] {
        assert!(!press(&mut ui, event(lone, code, modifiers)).handled);
    }
    press(&mut ui, KeyInput::char("o"));
    assert_eq!(
        ui.screen,
        Screen::Overview,
        "g then o through the modifiers"
    );

    // Another key ends the sequence: G, j, P does not show Pods.
    let mut ui = with_clock(
        UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        },
        start,
    );
    press(&mut ui, KeyInput::char("g"));
    press(&mut ui, KeyInput::char("j"));
    press(&mut ui, KeyInput::char("p"));
    assert_eq!(ui.screen, Screen::ExternalSecrets);

    // In a detail, `e` alone (after the window) is the Events tab, within it the ESO view.
    let mut ui = with_clock(detail_ui(detail_pod(), DetailTab::Overview), start);
    press(&mut ui, KeyInput::char("g"));
    ui.clock = Clock::Fixed(start + Duration::from_secs(2));
    press(&mut ui, KeyInput::char("e"));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Events)
    );
    press(&mut ui, KeyInput::char("g"));
    press(&mut ui, KeyInput::char("e"));
    assert!(ui.detail.is_none(), "the detail closes for the screen");
    assert_eq!(ui.screen, Screen::ExternalSecrets);
}

// ------------------------------------------------------------------ text fields

#[test]
fn single_letters_and_question_mark_type_in_text_fields() {
    let start = Instant::now();
    // The filter of the list.
    let mut ui = with_clock(UiState::default(), start);
    ui.pods.filter_focused = true;
    for typed in ["?", "g", "e", "v", "w"] {
        let outcome = press(&mut ui, KeyInput::char(typed));
        assert!(!outcome.handled, "{typed} types into the filter");
    }
    assert!(!ui.shortcuts_open && ui.go_pending.is_none());
    press(&mut ui, KeyInput::char("p"));
    assert_eq!(ui.screen, Screen::Pods);

    // The search of the logs.
    let mut ui = with_clock(detail_ui(detail_pod(), DetailTab::Logs), start);
    if let Some(detail) = ui.detail.as_mut() {
        detail.logs.search.focused = true;
    }
    for typed in ["?", "g", "e", "v"] {
        assert!(!press(&mut ui, KeyInput::char(typed)).handled, "{typed}");
    }
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Logs)
    );
    assert!(!ui.shortcuts_open);

    // The field of the palette.
    let mut ui = with_clock(UiState::default(), start);
    press(&mut ui, command("k"));
    for typed in ["?", "g", "p", "j", "s"] {
        let outcome = press_palette(&mut ui, KeyInput::char(typed), &NamespaceTarget::None);
        assert!(!outcome.handled, "{typed} types into the palette");
    }
    assert!(ui.palette.open && !ui.shortcuts_open);
    assert_eq!(ui.screen, Screen::Pods);
    // The window shortcuts wait for the palette to close; the editing ones go on.
    assert!(press_palette(&mut ui, KeyInput::command_digit(1), &NamespaceTarget::None).handled);
    assert_eq!(ui.focus, Region::Table);
    assert!(!press_palette(&mut ui, command("v"), &NamespaceTarget::None).handled);
}

/// The editing chords of a text field reach the palette field (the webview edits it):
/// ⌘⌫ clears the query, ⌘← ⌘→ go to its ends, ⌘⇧← selects (Ctrl outside macOS, with
/// the word moves of Ctrl). Only the window shortcuts are held.
#[test]
fn the_editing_chords_reach_the_palette_field() {
    let none = NamespaceTarget::None;
    let mut ui = UiState::default();
    press(&mut ui, command("k"));
    ui.palette.query = "db-cred".to_string();
    let cmd = command_modifier();
    for (name, input) in [
        ("⌘⌫", event(Key::Backspace, KeyCode::Backspace, cmd)),
        ("⌘⌦", event(Key::Delete, KeyCode::Delete, cmd)),
        ("⌘←", event(Key::ArrowLeft, KeyCode::ArrowLeft, cmd)),
        ("⌘→", event(Key::ArrowRight, KeyCode::ArrowRight, cmd)),
        ("⌘↑", event(Key::ArrowUp, KeyCode::ArrowUp, cmd)),
        (
            "⌘⇧←",
            event(Key::ArrowLeft, KeyCode::ArrowLeft, cmd | Modifiers::SHIFT),
        ),
        (
            "⌘⇧→",
            event(Key::ArrowRight, KeyCode::ArrowRight, cmd | Modifiers::SHIFT),
        ),
        (
            "⌘A",
            event(Key::Character("a".to_string()), KeyCode::KeyA, cmd),
        ),
        (
            "⌘Y",
            event(Key::Character("y".to_string()), KeyCode::KeyY, cmd),
        ),
        (
            "⌘⇧Z",
            event(
                Key::Character("Z".to_string()),
                KeyCode::KeyZ,
                cmd | Modifiers::SHIFT,
            ),
        ),
    ] {
        let before = ui.clone();
        let outcome = press_palette(&mut ui, input, &none);
        assert!(!outcome.handled, "{name} goes to the field");
        assert_eq!(ui, before, "{name} changes nothing of the palette");
    }
    // The window shortcuts stay held while it is open.
    for (name, input) in [
        ("⌘O", command("o")),
        ("⌘⇧N", command_shift("N")),
        ("⌘[", command("[")),
        ("⌘0", KeyInput::command_digit(0)),
        ("⌘2", KeyInput::command_digit(2)),
    ] {
        let outcome = press_palette(&mut ui, input, &none);
        assert!(outcome.handled && outcome.effects.is_empty(), "{name}");
        assert!(ui.palette.open && !ui.picker.open, "{name}");
    }
}

// ------------------------------------------------------------------ ⌘[, e, v, ⌘O, ⌘⇧N

#[test]
fn cmd_bracket_goes_back_one_place_of_a_bounded_history() {
    let mut ui = with_clock(UiState::default(), Instant::now());
    // Nothing to go back to: the key is ours, nothing moves.
    assert!(press(&mut ui, command("[")).handled);
    assert_eq!(ui.screen, Screen::Pods);

    press(&mut ui, KeyInput::char("g"));
    press(&mut ui, KeyInput::char("e"));
    let secret = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db-credentials");
    open_detail(
        &mut ui,
        TableId::ExternalSecrets,
        secret.clone(),
        DetailTab::Overview,
    );
    assert_eq!(ui.history.len(), 2);

    let outcome = press(&mut ui, command("["));
    assert!(outcome.handled);
    assert!(ui.detail.is_none(), "back to the list of the ESO view");
    assert_eq!(ui.screen, Screen::ExternalSecrets);
    assert!(sent(&outcome.effects).contains(&Command::CloseDetail));
    press(&mut ui, command("["));
    assert_eq!(ui.screen, Screen::Pods);
    assert!(ui.history.is_empty(), "going back adds nothing");

    // Back to a detail: it opens again.
    open_detail(&mut ui, TableId::Pods, detail_pod(), DetailTab::Logs);
    press(&mut ui, KeyInput::char("g"));
    press(&mut ui, KeyInput::char("o"));
    let outcome = press(&mut ui, command("["));
    assert_eq!(ui.screen, Screen::Pods);
    assert_eq!(
        ui.detail.as_ref().map(|detail| &detail.key),
        Some(&detail_pod())
    );
    assert!(sent(&outcome.effects).contains(&Command::OpenDetail { key: detail_pod() }));

    // A French Mac layout: `[` is ⌥⇧( (the Digit5 key), or ⌘ and the key right of P
    // (the dead ^, the physical `[` of a US layout). Both go back.
    let cmd = command_modifier();
    let french = [
        event(
            Key::Character("[".to_string()),
            KeyCode::Digit5,
            cmd | Modifiers::ALT | Modifiers::SHIFT,
        ),
        event(Key::Dead, KeyCode::BracketLeft, cmd),
    ];
    for input in french {
        let mut ui = with_clock(UiState::default(), Instant::now());
        press(&mut ui, KeyInput::char("g"));
        press(&mut ui, KeyInput::char("e"));
        assert_eq!(ui.screen, Screen::ExternalSecrets);
        let outcome = press(&mut ui, input.clone());
        assert!(outcome.handled, "{input:?}");
        assert_eq!(ui.screen, Screen::Pods, "{input:?} goes back");
    }
    // ⌘⇧[ on a US layout ("{") is the system's, not ours.
    let mut ui = with_clock(UiState::default(), Instant::now());
    press(&mut ui, KeyInput::char("g"));
    press(&mut ui, KeyInput::char("e"));
    let outcome = press(
        &mut ui,
        event(
            Key::Character("{".to_string()),
            KeyCode::BracketLeft,
            cmd | Modifiers::SHIFT,
        ),
    );
    assert!(!outcome.handled);
    assert_eq!(ui.screen, Screen::ExternalSecrets);

    // At most 20 places.
    for _ in 0..30 {
        press(&mut ui, KeyInput::char("g"));
        press(&mut ui, KeyInput::char("e"));
        press(&mut ui, KeyInput::char("g"));
        press(&mut ui, KeyInput::char("p"));
    }
    assert_eq!(ui.history.len(), HISTORY_LIMIT);
}

#[test]
fn e_and_v_show_the_events_and_yaml_tabs_of_the_detail() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    assert!(press(&mut ui, KeyInput::char("e")).handled);
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Events)
    );
    let outcome = press(&mut ui, KeyInput::char("v"));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Yaml)
    );
    assert_eq!(
        sent(&outcome.effects),
        vec![Command::RequestYaml { key: detail_pod() }]
    );
    // d, l and w are unchanged.
    press(&mut ui, KeyInput::char("l"));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Logs)
    );
    press(&mut ui, KeyInput::char("d"));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Overview)
    );
}

#[test]
fn cmd_o_opens_the_context_picker_on_the_current_context() {
    let mut ui = UiState::default();
    let around = Around {
        current_context: Some("prod-eu-west"),
        ..Around::default()
    };
    let outcome = press_with(&mut ui, command("o"), &around);
    assert!(outcome.handled && ui.picker.open);
    assert_eq!(ui.picker.highlighted.as_deref(), Some("prod-eu-west"));
    assert_eq!(
        outcome.effects,
        vec![Effect::Focus(FocusTarget::PickerSearch)]
    );
    // Over the picker, the window shortcuts do nothing.
    press_with(&mut ui, command("k"), &around);
    press_with(&mut ui, KeyInput::char("?"), &around);
    assert!(!ui.palette.open && !ui.shortcuts_open && ui.picker.open);
}

#[test]
fn cmd_shift_n_lists_the_namespaces_and_sets_the_one_of_every_list() {
    let namespaces = NamespaceTarget::List(vec!["payments".to_string(), "web".to_string()]);
    let mut ui = UiState::default();
    let outcome = press(&mut ui, command_shift("N"));
    assert!(outcome.handled && ui.palette.open);
    assert_eq!(ui.palette.mode, PaletteMode::Namespace);
    press_palette(&mut ui, key(KeyName::ArrowDown), &namespaces);
    let outcome = press_palette(&mut ui, key(KeyName::Enter), &namespaces);
    assert!(!ui.palette.open);
    // One namespace for every list: one command per table of the host, as the token.
    let payments = NamespaceFilter::one("payments");
    assert_eq!(
        sent(&outcome.effects),
        vec![
            Command::SetNamespace {
                table: TableId::Pods,
                namespace: payments.clone(),
            },
            Command::SetNamespace {
                table: TableId::ExternalSecrets,
                namespace: payments.clone(),
            },
            Command::SetKindNamespace {
                namespace: payments.clone(),
            },
        ]
    );
    assert_eq!(ui.namespace, payments);
    assert_eq!(
        outcome.effects.last(),
        Some(&Effect::Focus(FocusTarget::Table))
    );

    // "Tous les namespaces" from a generic table: every list again.
    let deployments = kd_api::resources::ResourceId::of("apps", "deployments");
    let mut ui = UiState {
        screen: Screen::Kind(deployments),
        namespace: payments,
        ..UiState::default()
    };
    press(&mut ui, command_shift("n"));
    let outcome = press_palette(&mut ui, key(KeyName::Enter), &namespaces);
    assert_eq!(
        sent(&outcome.effects),
        vec![
            Command::SetNamespace {
                table: TableId::Pods,
                namespace: NamespaceFilter::all(),
            },
            Command::SetNamespace {
                table: TableId::ExternalSecrets,
                namespace: NamespaceFilter::all(),
            },
            Command::SetKindNamespace {
                namespace: NamespaceFilter::all()
            },
        ]
    );
    assert!(ui.namespace.is_all());

    // "Changer de namespace…" from the search switches the mode.
    let mut ui = UiState::default();
    press(&mut ui, command("k"));
    ui.palette.query = "namespace".to_string();
    let shown = palette_rows(&ui, &index(), &namespaces, None);
    assert_eq!(shown[0].action, RowAction::SwitchNamespace);
    press_palette(&mut ui, key(KeyName::Enter), &namespaces);
    assert!(ui.palette.open);
    assert_eq!(ui.palette.mode, PaletteMode::Namespace);

    // A screen without the namespace token: no row, Enter does nothing (the palette
    // says why).
    let mut ui = UiState {
        screen: Screen::Overview,
        ..UiState::default()
    };
    press(&mut ui, command_shift("n"));
    assert!(palette_rows(&ui, &index(), &NamespaceTarget::None, None).is_empty());
    let outcome = press_palette(&mut ui, key(KeyName::Enter), &NamespaceTarget::None);
    assert!(outcome.handled && outcome.effects.is_empty() && ui.palette.open);
}

/// The page of what changed around a failure and the rights of an account have no
/// namespace token: the palette offers no namespace there and says so (K3), and a pick
/// that gets through changes nothing.
#[test]
fn a_page_without_its_namespace_token_offers_no_namespace() {
    let payments = NamespaceFilter::one("payments");
    let changes = |around: bool| UiState {
        screen: Screen::Changes,
        changes: kd_ui_dioxus::changes::ChangesUi {
            focus: around.then(kd_ui_dioxus::fixture::changes::api_failure),
            ..Default::default()
        },
        ..UiState::default()
    };
    let access = |tab: AccessTab| UiState {
        screen: Screen::Access,
        access: kd_ui_dioxus::access::AccessUi {
            tab,
            ..Default::default()
        },
        ..UiState::default()
    };
    for (page, mut ui, offered) in [
        ("what changed", changes(false), true),
        ("around a failure", changes(true), false),
        ("who has a right", access(AccessTab::Who), true),
        (
            "the rights of an account",
            access(AccessTab::Account),
            false,
        ),
    ] {
        ui.namespace = payments.clone();
        assert!(press(&mut ui, command_shift("N")).handled, "{page}");
        assert_eq!(ui.palette.mode, PaletteMode::Namespace, "{page}");
        let mut dom = VirtualDom::new(App).with_root_context(AppContext {
            source: Source::fixture(kd_ui_dioxus::fixture::screen_two()),
            catalog: Catalog::english_utc(),
            preferences: None,
            initial: ui.clone(),
            downloads: None,
        });
        let _ = dom.rebuild_to_vec();
        let html = dioxus_ssr::render(&dom);
        let palette = html
            .split("class=\"palette on-slab\"")
            .nth(1)
            .expect("the palette");
        assert_eq!(palette.contains("role=\"option\""), offered, "{page}");
        assert_eq!(
            palette.contains("No namespace filter on this screen"),
            !offered,
            "{page}"
        );
        assert_eq!(
            palette.contains("title=\"payments\""),
            offered,
            "the scope of {page}"
        );

        // The row "All namespaces", as if the palette had listed it.
        let rows = NamespaceTarget::List(vec!["payments".to_string()]);
        let outcome = press_palette(&mut ui, key(KeyName::Enter), &rows);
        assert_eq!(ui.namespace.is_all(), offered, "{page}");
        assert_eq!(!sent(&outcome.effects).is_empty(), offered, "{page}");
    }
}

// ------------------------------------------------------------------ locks

/// Puts the UI state under a lock.
type Lock = dyn Fn(&mut UiState);

#[test]
fn the_window_shortcuts_are_locked_during_a_protected_flow_and_under_a_dialog() {
    let start = Instant::now();
    let locks: Vec<(&str, Box<Lock>, bool)> = vec![
        (
            "exec waiting for its detail",
            Box::new(|ui: &mut UiState| ui.protected.exec_pending = Some(detail_pod())),
            false,
        ),
        (
            "container chooser",
            Box::new(|ui: &mut UiState| {
                open_pending_exec(ui, None);
                ui.protected.chooser = kd_ui_dioxus::protected::chooser_for(&pod_detail());
            }),
            false,
        ),
        (
            "a dialog (confirmation, live mode)",
            Box::new(|_: &mut UiState| {}),
            true,
        ),
        (
            "the diagnostic preview",
            Box::new(|ui: &mut UiState| ui.diagnostic = Some(Default::default())),
            false,
        ),
        (
            "the menu of the sidebar foot",
            Box::new(|ui: &mut UiState| ui.more_menu = true),
            false,
        ),
    ];
    for (name, lock, dialog_open) in locks {
        let mut ui = with_clock(UiState::default(), start);
        open_detail(&mut ui, TableId::Pods, detail_pod(), DetailTab::Overview);
        lock(&mut ui);
        let before_history = ui.history.clone();
        let around = Around {
            dialog_open,
            ..Around::default()
        };
        for input in [
            command("k"),
            KeyInput::char("?"),
            command("o"),
            command_shift("n"),
            command("["),
            KeyInput::char("g"),
            KeyInput::char("p"),
        ] {
            let outcome = press_with(&mut ui, input.clone(), &around);
            assert!(
                !outcome
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::PaletteIndex(_) | Effect::Focus(_))),
                "{name}: {input:?} acted: {:?}",
                outcome.effects
            );
        }
        assert!(!ui.palette.open, "{name}");
        assert!(!ui.shortcuts_open, "{name}");
        assert!(!ui.picker.open, "{name}");
        assert_eq!(ui.screen, Screen::Pods, "{name}");
        assert!(ui.detail.is_some(), "{name}: ⌘[ did not leave the detail");
        assert_eq!(ui.history, before_history, "{name}");
    }
}

// ------------------------------------------------------------------ palette keys

#[test]
fn palette_keys_move_jump_to_the_actions_run_and_show_in_list() {
    let none = NamespaceTarget::None;
    let mut ui = with_clock(UiState::default(), Instant::now());
    press(&mut ui, command("k"));
    ui.palette.query = "db-cred".to_string();
    let shown = palette_rows(&ui, &index(), &none, None);
    let resources: Vec<&PaletteRow> = shown
        .iter()
        .filter(|row| row.group == Group::Resources)
        .collect();
    assert_eq!(resources.len(), 3);
    // The failing ExternalSecret first: its actions follow the objects.
    assert_eq!(
        resources[0].object.as_ref().map(|key| key.kind),
        Some(Kind::ExternalSecret)
    );

    // ↓ highlights the Secret: the actions listed are its own.
    let outcome = press_palette(&mut ui, key(KeyName::ArrowDown), &none);
    assert_eq!(outcome.effects, vec![Effect::RevealPaletteRow(1)]);
    let shown = palette_rows(&ui, &index(), &none, None);
    assert_eq!(cursor(&ui.palette, &shown), 1);
    assert_eq!(ui.palette.resource, Some(secret_key()));
    assert_eq!(shown[1].object, Some(secret_key()));
    let first_action = shown
        .iter()
        .position(|row| row.group == Group::ActionsOn)
        .expect("actions");
    assert!(matches!(
        shown[first_action + 1].action,
        RowAction::ShowValues(_)
    ));

    // ⇥ jumps to the first action, ⇧⇥ back to the object.
    press_palette(&mut ui, key(KeyName::Tab), &none);
    assert_eq!(cursor(&ui.palette, &shown), first_action);
    let shift_tab = KeyInput {
        shift: true,
        ..key(KeyName::Tab)
    };
    press_palette(&mut ui, shift_tab, &none);
    assert_eq!(cursor(&ui.palette, &shown), 1);

    // ⌘↵ on the ExternalSecret ("voir dans la liste"): its list, the row selected once
    // the list holds it (↵ opens its drawer).
    press_palette(&mut ui, key(KeyName::ArrowUp), &none);
    let cmd_enter = KeyInput {
        command: true,
        ..key(KeyName::Enter)
    };
    let outcome = press_palette(&mut ui, cmd_enter.clone(), &none);
    assert!(!ui.palette.open);
    assert_eq!(ui.screen, Screen::ExternalSecrets);
    assert!(outcome.effects.contains(&Effect::PaletteIndex(false)));
    let external_secret = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db-credentials");
    assert_eq!(
        ui.show_pending.as_ref().map(|pending| &pending.key),
        Some(&external_secret)
    );
    let mut view = kd_ui_dioxus::fixture::screen_two_external_secrets();
    // Not in the list yet (filtered out): the filter and the namespace are cleared once.
    let effects = resolve_show_pending(&mut ui, &view, true, false);
    assert!(sent(&effects).contains(&Command::SetFilter {
        table: TableId::ExternalSecrets,
        text: String::new(),
        words: Default::default(),
    }));
    assert!(
        resolve_show_pending(&mut ui, &view, true, false).is_empty(),
        "once"
    );
    // The row arrives: it is selected and its chain asked for, as a click does.
    view.rows.push_back_mut(ExternalSecretRow {
        key: external_secret.clone(),
        store: StoreRefRow {
            kind: "SecretStore".to_string(),
            name: "vault-backend".to_string(),
        },
        state: EsoSyncState::Failing,
        severity: Severity::Failing,
        last_success_at: None,
        failing_since: None,
        labels: Default::default(),
        deleted: false,
    });
    let effects = resolve_show_pending(&mut ui, &view, false, false);
    assert!(ui.show_pending.is_none());
    let commands = sent(&effects);
    assert!(commands.contains(&Command::Select {
        table: TableId::ExternalSecrets,
        key: Some(external_secret.clone()),
    }));
    assert!(commands.contains(&Command::RequestChain {
        start: external_secret.clone()
    }));
    assert_eq!(
        ui.external_secrets.displayed_selection(None),
        Some(external_secret)
    );
    assert!(ui.detail.is_none(), "the row is selected: no drawer opens");

    // A Secret has no list from the palette: ⌘↵ does nothing.
    let mut ui = UiState::default();
    press(&mut ui, command("k"));
    ui.palette.query = "db-credentials-ro".to_string();
    let outcome = press_palette(&mut ui, cmd_enter, &none);
    assert!(outcome.effects.is_empty() && ui.palette.open);
    assert_eq!(ui.screen, Screen::Pods);
}

/// A Pods list that `text` leaves without a row.
fn hidden_by(text: &str) -> TableSnapshot<PodRow> {
    TableSnapshot {
        rows: Default::default(),
        unfiltered_count: 62,
        filter: text.to_string(),
        ..screen_two_pods()
    }
}

/// What the window sends once `view` is the Pods list under the page of an object.
fn settle(ui: &mut UiState, view: TableSnapshot<PodRow>) -> Vec<Effect> {
    let fixture = Fixture {
        pods: Arc::new(view),
        ..kd_ui_dioxus::fixture::screen_two()
    };
    resolve_in_frame(ui, &Source::fixture(fixture).frame())
}

/// The namespace that `effects` picks for the Pods list, and whether the preferences keep one.
fn namespace_in(effects: &[Effect]) -> (Option<NamespaceFilter>, bool) {
    let picked = sent(effects).into_iter().find_map(|command| match command {
        Command::SetNamespace {
            table: TableId::Pods,
            namespace,
        } => Some(namespace),
        _ => None,
    });
    let saved = |effect: &Effect| matches!(effect, Effect::SaveNamespaces(_));
    (picked, effects.iter().any(saved))
}

/// The list under the page of an object that a link opened has its row: what the user had typed
/// goes once when it hides it, and only that.
#[test]
fn an_object_opened_by_a_link_is_in_the_list_under_it() {
    let pod = screen_two_pods().rows[0].key.clone();
    let namespace = pod.namespace.clone();
    let open = |picked: Option<String>| {
        let mut ui = with_clock(UiState::default(), Instant::now());
        ui.namespace = NamespaceFilter::from_names(picked);
        open_object(
            &mut ui,
            Some(Screen::Pods),
            pod.clone(),
            DetailTab::Overview,
        );
        ui
    };
    let empty = Command::SetFilter {
        table: TableId::Pods,
        text: String::new(),
        words: Default::default(),
    };

    // In the namespace picked: only the text goes.
    let mut ui = open(namespace.clone());
    let effects = settle(&mut ui, hidden_by("between"));
    assert!(sent(&effects).contains(&empty), "{effects:?}");
    assert_eq!(namespace_in(&effects), (None, false));
    assert_eq!(ui.namespace, NamespaceFilter::from_names(namespace));
    assert_eq!(settle(&mut ui, hidden_by("between")), [], "once");
    let effects = settle(&mut ui, screen_two_pods());
    assert!(sent(&effects).contains(&Command::Select {
        table: TableId::Pods,
        key: Some(pod.clone()),
    }));
    assert!(ui.show_pending.is_none());
    assert_eq!(ui.detail.as_ref().map(|detail| &detail.key), Some(&pod));

    // Another namespace hides it.
    let mut ui = open(Some("elsewhere".to_string()));
    let hidden = TableSnapshot {
        namespace: ui.namespace.clone(),
        ..hidden_by("")
    };
    let effects = settle(&mut ui, hidden);
    assert_eq!(namespace_in(&effects), (Some(NamespaceFilter::all()), true));
    assert!(ui.namespace.is_all());

    // A list that is not read yet hides nothing.
    let mut ui = open(Some("elsewhere".to_string()));
    let unread = TableSnapshot {
        unfiltered_count: 0,
        namespace: ui.namespace.clone(),
        ..hidden_by("between")
    };
    assert_eq!(settle(&mut ui, unread), []);
    assert!(!ui.namespace.is_all() && ui.show_pending.is_some());
}

/// A Secret opens over the list shown, whose filters do not speak of it: they stay when ⌘[ comes
/// back to it.
#[test]
fn the_way_back_to_a_secret_leaves_the_list_under_it_alone() {
    let mut ui = with_clock(UiState::default(), Instant::now());
    open_object(&mut ui, None, secret_key(), DetailTab::Overview);
    let pod = screen_two_pods().rows[0].key.clone();
    open_object(&mut ui, Some(Screen::Pods), pod, DetailTab::Overview);
    press(&mut ui, command("["));
    assert_eq!(
        ui.detail.as_ref().map(|detail| &detail.key),
        Some(&secret_key())
    );
    assert_eq!(settle(&mut ui, hidden_by("between")), []);
}

/// No namespace hides an object that is in none.
#[test]
fn a_node_opened_by_a_link_keeps_the_namespace_picked() {
    let nodes = ResourceId::of("", "nodes");
    let mut fixture = kd_ui_dioxus::fixture::screen_two();
    fixture.kinds = Arc::new(kd_ui_dioxus::fixture::upgrade::kinds());
    let mut view = KindView::closed();
    view.kind = Some(nodes);
    view.table.filter = "worker".to_string();
    view.table.unfiltered_count = 3;
    fixture.kind_view = Arc::new(view);

    let mut ui = with_clock(UiState::default(), Instant::now());
    ui.namespace = NamespaceFilter::from_names(["web".to_string()]);
    let node = ObjectKey::cluster(Kind::Resource(nodes), "control-plane");
    let list = Some(Screen::Kind(nodes));
    open_object(&mut ui, list, node, DetailTab::Overview);
    let effects = resolve_in_frame(&mut ui, &Source::fixture(fixture).frame());
    let cleared =
        |command: &Command| matches!(command, Command::SetFilter { text, .. } if text.is_empty());
    assert!(sent(&effects).iter().any(cleared), "{effects:?}");
    assert_eq!(ui.namespace.single(), Some("web"));
}

/// A kind listed in the namespaces picked alone does not count what the others hold: the one of
/// the object comes beside them. Every namespace may be refused.
#[test]
fn a_list_read_in_the_namespaces_picked_takes_the_one_of_the_object() {
    let deployments = ResourceId::of("apps", "deployments");
    let web = NamespaceFilter::one("web");
    let mut fixture = kd_ui_dioxus::fixture::screen_two();
    let deployment = kd_ui_dioxus::fixture::upgrade::kinds();
    assert!(deployment.get(deployments).is_some());
    fixture.kinds = Arc::new(deployment);
    let mut view = KindView::closed();
    view.kind = Some(deployments);
    view.scope = web.clone();
    view.table.namespace = web.clone();
    fixture.kind_view = Arc::new(view);

    let mut ui = with_clock(UiState::default(), Instant::now());
    ui.namespace = web;
    let own = ObjectKey::namespaced(Kind::Resource(deployments), "payments", "api");
    let list = Some(Screen::Kind(deployments));
    open_object(&mut ui, list, own, DetailTab::Overview);
    let frame = Source::fixture(fixture).frame();
    let effects = resolve_in_frame(&mut ui, &frame);
    let both = NamespaceFilter::from_names(["payments".to_string(), "web".to_string()]);
    assert_eq!(namespace_in(&effects), (Some(both.clone()), true));
    assert_eq!(ui.namespace, both);
    assert_eq!(resolve_in_frame(&mut ui, &frame), [], "once");
}

#[test]
fn enter_runs_go_to_switch_context_and_the_sheet() {
    let none = NamespaceTarget::None;
    let mut ui = UiState::default();
    press(&mut ui, command("k"));
    // An empty query: Overview first.
    press_palette(&mut ui, key(KeyName::Enter), &none);
    assert_eq!(ui.screen, Screen::Overview);
    assert!(!ui.palette.open);
    press(&mut ui, command("k"));
    ui.palette.query = "context".to_string();
    let around = Around {
        rows: palette_rows(&ui, &index(), &none, None),
        current_context: Some("staging-eu"),
        ..Around::default()
    };
    press_with(&mut ui, key(KeyName::Enter), &around);
    assert!(ui.picker.open && !ui.palette.open);
    assert_eq!(ui.picker.highlighted.as_deref(), Some("staging-eu"));
    let mut ui = UiState::default();
    press(&mut ui, command("k"));
    ui.palette.query = "shortcuts".to_string();
    press_palette(&mut ui, key(KeyName::Enter), &none);
    assert!(ui.shortcuts_open && !ui.palette.open);
}

/// The sheet opened from the palette (its row or "Tous les raccourcis") gives the focus
/// back, when it closes, where the palette was opened: the filter of the list, the
/// search of the logs.
#[test]
fn the_sheet_from_the_palette_gives_the_focus_back_where_the_palette_was_opened() {
    let none = NamespaceTarget::None;
    // The row "Raccourcis clavier", from the filter of the list.
    let mut ui = UiState::default();
    ui.pods.filter_focused = true;
    press(&mut ui, command("k"));
    ui.pods.filter_focused = false; // the field lost the DOM focus to the palette
    ui.palette.query = "shortcuts".to_string();
    let outcome = press_palette(&mut ui, key(KeyName::Enter), &none);
    assert!(ui.shortcuts_open && !ui.palette.open);
    assert_eq!(
        outcome.effects.last(),
        Some(&Effect::Focus(FocusTarget::Sheet))
    );
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert!(!ui.shortcuts_open);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Filter)]);
    assert!(ui.pods.filter_focused);

    // "Tous les raccourcis", from the search of the logs.
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    if let Some(detail) = ui.detail.as_mut() {
        detail.logs.search.focused = true;
    }
    press(&mut ui, command("k"));
    if let Some(detail) = ui.detail.as_mut() {
        detail.logs.search.focused = false;
    }
    let effects = kd_ui_dioxus::palette::open_sheet_from_palette(&mut ui);
    assert!(ui.shortcuts_open && !ui.palette.open);
    assert!(effects.contains(&Effect::PaletteIndex(false)));
    assert_eq!(effects.last(), Some(&Effect::Focus(FocusTarget::Sheet)));
    let outcome = press(&mut ui, KeyInput::char("?"));
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::LogSearch)]);
    assert!(
        ui.detail
            .as_ref()
            .is_some_and(|detail| detail.logs.search.focused)
    );
}

/// The field always has the focus, and a web view may cut its placeholder there without an
/// ellipsis.
#[test]
fn the_placeholder_is_narrower_than_the_field_in_every_language() {
    // The palette less its paddings, its icon, the two spaces beside the field and two chips.
    let field = f64::from(size::PALETTE_WIDTH) - 30.0 - 17.0 - 20.0 - 200.0;
    for locale in Locale::ALL {
        let catalog = Catalog::french_utc().with_locale(locale);
        for key in [
            keys::PALETTE_PLACEHOLDER,
            keys::PALETTE_NAMESPACE_PLACEHOLDER,
        ] {
            let text = catalog.text(key);
            let width = ui_text_width(&text, 18.0, Weight::Medium);
            assert!(width < field, "{text}: {width} px in {field}");
        }
    }
}

/// The three choices of the mode (O7), in the palette only for "automatic": the one in
/// force says so, and Enter keeps a choice and saves it.
#[test]
fn the_palette_has_the_three_choices_of_the_light() {
    // The labels of the choices, in order, each with whether it says it is in force.
    let choices = |chosen: Option<Light>| -> Vec<(String, bool)> {
        let mut initial = UiState::default();
        initial.light.chosen = chosen;
        kd_ui_dioxus::palette::open_palette(&mut initial, PaletteMode::Search);
        kd_ui_dioxus::palette::set_query(&mut initial, "mode".to_string());
        let context = AppContext {
            source: Source::fixture(kd_ui_dioxus::fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial,
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        dump_page("palette-light", &html, &Catalog::french_utc());
        let text = |row: &str| -> String {
            row.split('<')
                .map(|part| part.split_once('>').map_or("", |(_, text)| text))
                .collect()
        };
        html.split("role=\"option\"")
            .skip(1)
            .map(|row| text(&format!("<{row}")))
            .filter_map(|row| {
                let word = row.split("Mode ").nth(1)?;
                let end = word
                    .find(|letter: char| !letter.is_alphabetic() || letter.is_uppercase())
                    .unwrap_or(word.len());
                Some((word[..end].to_string(), word.contains("Actuel")))
            })
            .collect()
    };
    for (chosen, in_force) in [(None, 0), (Some(Light::Day), 1), (Some(Light::Night), 2)] {
        let words = ["automatique", "clair", "sombre"];
        let expected: Vec<(String, bool)> = words
            .iter()
            .enumerate()
            .map(|(index, word)| (word.to_string(), index == in_force))
            .collect();
        assert_eq!(choices(chosen), expected, "{chosen:?}");
    }

    for chosen in [Some(Light::Night), Some(Light::Day), None] {
        let mut ui = UiState::default();
        press(&mut ui, command("k"));
        let row = PaletteRow {
            group: Group::Actions,
            action: RowAction::Light(chosen),
            object: None,
            found: None,
            list: None,
            disabled: None,
        };
        let effects = kd_ui_dioxus::palette::run_row(&mut ui, &row, None);
        assert!(!ui.palette.open);
        assert_eq!(ui.light.chosen, chosen);
        if let Some(light) = chosen {
            assert_eq!(ui.light.shown(), light);
        }
        assert!(effects.contains(&Effect::SaveLight(chosen)), "{effects:?}");
    }
}

// ------------------------------------------------------------------ safety

/// The Shell of the palette runs what `s` runs, in the same place: the same detail,
/// the same pending exec, then the same container chooser and the same request, which
/// the host answers with its confirmation popup. Disabled with the
/// reason of the Shell button, it does nothing.
#[test]
fn the_shell_of_the_palette_is_the_exec_of_s() {
    let none = NamespaceTarget::None;
    // `s` in the detail of the Pod.
    let mut by_key = detail_ui(detail_pod(), DetailTab::Overview);
    let s = press(&mut by_key, KeyInput::char("s"));
    // The palette over the same detail, Enter on its Shell.
    let mut by_palette = detail_ui(detail_pod(), DetailTab::Overview);
    press(&mut by_palette, command("k"));
    by_palette.palette.query = "api-7d9f".to_string();
    let shown = palette_rows(&by_palette, &index(), &none, None);
    let shell = shown
        .iter()
        .position(|row| matches!(row.action, RowAction::Shell(_)))
        .expect("a Shell row");
    highlight(&mut by_palette, &shown, shell);
    let outcome = press_palette(&mut by_palette, key(KeyName::Enter), &none);
    assert!(!by_palette.palette.open);
    assert_eq!(sent(&outcome.effects), sent(&s.effects));
    assert_eq!(by_palette.protected, by_key.protected);
    assert_eq!(by_palette.protected.exec_pending, Some(detail_pod()));
    assert!(
        !sent(&outcome.effects)
            .iter()
            .any(|command| matches!(command, Command::RequestProtectedAction { .. })),
        "nothing runs before the chooser and the confirmation"
    );
    for ui in [&mut by_key, &mut by_palette] {
        open_pending_exec(ui, Some(&pod_detail()));
    }
    assert_eq!(by_palette.protected.chooser, by_key.protected.chooser);
    let chooser = by_palette
        .protected
        .chooser
        .clone()
        .expect("the chooser opens");
    assert_eq!(
        exec_request(&chooser, Locale::Fr),
        by_key
            .protected
            .chooser
            .as_ref()
            .and_then(|chooser| exec_request(chooser, Locale::Fr))
    );

    // Not available (an identity not confirmed): the row says why and Enter does
    // nothing.
    let reason = (Code::ProtectedIdentityUnconfirmed, Params::new());
    let mut ui = UiState::default();
    press(&mut ui, command("k"));
    ui.palette.query = "api-7d9f".to_string();
    let around = Around {
        rows: palette_rows(&ui, &index(), &none, Some(reason.clone())),
        ..Around::default()
    };
    let shell = around
        .rows
        .iter()
        .position(|row| matches!(row.action, RowAction::Shell(_)))
        .expect("a Shell row");
    assert_eq!(around.rows[shell].disabled, Some(reason));
    highlight(&mut ui, &around.rows, shell);
    let outcome = press_with(&mut ui, key(KeyName::Enter), &around);
    assert!(outcome.handled && outcome.effects.is_empty());
    assert!(ui.palette.open && ui.protected.exec_pending.is_none() && ui.detail.is_none());
}

/// "Afficher les valeurs" opens the detail of the Secret on its Overview, then asks its
/// values once (after the detail: the host reads only the Secret open in the detail).
/// It is never disabled: reading is not a protected action.
#[test]
fn show_values_of_the_palette_opens_the_secret_then_asks_its_values() {
    let none = NamespaceTarget::None;
    let mut ui = UiState::default();
    press(&mut ui, command("k"));
    ui.palette.query = "db-credentials".to_string();
    // The Secret is the second object: highlight it to list its actions.
    press_palette(&mut ui, key(KeyName::ArrowDown), &none);
    let shown = palette_rows(&ui, &index(), &none, None);
    let values = shown
        .iter()
        .position(|row| row.action == RowAction::ShowValues(secret_key()))
        .expect("a values row");
    assert_eq!(shown[values].disabled, None);

    // Offline or an identity not confirmed: the delete is disabled, the values row is
    // not (the detail says why a read cannot run).
    let offline = Params::from([(
        kd_api::codes::param::CONTEXT.to_string(),
        "kind-s1".to_string(),
    )]);
    for reason in [
        (Code::ProtectedOffline, offline),
        (Code::ProtectedIdentityUnconfirmed, Params::new()),
    ] {
        let rows = palette_rows_blocked(&ui, &index(), &none, None, Some(reason.clone()));
        assert_eq!(rows[values].action, RowAction::ShowValues(secret_key()));
        assert_eq!(rows[values].disabled, None);
        let delete = rows
            .iter()
            .find(|row| row.action == RowAction::Delete(secret_key()))
            .expect("Supprimer…");
        assert_eq!(delete.disabled, Some(reason));
    }

    highlight(&mut ui, &shown, values);
    let outcome = press_palette(&mut ui, key(KeyName::Enter), &none);
    assert!(!ui.palette.open);
    let detail = ui.detail.as_ref().expect("the Secret detail");
    assert_eq!(detail.key, secret_key());
    assert_eq!(detail.tab, DetailTab::Overview);
    assert_eq!(
        sent(&outcome.effects),
        vec![
            Command::OpenDetail { key: secret_key() },
            Command::ShowSecretValues {
                secret: secret_key()
            },
        ],
        "the detail first, then one read"
    );

    // Drawn before the answer: the keys and the button, no value anywhere.
    let context = AppContext {
        source: Source::fixture(secret_fixture()),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(
        html.contains("<span class=\"chip-mono\">password</span>"),
        "the keys"
    );
    assert!(html.contains(">Afficher les valeurs</button>"));
    assert!(!html.contains(FAKE_VALUE));
    assert!(!html.contains("kd-secret-value-"));
}

/// The number of "Problèmes" counts its open problems, some of which only need attention, and
/// the one of the port-forwards those that run: the palette and the rail say so, not the words
/// of their colour.
#[test]
fn a_count_that_is_not_of_failing_objects_has_its_own_words() {
    use kd_api::port_forward::{ForwardKind, ForwardState, PortForward};
    use kd_ui_dioxus::fixture;
    let mut fixture = fixture::issues_view();
    let issues = fixture.data.issues.as_mut().expect("the issues");
    issues.counts.critical = 26;
    issues.counts.needs_attention = 1;
    let (summary, _) = fixture::overview::fixture(fixture.now, kd_api::OverviewRange::Day);
    let failing = Catalog::french_utc().count(u64::from(summary.pods.counts.failing()));
    fixture.data.overview_summary = Some(Box::new(summary));
    let forward = |id: u64, state: ForwardState| PortForward {
        id,
        object: detail_pod(),
        kind: ForwardKind::Pod,
        local_port: 8080,
        remote_port: 8080,
        state,
    };
    fixture.status.forwards = vec![
        forward(1, ForwardState::Active),
        forward(
            2,
            ForwardState::Reconnecting {
                since: fixture.now,
                code: Code::PortForwardPodGone,
                params: Params::new(),
                stderr: Vec::new(),
            },
        ),
    ];
    let mut ui = UiState {
        fold: kd_ui_dioxus::frame::SidebarFold::Folded,
        ..UiState::default()
    };
    let _ = kd_ui_dioxus::palette::open_palette(&mut ui, PaletteMode::Search);
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom).replace('\u{a0}', " ");
    let row = |name: &str| {
        html.split("role=\"option\"")
            .skip(1)
            .find(|row| row.contains(&format!(">{name}<")))
            .unwrap_or_else(|| panic!("no row {name}: {html}"))
    };
    assert!(row("Problèmes").contains(">27 ouverts<"), "{html}");
    assert!(html.contains("<span class=\"nl\">Problèmes : 27 ouverts</span>"));
    assert!(!html.contains("27 en échec"), "{html}");
    let lost = "1 redirection se reconnecte";
    assert!(row("Redirections de port").contains(&format!(">{lost}<")));
    assert!(html.contains(&format!(
        "<span class=\"nl\">Redirections de port : {lost}</span>"
    )));
    // The Pods are what fails.
    let failing = failing.replace('\u{a0}', " ");
    assert!(
        row("Pods").contains(&format!(">{failing} en échec<")),
        "{html}"
    );
}

// ------------------------------------------------------------------ re-render

/// The rows of the palette in `html` (role "option"), each with whether it is the
/// highlighted one, keeping those that show the ↵ keycap.
fn enter_caps(html: &str) -> Vec<bool> {
    html.split("role=\"option\"")
        .skip(1)
        .filter(|row| {
            let row = row.split("class=\"palette-ft\"").next().unwrap_or(row);
            row.contains("class=\"kbd\">↵<")
        })
        .map(|row| row.contains("aria-selected=\"true\""))
        .collect()
}

/// The highlighted row of the palette in `html`.
fn selected_row(html: &str) -> Option<String> {
    html.split("role=\"option\"")
        .skip(1)
        .find(|row| row.contains("aria-selected=\"true\""))
        .map(|row| {
            row.split("class=\"palette-ft\"")
                .next()
                .unwrap_or(row)
                .to_string()
        })
}

/// Changes the UI state of the app, then renders the window again in place (a diff, as
/// in the webview).
fn change(dom: &mut VirtualDom, change: impl FnOnce(&mut UiState)) -> String {
    let mut state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
    dom.in_runtime(|| state.with_mut(change));
    dom.mark_dirty(ScopeId::APP);
    let _ = dom.render_immediate_to_vec();
    dioxus_ssr::render(dom)
}

/// A kind of a discovery, served with `can_list`.
fn served_kind(
    plural: &str,
    name: &str,
    category: kd_api::resources::KindCategory,
    can_list: bool,
) -> kd_api::resources::ResourceKind {
    let id = kd_api::resources::ResourceId::of("", plural);
    kd_api::resources::ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: String::new(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced: true,
        can_list,
        can_watch: can_list,
        category,
        dedicated_page: false,
    }
}

/// "Aller à" reaches every kind the user can list, as the sidebar does: "Services" is
/// found by its name and Enter shows its table; an empty query keeps to the suggested
/// screens; a kind the user cannot list is never offered.
#[test]
fn go_to_finds_every_listable_kind_by_its_name() {
    use kd_api::resources::{KindCategory, KindList};
    let mut fixture = kd_ui_dioxus::fixture::screen_two();
    fixture.kinds = std::sync::Arc::new(KindList {
        kinds: vec![
            served_kind("services", "Service", KindCategory::Network, true),
            served_kind("configmaps", "ConfigMap", KindCategory::Config, false),
        ],
        ..KindList::default()
    });
    let mut initial = UiState::default();
    kd_ui_dioxus::palette::open_palette(&mut initial, PaletteMode::Search);
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    let _ = dom.rebuild_to_vec();
    let palette = |html: &str| -> String {
        html.split("class=\"palette on-slab\"")
            .nth(1)
            .unwrap_or_default()
            .to_string()
    };
    let empty = palette(&dioxus_ssr::render(&dom));
    assert!(empty.contains(">Pods<"), "{empty}");
    assert!(!empty.contains(">Services<"), "not suggested: {empty}");

    let html = palette(&change(&mut dom, |ui| {
        kd_ui_dioxus::palette::set_query(ui, "Services".to_string())
    }));
    let row = html
        .split("role=\"option\"")
        .find(|row| row.contains(">Services<"))
        .unwrap_or_else(|| panic!("Services in {html}"));
    assert!(
        row.contains("aria-selected=\"true\""),
        "the only row: {html}"
    );
    let html = palette(&change(&mut dom, |ui| {
        kd_ui_dioxus::palette::set_query(ui, "ConfigMaps".to_string())
    }));
    assert!(!html.contains(">ConfigMaps<"), "{html}");

    // Enter on the row shows the table of Services.
    let services = kd_api::resources::ResourceId::of("", "services");
    let mut ui = UiState::default();
    kd_ui_dioxus::palette::open_palette(&mut ui, PaletteMode::Search);
    kd_ui_dioxus::palette::set_query(&mut ui, "Services".to_string());
    let around = Around {
        rows: vec![PaletteRow {
            group: Group::GoTo,
            action: RowAction::GoTo(Screen::Kind(services)),
            object: None,
            list: None,
            disabled: None,
            found: None,
        }],
        ..Around::default()
    };
    press_with(&mut ui, key(KeyName::Enter), &around);
    assert_eq!(ui.screen, Screen::Kind(services));
    assert!(!ui.palette.open);
}

/// The state of a result is in the words of its page, whatever the index of the host holds.
#[test]
fn a_result_has_the_word_of_its_page() {
    let requests = kd_api::resources::ResourceId::of("cert-manager.io", "certificaterequests");
    let mut fixture = kd_ui_dioxus::fixture::screen_two();
    let state = |name, state| {
        let kind = Kind::Resource(requests);
        entry(kind, "payments", name, state, Severity::Warning)
    };
    fixture.palette = PaletteCell::with_index(PaletteIndex {
        revision: 1,
        entries: vec![
            state("later-1", "Ready=False"),
            state("later-2", "Ready=Unknown"),
            state("later-3", "NotReady"),
        ],
    });
    let mut initial = UiState::default();
    kd_ui_dioxus::palette::open_palette(&mut initial, PaletteMode::Search);
    kd_ui_dioxus::palette::set_query(&mut initial, "later".to_string());
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(!html.contains("Ready="), "{html}");
    assert!(html.contains(">Pas prêt<") && html.contains(">NotReady<"));
}

/// The result list of the palette diffs in place while the query changes, the
/// highlight moves and the mode switches: every item is a keyed element, group
/// headings included.
#[test]
fn the_palette_list_re_renders_in_place_while_the_query_changes() {
    let mut fixture = kd_ui_dioxus::fixture::screen_two();
    fixture.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
    fixture.palette = PaletteCell::with_index(index());
    let mut initial = UiState::default();
    kd_ui_dioxus::palette::open_palette(&mut initial, PaletteMode::Search);
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    let _ = dom.rebuild_to_vec();
    let empty = dioxus_ssr::render(&dom);
    assert!(
        empty.contains(">Aller à<") && empty.contains(">Actions<"),
        "{empty}"
    );
    assert!(!empty.contains(">Ressources<"));
    for query in [
        "d",
        "db",
        "db-cred",
        "db-credentials-ro",
        "zzz",
        "api",
        "web",
        "",
    ] {
        let html = change(&mut dom, |ui| {
            kd_ui_dioxus::palette::set_query(ui, query.to_string())
        });
        assert!(html.contains("class=\"palette on-slab\""), "{query}");
        if query == "db-cred" {
            assert!(html.contains(">Ressources<"));
            assert!(html.contains("Actions sur db-credentials"));
            assert!(
                html.contains("<mark>db-cred</mark>"),
                "the match is highlighted"
            );
            assert!(html.contains("SecretSyncedError"));
        }
        if query == "zzz" {
            assert!(html.contains("Rien ne correspond à"), "{html}");
        }
    }
    let html = change(&mut dom, |ui| {
        kd_ui_dioxus::palette::set_query(ui, "db".to_string());
        ui.palette.highlighted = Some(RowId {
            group: Group::Resources,
            action: RowAction::Open(secret_key()),
        });
        ui.palette.resource = Some(secret_key());
    });
    assert!(html.contains("aria-selected=\"true\""));
    assert!(html.contains("Actions sur db-credentials"));
    assert_eq!(
        enter_caps(&html),
        vec![true],
        "↵ on the highlighted row only"
    );
    // An identity not confirmed (set on the fixture): "Afficher les valeurs" of the
    // Secret stays enabled, with no lock and no "protégée" line (not a protected
    // action).
    let values = html
        .split("role=\"option\"")
        .find(|row| row.contains("Afficher les valeurs"))
        .expect("the values row");
    assert!(!values.contains("aria-disabled=\"true\""), "{values}");
    assert!(!values.contains("class=\"lock\""), "{values}");
    assert!(!values.contains("demande une confirmation"), "{values}");
    // "Supprimer…" comes last of the actions of the object, disabled with the same
    // reason; the query takes it out of the list and brings it back (keyed rows).
    let delete = html
        .split("role=\"option\"")
        .find(|row| row.contains("Supprimer…"))
        .expect("the delete row");
    assert!(delete.contains("aria-disabled=\"true\""), "{delete}");
    assert!(
        delete.contains("Désactivé tant que l&#39;identité n&#39;est pas confirmée"),
        "{delete}"
    );
    assert!(
        html.rfind("Supprimer…") > html.rfind("Afficher les valeurs"),
        "delete is the last action"
    );
    let html = change(&mut dom, |ui| {
        kd_ui_dioxus::palette::set_query(ui, "zzz".to_string())
    });
    assert!(!html.contains("Supprimer…"), "no object, no delete row");
    let html = change(&mut dom, |ui| {
        kd_ui_dioxus::palette::set_query(ui, "db".to_string());
        ui.palette.resource = Some(secret_key());
    });
    assert!(html.contains("Supprimer…"), "back with its object");
    // An action highlighted ("Pourquoi ça échoue ?" of the ExternalSecret): ↵ moves to
    // it, after its own key; "Ouvrir" has none.
    let external_secret = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db-credentials");
    let html = change(&mut dom, |ui| {
        kd_ui_dioxus::palette::set_query(ui, "db-cred".to_string());
        ui.palette.highlighted = Some(RowId {
            group: Group::ActionsOn,
            action: RowAction::Why(external_secret.clone()),
        });
    });
    assert_eq!(enter_caps(&html), vec![true], "{html}");
    let selected = selected_row(&html).expect("a highlighted row");
    assert!(selected.contains("Pourquoi ça échoue"), "{selected}");
    assert!(
        selected.contains(">w<") && selected.contains(">↵<"),
        "{selected}"
    );
    // A "Aller à" row highlighted: its G keys, then ↵.
    let html = change(&mut dom, |ui| {
        kd_ui_dioxus::palette::set_query(ui, String::new());
    });
    let selected = selected_row(&html).expect("a highlighted row");
    assert!(
        selected.contains(">G<") && selected.contains(">↵<"),
        "{selected}"
    );
    assert_eq!(enter_caps(&html), vec![true]);
    let html = change(&mut dom, |ui| {
        ui.palette.mode = PaletteMode::Namespace;
        ui.palette.query.clear();
    });
    assert!(html.contains("Namespace de Pods"), "{html}");
    let html = change(&mut dom, |ui| {
        let _ = kd_ui_dioxus::palette::close_palette(ui);
    });
    assert!(!html.contains("class=\"palette on-slab\""));
}
