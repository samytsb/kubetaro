//! The rules of a lost forward (L8 of `docs/behaviour.md`) on the host alone: no process,
//! no clock and no cluster. kubectl is `apply`, the time is a number.

use kd_api::connection::IdentityStatus;
use kd_core::model::StateFixture;
use serde_json::json;

use super::*;
use crate::protected::ExecGate;

const CONTEXT: &str = "prod-eu";
const T0: UnixMillis = 1_000_000;

fn identity(user: &str) -> IdentityStatus {
    IdentityStatus::Confirmed {
        user: user.to_string(),
        groups: Vec::new(),
    }
}

fn gate<'a>(context: &'a str, identity: &'a IdentityStatus, connected: bool) -> Gate<'a> {
    Gate {
        connected,
        identity,
        context: Some(context),
        exec: ExecGate {
            kubectl_found: Some(true),
            path_source: None,
            kubeconfig: &[],
            settings: None,
        },
        delete: None,
        edit: None,
        write: None,
    }
}

/// A live watch of the Pods of `payments` behind the Service: name, uid, ready.
fn pods(pods: &[(&str, u8, bool)]) -> State {
    let pods: Vec<serde_json::Value> = pods
        .iter()
        .map(|(name, uid, ready)| {
            json!({
                "meta": {
                    "name": name, "namespace": "payments", "labels": {"app": "api"},
                    "uid": format!("{uid:08}-0000-0000-0000-000000000000"),
                },
                "phase": "Running",
                "conditions": [{
                    "condition_type": "Ready",
                    "status": if *ready { "True" } else { "False" },
                }],
            })
        })
        .collect();
    let fixture: StateFixture = serde_json::from_value(json!({
        "pods": pods,
        "freshness": [{"kind": "Pod", "freshness": {"state": "live"}}],
    }))
    .expect("fixture");
    fixture.into_state()
}

/// A host with one forward to the Service `api`, confirmed by `jane`, and its task.
struct Run {
    host: PortForwardHost,
    id: u64,
    target: ForwardTarget,
    jane: IdentityStatus,
}

impl Run {
    fn new() -> Self {
        let jane = identity("jane");
        let kind = ForwardKind::Service;
        let service = json!({"spec": {"selector": {"app": "api"}}});
        let mut host = PortForwardHost::new(SavedForwards::default());
        host.pending = Some((
            1,
            Pending {
                object: ObjectKey::namespaced(
                    kd_api::Kind::Resource(kd_api::ResourceId::of("", "services")),
                    "payments",
                    "api",
                ),
                kind,
                context: CONTEXT.to_string(),
                identity: "jane".to_string(),
                remote_port: None,
                local_port: None,
                ports: Some(vec![DeclaredPort {
                    port: 80,
                    name: None,
                    local: 8080,
                }]),
                pods: ForwardPods::of(kind, "payments", "api", &service),
            },
        ));
        let local = free_port().expect("a free port");
        let tasks = host.confirm(1, 80, local, &gate(CONTEXT, &jane, true));
        let [ForwardTask::Start { id, run: 1, target }] = tasks.as_slice() else {
            panic!("not started: {tasks:?}");
        };
        let (id, target) = (*id, target.clone());
        Run {
            host,
            id,
            target,
            jane,
        }
    }

    /// [`Run::new`], whose kubectl listens at [`T0`].
    fn active() -> Self {
        let mut run = Run::new();
        run.listens(1, T0);
        run
    }

    fn listens(&mut self, run: u32, now: UnixMillis) {
        let id = self.id;
        self.host.apply(ForwardInput::Active { id, run }, now);
    }

    fn fails(&mut self, run: u32, code: Code, now: UnixMillis) {
        let end = ForwardEnd::Failed {
            code,
            params: Params::new(),
            exit_code: Some(1),
            signal: None,
            stderr: vec!["the last line".to_string()],
        };
        let id = self.id;
        self.host.apply(ForwardInput::Ended { id, run, end }, now);
    }

    fn tick(&mut self, now: UnixMillis) -> Vec<ForwardTask> {
        self.tick_with(now, &State::default())
    }

