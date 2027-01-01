//! Two incident reports on the problems of [`super::issue_list`], with every answer in: the
//! `checkout-api` Deployment that crashes since its new version, and the SecretStore that AWS
//! refuses, whose Pods never started. Invented, as every fixture.

use std::sync::Arc;

use kd_api::changes::{
    Change, ChangeFocus, ChangeGap, ChangeId, ChangeLine, ChangeList, ChangeQuery, ChangeWhat,
    FOCUS_AFTER_MS, FOCUS_BEFORE_MS, GapReason,
};
use kd_api::detail::{ContainerRole, ContainerStateView, ContainerView, LastTerminatedView};
use kd_api::incident::{
    IncidentContainer, IncidentEvent, IncidentFacts, IncidentLine, IncidentLog,
};
use kd_api::issues::{Issue, IssueList, IssueSource};
use kd_api::usage::{Meter, Meters, UsageState};
use kd_api::usage_history::HistoryPoint;
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_catalog::Catalog;

use super::{ESO_NOW, FIXTURE_CONTEXT, fixture_contexts, issue_list};
use crate::incident::{Around, Chain, IncidentUi, Readings, Subject};
use crate::source::Fixture;
use crate::state::UiState;
use crate::why_chain::{Gravity, NodeInput, node_chain};

const MINUTE: i64 = 60_000;

/// `minutes` before the clock of the Issues screen.
pub fn ago(minutes: i64) -> UnixMillis {
    ESO_NOW - minutes * MINUTE
}

/// The Pod of [`crash`] whose logs are read.
pub fn crash_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "checkout", "checkout-api-5b7d9f-k2x9p")
}

/// The problem `name` of [`issue_list`].
pub fn problem(name: &str) -> Issue {
    let mut issue = issue_list()
        .open
        .into_iter()
        .find(|issue| issue.cause.key.name == name)
        .expect("a problem of the list");
    if name == "checkout-api" {
        issue.cause.message = Some("back-off 5m0s restarting failed container=api".to_string());
        issue.cause.message_at = Some(ago(4));
        issue.affected.sample = vec![crash_pod()];
    }
    issue
}

/// The report of `issue`, as the page of the problems opens it: the account may not read the
/// sources `unreadable`, and the reading of the sources `failed` did not end well.
pub fn subject(
    catalog: &Catalog,
    issue: &Issue,
    unreadable: Vec<IssueSource>,
    failed: Vec<IssueSource>,
) -> Subject {
    let issues = IssueList {
        unreadable,
        failed,
        ..issue_list()
    };
    let contexts = fixture_contexts(ESO_NOW);
    let kind_name = |kind: Kind| kind.as_str().to_string();
    let around = Around {
        catalog,
        now: ESO_NOW,
        context: contexts
            .iter()
            .find(|context| context.name == FIXTURE_CONTEXT),
        issues: Some(&issues),
        kind_name: &kind_name,
    };
    let chain = match issue.chain.as_deref() {
        Some(document) => Chain {
            outcome: catalog.outcome_text(document, ESO_NOW),
            copy: catalog.chain_copy(document, false, Some(FIXTURE_CONTEXT), ESO_NOW),
        },
        None => {
            let headline = crate::issues::title(catalog, issue, ESO_NOW);
            let input = NodeInput {
                key: &issue.cause.key,
                kind: &issue.cause.kind,
                state: issue.cause.state.as_deref(),
                message: issue.cause.message.as_deref(),
                message_at: issue.cause.message_at,
                gravity: Some(Gravity::Critical),
                headline: &headline,
                affected: None,
                since: None,
                reveal: "incident",
            };
            let chain = node_chain(catalog, input, Some(FIXTURE_CONTEXT));
            Chain {
                outcome: chain.outcome,
                copy: chain.copy,
            }
        }
    };
    Subject::of_issue(&around, issue, None, Some(chain))
}

