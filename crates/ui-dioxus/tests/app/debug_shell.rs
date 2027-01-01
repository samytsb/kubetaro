//! The debug shells on screen, rendered headless with dioxus-ssr: the popup in each of its
//! forms, the entry in the list of the containers, the steps and the failures in the panel, the
//! state of a debug container in the detail (T7 to T12 of `docs/behaviour.md`).
//!
//! Nothing is sent. With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;

use kd_api::debug_shell::{
    DEFAULT_IMAGE, DebugContainer, DebugEnd, DebugPod, DebugRead, DebugShell, DebugStep,
};
use kd_api::detail::{
    ContainerRole, ContainerStateView, DetailSummary, DetailTab, DetailView, PodSummary,
};
use kd_api::pod_shell::{ShellEnd, TerminalSize};
use kd_api::protected::{ExecShellChoice, ProtectedAction};
use kd_api::usage::Meters;
use kd_api::{Command, Kind, ObjectKey};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::{detail_pod, detail_ui, pod_detail, screen_two};
use kd_ui_dioxus::keys::KeyInput;
use kd_ui_dioxus::protected::fixture::{debug_confirmation, live_fixture, popup_open};
use kd_ui_dioxus::protected::{
    ProtectedKey, ProtectedModal, chooser_for, debug_request, modal_key, move_chooser,
};
use kd_ui_dioxus::shell_panel::take_list;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

fn render_in(
    name: &str,
    fixture: Fixture,
    mut ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    ui.window = window;
    ui.language = locale;
    let catalog = Catalog::french_utc().with_locale(locale);
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: catalog.clone(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(
        !html.contains("debug_shell.") && !html.contains("pod_shell."),
        "{name} shows the key of a text"
    );
    dump_page_at(name, &html, &catalog, window);
    html.replace("&#x27;", "'").replace("&#39;", "'")
}

fn render(name: &str, fixture: Fixture, ui: UiState) -> String {
    render_in(name, fixture, ui, Locale::Fr, WINDOW)
}

fn ready(joins: bool, running: &[&str]) -> DebugRead {
    DebugRead::Ready(DebugPod {
        uid: String::from("pod-uid"),
        joins,
        user: 1000,
        running: running
            .iter()
            .map(|name| DebugContainer {
                name: name.to_string(),
                image: String::from("nicolaka/netshoot:v0.13"),
            })
            .collect(),
    })
}

/// The page with the popup of `read`, over the detail of its Pod.
fn asked(read: DebugRead, restricted: bool) -> (Fixture, UiState) {
    let mut request = debug_confirmation(1, read);
    if let Some(debug) = request.exec.as_mut().and_then(|exec| exec.debug.as_mut()) {
        debug.restricted = restricted;
    }
    let mut fixture = live_fixture(pod_detail());
    fixture.data.protected.confirmation = Some(Box::new(request));
    let ui = popup_open(detail_ui(detail_pod(), DetailTab::Overview), 1);
    (fixture, ui)
}

/// The dialog on the page.
fn dialog(html: &str) -> &str {
    let start = html.find("role=\"alertdialog\"").expect("a popup");
    &html[start..]
}

/// The button of the dialog that says `label`, its tag included.
fn button<'a>(html: &'a str, label: &str) -> &'a str {
    let html = dialog(html);
    let end = html.find(&format!("{label}</button>")).expect(label);
    let start = html[..end].rfind("<button").expect("its tag");
    &html[start..end]
}

