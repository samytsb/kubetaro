//! The issue list of the engine ([`kd_api::Command::SubscribeIssues`]) on scenario S1
//! from raw Kubernetes objects: what is sent, and what is not.
//!
//! - A subscription gets the list at the next tick, then only when it changed, at most
//!   every 5 s; unsubscribing stops it.
//! - The phase-2 merge works from the state only: subscribing, recomputing and merging
//!   never ask for a chain ([`kd_core::engine::Engine::chain_document`] stays empty),
//!   never open a detail, and send no other event than the list.
//! - A source that answers waits for no interval: the page never knows from the summary that a
//!   kind was read before the list holds its problems.

mod common;
mod e2e_support;

use std::time::Duration;

use crossbeam_channel::Receiver;
use kd_api::issues::{ISSUES_INTERVAL_MS, IssueList, IssueReason, IssueSeverity, IssueSource};
use kd_api::overview::{
    ApplicationCounts, ApplicationState, CertificateCounts, CertificateState, DeploymentCounts,
    KindReadings, NodeCounts, OVERVIEW_SUMMARY_INTERVAL_MS, OverviewSummary, PvcCounts, Reading,
    UnavailableDeployment,
};
use kd_api::resources::{ResourceId, argo, cert_manager};
use kd_api::{
    Code, Command, CommandMessage, Event, EventMessage, Freshness, Kind, ObjectKey, OverviewRange,
    Scope, UnixMillis,
};
use kd_core::engine::{Engine, WarningList};
use kd_core::model::{Delta, DeltaOp};
use kd_core::overview::{Probe, ProbeOutcome, ProbeResult, ProbeValue};
use serde_json::json;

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

// ---------------------------------------------------------------- what the list was made from

const START: UnixMillis = 1_800_000_000_000;
const SECOND: i64 = 1_000;
/// The pace of the host.
const TICK: i64 = 100;

const READINGS: [(Probe, IssueSource); 5] = [
    (Probe::Nodes, IssueSource::Nodes),
    (Probe::Deployments, IssueSource::Deployments),
    (
        Probe::PersistentVolumeClaims,
        IssueSource::PersistentVolumeClaims,
    ),
    (Probe::Applications, IssueSource::Applications),
    (Probe::Certificates, IssueSource::Certificates),
];

/// What the page holds: the last list and the last summary, in the order they are sent.
#[derive(Default)]
struct Page {
    list: Option<IssueList>,
    summary: Option<OverviewSummary>,
    lists: usize,
}

impl Page {
    /// Takes what was sent. `check` runs after each event: the page may be drawn between two.
    fn take(
        &mut self,
        events: &Receiver<EventMessage>,
        check: impl Fn(&IssueList, &OverviewSummary),
    ) {
        while let Ok(message) = events.try_recv() {
            match message.body {
                Event::IssuesUpdated { issues } => {
                    self.lists += 1;
                    self.list = Some(*issues);
                }
                Event::OverviewUpdated { summary } => self.summary = Some(*summary),
                _ => continue,
            }
            if let (Some(list), Some(summary)) = (&self.list, &self.summary) {
                check(list, summary);
            }
        }
    }

    fn unanswered(&self) -> &[IssueSource] {
        &self.list.as_ref().expect("a list").unanswered
    }
}

fn scope(kind: Kind, namespace: Option<&str>) -> Scope {
    Scope {
        kind,
        namespace: namespace.map(str::to_string),
    }
}

fn delta(of: &Scope, op: DeltaOp, error: Option<Code>, now: UnixMillis) -> Delta {
    Delta {
        seq: 1,
        at_ms: now,
        kind: of.kind,
        namespace: of.namespace.clone(),
        op,
        object: None,
        error,
    }
}

fn tell(engine: &mut Engine, of: &Scope, op: DeltaOp, error: Option<Code>, now: UnixMillis) {
    engine.apply_delta(&delta(of, op, error, now), now);
}

/// An empty first list.
fn list_nothing(engine: &mut Engine, of: &Scope, now: UnixMillis) {
    tell(engine, of, DeltaOp::InitStarted, None, now);
    tell(engine, of, DeltaOp::InitDone, None, now);
}

