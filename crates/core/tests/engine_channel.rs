//! The channel API of the engine: a slow consumer never shows stale data as live, stale
//! commands are ignored, and the chain is recomputed at most every 250 ms and only when
//! its own dependencies change.

mod common;
mod engine_support;

use std::sync::Arc;

use kd_api::chain::{Certainty, ChainOutcome};
use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::view::TableId;
use kd_api::{
    ChainDocument, Code, Command, CommandMessage, Event, EventMessage, Freshness, Generation, Kind,
    ObjectKey, TableSnapshot, UnixMillis,
};
use kd_core::chain::RECOMPUTE_INTERVAL_MS;
use kd_core::engine::{Engine, UiHandles};
use kd_core::model::{Delta, DeltaOp};
use serde_json::value::RawValue;

use engine_support::{PodState, S1_PODS, memory_engine, pod, recorded_s1, session_end};

/// A UI that reads views only when an event tells it to, as a real UI does: a view
/// notification or a Resync of its kind.
struct SlowUi {
    context_gen: u64,
    pods: Arc<TableSnapshot<PodRow>>,
    external_secrets: Arc<TableSnapshot<ExternalSecretRow>>,
    chain: Option<ChainDocument>,
    resyncs: Vec<(Kind, Option<String>)>,
    events_read: usize,
}

impl SlowUi {
    fn new(handles: &UiHandles, context_gen: u64) -> Self {
        SlowUi {
            context_gen,
            pods: handles.pods.load(),
            external_secrets: handles.external_secrets.load(),
            chain: None,
            resyncs: Vec::new(),
            events_read: 0,
        }
    }

    /// Reads at most one event; returns whether there was one.
    fn read_one(&mut self, handles: &UiHandles) -> bool {
        let Ok(message) = handles.events.try_recv() else {
            return false;
        };
        self.apply(handles, message);
        true
    }

    /// Reads every event waiting.
    fn read_all(&mut self, handles: &UiHandles) {
        while self.read_one(handles) {}
    }

    fn apply(&mut self, handles: &UiHandles, message: EventMessage) {
        self.events_read += 1;
        if message.generation.context_gen != self.context_gen {
            return;
        }
        match message.body {
            Event::ViewPublished {
                table: TableId::Pods,
            } => {
                if message.generation.view_gen > self.pods.view_gen {
                    self.pods = handles.pods.load();
                }
            }
            Event::ViewPublished {
                table: TableId::ExternalSecrets,
            } => {
                if message.generation.view_gen > self.external_secrets.view_gen {
                    self.external_secrets = handles.external_secrets.load();
                }
            }
            Event::Resync { kind, namespace } => {
                match kind {
                    Kind::Pod => self.pods = handles.pods.load(),
                    Kind::ExternalSecret => {
                        self.external_secrets = handles.external_secrets.load();
                    }
                    _ => {}
                }
                self.resyncs.push((kind, namespace));
            }
            Event::ChainUpdated { chain } => {
                if let Some(previous) = &self.chain {
                    assert!(
                        chain.computed_at >= previous.computed_at,
                        "an older chain arrived after a newer one"
                    );
                }
                self.chain = Some(*chain);
            }
            _ => {}
        }
    }

    /// The freshness the UI shows for the Pods of the whole cluster.
    fn pods_freshness(&self) -> Option<&Freshness> {
        self.pods
            .sections
            .iter()
            .find(|section| section.namespace.is_none())
            .map(|section| &section.freshness)
    }
}

fn delta(seq: u64, at_ms: UnixMillis, op: DeltaOp, object: Option<serde_json::Value>) -> Delta {
    Delta {
        seq,
        at_ms,
        kind: Kind::Pod,
        namespace: None,
        op,
        object: object.map(|value| serde_json::value::to_raw_value(&value).expect("JSON")),
        error: None,
    }
}

fn watch_error(seq: u64, at_ms: UnixMillis) -> Delta {
    Delta {
        error: Some(Code::WatchError),
        ..delta(seq, at_ms, DeltaOp::WatchError, None)
    }
}

