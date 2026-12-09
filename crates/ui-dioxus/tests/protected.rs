//! The protected actions on screen, rendered
//! headless with dioxus-ssr on fixtures, and their keys on the reducer:
//! - the confirmation dialog: the recap, the name to type with the full name, a field
//!   that refuses paste and drop, the verdict of the host;
//! - the reveal box: the value in one text node only (no attribute holds it), the
//!   countdown, the base64 label, the masked note, the 403 banner;
//! - exec: `s` opens the detail of the Pod, then the container chooser on the default
//!   container, Escape cancels; the toast and the banner of the answers;
//! - an identity not confirmed: every protected action visible but disabled with its
//!   reason;
//! - the click guard: for 500 ms after a detail opened, "Révéler…", "Shell" and
//!   "Terminal" ignore clicks and take no pointer event (the second click of the double
//!   click that opened the detail lands on them); the keyboard is unchanged;
//! - delete: the dialog names the object, its UID and what deleting it does, the object
//!   name to type and the danger button; an unknown uid is a toast that says what to do
//!   and disables nothing; ⌘⌫ only asks for the selected row; once sent, Escape and
//!   "Annuler" do nothing and the language stays locked.

use std::time::{Duration, Instant};

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::detail::DetailTab;
use kd_api::protected::{ExecShellChoice, HideReason, ProtectedAction, RevealedEncoding};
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
    CONTEXT, DELETE_UID, FAKE_VALUE, IDENTITY, bare_pod, confirmation, delete_confirmation,
    exec_confirmation, forbidden_fixture, live_fixture, namespace_consequences, namespace_object,
    owned_pod, owned_pod_consequences, reveal_confirmation, reveal_secret, reveal_ui,
    secret_fixture, shown_fixture,
};
use kd_ui_dioxus::protected::{
    ProtectedData, ProtectedKey, ProtectedModal, RevealState, Verdict, cancel_commands,
    chooser_for, delete_in_flight, exec_click, exec_request, mask_on_navigation, modal_key,
    open_pending_exec, reconcile_field, reveal_click, reveal_request,
};
use kd_ui_dioxus::source::{Fixture, Source};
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

