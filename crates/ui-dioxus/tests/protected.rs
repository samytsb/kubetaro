//! The protected actions on screen, rendered
//! headless with dioxus-ssr on fixtures, and their keys on the reducer:
//! - the confirmation popup: the recap, then "Annuler" and the action button of each
//!   action; nothing to type. "Annuler" has the focus when it opens: Enter activates
//!   only the focused button (Enter right after ⌘⌫ cancels), Escape cancels, Tab and
//!   Shift+Tab stay between its two buttons; the action button ignores every press for
//!   500 ms after the popup opened (and takes no pointer event), and after it was sent
//!   once;
//! - exec: `s` opens the detail of the Pod, then the container chooser on the default
//!   container, Escape cancels; the toast and the banner of the answers;
//! - an identity not confirmed: every protected action visible but disabled with its
//!   reason;
//! - the click guard: for 500 ms after a detail opened, "Afficher les valeurs", "Shell"
//!   and "Terminal" ignore clicks and take no pointer event (the second click of the
//!   double click that opened the detail lands on them); the keyboard is unchanged;
//! - delete: the popup names the object, its UID and what deleting it does, and its
//!   "Supprimer" in the danger style; an unknown uid is a toast that says what to do and
//!   disables nothing; ⌘⌫ only asks for the selected row; once sent, Escape and
//!   "Annuler" do nothing and the language stays locked.

use std::time::{Duration, Instant};

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::detail::DetailTab;
use kd_api::protected::{ExecShellChoice, ProtectedAction};
use kd_api::view::TableId;
use kd_api::{Code, Command, Event, Params};
use kd_catalog::{Catalog, Locale, keys};
use kd_ui_dioxus::fixture::{
    DETAIL_APP_CONTAINER, NOW, detail_fixture, detail_pod, detail_ui, pod_chain_ui, pod_detail,
    s1_pod_chain, screen_two_pods, screen_two_with_chain,
};
use kd_ui_dioxus::keys::{
    Effect, KeyContext, KeyInput, KeyName, KeyOutcome, handle_key, open_detail,
};
use kd_ui_dioxus::protected::fixture::{
    CONTEXT, DELETE_UID, IDENTITY, bare_pod, delete_confirmation, exec_confirmation, live_fixture,
    namespace_consequences, namespace_object, owned_pod, owned_pod_consequences, popup_open,
    secret_fixture, secret_key, secret_ui,
};
use kd_ui_dioxus::protected::{
    ConfirmButton, ProtectedData, ProtectedKey, ProtectedModal, action_guarded, cancel_commands,
    chooser_for, exec_click, exec_request, modal_key, open_pending_exec, press_action,
    reconcile_popup, write_in_flight,
};
use kd_ui_dioxus::secret_values::show_click;
use kd_ui_dioxus::source::{Fixture, Source, YamlAnswer};
use kd_ui_dioxus::state::{CLICK_GUARD, Clock, Region, UiState};
use kd_ui_dioxus::ui::{App, AppContext};

fn catalog() -> Catalog {
    Catalog::french_utc()
}

fn render(fixture: Fixture, ui: UiState) -> String {
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: catalog(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

/// `text` as the renderer escapes it in a text node.
fn esc(text: &str) -> String {
    text.replace('&', "&#38;")
        .replace('<', "&#60;")
        .replace('>', "&#62;")
        .replace('\'', "&#39;")
        .replace('"', "&#34;")
}

/// The `<button …>` tag around the first button whose text contains `label`.
fn button_tag<'a>(html: &'a str, label: &str) -> &'a str {
    let at = html
        .find(&format!(">{label}"))
        .or_else(|| html.find(label))
        .unwrap_or_else(|| panic!("no {label:?} in the page"));
    let start = html[..at].rfind("<button").expect("a button");
    &html[start..at]
}

// ------------------------------------------------------------------ the popup

#[test]
fn the_popup_recalls_the_context_the_object_the_action_and_the_identity() {
    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected.confirmation = Some(Box::new(exec_confirmation(1)));
    let html = render(
        fixture,
        popup_open(detail_ui(detail_pod(), DetailTab::Overview), 1),
    );
    let catalog = catalog();
    assert!(html.contains("role=\"alertdialog\""));
    assert!(
        html.contains("inert=\"true\""),
        "the window under the popup is inert"
    );
    let title = catalog.text_with(keys::CONFIRM_TITLE, &[("context", CONTEXT)]);
    assert!(html.contains(&esc(&title)), "title");
    assert!(html.contains(&format!("<code>{CONTEXT}</code>")), "context");
    assert!(html.contains("<code>payments</code>"), "namespace");
    assert!(
        html.contains("Pod <code>payments/api-7d9f8c6b5-x2k8q</code>"),
        "object"
    );
    let action = "Ouvrir un shell sh dans le conteneur app";
    assert_eq!(
        html.matches(action).count(),
        2,
        "under the title and in its line"
    );
    assert!(
        html.contains(&format!("<code>{IDENTITY}</code>")),
        "identity"
    );
    for label in [
        keys::CONFIRM_CONTEXT,
        keys::CONFIRM_NAMESPACE,
        keys::CONFIRM_OBJECT,
        keys::CONFIRM_ACTION,
        keys::CONFIRM_IDENTITY,
    ] {
        assert!(html.contains(&format!("<dt>{}</dt>", esc(&catalog.text(label)))));
    }
    // Nothing to type: two buttons, "Annuler" first, then "Ouvrir le shell".
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    assert!(!popup.contains("<input"), "no field");
    let cancel = popup.find(">Annuler</button>").expect("Annuler");
    let open = popup
        .find(">Ouvrir le shell</button>")
        .expect("Ouvrir le shell");
    assert!(cancel < open);
    let tag = button_tag(popup, ">Ouvrir le shell</button>");
    assert!(tag.contains("class=\"btn primary\""), "{tag}");
    assert!(!tag.contains("disabled"), "{tag}");
}