    fn tick_with(&mut self, now: UnixMillis, state: &State) -> Vec<ForwardTask> {
        self.host.tick(now, &gate(CONTEXT, &self.jane, true), state)
    }

    fn start(&self, run: u32) -> Vec<ForwardTask> {
        vec![ForwardTask::Start {
            id: self.id,
            run,
            target: self.target.clone(),
        }]
    }

    fn drop_for(&self, code: Code) -> Vec<ForwardTask> {
        vec![ForwardTask::Drop {
            id: self.id,
            target: self.target.clone(),
            code,
        }]
    }

    fn state(&self) -> &ForwardState {
        &self.host.forwards()[0].state
    }

    /// Since when it reconnects, and the last reason.
    fn reconnecting(&self) -> (UnixMillis, Code) {
        match self.state() {
            ForwardState::Reconnecting { since, code, .. } => (*since, *code),
            other => panic!("not reconnecting: {other:?}"),
        }
    }

    /// The reason of its failure, and how long it tried.
    fn failed(&self) -> (Code, Option<i64>) {
        match self.state() {
            ForwardState::Failed {
                code, retried_for, ..
            } => (*code, *retried_for),
            other => panic!("not failed: {other:?}"),
        }
    }
}

/// Growing pauses, the same target each time, then an end with the last reason.
#[test]
fn a_lost_forward_runs_again_with_longer_pauses_then_gives_up() {
    let lost = Code::PortForwardLostConnection;
    let down = Code::PortForwardUnreachable;
    let mut run = Run::active();
    let mut now = T0 + 60_000;
    let since = now;
    run.fails(1, lost, now);
    let mut number = 1;
    for pause in [1, 2, 4, 8, 16, 30, 30] {
        let reason = if number == 1 { lost } else { down };
        assert_eq!(run.reconnecting(), (since, reason));
        assert!(run.tick(now + pause * 1_000 - 1).is_empty(), "{pause}");
        now += pause * 1_000;
        number += 1;
        assert_eq!(run.tick(now), run.start(number), "{pause}");
        // It runs: nothing else starts, and what the last run still says is dropped.
        assert!(run.tick(now + 5).is_empty());
        run.fails(number - 1, Code::PortForwardExited, now + 5);
        assert_eq!(run.reconnecting(), (since, reason));
        run.fails(number, down, now);
    }
    assert!(run.tick(since + 5 * 60_000 - 1).len() == 1);
    run.fails(number + 1, down, since + 5 * 60_000 - 1);
    assert!(run.tick(since + 5 * 60_000).is_empty());
    assert_eq!(run.failed(), (down, Some(5 * 60_000)));
    assert!(run.host.held.is_empty());
    assert!(run.tick(since + 10 * 60_000).is_empty());
}

/// An active forward that is lost again soon goes on with its outage; once it held for a
/// while, the next loss is a new one.
#[test]
fn an_outage_is_over_once_the_forward_holds() {
    let lost = Code::PortForwardLostConnection;
    let mut run = Run::active();
    run.fails(1, lost, T0 + 1_000);
    assert_eq!(run.tick(T0 + 2_000), run.start(2));
    run.listens(2, T0 + 3_000);
    assert_eq!(*run.state(), ForwardState::Active);
    run.fails(2, lost, T0 + 5_000);
    assert_eq!(run.reconnecting(), (T0 + 1_000, lost));
    assert!(run.tick(T0 + 6_999).is_empty());
    assert_eq!(run.tick(T0 + 7_000), run.start(3));
    run.listens(3, T0 + 8_000);
    assert!(run.tick(T0 + 18_000).is_empty());
    run.fails(3, lost, T0 + 20_000);
    assert_eq!(run.reconnecting(), (T0 + 20_000, lost));
    assert_eq!(run.tick(T0 + 21_000), run.start(4));
}