#[test]
fn the_popup_says_what_is_added_and_what_becomes_of_it() {
    let (fixture, ui) = asked(ready(true, &[]), false);
    let html = render("debug-popup", fixture, ui);
    let popup = dialog(&html);
    for text in [
        "Ajouter un conteneur de debug à côté de app",
        "arn:aws:eks:eu-west-1:123456789012:cluster/payments",
        "Pod <code>payments/api-7d9f8c6b5-x2k8q</code>",
        "SYS_PTRACE",
        "role/platform-oncall",
        "Le Node télécharge l",
        "plus rien ne tourne",
        "Kubernetes ne sait pas le retirer",
    ] {
        assert!(popup.contains(text), "{text}");
    }
    assert!(popup.contains(&format!("value=\"{DEFAULT_IMAGE}\"")));
    assert!(!button(&html, "Ajouter et ouvrir").contains("disabled"));
    assert!(!popup.contains("Dans mon terminal"));
    assert!(!popup.contains("ses processus ne seront pas visibles"));

    let (fixture, mut ui) = asked(ready(false, &[]), true);
    ui.light.system = Light::Night;
    let html = render("debug-popup-restricted-night", fixture, ui);
    assert!(html.contains("utilisateur 1000") && !html.contains("SYS_PTRACE"));
    assert!(html.contains("ses processus ne seront pas visibles"));

    let (fixture, ui) = asked(ready(true, &[]), false);
    render_in("debug-popup-small", fixture, ui, Locale::De, SMALL);
}

#[test]
fn its_button_waits_for_the_pod_and_for_the_name_of_an_image() {
    let (fixture, ui) = asked(DebugRead::Waiting, false);
    let html = render("debug-popup-reading", fixture, ui);
    assert!(html.contains("Lecture du Pod…"));
    assert!(button(&html, "Ajouter et ouvrir").contains("disabled"));

    let (fixture, mut ui) = asked(ready(true, &[]), false);
    ui.protected.popup.debug.image = Some(String::from("busybox --privileged"));
    let html = render("debug-popup-invalid", fixture, ui);
    assert!(html.contains("value=\"busybox --privileged\""));
    assert!(html.contains("aria-invalid=\"true\"") && html.contains("pas un nom d"));
    assert!(button(&html, "Ajouter et ouvrir").contains("disabled"));
}

#[test]
fn one_that_runs_is_offered_before_another_one() {
    let (fixture, ui) = asked(ready(true, &["debugger-ab12c"]), false);
    let html = render("debug-popup-running", fixture, ui.clone());
    let popup = dialog(&html);
    assert!(popup.contains("Ouvrir un shell dans le conteneur de debug debugger-ab12c"));
    assert!(popup.contains("rien n'est ajouté"));
    assert!(popup.contains("nicolaka/netshoot:v0.13") && !popup.contains("<input"));
    assert!(!popup.contains("Kubernetes ne sait pas le retirer"));
    assert!(!button(&html, "Ouvrir le shell").contains("disabled"));
    assert!(!button(&html, "En ajouter un autre").contains("disabled"));

    let (fixture, mut ui) = asked(ready(true, &["debugger-ab12c"]), false);
    ui.protected.popup.debug.another = true;
    let html = render("debug-popup-another", fixture, ui);
    assert!(dialog(&html).contains("<input") && !html.contains("En ajouter un autre"));
}

#[test]
fn a_pod_that_cannot_take_one_says_why_and_only_closes() {
    let forbidden = DebugEnd::Forbidden {
        verb: String::from("get"),
        resource: String::from("pods"),
        message: String::from("pods \"api\" is forbidden: User \"dev\" cannot get resource"),
        command: Some(String::from(
            "kubectl auth can-i get pods --namespace=payments --context=prod",
        )),
    };
    for (name, end, words) in [
        ("static", DebugEnd::StaticPod, "Ce Pod est statique"),
        ("forbidden", forbidden, "is forbidden: User"),
    ] {
        let copies = matches!(end, DebugEnd::Forbidden { .. });
        let (fixture, ui) = asked(DebugRead::Refused(end), false);
        let html = render(&format!("debug-popup-{name}"), fixture, ui);
        let popup = dialog(&html);
        assert!(popup.contains(words), "{name}");
        assert!(popup.contains("Fermer</button>"), "{name}");
        for gone in ["btn primary", "<input", "Annuler", "Kubernetes ne sait pas"] {
            assert!(!popup.contains(gone), "{name}: {gone}");
        }
        assert_eq!(popup.contains("kubectl auth can-i"), copies, "{name}");
        assert_eq!(popup.contains("Copier la commande"), copies, "{name}");
    }
}

