//! The Helm releases of a real cluster, with the real `helm` (3, then 4: one job each): the
//! list, the history and the content of a release, an upgrade simulated then run, one that
//! fails and comes back, a roll back, and the places a chart comes from.
//!
//! Between the app and `helm` stands a script that writes down every argument: the values go
//! by the standard input and nowhere else.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=helm` after `tests/kind/it.sh up` (see `kind_support`).
//! The releases are installed by the test, with the `helm` of the `PATH`.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};

use crate::kind_support::drive::{
    LONG, Session, field, image, resource, secret_value, until, wants,
};
use crate::kind_support::{CONTEXT, admin_kubeconfig, repo_root};
use kd_api::helm::{columns, release_key, releases};
use kd_api::helm_change::{
    ChangeGoal, ChangeProblem, ChangeStep, ChangeView, ChartSource, HelmProgram, KeptChart,
    OperationState, ReleaseOperation,
};
use kd_api::{Command, Event, ObjectKey, ProtectedAction};

/// The passwords given to the charts.
const FIRST: &str = "kd-it-witness-helm-first-4d1f";
const SECOND: &str = "kd-it-witness-helm-second-8a26";

/// The `helm` of the runner, as the app finds it: through a script that keeps its arguments.
struct Tool {
    folder: tempfile::TempDir,
}

impl Tool {
    fn new() -> Tool {
        let folder = tempfile::tempdir().expect("a folder");
        let real = std::env::split_paths(&std::env::var_os("PATH").expect("a PATH"))
            .map(|place| place.join("helm"))
            .find(|program| program.is_file())
            .expect("helm is on the PATH");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            folder.path().join("asked").display(),
            real.display()
        );
        let program = folder.path().join("helm");
        std::fs::write(&program, script).expect("the script");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("its rights");
        Tool { folder }
    }

    /// Every command line the app gave to `helm`.
    fn asked(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("asked")).unwrap_or_default()
    }
}

/// `helm` run by the test itself, with `home` as its home; its stdout.
fn helm(home: &Path, args: &[&str], input: &str) -> String {
    let mut child = Process::new("helm")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("a PATH"))
        .env("HOME", home)
        .env("KUBECONFIG", admin_kubeconfig())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("helm starts");
    let mut stdin = child.stdin.take().expect("its stdin");
    // A command that reads nothing may be gone already.
    let _ = stdin.write_all(input.as_bytes());
    drop(stdin);
    let output = child.wait_with_output().expect("helm ends");
    assert!(
        output.status.success(),
        "helm {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn chart() -> PathBuf {
    repo_root()
        .join("tests/kind/charts/web")
        .canonicalize()
        .expect("the chart")
}

fn values(password: &str, greeting: &str, replicas: u32, hook: &str) -> String {
    let image = image();
    format!(
        "greeting: {greeting}\nhook: {hook}\nimage: {image}\npassword: {password}\nreplicas: \
         {replicas}\n"
    )
}

/// Installs the chart as `name` in its own namespace.
fn install(namespace: &str, name: &str, values: &str) -> ObjectKey {
    let home = tempfile::tempdir().expect("a home");
    let chart = chart().display().to_string();
    let context = format!("--kube-context={CONTEXT}");
    let namespaced = format!("--namespace={namespace}");
    let args = [
        "install",
        name,
        &chart,
        &context,
        &namespaced,
        "--create-namespace",
        "--values=-",
    ];
    helm(home.path(), &args, values);
    release_key(namespace, name)
}

/// The numbers and the statuses `helm history` gives, the oldest first.
fn history(release: &ObjectKey) -> Vec<(u64, String)> {
    let home = tempfile::tempdir().expect("a home");
    let context = format!("--kube-context={CONTEXT}");
    let namespace = release.namespace.as_deref().expect("a namespace");
    let namespaced = format!("--namespace={namespace}");
    let args = [
        "history",
        &release.name,
        &context,
        &namespaced,
        "--output=json",
    ];
    let said = helm(home.path(), &args, "");
    let read: serde_json::Value = serde_json::from_str(&said).expect("JSON");
    let revisions = read.as_array().expect("a list");
    revisions
        .iter()
        .map(|revision| {
            let status = revision["status"].as_str().expect("a status");
            let number = revision["revision"].as_u64().expect("a number");
            (number, status.to_string())
        })
        .collect()
}