#[test]
fn each_action_has_its_button_and_a_delete_the_danger_style() {
    let cases = [
        (exec_confirmation(2), "Ouvrir le shell", "btn primary"),
        (
            delete_confirmation(4, bare_pod(), "Pod", Vec::new()),
            "Supprimer",
            "btn danger",
        ),
    ];
    for (request, label, class) in cases {
        let id = request.request;
        let mut fixture = live_fixture(pod_detail());
        fixture.data.protected.confirmation = Some(Box::new(request));
        let html = render(fixture, popup_open(UiState::default(), id));
        let tag = button_tag(&html, &format!(">{label}</button>"));
        assert!(
            tag.contains(&format!("class=\"{class}\"")),
            "{label}: {tag}"
        );
        assert!(!tag.contains("disabled"), "{label}: {tag}");
    }
    let catalog = catalog();
    assert_eq!(catalog.text(keys::CONFIRM_EXEC_SUBMIT), "Ouvrir le shell");
    assert_eq!(catalog.text(keys::CONFIRM_DELETE_SUBMIT), "Supprimer");
}

#[test]
fn the_action_button_takes_no_pointer_event_while_its_guard_runs() {
    let t0 = Instant::now();
    let fixture = || {
        let mut fixture = live_fixture(pod_detail());
        fixture.data.protected.confirmation = Some(Box::new(exec_confirmation(5)));
        fixture
    };
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    // The popup just arrived, not stamped yet: guarded.
    let html = render(fixture(), ui.clone());
    let tag = button_tag(&html, ">Ouvrir le shell</button>");
    assert!(tag.contains("class=\"btn primary guarded\""), "{tag}");
    // Stamped at t0: guarded until 500 ms, then not.
    ui.clock = Clock::Fixed(t0);
    reconcile_popup(&mut ui.protected, &fixture().data.protected, t0);
    for millis in [0, 120, 499] {
        ui.clock = after(t0, millis);
        let html = render(fixture(), ui.clone());
        let tag = button_tag(&html, ">Ouvrir le shell</button>");
        assert!(tag.contains("guarded"), "{millis} ms: {tag}");
        assert!(!tag.contains("disabled"), "{millis} ms: {tag}");
    }
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    let html = render(fixture(), ui.clone());
    let tag = button_tag(&html, ">Ouvrir le shell</button>");
    assert!(tag.contains("class=\"btn primary\""), "{tag}");
    // Once sent: disabled.
    ui.protected.popup.sent = true;
    let html = render(fixture(), ui);
    assert!(button_tag(&html, ">Ouvrir le shell</button>").contains("disabled"));
}

/// The network goes away under an open popup: it stays, and its action is off with the reason
/// of the button that opened it, until the network is back. "Annuler" always works. kubectl
/// says for itself that it does not reach the cluster.
#[test]
fn a_popup_open_when_the_network_goes_has_its_action_dimmed() {
    use kd_api::group::GroupAction;
    use kd_ui_dioxus::protected::fixture::{drain_confirmation, restart_confirmation};

    let reason = {
        let params = Params::from([(param::CONTEXT.to_string(), CONTEXT.to_string())]);
        esc(&catalog().message(Code::ProtectedOffline, &params, NOW))
    };
    let off = |tag: &str| {
        let dimmed = tag.contains("aria-disabled=\"true\"");
        assert!(!tag.contains(" disabled"), "it keeps the focus: {tag}");
        assert_eq!(
            tag.contains(&format!("title=\"{reason}\"")),
            dimmed,
            "{tag}"
        );
        assert_eq!(tag.contains("aria-describedby"), dimmed, "{tag}");
        dimmed
    };
    let buttons = |lost: bool, ask: &dyn Fn(&mut ProtectedData)| {
        let mut fixture = live_fixture(pod_detail());
        fixture.status.connection.unreachable = lost;
        ask(&mut fixture.data.protected);
        let ui = detail_ui(detail_pod(), DetailTab::Overview);
        let ui = match &fixture.data.protected.confirmation {
            Some(request) => popup_open(ui, request.request),
            None => kd_ui_dioxus::fixture::group::popup_open(&fixture, ui),
        };
        let html = render(fixture, ui);
        let at = html.find("class=\"dialog-actions\"").expect("the buttons");
        html[at..].to_string()
    };
    let delete = || delete_confirmation(8, bare_pod(), "Pod", Vec::new());
    for (request, submit, needs_app) in [
        (delete(), "Supprimer", true),
        (restart_confirmation(8), "Redémarrer", true),
        (exec_confirmation(8), "Ouvrir le shell", true),
        (drain_confirmation(8), "Drainer dans un terminal", false),
    ] {
        for lost in [false, true] {
            let request = Box::new(request.clone());
            let html = buttons(lost, &|data| data.confirmation = Some(request.clone()));
            let action = button_tag(&html, &format!(">{submit}</button>"));
            assert_eq!(off(action), lost && needs_app, "{submit}, lost: {lost}");
            assert!(!off(button_tag(&html, ">Annuler</button>")), "{submit}");
            if submit == "Ouvrir le shell" {
                assert!(!off(button_tag(&html, "Dans mon terminal")));
            }
        }
    }
    // The popup of a group has its own buttons.
    let keys = kd_ui_dioxus::fixture::group::checked_pods();
    let group = kd_ui_dioxus::fixture::group::confirmation(
        GroupAction::Delete,
        "Pod",
        TableId::Pods,
        &keys,
    );
    let group = std::sync::Arc::new(group);
    for lost in [false, true] {
        let html = buttons(lost, &|data| data.group.confirmation = Some(group.clone()));
        let at = html.rfind("<button").expect("the action");
        assert_eq!(off(html[at..].split('>').next().expect("a tag")), lost);
    }
}

