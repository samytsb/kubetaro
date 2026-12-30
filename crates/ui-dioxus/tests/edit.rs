//! The edit of an object on screen, rendered headless with dioxus-ssr on fixtures, and
//! its keys on the reducer:
//! - the YAML tab: "Éditer" next to "Copier"; in edit mode the text field with its line
//!   numbers, "Annuler" and "Vérifier…";
//! - why a check or an edit failed, in the editor: the message, the causes, the
//!   command of a 403 to copy, "Recharger" after a conflict;
//! - the popup: the recap (with the version read), the changed paths with their values
//!   before and after, a value of a Secret never shown, "+n autres changements",
//!   "Appliquer"; once sent, "Annuler" disabled and the waiting line;
//! - an identity not confirmed: "Éditer" (the bar, the tab) and "Vérifier…" disabled
//!   with the reason;
//! - "Abandonner les modifications ?" for a changed draft;
//! - ⌘E: the YAML tab of the selected object in edit mode, or the reason; off while
//!   the text field types.

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::debug_shell::DebugShell;
use kd_api::detail::DetailTab;
use kd_api::edit::{EditCause, EditChange, EditChangeKind, EditDraft, EditFacts};
use kd_api::pod_shell::{ShellState, ShellSummary};
use kd_api::protected::ProtectedAction;
use kd_api::{Code, Command, Event, ObjectKey, Params, YamlText};
use kd_catalog::{Catalog, keys};
use kd_shell::new_version::Version;
use kd_tokens::room::Light;
use kd_ui_dioxus::edit::{EditProblem, EditUi, Leave, discard, hold_leave};
use kd_ui_dioxus::fixture::{
    NOW, detail_fixture, detail_pod, detail_ui, pod_detail, screen_two_pods,
};
use kd_ui_dioxus::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, handle_key,
};
use kd_ui_dioxus::protected::fixture::{
    CONTEXT, DELETE_UID, FAKE_VALUE, confirmation, live_fixture, popup_open, secret_fixture,
    secret_key,
};
use kd_ui_dioxus::shell_panel::take_list;
use kd_ui_dioxus::source::{Fixture, Source, YamlAnswer};
use kd_ui_dioxus::state::{Region, Screen, UiState};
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

/// The whole opening tag around the first `needle` of `html`.
fn open_tag<'a>(html: &'a str, needle: &str) -> &'a str {
    let at = html
        .find(needle)
        .unwrap_or_else(|| panic!("no {needle:?} in the page"));
    let start = html[..at].rfind('<').expect("a tag");
    let end = at + html[at..].find('>').expect("the end of the tag");
    &html[start..=end]
}

/// The YAML of the Pod of the detail.
const POD_YAML: &str = "apiVersion: v1\nkind: Pod\nmetadata:\n  name: api\nspec:\n  replicas: 1\n";

/// `fixture` with the YAML of the Pod of the detail read.
fn with_yaml(mut fixture: Fixture) -> Fixture {
    fixture.data.yaml = Some(Arc::new(YamlAnswer::Ready {
        key: detail_pod(),
        text: YamlText::new(POD_YAML.to_string()),
        metadata_only: false,
    }));
    fixture
}

/// The YAML tab of the Pod of the detail; in edit mode with `draft` when given.
fn yaml_ui(draft: Option<&str>) -> UiState {
    let mut ui = detail_ui(detail_pod(), DetailTab::Yaml);
    if let Some(detail) = ui.detail.as_mut() {
        detail.yaml_requested = true;
        detail.edit = draft.map(|draft| EditUi {
            base: Some(Arc::new(YamlText::new(POD_YAML.to_string()))),
            draft: Arc::new(EditDraft::new(draft.to_string())),
            ..EditUi::default()
        });
    }
    ui
}

fn set_problem(ui: &mut UiState, problem: EditProblem) {
    if let Some(edit) = ui.detail.as_mut().and_then(|detail| detail.edit.as_mut()) {
        edit.problem = Some(problem);
    }
}

fn pod_params() -> Params {
    Params::from([
        (param::KIND.to_string(), "Pod".to_string()),
        (param::NAMESPACE.to_string(), "payments".to_string()),
        (param::NAME.to_string(), detail_pod().name),
    ])
}