/// The engine of a cluster without a Pod, its two pages open.
fn open_pages() -> (Engine, Receiver<EventMessage>) {
    let (mut engine, handles) = memory_engine(START);
    send(&mut engine, Command::SubscribeIssues);
    let range = OverviewRange::Hour;
    send(&mut engine, Command::SubscribeOverview { range });
    (engine, handles.events)
}

/// The reading of `probe`, with one problem.
fn one_problem(probe: Probe) -> ProbeResult {
    let key = |group: &str, plural: &str| {
        let kind = Kind::Resource(ResourceId::of(group, plural));
        ObjectKey::namespaced(kind, "shop", "web")
    };
    let value = match probe {
        Probe::Nodes => ProbeValue::Nodes {
            counts: NodeCounts {
                not_ready: 1,
                not_ready_nodes: vec!["node-1".to_string()],
                ..NodeCounts::default()
            },
            rows: Vec::new(),
        },
        Probe::Deployments => ProbeValue::Deployments {
            counts: DeploymentCounts {
                total: 1,
                unavailable: vec![UnavailableDeployment {
                    key: key("apps", "deployments"),
                    desired: 2,
                    available: 0,
                }],
                ..DeploymentCounts::default()
            },
            rows: Vec::new(),
        },
        Probe::PersistentVolumeClaims => ProbeValue::Claims(PvcCounts {
            pending_claims: vec![key("", "persistentvolumeclaims")],
            ..PvcCounts::default()
        }),
        Probe::Applications => ProbeValue::Applications {
            counts: ApplicationCounts {
                total: 1,
                attention: vec![ApplicationState {
                    key: ObjectKey {
                        kind: Kind::Resource(argo::applications()),
                        ..key("", "")
                    },
                    sync: None,
                    health: Some("Degraded".to_string()),
                }],
                ..ApplicationCounts::default()
            },
            rows: Vec::new(),
        },
        Probe::Certificates => ProbeValue::Certificates(CertificateCounts {
            total: 1,
            attention: vec![CertificateState {
                key: ObjectKey {
                    kind: Kind::Resource(cert_manager::certificates()),
                    ..key("", "")
                },
                ready: Some("False".to_string()),
                secret: None,
                message: None,
                not_before: None,
                not_after: None,
                renewal_at: None,
                never_issued: false,
            }],
            ..CertificateCounts::default()
        }),
        other => panic!("no problem comes from {other:?}"),
    };
    ProbeResult::Ready {
        value,
        truncated: false,
    }
}

/// The reading of `probe`, with nothing wrong.
fn no_problem(probe: Probe) -> ProbeResult {
    let value = match probe {
        Probe::Nodes => ProbeValue::Nodes {
            counts: NodeCounts::default(),
            rows: Vec::new(),
        },
        Probe::PersistentVolumeClaims => ProbeValue::Claims(PvcCounts::default()),
        other => panic!("{other:?}"),
    };
    ProbeResult::Ready {
        value,
        truncated: false,
    }
}

fn is_read(kinds: &KindReadings, probe: Probe) -> bool {
    fn read<T>(reading: &Reading<T>) -> bool {
        matches!(reading, Reading::Ready { .. })
    }
    match probe {
        Probe::Nodes => read(&kinds.nodes),
        Probe::Deployments => read(&kinds.deployments),
        Probe::PersistentVolumeClaims => read(&kinds.persistent_volume_claims),
        Probe::Applications => read(&kinds.applications),
        Probe::Certificates => read(&kinds.certificates),
        _ => false,
    }
}

/// "Tout va bien" (O1) and "Tout le reste va bien" (I2) are read from the two together: a slow
/// cluster never makes them wrong, whenever its answers come between two sendings.
#[test]
fn the_summary_never_says_read_what_the_list_does_not_hold() {
    for shift in 0..ISSUES_INTERVAL_MS / TICK {
        let (mut engine, events) = open_pages();
        let mut page = Page::default();
        let answers = [
            (
                Probe::Deployments,
                7 * SECOND,
                one_problem as fn(Probe) -> _,
            ),
            (Probe::Nodes, 8 * SECOND, no_problem),
            (Probe::PersistentVolumeClaims, 9 * SECOND, no_problem),
        ];
        for step in 0..160 {
            let now = START + step * TICK;
            if step == 10 {
                list_nothing(&mut engine, &scope(Kind::Pod, None), now);
                list_nothing(&mut engine, &scope(Kind::Event, None), now);
            }
            for (probe, after, result) in answers {
                if step * TICK == after - 2 * SECOND + shift * TICK {
                    engine.apply_overview_reading(&ProbeOutcome {
                        probe,
                        at: now,
                        result: result(probe),
                    });
                }
            }
            engine.tick(now);
            page.take(&events, |list, summary| {
                let read = |(probe, _, _): &(Probe, _, _)| is_read(&summary.kinds, *probe);
                assert!(
                    !answers.iter().all(read) || list.counts.open() == 1,
                    "well at {step}, shift {shift}: {list:?}"
                );
                assert!(!list.unanswered.is_empty() || list.counts.open() == 1);
            });
        }
        let summary = page.summary.expect("a summary");
        assert!(
            answers
                .iter()
                .all(|(probe, ..)| is_read(&summary.kinds, *probe))
        );
    }
}