#[test]
fn the_popup_opens_on_annuler_and_its_action_waits_for_the_guard_then_sends_once() {
    let t0 = Instant::now();
    let mut data = ProtectedData::default();
    data.apply(Event::ConfirmationRequired {
        request: Box::new(exec_confirmation(6)),
    });
    let mut ui = UiState {
        clock: Clock::Fixed(t0),
        ..detail_ui(detail_pod(), DetailTab::Overview)
    };
    // Before the popup is stamped, a press does nothing.
    assert!(action_guarded(&ui, &data));
    assert_eq!(press_action(&mut ui, &data), None);
    reconcile_popup(&mut ui.protected, &data, t0);
    assert_eq!(ui.protected.popup.request, Some(6));
    assert_eq!(ui.protected.popup.opened_at, Some(t0));
    assert_eq!(
        ui.protected.popup.focus,
        Some(ConfirmButton::Cancel),
        "Annuler has the focus"
    );
    // A click or Enter on the action button during the first 500 ms: nothing.
    for millis in [0, 120, 499] {
        ui.clock = after(t0, millis);
        assert_eq!(press_action(&mut ui, &data), None, "{millis} ms");
        assert!(!ui.protected.popup.sent, "{millis} ms");
    }
    // From 500 ms on: the shell, once.
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    assert_eq!(
        press_action(&mut ui, &data),
        Some(Command::OpenShell { request: 6 })
    );
    assert!(ui.protected.popup.sent);
    assert_eq!(press_action(&mut ui, &data), None, "no double send");
    ui.clock = after(t0, 5_000);
    assert_eq!(press_action(&mut ui, &data), None, "still once");
    // Enter now activates nothing: the disabled button has the focus no more.
    let modal = ProtectedModal::Confirm(Box::new(exec_confirmation(6)));
    assert_eq!(
        modal_key(
            &modal,
            ui.protected.popup.focus,
            &KeyInput::plain(KeyName::Enter)
        ),
        ProtectedKey::Hold
    );
    // A new request is a new popup: stamped again, "Annuler" focused, nothing sent.
    data.apply(Event::ConfirmationRequired {
        request: Box::new(exec_confirmation(7)),
    });
    let t1 = t0 + Duration::from_secs(10);
    reconcile_popup(&mut ui.protected, &data, t1);
    assert_eq!(ui.protected.popup.opened_at, Some(t1));
    assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Cancel));
    assert!(!ui.protected.popup.sent);
    ui.clock = Clock::Fixed(t1);
    assert_eq!(press_action(&mut ui, &data), None, "its own guard");
    // Closed: the popup state goes.
    data.confirmation = None;
    reconcile_popup(&mut ui.protected, &data, t1);
    assert_eq!(ui.protected.popup.request, None);
}

/// The program that will run, not where it was chosen: `None` when a template of the
/// settings makes it a `kubectl debug`.
#[test]
fn the_exec_popup_names_the_program_and_the_container() {
    let page = |program: Option<&str>| {
        let mut request = exec_confirmation(4);
        let facts = request.exec.as_mut().expect("the facts of a shell");
        facts.program = program.map(str::to_string);
        let mut fixture = live_fixture(pod_detail());
        fixture.data.protected.confirmation = Some(Box::new(request));
        render(fixture, detail_ui(detail_pod(), DetailTab::Overview))
    };
    for (program, action) in [
        (Some("sh"), "Ouvrir un shell sh dans le conteneur app"),
        (Some("bash"), "Ouvrir un shell bash dans le conteneur app"),
        (None, "Ouvrir un shell kubectl debug dans le conteneur app"),
    ] {
        let html = page(program);
        assert!(html.contains(action), "{action}");
        assert!(!html.contains("des réglages"));
        assert!(html.contains("Pod <code>payments/api-7d9f8c6b5-x2k8q</code>"));
    }
}

// ------------------------------------------------------------------ exec

#[test]
fn the_chooser_starts_on_the_default_container() {
    let mut fixture = live_fixture(pod_detail());
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.protected.chooser = chooser_for(&pod_detail());
    fixture.data.detail = Some(Box::new(pod_detail()));
    let html = render(fixture, ui);
    assert!(html.contains("class=\"dialog exec-chooser on-slab\""));
    assert!(html.contains("role=\"listbox\""));
    for name in ["migrate", "envoy", "app"] {
        assert!(html.contains(&format!("<span class=\"mono\">{name}</span>")));
    }
    let selected = html
        .find("class=\"option sel\"")
        .map(|at| &html[at..at + 200])
        .unwrap_or_default();
    assert!(selected.contains(">app</span>"), "{selected}");
}

fn press(ui: &mut UiState, input: KeyInput, exec_block: Option<(Code, Params)>) -> KeyOutcome {
    press_in(ui, input, exec_block, false)
}

/// [`press`], `dialog_open`: a dialog of live mode or of a protected action is open.
fn press_in(
    ui: &mut UiState,
    input: KeyInput,
    exec_block: Option<(Code, Params)>,
    dialog_open: bool,
) -> KeyOutcome {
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
            edit_block: exec_block.clone(),
            exec_block,
            dialog_open,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
            namespace_token: false,
            kinds: &kd_api::resources::KindList::default(),
        },
    )
}

