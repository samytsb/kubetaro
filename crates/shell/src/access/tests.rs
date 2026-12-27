//! When the roles and the bindings are read, without a thread and without a cluster.

use std::cell::RefCell;

use kd_api::Params;
use kd_api::access::{AccessGap, AccessQuestion, RbacList};
use kd_api::resources::KindList;
use kd_core::access_rights::Rbac;
use kd_core::engine::EngineChannels;
use kd_core::kinds::builtin_kinds;

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;

struct Sink(RefCell<Vec<Event>>);

impl EventSink for Sink {
    fn waiting(&self) -> usize {
        0
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        self.0.borrow_mut().push(message.body);
        None
    }
}

struct Bench {
    host: AccessHost,
    kinds: KindHost,
    pods: PodIndex,
    context_namespace: Option<&'static str>,
}

fn secrets_of(namespaces: &[&str]) -> Command {
    Command::AskAccess {
        query: AccessQuery::Who {
            question: AccessQuestion::ReadSecrets,
            namespaces: namespaces.iter().map(ToString::to_string).collect(),
        },
    }
}

fn rights_of(account: Account) -> Command {
    Command::AskAccess {
        query: AccessQuery::Account {
            account,
            groups: Vec::new(),
        },
    }
}

/// `alice` reads the Secrets everywhere.
fn whole() -> Reading {
    let mut rbac = Rbac::default();
    rbac.add(
        RbacList::ClusterRoles,
        br#"{"items":[{"metadata":{"name":"r"},
            "rules":[{"apiGroups":[""],"resources":["secrets"],"verbs":["get"]}]}]}"#,
    )
    .expect("a list");
    rbac.add(
        RbacList::ClusterRoleBindings,
        br#"{"items":[{"metadata":{"name":"b"},"roleRef":{"kind":"ClusterRole","name":"r"},
            "subjects":[{"kind":"User","name":"alice"}]}]}"#,
    )
    .expect("a list");
    for list in RbacList::ALL {
        rbac.read_whole(list, None);
    }
    Reading {
        rbac,
        ..Reading::default()
    }
}

/// The RoleBindings of the whole cluster are refused.
fn refused() -> Reading {
    Reading {
        gaps: vec![AccessGap {
            list: RbacList::RoleBindings,
            code: Code::AccessForbidden,
            params: Params::new(),
            read_in: Vec::new(),
        }],
        ..whole()
    }
}

impl Bench {
    fn new() -> Self {
        let list = KindList {
            kinds: builtin_kinds(),
            discovered_at: Some(NOW),
            failure: None,
            namespaces: None,
        };
        Bench {
            host: AccessHost::new(),
            kinds: KindHost::new(&EngineChannels::new(8), list, true),
            pods: PodIndex::new(),
            context_namespace: None,
        }
    }

    /// Sends `command`, then ticks. The reading that starts, if one does.
    fn send(&mut self, command: &Command, now: UnixMillis) -> Option<(u64, Vec<String>)> {
        assert_eq!(self.host.handle(command, false, now), None);
        self.tick(true)
    }

    fn tick(&mut self, connected: bool) -> Option<(u64, Vec<String>)> {
        let sees = Sees {
            kinds: &self.kinds,
            pods: &self.pods,
            context_namespace: self.context_namespace,
        };
        match self.host.tick(connected, sees) {
            Some(AccessTask::Read { id, namespaces }) => Some((id, namespaces)),
            None => None,
            other => panic!("{other:?}"),
        }
    }

    fn answer(&mut self, id: u64, reading: Reading, now: UnixMillis) {
        self.host.apply(AccessInput { id, reading }, now);
    }

    /// The last report sent, if any.
    fn report(&mut self) -> Option<AccessReport> {
        let sink = Sink(RefCell::new(Vec::new()));
        self.host.flush(Generation::default(), &sink);
        match sink.0.take().as_slice() {
            [] => None,
            [Event::AccessUpdated { report }] => Some((**report).clone()),
            other => panic!("{other:?}"),
        }
    }