/// The same for each kind that the problems are read from, whatever it said before.
#[test]
fn each_reading_is_in_the_list_before_the_summary_says_that_it_was_read() {
    let before = [
        None,
        Some(ProbeResult::Forbidden),
        Some(ProbeResult::Failed(Code::WatchError)),
        Some(ProbeResult::Failed(Code::DetailNotFound)),
    ];
    for (probe, source) in READINGS {
        for first in &before {
            let (mut engine, events) = open_pages();
            list_nothing(&mut engine, &scope(Kind::Pod, None), START);
            let mut page = Page::default();
            for step in 0..110 {
                let now = START + step * TICK;
                let result = match step {
                    21 => first.clone(),
                    63 => Some(one_problem(probe)),
                    _ => None,
                };
                if let Some(result) = result {
                    let outcome = ProbeOutcome {
                        probe,
                        at: now,
                        result,
                    };
                    engine.apply_overview_reading(&outcome);
                }
                engine.tick(now);
                page.take(&events, |list, summary| {
                    let read = is_read(&summary.kinds, probe);
                    assert!(!read || list.counts.open() == 1, "{probe:?}, {first:?}");
                });
                let list = page.list.as_ref().expect("a list");
                let said = [
                    list.unanswered.contains(&source),
                    list.unreadable.contains(&source),
                    list.failed.contains(&source),
                ];
                let expected = match (step, first) {
                    (63.., _) => [false; 3],
                    (..21, _) | (_, None) => [true, false, false],
                    (_, Some(ProbeResult::Forbidden)) => [false, true, false],
                    // The cluster does not serve the kind: nothing is missing.
                    (_, Some(ProbeResult::Failed(Code::DetailNotFound))) => [false; 3],
                    _ => [false, false, true],
                };
                assert_eq!(said, expected, "{probe:?}, {first:?} at {step}");
            }
            assert!(is_read(&page.summary.expect("a summary").kinds, probe));
        }
    }
}