fn statuses(found: &[(u64, String)]) -> Vec<(u64, &str)> {
    found
        .iter()
        .map(|(number, status)| (*number, status.as_str()))
        .collect()
}

/// The change being prepared, once nothing is read or simulated any more.
fn settled(session: &Session) -> ChangeView {
    let changes = session.host.releases();
    until("the change to settle", LONG, || {
        changes.view().filter(|view| !view.works())
    })
}

/// The change `view` once its simulation answered; fails with the reason otherwise.
fn reviewed(session: &Session) -> ChangeView {
    let view = settled(session);
    match &view.step {
        ChangeStep::Reviewed(_) => {}
        ChangeStep::Editing {
            problem: Some(ChangeProblem::Said(Some(said))),
        } => panic!("helm said: {}", said.expose()),
        step => panic!("not reviewed: {step:?}"),
    }
    view
}

/// The operation of `release` once `helm` ended.
fn ended(session: &Session, release: &ObjectKey) -> ReleaseOperation {
    let changes = session.host.releases();
    until("the end of helm", LONG, || {
        changes.operation(release).filter(|now| !now.runs())
    })
}

/// Fails with what `helm` said unless the operation went well.
fn assert_done(operation: &ReleaseOperation) {
    if let OperationState::Failed {
        problem: ChangeProblem::Said(Some(said)),
        ..
    } = &operation.state
    {
        panic!("helm said: {}", said.expose());
    }
    assert_eq!(operation.state, OperationState::Done);
}

fn upgrade(release: &ObjectKey, view: &ChangeView) -> ProtectedAction {
    ProtectedAction::UpgradeRelease {
        release: release.clone(),
        change: view.id,
        revert: false,
    }
}

/// Presses the button of the popup `request`: `helm` starts.
fn press(session: &mut Session, request: u64) {
    let answer = session.press(request);
    assert!(
        matches!(answer, Event::ReleaseChanging { .. }),
        "{answer:?}"
    );
}