#[test]
fn s_on_a_pod_row_opens_its_detail_then_the_chooser() {
    let mut ui = UiState::default();
    let selected = screen_two_pods().selected.expect("a selected row");
    let outcome = press(&mut ui, KeyInput::char("s"), None);
    assert!(outcome.handled);
    assert!(outcome.effects.contains(&Effect::Send {
        table: TableId::Pods,
        command: Command::OpenDetail {
            key: selected.clone()
        },
    }));
    assert_eq!(ui.focus, Region::Detail);
    assert_eq!(ui.protected.exec_pending, Some(selected.clone()));
    // The detail of another object never opens the chooser.
    open_pending_exec(&mut ui, Some(&pod_detail()));
    assert!(ui.protected.chooser.is_none());
    assert_eq!(ui.protected.exec_pending, Some(selected));
}

#[test]
fn s_in_the_detail_opens_the_chooser_and_enter_asks_the_host() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    let outcome = press(&mut ui, KeyInput::char("s"), None);
    assert!(outcome.handled);
    assert!(outcome.effects.is_empty(), "the detail is already open");
    open_pending_exec(&mut ui, Some(&pod_detail()));
    let chooser = ui.protected.chooser.clone().expect("the chooser opens");
    assert_eq!(chooser.selected(), Some(DETAIL_APP_CONTAINER));
    let modal = ProtectedModal::Chooser(chooser.clone());
    let key = |input: KeyInput| modal_key(&modal, None, &input);
    assert_eq!(key(KeyInput::plain(KeyName::Enter)), ProtectedKey::Choose);
    assert_eq!(key(KeyInput::plain(KeyName::Escape)), ProtectedKey::Cancel);
    assert_eq!(key(KeyInput::char("j")), ProtectedKey::Move(1));
    assert_eq!(
        key(KeyInput::char("w")),
        ProtectedKey::Hold,
        "the window shortcuts are off"
    );
    assert_eq!(
        exec_request(&chooser, Locale::Fr),
        Some(Command::RequestProtectedAction {
            action: ProtectedAction::Exec {
                pod: detail_pod(),
                container: DETAIL_APP_CONTAINER.to_string(),
                shell: ExecShellChoice::Settings,
                language: "fr".to_string(),
            },
        })
    );
    // The script speaks the language the UI shows when the exec is asked for.
    assert!(matches!(
        exec_request(&chooser, Locale::De),
        Some(Command::RequestProtectedAction {
            action: ProtectedAction::Exec { language, .. },
        }) if language == "de"
    ));
}

#[test]
fn enter_activates_only_the_focused_button_and_tab_stays_in_the_popup() {
    // Two buttons: no kubectl, so no "Dans mon terminal" (`tests/pod_shell.rs` has the three).
    let mut request = exec_confirmation(1);
    if let Some(exec) = request.exec.as_mut() {
        exec.kubectl = false;
    }
    let modal = ProtectedModal::Confirm(Box::new(request));
    let key = |focus: Option<ConfirmButton>, input: KeyInput| modal_key(&modal, focus, &input);
    let enter = || KeyInput::plain(KeyName::Enter);
    let tab = || KeyInput::plain(KeyName::Tab);
    let shift_tab = || KeyInput {
        shift: true,
        ..KeyInput::plain(KeyName::Tab)
    };
    let cancel = Some(ConfirmButton::Cancel);
    let action = Some(ConfirmButton::Action);
    // Escape cancels, wherever the focus is.
    for focus in [cancel, action, None] {
        assert_eq!(
            key(focus, KeyInput::plain(KeyName::Escape)),
            ProtectedKey::Cancel
        );
    }
    // Enter activates the focused button only, nothing without one.
    assert_eq!(key(cancel, enter()), ProtectedKey::Cancel);
    assert_eq!(key(action, enter()), ProtectedKey::Press);
    assert_eq!(key(None, enter()), ProtectedKey::Hold);
    // Tab and Shift+Tab go from one button to the other and never leave the popup.
    assert_eq!(
        key(cancel, tab()),
        ProtectedKey::Focus(ConfirmButton::Action)
    );
    assert_eq!(
        key(action, tab()),
        ProtectedKey::Focus(ConfirmButton::Cancel)
    );
    assert_eq!(
        key(action, shift_tab()),
        ProtectedKey::Focus(ConfirmButton::Cancel)
    );
    assert_eq!(
        key(cancel, shift_tab()),
        ProtectedKey::Focus(ConfirmButton::Action)
    );
    assert_eq!(key(None, tab()), ProtectedKey::Focus(ConfirmButton::Cancel));
    assert_eq!(
        key(None, shift_tab()),
        ProtectedKey::Focus(ConfirmButton::Action)
    );
    // Space keeps its default action (a click on the focused button, guarded too);
    // every other key is held: no window shortcut, nothing to type.
    assert_eq!(key(cancel, KeyInput::char(" ")), ProtectedKey::Pass);
    for letter in ["p", "j", "s", "w", "/"] {
        assert_eq!(
            key(cancel, KeyInput::char(letter)),
            ProtectedKey::Hold,
            "{letter}"
        );
    }
    let delete = KeyInput {
        command: true,
        ..KeyInput::plain(KeyName::Backspace)
    };
    assert_eq!(key(cancel, delete), ProtectedKey::Hold);
    // A key held down never acts: its auto-repeats are held on either button, so an
    // Enter kept down on the action button through the click guard confirms nothing.
    // Escape still cancels.
    for focus in [cancel, action, None] {
        for name in [KeyName::Enter, KeyName::Tab] {
            let held = KeyInput {
                repeat: true,
                ..KeyInput::plain(name.clone())
            };
            assert_eq!(key(focus, held), ProtectedKey::Hold, "{focus:?} {name:?}");
        }
        let held_space = KeyInput {
            repeat: true,
            ..KeyInput::char(" ")
        };
        assert_eq!(
            key(focus, held_space),
            ProtectedKey::Hold,
            "{focus:?} space"
        );
        let held_escape = KeyInput {
            repeat: true,
            ..KeyInput::plain(KeyName::Escape)
        };
        assert_eq!(key(focus, held_escape), ProtectedKey::Cancel, "{focus:?}");
    }
    assert_eq!(key(action, enter()), ProtectedKey::Press);
}