fn request_chain(engine: &mut Engine, start: ObjectKey) {
    let message = CommandMessage {
        generation: engine.generation(),
        body: Command::RequestChain { start },
    };
    engine.handle_command(&message);
}

/// The chains sent since the last call.
fn chains_sent(handles: &UiHandles) -> Vec<ChainDocument> {
    let mut chains = Vec::new();
    while let Ok(message) = handles.events.try_recv() {
        if let Event::ChainUpdated { chain } = message.body {
            chains.push(*chain);
        }
    }
    chains
}

/// Ticks until every pending event has reached the UI.
fn settle(
    engine: &mut Engine,
    handles: &UiHandles,
    ui: &mut SlowUi,
    mut now: UnixMillis,
) -> UnixMillis {
    for _ in 0..1_000 {
        engine.tick(now);
        ui.read_all(handles);
        if !engine.has_pending_events() && handles.events.is_empty() {
            return now;
        }
        now += 10;
    }
    panic!("the engine never delivered its pending events");
}

#[test]
fn a_full_channel_merges_view_notifications_into_a_resync() {
    let (mut engine, handles) = memory_engine(1);
    let mut ui = SlowUi::new(&handles, engine.context_gen());
    engine.replay(&recorded_s1());
    assert!(engine.channel_overflows() > 0);
    let mut now = settle(&mut engine, &handles, &mut ui, session_end() + 10);
    assert_eq!(ui.pods_freshness(), Some(&Freshness::Live));
    assert_eq!(ui.pods.view_gen, handles.pods.load().view_gen);

    // The channel is filled by an event that is not about Pods (the chain)...
    request_chain(
        &mut engine,
        ObjectKey::namespaced(Kind::Pod, "payments", S1_PODS[0]),
    );
    now += 300;
    engine.tick(now);
    assert_eq!(handles.events.len(), 1);
    // ...when the Pod watch fails: the new view cannot be announced.
    let failed_at = now + 60;
    engine.apply_delta(&watch_error(90_000, failed_at), failed_at);
    engine.tick(failed_at);
    assert!(engine.has_pending_events());
    assert_eq!(
        engine.state().freshness_for(Kind::Pod, None),
        Freshness::PossiblyStale {
            last_proof: session_end()
        }
    );

    // The UI reads the chain, then the merged Resync, and shows the Pods as possibly
    // stale, never as live.
    settle(&mut engine, &handles, &mut ui, failed_at + 10);
    assert!(ui.resyncs.contains(&(Kind::Pod, None)), "{:?}", ui.resyncs);
    assert!(ui.chain.is_some());
    assert!(matches!(
        ui.pods_freshness(),
        Some(Freshness::PossiblyStale { .. })
    ));
}

#[test]
fn a_slow_consumer_shows_the_latest_view_whenever_it_has_read_everything() {
    let (mut engine, handles) = memory_engine(2);
    let mut ui = SlowUi::new(&handles, engine.context_gen());
    engine.replay(&recorded_s1());
    request_chain(
        &mut engine,
        ObjectKey::namespaced(Kind::Pod, "web", "frontend-5c8d-001"),
    );

    let mut now = session_end();
    let mut seq = 100_000;
    for round in 0..400_u32 {
        now += 20;
        seq += 1;
        let next = match round % 9 {
            0 | 5 => {
                let state = PodState::CrashLoop { restarts: round };
                let object = pod(
                    "web",
                    "frontend-5c8d-001",
                    Some("frontend-5c8d"),
                    -14_400,
                    state,
                );
                Some(delta(seq, now, DeltaOp::Applied, Some(object)))
            }
            3 => Some(watch_error(seq, now)),
            7 => Some(delta(seq, now, DeltaOp::Heartbeat, None)),
            _ => None,
        };
        if let Some(next) = next {
            engine.apply_delta(&next, now);
        }
        engine.tick(now);
        // The UI reads one event every third tick: it is slower than the engine.
        if round % 3 == 0 {
            ui.read_one(&handles);
        }
        // Whenever the UI has nothing left to read, it shows the latest view, with the
        // freshness the engine has now.
        if handles.events.is_empty() && !engine.has_pending_events() {
            let latest = handles.pods.load();
            assert_eq!(ui.pods.view_gen, latest.view_gen, "round {round}");
            assert_eq!(ui.pods.sections, latest.sections, "round {round}");
        }
    }
    assert!(engine.channel_overflows() > 0);
    assert!(!ui.resyncs.is_empty());

    settle(&mut engine, &handles, &mut ui, now + 10);
    let latest = handles.pods.load();
    assert_eq!(ui.pods.view_gen, latest.view_gen);
    assert_eq!(
        ui.pods_freshness(),
        Some(&engine.state().freshness_for(Kind::Pod, None))
    );
    let row = ui
        .pods
        .rows
        .iter()
        .find(|row| row.key == ObjectKey::namespaced(Kind::Pod, "web", "frontend-5c8d-001"))
        .expect("the updated Pod");
    assert_eq!(row.restarts, 396);
    // Only the latest chain is delivered last.
    let chain = ui.chain.as_ref().expect("a chain");
    assert_eq!(Some(chain), engine.chain_document());
}