#[test]
fn the_yaml_tab_edits_in_a_text_field_with_its_line_numbers() {
    let catalog = catalog();
    // Read only: "Éditer" next to "Copier", enabled.
    let html = render(with_yaml(live_fixture(pod_detail())), yaml_ui(None));
    assert!(html.contains(">Lecture seule<"));
    let bar = &html[html.find("class=\"yaml-bar\"").expect("the bar of the tab")..];
    let edit = button_tag(bar, "Éditer</button>");
    assert!(!edit.contains("disabled"), "{edit}");
    assert!(bar.contains(">Copier</button>"));
    assert!(!html.contains("<textarea"), "no field");

    // Edit mode: the tag, "Annuler" then "Vérifier…", the field with one number a line.
    let draft = POD_YAML.replace("replicas: 1", "replicas: 3");
    let html = render(with_yaml(live_fixture(pod_detail())), yaml_ui(Some(&draft)));
    assert!(html.contains(&format!(">{}</span>", esc(&catalog.text(keys::EDIT_TAG)))));
    assert!(!html.contains(">Lecture seule<"));
    let cancel = html.find(">Annuler</button>").expect("Annuler");
    let check = html.find(">Vérifier…</button>").expect("Vérifier…");
    assert!(cancel < check);
    let check = button_tag(&html, ">Vérifier…</button>");
    assert!(check.contains("class=\"btn small primary\""), "{check}");
    assert!(!check.contains("disabled"), "{check}");
    assert!(
        html.contains("<pre class=\"yaml-gutter\" aria-hidden=\"true\">1\n2\n3\n4\n5\n6\n7</pre>")
    );
    let field = &html[html.find("<textarea").expect("the text field")..];
    let field = &field[..field.find('>').unwrap_or(0)];
    assert!(field.contains("id=\"detail-yaml-edit\""), "{field}");
    assert!(field.contains("class=\"yaml-input\""), "{field}");
    assert!(field.contains("spellcheck=\"false\""), "{field}");
    assert!(field.contains("wrap=\"off\""), "{field}");
    assert!(field.contains("rows=\"7\""), "{field}");
    assert!(!field.contains("readonly"), "{field}");
    assert!(html.contains("replicas: 3"), "the draft");

    // Under way: "Vérification…", dimmed, the field read only.
    let mut ui = yaml_ui(Some(&draft));
    if let Some(edit) = ui.detail.as_mut().and_then(|detail| detail.edit.as_mut()) {
        edit.checking = Some(0);
    }
    let html = render(with_yaml(live_fixture(pod_detail())), ui);
    let check = button_tag(&html, ">Vérification…</button>");
    assert!(check.contains("aria-disabled=\"true\""), "{check}");
    assert!(!check.contains(" disabled"), "it keeps the focus: {check}");
    let field = &html[html.find("<textarea").expect("the text field")..];
    let field = &field[..field.find('>').unwrap_or(0)];
    assert!(field.contains("readonly"), "{field}");

    // The metadata of a Secret: nothing to edit, the note says why.
    let mut fixture = secret_fixture();
    fixture.data.yaml = Some(Arc::new(YamlAnswer::Ready {
        key: secret_key(),
        text: YamlText::new("apiVersion: v1\nkind: Secret\n".to_string()),
        metadata_only: true,
    }));
    let mut ui = detail_ui(secret_key(), DetailTab::Yaml);
    if let Some(detail) = ui.detail.as_mut() {
        detail.yaml_requested = true;
    }
    let html = render(fixture, ui);
    let bar = &html[html.find("class=\"yaml-bar\"").expect("the bar of the tab")..];
    let edit = button_tag(bar, "Éditer</button>");
    assert!(edit.contains("aria-disabled=\"true\""), "{edit}");
}