#[test]
fn enter_right_after_command_backspace_cancels_the_delete() {
    let delete = KeyInput {
        command: true,
        ..KeyInput::plain(KeyName::Backspace)
    };
    let selected = screen_two_pods().selected.expect("a selected row");
    let mut ui = UiState::default();
    let outcome = press(&mut ui, delete, None);
    assert_eq!(
        outcome.effects,
        vec![Effect::Send {
            table: TableId::Pods,
            command: Command::RequestProtectedAction {
                action: ProtectedAction::Delete {
                    object: selected.clone()
                },
            },
        }]
    );
    // The host answers with the popup; it opens on "Annuler".
    let request = delete_confirmation(8, selected, "Pod", Vec::new());
    let mut data = ProtectedData::default();
    data.apply(Event::ConfirmationRequired {
        request: Box::new(request.clone()),
    });
    let t0 = Instant::now();
    ui.clock = Clock::Fixed(t0);
    reconcile_popup(&mut ui.protected, &data, t0);
    // Enter at once, and Enter long after: "Annuler", so only the cancel is sent.
    let modal = ProtectedModal::Confirm(Box::new(request));
    for millis in [0, 5_000] {
        ui.clock = after(t0, millis);
        assert_eq!(
            modal_key(
                &modal,
                ui.protected.popup.focus,
                &KeyInput::plain(KeyName::Enter)
            ),
            ProtectedKey::Cancel,
            "{millis} ms"
        );
        assert_eq!(
            cancel_commands(&ui.protected, &data),
            vec![Command::CancelProtectedAction]
        );
    }
    assert!(!ui.protected.popup.sent, "nothing confirmed");
}

#[test]
fn s_with_an_unconfirmed_identity_only_says_why() {
    let mut ui = UiState::default();
    let reason = (Code::ProtectedIdentityUnconfirmed, Params::new());
    let outcome = press(&mut ui, KeyInput::char("s"), Some(reason.clone()));
    assert!(outcome.handled);
    assert_eq!(
        outcome.effects,
        vec![Effect::ProtectedReason {
            code: reason.0,
            params: reason.1,
        }]
    );
    assert!(ui.detail.is_none(), "nothing opens");
    assert!(ui.protected.exec_pending.is_none());
}

#[test]
fn the_answers_of_an_exec_become_a_toast_or_a_banner() {
    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected.apply(Event::ExecLaunched {
        pod: detail_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        terminal: "Terminal".to_string(),
    });
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Overview));
    let launched = catalog().text_with(keys::EXEC_LAUNCHED, &[("terminal", "Terminal")]);
    assert!(html.contains(&format!(
        "<div class=\"toast on-slab\" role=\"status\">{}</div>",
        esc(&launched)
    )));

    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected.apply(Event::ExecCopied {
        pod: detail_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        command: "KUBECONFIG=/k kubectl exec -it api -c app -- sh".to_string(),
        copied: false,
        code: Code::ExecTerminalNotFound,
    });
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Overview));
    let manual = catalog().text(keys::EXEC_COPY_MANUAL);
    assert!(html.contains(&esc(&manual)));
    assert!(html.contains("<code id=\"kd-exec-command\" class=\"selectable\">KUBECONFIG=/k kubectl exec -it api -c app -- sh</code>"));

    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected.apply(Event::ExecCopied {
        pod: detail_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        command: "kubectl exec".to_string(),
        copied: true,
        code: Code::ExecTerminalNotFound,
    });
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Overview));
    assert!(html.contains(&esc(&catalog().text(keys::EXEC_COPIED))));
}

#[test]
fn kubectl_not_found_shows_the_command_to_copy() {
    let mut fixture = live_fixture(pod_detail());
    let action = ProtectedAction::Exec {
        pod: detail_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        shell: ExecShellChoice::Settings,
        language: "fr".to_string(),
    };
    let params = Params::from([
        (
            param::COMMAND.to_string(),
            "kubectl exec -it api".to_string(),
        ),
        (param::PATH.to_string(), "zsh -il (0.4 s)".to_string()),
    ]);
    fixture.data.protected.apply(Event::ActionUnavailable {
        action,
        code: Code::ExecKubectlNotFound,
        params: params.clone(),
    });
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Overview));
    let title = catalog().message(Code::ExecKubectlNotFound, &params, NOW);
    assert!(html.contains(&esc(&title)), "{title}");
    assert!(html.contains(">kubectl exec -it api</code>"));
    // A folder can be added since, or the shell open in the app: the button still tries.
    let shell = catalog().text(keys::EXEC_ACTION);
    assert!(!button_tag(&html, &shell).contains("disabled"));
}

// ------------------------------------------------------------------ identity not confirmed

/// `fixture` with an identity the host has not confirmed (said explicitly: the fixtures
/// are connected with a confirmed identity by default).
fn unconfirmed(mut fixture: Fixture) -> Fixture {
    fixture.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
    fixture
}