#[test]
fn chain_is_recomputed_only_for_its_own_dependencies_and_at_most_every_250_ms() {
    let (mut engine, handles) = memory_engine(kd_core::engine::DEFAULT_EVENT_CAPACITY);
    engine.replay(&recorded_s1());
    chains_sent(&handles);
    let start = ObjectKey::namespaced(Kind::Pod, "payments", S1_PODS[0]);
    request_chain(&mut engine, start.clone());

    let first_at = session_end() + 1_000;
    engine.tick(first_at);
    assert_eq!(chains_sent(&handles).len(), 1);

    // A Pod of another namespace changes: not a dependency.
    let other = pod(
        "web",
        "frontend-5c8d-002",
        Some("frontend-5c8d"),
        -14_400,
        PodState::CrashLoop { restarts: 1 },
    );
    engine.apply_delta(
        &delta(200_000, first_at + 10, DeltaOp::Applied, Some(other)),
        first_at + 10,
    );
    engine.tick(first_at + 2 * RECOMPUTE_INTERVAL_MS);
    assert!(chains_sent(&handles).is_empty());

    // A sibling of the start changes: a dependency (the group counts), but the chain
    // waits for its interval.
    let changed_at = first_at + 2 * RECOMPUTE_INTERVAL_MS + 10;
    let sibling = pod(
        "payments",
        S1_PODS[1],
        Some("api-7d9f8"),
        -3_600,
        PodState::Running,
    );
    engine.apply_delta(
        &delta(200_001, changed_at, DeltaOp::Applied, Some(sibling)),
        changed_at,
    );
    engine.tick(changed_at);
    let recomputed = chains_sent(&handles);
    assert_eq!(recomputed.len(), 1);
    let second_at = changed_at;
    let sibling_again = pod(
        "payments",
        S1_PODS[2],
        Some("api-7d9f8"),
        -3_600,
        PodState::Running,
    );
    engine.apply_delta(
        &delta(
            200_002,
            second_at + 10,
            DeltaOp::Applied,
            Some(sibling_again),
        ),
        second_at + 10,
    );
    engine.tick(second_at + RECOMPUTE_INTERVAL_MS - 1);
    assert!(chains_sent(&handles).is_empty());
    engine.tick(second_at + RECOMPUTE_INTERVAL_MS);
    let chains = chains_sent(&handles);
    assert_eq!(chains.len(), 1);
    let counts = &chains[0].groups[0].counts;
    assert!(
        counts
            .iter()
            .any(|count| count.status == "Running" && count.count == 2)
    );
}