/// kubectl says nothing when its Pod dies: the watch does. The next run waits for a ready
/// Pod.
#[test]
fn a_rollout_is_seen_in_the_watched_pods() {
    let mut run = Run::active();
    let before = pods(&[("api-a", 1, true)]);
    let during = pods(&[("api-a", 1, true), ("api-b", 2, false)]);
    let gone = pods(&[("api-b", 2, false)]);
    let after = pods(&[("api-b", 2, true)]);
    assert!(run.tick_with(T0 + 16, &before).is_empty());
    assert!(run.tick_with(T0 + 5_000, &during).is_empty());
    // A list that is not live says nothing.
    assert!(run.tick_with(T0 + 6_500, &State::default()).is_empty());
    assert_eq!(
        run.tick_with(T0 + 8_000, &gone),
        run.drop_for(Code::PortForwardPodGone)
    );
    let since = T0 + 8_000;
    assert_eq!(run.reconnecting(), (since, Code::PortForwardPodGone));
    // The end of the killed run changes nothing.
    let (id, end) = (run.id, ForwardEnd::Stopped);
    run.host
        .apply(ForwardInput::Ended { id, run: 1, end }, since + 5);
    assert!(run.tick_with(since + 1_000, &gone).is_empty());
    assert_eq!(run.reconnecting(), (since, Code::PortForwardPodNotReady));
    assert_eq!(run.tick_with(since + 2_000, &after), run.start(2));
    run.listens(2, since + 2_500);
    assert_eq!(*run.state(), ForwardState::Active);
    assert!(run.tick_with(since + 4_000, &after).is_empty());
}

/// The Pods are looked at again at once after the clock was set back.
#[test]
fn a_clock_set_back_does_not_hold_the_look_at_the_pods() {
    let mut run = Run::active();
    let before = pods(&[("api-a", 1, true)]);
    for at in [T0 + 16, T0 + 5_000] {
        assert!(run.tick_with(at, &before).is_empty());
    }
    assert_eq!(
        run.tick_with(T0 - 3_600_000, &pods(&[("api-b", 2, true)])),
        run.drop_for(Code::PortForwardPodGone)
    );
}

/// The pauses of an outage go back with the clock.
#[test]
fn a_clock_set_back_does_not_hold_the_next_run() {
    let mut run = Run::active();
    let _ = run.tick(T0 + 60_000);
    run.fails(1, Code::PortForwardLostConnection, T0 + 60_000);
    assert!(run.tick(T0 + 60_000).is_empty());
    let back = T0 - 3_600_000;
    assert!(run.tick(back).is_empty());
    assert!(run.tick(back + 999).is_empty());
    assert_eq!(run.tick(back + 1_000), run.start(2));
}

/// Nothing runs for another context or identity than the confirmed ones, nor while the
/// app is not connected; that time does not count.
#[test]
fn a_reconnection_repeats_only_what_was_confirmed() {
    let lost = Code::PortForwardLostConnection;
    let changed = (Code::PortForwardChanged, Some(5_000));
    let state = State::default();

    let mut run = Run::active();
    run.fails(1, lost, T0);
    let gate_of = |context| gate(context, &run.jane, true);
    assert!(
        run.host
            .tick(T0 + 5_000, &gate_of("other"), &state)
            .is_empty()
    );
    assert_eq!(run.failed(), changed);

    let mut run = Run::active();
    run.fails(1, lost, T0);
    let john = identity("john");
    let tasks = run
        .host
        .tick(T0 + 5_000, &gate(CONTEXT, &john, true), &state);
    assert!(tasks.is_empty());
    assert_eq!(run.failed(), changed);

    // A new session of the same host, signed in as somebody else.
    let mut run = Run::active();
    run.fails(1, lost, T0);
    let user = Some("john".to_string());
    run.host.apply(ForwardInput::SignedIn { user }, T0 + 10);
    assert!(run.tick(T0 + 5_000).is_empty());
    assert_eq!(run.failed(), changed);

    // Ten minutes without a connection, then it goes on.
    let mut run = Run::active();
    run.fails(1, lost, T0);
    assert!(run.tick(T0).is_empty());
    let offline = gate(CONTEXT, &run.jane, false);
    assert!(run.host.tick(T0 + 600_000, &offline, &state).is_empty());
    assert_eq!(run.reconnecting(), (T0, lost));
    assert!(run.tick(T0 + 600_999).is_empty());
    assert_eq!(run.tick(T0 + 601_000), run.start(2));
}