#[test]
fn a_refused_check_shows_why_in_the_editor_and_keeps_the_draft() {
    let draft = POD_YAML.replace("replicas: 1", "replicas: 3");
    // A conflict: the message, what to do, "Recharger".
    let mut ui = yaml_ui(Some(&draft));
    set_problem(
        &mut ui,
        EditProblem {
            code: Code::EditConflict,
            params: pod_params(),
            causes: Vec::new(),
        },
    );
    let html = render(with_yaml(live_fixture(pod_detail())), ui);
    let message = catalog().message(Code::EditConflict, &pod_params(), NOW);
    assert!(html.contains("role=\"alert\""));
    assert!(html.contains(&esc(&message)), "the message");
    assert!(html.contains(">Recharger</button>"));
    assert!(html.contains("replicas: 3"), "the draft stays");
    assert!(html.contains("aria-describedby=\"detail-yaml-problem\""));
    // On the message, not on the alert: WebKitGTK reads nothing of an element with that role.
    let described = "<p id=\"detail-yaml-problem\" class=\"fail-title\">";
    assert!(html.contains(&format!("{described}{}", esc(&message))));

    // A 403: the `kubectl auth can-i patch` command once, with "Copier la commande".
    let command = format!("kubectl auth can-i patch pods --namespace=payments --context={CONTEXT}");
    let mut params = pod_params();
    params.insert(param::COMMAND.to_string(), command.clone());
    let mut ui = yaml_ui(Some(&draft));
    set_problem(
        &mut ui,
        EditProblem {
            code: Code::EditForbidden,
            params,
            causes: Vec::new(),
        },
    );
    let html = render(with_yaml(live_fixture(pod_detail())), ui);
    assert_eq!(html.matches(&esc(&command)).count(), 1, "the command once");
    assert!(html.contains(&format!(
        "<code id=\"kd-edit-command\" class=\"selectable\">{}</code>",
        esc(&command)
    )));
    assert!(html.contains(">Copier la commande</button>"));
    // And nothing beside it that is cut before the resource.
    assert_eq!(html.matches("can-i patch").count(), 1);
    assert!(!html.contains(">Recharger</button>"));

    // Refused by the server: each cause with its field.
    let mut ui = yaml_ui(Some(&draft));
    set_problem(
        &mut ui,
        EditProblem {
            code: Code::EditInvalid,
            params: pod_params(),
            causes: vec![EditCause {
                field: Some("spec.replicas".to_string()),
                reason: Some("FieldValueInvalid".to_string()),
                message: Some("must be greater than or equal to 0".to_string()),
            }],
        },
    );
    let html = render(with_yaml(live_fixture(pod_detail())), ui);
    assert!(html.contains(
        "<li><code>spec.replicas</code><span>must be greater than or equal to 0</span></li>"
    ));

    // A draft that changes nothing: a plain note, no code.
    let mut ui = yaml_ui(Some(POD_YAML));
    set_problem(
        &mut ui,
        EditProblem {
            code: Code::EditNoChange,
            params: Params::new(),
            causes: Vec::new(),
        },
    );
    let html = render(with_yaml(live_fixture(pod_detail())), ui);
    assert!(html.contains("class=\"edit-problem note\" role=\"status\""));
    let message = catalog().message(Code::EditNoChange, &Params::new(), NOW);
    assert!(message.starts_with("Rien n'a changé"));
    assert!(html.contains(&format!("{described}{}</p>", esc(&message))));
    assert!(!html.contains("edit.no_change"));
}

/// A check or an edit that the network cut is not sent again by itself.
#[test]
fn a_check_that_the_network_cut_promises_no_new_try() {
    let mut ui = yaml_ui(Some(&POD_YAML.replace("replicas: 1", "replicas: 3")));
    set_problem(
        &mut ui,
        EditProblem {
            code: Code::WatchUnreachable,
            params: Params::new(),
            causes: Vec::new(),
        },
    );
    let html = render(with_yaml(live_fixture(pod_detail())), ui);
    assert!(html.contains(">Serveur injoignable</p>"), "{html}");
    assert!(!html.contains("Nouvelle tentative"));
}