    /// The names of the people of the last report.
    fn people(&mut self) -> Vec<String> {
        match self.report().expect("a report").answer {
            Some(AccessAnswer::Who(answer)) => answer
                .people
                .rows
                .into_iter()
                .map(|holder| holder.account.name)
                .collect(),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn nothing_is_read_before_a_question_and_the_next_ones_are_answered_at_once() {
    let mut bench = Bench::new();
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.report(), None);
    // Refresh, without a page.
    assert_eq!(bench.send(&Command::RefreshAccess, NOW), None);

    let (id, _) = bench.send(&secrets_of(&[]), NOW).expect("a reading");
    let waiting = bench.report().expect("a report");
    assert!(waiting.reading);
    assert_eq!((waiting.answer, waiting.read_at), (None, None));

    bench.answer(id, whole(), NOW + 1_000);
    assert_eq!(bench.tick(true), None);
    let read = bench.report().expect("a report");
    assert!(!read.reading);
    assert_eq!(read.read_at, Some(NOW + 1_000));
    assert_eq!(read.accounts, [Account::user("alice")]);

    // Another question, then another namespace: the same roles answer.
    let account = rights_of(Account::user("alice"));
    assert_eq!(bench.send(&account, NOW + 2_000), None);
    let report = bench.report().expect("a report");
    assert!(matches!(report.answer, Some(AccessAnswer::Account(_))));
    assert_eq!(bench.send(&secrets_of(&["payments"]), NOW + 3_000), None);
    assert_eq!(bench.people(), ["alice"]);
    // Nothing is said twice.
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.report(), None);
}

#[test]
fn an_old_reading_is_read_again_and_answers_meanwhile() {
    let mut bench = Bench::new();
    let (id, _) = bench.send(&secrets_of(&[]), NOW).expect("a reading");
    bench.answer(id, whole(), NOW);
    bench.tick(true);
    bench.report();

    // It does not get old by itself: only a question or "Refresh" reads.
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.send(&secrets_of(&[]), NOW + FRESH_MS - 1), None);
    bench.report();
    let (id, _) = bench
        .send(&secrets_of(&[]), NOW + FRESH_MS)
        .expect("a reading");
    let report = bench.report().expect("a report");
    assert!(report.reading && report.answer.is_some());
    bench.answer(id, whole(), NOW + FRESH_MS);
    bench.tick(true);

    let (id, _) = bench
        .send(&Command::RefreshAccess, NOW + FRESH_MS + 1)
        .expect("a reading");
    // One at a time.
    assert_eq!(
        bench.send(&Command::RefreshAccess, NOW + FRESH_MS + 2),
        None
    );
    assert_eq!(bench.send(&secrets_of(&["a"]), NOW + FRESH_MS + 2), None);
    bench.answer(id, whole(), NOW + FRESH_MS + 3);
    assert_eq!(bench.tick(true), None);
}

#[test]
fn closing_the_page_stops_the_reading_and_keeps_what_was_read() {
    let mut bench = Bench::new();
    let (id, _) = bench.send(&secrets_of(&[]), NOW).expect("a reading");
    assert_eq!(
        // Whatever its context: it only stops.
        bench.host.handle(&Command::LeaveAccess, true, NOW),
        Some(AccessTask::Cancel),
    );
    bench.answer(id, whole(), NOW);
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.report(), None);

    let (id, _) = bench.send(&secrets_of(&[]), NOW).expect("a reading");
    bench.answer(id, whole(), NOW);
    bench.tick(true);
    assert_eq!(bench.host.handle(&Command::LeaveAccess, false, NOW), None);
    // Back from a role: nothing is read again.
    assert_eq!(bench.send(&secrets_of(&[]), NOW + 60_000), None);
    assert_eq!(bench.people(), ["alice"]);
}