/// After a sleep every connection is made again at once; the sleep does not count.
#[test]
fn a_wake_makes_the_connections_again() {
    let woke = Code::PortForwardWokeUp;
    let mut run = Run::active();
    assert!(run.tick(T0 + 20_000).is_empty());
    let now = T0 + 3_600_000;
    assert_eq!(run.host.woke(now), run.drop_for(woke));
    let offline = gate(CONTEXT, &run.jane, false);
    assert!(run.host.tick(now, &offline, &State::default()).is_empty());
    assert_eq!(run.reconnecting(), (now, woke));
    assert_eq!(run.tick(now + 1_000), run.start(2));

    // One that never listened is left alone: its own end says why.
    let mut starting = Run::new();
    assert!(starting.host.woke(now).is_empty());
    assert_eq!(*starting.state(), ForwardState::Starting);
}

/// What ends at once, and "Arrêter".
#[test]
fn some_failures_and_a_stop_end_the_retries() {
    // The first run: as before, no retry.
    let mut run = Run::new();
    run.fails(1, Code::PortForwardLostConnection, T0);
    assert_eq!(run.failed(), (Code::PortForwardLostConnection, None));
    assert!(run.tick(T0 + 60_000).is_empty());

    // The local port was taken meanwhile: said, never changed.
    let mut run = Run::active();
    run.fails(1, Code::PortForwardLostConnection, T0);
    assert_eq!(run.tick(T0 + 1_000), run.start(2));
    run.fails(2, Code::PortForwardLocalPortBusy, T0 + 1_100);
    assert_eq!(run.failed(), (Code::PortForwardLocalPortBusy, Some(1_100)));

    // A sign-in is tried once more, late.
    let mut run = Run::active();
    run.fails(1, Code::PortForwardSignIn, T0);
    assert!(run.tick(T0 + 29_999).is_empty());
    assert_eq!(run.tick(T0 + 30_000), run.start(2));
    run.fails(2, Code::PortForwardSignIn, T0 + 30_000);
    assert_eq!(run.failed(), (Code::PortForwardSignIn, Some(30_000)));

    // An object is given some time to be made again.
    let gone = Code::PortForwardTargetGone;
    let mut run = Run::active();
    run.fails(1, gone, T0);
    for (number, now) in [(2, 1_000), (3, 3_000), (4, 7_000)] {
        assert_eq!(run.tick(T0 + now), run.start(number));
        run.fails(number, gone, T0 + now);
        assert_eq!(run.reconnecting(), (T0, gone));
    }
    assert_eq!(run.tick(T0 + 15_000), run.start(5));
    run.fails(5, gone, T0 + 15_000);
    assert_eq!(run.failed(), (gone, Some(15_000)));

    // "Arrêter" between two runs.
    let mut run = Run::active();
    run.fails(1, Code::PortForwardLostConnection, T0);
    let (id, target) = (run.id, run.target.clone());
    assert_eq!(run.host.stop(id), vec![ForwardTask::Stop { id, target }]);
    assert_eq!(*run.state(), ForwardState::Stopped);
    assert!(run.tick(T0 + 60_000).is_empty());
}

// ---------------------------------------------------------------- those used before

/// The kinds of a cluster not read yet.
fn no_kinds() -> KindHost {
    let channels = kd_core::engine::EngineChannels::new(8);
    KindHost::new(&channels, kd_api::KindList::default(), true)
}

/// The names of the list, `gone` after one whose object was not found.
fn saved(host: &PortForwardHost) -> Vec<String> {
    host.saved()
        .iter()
        .map(|line| {
            let gone = if line.gone { " gone" } else { "" };
            format!("{}{gone}", line.target.object.name)
        })
        .collect()
}