/// An answer whose editor went (the object deleted, its read failed, the tab left) is
/// the banner of a failed write: the message, the causes of the server, the command of
/// a 403 once with "Copier la commande", the code; no action line (it speaks of the
/// editor, which went: "Le brouillon est gardé…" would be false).
/// "Recharger" drops the draft for what it reads: offline it is dimmed and says why.
#[test]
fn offline_the_yaml_is_not_read_again_and_says_why() {
    let draft = POD_YAML.replace("replicas: 1", "replicas: 3");
    for offline in [false, true] {
        let mut ui = yaml_ui(Some(&draft));
        set_problem(
            &mut ui,
            EditProblem {
                code: Code::EditNoAnswer,
                params: pod_params(),
                causes: Vec::new(),
            },
        );
        let mut fixture = with_yaml(live_fixture(pod_detail()));
        fixture.status.connection.unreachable = offline;
        let html = render(fixture, ui);
        let reload = button_tag(&html, "Recharger</button>");
        assert_eq!(
            reload.contains("aria-disabled=\"true\""),
            offline,
            "{reload}"
        );
        assert_eq!(reload.contains("title=\"Hors ligne"), offline, "{reload}");
        assert!(
            !reload.contains(" disabled"),
            "it keeps the focus: {reload}"
        );
        assert!(html.contains("replicas: 3"), "the draft stays");
    }
}

#[test]
fn an_edit_answer_whose_editor_went_is_the_banner() {
    // A conflict after "Appliquer", with a cause; the YAML tab has no editor any more.
    let mut fixture = with_yaml(live_fixture(pod_detail()));
    fixture.data.protected.apply(Event::EditFailed {
        object: detail_pod(),
        kind_name: "Pod".to_string(),
        code: Code::EditConflict,
        params: pod_params(),
        causes: vec![EditCause {
            field: Some("metadata.resourceVersion".to_string()),
            reason: Some("FieldValueInvalid".to_string()),
            message: Some("the object has been modified".to_string()),
        }],
    });
    let mut ui = yaml_ui(None);
    let yaml = fixture.data.yaml.clone();
    let reconciled =
        kd_ui_dioxus::edit::reconcile(&mut ui, &mut fixture.data.protected, yaml.as_deref(), None);
    assert_eq!(reconciled, kd_ui_dioxus::edit::Reconciled::default());
    assert_eq!(fixture.data.protected.edit_answer, None, "taken once");
    let html = render(fixture, ui);
    let message = catalog().message(Code::EditConflict, &pod_params(), NOW);
    assert!(html.contains("exec-banner"), "the banner");
    assert!(html.contains(&esc(&message)), "the message");
    let action = catalog()
        .action(Code::EditConflict, &pod_params(), NOW)
        .expect("the action of a conflict");
    assert!(!html.contains(&esc(&action)), "no line about the draft");
    assert!(html.contains(
        "<code>metadata.resourceVersion</code><span>the object has been modified</span>"
    ));
    assert!(html.contains("edit.conflict</code>"));

    // A refused check (403): the command once, with "Copier la commande".
    let command = format!("kubectl auth can-i patch pods --namespace=payments --context={CONTEXT}");
    let mut params = pod_params();
    params.insert(param::COMMAND.to_string(), command.clone());
    let mut fixture = with_yaml(live_fixture(pod_detail()));
    fixture.data.protected.apply(Event::EditRejected {
        object: detail_pod(),
        code: Code::EditForbidden,
        params,
        causes: Vec::new(),
    });
    let mut ui = yaml_ui(None);
    let yaml = fixture.data.yaml.clone();
    let _ =
        kd_ui_dioxus::edit::reconcile(&mut ui, &mut fixture.data.protected, yaml.as_deref(), None);
    let html = render(fixture, ui);
    assert_eq!(html.matches(&esc(&command)).count(), 1, "the command once");
    assert!(html.contains(&format!(
        "<code id=\"kd-exec-command\" class=\"selectable\">{}</code>",
        esc(&command)
    )));
    assert!(html.contains(">Copier la commande</button>"));
}