fn change(record: u64, minutes: i64, kind: &str, name: &str, what: ChangeWhat) -> ChangeLine {
    ChangeLine::Change(Box::new(Change {
        id: ChangeId { record, end: false },
        at: ago(minutes),
        exact: true,
        unseen: false,
        object: super::changes::object(kind, "checkout", name),
        kind: kind.to_string(),
        deploys_to: None,
        what,
    }))
}

/// What changed around `failure`, with a time the app was closed.
fn changes(failure: &ChangeFocus, lines: Vec<ChangeLine>) -> ChangeList {
    ChangeList {
        at: ESO_NOW,
        query: ChangeQuery {
            focus: Some(failure.clone()),
            ..ChangeQuery::default()
        },
        from: failure.at - FOCUS_BEFORE_MS,
        to: failure.at + FOCUS_AFTER_MS,
        lines,
        current: Some(ChangeId {
            record: 9,
            end: false,
        }),
        ..ChangeList::default()
    }
}

fn warning(kind: &str, name: &str, reason: &str, message: &str, count: u32) -> IncidentEvent {
    IncidentEvent {
        kind: kind.to_string(),
        namespace: Some("checkout".to_string()),
        name: name.to_string(),
        objects: 1,
        reason: Some(reason.to_string()),
        message: Some(message.to_string()),
        count,
        first_at: ago(160),
        last_at: ago(4),
    }
}

fn container(state: &str, restarts: u32) -> ContainerView {
    ContainerView {
        name: "api".to_string(),
        role: ContainerRole::Regular,
        ready: false,
        started: Some(false),
        restart_count: restarts,
        state: ContainerStateView::Waiting {
            reason: Some(state.to_string()),
            message: None,
        },
        last_terminated: (restarts > 0).then(|| LastTerminatedView {
            reason: Some("OOMKilled".to_string()),
            exit_code: 137,
            finished_at: Some(ago(4)),
        }),
        previous_by_default: restarts > 0,
        image: None,
        ports: Vec::new(),
        meters: Meters::default(),
    }
}

/// The last lines of the run that crashed: 40 of them, a password hidden in one.
fn log() -> Vec<IncidentLine> {
    let said = [
        "INFO  checkout-api 2.4.0 starting",
        "INFO  price cache: loading every tariff in memory (new in 2.4.0)",
        "WARN  db pool lost, connecting again to postgres://[REDACTED]db:5432/shop",
        "WARN  heap 402 MiB, 61% of tariffs loaded",
        "WARN  heap 471 MiB, 78% of tariffs loaded",
        "WARN  heap 498 MiB, 84% of tariffs loaded",
        "WARN  GC overhead, 91% of the last second",
        "ERROR cannot allocate 16 MiB",
    ];
    let earlier = (1..=32).map(|tariff| format!("DEBUG tariff {tariff} read"));
    let lines = said[..2]
        .iter()
        .map(|line| (*line).to_string())
        .chain(earlier)
        .chain(said[2..].iter().map(|line| (*line).to_string()));
    lines
        .enumerate()
        .map(|(index, text)| IncidentLine {
            at: Some(ago(4) - 20_000 + index as i64 * 500),
            hidden: u32::from(text.contains("[REDACTED]")),
            text,
        })
        .collect()
}

/// Its CPU and memory: calm before the new version, at the limit a few minutes after.
fn readings() -> Readings {
    let used = [
        (170, 40, 188),
        (169, 42, 190),
        (166, 610, 402),
        (164, 910, 511),
        (90, 350, 344),
        (1, 380, 342),
    ];
    let limit = |limit| Meter {
        limit,
        ..Meter::default()
    };
    Readings {
        pod: crash_pod(),
        points: used
            .iter()
            .map(|(minutes, cpu, memory)| HistoryPoint {
                at: ago(*minutes),
                cpu_milli: Some(*cpu),
                memory_mib: Some(*memory),
            })
            .collect(),
        meters: Some(Meters {
            cpu: limit(None),
            memory: limit(Some(512)),
        }),
        state: UsageState::Ready,
        asked: None,
        failed: None,
    }
}

