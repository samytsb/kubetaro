//! The issue list of the engine ([`kd_api::Command::SubscribeIssues`]) on scenario S1
//! from raw Kubernetes objects: what is sent, and what is not.
//!
//! - A subscription gets the list at the next tick, then only when it changed, at most
//!   every 5 s; unsubscribing stops it.
//! - The phase-2 merge works from the state only: subscribing, recomputing and merging
//!   never ask for a chain ([`kd_core::engine::Engine::chain_document`] stays empty),
//!   never open a detail, and send no other event than the list.

mod common;
mod e2e_support;

use std::time::Duration;

use crossbeam_channel::Receiver;
use kd_api::issues::{ISSUES_INTERVAL_MS, IssueList, IssueReason, IssueSeverity};
use kd_api::{Command, CommandMessage, Event, EventMessage, Kind, ObjectKey};
use kd_core::engine::Engine;

use e2e_support::{memory_engine, raw_cluster};

/// The engine of the raw S1 cluster, its lists done; the events of the lists drained.
fn s1_engine() -> (Engine, Receiver<EventMessage>, i64) {
    let cluster = raw_cluster("e2e/s1-key-missing-sync-failed.yaml");
    let now = cluster.now_ms();
    let (mut engine, handles) = memory_engine(now);
    engine.replay(&cluster.deltas());
    engine.tick(now + 100);
    while handles.events.try_recv().is_ok() {}
    (engine, handles.events, now + 100)
}

fn send(engine: &mut Engine, body: Command) {
    let message = CommandMessage {
        generation: engine.generation(),
        body,
    };
    engine.handle_command(&message);
}

/// The events waiting, split into the issue lists and the others.
fn drain(events: &Receiver<EventMessage>) -> (Vec<IssueList>, Vec<Event>) {
    let mut lists = Vec::new();
    let mut others = Vec::new();
    while let Ok(message) = events.recv_timeout(Duration::from_millis(1)) {
        match message.body {
            Event::IssuesUpdated { issues } => lists.push(*issues),
            other => others.push(other),
        }
    }
    (lists, others)
}

#[test]
fn a_subscription_gets_the_merged_list_and_nothing_else() {
    let (mut engine, events, mut now) = s1_engine();
    send(&mut engine, Command::SubscribeIssues);
    now += 16;
    engine.tick(now);
    let (lists, others) = drain(&events);
    assert_eq!(lists.len(), 1, "sent at the next tick");
    let list = &lists[0];
    let store = ObjectKey::namespaced(Kind::SecretStore, "payments", "source");
    assert_eq!(list.counts.critical, 1, "{:#?}", list.open);
    let issue = &list.open[0];
    assert_eq!(issue.cause.key, store);
    assert_eq!(issue.reason, IssueReason::SecretStoreDenied);
    assert_eq!(issue.severity, IssueSeverity::Critical);
    assert_eq!(issue.members.len(), 3, "store, ExternalSecret, Pod");
    assert!(issue.chain.is_some(), "the pane draws without asking");
    // The merge read the state only.
    assert!(engine.chain_document().is_none(), "no chain was requested");
    assert!(engine.detail_key().is_none(), "no detail was opened");
    assert!(
        others.iter().all(|event| !matches!(
            event,
            Event::ChainUpdated { .. } | Event::DetailUpdated { .. }
        )),
        "{others:?}"
    );

    // Unchanged: not sent again.
    for _ in 0..10 {
        now += ISSUES_INTERVAL_MS;
        engine.tick(now);
    }
    let (lists, _) = drain(&events);
    assert!(
        lists.is_empty(),
        "{} lists sent while nothing changed",
        lists.len()
    );

    // Unsubscribed: nothing more, even when the list changes.
    send(&mut engine, Command::UnsubscribeIssues);
    let cluster = raw_cluster("e2e/s1-key-missing-sync-failed.yaml");
    let mut deltas = cluster.deltas();
    deltas.retain(|delta| delta.kind == Kind::SecretStore);
    for delta in &mut deltas {
        delta.at_ms = now;
    }
    engine.replay(&deltas);
    now += 2 * ISSUES_INTERVAL_MS;
    engine.tick(now);
    let (lists, _) = drain(&events);
    assert!(lists.is_empty());
    // Subscribed again: the list comes at once.
    send(&mut engine, Command::SubscribeIssues);
    now += 16;
    engine.tick(now);
    let (lists, _) = drain(&events);
    assert_eq!(lists.len(), 1);
    assert!(engine.chain_document().is_none());
}

#[test]
fn a_stale_subscription_is_ignored_but_unsubscribing_never_is() {
    let (mut engine, events, mut now) = s1_engine();
    let stale = CommandMessage {
        generation: kd_api::Generation {
            context_gen: engine.context_gen() + 1,
            view_gen: 0,
        },
        body: Command::SubscribeIssues,
    };
    engine.handle_command(&stale);
    now += 16;
    engine.tick(now);
    assert!(
        drain(&events).0.is_empty(),
        "another context's subscription"
    );
    send(&mut engine, Command::SubscribeIssues);
    let unsubscribe = CommandMessage {
        generation: kd_api::Generation {
            context_gen: engine.context_gen() + 1,
            view_gen: 0,
        },
        body: Command::UnsubscribeIssues,
    };
    engine.handle_command(&unsubscribe);
    now += 16;
    engine.tick(now);
    assert!(drain(&events).0.is_empty(), "stopping is always safe");
}

#[test]
fn the_list_is_computed_without_a_subscription() {
    let (mut engine, events, now) = s1_engine();
    assert!(engine.issues_revision() >= 1, "computed at the first tick");
    // The lists changed it: computed again once the throttle allows it.
    engine.tick(now + ISSUES_INTERVAL_MS);
    assert_eq!(engine.issue_list().counts.critical, 1);
    engine.tick(now + 2 * ISSUES_INTERVAL_MS);
    assert!(drain(&events).0.is_empty(), "never sent unsubscribed");
}