#[test]
fn a_question_of_another_context_is_not_answered() {
    let mut bench = Bench::new();
    assert_eq!(bench.host.handle(&secrets_of(&[]), true, NOW), None);
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.report(), None);
}

#[test]
fn it_waits_for_the_connection_and_starts_again_after_a_cut() {
    let mut bench = Bench::new();
    assert_eq!(bench.host.handle(&secrets_of(&[]), false, NOW), None);
    assert_eq!(bench.tick(false), None);
    assert!(bench.report().expect("a report").reading);
    let (id, _) = bench.tick(true).expect("a reading");

    bench.host.session_ended();
    assert_eq!(bench.tick(false), None);
    assert!(bench.report().expect("a report").reading);
    let (again, _) = bench.tick(true).expect("a reading");
    assert_ne!(id, again);
    // The one of the session before came late.
    bench.answer(id, whole(), NOW + 4);
    assert!(bench.host.kept.is_none());
    bench.answer(again, whole(), NOW + 5);
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.people(), ["alice"]);
    // What was read outlives a cut.
    bench.host.session_ended();
    assert_eq!(bench.tick(true), None);
}

#[test]
fn when_the_cluster_is_refused_each_new_namespace_is_read_once() {
    let mut bench = Bench::new();
    bench.context_namespace = Some("home");
    let (id, namespaces) = bench
        .send(&secrets_of(&["payments"]), NOW)
        .expect("a reading");
    assert_eq!(namespaces, ["payments", "home"]);
    bench.answer(id, refused(), NOW);
    // Asked for, and refused or not: it is not asked again.
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.report().expect("a report").gaps.len(), 1);

    let (id, namespaces) = bench
        .send(&rights_of(Account::service_account("ci", "bot")), NOW)
        .expect("a reading");
    assert_eq!(namespaces, ["ci", "home", "payments"]);
    bench.answer(id, refused(), NOW);
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.send(&secrets_of(&["payments"]), NOW), None);

    // Ten at most, those of the question first, and no reading after the other.
    let many: Vec<String> = (0..30).map(|index| format!("n{index}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let (id, namespaces) = bench.send(&secrets_of(&many), NOW).expect("a reading");
    assert_eq!(namespaces, many[..10]);
    bench.answer(id, refused(), NOW);
    assert_eq!(bench.tick(true), None);
}

#[test]
fn when_everything_is_read_a_new_namespace_asks_for_nothing() {
    let mut bench = Bench::new();
    let (id, _) = bench.send(&secrets_of(&["a"]), NOW).expect("a reading");
    bench.answer(id, whole(), NOW);
    assert_eq!(bench.tick(true), None);
    assert_eq!(bench.send(&secrets_of(&["b"]), NOW), None);
}

/// Ten namespaces are read at most: the one looked at now is always one of them, whatever was
/// looked at before.
#[test]
fn a_namespace_left_out_of_a_reading_is_read_when_it_is_asked_again() {
    let mut bench = Bench::new();
    let mut read: Vec<String> = Vec::new();
    let ten = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    for namespace in ten.into_iter().chain(["z"]).chain(ten) {
        let bot = rights_of(Account::service_account(namespace, "bot"));
        if let Some((id, namespaces)) = bench.send(&bot, NOW) {
            assert!(namespaces.len() <= MAX_NAMESPACES);
            bench.answer(id, refused(), NOW);
            assert_eq!(bench.tick(true), None, "one reading is enough");
            read = namespaces;
        }
        assert!(
            read.iter().any(|own| own == namespace),
            "{namespace} is not in {read:?}"
        );
    }
}

#[test]
fn a_reading_starts_with_every_namespace_of_the_question() {
    let mut bench = Bench::new();
    for namespace in ["a", "b", "c", "x", "y", "z"] {
        let (id, _) = bench
            .send(&secrets_of(&[namespace]), NOW)
            .expect("a reading");
        bench.answer(id, refused(), NOW);
        assert_eq!(bench.tick(true), None);
    }
    // "Refresh" on the last one.
    let (id, namespaces) = bench.send(&Command::RefreshAccess, NOW).expect("a reading");
    assert_eq!(namespaces.first().map(String::as_str), Some("z"));
    assert_eq!(namespaces.len(), 6);
    bench.answer(id, refused(), NOW);
    assert_eq!(bench.tick(true), None);

    // Three that were read, and seven new ones: the ten of them.
    let picked = ["x", "y", "z", "n1", "n2", "n3", "n4", "n5", "n6", "n7"];
    let (_, namespaces) = bench.send(&secrets_of(&picked), NOW).expect("a reading");
    assert_eq!(namespaces, picked);
}

#[test]
fn a_namespace_whose_reading_was_stopped_is_read_when_the_page_opens_again() {
    let mut bench = Bench::new();
    let (id, _) = bench.send(&secrets_of(&["a"]), NOW).expect("a reading");
    bench.answer(id, refused(), NOW);
    assert_eq!(bench.tick(true), None);
    bench.send(&secrets_of(&["z"]), NOW).expect("a reading");
    assert_eq!(
        bench.host.handle(&Command::LeaveAccess, false, NOW),
        Some(AccessTask::Cancel),
    );
    let (_, namespaces) = bench.send(&secrets_of(&["z"]), NOW).expect("a reading");
    assert_eq!(namespaces.first().map(String::as_str), Some("z"));
}

/// The network went while the roles were read.
fn lost() -> Reading {
    Reading {
        gaps: vec![AccessGap {
            list: RbacList::RoleBindings,
            code: Code::WatchUnreachable,
            params: Params::new(),
            read_in: Vec::new(),
        }],
        ..Reading::default()
    }
}

#[test]
fn a_reading_that_the_network_cuts_leaves_the_answer_on_the_page() {
    let mut bench = Bench::new();
    let (id, _) = bench.send(&secrets_of(&[]), NOW).expect("a reading");
    bench.answer(id, whole(), NOW);
    let later = NOW + 60_000;
    let (id, _) = bench
        .send(&Command::RefreshAccess, later)
        .expect("a reading");
    let reading = lost();
    assert!(bench.host.cut(AccessInput { id, reading }, later));
    assert!(bench.host.holds());
    assert_eq!(bench.tick(false), None);
    let kept = bench.report().expect("a report");
    assert_eq!((kept.read_at, kept.reading), (Some(NOW), false));
    assert!(kept.gaps.is_empty(), "{:?}", kept.gaps);
    // It is still to be read.
    assert!(bench.tick(true).is_some());
    let reading = lost();
    assert!(
        !bench.host.cut(AccessInput { id, reading }, later),
        "an old one"
    );
}

#[test]
fn a_first_reading_that_the_network_cuts_says_why_and_is_read_again() {
    let mut bench = Bench::new();
    let (id, _) = bench.send(&secrets_of(&[]), NOW).expect("a reading");
    let reading = lost();
    bench.host.cut(AccessInput { id, reading }, NOW);
    assert!(bench.host.holds(), "or it would be read again and again");
    assert_eq!(bench.tick(false), None);
    let said = bench.report().expect("a report");
    assert_eq!((said.gaps.len(), said.reading), (1, false));
    let (id, _) = bench.tick(true).expect("the network is back");
    let reading = lost();
    bench.host.cut(AccessInput { id, reading }, NOW);
    // The page opened again soon does not take it for an answer.
    bench.host.handle(&Command::LeaveAccess, false, NOW);
    let (id, _) = bench
        .send(&secrets_of(&[]), NOW + 1_000)
        .expect("a reading");
    bench.answer(id, whole(), NOW + 1_000);
    assert_eq!(bench.tick(true), None);
}
