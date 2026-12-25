//! The changes of a Helm release from the page to `helm`, over a real `LiveHost`, the
//! in-process fake cluster of the kd-shell testkit and a `helm` that is a script of the test
//! (the real one never runs: it is looked for in the folder of the test).
//!
//! What the page keeps and what the host answers are followed as the app does
//! ([`release_changes::follow`], [`release_changes::tell`]): the popup is asked for what was
//! shown, the page gives its place back once `helm` starts, and the end is told.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kd_api::detail::DetailTab;
use kd_api::helm::release_key;
use kd_api::helm_change::{ChangeStep, HelmProgram};
use kd_api::{Command, ObjectKey};
use kd_catalog::release_changes::keys;
use kd_shell::Host;
use kd_shell::testkit::{InProcessCluster, Scenario, start_live_in_process};
use kd_ui_dioxus::fixture::detail_ui;
use kd_ui_dioxus::protected::Toast;
use kd_ui_dioxus::release_changes::{self, Ask, Wanted};
use kd_ui_dioxus::source::HostData;
use kd_ui_dioxus::state::UiState;

/// The longest wait of a step.
const STEP: Duration = Duration::from_secs(30);

const METADATA: &str = "application/json;as=PartialObjectMetadataList;g=meta.k8s.io;v=v1";

/// In the values the user types: in the stdin of `helm`, and nowhere else.
const TYPED: &str = "kd-typed-witness";

/// The script that stands for `helm`: it writes down what it is asked and gets.
const HELM: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
cd "${0%/*}/../helm" || exit 9
echo "$*" >> asked
case "$*" in
  version*) echo v3.19.2 ;;
  *--dry-run=server*) cat > simulated.values; cat simulated ;;
  upgrade*|rollback*) cat > "${1}.values"; echo "$*" > "$1"; echo '{}' ;;
esac
"#;

fn release() -> ObjectKey {
    release_key("shop", "web")
}

/// Standard base64, with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let byte = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
        let bits = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        for index in 0..4 {
            if index <= chunk.len() {
                let six = (bits >> (18 - 6 * index)) & 63;
                out.push(char::from(ALPHABET[six as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The release at `number`, as Helm writes it.
fn stored(number: u32, replicas: u32) -> String {
    format!(
        r#"{{"name":"web","namespace":"shop","version":{number},"info":{{"status":"deployed"}},
        "chart":{{"metadata":{{"apiVersion":"v2","name":"web","version":"4.2.1"}},
        "values":{{"replicas":1}},
        "templates":[{{"name":"templates/web.yaml","data":"{}"}}]}},
        "config":{{"replicas":{replicas}}},
        "manifest":"---\n# Source: web/templates/web.yaml\napiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\nspec:\n  replicas: {replicas}\n"}}"#,
        base64(b"kind: Deployment")
    )
}

/// Serves the two revisions of the release, and puts the script on the path of the host.
fn prepare(cluster: &InProcessCluster) -> PathBuf {
    let secrets = "/api/v1/namespaces/shop/secrets";
    let item = |number: u32, status: &str| {
        format!(
            r#"{{"kind":"PartialObjectMetadata","apiVersion":"meta.k8s.io/v1","metadata":{{
            "name":"sh.helm.release.v1.web.v{number}","namespace":"shop","uid":"uid-{number}",
            "resourceVersion":"{number}","creationTimestamp":"2026-03-01T10:00:00Z",
            "labels":{{"owner":"helm","name":"web","status":"{status}","version":"{number}"}}}}}}"#
        )
    };
    let list = format!(
        r#"{{"kind":"PartialObjectMetadataList","apiVersion":"meta.k8s.io/v1",
        "metadata":{{"resourceVersion":"100"}},"items":[{},{}]}}"#,
        item(1, "superseded"),
        item(2, "deployed")
    );
    cluster.serve(secrets, Some(METADATA), &list);
    for (number, replicas) in [(1, 9), (2, 3)] {
        let packed = base64(base64(stored(number, replicas).as_bytes()).as_bytes());
        let secret = format!(
            r#"{{"kind":"Secret","apiVersion":"v1","metadata":{{
            "name":"sh.helm.release.v1.web.v{number}","namespace":"shop","resourceVersion":"2"}},
            "type":"helm.sh/release.v1","data":{{"release":"{packed}"}}}}"#
        );
        let path = format!("{secrets}/sh.helm.release.v1.web.v{number}");
        cluster.serve(&path, None, &secret);
    }
    let root = cluster.dirs().config.parent().expect("the testkit folder");
    let (bin, room) = (root.join("bin"), root.join("helm"));
    for folder in [&bin, &room] {
        std::fs::create_dir_all(folder).expect("a folder");
    }
    std::fs::write(room.join("simulated"), stored(3, 6)).expect("a file");
    let helm = bin.join("helm");
    std::fs::write(&helm, HELM).expect("the script");
    std::fs::set_permissions(&helm, std::fs::Permissions::from_mode(0o755)).expect("mode 0755");
    room
}