#[test]
fn a_release_is_read_upgraded_and_rolled_back() {
    if !wants("a_release_is_read_upgraded_and_rolled_back", "helm") {
        return;
    }
    let namespace = "kd-it-helm";
    let web = install(namespace, "web", &values(FIRST, "one", 1, "none"));
    let tool = Tool::new();
    let mut session = Session::with(&admin_kubeconfig(), Some(tool.folder.path()));
    let changes = session.host.releases();

    // The list and the history.
    session.open_kind(releases());
    session.wait_cell(&web, columns::STATUS, "deployed");
    session.wait_cell(&web, columns::REVISION, "1");
    let held = session.detail(&web, "the history", |view| {
        let summary = resource(view)?.release.clone()?;
        (summary.history.len() == 1).then_some(summary)
    });
    assert_eq!((held.history[0].revision, held.more), (1, 0));
    assert_eq!(held.history[0].status, "deployed");

    // The content of the revision.
    session.send(Command::ReadRelease {
        release: web.clone(),
        revision: 1,
    });
    let shown = session.next("the content", LONG, |event| {
        matches!(
            event,
            Event::ReleaseShown { .. } | Event::ReleaseFailed { .. }
        )
    });
    let Event::ReleaseShown { content, .. } = shown else {
        panic!("{shown:?}");
    };
    let read = content.chart.as_ref().expect("its chart");
    assert_eq!(
        (
            read.name.as_str(),
            read.version.as_str(),
            read.app_version.as_deref()
        ),
        ("kd-it-web", "1.0.0", Some("1.0"))
    );
    let text = |value: &Option<kd_api::RevealedValue>| {
        value
            .as_ref()
            .map(|value| value.expose().to_string())
            .unwrap_or_default()
    };
    assert_eq!(
        text(&content.user_values),
        values(FIRST, "one", 1, "none"),
        "as `helm get values` writes them"
    );
    assert!(text(&content.all_values).contains("hook: none"));
    assert_eq!(text(&content.notes).trim(), "web says one.");
    let mut kinds: Vec<&str> = content.objects.iter().map(|o| o.kind.as_str()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["ConfigMap", "Deployment", "Secret"]);

    // The editor starts from the values given at the install.
    changes.look();
    until("helm", LONG, || {
        (changes.program() == HelmProgram::Found).then_some(())
    });
    changes.edit(&web, 1);
    let view = settled(&session);
    let base = view.base.clone().expect("the last revision");
    assert_eq!(base.values.expose(), values(FIRST, "one", 1, "none"));
    assert_eq!(base.kept, KeptChart::Whole);
    assert_eq!(base.chart.version, "1.0.0");

    // The simulation: the three objects change, no password shows, nothing is sent.
    changes.check(values(SECOND, "two", 2, "none"), ChartSource::Kept);
    let view = reviewed(&session);
    let review = view.review().expect("a review");
    let counts = review.counts();
    assert_eq!((counts.added, counts.changed, counts.removed), (0, 3, 0));
    assert!(review.hooks.is_empty() && !review.flux);
    for change in review
        .objects
        .iter()
        .flat_map(|object| &object.fields)
        .chain(&review.values)
    {
        for side in [&change.before, &change.after].into_iter().flatten() {
            assert!(
                !side.contains(FIRST) && !side.contains(SECOND),
                "a password at {}",
                change.path
            );
        }
    }
    let replicas = review
        .objects
        .iter()
        .filter(|object| object.object.kind == "Deployment")
        .flat_map(|object| &object.fields)
        .find(|change| change.path.ends_with("replicas"))
        .expect("the replicas change");
    assert_eq!(
        (replicas.before.as_deref(), replicas.after.as_deref()),
        (Some("1"), Some("2"))
    );
    assert_eq!(field(namespace, "configmap/web", "{.data.greeting}"), "one");
    assert_eq!(statuses(&history(&web)), [(1, "deployed")]);

    // Its popup, then the upgrade.
    let facts = changes.prepared(view.id).expect("what the popup says");
    assert_eq!((facts.from, facts.to, facts.counts.changed), (1, 2, 3));
    let request = session.popup(upgrade(&web, &view), |_| true);
    press(&mut session, request.request);
    let done = ended(&session, &web);
    assert_done(&done);
    assert_eq!((done.goal, done.from, done.to), (ChangeGoal::Upgrade, 1, 2));
    assert_eq!(field(namespace, "configmap/web", "{.data.greeting}"), "two");
    assert_eq!(field(namespace, "deployment/web", "{.spec.replicas}"), "2");
    assert_eq!(secret_value(namespace, "web", "password"), SECOND);
    assert_eq!(
        statuses(&history(&web)),
        [(1, "superseded"), (2, "deployed")]
    );
    session.wait_cell(&web, columns::REVISION, "2");
    session.follow(&web, "the second revision", |view| {
        let summary = resource(view)?.release.as_ref()?;
        (summary.latest()?.revision == 2 && summary.history.len() == 2).then_some(())
    });
    changes.close(done.id);

    // Back to the first one.
    changes.compare(&web, 2, 1);
    let view = reviewed(&session);
    assert_eq!(view.goal, ChangeGoal::Rollback { to: 1 });
    assert_eq!(view.review().expect("a review").counts().changed, 3);
    let back = ProtectedAction::RollBackRelease {
        release: web.clone(),
        change: view.id,
        revision: 1,
    };
    let request = session.popup(back, |_| true);
    press(&mut session, request.request);
    let done = ended(&session, &web);
    assert_done(&done);
    assert_eq!(done.to, 3);
    assert_eq!(field(namespace, "configmap/web", "{.data.greeting}"), "one");
    assert_eq!(secret_value(namespace, "web", "password"), FIRST);
    assert_eq!(
        statuses(&history(&web)),
        [(1, "superseded"), (2, "superseded"), (3, "deployed")]
    );
    session.wait_cell(&web, columns::REVISION, "3");

    // The values: by the standard input, and nowhere else.
    let asked = tool.asked();
    let changing: Vec<&str> = asked
        .lines()
        .filter(|line| line.starts_with("upgrade") || line.starts_with("rollback"))
        .collect();
    assert_eq!(changing.len(), 3, "{asked}");
    assert!(changing[0].ends_with("--dry-run=server"), "{asked}");
    assert!(changing.iter().all(|line| {
        line.contains(&format!("--kube-context={CONTEXT}"))
            && line.contains(&format!("--namespace={namespace}"))
    }));
    assert!(changing[1].contains(" --values=- "), "{asked}");
    assert!(!asked.contains(FIRST) && !asked.contains(SECOND));
    session.end(&[FIRST, SECOND]);
}

