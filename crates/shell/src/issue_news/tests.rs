//! The rule of the notifications, with a clock the tests move.

use kd_api::issues::{
    Affected, Issue, IssueArea, IssueFacts, IssueId, IssueObject, IssueReason, IssueSeverity,
};
use kd_api::overview::KindReadings;
use kd_api::{Kind, ObjectKey};
use kd_core::issues::IssueTracker;
use kd_core::model::{State, StateFixture};
use serde_json::json;

use super::*;
use IssueReason::{
    ApplicationDegraded, ApplicationOutOfSync, CertificateExpired, CertificateRenewalOverdue,
    ContainerFailed, CrashLoopBackOff, DeploymentUnavailable, ExternalSecretFailing,
    SecretStoreDenied,
};
use IssueSeverity::{Critical, NeedsAttention};

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;

/// An issue on the `Deployment` `name`.
fn on(name: &str, reason: IssueReason, severity: IssueSeverity) -> Issue {
    let key = ObjectKey::namespaced(Kind::Pod, "checkout", name);
    Issue {
        id: IssueId::new("Deployment", &key, reason),
        severity,
        reason,
        area: IssueArea::Workloads,
        cause: IssueObject {
            key,
            kind: "Deployment".to_string(),
            state: None,
            message: None,
            message_at: None,
        },
        facts: IssueFacts::default(),
        since: None,
        since_observed: false,
        affected: Affected::default(),
        warnings: 0,
        members: Vec::new(),
        chain: None,
        chain_cause: None,
    }
}

/// A crash loop of `name`.
fn crash(name: &str) -> Issue {
    on(name, CrashLoopBackOff, Critical)
}

/// An issue rooted at `name` that gathers `members`.
fn gathers(name: &str, members: &[&Issue]) -> Issue {
    Issue {
        members: members.iter().map(|issue| issue.id.clone()).collect(),
        ..on(name, SecretStoreDenied, Critical)
    }
}

/// The rule, its clock, and whether the window is behind the others with the switch on.
struct Desk {
    news: IssueNews,
    now: i64,
    listening: bool,
}

impl Desk {
    /// Connected since a while: what `open` holds is learnt.
    fn after_learning(open: &[Issue]) -> Desk {
        let mut desk = Desk {
            news: IssueNews::default(),
            now: 1_000_000,
            listening: true,
        };
        assert_eq!(desk.rings(open, LEARN_MS), Vec::<Vec<String>>::new());
        desk
    }

    /// Looks at `open` every five seconds for `span`; the names of each notification.
    fn rings(&mut self, open: &[Issue], span: i64) -> Vec<Vec<String>> {
        let mut rings = Vec::new();
        let end = self.now + span;
        while self.now < end {
            let news = self.news.look(open, true, self.listening, self.now);
            if !news.is_empty() {
                rings.push(news.into_iter().map(|issue| issue.cause.key.name).collect());
            }
            self.now += LOOK_EVERY_MS;
        }
        rings
    }
}

/// No notification.
const SILENCE: [Vec<String>; 0] = [];

#[test]
fn what_was_there_at_the_connection_is_never_announced() {
    let mut desk = Desk::after_learning(&[crash("old")]);
    assert_eq!(desk.rings(&[crash("old")], 60 * MINUTE), SILENCE);
    // A reading that comes late, still in the first two minutes, is learnt too.
    let mut late = Desk {
        news: IssueNews::default(),
        now: 0,
        listening: true,
    };
    assert_eq!(late.rings(&[], MINUTE), SILENCE);
    assert_eq!(late.rings(&[crash("late")], 60 * MINUTE), SILENCE);
}

#[test]
fn the_first_lists_may_take_their_time() {
    let mut news = IssueNews::default();
    for minute in 0..30 {
        assert!(
            news.look(&[crash("old")], false, true, minute * MINUTE)
                .is_empty()
        );
    }
    let mut desk = Desk {
        news,
        now: 30 * MINUTE,
        listening: true,
    };
    assert_eq!(desk.rings(&[crash("old")], 60 * MINUTE), SILENCE);
}