#[test]
fn with_an_unconfirmed_identity_every_protected_action_is_disabled_with_its_reason() {
    let catalog = catalog();
    let unconfirmed_reason =
        esc(&catalog.message(Code::ProtectedIdentityUnconfirmed, &Params::new(), NOW));
    let html = render(
        unconfirmed(detail_fixture(pod_detail())),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    let shell = catalog.text(keys::EXEC_ACTION);
    let tag = button_tag(&html, &shell);
    assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
    // On the detail bar the reason is the tooltip of Shell and the accessible
    // description of its button (a hidden element it points to), not a line of the bar.
    let reason_id = kd_ui_dioxus::ui::protected::DETAIL_EXEC_REASON_ID;
    assert!(
        tag.contains(&format!("aria-describedby=\"{reason_id}\"")),
        "{tag}"
    );
    assert!(html.contains(&format!(
        "<span id=\"{reason_id}\" class=\"protected-reason vh\">{unconfirmed_reason}</span>"
    )));
    assert!(html.contains(&format!(
        "<span class=\"dact\" title=\"{unconfirmed_reason}\">"
    )));

    // The chain of a Pod: "Open a shell s" of the "⋯" menu of the "Why?" (where the
    // exec entry of the chain lives), disabled with the same reason, as its tooltip and
    // the accessible description of its button.
    let chain = s1_pod_chain();
    let start = chain.start.clone();
    let mut ui = pod_chain_ui(&start);
    if let Some(detail) = ui.detail.as_mut() {
        detail.why_menu = true;
    }
    let html = render(unconfirmed(screen_two_with_chain(chain)), ui);
    let shell = catalog.text(kd_catalog::why::keys::OPEN_SHELL);
    let tag = button_tag(&html, &shell);
    assert!(tag.contains("class=\"pmenu-item exec\""), "{tag}");
    assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
    let reason_id = kd_ui_dioxus::ui::protected::WHY_EXEC_REASON_ID;
    assert!(
        tag.contains(&format!("aria-describedby=\"{reason_id}\"")),
        "{tag}"
    );
    assert!(html.contains(&format!(
        "<span id=\"{reason_id}\" class=\"protected-reason vh\">{unconfirmed_reason}</span>"
    )));
    assert!(html.contains(&format!(
        "<span class=\"pmenu-exec\" title=\"{unconfirmed_reason}\">"
    )));
}

/// The object left the cluster while its page stayed open: what acts on it says so, its logs
/// are there to read.
#[test]
fn the_actions_of_an_object_that_is_gone_are_disabled_with_the_reason() {
    use kd_api::detail::DetailPresence;
    let page = |presence: DetailPresence, tab: DetailTab| {
        let mut detail = pod_detail();
        detail.presence = presence;
        let mut fixture = live_fixture(detail);
        fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Ready {
            key: detail_pod(),
            text: kd_api::YamlText::new("kind: Pod\n".to_string()),
            metadata_only: false,
        }));
        render(fixture, detail_ui(detail_pod(), tab))
    };
    let deleted = DetailPresence::Deleted { at: NOW - 60_000 };
    let gone = page(deleted, DetailTab::Overview);
    let there = page(DetailPresence::Present, DetailTab::Overview);
    for action in [
        keys::EXEC_ACTION,
        keys::PORT_FORWARD_ACTION,
        keys::EDIT_ACTION,
        keys::DELETE_ACTION,
    ] {
        let label = catalog().text(action);
        assert!(
            button_tag(&gone, &label).contains("aria-disabled=\"true\""),
            "{label}"
        );
        assert!(!button_tag(&there, &label).contains("disabled"), "{label}");
    }
    let reason = "title=\"Cet objet n&#39;existe plus\"";
    assert!(gone.matches(&format!("class=\"dact\" {reason}")).count() >= 2);
    assert!(!there.contains(reason));
    assert!(!button_tag(&gone, "Logs").contains("disabled"));
    // "Éditer" of the YAML.
    assert!(page(deleted, DetailTab::Yaml).contains(&format!("class=\"dact edit\" {reason}")));

    // The keys of the same actions.
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.detail.as_mut().expect("a detail").gone = true;
    let command = |key: KeyName| KeyInput {
        command: true,
        ..KeyInput::plain(key)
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
        let outcome = press(&mut ui, input.clone(), None);
        let said = Effect::ProtectedReason {
            code: Code::ProtectedObjectGone,
            params: Params::new(),
        };
        assert_eq!(outcome.effects, [said], "{input:?}");
    }
}

