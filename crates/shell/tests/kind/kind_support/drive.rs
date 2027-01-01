//! A live host driven as the app drives it, for the tests that act on a real cluster: the
//! commands of the UI, the events it waits for, the popups and their button.
//!
//! These tests need more than the fixtures of `tests/kind/it.sh load`, often an operator
//! (`tests/kind/tools.sh`): each one says which with [`wants`], and runs only when
//! `KD_IT_TOOLS` names it. The workflow `real-cluster.yml` gives each its own cluster.
//!
//! A test makes what it needs in its own namespace with `kubectl`, acts through the public
//! API of kd-shell, and looks at what the cluster became with `kubectl` again: what the app
//! shows is never the only proof.

use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;

use kd_api::compliance::ComplianceReport;
use kd_api::detail::{DetailSummary, DetailView};
use kd_api::resources::{GenericRow, KindStatus, ResourceSummary};
use kd_api::scaling::{Scaling, ScalingState};
use kd_api::scans::{ScansReport, WorkloadScans};
use kd_api::{Code, ConfirmationRequest, EventMessage, ProtectedAction, ResourceId};

use super::*;

/// The longest wait for the work of an operator, the download of its images left out.
pub const LONG: Duration = Duration::from_secs(300);

/// How long an open detail may stay the same before it is opened again.
const REOPEN: Duration = Duration::from_secs(3);

/// Whether the tests that need `tool` run; prints why not.
pub fn wants(test: &str, tool: &str) -> bool {
    if !super::enabled(test) {
        return false;
    }
    let tools = std::env::var("KD_IT_TOOLS").unwrap_or_default();
    if tools.split(',').any(|name| name == tool) {
        return true;
    }
    eprintln!("{test}: skipped (KD_IT_TOOLS does not name {tool})");
    false
}

