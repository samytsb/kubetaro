//! The protected actions over a real `LiveHost` (the live path) and the in-process
//! fake cluster of the kd-shell testkit: no socket, no kubeconfig of the machine, no
//! terminal window (the testkit injects `NoTerminal`), kubectl never runs.
//!
//! - Reveal: "Révéler…" on a key of the S1 Secret, the confirmation of the host (the
//!   name to type, the confirmed identity), a wrong name answered by the verdict, the
//!   right one answered by the read. The fake cluster serves no full Secret (its GET
//!   answers 404): the read ends with a failure drawn in the key list, and no value.
//! - Exec: `s` flow on the S1 Pod, the container chooser on its default container, the
//!   confirmation, then the injected launcher: no terminal opened, so the command comes
//!   back for the UI to copy (`ExecCopied`, `copied: false`). A fake `kubectl` is put
//!   on the PATH of the host so that the exec can be built; it is never run.

use std::path::Path;
use std::time::{Duration, Instant};

use dioxus::prelude::*;
use kd_api::detail::{DetailTab, KeyList};
use kd_api::{Code, Command, Kind, ObjectKey};
use kd_catalog::{Catalog, Locale, keys};
use kd_shell::Host;
use kd_shell::testkit::{Scenario, start_live_in_process};
use kd_ui_dioxus::fixture::detail_ui;
use kd_ui_dioxus::protected::{
    ProtectedNotice, RevealState, exec_request, open_pending_exec, reveal_request,
};
use kd_ui_dioxus::source::{Fixture, HostData, Source};
use kd_ui_dioxus::state::UiState;
use kd_ui_dioxus::ui::{App, AppContext};

/// The longest wait of a step.
const STEP: Duration = Duration::from_secs(30);

/// Sends `command` with the generation of the Pods view.
fn send(host: &Host, command: Command) {
    let generation = kd_shell::generation_of(&host.pods().load());
    host.send(generation, command).expect("command sent");
}

/// Folds the events of `host` into `data` until `done` holds (or [`STEP`] passes).
fn fold_until(host: &Host, data: &mut HostData, done: impl Fn(&HostData) -> bool) -> bool {
    let events = host.events();
    let deadline = Instant::now() + STEP;
    while !done(data) && Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(20)) {
            let context_gen = host
                .pods()
                .load()
                .context_gen
                .max(host.external_secrets().load().context_gen);
            data.apply(message, context_gen);
        }
    }
    done(data)
}

/// Sends `request` until the host answers with its confirmation: right after the
/// connection, the host may still say the identity or the environment is not known
/// (`protected.identity_unconfirmed`), and the action is asked again.
fn ask_until_confirmation(host: &Host, data: &mut HostData, request: &Command) {
    let deadline = Instant::now() + STEP;
    loop {
        data.protected.unavailable = None;
        send(host, request.clone());
        let answered = fold_until(host, data, |data| {
            data.protected.confirmation.is_some() || data.protected.unavailable.is_some()
        });
        assert!(answered, "the host answers the request");
        if data.protected.confirmation.is_some() {
            return;
        }
        let code = data
            .protected
            .unavailable
            .as_ref()
            .map(|refusal| refusal.code);
        assert_eq!(
            code,
            Some(Code::ProtectedIdentityUnconfirmed),
            "only a not yet confirmed identity delays the dialog"
        );
        assert!(Instant::now() < deadline, "the identity is never confirmed");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Renders the app once on what `host` published, the events folded in `data`, and
/// the UI state `ui`.
fn render(host: &Host, data: &HostData, ui: UiState) -> String {
    let mut fixture = Fixture::new(
        (*host.pods().load()).clone(),
        (*host.external_secrets().load()).clone(),
        host.status(),
        host.now(),
    );
    fixture.data = data.clone();
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

/// Opens the detail of `key` on the host and waits for it.
fn open_detail(host: &Host, data: &mut HostData, key: &ObjectKey) {
    send(host, Command::OpenDetail { key: key.clone() });
    let arrived = fold_until(host, data, |data| {
        data.detail
            .as_ref()
            .is_some_and(|detail| &detail.key == key)
    });
    assert!(arrived, "the detail of {} arrives", key.name);
}

#[test]
fn reveal_asks_the_host_and_shows_its_verdict_then_the_read() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(STEP));
    let host = &live.host;
    let secret = ObjectKey::namespaced(
        Kind::Secret,
        kd_shell::stories::S1_NAMESPACE,
        kd_shell::stories::S1_SECRET,
    );
    let mut data = HostData::default();
    open_detail(host, &mut data, &secret);
    let key = match data.detail.as_ref().map(|detail| &detail.summary) {
        Some(kd_api::detail::DetailSummary::Keys(summary)) => match &summary.keys {
            KeyList::Known(names) => names.first().cloned(),
            KeyList::Unknown => None,
        },
        _ => None,
    }
    .unwrap_or_else(|| "username".to_string());
    let ui = detail_ui(secret.clone(), DetailTab::Overview);

    // "Révéler…" in the key list is enabled: the host is live and the identity known.
    let html = render(host, &data, ui.clone());
    let reveal = Catalog::french_utc().text(keys::REVEAL_ACTION);
    assert!(
        html.contains(&format!(">{key}</span>")),
        "the key is listed"
    );
    assert!(html.contains(&format!(">{reveal}</button>")));

    ask_until_confirmation(host, &mut data, &reveal_request(&secret, &key));
    let request = data
        .protected
        .confirmation
        .clone()
        .expect("the confirmation of the host");
    assert_eq!(request.context, Scenario::Healthy.context());
    assert_eq!(request.object, secret);
    let html = render(host, &data, ui.clone());
    assert!(html.contains("role=\"alertdialog\""));
    assert!(html.contains(&format!(
        "<code class=\"expected\">{}</code>",
        request.expected
    )));
    assert!(html.contains(&format!("<code>{}</code>", request.identity)));
    assert!(html.contains("data-paste=\"refused\""));

    // A wrong name: the host refuses it, the dialog stays with the verdict.
    send(
        host,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: format!("{}-not", request.expected),
        },
    );
    assert!(fold_until(host, &mut data, |data| data
        .protected
        .verdict
        .is_some()));
    assert!(data.protected.confirmation.is_some(), "the dialog stays");
    let html = render(host, &data, ui.clone());
    assert!(html.contains("class=\"verdict\" role=\"alert\""));

    // The right name: the host reads the key (the fake cluster answers 404).
    send(
        host,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: request.expected.clone(),
        },
    );
    assert!(fold_until(host, &mut data, |data| data
        .protected
        .reveal
        .is_some()));
    assert!(data.protected.confirmation.is_none(), "the dialog closes");
    let failed = data
        .protected
        .reveal
        .as_ref()
        .map(|reveal| (reveal.key.clone(), reveal.state.clone()));
    let Some((failed_key, RevealState::Failed { code, .. })) = failed else {
        panic!("a failure without a full Secret: {failed:?}");
    };
    assert_eq!(failed_key, key);
    let html = render(host, &data, ui);
    assert!(
        html.contains("reveal-failed"),
        "the failure is in the key list"
    );
    assert!(html.contains(code.as_str()));
    assert!(!html.contains("kd-reveal-value"), "no value without a read");
    live.shutdown().expect("the live host stops");
}