/// The problems come from what is watched too: External Secrets, and the Pods of each namespace
/// for an account that may not list them all.
#[test]
fn the_list_says_which_watches_did_not_answer_yet() {
    let (mut engine, events) = open_pages();
    let mut page = Page::default();
    let mut now = START;
    let mut step = |engine: &mut Engine, page: &mut Page| {
        now += TICK;
        engine.tick(now);
        page.take(&events, |_, _| {});
        now
    };
    let watched = |page: &Page| {
        let of_watch =
            |source: &&IssueSource| !READINGS.iter().any(|(_, reading)| reading == *source);
        let sources: Vec<IssueSource> =
            page.unanswered().iter().filter(of_watch).copied().collect();
        sources
    };
    let pods = scope(Kind::Pod, None);
    let secrets = scope(Kind::ExternalSecret, None);
    let stores = scope(Kind::SecretStore, None);
    let cluster_stores = scope(Kind::ClusterSecretStore, None);
    for of in [&pods, &secrets, &stores, &cluster_stores] {
        engine.note_watched(of);
    }
    let at = step(&mut engine, &mut page);
    assert_eq!(
        watched(&page),
        [
            IssueSource::Pods,
            IssueSource::ExternalSecrets,
            IssueSource::SecretStores
        ]
    );
    // One that starts again is not a new one.
    list_nothing(&mut engine, &pods, at);
    engine.note_watched(&pods);
    list_nothing(&mut engine, &stores, at);
    let at = step(&mut engine, &mut page);
    let both = [IssueSource::ExternalSecrets, IssueSource::SecretStores];
    assert_eq!(watched(&page), both, "the ClusterSecretStores");
    list_nothing(&mut engine, &cluster_stores, at);
    tell(
        &mut engine,
        &secrets,
        DeltaOp::WatchError,
        Some(Code::WatchError),
        at,
    );
    let at = step(&mut engine, &mut page);
    assert_eq!(watched(&page), []);
    let failed = |page: &Page| page.list.as_ref().expect("a list").failed.clone();
    assert_eq!(failed(&page), [IssueSource::ExternalSecrets]);
    list_nothing(&mut engine, &secrets, at);
    let at = step(&mut engine, &mut page);
    assert_eq!(failed(&page), []);

    // A namespace is picked while the account may list no other.
    tell(
        &mut engine,
        &pods,
        DeltaOp::WatchError,
        Some(Code::RbacForbidden),
        at,
    );
    let web = scope(Kind::Pod, Some("web"));
    let data = scope(Kind::Pod, Some("data"));
    engine.note_watched(&web);
    let at = step(&mut engine, &mut page);
    assert_eq!(watched(&page), [IssueSource::Pods]);
    list_nothing(&mut engine, &web, at);
    let at = step(&mut engine, &mut page);
    assert_eq!(watched(&page), []);
    engine.note_watched(&data);
    let at_data = step(&mut engine, &mut page);
    assert_eq!(watched(&page), [IssueSource::Pods]);
    // It answered: it is not read any more, it could not be.
    let lost = Some(Code::WatchError);
    tell(&mut engine, &data, DeltaOp::WatchError, lost, at_data);
    step(&mut engine, &mut page);
    assert_eq!(watched(&page), []);
    assert_eq!(failed(&page), [IssueSource::Pods]);
    let refused = page.list.as_ref().map(|list| list.unreadable.clone());
    assert_eq!(refused, Some(Vec::new()), "another namespace is read");
    engine.unwatch(&data, false, at);
    step(&mut engine, &mut page);
    assert_eq!(watched(&page), []);
    assert_eq!(failed(&page), []);
}

/// A first list that fails for another reason than a missing right was never read: it is not an
/// old one, there is nothing to date and nothing to keep.
#[test]
fn a_first_list_that_fails_was_never_read() {
    let (mut engine, events) = open_pages();
    let mut page = Page::default();
    let mut now = START;
    let mut said = |engine: &mut Engine| {
        now += OVERVIEW_SUMMARY_INTERVAL_MS;
        engine.tick(now);
        page.take(&events, |_, _| {});
        let list = page.list.as_ref().expect("a list");
        let summary = page.summary.as_ref().expect("a summary");
        assert_eq!(list.pods, summary.pods.freshness);
        let pods = |sources: &[IssueSource]| sources.contains(&IssueSource::Pods);
        let of = [&list.unanswered, &list.failed, &list.unreadable];
        (list.pods.clone(), of.map(|sources| pods(sources)))
    };
    let pods = scope(Kind::Pod, None);
    let lost = |engine: &mut Engine, of: &Scope, code: Code| {
        tell(engine, of, DeltaOp::WatchError, Some(code), START);
    };
    let awaited = (Freshness::Untracked, [true, false, false]);
    let failed = (Freshness::Untracked, [false, true, false]);
    engine.note_watched(&pods);
    // Too old: the server is asked again at once.
    lost(&mut engine, &pods, Code::WatchRelist);
    assert_eq!(said(&mut engine), awaited);
    lost(&mut engine, &pods, Code::WatchUnreachable);
    assert_eq!(said(&mut engine), failed);
    assert!(!engine.holds_pods());
    // Asked again after the computer slept: nothing is new until it answers.
    engine.note_watched(&pods);
    assert_eq!(said(&mut engine), failed);
    list_nothing(&mut engine, &pods, START);
    let read = (Freshness::Live, [false; 3]);
    assert_eq!(said(&mut engine), read);
    // Read, then lost: what it held is old.
    lost(&mut engine, &pods, Code::WatchUnreachable);
    let old = Freshness::PossiblyStale { last_proof: START };
    assert_eq!(said(&mut engine), (old, [false; 3]));

    // The same for an account that reads one namespace.
    let (mut limited, events) = open_pages();
    let web = scope(Kind::Pod, Some("web"));
    limited.note_watched(&pods);
    lost(&mut limited, &pods, Code::RbacForbidden);
    limited.note_watched(&web);
    lost(&mut limited, &web, Code::WatchUnreachable);
    limited.tick(START + TICK);
    let mut page = Page::default();
    page.take(&events, |_, _| {});
    let list = page.list.expect("a list");
    assert_eq!(list.failed, [IssueSource::Pods]);
    assert_eq!(list.unreadable, []);
    assert!(!list.unanswered.contains(&IssueSource::Pods));
    assert!(!limited.holds_pods());
}

