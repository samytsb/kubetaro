//! The protected actions over a real `LiveHost` (the live path) and the in-process
//! fake cluster of the kd-shell testkit: no socket, no kubeconfig of the machine, no
//! terminal window (the testkit injects `NoTerminal`), kubectl never runs.
//!
//! - Values: "Afficher les valeurs" of the S1 Secret, no popup: one `GET` of the
//!   Secret, every key shown with its value (the witness values of the testkit), then
//!   its YAML tab, one more `GET`, with `data` in base64. With the limited user of
//!   [`Scenario::RbacLimited`] the read is refused (403): the inline banner names the
//!   user and gives the `kubectl auth can-i get secrets` command.
//! - Exec: `s` flow on the S1 Pod, the container chooser on its default container, the
//!   popup and its "Dans mon terminal" button, then the injected launcher: no terminal
//!   opened, so the command comes back for the UI to copy (`ExecCopied`, `copied:
//!   false`). A fake `kubectl` is put on the PATH of the host so that the exec can be
//!   built; it is never run. "Ouvrir le shell" opens a shell of the fake cluster in the
//!   panel, without any kubectl; a 403 is said there.
//! - Edit: the editor of the YAML tab of the S1 Secret, one value changed: nothing is
//!   sent while the user types; "Vérifier…" sends one dry-run `PATCH` (its exact query,
//!   content type and body), the popup shows the changed path with its value masked;
//!   "Appliquer" sends the one `PATCH`, the editor closes and the toast says so.
//! - A group: two rows checked in the Pods list, ⌘⌫, the popup with both, "Supprimer":
//!   no write before it, then one `DELETE` per object with its uid. Both are accepted: one
//!   toast, and no row stays checked.

use std::path::Path;
use std::time::{Duration, Instant};

use dioxus::prelude::*;
use kd_api::detail::{DetailPresence, DetailTab};
use kd_api::pod_shell::{ShellEnd, ShellState};
use kd_api::{Code, Command, Kind, ObjectKey};
use kd_catalog::{Catalog, Locale, keys};
use kd_shell::Host;
use kd_shell::testkit::{Scenario, start_live_in_process};
use kd_ui_dioxus::fixture::detail_ui;
use kd_ui_dioxus::protected::{
    ConfirmButton, ProtectedData, ProtectedNotice, Toast, exec_request, open_pending_exec,
    press_action, press_terminal, reconcile_popup,
};
use kd_ui_dioxus::secret_values::{ValuesState, show, state_of};
use kd_ui_dioxus::shell_panel::take_list;
use kd_ui_dioxus::source::{Fixture, HostData, Source, YamlAnswer};
use kd_ui_dioxus::state::{CLICK_GUARD, Clock, UiState};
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

/// Why the host refused what was asked last, as its toast says it.
fn refusal(data: &HostData) -> Option<Code> {
    match &data.protected.notice {
        Some(ProtectedNotice::Toast {
            toast: Toast::Reason { code, .. },
            ..
        }) => Some(*code),
        _ => None,
    }
}