/// It enters the list when it listens, with its Service and never the Pod behind it; one
/// that never listened does not, and a reconnection does not bring it back.
#[test]
fn a_forward_enters_the_list_the_first_time_it_listens() {
    let mut run = Run::new();
    run.fails(1, Code::PortForwardExited, T0);
    assert!(run.host.saved().is_empty(), "it never listened");

    let mut run = Run::new();
    assert!(run.host.saved().is_empty(), "not yet");
    run.listens(1, T0);
    let lines = run.host.saved();
    let [line] = lines.as_slice() else {
        panic!("one line: {lines:?}");
    };
    assert_eq!(line.target, run.host.forwards()[0].target());
    assert_eq!(line.kind, ForwardKind::Service);
    assert_eq!(line.local_port, run.target.local);
    assert!(!line.pinned && !line.gone);

    let target = line.target.clone();
    let jane = identity("jane");
    let kinds = no_kinds();
    let command = Command::ForgetSavedForward { target };
    let gate = gate(CONTEXT, &jane, true);
    assert!(run.host.handle(&command, &gate, &kinds).is_empty());
    assert!(run.host.saved().is_empty());
    assert!(run.state().is_running(), "the forward goes on");
    run.fails(1, Code::PortForwardLostConnection, T0 + 60_000);
    assert_eq!(run.tick(T0 + 61_000), run.start(2));
    run.listens(2, T0 + 62_000);
    assert_eq!(run.state(), &ForwardState::Active);
    assert!(run.host.saved().is_empty(), "removed, it stays removed");
}

/// "Démarrer…" of a line only asks: the object is read, then the dialog has its two ports,
/// and nothing runs. An object that is not found says so, until it is found.
#[test]
fn a_line_starts_again_through_the_dialog_and_says_that_its_object_is_gone() {
    let mut run = Run::active();
    let object = run.host.forwards()[0].object.clone();
    let mut answer = |outcome: Resolution| {
        run.host.pending = Some((
            7,
            Pending {
                object: object.clone(),
                kind: ForwardKind::Service,
                context: CONTEXT.to_string(),
                identity: "jane".to_string(),
                remote_port: Some(80),
                local_port: Some(9_000),
                ports: None,
                pods: None,
            },
        ));
        run.host.outbox.clear();
        let input = ForwardInput::Resolved {
            request: 7,
            outcome,
        };
        run.host.apply(input, T0);
        let events: Vec<Event> = run.host.outbox.drain(..).collect();
        (saved(&run.host), events, run.host.forwards().len())
    };
    let (lines, events, _) = answer(Err((Code::DetailNotFound, Params::new())));
    assert_eq!(lines, ["api gone"]);
    assert!(
        matches!(events[..], [Event::PortForwardUnavailable { .. }]),
        "{events:?}"
    );
    // Another failure says nothing of the object.
    let (lines, _, _) = answer(Err((Code::RbacForbidden, Params::new())));
    assert_eq!(lines, ["api gone"]);
    let (lines, events, rows) = answer(Ok(Resolved {
        ports: vec![(80, None)],
        pods: None,
    }));
    assert_eq!(lines, ["api"]);
    let [Event::PortForwardConfirmation { request }] = &events[..] else {
        panic!("no dialog: {events:?}");
    };
    assert_eq!(
        (request.remote_port, request.local_port),
        (Some(80), Some(9_000))
    );
    assert_eq!(rows, 1, "no other forward");
}

/// A Pod that is gone from the live list of Pods is said without a request; a list that is
/// not live says nothing.
#[test]
fn the_watched_pods_say_that_a_pod_of_the_list_is_gone() {
    let mut run = Run::new();
    let row = &mut run.host.rows[0];
    row.kind = ForwardKind::Pod;
    row.object = ObjectKey::namespaced(kd_api::Kind::Pod, "payments", "api-0");
    run.listens(1, T0);
    let _ = run.tick(T0);
    assert_eq!(saved(&run.host), ["api-0"], "no live list");
    let _ = run.tick_with(T0 + 1_000, &pods(&[("api-1", 1, true)]));
    assert_eq!(saved(&run.host), ["api-0 gone"]);
    let _ = run.tick_with(T0 + 2_000, &pods(&[("api-0", 2, true)]));
    assert_eq!(saved(&run.host), ["api-0"]);
    // The clock was set back.
    let _ = run.tick_with(T0 - 3_600_000, &pods(&[("api-1", 1, true)]));
    assert_eq!(saved(&run.host), ["api-0 gone"]);
}