/// A Warning Event of `reason` about an object of `kind`, as the API server gives it.
fn event_about(kind: &str, reason: &str) -> serde_json::Value {
    let number: u32 = reason.bytes().map(u32::from).sum();
    json!({"apiVersion": "v1", "kind": "Event", "type": "Warning", "reason": reason,
        "metadata": {"name": reason.to_lowercase(), "namespace": "shop",
            "uid": format!("00000000-0000-0000-0000-{number:012}")},
        "involvedObject": {"kind": kind, "namespace": "shop", "name": "web"},
        "count": 1, "firstTimestamp": "2026-12-30T10:00:00Z",
        "lastTimestamp": "2026-12-30T10:00:00Z"})
}

/// The server ends a watch of the Events in the normal course of things (410). The first of the
/// two lists read again holds the Events of External Secrets: it says nothing of the others.
#[test]
fn a_list_of_the_events_replaces_what_it_lists_alone() {
    let (mut engine, events) = open_pages();
    let mut page = Page::default();
    let mut now = START;
    let mut said = |engine: &mut Engine| {
        now += OVERVIEW_SUMMARY_INTERVAL_MS;
        engine.tick(now);
        page.take(&events, |_, _| {});
        let warnings = &page.summary.as_ref().expect("a summary").warnings;
        let mut reasons: Vec<String> = (warnings.latest.iter())
            .map(|event| event.reason.clone())
            .collect();
        reasons.sort();
        reasons
    };
    let all = scope(Kind::Event, None);
    let give = |engine: &mut Engine, op: DeltaOp, held: &[&serde_json::Value]| {
        for event in held {
            let delta = Delta {
                object: Some(serde_json::value::to_raw_value(event).expect("JSON")),
                ..delta(&all, op, None, START)
            };
            engine.apply_delta(&delta, START);
        }
    };
    let first = |engine: &mut Engine, held: &[&serde_json::Value]| {
        tell(engine, &all, DeltaOp::InitStarted, None, START);
        give(engine, DeltaOp::InitApplied, held);
        tell(engine, &all, DeltaOp::InitDone, None, START);
    };
    let (old, new) = (
        event_about("ExternalSecret", "UpdateFailed"),
        event_about("ExternalSecret", "Denied"),
    );
    let (loops, rebooted) = (
        event_about("Pod", "BackOff"),
        event_about("Node", "Rebooted"),
    );
    engine.note_watched(&all);
    first(&mut engine, &[&old]);
    engine.note_warnings(WarningList::Started, START);
    give(&mut engine, DeltaOp::Applied, &[&old, &loops, &rebooted]);
    engine.note_warnings(WarningList::Read, START);
    let read = ["BackOff", "Rebooted", "UpdateFailed"];
    assert_eq!(said(&mut engine), read);

    let relist = Some(Code::WatchRelist);
    tell(&mut engine, &all, DeltaOp::WatchError, relist, START);
    first(&mut engine, &[&new]);
    let kept = ["BackOff", "Denied", "Rebooted"];
    assert_eq!(said(&mut engine), kept, "until the second list");
    engine.note_warnings(WarningList::Started, START);
    give(&mut engine, DeltaOp::Applied, &[&new, &rebooted]);
    assert_eq!(said(&mut engine), kept, "until all of it came");
    engine.note_warnings(WarningList::Read, START);
    assert_eq!(said(&mut engine), ["Denied", "Rebooted"]);

    // Refused: nobody says any more what became of them, but in a namespace read by itself.
    let mut other = loops.clone();
    other["metadata"]["namespace"] = json!("web");
    other["reason"] = json!("Killing");
    let web = scope(Kind::Event, Some("web"));
    let of_web = |op: DeltaOp, held: Option<&serde_json::Value>| Delta {
        object: held.map(|held| serde_json::value::to_raw_value(held).expect("JSON")),
        ..delta(&web, op, None, START)
    };
    for (op, held) in [
        (DeltaOp::InitStarted, None),
        (DeltaOp::InitApplied, Some(&other)),
        (DeltaOp::InitDone, None),
    ] {
        engine.apply_delta(&of_web(op, held), START);
    }
    assert_eq!(said(&mut engine), ["Denied", "Killing", "Rebooted"]);
    let refused = Some(Code::RbacForbidden);
    tell(&mut engine, &all, DeltaOp::WatchError, refused, START);
    engine.note_warnings(WarningList::Refused, START);
    assert_eq!(said(&mut engine), ["Denied", "Killing"]);
}