/// Sends `request` until the host answers with its confirmation: right after the
/// connection, the host may still say the identity or the environment is not known
/// (`protected.identity_unconfirmed`), and the action is asked again.
fn ask_until_confirmation(host: &Host, data: &mut HostData, request: &Command) {
    let deadline = Instant::now() + STEP;
    loop {
        data.protected.notice = None;
        send(host, request.clone());
        let answered = fold_until(host, data, |data| {
            data.protected.confirmation.is_some() || refusal(data).is_some()
        });
        assert!(answered, "the host answers the request");
        if data.protected.confirmation.is_some() {
            return;
        }
        assert_eq!(
            refusal(data),
            Some(Code::ProtectedIdentityUnconfirmed),
            "only a not yet confirmed identity delays the popup"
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
    fixture.shells = host.shells();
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

/// Opens the popup the host sent in `ui` at `t0`, as the UI does on its next change,
/// and presses its action button as a click would: nothing during its guard, then the
/// confirmation once. Returns the command to send.
fn press_after_guard(ui: &mut UiState, data: &HostData) -> Command {
    press_button_after_guard(ui, data, press_action)
}

/// [`press_after_guard`] with the button `press` presses.
fn press_button_after_guard(
    ui: &mut UiState,
    data: &HostData,
    press: fn(&mut UiState, &ProtectedData) -> Option<Command>,
) -> Command {
    let t0 = Instant::now();
    ui.clock = Clock::Fixed(t0);
    reconcile_popup(&mut ui.protected, &data.protected, t0);
    assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Cancel));
    ui.clock = Clock::Fixed(t0 + Duration::from_millis(100));
    assert_eq!(press(ui, &data.protected), None, "the guard holds it");
    ui.clock = Clock::Fixed(t0 + CLICK_GUARD);
    let command = press(ui, &data.protected).expect("the press after the guard");
    assert_eq!(press(ui, &data.protected), None, "sent once");
    command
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

/// The S1 Secret.
fn s1_secret() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Secret,
        kd_shell::stories::S1_NAMESPACE,
        kd_shell::stories::S1_SECRET,
    )
}

/// `bytes` in standard base64, with padding (as `data` of a Secret).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (index, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if index <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// How many `GET`s of `secret` by name the fake cluster received.
fn secret_gets(cluster: &kd_shell::testkit::InProcessCluster, secret: &ObjectKey) -> usize {
    let path = format!(
        "/api/v1/namespaces/{}/secrets/{}",
        secret.namespace.as_deref().unwrap_or_default(),
        secret.name
    );
    cluster
        .requests()
        .iter()
        .filter(|call| call.method == "GET" && !call.watch && call.path == path)
        .count()
}

/// "Afficher les valeurs" as every sender does it: the command, then the values are
/// being read ([`kd_ui_dioxus::secret_values::sent`]).
fn show_values(host: &Host, data: &mut HostData, secret: &ObjectKey) {
    send(host, show(secret));
    kd_ui_dioxus::secret_values::sent(&mut data.secret_values, secret);
}

#[test]
fn show_values_reads_the_secret_once_and_shows_every_key() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(STEP));
    let host = &live.host;
    let secret = s1_secret();
    let mut data = HostData::default();
    open_detail(host, &mut data, &secret);
    let ui = detail_ui(secret.clone(), DetailTab::Overview);

    // The detail of the Secret: its keys and "Afficher les valeurs", no value read.
    let gets = secret_gets(&live.cluster, &secret);
    let html = render(host, &data, ui.clone());
    let label = Catalog::french_utc().text(keys::SECRET_VALUES_SHOW);
    assert!(html.contains(&format!(">{label}</button>")));
    assert!(!html.contains("kd-witness-"), "no value before the click");
    assert!(!html.contains("kd-secret-value-"));

    // One click: one GET of the Secret, every key with its value.
    show_values(host, &mut data, &secret);
    let shown = fold_until(host, &mut data, |data| {
        !matches!(
            state_of(&data.secret_values, &secret),
            Some(ValuesState::Reading)
        )
    });
    assert!(shown, "the host answers");
    let Some(ValuesState::Shown { values }) = state_of(&data.secret_values, &secret).cloned()
    else {
        panic!("the values: {:?}", data.secret_values);
    };
    assert!(!values.is_empty(), "the S1 Secret has keys");
    assert_eq!(secret_gets(&live.cluster, &secret), gets + 1, "one GET");
    assert!(
        !format!("{data:?}").contains("kd-witness-"),
        "the Debug form hides the values"
    );
    let html = render(host, &data, ui.clone());
    for value in &values {
        let witness = kd_shell::testkit::secret_witness(&secret.name, &value.key);
        assert_eq!(value.value.expose(), witness);
        assert_eq!(html.matches(&witness).count(), 1, "{witness} once");
        assert!(html.contains(&format!("<span class=\"chip-mono\">{}</span>", value.key)));
    }
    let hide = Catalog::french_utc().text(keys::SECRET_VALUES_HIDE);
    assert!(html.contains(&format!(">{hide}</button>")));

    // The YAML tab: one more GET, `data` in base64.
    send(
        host,
        Command::RequestYaml {
            key: secret.clone(),
        },
    );
    assert!(fold_until(host, &mut data, |data| data.yaml.is_some()));
    assert_eq!(
        secret_gets(&live.cluster, &secret),
        gets + 2,
        "one more GET"
    );
    let mut yaml_ui = detail_ui(secret.clone(), DetailTab::Yaml);
    if let Some(detail) = yaml_ui.detail.as_mut() {
        detail.yaml_requested = true;
    }
    let html = render(host, &data, yaml_ui);
    assert!(html.contains("<span class=\"yk\">data:</span>"), "{html}");
    let first = &values[0];
    let encoded = base64(first.value.expose().as_bytes());
    assert!(html.contains(&encoded), "the base64 of {}", first.key);
    assert!(!html.contains("Metadata seulement"));
    live.shutdown().expect("the live host stops");
}