#[test]
fn an_unconfirmed_identity_disables_exec() {
    let reason = esc(&catalog().message(Code::ProtectedIdentityUnconfirmed, &Params::new(), NOW));
    let html = render(
        unconfirmed(live_fixture(pod_detail())),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(html.contains(&reason));
    let shell = catalog().text(keys::EXEC_ACTION);
    assert!(button_tag(&html, &shell).contains("aria-disabled=\"true\""));
    // Reading the values of a Secret is not a protected action: the account's rights
    // decide, and the host says why when it cannot read. Only its "Supprimer…" (the
    // action bar) is disabled with the reason.
    let html = render(unconfirmed(secret_fixture()), secret_ui());
    let show = catalog().text(keys::SECRET_VALUES_SHOW);
    assert!(!button_tag(&html, &show).contains("disabled"));
    let delete = catalog().text(keys::DELETE_ACTION);
    assert!(button_tag(&html, &delete).contains("aria-disabled=\"true\""));
    let id = kd_ui_dioxus::ui::actions::DETAIL_DELETE_REASON_ID;
    assert!(html.contains(&format!(
        "<span id=\"{id}\" class=\"protected-reason vh\">{reason}</span>"
    )));
}

// ------------------------------------------------------------------ click guard

/// `t0` plus `millis` milliseconds.
fn after(t0: Instant, millis: u64) -> Clock {
    Clock::Fixed(t0 + Duration::from_millis(millis))
}

/// The state after a click on the name of `key` in its table opened its detail at `t0`.
fn opened_at(t0: Instant, table: TableId, key: kd_api::ObjectKey) -> UiState {
    let mut ui = UiState {
        clock: Clock::Fixed(t0),
        ..UiState::default()
    };
    open_detail(&mut ui, table, key, DetailTab::Overview);
    ui
}

#[test]
fn the_second_click_of_a_double_click_on_a_secret_name_shows_no_value() {
    let t0 = Instant::now();
    let secret = secret_key();
    let mut ui = opened_at(t0, TableId::Resources, secret.clone());
    assert_eq!(
        ui.detail.as_ref().and_then(|detail| detail.opened_at),
        Some(t0)
    );
    // The second click lands on "Afficher les valeurs" drawn under the pointer.
    for millis in [0, 120, 499] {
        ui.clock = after(t0, millis);
        assert!(ui.detail_click_guarded(), "{millis} ms");
        assert_eq!(show_click(&ui, &secret), None, "{millis} ms");
    }
    // From 500 ms on, a click reads the values.
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    assert!(!ui.detail_click_guarded());
    assert_eq!(
        show_click(&ui, &secret),
        Some(Command::ShowSecretValues { secret })
    );
}

#[test]
fn shell_ignores_clicks_right_after_the_detail_opened_but_not_s() {
    let t0 = Instant::now();
    let mut ui = opened_at(t0, TableId::Pods, detail_pod());
    ui.clock = after(t0, 200);
    assert!(exec_click(&mut ui, detail_pod()).is_empty());
    assert!(ui.protected.exec_pending.is_none(), "no chooser");
    // The keyboard is unchanged: `s` goes to the chooser, then the popup.
    let outcome = press(&mut ui, KeyInput::char("s"), None);
    assert!(outcome.handled);
    assert_eq!(ui.protected.exec_pending, Some(detail_pod()));
    ui.protected.exec_pending = None;
    // After the guard, the button starts the exec (the detail is already open, so
    // nothing opens: the chooser follows).
    ui.clock = after(t0, 500);
    let effects = exec_click(&mut ui, detail_pod());
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(ui.protected.exec_pending, Some(detail_pod()));
}

#[test]
fn the_protected_buttons_take_no_pointer_event_while_the_guard_runs() {
    let t0 = Instant::now();
    let show = catalog().text(keys::SECRET_VALUES_SHOW);
    let mut ui = secret_ui();
    ui.detail.as_mut().expect("a detail").opened_at = Some(t0);
    ui.clock = after(t0, 100);
    let html = render(secret_fixture(), ui.clone());
    let tag = button_tag(&html, &show);
    assert!(
        tag.contains("class=\"btn small secret-values-action guarded\""),
        "{tag}"
    );
    assert!(!tag.contains("disabled"));
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    let html = render(secret_fixture(), ui);
    assert!(button_tag(&html, &show).contains("class=\"btn small secret-values-action\""));

    let shell = catalog().text(keys::EXEC_ACTION);
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.detail.as_mut().expect("a detail").opened_at = Some(t0);
    ui.clock = after(t0, 100);
    let html = render(live_fixture(pod_detail()), ui);
    let tag = button_tag(&html, &shell);
    assert!(tag.contains("class=\"btn exec guarded\""), "{tag}");

    // A detail built without `open_detail` has no guard.
    let html = render(secret_fixture(), secret_ui());
    assert!(!html.contains("guarded"));
    let css = include_str!("../assets/overlays.css");
    assert!(css.contains(".guarded { pointer-events: none; }"));
}

// ------------------------------------------------------------------ delete

#[test]
fn the_delete_popup_names_the_object_and_what_deleting_it_does() {
    let catalog = catalog();
    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected.confirmation = Some(Box::new(delete_confirmation(
        4,
        owned_pod(),
        "Pod",
        owned_pod_consequences(),
    )));
    let html = render(fixture, UiState::default());
    assert!(html.contains("role=\"alertdialog\""));
    assert!(
        html.contains(">Supprimer Pod api-7d9f8b6c5-x2x4k<"),
        "the action line"
    );
    assert!(
        html.contains("Pod <code>payments/api-7d9f8b6c5-x2x4k</code>"),
        "the object"
    );
    assert!(html.contains("<dt>UID</dt>"));
    assert!(
        html.contains(&format!("<code>{DELETE_UID}</code>")),
        "its uid"
    );
    assert!(html.contains("<dt>Namespace</dt>"), "a namespaced object");
    assert!(
        html.contains("Géré par ReplicaSet api-7d9f8b6c5"),
        "the controller"
    );
    let last = catalog.text(keys::DELETE_CONSEQUENCE_FINAL);
    assert_eq!(last, "Une suppression ne s\'annule pas");
    assert!(html.contains(&format!("<p class=\"final\">{}</p>", esc(&last))));
    // Nothing to type: "Supprimer" in the danger style, guarded while the popup is not
    // stamped yet, never disabled before it is pressed.
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    assert!(!popup.contains("<input"), "no field");
    let submit = button_tag(&html, ">Supprimer</button>");
    assert!(submit.contains("class=\"btn danger guarded\""), "{submit}");
    assert!(!submit.contains("disabled"), "{submit}");
    assert!(!html.contains("class=\"btn primary"));

    // A Namespace: what it holds goes with it; no namespace line in the recap.
    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected.confirmation = Some(Box::new(delete_confirmation(
        5,
        namespace_object(),
        "Namespace",
        namespace_consequences(),
    )));
    let html = render(fixture, UiState::default());
    assert!(html.contains("Tout ce que contient le namespace payments est supprimé avec lui"));
    assert!(html.contains("Namespace <code>payments</code>"));
    assert!(!html.contains("<dt>Namespace</dt>"));
}

#[test]
fn a_delete_refused_for_an_unknown_uid_says_what_to_do_and_disables_nothing() {
    let mut fixture = live_fixture(pod_detail());
    let params = Params::from([
        (param::KIND.to_string(), "Pod".to_string()),
        (param::NAMESPACE.to_string(), "payments".to_string()),
        (param::NAME.to_string(), detail_pod().name),
    ]);
    fixture.data.protected.apply(Event::ActionUnavailable {
        action: ProtectedAction::Delete {
            object: detail_pod(),
        },
        code: Code::DeleteUidUnknown,
        params: params.clone(),
    });
    // Transient: the detail's GET brings the uid, so "Supprimer…" stays enabled.
    assert_eq!(fixture.data.protected.unavailable, None);
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Overview));
    let reason = catalog().message(Code::DeleteUidUnknown, &params, NOW);
    assert!(reason.starts_with(&format!(
        "L'app ne connaît pas encore l'UID de Pod payments/{}",
        detail_pod().name
    )));
    assert!(html.contains(&esc(&reason)), "the reason");
    assert!(
        html.contains(&format!(
            "<span class=\"toast-action\">{}</span>",
            esc("Ouvrez son détail, puis réessayez")
        )),
        "what to do"
    );
}