#[test]
fn an_upgrade_that_fails_stays_or_comes_back() {
    if !wants("an_upgrade_that_fails_stays_or_comes_back", "helm") {
        return;
    }
    let namespace = "kd-it-helm-fails";
    let web = install(namespace, "web", &values(FIRST, "one", 1, "none"));
    let mut session = Session::start();
    let changes = session.host.releases();
    let prepare = |session: &Session, from: u32| {
        changes.edit(&web, from);
        settled(session);
        changes.check(values(FIRST, "two", 1, "fail"), ChartSource::Kept);
        reviewed(session)
    };

    // The box not ticked: the failed revision stays, and says why.
    let view = prepare(&session, 1);
    let hooks = &view.review().expect("a review").hooks;
    assert_eq!(hooks.len(), 1);
    assert_eq!(
        (
            hooks[0].kind.as_str(),
            hooks[0].name.as_str(),
            hooks[0].before
        ),
        ("Job", "web-before", true)
    );
    let request = session.popup(upgrade(&web, &view), |_| true);
    press(&mut session, request.request);
    let failed = ended(&session, &web);
    let OperationState::Failed {
        problem: ChangeProblem::Said(Some(said)),
        reverted: false,
    } = &failed.state
    else {
        panic!("{failed:?}");
    };
    assert!(said.expose().contains("web-before") || said.expose().contains("hook"));
    changes.close(failed.id);
    assert_eq!(statuses(&history(&web)), [(1, "deployed"), (2, "failed")]);
    assert_eq!(field(namespace, "configmap/web", "{.data.greeting}"), "one");

    // From there, back to the one that worked.
    changes.compare(&web, 2, 1);
    let view = reviewed(&session);
    let back = ProtectedAction::RollBackRelease {
        release: web.clone(),
        change: view.id,
        revision: 1,
    };
    let request = session.popup(back, |_| true);
    press(&mut session, request.request);
    let done = ended(&session, &web);
    assert_done(&done);
    changes.close(done.id);

    // The box ticked: Helm puts the revision before back by itself.
    let view = prepare(&session, 3);
    let request = session.popup(upgrade(&web, &view), |_| true);
    let request = session.tick(request.request, true);
    assert_eq!(request.action.option(), Some(true));
    press(&mut session, request.request);
    let failed = ended(&session, &web);
    assert!(
        matches!(failed.state, OperationState::Failed { reverted: true, .. }),
        "{failed:?}"
    );
    let after = history(&web);
    let last: Vec<(u64, &str)> = statuses(&after).split_off(after.len() - 2);
    assert_eq!(last, [(4, "failed"), (5, "deployed")]);
    session.end(&[FIRST]);
}