#[test]
fn a_deleted_start_keeps_its_last_chain() {
    let (mut engine, handles) = memory_engine(kd_core::engine::DEFAULT_EVENT_CAPACITY);
    engine.replay(&recorded_s1());
    let start = ObjectKey::namespaced(Kind::Pod, "payments", S1_PODS[0]);
    request_chain(&mut engine, start);
    engine.tick(session_end() + 1_000);
    let before = chains_sent(&handles).pop().expect("first chain");

    let deleted_at = session_end() + 2_000;
    let object = pod(
        "payments",
        S1_PODS[0],
        Some("api-7d9f8"),
        -3_600,
        PodState::MissingKey,
    );
    engine.apply_delta(
        &delta(300_000, deleted_at, DeltaOp::Deleted, Some(object)),
        deleted_at,
    );
    engine.tick(deleted_at);
    let after = chains_sent(&handles)
        .pop()
        .expect("chain after the deletion");
    assert_eq!(after.outcome, ChainOutcome::StartDeleted { at: deleted_at });
    assert_eq!(after.tracks, before.tracks);
    assert_eq!(after.nodes, before.nodes);
}

/// The Secret is missing, and only the discovery tells whether something may write it.
#[test]
fn a_chain_is_computed_again_when_the_cluster_says_what_it_serves() {
    let (mut engine, handles) = memory_engine(kd_core::engine::DEFAULT_EVENT_CAPACITY);
    let start = ObjectKey::namespaced(Kind::Pod, "payments", S1_PODS[0]);
    let failing = pod("payments", S1_PODS[0], None, -3_600, PodState::MissingKey);
    let at = session_end();
    let of = |kind: Kind, namespace: Option<&str>, op: DeltaOp| Delta {
        kind,
        namespace: namespace.map(str::to_string),
        ..delta(1, at, op, None)
    };
    engine.replay(&[
        of(Kind::Pod, None, DeltaOp::InitStarted),
        delta(2, at, DeltaOp::InitApplied, Some(failing)),
        of(Kind::Pod, None, DeltaOp::InitDone),
        of(Kind::Secret, Some("payments"), DeltaOp::InitStarted),
        of(Kind::Secret, Some("payments"), DeltaOp::InitDone),
    ]);
    request_chain(&mut engine, start);
    let mut now = at + 1_000;
    let mut certainty = |engine: &mut Engine| {
        now += 2 * RECOMPUTE_INTERVAL_MS;
        engine.tick(now);
        let chain = chains_sent(&handles).pop()?;
        assert_eq!(chain.tracks[0].rule, Code::RuleSecretMissing);
        Some(chain.tracks[0].certainty)
    };
    assert_eq!(certainty(&mut engine), Some(Certainty::Probable));
    engine.note_served(Kind::ExternalSecret, false);
    assert_eq!(certainty(&mut engine), Some(Certainty::Certain));
    engine.note_served(Kind::ExternalSecret, false);
    assert_eq!(certainty(&mut engine), None, "known already");
    // Installed since.
    engine.note_served(Kind::ExternalSecret, true);
    assert_eq!(certainty(&mut engine), Some(Certainty::Probable));
}

/// An action names its object by key. From a drawer over a list of the generic
/// browser (a Service, a Deployment), the UI stamps it with the view of that list,
/// counted by the browser and never published by the engine: only another context
/// makes it stale. A table command of the engine claiming such a view still is.
#[test]
fn an_action_stamped_with_a_view_of_the_generic_browser_is_not_stale() {
    use kd_api::protected::ProtectedAction;
    use kd_core::table::CommandOutcome;
    let (mut engine, _handles) = memory_engine(kd_core::engine::DEFAULT_EVENT_CAPACITY);
    engine.replay(&recorded_s1());
    let browser_view = Generation {
        context_gen: engine.context_gen(),
        view_gen: engine.view_gen() + 100,
    };
    let service = ObjectKey::namespaced(
        Kind::Resource(kd_api::ResourceId::of("", "services")),
        "payments",
        "api",
    );
    let actions = [
        Command::RequestPortForward {
            object: service.clone(),
            remote_port: Some(80),
            local_port: None,
        },
        Command::RequestProtectedAction {
            action: ProtectedAction::Delete {
                object: service.clone(),
            },
        },
        Command::RequestYaml {
            key: service.clone(),
        },
    ];
    for body in actions {
        let message = CommandMessage {
            generation: browser_view,
            body,
        };
        assert_ne!(
            engine.handle_command(&message),
            CommandOutcome::Stale,
            "{message:?}"
        );
    }
    let from_another_context = CommandMessage {
        generation: Generation {
            context_gen: engine.context_gen() - 1,
            ..browser_view
        },
        body: Command::RequestPortForward {
            object: service,
            remote_port: Some(80),
            local_port: None,
        },
    };
    assert_eq!(
        engine.handle_command(&from_another_context),
        CommandOutcome::Stale
    );
    let table_command = CommandMessage {
        generation: browser_view,
        body: Command::Reorder {
            table: TableId::Pods,
        },
    };
    assert_eq!(engine.handle_command(&table_command), CommandOutcome::Stale);
}