#[test]
fn an_action_the_app_cannot_send_says_what_can() {
    let mut fixture = live_fixture(pod_detail());
    let params = Params::from([
        (param::KIND.to_string(), "Pod".to_string()),
        (param::NAME.to_string(), detail_pod().name),
    ]);
    fixture.data.protected.apply(Event::ActionUnavailable {
        action: ProtectedAction::Delete {
            object: detail_pod(),
        },
        code: Code::ProtectedInvalidTarget,
        params: params.clone(),
    });
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Overview));
    let toast = html.split("<span class=\"toast-action\">").nth(1);
    let toast = toast.and_then(|rest| rest.split("</span>").next());
    assert!(toast.is_some_and(|action| action.contains("kubectl")));
}

#[test]
fn command_backspace_only_asks_and_a_sent_delete_cannot_be_cancelled() {
    let delete = KeyInput {
        command: true,
        ..KeyInput::plain(KeyName::Backspace)
    };
    // ⌘⌫ on a selected Pod row: the request, nothing else.
    let selected = screen_two_pods().selected.expect("a selected row");
    let mut ui = UiState::default();
    let outcome = press(&mut ui, delete.clone(), None);
    assert!(outcome.handled);
    assert_eq!(
        outcome.effects,
        vec![Effect::Send {
            table: TableId::Pods,
            command: Command::RequestProtectedAction {
                action: ProtectedAction::Delete { object: selected },
            },
        }]
    );
    assert_eq!(ui, UiState::default(), "nothing else changes");
    let asks = |outcome: &KeyOutcome| {
        outcome.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Send {
                    command: Command::RequestProtectedAction { .. },
                    ..
                }
            )
        })
    };
    // Plain ⌫, ⌘⌫ in the filter field, ⌘⌫ under a dialog: nothing.
    let mut ui = UiState::default();
    assert!(!asks(&press(
        &mut ui,
        KeyInput::plain(KeyName::Backspace),
        None
    )));
    let mut ui = UiState::default();
    ui.table_mut(TableId::Pods).filter_focused = true;
    assert!(!asks(&press(&mut ui, delete.clone(), None)));
    let mut ui = UiState::default();
    let held = press_in(&mut ui, delete.clone(), None, true);
    assert!(held.handled && held.effects.is_empty());

    // Escape before "Supprimer": only the cancel.
    let request = delete_confirmation(6, bare_pod(), "Pod", Vec::new());
    let mut data = ProtectedData::default();
    data.apply(Event::ConfirmationRequired {
        request: Box::new(request.clone()),
    });
    let mut ui = popup_open(UiState::default(), 6);
    let modal = ProtectedModal::Confirm(Box::new(request));
    assert_eq!(
        modal_key(
            &modal,
            ui.protected.popup.focus,
            &KeyInput::plain(KeyName::Escape)
        ),
        ProtectedKey::Cancel
    );
    assert_eq!(
        cancel_commands(&ui.protected, &data),
        vec![Command::CancelProtectedAction]
    );
    // After "Supprimer": in flight, Escape and "Annuler" send nothing, a second press
    // sends nothing either.
    assert_eq!(
        press_action(&mut ui, &data),
        Some(Command::ConfirmProtectedAction { request: 6 })
    );
    assert!(write_in_flight(&ui.protected, &data));
    assert!(cancel_commands(&ui.protected, &data).is_empty());
    assert_eq!(press_action(&mut ui, &data), None);
    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected = data;
    let html = render(fixture, ui);
    let cancel = button_tag(&html, ">Annuler</button>");
    assert!(cancel.contains("disabled"), "{cancel}");
    let language = &html[html
        .find("class=\"lang-btn\"")
        .expect("the language button")..];
    let language = &language[..language.find('>').unwrap_or(0)];
    assert!(language.contains("disabled"), "{language}");
    assert!(
        html.contains(&esc("Suppression de api-0 en cours…")),
        "the waiting line"
    );
}