/// The popup of an edit of the Secret of the fixtures: one masked value changed, one
/// label added, two more changes past the list.
fn secret_edit(request: u64) -> kd_api::protected::ConfirmationRequest {
    let action = ProtectedAction::Edit {
        object: secret_key(),
    };
    kd_api::protected::ConfirmationRequest {
        edit: Some(EditFacts {
            kind_name: "Secret".to_string(),
            uid: DELETE_UID.to_string(),
            resource_version: "4242".to_string(),
            changes: vec![
                EditChange {
                    path: "data.password".to_string(),
                    kind: EditChangeKind::Changed,
                    // The host never sends them: the UI does not show them either.
                    before: Some(format!("\"{FAKE_VALUE}-before\"")),
                    after: Some(format!("\"{FAKE_VALUE}-after\"")),
                    masked: true,
                },
                EditChange {
                    path: "metadata.labels.team".to_string(),
                    kind: EditChangeKind::Added,
                    before: None,
                    after: Some("\"web\"".to_string()),
                    masked: false,
                },
            ],
            more: 2,
        }),
        ..confirmation(request, action)
    }
}

#[test]
fn the_edit_popup_shows_the_changed_paths_and_never_a_value_of_a_secret() {
    let catalog = catalog();
    let mut fixture = secret_fixture();
    fixture.data.protected.confirmation = Some(Box::new(secret_edit(7)));
    let html = render(fixture, UiState::default());
    assert!(html.contains("role=\"alertdialog\""));
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    let name = &secret_key().name;
    assert!(
        popup.contains(&format!(">Modifier Secret {name}<")),
        "the action line"
    );
    assert!(popup.contains("<dt>UID</dt>"));
    assert!(popup.contains(&format!("<code>{DELETE_UID}</code>")));
    assert!(popup.contains(&format!(
        "<dt>{}</dt>",
        esc(&catalog.text(keys::CONFIRM_RESOURCE_VERSION))
    )));
    assert!(popup.contains("<code>4242</code>"));
    // The changed paths: the Secret value masked, the label shown.
    assert!(!html.contains(FAKE_VALUE), "no value of the Secret");
    assert!(popup.contains("<code class=\"path\">data.password</code>"));
    let masked = catalog.text(keys::CONFIRM_MASKED);
    assert!(popup.contains(&format!(
        "<span class=\"values masked\"><span class=\"before\">{masked}</span><span class=\"arrow\" aria-hidden=\"true\">→</span><span class=\"after\">{masked}</span></span>"
    )));
    assert!(popup.contains("<code class=\"path\">metadata.labels.team</code>"));
    assert!(popup.contains(&format!(
        "<span class=\"values\"><span class=\"before\">—</span><span class=\"arrow\" aria-hidden=\"true\">→</span><span class=\"after\">{}</span></span>",
        esc("\"web\"")
    )));
    assert!(popup.contains(">+2 autres changements<"));
    // "Annuler" then "Appliquer", primary, nothing to type.
    assert!(!popup.contains("<input") && !popup.contains("<textarea"));
    let cancel = popup.find(">Annuler</button>").expect("Annuler");
    let apply = popup.find(">Appliquer</button>").expect("Appliquer");
    assert!(cancel < apply);
    let apply = button_tag(popup, ">Appliquer</button>");
    assert!(apply.contains("class=\"btn primary guarded\""), "{apply}");

    // Sent: "Annuler" disabled until the host answers, the waiting line.
    let mut fixture = secret_fixture();
    fixture.data.protected.confirmation = Some(Box::new(secret_edit(7)));
    let mut ui = popup_open(UiState::default(), 7);
    ui.protected.popup.sent = true;
    let html = render(fixture, ui);
    let cancel = button_tag(&html, ">Annuler</button>");
    assert!(cancel.contains("disabled"), "{cancel}");
    assert!(html.contains(&esc(&format!("Modification de {name} en cours…"))));
}