/// Serves the files of `folder` on this computer; its address.
fn serve(folder: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut asked = Vec::new();
            let mut part = [0; 1024];
            while !asked.windows(4).any(|end| end == b"\r\n\r\n") {
                match stream.read(&mut part) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => asked.extend_from_slice(&part[..read]),
                }
            }
            let asked = String::from_utf8_lossy(&asked).into_owned();
            let name = asked.split(' ').nth(1).unwrap_or("/").trim_matches('/');
            let found = (!name.contains('/'))
                .then(|| std::fs::read(folder.join(name)).ok())
                .flatten();
            let status = if found.is_some() {
                "200 OK"
            } else {
                "404 Not Found"
            };
            let body = found.unwrap_or_default();
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    address
}

/// Copies the chart in `folder` at another version.
fn chart_at(folder: &Path, version: &str) -> PathBuf {
    let copy = folder.join(version);
    std::fs::create_dir_all(copy.join("templates")).expect("a folder");
    let from = chart();
    for name in [
        "values.yaml",
        "templates/objects.yaml",
        "templates/NOTES.txt",
    ] {
        std::fs::copy(from.join(name), copy.join(name)).expect("a copy");
    }
    let about = std::fs::read_to_string(from.join("Chart.yaml")).expect("the chart");
    let about = about.replace("version: 1.0.0", &format!("version: {version}"));
    std::fs::write(copy.join("Chart.yaml"), about).expect("its version");
    copy
}

#[test]
fn a_chart_comes_from_a_folder_a_repository_or_an_address() {
    if !wants(
        "a_chart_comes_from_a_folder_a_repository_or_an_address",
        "helm",
    ) {
        return;
    }
    let namespace = "kd-it-helm-charts";
    let web = install(namespace, "web", &values(FIRST, "one", 1, "none"));
    let mut session = Session::start();
    let changes = session.host.releases();
    let charts = tempfile::tempdir().expect("a folder");
    let repository = charts.path().join("repository");
    std::fs::create_dir_all(&repository).expect("a folder");
    let destination = format!("--destination={}", repository.display());
    for version in ["1.1.0", "1.2.0"] {
        let folder = chart_at(charts.path(), version);
        let folder = folder.display().to_string();
        helm(&session.home(), &["package", &folder, &destination], "");
    }
    helm(
        &session.home(),
        &["repo", "index", &repository.display().to_string()],
        "",
    );
    let address = serve(repository);

    // No repository is known yet: an empty list, not a failure.
    changes.edit(&web, 1);
    settled(&session);
    let read = |update: bool| {
        changes.read_versions(update);
        let read = until("the versions", LONG, || {
            Some(changes.versions()).filter(|versions| !versions.reads)
        });
        assert_eq!(read.problem, None);
        let found = read.found.expect("a list");
        found
            .iter()
            .map(|version| (version.chart.clone(), version.version.clone()))
            .collect::<Vec<_>>()
    };
    assert!(read(false).is_empty());
    helm(&session.home(), &["repo", "add", "local", &address], "");
    let named = |version: &str| ("local/kd-it-web".to_string(), version.to_string());
    assert_eq!(read(true), [named("1.2.0"), named("1.1.0")]);

    // Each place in turn, the same page: only the last one is sent.
    let wanted = values(FIRST, "two", 1, "none");
    let sources = [
        (
            ChartSource::Repository {
                chart: "local/kd-it-web".to_string(),
                version: "1.1.0".to_string(),
            },
            "1.1.0",
        ),
        (
            ChartSource::Address {
                reference: address.clone(),
                version: String::new(),
            },
            "1.2.0",
        ),
        (ChartSource::Local(charts.path().join("1.1.0")), "1.1.0"),
    ];
    let mut last = None;
    for (source, version) in sources {
        changes.back();
        changes.check(wanted.clone(), source);
        let view = reviewed(&session);
        let review = view.review().expect("a review");
        assert_eq!(review.chart_before.version, "1.0.0");
        assert_eq!(review.chart_after.version, version);
        last = Some(view);
    }
    let view = last.expect("a change");
    let request = session.popup(upgrade(&web, &view), |_| true);
    press(&mut session, request.request);
    assert_done(&ended(&session, &web));
    assert_eq!(field(namespace, "configmap/web", "{.data.greeting}"), "two");
    session.end(&[FIRST]);
}
