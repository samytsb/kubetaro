//! When the Prometheus is asked and what the page is told, without a thread and without a
//! cluster.

use std::cell::RefCell;

use kd_api::resources::KindList;
use kd_api::sizing::SizingVerdict;
use kd_api::{Code, Kind, Params};
use kd_core::decode_pod::decode_pod;
use kd_core::engine::EngineChannels;
use kd_core::kinds::builtin_kinds;
use kd_core::model::Interner;
use kd_core::sizing::Used;
use serde_json::json;

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;
const MINUTE: DurationMillis = 60_000;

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
    host: SizingHost,
    kinds: KindHost,
    state: State,
    holds_pods: bool,
    connected: bool,
}

/// A group that must be read: its number and its namespaces.
type Group = (u64, Vec<String>);

fn target(name: &str) -> PrometheusTarget {
    PrometheusTarget::parse(&format!("monitoring/{name}:9090")).expect("a Service")
}

fn ask(namespaces: &[&str]) -> Command {
    Command::AskSizing {
        prometheus: target("prometheus"),
        namespaces: names(namespaces),
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

fn failure(code: Code) -> SizingFailure {
    SizingFailure {
        code,
        params: Params::new(),
    }
}

/// What a group gives: the workload `web` of each namespace used little.
fn measured(namespaces: &[String]) -> Measures {
    let mut measures = Measures::new(namespaces);
    for namespace in namespaces {
        let used = Used {
            cpu_milli: Some(100),
            memory_mib: Some(100),
            hours: 168,
        };
        measures.insert(namespace, "r/web", "app", used);
    }
    measures
}

impl Bench {
    /// `count` namespaces (`n00`, `n01`…) with a Deployment of 300 containers: a group each,
    /// the first ones reserving the most.
    fn new(count: usize) -> Self {
        let mut state = State::default();
        let mut interner = Interner::default();
        let containers: Vec<_> = (0..300)
            .map(|index| match index {
                0 => json!({"name": "app", "resources": {"requests": {"cpu": "2"}}}),
                _ => json!({"name": format!("c{index}")}),
            })
            .collect();
        for index in 0..count {
            let mut containers = containers.clone();
            containers[0]["resources"]["requests"]["cpu"] = json!(100 - index);
            let namespace = format!("n{index:02}");
            let pod = json!({
                "metadata": {
                    "namespace": namespace, "name": "web-7d9f8b6c5d-x2x4z",
                    "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3e",
                    "labels": {"pod-template-hash": "7d9f8b6c5d"},
                    "ownerReferences": [{"kind": "ReplicaSet", "name": "web-7d9f8b6c5d",
                        "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3f", "controller": true}],
                },
                "spec": {"containers": containers},
                "status": {"phase": "Running"},
            });
            let pod = decode_pod(&pod.to_string(), &mut interner).expect("a Pod");
            let key = ObjectKey::namespaced(Kind::Pod, &namespace, "web-7d9f8b6c5d-x2x4z");
            state.pods.insert(key, pod);
        }
        let list = KindList {
            kinds: builtin_kinds(),
            discovered_at: Some(NOW),
            failure: None,
            namespaces: None,
        };
        Bench {
            host: SizingHost::new(),
            kinds: KindHost::new(&EngineChannels::new(8), list, true),
            state,
            holds_pods: true,
            connected: true,
        }
    }

    fn tick(&mut self, now: UnixMillis) -> Vec<SizingTask> {
        let sees = Sees {
            state: &self.state,
            holds_pods: self.holds_pods,
            kinds: &self.kinds,
            offered: Some((192_000, 786_432)),
        };
        self.host.tick(self.connected, sees, now)
    }

    /// The group that starts, if one does; the workload to read is not one.
    fn group(&mut self, now: UnixMillis) -> Option<Group> {
        let mut groups = self.tick(now).into_iter().filter_map(|task| match task {
            SizingTask::Read { id, namespaces, .. } => Some((id, namespaces)),
            _ => None,
        });
        let group = groups.next();
        assert_eq!(groups.next(), None, "one at a time");
        group
    }

    fn send(&mut self, command: &Command, now: UnixMillis) -> Option<Group> {
        assert_eq!(self.host.handle(command, false, now), None);
        self.group(now)
    }

    fn answer(
        &mut self,
        group: &Group,
        result: Result<Measures, SizingFailure>,
        now: UnixMillis,
    ) -> Option<Group> {
        let input = SizingInput::Group {
            id: group.0,
            scalers: Some(Scalers::default()),
            result,
        };
        self.host.apply(input, now);
        self.group(now)
    }

    /// Answers every group that is asked for: how many there were.
    fn answer_all(&mut self, first: Option<Group>, now: UnixMillis) -> usize {
        let mut next = first;
        let mut count = 0;
        while let Some(group) = next {
            count += 1;
            assert!(count < 100, "it never ends");
            next = self.answer(&group, Ok(measured(&group.1)), now);
        }
        count
    }

    /// What the page is told last.
    fn told(&mut self) -> Option<SizingReport> {
        let sink = Sink(RefCell::default());
        self.host.flush(Generation::default(), &sink);
        match sink.0.into_inner().pop()? {
            Event::SizingUpdated { report } => Some(*report),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn nothing_is_read_before_the_page_opens_nor_without_the_pods() {
    let mut bench = Bench::new(1);
    assert!(bench.tick(NOW).is_empty());
    assert!(!bench.host.is_open());
    bench.host.handle(&Command::RefreshSizing, false, NOW);
    bench.host.handle(&Command::ReadMoreSizing, false, NOW);
    assert!(bench.tick(NOW).is_empty());
    // A command of the context before.
    bench.host.handle(&ask(&[]), true, NOW);
    assert!(!bench.host.is_open());

    bench.holds_pods = false;
    assert_eq!(bench.send(&ask(&[]), NOW), None);
    let waiting = bench.told().expect("the page is told that it waits");
    assert!(waiting.reading.is_some() && waiting.read_at.is_none());
    bench.holds_pods = true;
    bench.connected = false;
    assert_eq!(bench.group(NOW), None);
    bench.connected = true;
    assert_eq!(bench.group(NOW).map(|group| group.1), Some(names(&["n00"])));
}

#[test]
fn a_pass_reads_a_group_after_the_other_and_shows_each_at_once() {
    let mut bench = Bench::new(3);
    let first = bench.send(&ask(&[]), NOW).expect("the first group");
    assert_eq!(first.1, names(&["n00"]), "the one that reserves the most");
    let report = bench.told().expect("a report");
    assert_eq!(report.reading, Some(SizingProgress { done: 0, total: 3 }));
    assert!(report.workloads.is_empty());

    let second = bench.answer(&first, Ok(measured(&first.1)), NOW + MINUTE);
    let report = bench.told().expect("a report");
    assert_eq!(report.reading, Some(SizingProgress { done: 1, total: 3 }));
    assert_eq!(report.read_at, Some(NOW + MINUTE));
    assert_eq!(report.workloads.len(), 1);
    assert_eq!(report.workloads[0].verdict, SizingVerdict::Raise);
    assert_eq!(report.offered_cpu, Some(192_000));

    assert_eq!(bench.answer_all(second, NOW + 2 * MINUTE), 2);
    let report = bench.told().expect("a report");
    assert_eq!(report.reading, None);
    assert_eq!(report.workloads.len(), 3);
    assert!(report.unread.is_empty());
    // The oldest of the three.
    assert_eq!(report.read_at, Some(NOW + MINUTE));
    // Nothing more by itself.
    assert!(bench.tick(NOW + 50 * MINUTE).is_empty());
}

#[test]
fn the_autoscalers_are_listed_once_for_a_pass() {
    let mut bench = Bench::new(2);
    let scalers = |tasks: Vec<SizingTask>| match tasks.as_slice() {
        [SizingTask::Read { id, scalers, .. }] => (*id, scalers.is_some()),
        other => panic!("{other:?}"),
    };
    bench.host.handle(&ask(&[]), false, NOW);
    let (id, listed) = scalers(bench.tick(NOW));
    assert!(listed);
    let input = SizingInput::Group {
        id,
        scalers: Some(Scalers::default()),
        result: Ok(measured(&names(&["n00"]))),
    };
    bench.host.apply(input, NOW);
    assert!(!scalers(bench.tick(NOW)).1);
}

#[test]
fn after_ten_groups_the_user_is_asked() {
    let mut bench = Bench::new(23);
    let first = bench.send(&ask(&[]), NOW);
    let report = bench.told().expect("a report");
    assert_eq!(report.reading, Some(SizingProgress { done: 0, total: 10 }));
    assert_eq!(bench.answer_all(first, NOW), 10);
    let report = bench.told().expect("a report");
    assert_eq!((report.reading, report.failed), (None, None));
    assert_eq!(report.unread.len(), 13);
    assert_eq!(report.unread[0].namespace, "n10");
    assert_eq!(report.unread[0].workloads, 1);

    let more = bench.send(&Command::ReadMoreSizing, NOW);
    assert_eq!(bench.answer_all(more, NOW), 10);
    let more = bench.send(&Command::ReadMoreSizing, NOW);
    assert_eq!(bench.answer_all(more, NOW), 3);
    assert!(bench.told().expect("a report").unread.is_empty());
    assert_eq!(bench.send(&Command::ReadMoreSizing, NOW), None);
}

#[test]
fn the_namespaces_picked_are_read_at_once_and_alone() {
    let mut bench = Bench::new(23);
    let first = bench.send(&ask(&["n22"]), NOW).expect("a group");
    assert_eq!(first.1, names(&["n22"]));
    assert_eq!(bench.answer_all(Some(first), NOW), 1);
    // Known already.
    assert_eq!(bench.send(&ask(&["n22"]), NOW), None);
    assert!(bench.told().is_some(), "the page is told all the same");
    // All of them: ten groups, then the user is asked.
    let next = bench.send(&ask(&[]), NOW);
    assert_eq!(bench.answer_all(next, NOW), 10);
    let picked = bench.send(&ask(&["n21"]), NOW).expect("read at once");
    assert_eq!(picked.1, names(&["n21"]));
    assert_eq!(bench.answer_all(Some(picked), NOW), 1);
    // Picking a namespace gives nothing to the others.
    assert_eq!(bench.send(&ask(&[]), NOW), None);
    assert_eq!(bench.told().expect("a report").unread.len(), 23 - 12);
}

#[test]
fn what_was_read_answers_for_an_hour() {
    let mut bench = Bench::new(1);
    let first = bench.send(&ask(&[]), NOW);
    bench.answer_all(first, NOW);
    assert_eq!(bench.host.handle(&Command::LeaveSizing, false, NOW), None);
    assert!(bench.told().is_none());

    assert_eq!(bench.send(&ask(&[]), NOW + 59 * MINUTE), None);
    assert_eq!(bench.told().expect("at once").workloads.len(), 1);
    bench.host.handle(&Command::LeaveSizing, false, NOW);

    let again = bench.send(&ask(&[]), NOW + 60 * MINUTE);
    assert!(again.is_some(), "an hour later it is read again");
    let report = bench.told().expect("a report");
    assert_eq!(report.workloads.len(), 1, "the old numbers stay until then");
    assert_eq!(report.read_at, Some(NOW));
    bench.answer_all(again, NOW + 61 * MINUTE);
    let report = bench.told().expect("a report");
    assert_eq!(report.read_at, Some(NOW + 61 * MINUTE));

    assert!(
        bench
            .send(&Command::RefreshSizing, NOW + 62 * MINUTE)
            .is_some()
    );
    // Twice is once.
    assert_eq!(bench.send(&Command::RefreshSizing, NOW + 62 * MINUTE), None);
}

#[test]
fn a_group_that_is_too_much_is_left_aside_and_the_second_in_a_row_stops() {
    let mut bench = Bench::new(5);
    let slow = || Err(failure(Code::UsageHistoryTimeout));
    let first = bench.send(&ask(&[]), NOW).expect("n00");
    let second = bench.answer(&first, slow(), NOW).expect("the next one");
    assert_eq!(second.1, names(&["n01"]));
    let third = bench
        .answer(&second, Ok(measured(&second.1)), NOW)
        .expect("n02");
    let fourth = bench.answer(&third, slow(), NOW).expect("n03");
    assert_eq!(bench.answer(&fourth, slow(), NOW), None, "two in a row");

    let report = bench.told().expect("a report");
    assert_eq!(report.reading, None);
    assert_eq!(
        report.failed.map(|failed| failed.code),
        Some(Code::UsageHistoryTimeout)
    );
    assert_eq!(report.workloads.len(), 1, "what was read stays");
    assert_eq!(report.unread.len(), 4);
    // Neither time nor another choice of namespaces asks again.
    assert_eq!(bench.group(NOW + 30 * MINUTE), None);
    assert_eq!(bench.send(&ask(&["n04"]), NOW), None);
    // The user does.
    bench.host.handle(&ask(&[]), false, NOW);
    let again = bench.send(&Command::ReadMoreSizing, NOW).expect("n00");
    assert_eq!(again.1, names(&["n00"]));
    assert_eq!(bench.told().expect("a report").failed, None);
}

#[test]
fn a_refusal_stops_at_once() {
    for code in [
        Code::UsageHistoryForbidden,
        Code::UsageHistoryUnreachable,
        Code::UsageHistoryNotPrometheus,
        Code::UsageHistorySeveralClusters,
        Code::WatchUnreachable,
    ] {
        let mut bench = Bench::new(3);
        let first = bench.send(&ask(&[]), NOW).expect("n00");
        assert_eq!(bench.answer(&first, Err(failure(code)), NOW), None);
        let report = bench.told().expect("a report");
        assert_eq!(report.failed, Some(failure(code)));
        assert_eq!(report.unread.len(), 3);
        // The page closed and opened again: the user may have repaired it.
        bench.host.handle(&Command::LeaveSizing, false, NOW);
        assert!(bench.send(&ask(&[]), NOW).is_some());
    }
}

#[test]
fn another_prometheus_forgets_everything_and_closing_stops() {
    let mut bench = Bench::new(3);
    let first = bench.send(&ask(&[]), NOW).expect("n00");
    let second = bench
        .answer(&first, Ok(measured(&first.1)), NOW)
        .expect("n01");
    let other = Command::AskSizing {
        prometheus: target("thanos"),
        namespaces: Vec::new(),
    };
    assert_eq!(
        bench.host.handle(&other, false, NOW),
        Some(SizingTask::Cancel)
    );
    let again = bench.group(NOW).expect("from the start");
    assert_eq!(again.1, names(&["n00"]));
    // The answer of the one before comes too late.
    assert_eq!(bench.answer(&second, Ok(measured(&second.1)), NOW), None);
    let report = bench.told().expect("a report");
    assert_eq!(report.target, target("thanos"));
    assert!(report.workloads.is_empty());

    let leave = bench.host.handle(&Command::LeaveSizing, true, NOW);
    assert_eq!(leave, Some(SizingTask::Cancel), "never stale");
    assert_eq!(bench.answer(&again, Ok(measured(&again.1)), NOW), None);
    assert!(bench.told().is_none());
}

#[test]
fn a_session_that_ends_reads_its_group_again() {
    let mut bench = Bench::new(2);
    let first = bench.send(&ask(&[]), NOW).expect("n00");
    bench.host.session_ended();
    bench.connected = false;
    assert_eq!(bench.group(NOW), None);
    assert!(bench.told().expect("a report").reading.is_some());
    bench.connected = true;
    let again = bench.group(NOW).expect("the same group");
    assert_eq!(again.1, first.1);
    assert_ne!(again.0, first.0);
    assert_eq!(bench.answer_all(Some(again), NOW), 2);
}

#[test]
fn offline_the_numbers_stay_with_their_time() {
    let mut bench = Bench::new(2);
    bench.host.handle(&ask(&[]), false, NOW);
    assert!(!bench.host.holds(), "asking replaces nothing");
    let first = bench.group(NOW);
    bench.answer_all(first, NOW);
    bench.told();
    assert!(!bench.host.holds(), "nothing is due");

    let later = NOW + 60_000;
    bench.host.handle(&Command::RefreshSizing, false, later);
    assert!(bench.host.holds());
    bench.connected = false;
    assert_eq!(bench.group(later), None);
    let report = bench.told().expect("a report");
    assert_eq!((report.reading, report.read_at), (None, Some(NOW)));
    assert_eq!(report.workloads.len(), 2);

    bench.connected = true;
    let again = bench.group(later);
    assert_eq!(bench.answer_all(again, later), 2);
    assert_eq!(bench.told().expect("a report").read_at, Some(later));
}

#[test]
fn an_unfolded_row_reads_its_workload_once_and_only_when_it_changes() {
    let mut bench = Bench::new(2);
    let first = bench.send(&ask(&[]), NOW);
    bench.answer_all(first, NOW);
    let key = bench.told().expect("a report").workloads[0].key.clone();
    let unfold = |key: Option<ObjectKey>| Command::UnfoldSizing { key };
    bench.host.handle(&unfold(Some(key.clone())), false, NOW);
    let id = match bench.tick(NOW).as_slice() {
        [SizingTask::Open { id, key: asked, .. }] if *asked == key => *id,
        other => panic!("{other:?}"),
    };
    let open = bench.told().and_then(|report| report.open).expect("open");
    assert!(open.reading);
    assert!(bench.tick(NOW).is_empty(), "once");
    bench.host.apply(
        SizingInput::Workload {
            id,
            result: Err(SizingUnreadable::Forbidden),
        },
        NOW,
    );
    assert!(bench.tick(NOW).is_empty());
    let open = bench.told().and_then(|report| report.open).expect("open");
    assert_eq!(open.failed, Some(SizingUnreadable::Forbidden));
    // Folded, then an answer that comes too late.
    bench.host.handle(&unfold(None), false, NOW);
    bench.tick(NOW);
    assert_eq!(bench.told().expect("a report").open, None);
    // A workload that is not there reads nothing.
    let gone = ObjectKey {
        name: "gone".to_string(),
        ..key
    };
    bench.host.handle(&unfold(Some(gone)), false, NOW);
    assert!(bench.tick(NOW).is_empty());
}

impl Bench {
    fn cut(&mut self, group: &Group, now: UnixMillis) {
        let input = SizingInput::Group {
            id: group.0,
            scalers: Some(Scalers::default()),
            result: Err(failure(Code::WatchUnreachable)),
        };
        assert!(self.host.cut(input, now));
        assert!(self.host.holds(), "or it would be read again and again");
        self.connected = false;
        assert_eq!(self.group(now), None);
    }
}

#[test]
fn a_group_that_the_network_cuts_is_read_again() {
    let mut bench = Bench::new(2);
    let first = bench.send(&ask(&[]), NOW).expect("n00");
    // Nothing is on the page yet: it says why.
    bench.cut(&first, NOW);
    let said = bench.told().expect("a report");
    assert_eq!(said.failed, Some(failure(Code::WatchUnreachable)));
    assert!(said.reading.is_none());
    bench.connected = true;
    let again = bench.group(NOW).expect("the same group");
    assert_eq!(again.1, first.1);
    assert_eq!(bench.told().expect("a report").failed, None);

    let second = bench.answer(&again, Ok(measured(&again.1)), NOW);
    let second = second.expect("n01");
    bench.told();
    bench.cut(&second, NOW);
    let kept = bench.told().expect("a report");
    assert_eq!((kept.failed, kept.reading), (None, None));
    assert_eq!(kept.read_at, Some(NOW));
    bench.connected = true;
    let again = bench.group(NOW).expect("the same group");
    assert_eq!(again.1, second.1);
    assert_eq!(bench.answer_all(Some(again), NOW), 1);
}

/// A group whose numbers were read, with autoscalers that miss something.
fn listed(group: &Group, missing: Code) -> SizingInput {
    let mut scalers = Scalers::default();
    scalers.gaps.push(failure(missing));
    SizingInput::Group {
        id: group.0,
        scalers: Some(scalers),
        result: Ok(measured(&group.1)),
    }
}

#[test]
fn autoscalers_that_the_network_cuts_stay_and_are_listed_again() {
    let (refused, lost) = (Code::AccessForbidden, Code::WatchUnreachable);
    let mut bench = Bench::new(1);
    let first = bench.send(&ask(&[]), NOW).expect("n00");
    bench.host.apply(listed(&first, refused), NOW);
    assert_eq!(bench.group(NOW), None);
    let later = NOW + MINUTE;
    let next = bench.send(&Command::RefreshSizing, later).expect("n00");
    assert!(bench.host.cut(listed(&next, lost), later));
    assert!(bench.host.holds(), "or it would be read again and again");
    bench.connected = false;
    assert_eq!(bench.group(later), None);
    let report = bench.told().expect("a report");
    assert_eq!(report.gaps, [failure(refused)], "what was known");
    assert_eq!(report.read_at, Some(later), "the numbers are new");
    bench.connected = true;
    let again = bench.group(later).expect("for the autoscalers");
    assert_eq!(again.1, next.1);
    bench.cut(&again, later);
    bench.connected = true;
    let again = bench.group(later).expect("cut once more");
    assert_eq!(again.1, next.1);
    assert_eq!(bench.answer_all(Some(again), later), 1);
    assert!(bench.told().expect("a report").gaps.is_empty());

    // Nothing was known: what could be read is there, with what misses.
    let mut bench = Bench::new(1);
    let first = bench.send(&ask(&[]), NOW).expect("n00");
    assert!(bench.host.cut(listed(&first, lost), NOW));
    bench.tick(NOW);
    assert_eq!(bench.told().expect("a report").gaps, [failure(lost)]);
}

#[test]
fn autoscalers_still_to_list_when_the_page_closes_are_listed_when_it_opens() {
    let lost = Code::WatchUnreachable;
    let mut bench = Bench::new(1);
    let first = bench.send(&ask(&[]), NOW).expect("n00");
    assert!(bench.host.cut(listed(&first, lost), NOW));
    let again = bench.group(NOW).expect("for the autoscalers");
    let left = bench.host.handle(&Command::LeaveSizing, false, NOW);
    assert_eq!(left, Some(SizingTask::Cancel));

    let reopened = bench.send(&ask(&[]), NOW).expect("for the autoscalers");
    assert_eq!(reopened.1, again.1);
    assert_eq!(bench.answer_all(Some(reopened), NOW), 1);
    assert!(bench.told().expect("a report").gaps.is_empty());
}

#[test]
fn an_unfolded_row_that_the_network_cuts_is_read_again() {
    let mut bench = Bench::new(1);
    let first = bench.send(&ask(&[]), NOW);
    bench.answer_all(first, NOW);
    let report = bench.told().expect("a report");
    let row = report.workloads.first().expect("a workload");
    let key = Some(row.key.clone());
    let opens = |tasks: Vec<SizingTask>| match tasks.as_slice() {
        [SizingTask::Open { id, .. }] => *id,
        other => panic!("{other:?}"),
    };
    bench
        .host
        .handle(&Command::UnfoldSizing { key }, false, NOW);
    let id = opens(bench.tick(NOW));
    let result = Err(SizingUnreadable::Failed);
    assert!(bench.host.cut(SizingInput::Workload { id, result }, NOW));
    assert!(bench.host.holds());
    bench.connected = false;
    assert_eq!(bench.tick(NOW), []);
    let open = bench.told().expect("a report").open.expect("unfolded");
    assert!(!open.reading);
    bench.connected = true;
    assert_ne!(opens(bench.tick(NOW)), id);
}