/// Every attribute value of the page (`name="value"`).
fn attribute_values(html: &str) -> Vec<&str> {
    html.split("=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect()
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

// ------------------------------------------------------------------ the dialog

#[test]
fn the_dialog_recalls_the_context_the_object_the_action_and_the_identity() {
    let mut fixture = secret_fixture();
    fixture.data.protected.confirmation = Some(Box::new(reveal_confirmation(1)));
    let html = render(fixture, reveal_ui());
    let catalog = catalog();
    assert!(html.contains("role=\"alertdialog\""));
    assert!(
        html.contains("inert=\"true\""),
        "the window under the dialog is inert"
    );
    let title = catalog.text_with(keys::CONFIRM_TITLE, &[("context", CONTEXT)]);
    assert!(html.contains(&esc(&title)), "title");
    assert!(html.contains(&format!("<code>{CONTEXT}</code>")), "context");
    assert!(html.contains("<code>payments</code>"), "namespace");
    assert!(
        html.contains("Secret <code>payments/db-credentials</code>"),
        "object"
    );
    let action = catalog.protected_action(&ProtectedAction::RevealKey {
        secret: reveal_secret(),
        key: "password".to_string(),
    });
    assert!(html.contains(&esc(&action)), "action");
    assert!(
        html.contains(&format!("<code>{IDENTITY}</code>")),
        "identity"
    );
    // The short name to type, shown with the full name.
    assert!(html.contains("<code class=\"expected\">payments</code>"));
    let full = catalog.text_with(keys::CONFIRM_FULL_NAME, &[("context", CONTEXT)]);
    assert!(html.contains(&esc(&full)), "the full name next to it");
    for label in [
        keys::CONFIRM_CONTEXT,
        keys::CONFIRM_NAMESPACE,
        keys::CONFIRM_OBJECT,
        keys::CONFIRM_ACTION,
        keys::CONFIRM_IDENTITY,
    ] {
        assert!(html.contains(&format!("<dt>{}</dt>", esc(&catalog.text(label)))));
    }
}

/// Every context is production: the environment of a context (a label) changes
/// nothing in the confirmation of a protected action. The same request on a context
/// labelled PROD, STAGING, DEV, LOCAL or none draws the same dialog, the name to type
/// included.
#[test]
fn the_dialog_is_the_same_for_every_environment() {
    let dialog_of = |env: kd_shell::Env| {
        let mut fixture = secret_fixture();
        for context in &mut fixture.contexts {
            context.env = env;
            context.env_guessed = false;
        }
        fixture.data.protected.confirmation = Some(Box::new(reveal_confirmation(1)));
        let html = render(fixture, reveal_ui());
        let start = html.find("role=\"alertdialog\"").expect("the dialog");
        let end = start
            + html[start..]
                .find("class=\"confirm-field\"")
                .expect("its field");
        html[start..end].to_string()
    };
    let production = dialog_of(kd_shell::Env::Prod);
    assert!(production.contains("<code class=\"expected\">payments</code>"));
    for env in kd_shell::Env::ALL {
        assert_eq!(dialog_of(env), production, "{env:?}");
    }
}

#[test]
fn the_field_refuses_paste_and_confirm_waits_for_text() {
    let mut fixture = secret_fixture();
    fixture.data.protected.confirmation = Some(Box::new(reveal_confirmation(1)));
    let html = render(fixture, reveal_ui());
    let input_at = html.find("<input").expect("the field");
    let input = &html[input_at..input_at + html[input_at..].find('>').unwrap_or(0)];
    assert!(input.contains("data-paste=\"refused\""), "{input}");
    assert!(input.contains("autocomplete=\"off\""), "{input}");
    assert!(input.contains("spellcheck=\"false\""), "{input}");
    let submit = catalog().text(keys::CONFIRM_SUBMIT);
    assert!(
        button_tag(&html, &submit).contains("disabled"),
        "Confirmer is disabled while nothing is typed"
    );

    // Typed text: Confirmer can send it (the host decides).
    let mut fixture = secret_fixture();
    fixture.data.protected.confirmation = Some(Box::new(reveal_confirmation(1)));
    let mut ui = reveal_ui();
    ui.protected.field.request = Some(1);
    ui.protected.field.typed = "paym".to_string();
    ui.protected.field.paste_refused = true;
    let html = render(fixture, ui);
    assert!(!button_tag(&html, &submit).contains("disabled"));
    assert!(html.contains("value=\"paym\""));
    let refused = catalog().text(keys::CONFIRM_PASTE_REFUSED);
    assert!(html.contains(&esc(&refused)), "the refused paste is said");
}

#[test]
fn an_ambiguous_short_name_asks_for_the_full_name() {
    let action = ProtectedAction::RevealKey {
        secret: reveal_secret(),
        key: "password".to_string(),
    };
    let mut fixture = secret_fixture();
    fixture.data.protected.confirmation = Some(Box::new(confirmation(2, action, true)));
    let html = render(fixture, reveal_ui());
    assert!(html.contains(&format!("<code class=\"expected\">{CONTEXT}</code>")));
    let note = catalog().text_with(keys::CONFIRM_AMBIGUOUS, &[("short_name", "payments")]);
    assert!(html.contains(&esc(&note)));
}

#[test]
fn the_verdict_of_the_host_is_shown_and_the_dialog_stays() {
    let mut fixture = secret_fixture();
    fixture.data.protected.confirmation = Some(Box::new(reveal_confirmation(3)));
    let params = Params::from([(param::EXPECTED.to_string(), "payments".to_string())]);
    fixture.data.protected.verdict = Some(Verdict {
        request: 3,
        code: Code::ProtectedNameMismatch,
        params: params.clone(),
    });
    let mut ui = reveal_ui();
    ui.protected.field.request = Some(3);
    ui.protected.field.typed = "payment".to_string();
    let html = render(fixture, ui);
    let text = catalog().message(Code::ProtectedNameMismatch, &params, NOW);
    assert!(html.contains(&format!(
        "<p class=\"verdict\" role=\"alert\">{}</p>",
        esc(&text)
    )));
    assert!(html.contains("role=\"alertdialog\""));
}

#[test]
fn the_exec_dialog_names_the_container() {
    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected.confirmation = Some(Box::new(exec_confirmation(4)));
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Overview));
    let action = catalog().protected_action(&ProtectedAction::Exec {
        pod: detail_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        shell: ExecShellChoice::Settings,
        language: "fr".to_string(),
    });
    assert!(html.contains(&esc(&action)), "{action}");
    assert!(html.contains("Pod <code>payments/api-7d9f8c6b5-x2k8q</code>"));
}