#[test]
fn stale_commands_are_ignored() {
    let (mut engine, handles) = memory_engine(kd_core::engine::DEFAULT_EVENT_CAPACITY);
    engine.replay(&recorded_s1());
    let published = engine.view_gen();
    let from_another_context = CommandMessage {
        generation: Generation {
            context_gen: engine.context_gen() - 1,
            view_gen: published,
        },
        body: Command::Reorder {
            table: TableId::Pods,
        },
    };
    let from_the_future = CommandMessage {
        generation: Generation {
            context_gen: engine.context_gen(),
            view_gen: published + 1,
        },
        body: Command::SetFilter {
            table: TableId::Pods,
            text: "web".to_string(),
            words: Default::default(),
        },
    };
    use kd_core::table::CommandOutcome;
    assert_eq!(
        engine.handle_command(&from_another_context),
        CommandOutcome::Stale
    );
    assert_eq!(
        engine.handle_command(&from_the_future),
        CommandOutcome::Stale
    );
    engine.tick(session_end() + 100);
    assert_eq!(handles.pods.load().filter, "");

    // A command made on an older view of the same context still applies (rows are
    // named by key).
    let older_view = CommandMessage {
        generation: Generation {
            context_gen: engine.context_gen(),
            view_gen: 1,
        },
        body: Command::Select {
            table: TableId::Pods,
            key: Some(ObjectKey::namespaced(Kind::Pod, "web", "frontend-5c8d-001")),
        },
    };
    assert_eq!(engine.handle_command(&older_view), CommandOutcome::Applied);
    engine.tick(session_end() + 110);
    let view = handles.pods.load();
    assert!(view.frozen);
    assert_eq!(
        view.selected.as_ref().map(|key| key.name.as_str()),
        Some("frontend-5c8d-001")
    );
}

#[test]
fn a_full_secret_stops_the_metadata_watch() {
    let (mut engine, handles) = memory_engine(kd_core::engine::DEFAULT_EVENT_CAPACITY);
    engine.replay(&recorded_s1());
    while handles.events.try_recv().is_ok() {}
    let full = r#"{"apiVersion":"v1","kind":"Secret","metadata":{"name":"db-credentials","namespace":"payments"},"data":{"password":"a2Qtd2l0bmVzcw=="}}"#;
    let at = session_end() + 100;
    let secret_delta = Delta {
        seq: 400_000,
        at_ms: at,
        kind: Kind::Secret,
        namespace: Some("payments".to_string()),
        op: DeltaOp::Applied,
        object: Some(RawValue::from_string(full.to_string()).expect("JSON")),
        error: None,
    };
    assert_eq!(
        engine.apply_delta(&secret_delta, at),
        kd_core::engine::ApplyOutcome::Ignored
    );
    engine.tick(at);
    let notices: Vec<Code> = handles
        .events
        .try_iter()
        .filter_map(|message| match message.body {
            Event::Notice { code, .. } => Some(code),
            _ => None,
        })
        .collect();
    assert_eq!(notices, vec![Code::WatchMetadataUnsupported]);
    assert!(matches!(
        engine.state().freshness_for(Kind::Secret, Some("payments")),
        Freshness::PossiblyStale { .. }
    ));
    // Later deltas of that watch are ignored, even a heartbeat.
    let heartbeat = Delta {
        op: DeltaOp::Heartbeat,
        object: None,
        seq: 400_001,
        ..secret_delta.clone()
    };
    assert_eq!(
        engine.apply_delta(&heartbeat, at + 10),
        kd_core::engine::ApplyOutcome::Ignored
    );
    assert!(!format!("{:?}", engine.state()).contains("a2Qtd2l0bmVzcw=="));
}