#[test]
fn a_403_on_show_values_shows_the_can_i_command() {
    let live = start_live_in_process(Scenario::RbacLimited).expect("the live host starts");
    assert!(live.wait_until_settled(STEP));
    let host = &live.host;
    let secret = s1_secret();
    let mut data = HostData::default();
    // The detail is open on the host (its metadata GET is refused too: no wait).
    send(
        host,
        Command::OpenDetail {
            key: secret.clone(),
        },
    );
    show_values(host, &mut data, &secret);
    let answered = fold_until(host, &mut data, |data| {
        !matches!(
            state_of(&data.secret_values, &secret),
            Some(ValuesState::Reading)
        )
    });
    assert!(answered, "the host answers");
    let Some(ValuesState::Failed { code, params }) =
        state_of(&data.secret_values, &secret).cloned()
    else {
        panic!("a refusal: {:?}", data.secret_values);
    };
    assert_eq!(code, Code::RevealForbidden);
    let command = params
        .get(kd_api::codes::param::COMMAND)
        .cloned()
        .unwrap_or_default();
    assert!(
        command.starts_with(&format!(
            "kubectl auth can-i get secrets --namespace={}",
            secret.namespace.as_deref().unwrap_or_default()
        )),
        "{command}"
    );
    // The Overview draws the values part from the detail, which may arrive after the refusal:
    // the read was sent without waiting for it.
    let detail = fold_until(host, &mut data, |data| {
        data.detail.as_ref().is_some_and(|detail| {
            detail.key == secret && detail.presence == DetailPresence::Present
        })
    });
    assert!(detail, "the detail of the Secret arrives");
    let html = render(host, &data, detail_ui(secret.clone(), DetailTab::Overview));
    assert!(html.contains("class=\"banner critical inline values-failed\" role=\"alert\""));
    assert!(html.contains("refusée (403)"), "{html}");
    assert!(html.contains("pour dev"), "the user");
    assert!(html.contains(
        "<code id=\"kd-values-command\" class=\"selectable\">kubectl auth can-i get secrets"
    ));
    let copy = Catalog::french_utc().text(keys::ACTION_COPY_COMMAND);
    assert!(html.contains(&format!(">{copy}</button>")));
    assert!(!html.contains("kd-witness-"), "no value");

    // The YAML tab: its full GET is refused too, and every other GET of it would be
    // (RBAC refuses `get secrets` whatever the `Accept`). The tab shows the metadata the
    // host holds, with the note, after one GET.
    let gets = secret_gets(&live.cluster, &secret);
    let mut asked = 0;
    let deadline = Instant::now() + STEP;
    // The metadata comes with the list of the Secrets of the namespace, which the open detail
    // asks for: before it the text has the name only.
    let text = loop {
        data.yaml = None;
        send(
            host,
            Command::RequestYaml {
                key: secret.clone(),
            },
        );
        asked += 1;
        assert!(fold_until(host, &mut data, |data| data.yaml.is_some()));
        let Some(YamlAnswer::Ready {
            text,
            metadata_only: true,
            ..
        }) = data.yaml.as_deref()
        else {
            panic!("the metadata of the Secret: {:?}", data.yaml);
        };
        if text.as_str().contains("uid: ") || Instant::now() > deadline {
            break text.as_str().to_string();
        }
    };
    assert!(
        text.starts_with("apiVersion: v1\nkind: Secret\nmetadata:\n"),
        "{text}"
    );
    assert!(
        text.contains("uid: "),
        "the metadata the engine holds: {text}"
    );
    assert!(!text.contains("\ndata:"), "{text}");
    assert_eq!(
        secret_gets(&live.cluster, &secret),
        gets + asked,
        "one GET for each question"
    );
    let mut yaml_ui = detail_ui(secret.clone(), DetailTab::Yaml);
    if let Some(detail) = yaml_ui.detail.as_mut() {
        detail.yaml_requested = true;
    }
    let html = render(host, &data, yaml_ui);
    let note = Catalog::french_utc().text(keys::YAML_VALUES_FORBIDDEN);
    assert!(
        html.contains(&format!("<span class=\"note\">{note}</span>")),
        "{html}"
    );
    assert!(!html.contains("kd-witness-"), "no value");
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

    // `s` in the detail: the chooser opens on the container of the files.
    let mut ui = detail_ui(pod.clone(), DetailTab::Overview);
    ui.protected.exec_pending = Some(pod.clone());
    open_pending_exec(&mut ui, data.detail.as_deref());
    let chooser = ui.protected.chooser.clone().expect("the chooser");
    let first = (data.detail.as_deref()).and_then(kd_ui_dioxus::pod_files::first_container);
    assert_eq!(chooser.selected().map(str::to_string), first);
    let html = render(&host, &data, ui.clone());
    assert!(html.contains("class=\"dialog exec-chooser on-slab\""));

    // Enter: the host is asked, and answers with its confirmation.
    let request = exec_request(&chooser, Locale::Fr).expect("a container");
    ui.protected.chooser = None;
    ask_until_confirmation(&host, &mut data, &request);
    let confirmation = data.protected.confirmation.clone().expect("the popup");
    let html = render(&host, &data, ui.clone());
    assert!(
        html.contains(">Ouvrir le shell</button>") && html.contains("Dans mon terminal"),
        "its two action buttons"
    );

    let command = press_button_after_guard(&mut ui, &data, press_terminal);
    assert_eq!(
        command,
        Command::ConfirmProtectedAction {
            request: confirmation.request
        }
    );
    send(&host, command);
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

/// Asks for a shell in the S1 Pod and presses "Ouvrir le shell".
fn open_a_shell(host: &Host, data: &mut HostData) -> UiState {
    let pod = kd_shell::stories::s1_pod();
    open_detail(host, data, &pod);
    let mut ui = detail_ui(pod.clone(), DetailTab::Overview);
    ui.protected.exec_pending = Some(pod);
    open_pending_exec(&mut ui, data.detail.as_deref());
    let chooser = ui.protected.chooser.take().expect("the chooser");
    let request = exec_request(&chooser, Locale::Fr).expect("a container");
    ask_until_confirmation(host, data, &request);
    // No kubectl on this machine: the app is the only place.
    let html = render(host, data, ui.clone());
    assert!(!html.contains("Dans mon terminal"));
    let command = press_after_guard(&mut ui, data);
    assert!(matches!(command, Command::OpenShell { .. }));
    assert!(host.shells().list().is_empty(), "nothing before the press");
    send(host, command);
    assert!(fold_until(host, data, |data| {
        data.protected.confirmation.is_none()
    }));
    let _ = take_list(&mut ui, host.shells().list());
    ui
}

/// Waits for `done` on the shells of the host.
fn wait_shell(host: &Host, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + STEP;
    while !done() {
        assert!(
            Instant::now() < deadline,
            "{what}: {:?}",
            host.shells().list()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn exec_opens_a_shell_in_the_panel_and_it_answers() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(STEP));
    let host = &live.host;
    let mut data = HostData::default();
    let mut ui = open_a_shell(host, &mut data);
    let shells = host.shells();
    let id = ui.shells.active.expect("its tab is shown");
    assert!(ui.shells.focused, "it has the keyboard");

    let shows = |text: &str| {
        let view = shells.view(id, None).expect("its terminal");
        view.lines.iter().any(|line| line.text().contains(text))
    };
    wait_shell(host, "the prompt", || shows("/ #"));
    shells.send(id, b"hello\r".to_vec());
    wait_shell(host, "the answer", || shows("sh: hello: not found"));
    let _ = take_list(&mut ui, shells.list());
    let html = render(host, &data, ui.clone());
    assert!(html.contains("sh: hello: not found") && html.contains("sh-mark runs"));
    // What the program said is on screen and nowhere else.
    assert!(!format!("{data:?}{ui:?}{:?}", host.status()).contains("not found"));

    shells.close(id);
    assert!(shells.list().is_empty());
    live.shutdown().expect("the live host stops");
}

#[test]
fn a_403_on_the_shell_is_said_in_its_tab() {
    let live = start_live_in_process(Scenario::RbacLimited).expect("the live host starts");
    assert!(live.wait_until_settled(STEP));
    let host = &live.host;
    let mut data = HostData::default();
    let mut ui = open_a_shell(host, &mut data);
    let shells = host.shells();
    wait_shell(host, "the refusal", || {
        matches!(
            shells.list().first().map(|tab| tab.state.clone()),
            Some(ShellState::Ended(ShellEnd::Forbidden { .. }))
        )
    });
    let _ = take_list(&mut ui, shells.list());
    let html = render(host, &data, ui);
    assert!(html.contains("(403)") && html.contains("pods/exec"));
    assert!(
        html.contains("cannot get resource"),
        "what the cluster said"
    );
    live.shutdown().expect("the live host stops");
}

/// The draft of the editor once its "Vérifier…" ran: the command it sends.
fn checked(ui: &mut UiState, data: &HostData) -> Command {
    let effects = kd_ui_dioxus::edit::check(ui, data.protected.answers);
    match effects.as_slice() {
        [kd_ui_dioxus::keys::Effect::Send { command, .. }] => command.clone(),
        other => panic!("one command: {other:?}"),
    }
}

#[test]
fn an_edit_sends_one_dry_run_on_check_then_one_patch_on_appliquer() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(STEP));
    let host = &live.host;
    let secret = s1_secret();
    let mut data = HostData::default();
    open_detail(host, &mut data, &secret);

    // "Éditer": the YAML tab in edit mode; the editor starts from the YAML read.
    let mut ui = detail_ui(secret.clone(), DetailTab::Overview);
    let _ = kd_ui_dioxus::edit::start(&mut ui, kd_api::view::TableId::Resources, secret.clone());
    send(
        host,
        Command::RequestYaml {
            key: secret.clone(),
        },
    );
    assert!(fold_until(host, &mut data, |data| data.yaml.is_some()));
    assert_eq!(
        kd_ui_dioxus::edit::reconcile(
            &mut ui,
            &mut data.protected,
            data.yaml.as_deref(),
            data.secret_values.as_ref()
        ),
        kd_ui_dioxus::edit::Reconciled::default()
    );
    let base = kd_ui_dioxus::edit::editor(&ui)
        .and_then(|edit| edit.base.clone())
        .expect("the editor holds the read");
    let text = base.as_str().to_string();
    // The first key of `data`, and its value (base64) as the tab shows it.
    let line = text
        .split("\ndata:\n")
        .nth(1)
        .and_then(|rest| rest.lines().next())
        .expect("a key under data");
    let (key, old) = line.trim().split_once(": ").expect("key: value");
    let new = base64(b"kd-witness-edit-draft");
    let draft = text.replacen(old, &new, 1);
    kd_ui_dioxus::edit::input(&mut ui, draft);
    assert!(kd_ui_dioxus::edit::changed(&ui));
    assert!(live.cluster.writes().is_empty(), "nothing before Vérifier…");

    // "Vérifier…": one dry run, then the popup with the changed path, its value masked.
    let review = checked(&mut ui, &data);
    assert!(matches!(review, Command::ReviewEdit { .. }));
    let deadline = Instant::now() + STEP;
    loop {
        data.protected.notice = None;
        send(host, review.clone());
        let answered = fold_until(host, &mut data, |data| {
            data.protected.confirmation.is_some()
                || refusal(data).is_some()
                || data.protected.edit_answer.is_some()
        });
        assert!(answered, "the host answers the check");
        if data.protected.confirmation.is_some() {
            break;
        }
        assert_eq!(data.protected.edit_answer, None, "the draft is not refused");
        assert!(Instant::now() < deadline, "the identity is never confirmed");
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = kd_ui_dioxus::edit::reconcile(
        &mut ui,
        &mut data.protected,
        data.yaml.as_deref(),
        data.secret_values.as_ref(),
    );
    assert_eq!(
        kd_ui_dioxus::edit::editor(&ui).and_then(|edit| edit.checking),
        None,
        "the check is over"
    );
    let confirmation = data.protected.confirmation.clone().expect("the popup");
    let facts = confirmation.edit.clone().expect("the changes of the edit");
    let path = format!(
        "/api/v1/namespaces/{}/secrets/{}",
        kd_shell::stories::S1_NAMESPACE,
        secret.name
    );
    let body = format!(
        "{{\"data\":{{\"{key}\":\"{new}\"}},\"metadata\":{{\"resourceVersion\":\"{}\",\"uid\":\"{}\"}}}}",
        facts.resource_version, facts.uid
    );
    let write = |query: &str| kd_shell::testkit::RecordedWrite {
        method: "PATCH".to_string(),
        path: path.clone(),
        query: Some(query.to_string()),
        content_type: Some("application/merge-patch+json".to_string()),
        body: body.clone(),
    };
    let dry_run = write("dryRun=All&fieldValidation=Strict");
    assert_eq!(live.cluster.writes(), vec![dry_run.clone()]);
    assert_eq!(facts.resource_version, "1");
    // The popup (the editor under it shows the draft the user typed).
    let html = render(host, &data, ui.clone());
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    assert!(
        popup.contains(&format!("<code class=\"path\">data.{key}</code>")),
        "{popup}"
    );
    let masked = Catalog::french_utc().text(keys::CONFIRM_MASKED);
    assert!(popup.contains(&format!("<span class=\"before\">{masked}</span>")));
    assert!(!popup.contains(old), "not the value read");
    assert!(!popup.contains(&new), "nor the new one");
    assert!(
        !html.contains("kd-witness-"),
        "no value in clear in the page"
    );
    assert!(popup.contains(">Appliquer</button>"));

    // "Appliquer": the one PATCH, then the editor closes and the YAML is read again.
    let command = press_after_guard(&mut ui, &data);
    assert_eq!(
        command,
        Command::ConfirmProtectedAction {
            request: confirmation.request
        }
    );
    send(host, command);
    assert!(fold_until(host, &mut data, |data| data
        .protected
        .edit_answer
        .is_some()));
    assert_eq!(
        kd_ui_dioxus::edit::reconcile(
            &mut ui,
            &mut data.protected,
            data.yaml.as_deref(),
            data.secret_values.as_ref()
        )
        .applied,
        Some(secret.clone()),
        "applied: read again"
    );
    assert!(kd_ui_dioxus::edit::editor(&ui).is_none());
    assert_eq!(
        live.cluster.writes(),
        vec![dry_run, write("fieldValidation=Strict")],
        "one dry run, one PATCH, nothing else"
    );
    let html = render(host, &data, ui);
    let applied = Catalog::french_utc().text_with(
        keys::EDIT_APPLIED,
        &[("kind", "Secret"), ("name", &secret.name)],
    );
    assert!(html.contains(&applied), "{applied}");
    assert!(live.cluster.unmatched_requests().is_empty());
    live.shutdown().expect("the live host stops");
}

#[test]
fn a_group_delete_sends_one_request_per_checked_row_after_its_button() {
    use kd_ui_dioxus::keys::{Effect, NavTable};
    use kd_ui_dioxus::protected::Toast;

    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(STEP));
    let host = &live.host;
    let mut data = HostData::default();
    let mut ui = UiState::default();
    // Sends what the reducer asked, as the window does.
    let run = |effects: Vec<Effect>| {
        for effect in effects {
            if let Effect::Send { command, .. } = effect {
                send(host, command);
            }
        }
    };
    let list = host.pods().load();
    let keys: Vec<ObjectKey> = (0..2).filter_map(|index| list.key_at(index)).collect();
    assert_eq!(keys.len(), 2);
    for key in &keys {
        run(kd_ui_dioxus::checks::toggle(&mut ui, &*list, key.clone()));
    }
    // The popup is asked for before the core answered: it waits for the two checks.
    run(kd_ui_dioxus::group::run(
        &mut ui,
        &*list,
        kd_ui_dioxus::actions::ObjectAction::Delete,
    ));
    assert_eq!(live.cluster.writes(), Vec::new());
    let deadline = Instant::now() + STEP;
    while ui.protected.group.wanted.is_some() {
        assert!(Instant::now() < deadline, "the checks were never applied");
        run(
            kd_ui_dioxus::group::reconcile(&mut ui, &*host.pods().load())
                .into_iter()
                .collect(),
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(fold_until(host, &mut data, |data| {
        data.protected.group.confirmation.is_some()
    }));
    let popup = data
        .protected
        .group
        .confirmation
        .clone()
        .expect("the popup");
    assert_eq!(popup.objects.len(), 2);
    let html = render(host, &data, ui.clone());
    for key in &keys {
        assert!(html.contains(&key.name), "{} is on screen", key.name);
    }
    assert!(
        live.cluster.writes().is_empty(),
        "nothing before the button"
    );

    let command = press_after_guard(&mut ui, &data);
    assert_eq!(
        command,
        Command::ConfirmGroupAction {
            request: popup.request
        }
    );
    send(host, command);
    assert!(fold_until(host, &mut data, |data| {
        data.protected.group.report.is_some() || data.protected.group.confirmation.is_none()
    }));
    let writes = live.cluster.writes();
    assert_eq!(writes.len(), 2, "one request per object: {writes:?}");
    for object in &popup.objects {
        let path = format!(
            "/api/v1/namespaces/{}/pods/{}",
            object.namespace.as_deref().unwrap_or_default(),
            object.name
        );
        let write = writes
            .iter()
            .find(|write| write.path == path)
            .expect("its own path");
        assert_eq!(write.method, "DELETE");
        assert!(write.body.contains(&object.uid), "with its uid");
    }
    // Everything accepted: the popup closes with one toast, the host unchecks the rows.
    let notice = data.protected.notice.clone().expect("a toast");
    assert!(
        matches!(
            &notice,
            ProtectedNotice::Toast {
                toast: Toast::Group { count: 2, .. },
                ..
            }
        ),
        "{notice:?}"
    );
    reconcile_popup(&mut ui.protected, &data.protected, Instant::now());
    assert_eq!(ui.protected.popup.request, None);
    let deadline = Instant::now() + STEP;
    while !host.pods().load().checks.keys.is_empty() {
        assert!(Instant::now() < deadline, "the rows stay checked");
        std::thread::sleep(Duration::from_millis(10));
    }
}