// ------------------------------------------------------------------ the reveal box

#[test]
fn the_revealed_value_is_one_text_node_and_never_an_attribute() {
    let html = render(
        shown_fixture(RevealedEncoding::Text, FAKE_VALUE),
        reveal_ui(),
    );
    assert_eq!(html.matches(FAKE_VALUE).count(), 1, "shown once");
    assert!(html.contains(&format!(
        "<code id=\"kd-reveal-value\" class=\"reveal-value selectable\">{FAKE_VALUE}</code>"
    )));
    for value in attribute_values(&html) {
        assert!(!value.contains(FAKE_VALUE), "an attribute holds the value");
    }
    assert!(
        !html.contains("role=\"tooltip\""),
        "no tooltip in the detail"
    );
    let catalog = catalog();
    let countdown = catalog.text_count(keys::REVEAL_COUNTDOWN, 30, &[]);
    assert!(html.contains(&format!(
        "<span class=\"countdown\" role=\"timer\">{}</span>",
        esc(&countdown)
    )));
    for label in [keys::ACTION_COPY, keys::REVEAL_HIDE] {
        assert!(html.contains(&format!(">{}</button>", esc(&catalog.text(label)))));
    }
    // The other key has its own "Révéler…".
    let reveal = esc(&catalog.text(keys::REVEAL_ACTION));
    assert_eq!(html.matches(&format!(">{reveal}</button>")).count(), 2);
    assert!(!html.contains("inert=\"true\""), "no dialog");
}

#[test]
fn a_value_that_is_not_text_is_labelled_base64() {
    let html = render(
        shown_fixture(RevealedEncoding::Base64, "AAEC/w=="),
        reveal_ui(),
    );
    let catalog = catalog();
    assert!(html.contains(&format!(
        "<span class=\"tag start\">{}</span>",
        catalog.text(kd_api::catalog::revealed_encoding_key(
            RevealedEncoding::Base64
        ))
    )));
    assert!(html.contains(&esc(&catalog.text(keys::REVEAL_BASE64_NOTE))));
    assert!(html.contains(">AAEC/w==</code>"));
}

#[test]
fn a_masked_value_is_gone_and_says_why() {
    let mut fixture = shown_fixture(RevealedEncoding::Text, FAKE_VALUE);
    fixture.data.protected.tick(NOW + 30_000);
    assert!(matches!(
        fixture
            .data
            .protected
            .reveal
            .as_ref()
            .map(|reveal| &reveal.state),
        Some(RevealState::Hidden {
            reason: HideReason::Expired
        })
    ));
    let html = render(fixture, reveal_ui());
    assert!(!html.contains(FAKE_VALUE));
    let note = catalog().text(kd_api::catalog::hide_reason_key(HideReason::Expired));
    assert!(html.contains(&esc(&note)));

    // Another tab: the value is dropped, the host told.
    let mut fixture = shown_fixture(RevealedEncoding::Text, FAKE_VALUE);
    let mut ui = reveal_ui();
    if let Some(detail) = ui.detail.as_mut() {
        detail.tab = DetailTab::Events;
    }
    assert!(mask_on_navigation(&mut ui, &mut fixture.data.protected));
    assert!(fixture.data.protected.reveal.is_none());
    assert!(!format!("{:?}", fixture.data).contains(FAKE_VALUE));
    let html = render(fixture, ui);
    assert!(!html.contains(FAKE_VALUE));
}

#[test]
fn a_refused_read_shows_the_403_banner_with_the_can_i_command() {
    let html = render(forbidden_fixture(), reveal_ui());
    assert!(html.contains("class=\"banner critical inline reveal-failed\" role=\"alert\""));
    assert!(html.contains("refusée (403)"), "{html}");
    assert!(html.contains(&format!("pour {IDENTITY}")), "the user");
    assert!(html.contains(
        "<code id=\"kd-reveal-command\" class=\"selectable\">kubectl auth can-i get secrets --namespace=payments --context="
    ));
    let copy = esc(&catalog().text(keys::ACTION_COPY_COMMAND));
    assert!(html.contains(&format!(">{copy}</button>")));
    assert!(html.contains("reveal.forbidden"));
}