#[test]
fn with_an_unconfirmed_identity_edit_is_disabled_with_its_reason() {
    let reason = esc(&catalog().message(Code::ProtectedIdentityUnconfirmed, &Params::new(), NOW));
    let fixture = || {
        let mut fixture = with_yaml(detail_fixture(pod_detail()));
        fixture.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
        fixture
    };
    let html = render(fixture(), yaml_ui(None));
    // The action bar of the drawer.
    let reason_id = kd_ui_dioxus::ui::actions::DETAIL_EDIT_REASON_ID;
    let tag = open_tag(&html, &format!("aria-describedby=\"{reason_id}\""));
    assert!(
        tag.starts_with("<button") && tag.contains("aria-disabled=\"true\""),
        "{tag}"
    );
    assert!(html.contains(&format!(
        "<span id=\"{reason_id}\" class=\"protected-reason vh\">{reason}</span>"
    )));
    // "Éditer" of the tab.
    let reason_id = kd_ui_dioxus::ui::edit::EDIT_REASON_ID;
    assert!(html.contains(&format!(
        "<span id=\"{reason_id}\" class=\"protected-reason vh\">{reason}</span>"
    )));
    // "Vérifier…" of a draft open before.
    let draft = POD_YAML.replace("replicas: 1", "replicas: 3");
    let html = render(fixture(), yaml_ui(Some(&draft)));
    let check = button_tag(&html, ">Vérifier…</button>");
    assert!(check.contains("aria-disabled=\"true\""), "{check}");
    assert!(
        check.contains(&format!("aria-describedby=\"{reason_id}\"")),
        "{check}"
    );
}

#[test]
fn leaving_a_changed_draft_asks_first() {
    let draft = POD_YAML.replace("replicas: 1", "replicas: 3");
    let mut ui = yaml_ui(Some(&draft));
    let mut next = ui.clone();
    if let Some(detail) = next.detail.as_mut() {
        detail.edit = None;
    }
    next.detail = None;
    if let Some(edit) = ui.detail.as_mut().and_then(|detail| detail.edit.as_mut()) {
        edit.leaving = Some(Box::new(Leave {
            next,
            effects: Vec::new(),
        }));
    }
    let html = render(with_yaml(live_fixture(pod_detail())), ui);
    assert!(html.contains("class=\"dialog leave-edit on-slab\" role=\"alertdialog\""));
    let catalog = catalog();
    let title = catalog.text(keys::EDIT_LEAVE_TITLE);
    assert!(title.starts_with("Abandonner les modifications"));
    assert!(html.contains(&format!("<h2>{}</h2>", esc(&title))));
    let body = catalog.text_with(
        keys::EDIT_LEAVE_BODY,
        &[("kind", "Pod"), ("name", &detail_pod().name)],
    );
    assert!(body.starts_with("Brouillon non appliqué pour Pod api-"));
    assert!(html.contains(&format!("<p>{}</p>", esc(&body))));
    let discard = html.find(">Abandonner</button>").expect("Abandonner");
    let keep = html
        .find(">Continuer l&#39;édition</button>")
        .expect("Continuer");
    assert!(discard < keep);
    let keep = button_tag(&html, ">Continuer l&#39;édition</button>");
    assert!(keep.contains("class=\"btn primary\""), "{keep}");
    assert!(
        html.contains("inert=\"true\""),
        "the window under it is inert"
    );
}

/// A click in the sidebar asks the question: the sidebar has the focus of the window, and the
/// ring of the keyboard is on the button of the dialog alone.
#[test]
fn the_question_takes_the_ring_of_the_sidebar() {
    let draft = POD_YAML.replace("replicas: 1", "replicas: 3");
    let mut ui = yaml_ui(Some(&draft));
    ui.focus = Region::Sidebar;
    let ring = "class=\"side on-air has-focus\"";
    let page = || with_yaml(live_fixture(pod_detail()));
    assert!(render(page(), ui.clone()).contains(ring));

    let next = ui.clone();
    if let Some(edit) = ui.detail.as_mut().and_then(|detail| detail.edit.as_mut()) {
        edit.leaving = Some(Box::new(Leave {
            next,
            effects: Vec::new(),
        }));
    }
    let html = render(page(), ui);
    assert!(html.contains("class=\"dialog leave-edit on-slab\""));
    assert!(!html.contains(ring), "{html}");
}