/// A Pod of `shop` that cannot pull its image.
fn stuck_pod(number: i64) -> serde_json::Value {
    json!({
        "metadata": {"name": format!("web-{number}"), "namespace": "shop",
            "uid": format!("00000000-0000-0000-0000-{number:012}")},
        "spec": {"containers": [{"name": "app"}]},
        "status": {"phase": "Pending", "containerStatuses": [{"name": "app",
            "ready": false, "restartCount": 0, "image": "app", "imageID": "",
            "state": {"waiting": {"reason": "ImagePullBackOff"}}}]},
    })
}

fn tell_pod(engine: &mut Engine, op: DeltaOp, pod: &serde_json::Value, now: UnixMillis) {
    let delta = Delta {
        seq: 1,
        at_ms: now,
        kind: Kind::Pod,
        namespace: None,
        op,
        object: Some(serde_json::value::to_raw_value(pod).expect("JSON")),
        error: None,
    };
    engine.apply_delta(&delta, now);
}

/// Pods read again after a silence (a sleep, a lost connection): "Vérifié à" is not said over a
/// list made from the old ones, whenever the other sources made the list leave.
#[test]
fn pods_that_come_back_are_in_the_list_before_the_summary_says_that_they_are_live() {
    for shift in 0..ISSUES_INTERVAL_MS / TICK {
        let (mut engine, events) = open_pages();
        let pods = scope(Kind::Pod, None);
        list_nothing(&mut engine, &pods, START);
        let mut page = Page::default();
        for step in 0..180 {
            let now = START + step * TICK;
            if step == 20 {
                let lost = Some(Code::WatchError);
                tell(&mut engine, &pods, DeltaOp::WatchError, lost, now);
            }
            if step == 70 {
                engine.apply_overview_reading(&ProbeOutcome {
                    probe: Probe::Nodes,
                    at: now,
                    result: no_problem(Probe::Nodes),
                });
            }
            if step == 72 + shift {
                tell(&mut engine, &pods, DeltaOp::InitStarted, None, now);
                tell_pod(&mut engine, DeltaOp::InitApplied, &stuck_pod(1), now);
                tell(&mut engine, &pods, DeltaOp::InitDone, None, now);
            }
            engine.tick(now);
            page.take(&events, |list, summary| {
                let live = step > 70 && summary.pods.freshness.is_live();
                assert!(
                    !live || list.counts.open() == 1,
                    "live at {step}, shift {shift}: {list:?}"
                );
            });
        }
        let summary = page.summary.expect("a summary");
        assert!(summary.pods.freshness.is_live());
    }
}

/// An account that reads some namespaces only drops one while the app is away: the next session
/// does not watch it, and nothing waits for it.
#[test]
fn a_namespace_dropped_while_the_app_was_away_is_not_awaited() {
    let (mut engine, _events) = open_pages();
    let mut now = START;
    let mut unanswered = |engine: &mut Engine| {
        now += TICK;
        engine.tick(now);
        let pods = |source: &&IssueSource| **source == IssueSource::Pods;
        engine.issue_list().unanswered.iter().filter(pods).count()
    };
    let pods = scope(Kind::Pod, None);
    let web = scope(Kind::Pod, Some("web"));
    let data = scope(Kind::Pod, Some("data"));
    let refused = |engine: &mut Engine| {
        engine.note_watched(&pods);
        let code = Some(Code::RbacForbidden);
        tell(engine, &pods, DeltaOp::WatchError, code, START);
    };
    refused(&mut engine);
    engine.note_watched(&web);
    list_nothing(&mut engine, &web, START);
    engine.note_watched(&data);
    assert_eq!(unanswered(&mut engine), 1);
    for of in [&web, &data] {
        let lost = Some(Code::WatchError);
        tell(&mut engine, of, DeltaOp::WatchError, lost, START);
    }

    refused(&mut engine);
    engine.note_watched(&web);
    list_nothing(&mut engine, &web, START);
    assert_eq!(unanswered(&mut engine), 0);
    // Picked again: it was never read.
    engine.note_watched(&data);
    assert_eq!(unanswered(&mut engine), 1);
    list_nothing(&mut engine, &data, START);
    assert_eq!(unanswered(&mut engine), 0);
}