#[test]
fn the_keys_of_a_secret_can_be_revealed_in_live_mode() {
    let html = render(secret_fixture(), reveal_ui());
    let reveal = catalog().text(keys::REVEAL_ACTION);
    assert!(!button_tag(&html, &reveal).contains("disabled"));
    assert!(html.contains("<span class=\"chip-mono\">password</span>"));
    assert!(html.contains("<span class=\"chip-mono\">username</span>"));
}

// ------------------------------------------------------------------ exec

#[test]
fn the_chooser_starts_on_the_default_container() {
    let mut fixture = live_fixture(pod_detail());
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.protected.chooser = chooser_for(&pod_detail());
    fixture.data.detail = Some(Box::new(pod_detail()));
    let html = render(fixture, ui);
    assert!(html.contains("class=\"dialog exec-chooser\""));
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
            logs: Default::default(),
            known_chain: false,
            exec_block,
            dialog_open,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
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
    assert_eq!(modal_key(&modal, &KeyName::Enter), ProtectedKey::Choose);
    assert_eq!(modal_key(&modal, &KeyName::Escape), ProtectedKey::Cancel);
    assert_eq!(
        modal_key(&modal, &KeyName::Char("j".to_string())),
        ProtectedKey::Move(1)
    );
    assert_eq!(
        modal_key(&modal, &KeyName::Char("w".to_string())),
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
fn escape_cancels_the_confirmation_and_other_keys_type() {
    let modal = ProtectedModal::Confirm(Box::new(reveal_confirmation(1)));
    assert_eq!(modal_key(&modal, &KeyName::Escape), ProtectedKey::Cancel);
    assert_eq!(modal_key(&modal, &KeyName::Enter), ProtectedKey::Submit);
    for typed in ["p", "j", "s", "w", "/"] {
        assert_eq!(
            modal_key(&modal, &KeyName::Char(typed.to_string())),
            ProtectedKey::Pass,
            "{typed} goes to the field"
        );
    }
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
        "<div class=\"toast\" role=\"status\">{}</div>",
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
    // The Shell button of the Pod is disabled with that reason.
    let shell = catalog().text(keys::EXEC_ACTION);
    assert!(button_tag(&html, &shell).contains("disabled"));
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
    let secret = kd_ui_dioxus::fixture::secret_detail(kd_api::detail::KeyList::Known(vec![
        "password".to_string(),
    ]));
    let html = render(unconfirmed(detail_fixture(secret)), reveal_ui());
    let reveal = catalog.text(keys::REVEAL_ACTION);
    assert!(button_tag(&html, &reveal).contains("disabled"));
    assert!(html.contains(&format!(
        "<p class=\"protected-reason\">{unconfirmed_reason}</p>"
    )));

    let html = render(
        unconfirmed(detail_fixture(pod_detail())),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    let shell = catalog.text(keys::EXEC_ACTION);
    let tag = button_tag(&html, &shell);
    assert!(tag.contains("disabled"), "{tag}");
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
        "<span class=\"dexec\" title=\"{unconfirmed_reason}\">"
    )));

    // The chain of a Pod: "Open a shell s" of the "⋯" menu of the "Why?" (where the
    // exec entry of the chain lives), disabled with the same reason, as its tooltip and
    // the accessible description of its button.
    let chain = s1_pod_chain();
    let start = chain.start.clone();
    let mut ui = pod_chain_ui(&start);
    ui.peek.menu = true;
    let html = render(unconfirmed(screen_two_with_chain(chain)), ui);
    let shell = catalog.text(kd_catalog::why::keys::OPEN_SHELL);
    let tag = button_tag(&html, &shell);
    assert!(tag.contains("class=\"pmenu-item exec\""), "{tag}");
    assert!(tag.contains("disabled"), "{tag}");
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

#[test]
fn an_unconfirmed_identity_disables_exec_and_reveal() {
    let mut fixture = secret_fixture();
    fixture.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
    let html = render(fixture, reveal_ui());
    let reason = esc(&catalog().message(Code::ProtectedIdentityUnconfirmed, &Params::new(), NOW));
    assert!(html.contains(&reason));
    let reveal = catalog().text(keys::REVEAL_ACTION);
    assert!(button_tag(&html, &reveal).contains("disabled"));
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
fn the_second_click_of_a_double_click_on_a_secret_name_reveals_nothing() {
    let t0 = Instant::now();
    let secret = reveal_secret();
    let mut ui = opened_at(t0, TableId::Resources, secret.clone());
    assert_eq!(
        ui.detail.as_ref().and_then(|detail| detail.opened_at),
        Some(t0)
    );
    // The second click lands on "Révéler…" of the key list drawn under the pointer.
    for millis in [0, 120, 499] {
        ui.clock = after(t0, millis);
        assert!(ui.detail_click_guarded(), "{millis} ms");
        assert_eq!(reveal_click(&ui, &secret, "password"), None, "{millis} ms");
    }
    // From 500 ms on, a click asks the host as before.
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    assert!(!ui.detail_click_guarded());
    assert_eq!(
        reveal_click(&ui, &secret, "password"),
        Some(reveal_request(&secret, "password"))
    );
}

#[test]
fn shell_ignores_clicks_right_after_the_detail_opened_but_not_s() {
    let t0 = Instant::now();
    let mut ui = opened_at(t0, TableId::Pods, detail_pod());
    ui.clock = after(t0, 200);
    assert!(exec_click(&mut ui, detail_pod()).is_empty());
    assert!(ui.protected.exec_pending.is_none(), "no chooser");
    // The keyboard is unchanged: `s` goes to the chooser, then the typed dialog.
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
    let reveal = catalog().text(keys::REVEAL_ACTION);
    let mut ui = reveal_ui();
    ui.detail.as_mut().expect("a detail").opened_at = Some(t0);
    // The faded-in button (`.reveal`, from opacity 0) cannot take the second click.
    ui.clock = after(t0, 100);
    let html = render(secret_fixture(), ui.clone());
    let tag = button_tag(&html, &reveal);
    assert!(tag.contains("class=\"btn small reveal guarded\""), "{tag}");
    assert!(!tag.contains("disabled"));
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    let html = render(secret_fixture(), ui);
    assert!(button_tag(&html, &reveal).contains("class=\"btn small reveal\""));

    let shell = catalog().text(keys::EXEC_ACTION);
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.detail.as_mut().expect("a detail").opened_at = Some(t0);
    ui.clock = after(t0, 100);
    let html = render(live_fixture(pod_detail()), ui);
    let tag = button_tag(&html, &shell);
    assert!(tag.contains("class=\"btn exec guarded\""), "{tag}");

    // A detail built without `open_detail` has no guard.
    let html = render(secret_fixture(), reveal_ui());
    assert!(!html.contains("guarded"));
    let css = include_str!("../assets/app.css");
    assert!(css.contains(".guarded { pointer-events: none; }"));
}

// ------------------------------------------------------------------ delete

#[test]
fn the_delete_dialog_names_the_object_and_what_deleting_it_does() {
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
    // The object name to type, in its own field; no word of the cluster name.
    assert!(html.contains("<code class=\"expected\">api-7d9f8b6c5-x2x4k</code>"));
    assert!(html.contains(&esc("Nom de l'objet")));
    assert!(!html.contains("Nom du cluster"));
    let full = catalog.text_with(keys::CONFIRM_FULL_NAME, &[("context", CONTEXT)]);
    assert!(
        !html.contains(&esc(&full)),
        "no full-name note for a delete"
    );
    // "Supprimer" in the danger style, disabled until something is typed.
    let submit = button_tag(&html, ">Supprimer</button>");
    assert!(submit.contains("class=\"btn danger\""), "{submit}");
    assert!(submit.contains("disabled"), "{submit}");
    assert!(!html.contains("class=\"btn primary\""));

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

    // Escape before Submit: only the cancel.
    let request = delete_confirmation(6, bare_pod(), "Pod", Vec::new());
    let mut data = ProtectedData::default();
    data.apply(Event::ConfirmationRequired {
        request: Box::new(request.clone()),
    });
    let mut ui = UiState::default();
    reconcile_field(&mut ui.protected, &data);
    ui.protected.field.typed = "api-0".to_string();
    let modal = ProtectedModal::Confirm(Box::new(request));
    assert_eq!(modal_key(&modal, &KeyName::Escape), ProtectedKey::Cancel);
    assert_eq!(
        cancel_commands(&ui.protected, &data),
        vec![Command::CancelProtectedAction]
    );
    // After Submit: in flight, Escape and "Annuler" send nothing.
    ui.protected.field.sent = true;
    assert!(delete_in_flight(&ui.protected, &data));
    assert!(cancel_commands(&ui.protected, &data).is_empty());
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