/// The app without its window: the host, what it said, and the state of the page.
struct Page {
    host: Host,
    data: HostData,
    ui: UiState,
}

impl Page {
    fn send(&self, command: Command) {
        let generation = kd_shell::generation_of(&self.host.pods().load());
        self.host.send(generation, command).expect("command sent");
    }

    /// Wakes as the app does until `done` gives something.
    fn until<T>(&mut self, what: &str, done: impl Fn(&Page) -> Option<T>) -> T {
        let deadline = Instant::now() + STEP;
        loop {
            if let Some(message) = self.host.events().recv_timeout(Duration::from_millis(10)) {
                let context_gen = self.host.pods().load().context_gen;
                self.data.apply(message, context_gen);
            }
            self.follow();
            if let Some(found) = done(self) {
                return found;
            }
            assert!(Instant::now() < deadline, "{what} does not come");
        }
    }

    fn follow(&mut self) {
        let detail = self.data.detail.as_deref();
        release_changes::follow(&self.host.releases(), &mut self.ui, detail);
    }

    fn start(&mut self, wanted: Wanted) {
        let table = self.ui.active_table();
        release_changes::start(&mut self.ui, table, release(), wanted);
    }

    /// Asks for the popup of what is shown, confirms it, and waits for the end.
    fn confirm(&mut self) -> Toast {
        let command = release_changes::request(&self.ui).expect("what changes is shown");
        self.send(command);
        let request = self.until("the popup", |page| {
            page.data
                .protected
                .confirmation
                .as_ref()
                .map(|asked| asked.request)
        });
        self.send(Command::ConfirmProtectedAction { request });
        // The page gives its place back, and the popup closes.
        self.until("the start", |page| {
            let closed = page.data.protected.confirmation.is_none();
            (closed && release_changes::change(&page.ui).is_none()).then_some(())
        });
        let releases = self.host.releases();
        self.until("the end", |_| releases.running().is_empty().then_some(()));
        release_changes::tell(&releases, &mut self.ui).expect("the end is told")
    }
}

fn text(room: &Path, name: &str) -> String {
    std::fs::read_to_string(room.join(name)).unwrap_or_default()
}

#[test]
fn a_release_is_rolled_back_then_upgraded_from_its_page() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    let (first, cluster) = live.into_parts();
    first.shutdown().expect("the first host stops");
    let room = prepare(&cluster);
    let host = cluster
        .start_context(Scenario::Healthy.context(), None)
        .expect("the host starts again");
    assert!(host.wait_for(STEP, |status| {
        status.connection.state == kd_api::connection::ConnectionState::Connected
            && status.connection.identity.is_confirmed()
    }));
    let mut page = Page {
        host,
        data: HostData::default(),
        ui: detail_ui(release(), DetailTab::Overview),
    };
    page.send(Command::OpenDetail { key: release() });
    page.until("the history", |page| {
        release_changes::history(page.data.detail.as_deref(), &release()).map(|_| ())
    });
    page.until("helm", |page| {
        (page.host.releases().program() == HelmProgram::Found).then_some(())
    });

    // The roll back: the revision before, compared without `helm`.
    page.start(Wanted::Rollback { to: None });
    page.until("what changes", |page| release_changes::request(&page.ui));
    assert_eq!(text(&room, "asked"), "", "nothing ran yet");
    let Toast::Release { text: said, to, .. } = page.confirm() else {
        panic!("the toast of a release");
    };
    assert_eq!((said, to), (keys::TOAST_ROLLED_BACK, 1));
    let ran = text(&room, "rollback");
    assert!(ran.starts_with("rollback web 1 "), "{ran}");
    assert!(ran.contains("--namespace=shop"), "{ran}");

    // The upgrade: the text typed is what `helm` gets, twice, by its stdin.
    page.start(Wanted::Upgrade);
    page.until("the editor", |page| {
        release_changes::change(&page.ui)?.edits().then_some(())
    });
    let typed = format!("replicas: 6\npassword: {TYPED}\n");
    release_changes::input(&mut page.ui, typed.clone());
    release_changes::ask(&mut page.ui, Ask::Check);
    page.until("what changes", |page| {
        let view = release_changes::change(&page.ui)?.view.as_ref()?;
        assert!(
            !matches!(view.step, ChangeStep::Editing { problem: Some(_) }),
            "{:?}",
            view.step
        );
        release_changes::request(&page.ui)
    });
    assert_eq!(text(&room, "upgrade"), "", "only simulated");
    let Toast::Release { text: said, .. } = page.confirm() else {
        panic!("the toast of a release");
    };
    assert_eq!(said, keys::TOAST_UPGRADED);
    assert_eq!(text(&room, "simulated.values"), typed);
    assert_eq!(text(&room, "upgrade.values"), typed);
    assert!(!text(&room, "asked").contains(TYPED));
    page.host.shutdown().expect("the host stops");
}