// ------------------------------------------------------------------ the list of containers

/// The Pod of the fixtures with two debug containers: one that ended, one that runs.
fn debugged() -> DetailView {
    let mut detail = pod_detail();
    let DetailSummary::Pod(pod) = &mut detail.summary else {
        panic!("a Pod");
    };
    let PodSummary { containers, .. } = pod;
    for (name, state) in [
        (
            "debugger-ended",
            ContainerStateView::Terminated {
                reason: Some(String::from("Error")),
                exit_code: 137,
                signal: 0,
            },
        ),
        ("debugger-runs", ContainerStateView::Running),
    ] {
        let mut container = containers.last().expect("a container").clone();
        container.name = name.to_string();
        container.role = ContainerRole::Ephemeral;
        container.image = Some(String::from("busybox:1.36"));
        // The kubelet never says a debug container is ready.
        container.ready = false;
        container.restart_count = 0;
        container.last_terminated = None;
        container.ports.clear();
        // Kubernetes takes no request nor limit for one.
        container.meters = Meters::default();
        container.state = state;
        containers.push(container);
    }
    detail
}

#[test]
fn the_list_of_containers_offers_a_debug_container_beside_those_that_run() {
    let detail = debugged();
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    let chooser = chooser_for(&detail).expect("containers");
    assert_eq!(
        chooser.containers,
        ["migrate", "envoy", "app", "debugger-runs"],
        "the one that ended never runs again"
    );
    assert_eq!(chooser.selected(), Some("envoy"));
    let request = |container: &str| {
        Some(Command::RequestProtectedAction {
            action: ProtectedAction::Exec {
                pod: detail_pod(),
                container: container.to_string(),
                shell: ExecShellChoice::KubectlDebug,
                language: String::from("fr"),
            },
        })
    };
    assert_eq!(debug_request(&chooser, 2, Locale::Fr), request("app"));
    // An init container and a debug container cannot be aimed at.
    assert_eq!(debug_request(&chooser, 0, Locale::Fr), None);
    assert_eq!(debug_request(&chooser, 3, Locale::Fr), None);
    let d = modal_key(
        &ProtectedModal::Chooser(chooser.clone()),
        None,
        &KeyInput::char("d"),
    );
    assert_eq!(d, ProtectedKey::ChooseDebug);

    let mut fixture = live_fixture(pod_detail());
    fixture.data.detail = Some(Box::new(detail.clone()));
    ui.protected.chooser = Some(chooser);
    move_chooser(&mut ui.protected, 0);
    let html = render("debug-chooser", fixture, ui);
    let list = &html[html.find("exec-chooser").expect("the list")..];
    assert_eq!(list.matches("Conteneur de debug…").count(), 2, "envoy, app");
    assert_eq!(list.matches(">d</span>").count(), 1, "on the current row");
}