/// Two lists fill the Events of the cluster, and the first holds only those of External Secrets.
#[test]
fn the_events_are_read_once_both_of_their_lists_have_answered() {
    let (mut engine, events) = open_pages();
    let mut page = Page::default();
    let mut now = START;
    let mut said = |engine: &mut Engine| {
        now += OVERVIEW_SUMMARY_INTERVAL_MS;
        engine.tick(now);
        page.take(&events, |_, _| {});
        let warnings = &page.summary.as_ref().expect("a summary").warnings;
        (warnings.freshness.clone(), warnings.failed)
    };
    let all = scope(Kind::Event, None);
    let fails = |engine: &mut Engine, code: Code| {
        tell(engine, &all, DeltaOp::WatchError, Some(code), START);
    };
    engine.note_watched(&all);
    assert_eq!(said(&mut engine), (Freshness::Untracked, false));
    // A failure is an answer: they were not read, until both lists are after all.
    fails(&mut engine, Code::WatchError);
    let failed = (Freshness::Untracked, true);
    assert_eq!(said(&mut engine), failed);
    list_nothing(&mut engine, &all, START);
    engine.note_watched(&all);
    assert_eq!(said(&mut engine), failed);
    engine.note_warnings(WarningList::Started, START);
    engine.note_warnings(WarningList::Read, START);
    let read = (Freshness::Live, false);
    assert_eq!(said(&mut engine), read);
    // Read again in the normal course of things: nobody waits for it.
    fails(&mut engine, Code::WatchRelist);
    let old = Freshness::PossiblyStale { last_proof: START };
    assert_eq!(said(&mut engine), (old, false));
    engine.note_watched(&all);
    list_nothing(&mut engine, &all, START);
    assert_eq!(said(&mut engine), read);

    // The second list alone fails: the first one, of External Secrets, does not stand for it.
    let (mut second, events) = open_pages();
    second.note_watched(&all);
    list_nothing(&mut second, &all, START);
    fails(&mut second, Code::WatchError);
    tell(&mut second, &all, DeltaOp::Heartbeat, None, START);
    second.tick(START + TICK);
    let mut page = Page::default();
    page.take(&events, |_, _| {});
    let warnings = page.summary.expect("a summary").warnings;
    assert!(warnings.failed && warnings.freshness != Freshness::Live);

    let (mut refused, events) = open_pages();
    refused.note_watched(&all);
    fails(&mut refused, Code::RbacForbidden);
    refused.tick(START + TICK);
    let mut page = Page::default();
    page.take(&events, |_, _| {});
    let summary = page.summary.expect("a summary");
    let forbidden = Freshness::Forbidden { at: START };
    assert_eq!(summary.warnings.freshness, forbidden);
}

/// Pods that move all the time send a list every 5 s at most, not one per tick.
#[test]
fn an_ordinary_change_waits_for_the_interval() {
    let (mut engine, events) = open_pages();
    let pods = scope(Kind::Pod, None);
    list_nothing(&mut engine, &pods, START);
    engine.tick(START);
    let mut page = Page::default();
    page.take(&events, |_, _| {});
    let before = page.lists;
    let steps = 200;
    for step in 1..=steps {
        let now = START + step * TICK;
        tell_pod(&mut engine, DeltaOp::Applied, &stuck_pod(step), now);
        engine.tick(now);
        page.take(&events, |_, _| {});
    }
    let most = usize::try_from(steps * TICK / ISSUES_INTERVAL_MS).expect("a few");
    let sent = page.lists - before;
    assert!(sent > 0 && sent <= most, "{sent} lists for {most}");
}