/// The server ends a watch that is too old (410 Gone) in the normal course of things, and the
/// list is asked again at once: there is nothing to tell. Any other failure is told.
#[test]
fn a_watch_too_old_sends_no_notice_and_another_failure_does() {
    let (mut engine, handles) = memory_engine(kd_core::engine::DEFAULT_EVENT_CAPACITY);
    engine.replay(&recorded_s1());
    while handles.events.try_recv().is_ok() {}
    let notices = |handles: &UiHandles| -> Vec<Code> {
        let messages = handles.events.try_iter();
        messages
            .filter_map(|message| match message.body {
                Event::Notice { code, .. } => Some(code),
                _ => None,
            })
            .collect()
    };
    let mut at = session_end() + 100;
    let gone = Delta {
        error: Some(Code::WatchRelist),
        ..watch_error(500_000, at)
    };
    engine.apply_delta(&gone, at);
    engine.tick(at);
    assert!(matches!(
        engine.state().freshness_for(Kind::Pod, None),
        Freshness::PossiblyStale { .. }
    ));
    let listed = pod("payments", "db-0", None, 0, PodState::Running);
    for (seq, op, object) in [
        (500_001, DeltaOp::InitStarted, None),
        (500_002, DeltaOp::InitApplied, Some(listed)),
        (500_003, DeltaOp::InitDone, None),
    ] {
        at += 1_000;
        engine.apply_delta(&delta(seq, at, op, object), at);
        engine.tick(at);
    }
    assert_eq!(
        engine.state().freshness_for(Kind::Pod, None),
        Freshness::Live
    );
    assert_eq!(notices(&handles), []);

    at += 1_000;
    engine.apply_delta(&watch_error(500_004, at), at);
    engine.tick(at);
    assert_eq!(notices(&handles), [Code::WatchError]);
}

/// A Pod replaced under the same name (a StatefulSet, a delete then a create the watch
/// tells as one update) is another object: the user did not check it. The new row looks
/// the same, so only the uid tells, and the view is still published.
#[test]
fn a_checked_pod_replaced_under_the_same_name_loses_its_check() {
    use kd_api::view::CheckChange;

    let (mut engine, handles) = memory_engine(64);
    let mut now = session_end();
    let first = pod("payments", "db-0", None, 0, PodState::Running);
    let other = pod("payments", "db-1", None, 0, PodState::Running);
    for (seq, object) in [(1, &first), (2, &other)] {
        engine.apply_delta(
            &delta(seq, now, DeltaOp::Applied, Some(object.clone())),
            now,
        );
    }
    engine.publish(now);
    let check = CommandMessage {
        generation: engine.generation(),
        body: Command::CheckRows {
            table: TableId::Pods,
            serial: 1,
            change: CheckChange::Shown { checked: true },
        },
    };
    engine.handle_command(&check);
    now += 1_000;
    engine.publish(now);
    assert_eq!(handles.pods.load().checks.keys.size(), 2);

    let mut again = first.clone();
    again["metadata"]["uid"] = serde_json::json!("00000000-0000-4000-8000-0000000000ff");
    engine.apply_delta(&delta(3, now, DeltaOp::Applied, Some(first)), now);
    assert_eq!(engine.checked(TableId::Pods).len(), 2, "the same object");
    engine.apply_delta(&delta(4, now, DeltaOp::Applied, Some(again)), now);
    now += 1_000;
    engine.publish(now);
    let checked: Vec<String> = engine
        .checked(TableId::Pods)
        .into_iter()
        .map(|key| key.name)
        .collect();
    assert_eq!(checked, ["db-1"]);
    assert_eq!(handles.pods.load().checks.keys.size(), 1);
    engine.uncheck(TableId::Pods, &engine.checked(TableId::Pods));
    engine.publish(now + 1_000);
    assert!(handles.pods.load().checks.keys.is_empty());
    assert!(!handles.pods.load().frozen);
}