/// Waits until `ready` gives something.
pub fn until<T>(what: &str, most: Duration, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + most;
    loop {
        if let Some(found) = ready() {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// `kubectl` with `text` on its stdin.
pub fn kubectl_with(args: &[&str], text: &str) {
    let mut child = Command::new("kubectl")
        .arg("--kubeconfig")
        .arg(admin_kubeconfig())
        .arg("--context")
        .arg(CONTEXT)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("kubectl starts");
    let mut input = child.stdin.take().expect("its stdin");
    input.write_all(text.as_bytes()).expect("kubectl reads");
    drop(input);
    let output = child.wait_with_output().expect("kubectl ends");
    assert!(
        output.status.success(),
        "kubectl {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Creates or changes the objects of `manifest`; `__IMAGE__` becomes [`image`].
pub fn apply(manifest: &str) {
    let manifest = manifest.replace("__IMAGE__", &image());
    kubectl_with(&["apply", "-f", "-"], &manifest);
}

/// Whether the cluster takes what `kubectl` sends; `args` are those of a `--dry-run=server`.
pub fn accepts(args: &[&str]) -> bool {
    Command::new("kubectl")
        .arg("--kubeconfig")
        .arg(admin_kubeconfig())
        .arg("--context")
        .arg(CONTEXT)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("kubectl starts")
        .status
        .success()
}

/// Creates the namespace of a test.
pub fn namespace(name: &str) {
    kubectl(&["create", "namespace", name]);
}

/// One field of an object, empty when it is absent.
pub fn field(namespace: &str, object: &str, path: &str) -> String {
    let output = format!("jsonpath={path}");
    let args = ["-n", namespace, "get", object, "-o", &output];
    kubectl(&[&args[..], &["--ignore-not-found"]].concat())
}

/// The value of one key of a Secret made by a test.
pub fn secret_value(namespace: &str, name: &str, key: &str) -> String {
    let output = format!("go-template={{{{index .data \"{key}\" | base64decode}}}}");
    kubectl(&["-n", namespace, "get", "secret", name, "-o", &output])
}

/// The image of the Pods of the tests, by its digest.
pub fn image() -> String {
    pin("BUSYBOX_IMAGE")
}

/// The pin `name` of `tests/kind/tools.env`.
pub fn pin(name: &str) -> String {
    let path = repo_root().join("tests/kind/tools.env");
    let pins = std::fs::read_to_string(path).expect("the pins");
    pins.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(known, _)| *known == name)
        .map(|(_, value)| value.to_string())
        .unwrap_or_else(|| panic!("no pin {name}"))
}

/// The kind of a resource of the cluster.
pub fn kind_of(group: &str, plural: &str) -> Kind {
    Kind::Resource(ResourceId::of(group, plural))
}

/// The key of an object of the generic browser.
pub fn object(group: &str, plural: &str, namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(kind_of(group, plural), namespace, name)
}

/// The key of a Deployment.
pub fn deployment(namespace: &str, name: &str) -> ObjectKey {
    object("apps", "deployments", namespace, name)
}

/// What the detail of an object of the generic browser says.
pub fn resource(view: &DetailView) -> Option<&ResourceSummary> {
    match &view.summary {
        DetailSummary::Resource(summary) => Some(summary),
        _ => None,
    }
}

/// The value of a field of the summary of a detail.
pub fn summary_field(view: &DetailView, label: &str) -> Option<String> {
    let fields = &resource(view)?.fields;
    let field = fields.iter().find(|field| field.label == label)?;
    Some(field.value.clone())
}

/// What an answer to a protected action looks like.
fn is_answer(event: &Event) -> bool {
    matches!(
        event,
        Event::ConfirmationRequired { .. }
            | Event::ConfirmationRejected { .. }
            | Event::ActionUnavailable { .. }
            | Event::WriteApplied { .. }
            | Event::WriteFailed { .. }
            | Event::DeleteRequested { .. }
            | Event::DeleteFailed { .. }
            | Event::ReleaseChanging { .. }
            | Event::FileSending { .. }
            | Event::ShellOpened { .. }
            | Event::ExecUnavailable { .. }
            | Event::ExecFailed { .. }
    )
}

/// The code of an action that did not go through.
pub fn code_of(answer: &Event) -> Code {
    match answer {
        Event::ActionUnavailable { code, .. } | Event::WriteFailed { code, .. } => *code,
        other => panic!("not refused: {other:?}"),
    }
}

/// Whether the popup about a rule says what its change does: only then can it be confirmed.
pub fn with_facts(popup: &ConfirmationRequest) -> bool {
    let facts = popup.write.as_ref();
    facts.is_some_and(|facts| facts.policy.is_some())
}

/// Fails unless the API server accepted the write.
pub fn assert_applied(answer: &Event) {
    assert!(matches!(answer, Event::WriteApplied { .. }), "{answer:?}");
}

/// A connected live host, and every event it sent.
pub struct Session {
    pub host: LiveHost,
    pub fixture: Fixture,
    seen: Vec<EventMessage>,
    /// The last detail shown.
    shown: Option<Box<DetailView>>,
}

impl Session {
    /// The host of the administrator of the cluster, connected.
    pub fn start() -> Session {
        Session::with(&admin_kubeconfig(), None)
    }

    /// The host of `kubeconfig`, connected. The programs it runs (`kubectl`, `helm`) are the
    /// ones of `first`, then those of the runner; their home is a folder of the test.
    pub fn with(kubeconfig: &Path, first: Option<&Path>) -> Session {
        let fixture = Fixture::new();
        let home = fixture.dir.path().join("home");
        std::fs::create_dir_all(&home).expect("a home");
        let mut config = fixture.config(kubeconfig);
        let mut path = std::env::var("PATH").expect("a PATH");
        if let Some(first) = first {
            path = format!("{}:{path}", first.display());
        }
        config.env = PluginEnv::Fixed(vec![
            ("PATH".to_string(), path),
            ("HOME".to_string(), home.display().to_string()),
        ]);
        config.tuning.usage_every = Some(Duration::from_secs(5));
        let host = LiveHost::start(config).expect("host starts");
        let kinds = host.kinds();
        wait_live(&host, |status| {
            status.connection.identity.is_confirmed() && kinds.load().discovered_at.is_some()
        });
        Session {
            host,
            fixture,
            seen: Vec::new(),
            shown: None,
        }
    }

    /// The home folder of the programs the host runs.
    pub fn home(&self) -> PathBuf {
        self.fixture.dir.path().join("home")
    }

    pub fn send(&self, command: HostCommand) {
        self.host
            .send(generation_of(&self.host.pods().load()), command)
            .expect("command sent");
    }

    /// The next event before `deadline`.
    fn event(&mut self, deadline: Instant) -> Option<Event> {
        let left = deadline.checked_duration_since(Instant::now())?;
        let message = self.host.events().recv_timeout(left)?;
        self.seen.push(message.clone());
        if let Event::DetailUpdated { detail } = &message.body {
            self.shown = Some(detail.clone());
        }
        Some(message.body)
    }

    /// The first event to come that is `wanted`.
    pub fn next(&mut self, what: &str, most: Duration, wanted: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + most;
        while let Some(event) = self.event(deadline) {
            if wanted(&event) {
                return event;
            }
        }
        panic!("timed out: {what}");
    }

    /// The first thing `pick`ed from the events to come that is as `wanted`. Without one, the
    /// last one says why.
    pub fn answer<T: std::fmt::Debug>(
        &mut self,
        what: &str,
        pick: impl Fn(Event) -> Option<T>,
        wanted: impl Fn(&T) -> bool,
    ) -> T {
        let deadline = Instant::now() + LONG;
        let mut last = None;
        while let Some(event) = self.event(deadline) {
            if let Some(found) = pick(event) {
                if wanted(&found) {
                    return found;
                }
                last = Some(found);
            }
        }
        panic!("timed out: {what}: {last:#?}");
    }

    /// Opens the detail of `key`; the road of its scale-up, once it is as `wanted`.
    pub fn scaling(
        &mut self,
        key: &ObjectKey,
        what: &str,
        wanted: impl Fn(&Scaling) -> bool,
    ) -> Box<Scaling> {
        self.send(HostCommand::CloseDetail);
        self.send(HostCommand::OpenDetail { key: key.clone() });
        let pick = |event| match event {
            Event::ScalingUpdated { object, state } if object == *key => Some(state),
            _ => None,
        };
        let state = self.answer(
            what,
            pick,
            |state| matches!(state, ScalingState::Read { scaling } if wanted(scaling)),
        );
        let ScalingState::Read { scaling } = state else {
            unreachable!("asked for above");
        };
        scaling
    }

    // ------------------------------------------------------------ the scans

    /// The page of the scans about `ns`, read again until it is as `wanted`: the reports are
    /// written a while after the objects they are about.
    pub fn scans_page(
        &mut self,
        ns: &str,
        wanted: impl Fn(&ScansReport) -> bool,
    ) -> Box<ScansReport> {
        let mut last = None;
        let deadline = Instant::now() + LONG;
        while Instant::now() < deadline {
            self.send(match last {
                None => HostCommand::AskScans {
                    namespaces: vec![ns.to_string()],
                },
                Some(_) => HostCommand::RefreshScans,
            });
            let pick = |event| match event {
                Event::ScansUpdated { report } => Some(report),
                _ => None,
            };
            let read = self.answer("the page of the scans", pick, |report| {
                !report.reading && !report.reading_whole && report.read_at.is_some()
            });
            if wanted(&read) {
                self.send(HostCommand::LeaveScans);
                return read;
            }
            last = Some(read);
            std::thread::sleep(REOPEN);
        }
        panic!("the page never was as it should: {last:#?}");
    }

    /// The page "Compliance" about `ns`, read again until it is as `wanted`.
    pub fn rules_page(
        &mut self,
        ns: &str,
        wanted: impl Fn(&ComplianceReport) -> bool,
    ) -> Box<ComplianceReport> {
        let mut last = None;
        let deadline = Instant::now() + LONG;
        while Instant::now() < deadline {
            self.send(match last {
                None => HostCommand::AskCompliance {
                    namespaces: vec![ns.to_string()],
                },
                Some(_) => HostCommand::RefreshCompliance,
            });
            let pick = |event| match event {
                Event::ComplianceUpdated { report } => Some(report),
                _ => None,
            };
            let read = self.answer("the page of the rules", pick, |report| {
                !report.reading && !report.reading_whole && report.read_at.is_some()
            });
            if wanted(&read) {
                self.send(HostCommand::LeaveCompliance);
                return read;
            }
            last = Some(read);
            std::thread::sleep(REOPEN);
        }
        panic!("the page never was as it should: {last:#?}");
    }

    /// The tab of the scans of `key`, read again until it is as `wanted`.
    pub fn scans_tab(
        &mut self,
        key: &ObjectKey,
        wanted: impl Fn(&WorkloadScans) -> bool,
    ) -> Box<WorkloadScans> {
        let mut last = None;
        let deadline = Instant::now() + LONG;
        while Instant::now() < deadline {
            self.send(match last {
                None => HostCommand::AskWorkloadScans {
                    key: Some(key.clone()),
                },
                Some(_) => HostCommand::RefreshWorkloadScans,
            });
            let pick = |event| match event {
                Event::WorkloadScansUpdated { scans } if scans.key == *key => Some(scans),
                _ => None,
            };
            let read = self.answer("the tab of the scans", pick, |scans| {
                !scans.reading && scans.read_at.is_some()
            });
            if wanted(&read) {
                self.send(HostCommand::AskWorkloadScans { key: None });
                return read;
            }
            last = Some(read);
            std::thread::sleep(REOPEN);
        }
        panic!("the tab of {key:?} never was as it should: {last:#?}");
    }

    // ------------------------------------------------------------ lists and details

    /// Opens the list of `id` and waits for its first rows.
    pub fn open_kind(&mut self, id: ResourceId) {
        let kinds = self.host.kinds();
        until("the kind is discovered", STEP, || {
            kinds.load().get(id).is_some().then_some(())
        });
        self.send(HostCommand::OpenKind { kind: id });
        let view = self.host.kind_view();
        until("the list", STEP, || {
            let view = view.load();
            let ready = view.kind == Some(id)
                && view.mode == kd_api::resources::KindMode::Watching
                && view.status == KindStatus::Ok;
            ready.then_some(())
        });
    }

    /// Waits until the open list has the row of `key`: a protected action needs the identity
    /// of its object, which the app takes from what it shows.
    pub fn wait_row(&self, key: &ObjectKey) {
        let list = self.host.kind_view();
        until(&format!("the row of {key:?}"), LONG, || {
            let view = list.load();
            let mut rows = view.table.window(0, view.table.row_count());
            rows.any(|row| row.key == *key && !row.deleted)
                .then_some(())
        });
    }

    /// Waits until a cell of the row of `key` in the open list says `value`.
    pub fn wait_cell(&self, key: &ObjectKey, column: &str, value: &str) {
        let list = self.host.kind_view();
        let cell = || {
            let view = list.load();
            let mut rows = view.table.window(0, view.table.row_count());
            let row: &GenericRow = rows.find(|row| row.key == *key && !row.deleted)?;
            let cell = row.cell_named(&view.columns, column)?;
            Some(match cell {
                kd_api::resources::CellValue::Text(text) => text.clone(),
                kd_api::resources::CellValue::Integer(number) => number.to_string(),
                other => format!("{other:?}"),
            })
        };
        let deadline = Instant::now() + LONG;
        while cell().as_deref() != Some(value) {
            assert!(
                Instant::now() < deadline,
                "{column} of {key:?}: {:?}, not {value}",
                cell()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The next detail of `key` before `deadline`.
    fn next_detail(&mut self, key: &ObjectKey, deadline: Instant) -> Option<Box<DetailView>> {
        loop {
            if let Event::DetailUpdated { detail } = self.event(deadline)?
                && detail.key == *key
            {
                return Some(detail);
            }
        }
    }

    /// Opens the detail of `key` until it shows what is `wanted`: opened again every few
    /// seconds, so what it shows is what the cluster says now.
    pub fn detail<T>(
        &mut self,
        key: &ObjectKey,
        what: &str,
        wanted: impl Fn(&DetailView) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + LONG;
        let mut last = None;
        while Instant::now() < deadline {
            self.send(HostCommand::CloseDetail);
            self.send(HostCommand::OpenDetail { key: key.clone() });
            let again = Instant::now() + REOPEN;
            while let Some(view) = self.next_detail(key, again) {
                if let Some(found) = wanted(&view) {
                    return found;
                }
                last = Some(view);
            }
        }
        panic!("timed out: {what}: {last:#?}");
    }

    /// Waits until the detail of `key`, already open, shows what is `wanted`: the app follows
    /// the object by itself.
    pub fn follow<T>(
        &mut self,
        key: &ObjectKey,
        what: &str,
        wanted: impl Fn(&DetailView) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + LONG;
        let mut last = self.shown.clone().filter(|view| view.key == *key);
        if let Some(found) = last.as_deref().and_then(&wanted) {
            return found;
        }
        while let Some(view) = self.next_detail(key, deadline) {
            if let Some(found) = wanted(&view) {
                return found;
            }
            last = Some(view);
        }
        panic!("the open detail never showed {what}: {last:#?}");
    }

    // ------------------------------------------------------------ popups

    /// The first answer to `action`: its popup, or why it has none.
    pub fn ask(&mut self, action: ProtectedAction) -> Event {
        self.send(HostCommand::RequestProtectedAction { action });
        self.next("an answer", STEP, is_answer)
    }

    /// The popup of `action`, once it is `ready`.
    pub fn popup(
        &mut self,
        action: ProtectedAction,
        ready: impl Fn(&ConfirmationRequest) -> bool,
    ) -> ConfirmationRequest {
        self.send(HostCommand::RequestProtectedAction { action });
        self.shown(ready)
    }

    /// The popup on screen, once it is `ready`: one that reads the object first comes twice.
    pub fn shown(&mut self, ready: impl Fn(&ConfirmationRequest) -> bool) -> ConfirmationRequest {
        loop {
            match self.next("the popup", STEP, is_answer) {
                Event::ConfirmationRequired { request } if ready(&request) => {
                    assert_eq!(request.context, CONTEXT);
                    return *request;
                }
                Event::ConfirmationRequired { .. } => {}
                other => panic!("no popup: {other:?}"),
            }
        }
    }

    /// Ticks (or not) the box of the popup `request`; the popup that comes after.
    pub fn tick(&mut self, request: u64, on: bool) -> ConfirmationRequest {
        self.send(HostCommand::ChangeProtectedOption { request, on });
        self.shown(|_| true)
    }

    /// Presses the button of the popup `request`.
    pub fn press(&mut self, request: u64) -> Event {
        self.send(HostCommand::ConfirmProtectedAction { request });
        self.next("the end of the action", STEP, is_answer)
    }

    /// Asks for `action`, whose popup reads nothing first, and presses its button.
    pub fn act(&mut self, action: ProtectedAction) {
        let request = self.popup(action, |_| true);
        assert_applied(&self.press(request.request));
    }

    /// Why `action` cannot be: at once, or after its popup read the object.
    pub fn refused(&mut self, action: ProtectedAction) -> Code {
        let mut answer = self.ask(action);
        if matches!(answer, Event::ConfirmationRequired { .. }) {
            answer = self.next("the refusal", LONG, is_answer);
        }
        code_of(&answer)
    }

    // ------------------------------------------------------------ the end

    /// Stops the host. None of `secrets` is in an event, the state, the files of the app or
    /// its logs, plain or in base64.
    pub fn end(self, secrets: &[&str]) {
        let Session {
            host,
            fixture,
            mut seen,
            ..
        } = self;
        seen.extend(host.events().drain());
        let mut said = format!("{:?}", host.status());
        for message in &seen {
            said.push_str(&format!("{message:?}"));
            said.push_str(&serde_json::to_string(message).unwrap_or_default());
        }
        host.shutdown().expect("host stops");
        let stored = fixture.stored_bytes();
        assert!(!stored.is_empty(), "the store was written");
        let logged = bytes_under(&[log_dir().to_path_buf()]);
        assert!(!logged.is_empty(), "the logs were written");
        for (what, bytes) in [
            ("an event", said.as_bytes()),
            ("the files of the app", &stored),
            ("the logs", &logged),
        ] {
            let text = String::from_utf8_lossy(bytes);
            for secret in secrets {
                let encoded = base64(secret.as_bytes());
                assert!(!text.contains(secret), "a value in {what}");
                assert!(
                    !text.contains(encoded.trim_end_matches('=')),
                    "a value in base64 in {what}"
                );
            }
        }
    }
}