#[test]
fn a_critical_issue_rings_once_after_a_minute() {
    let mut desk = Desk::after_learning(&[]);
    assert_eq!(desk.rings(&[crash("api")], CRITICAL_AFTER_MS), SILENCE);
    assert_eq!(desk.rings(&[crash("api")], 24 * 60 * MINUTE), [["api"]]);
}

#[test]
fn an_issue_that_needs_attention_rings_after_five_minutes() {
    let late = on("shop", ApplicationOutOfSync, NeedsAttention);
    let mut desk = Desk::after_learning(&[]);
    let open = [late];
    assert_eq!(desk.rings(&open, ATTENTION_AFTER_MS), SILENCE);
    assert_eq!(desk.rings(&open, 60 * MINUTE), [["shop"]]);
}

#[test]
fn a_problem_that_does_not_last_says_nothing() {
    let mut desk = Desk::after_learning(&[]);
    for _ in 0..20 {
        assert_eq!(desk.rings(&[crash("api")], 40 * SECOND), SILENCE);
        assert_eq!(desk.rings(&[], 2 * MINUTE), SILENCE);
    }
}

/// Away for less than a minute, the issue has not left: its minute goes on.
#[test]
fn a_brief_recovery_does_not_start_the_wait_again() {
    let mut desk = Desk::after_learning(&[]);
    assert_eq!(desk.rings(&[crash("api")], 40 * SECOND), SILENCE);
    assert_eq!(desk.rings(&[], 15 * SECOND), SILENCE);
    assert_eq!(desk.rings(&[crash("api")], 10 * SECOND), [["api"]]);
}

#[test]
fn a_pod_in_and_out_of_failure_rings_once() {
    let mut desk = Desk::after_learning(&[]);
    assert_eq!(desk.rings(&[crash("api")], 5 * MINUTE), [["api"]]);
    for _ in 0..20 {
        assert_eq!(desk.rings(&[], 20 * MINUTE), SILENCE);
        // Its reason moves with the state of its container.
        let failed = on("api", ContainerFailed, Critical);
        assert_eq!(desk.rings(&[failed], 5 * MINUTE), SILENCE);
        assert_eq!(desk.rings(&[crash("api")], 5 * MINUTE), SILENCE);
    }
    // Half an hour without a problem: the next one is another.
    assert_eq!(desk.rings(&[], QUIET_MS + MINUTE), SILENCE);
    assert_eq!(desk.rings(&[crash("api")], 5 * MINUTE), [["api"]]);
}

/// A Pod whose container, without a readiness probe, is started again 20 seconds after each
/// crash: `at` after the last one.
fn crash_looping(at: i64, crashed: i64) -> State {
    let state = if at < 20 * SECOND {
        json!({"waiting": {"reason": "CrashLoopBackOff"}})
    } else {
        json!("running")
    };
    let pod: StateFixture = serde_json::from_value(json!({
        "pods": [{
            "meta": {"name": "api-0", "namespace": "checkout", "created_at": 1},
            "phase": "Running",
            "container_statuses": [{
                "name": "api",
                "ready": state == "running",
                "restart_count": 4,
                "state": state,
                "last_terminated": {"reason": "Error", "exit_code": 1, "finished_at": crashed},
            }],
        }],
        "freshness": [{"kind": "Pod", "freshness": {"state": "live"}}],
    }))
    .expect("a state");
    pod.into_state()
}