/// The report of the Deployment that crashes, every part in.
pub fn crash(catalog: &Catalog) -> IncidentUi {
    let mut report = IncidentUi::new(subject(
        catalog,
        &problem("checkout-api"),
        Vec::new(),
        Vec::new(),
    ));
    let image = |tag: &str| Some(format!("registry.example.com/checkout/api:{tag}"));
    let failing = ChangeWhat::Failing {
        pods: 4,
        reasons: vec!["CrashLoopBackOff".to_string()],
        lasted: None,
    };
    let lines = vec![
        change(9, 168, "Deployment", "checkout-api", failing),
        change(
            8,
            170,
            "Deployment",
            "checkout-api",
            ChangeWhat::Version {
                number: Some(12),
                image: image("2.4.0"),
                before: image("2.3.9"),
            },
        ),
        change(
            7,
            171,
            "Application",
            "checkout",
            ChangeWhat::Synced {
                revision: Some("4f1c2a4d0b7e96c1530f8a2be7d49c6601fa35d8".to_string()),
                automated: Some(true),
            },
        ),
        ChangeLine::Gap(ChangeGap {
            from: ago(217),
            to: Some(ago(203)),
            reason: GapReason::Closed,
        }),
    ];
    report.changes = Some(Arc::new(changes(&report.subject.focus, lines)));
    let pod = crash_pod().name;
    report.facts = Some(Arc::new(IncidentFacts {
        id: report.id,
        events: vec![
            IncidentEvent {
                objects: 4,
                ..warning(
                    "Pod",
                    &pod,
                    "BackOff",
                    "Back-off restarting failed container api",
                    148,
                )
            },
            warning(
                "Pod",
                "checkout-api-5b7d9f-m8q4t",
                "Unhealthy",
                "Readiness probe failed: connection refused",
                12,
            ),
        ],
        more_events: 0,
        events_refused: false,
        events_failed: false,
        container: Some(Box::new(IncidentContainer {
            pod: crash_pod(),
            view: container("CrashLoopBackOff", 36),
        })),
        log: IncidentLog::Read {
            previous: true,
            lines: log(),
            more: false,
        },
    }));
    report.readings = Some(Arc::new(readings()));
    report
}

/// The report of the SecretStore that AWS refuses: its Pods never started, so there is no log
/// and nothing was measured, the account may not read the Applications, and the reading of the
/// Deployments failed.
pub fn denied(catalog: &Catalog) -> IncidentUi {
    let store = problem(super::FAILING_STORE);
    let mut report = IncidentUi::new(subject(
        catalog,
        &store,
        vec![IssueSource::Applications],
        vec![IssueSource::Deployments],
    ));
    report.changes = Some(Arc::new(changes(&report.subject.focus, Vec::new())));
    let pod = "checkout-api-7f9c4d-x2k8q";
    report.facts = Some(Arc::new(IncidentFacts {
        id: report.id,
        events: vec![
            warning(
                "ExternalSecret",
                "db-creds",
                "UpdateFailed",
                "error processing spec.data[0]: AccessDenied",
                54,
            ),
            warning(
                "Pod",
                pod,
                "Failed",
                "couldn't find key password in Secret checkout/db-creds",
                158,
            ),
        ],
        more_events: 2,
        events_refused: false,
        events_failed: false,
        container: Some(Box::new(IncidentContainer {
            pod: ObjectKey::namespaced(Kind::Pod, "checkout", pod),
            view: container("CreateContainerConfigError", 0),
        })),
        log: IncidentLog::NotStarted {
            reason: Some("CreateContainerConfigError".to_string()),
        },
    }));
    report
}

/// The Issues screen with `report` open over it.
pub fn incident_ui(report: IncidentUi) -> UiState {
    UiState {
        incident: Some(Box::new(report)),
        ..super::issues_ui()
    }
}

/// The cluster behind it.
pub fn incident_view() -> Fixture {
    super::issues_view()
}