/// Writes a `kubectl` that only exits: exec finds it on the PATH of the host and
/// builds its command, but nothing ever runs it (the launcher opens no terminal).
fn write_fake_kubectl(root: &Path) {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).expect("bin folder");
    let path = bin.join("kubectl");
    std::fs::write(&path, "#!/bin/sh\nexit 1\n").expect("fake kubectl");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode 0755");
    }
}

#[test]
fn exec_goes_through_the_chooser_and_the_confirmation_to_the_launcher() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    let (first, cluster) = live.into_parts();
    first.shutdown().expect("the first host stops");
    let root = cluster
        .dirs()
        .config
        .parent()
        .expect("the testkit folder")
        .to_path_buf();
    write_fake_kubectl(&root);
    let host = cluster
        .start_context(Scenario::Healthy.context(), None)
        .expect("the host starts again");
    assert!(host.wait_for(STEP, |status| {
        status.connection.state == kd_api::connection::ConnectionState::Connected
            && status.connection.identity.is_confirmed()
    }));
    let pod = kd_shell::stories::s1_pod();
    let mut data = HostData::default();
    open_detail(&host, &mut data, &pod);

    // `s` in the detail: the chooser opens on the default container.
    let mut ui = detail_ui(pod.clone(), DetailTab::Overview);
    ui.protected.exec_pending = Some(pod.clone());
    open_pending_exec(&mut ui, data.detail.as_deref());
    let chooser = ui.protected.chooser.clone().expect("the chooser");
    let default = match data.detail.as_ref().map(|detail| &detail.summary) {
        Some(kd_api::detail::DetailSummary::Pod(summary)) => summary.default_container.clone(),
        _ => None,
    };
    assert_eq!(chooser.selected().map(str::to_string), default);
    let html = render(&host, &data, ui.clone());
    assert!(html.contains("class=\"dialog exec-chooser\""));

    // Enter: the host is asked, and answers with its confirmation.
    let request = exec_request(&chooser, Locale::Fr).expect("a container");
    ui.protected.chooser = None;
    ask_until_confirmation(&host, &mut data, &request);
    let confirmation = data.protected.confirmation.clone().expect("the dialog");
    let html = render(&host, &data, ui.clone());
    assert!(html.contains(&format!(
        "<code class=\"expected\">{}</code>",
        confirmation.expected
    )));

    send(
        &host,
        Command::ConfirmProtectedAction {
            request: confirmation.request,
            typed: confirmation.expected.clone(),
        },
    );
    assert!(fold_until(&host, &mut data, |data| matches!(
        data.protected.notice,
        Some(ProtectedNotice::Banner(_))
    )));
    let Some(ProtectedNotice::Banner(banner)) = data.protected.notice.clone() else {
        panic!("the exec banner");
    };
    assert!(
        banner.manual,
        "no terminal opened, nothing on the clipboard"
    );
    assert_eq!(banner.code, Code::ExecTerminalNotFound);
    let command = banner.command.clone().unwrap_or_default();
    let container = chooser.selected().unwrap_or_default();
    for part in [
        "kubectl",
        &format!("--context={}", Scenario::Healthy.context()),
        &format!("--namespace={}", kd_shell::stories::S1_NAMESPACE),
        "exec",
        pod.name.as_str(),
        container,
    ] {
        assert!(command.contains(part), "{part} in {command}");
    }
    let html = render(&host, &data, ui);
    let manual = Catalog::french_utc().text(keys::EXEC_COPY_MANUAL);
    assert!(html.contains(&manual), "{manual}");
    assert!(html.contains("id=\"kd-exec-command\""));
    host.shutdown().expect("the host stops");
    drop(cluster);
}