/// The dialog holds the change as the state was before it. What the host said meanwhile is not
/// undone by "Abandonner".
#[test]
fn giving_a_draft_up_keeps_what_the_host_said_meanwhile() {
    let draft = POD_YAML.replace("replicas: 1", "replicas: 3");
    let mut ui = yaml_ui(Some(&draft));
    ui.shells.tall = true;
    let before = ui.clone();
    ui.detail = None;
    ui.show_screen(Screen::Overview);
    assert!(hold_leave(&before, &mut ui, &mut Vec::new()));

    ui.changes_told.push(7);
    ui.new_version.shown = Version::parse("0.9.0");
    ui.light.system = Light::Night;
    ui.window.width = 1_100.0;
    let image = "busybox:1.37";
    let shell = ShellSummary {
        id: 3,
        pod: detail_pod(),
        container: "kubetaro-debug-1".to_string(),
        program: "sh".to_string(),
        debug: Some(DebugShell {
            target: "app".to_string(),
            image: image.to_string(),
            restricted: true,
            ours: true,
        }),
        state: ShellState::Open,
    };
    let _ = take_list(&mut ui, vec![shell.clone()]);

    let (Leave { next, .. }, _) = discard(&mut ui).expect("a change is held");
    assert_eq!((next.screen, &next.detail), (Screen::Overview, &None));
    assert_eq!(next.changes_told, [7]);
    assert_eq!(next.new_version, ui.new_version);
    assert_eq!(next.light, ui.light);
    assert_eq!(next.window, ui.window);
    assert_eq!(next.shells.tabs, [shell]);
    assert_eq!(next.debug_image.as_deref(), Some(image));
    assert!(
        !next.shells.covers(),
        "the shells do not hide the new screen"
    );
}

/// `input` on the Pods screen of the fixtures; `edit_block`: why an edit cannot run.
fn press(ui: &mut UiState, input: KeyInput, edit_block: Option<(Code, Params)>) -> KeyOutcome {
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
            exec_block: None,
            edit_block,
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

fn command_e() -> KeyInput {
    KeyInput {
        command: true,
        ..KeyInput::char("e")
    }
}

#[test]
fn command_e_opens_the_editor_of_the_selected_object_or_says_why() {
    let selected: ObjectKey = screen_two_pods().selected.expect("a selected row");
    // The selected Pod: its drawer on the YAML tab, in edit mode; the YAML is asked for,
    // nothing else is sent (no write before "Vérifier…" and its popup).
    let mut ui = UiState::default();
    let outcome = press(&mut ui, command_e(), None);
    assert!(outcome.handled);
    let detail = ui.detail.as_ref().expect("the drawer");
    assert_eq!(detail.key, selected);
    assert_eq!(detail.tab, DetailTab::Yaml);
    assert!(detail.edit.is_some());
    let sent: Vec<&Command> = outcome
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    assert!(
        sent.iter().all(|command| matches!(
            command,
            Command::RequestYaml { .. } | Command::OpenDetail { .. }
        )),
        "{sent:?}"
    );
    assert!(sent.contains(&&Command::RequestYaml {
        key: selected.clone()
    }));

    // Blocked: the reason, nothing opens.
    let mut ui = UiState::default();
    let reason = (Code::ProtectedIdentityUnconfirmed, Params::new());
    let outcome = press(&mut ui, command_e(), Some(reason.clone()));
    assert_eq!(
        outcome.effects,
        vec![Effect::ProtectedReason {
            code: reason.0,
            params: reason.1,
        }]
    );
    assert!(ui.detail.is_none());

    // The text field types: ⌘E, `s` and ⌘⌫ are its own; Escape gives the focus back
    // to the drawer.
    let mut ui = UiState::default();
    let _ = press(&mut ui, command_e(), None);
    kd_ui_dioxus::edit::focused(&mut ui, true);
    for input in [
        command_e(),
        KeyInput::char("s"),
        KeyInput {
            command: true,
            ..KeyInput::plain(KeyName::Backspace)
        },
    ] {
        let outcome = press(&mut ui, input, None);
        assert!(!outcome.handled, "the field types it");
    }
    let outcome = press(&mut ui, KeyInput::plain(KeyName::Escape), None);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Detail)]);
    assert_eq!(ui.focus, Region::Detail);
    assert!(
        ui.detail
            .as_ref()
            .is_some_and(|detail| detail.edit.is_some())
    );
}