#[test]
fn a_debug_container_has_its_real_state_in_the_detail() {
    let mut fixture = live_fixture(pod_detail());
    fixture.data.detail = Some(Box::new(debugged()));
    let html = render(
        "debug-detail",
        fixture,
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    let of = |name: &str| {
        let at = html.find(&format!(">{name}</span>")).expect(name);
        let start = html[..at].rfind("class=\"ctr\"").expect("its block");
        &html[start..html.len().min(at + 900)]
    };
    // Never ready is not unhealthy, and a shell that ended is not a crash.
    assert!(
        of("debugger-runs").contains("d0 ok"),
        "{}",
        of("debugger-runs")
    );
    assert!(!of("debugger-ended")[..60].contains("d0 crit"));
    assert!(of("debugger-ended").contains("Error (137)"));
}

// ------------------------------------------------------------------ the panel

fn beside(restricted: bool) -> DebugShell {
    DebugShell {
        target: String::from("app"),
        image: String::from("nicolaka/netshoot:v0.13"),
        restricted,
        ours: true,
    }
}

/// The page whose panel shows a debug shell that `play` brought somewhere.
fn panel(play: impl FnOnce(&kd_shell::pod_shell::DrawnShell)) -> (Fixture, UiState) {
    let fixture = screen_two();
    let shells = fixture.shells.clone();
    shells.resize(TerminalSize::new(120, 15));
    let pod = ObjectKey::namespaced(Kind::Pod, "checkout", "api-0");
    let other = shells.draw(&pod, "app", "sh");
    other.end(ShellEnd::NoProgram);
    let shown = shells.draw_debug(&pod, beside(false));
    play(&shown);
    let mut ui = UiState::default();
    let _ = take_list(&mut ui, shells.list());
    (fixture, ui)
}

#[test]
fn while_it_starts_its_tab_says_what_is_going_on() {
    let (fixture, ui) = panel(|_| ());
    let html = render("debug-adding", fixture, ui);
    assert!(html.contains("Ajout d") && html.contains("un conteneur de debug à api-0…"));
    assert!(html.contains("sh-mark waiting") && html.contains("app · debug"));

    let (fixture, ui) = panel(|shell| shell.step(Some(DebugStep::Starting)));
    let html = render("debug-starting", fixture, ui);
    assert!(html.contains("télécharge nicolaka/netshoot:v0.13"));

    let (fixture, mut ui) = panel(|shell| {
        shell.step(None);
        shell.write("/ # ps\r\nPID   USER     COMMAND\r\n    1 app      /srv/api\r\n/ # ");
    });
    ui.light.system = Light::Night;
    let html = render("debug-open-night", fixture, ui);
    assert!(html.contains("/srv/api") && html.contains("sh-mark runs"));
}

#[test]
fn a_failure_is_said_in_the_panel_with_what_can_help() {
    let message = || String::from("rpc error: code = NotFound desc = failed to pull");
    let ends = [
        (
            "image",
            DebugEnd::Image {
                image: String::from("busybx:1.36"),
                message: message(),
            },
            Some("Changer d'image…"),
        ),
        (
            "policy",
            DebugEnd::Policy {
                message: String::from(
                    "pods \"api-0\" is forbidden: violates PodSecurity \"restricted:latest\"",
                ),
                restricted: false,
            },
            Some("Avec des droits restreints…"),
        ),
        (
            "forbidden",
            DebugEnd::Forbidden {
                verb: String::from("patch"),
                resource: String::from("pods/ephemeralcontainers"),
                message: String::from("User \"dev\" cannot patch resource"),
                command: Some(String::from(
                    "kubectl auth can-i patch pods --subresource=ephemeralcontainers --namespace=checkout --context=prod",
                )),
            },
            Some("Copier la commande"),
        ),
        ("too-old", DebugEnd::TooOld, None),
    ];
    for (name, end, offer) in ends {
        let (fixture, ui) = panel(|shell| shell.end(ShellEnd::Debug(end)));
        let html = render(&format!("debug-end-{name}"), fixture, ui);
        assert!(html.contains("sh-end failed"), "{name}");
        if let Some(offer) = offer {
            assert!(html.contains(offer), "{name}: {offer}");
        } else {
            assert!(!html.contains("Rouvrir…"), "{name}: nothing can help");
        }
    }
}

#[test]
fn a_shell_without_a_program_offers_a_debug_container() {
    let fixture = screen_two();
    let shells = fixture.shells.clone();
    let pod = ObjectKey::namespaced(Kind::Pod, "checkout", "api-0");
    let shell = shells.draw(&pod, "app", "sh");
    shell.end(ShellEnd::NoProgram);
    let mut ui = UiState::default();
    let _ = take_list(&mut ui, shells.list());
    let html = render("debug-no-program", fixture, ui);
    assert!(html.contains("Conteneur de debug…"));
    assert!(html.contains("Un conteneur de debug peut amener"));
}