/// Its Pod is ready as long as it runs, and never fails for a whole minute.
#[test]
fn a_crash_loop_rings_once_and_not_at_each_restart() {
    for run in [2 * MINUTE, 9 * MINUTE] {
        let mut desk = Desk::after_learning(&[]);
        let start = desk.now;
        let mut tracker = IssueTracker::new(start);
        let mut rings = 0;
        while desk.now < start + 60 * MINUTE {
            let at = (desk.now - start) % run;
            let state = crash_looping(at, desk.now - at);
            tracker.note_all();
            tracker.recompute(&state, &KindReadings::default(), desk.now);
            let open = tracker.open_issues().to_vec();
            // Open from the second time it is found.
            let found = usize::from(desk.now > start);
            assert_eq!(open.len(), found, "{at} ms after a crash");
            rings += desk.rings(&open, LOOK_EVERY_MS).len();
        }
        assert_eq!(rings, 1, "a run of {run} ms");
    }
}

#[test]
fn several_at_once_make_one_notification() {
    let open = ["a", "b", "c", "d"].map(crash);
    let mut desk = Desk::after_learning(&[]);
    assert_eq!(desk.rings(&open, 60 * MINUTE), [["a", "b", "c", "d"]]);
}

/// After a notification, the next one waits, and holds only what is still open.
#[test]
fn the_next_notification_waits_and_gathers() {
    let mut desk = Desk::after_learning(&[]);
    assert_eq!(desk.rings(&[crash("a")], 65 * SECOND), [["a"]]);
    let burst = ["a", "b", "c", "brief"].map(crash);
    assert_eq!(desk.rings(&burst, 2 * MINUTE), SILENCE);
    let left = ["a", "b", "c"].map(crash);
    assert_eq!(desk.rings(&left, 60 * MINUTE), [["b", "c"]]);
}

#[test]
fn what_happens_in_front_of_the_user_is_not_announced_later() {
    let mut desk = Desk::after_learning(&[]);
    desk.listening = false;
    assert_eq!(desk.rings(&[crash("seen")], 5 * MINUTE), SILENCE);
    // It started in front of the user, who left before its minute was over.
    let open = [crash("seen"), crash("fresh")];
    assert_eq!(desk.rings(&open, 30 * SECOND), SILENCE);
    desk.listening = true;
    assert_eq!(desk.rings(&open, 60 * MINUTE), [["fresh"]]);
}

/// A known problem that gets worse for another reason is said, once; for the same reason
/// it is the same issue.
#[test]
fn a_known_issue_rings_again_only_when_it_turns_critical_for_another_reason() {
    let overdue = on("tls", CertificateRenewalOverdue, NeedsAttention);
    let expired = on("tls", CertificateExpired, Critical);
    let mut desk = Desk::after_learning(std::slice::from_ref(&overdue));
    assert_eq!(
        desk.rings(std::slice::from_ref(&overdue), 10 * MINUTE),
        SILENCE
    );
    assert_eq!(
        desk.rings(std::slice::from_ref(&expired), CRITICAL_AFTER_MS),
        SILENCE
    );
    assert_eq!(
        desk.rings(std::slice::from_ref(&expired), 10 * MINUTE),
        [["tls"]]
    );
    assert_eq!(desk.rings(&[overdue], 10 * MINUTE), SILENCE);
    assert_eq!(desk.rings(&[expired], 10 * MINUTE), SILENCE);

    let partly = on("api", DeploymentUnavailable, NeedsAttention);
    let wholly = on("api", DeploymentUnavailable, Critical);
    let mut desk = Desk::after_learning(&[partly]);
    assert_eq!(desk.rings(&[wholly], 60 * MINUTE), SILENCE);
}

/// An Application is Degraded for a few seconds at each rollout.
#[test]
fn turning_critical_must_last_too() {
    let waiting = on("shop", ApplicationOutOfSync, NeedsAttention);
    let degraded = on("shop", ApplicationDegraded, Critical);
    let mut desk = Desk::after_learning(std::slice::from_ref(&waiting));
    for _ in 0..10 {
        assert_eq!(
            desk.rings(std::slice::from_ref(&degraded), 40 * SECOND),
            SILENCE
        );
        assert_eq!(
            desk.rings(std::slice::from_ref(&waiting), 40 * SECOND),
            SILENCE
        );
    }
}

#[test]
fn a_root_cause_found_after_its_issues_says_nothing_new() {
    let first = on("db", ExternalSecretFailing, Critical);
    let second = on("cache", ExternalSecretFailing, Critical);
    let both = [first.clone(), second.clone()];
    let mut desk = Desk::after_learning(&[]);
    assert_eq!(desk.rings(&both, 5 * MINUTE), [["db", "cache"]]);
    let store = gathers("vault", &[&first, &second]);
    assert_eq!(desk.rings(&[store], 10 * MINUTE), SILENCE);
    assert_eq!(desk.rings(&both, 10 * MINUTE), SILENCE);
}

#[test]
fn an_announced_root_cause_covers_what_it_gathers() {
    let first = on("db", ExternalSecretFailing, Critical);
    let second = on("cache", ExternalSecretFailing, Critical);
    let mut desk = Desk::after_learning(&[]);
    let store = gathers("vault", &[&first]);
    assert_eq!(desk.rings(&[store], 10 * MINUTE), [["vault"]]);
    let larger = gathers("vault", &[&first, &second]);
    assert_eq!(desk.rings(&[larger], 10 * MINUTE), SILENCE);
    // The merge splits while a watch is stale.
    assert_eq!(desk.rings(&[first, second], 10 * MINUTE), SILENCE);
}

/// One secret already failed: the store that takes twenty others down is news.
#[test]
fn a_root_cause_with_one_known_issue_is_still_news() {
    let old = on("old", ExternalSecretFailing, Critical);
    let fresh = on("fresh", ExternalSecretFailing, Critical);
    let mut desk = Desk::after_learning(std::slice::from_ref(&old));
    let store = gathers("vault", &[&old, &fresh]);
    let open = [store];
    assert_eq!(desk.rings(&open, CRITICAL_AFTER_MS), SILENCE);
    assert_eq!(desk.rings(&open, 10 * MINUTE), [["vault"]]);
}

/// Another partition of the engine starts empty and fills again.
#[test]
fn a_new_partition_is_learnt_and_what_was_known_stays_known() {
    let mut desk = Desk::after_learning(&[]);
    assert_eq!(desk.rings(&[crash("api")], 5 * MINUTE), [["api"]]);
    desk.news.learn_again();
    let open = [crash("api"), crash("other")];
    assert_eq!(desk.rings(&open, 60 * MINUTE), SILENCE);
    let more = [crash("api"), crash("other"), crash("new")];
    assert_eq!(desk.rings(&more, 5 * MINUTE), [["new"]]);
}

/// The clock of the Mac goes back an hour: nothing rings for it, and nothing goes silent.
#[test]
fn a_clock_set_back_does_not_silence_the_next_issue() {
    let mut desk = Desk::after_learning(&[]);
    assert_eq!(desk.rings(&[crash("a")], 5 * MINUTE), [["a"]]);
    desk.now -= 60 * MINUTE;
    let open = [crash("a"), crash("b")];
    assert_eq!(desk.rings(&open, 5 * MINUTE), [["b"]]);
}

/// What an issue waited before the clock went back counts.
#[test]
fn a_clock_set_back_does_not_make_an_issue_wait_longer() {
    for (issue, after) in [
        (crash("a"), CRITICAL_AFTER_MS),
        (
            on("a", DeploymentUnavailable, NeedsAttention),
            ATTENTION_AFTER_MS,
        ),
    ] {
        let mut desk = Desk::after_learning(&[]);
        let open = [issue];
        assert_eq!(desk.rings(&open, after / 2), SILENCE);
        desk.now -= 60 * MINUTE;
        assert_eq!(desk.rings(&open, after / 2), [["a"]]);
    }
}

#[test]
fn it_looks_every_five_seconds() {
    let mut news = IssueNews::default();
    assert!(news.due(0));
    let _ = news.look(&[], true, true, 0);
    assert!(!news.due(LOOK_EVERY_MS - 1));
    assert!(news.due(LOOK_EVERY_MS));
    assert!(news.due(-MINUTE), "the clock was set back");
}
