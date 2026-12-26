//! When the Prometheus is asked, without a thread and without a cluster.

use std::cell::RefCell;

use kd_api::Kind;
use kd_api::resources::KindList;
use kd_api::usage_history::HistoryPoint;
use kd_core::engine::EngineChannels;
use kd_core::kinds::builtin_kinds;

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;

fn pod(name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "shop", name)
}

fn target() -> PrometheusTarget {
    PrometheusTarget::parse("monitoring/prometheus-operated:9090").expect("a Service")
}

fn show(key: &ObjectKey, range: OverviewRange) -> Command {
    Command::ShowUsageHistory {
        key: key.clone(),
        range,
        prometheus: target(),
    }
}

fn history() -> UsageHistory {
    UsageHistory {
        points: vec![HistoryPoint {
            at: NOW,
            cpu_milli: Some(5),
            memory_mib: None,
        }],
        step: 60_000,
        containers_only: false,
        volume: Vec::new(),
    }
}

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

/// A host with the built-in kinds.
struct Bench {
    host: UsageHistoryHost,
    kinds: KindHost,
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
            host: UsageHistoryHost::new(),
            kinds: KindHost::new(&EngineChannels::new(8), list, true),
        }
    }

    fn send(&mut self, command: &Command, now: UnixMillis) -> Option<UsageHistoryTask> {
        self.host.handle(command, false, true, now)
    }

    /// The number of the read that starts at `now`, if one does.
    fn read_at(&mut self, now: UnixMillis) -> Option<u64> {
        match self.host.tick(now, true, &self.kinds) {
            Some(UsageHistoryTask::Read { id, .. }) => Some(id),
            None => None,
            other => panic!("{other:?}"),
        }
    }

    fn answer(&mut self, id: u64, result: Result<UsageHistory, Code>, now: UnixMillis) {
        let result = result.map_err(|code| (code, Params::new()));
        self.host.apply(UsageHistoryInput::Read { id, result }, now);
    }

    fn sent(&mut self) -> Vec<Event> {
        let sink = Sink(RefCell::new(Vec::new()));
        self.host.flush(Generation::default(), &sink);
        sink.0.take()
    }

    /// The last state sent, and nothing else.
    fn state(&mut self) -> HistoryState {
        match self.sent().as_slice() {
            [Event::UsageHistoryUpdated { history, .. }] => history.clone(),
            other => panic!("{other:?}"),
        }
    }
}

fn failed(code: Code) -> HistoryState {
    HistoryState::Failed {
        code,
        params: Params::new(),
    }
}

fn read() -> HistoryState {
    HistoryState::Read { history: history() }
}

#[test]
fn nothing_is_asked_before_a_chart_shows() {
    let mut bench = Bench::new();
    assert_eq!(bench.read_at(NOW), None);
    assert!(bench.sent().is_empty());
}

#[test]
fn a_chart_is_read_once_it_stays_then_at_a_slow_pace() {
    let mut bench = Bench::new();
    // Three Pods passed over with the arrow keys: only the last one is asked for.
    for (name, at) in [("a", NOW), ("b", NOW + 100), ("c", NOW + 200)] {
        assert_eq!(bench.send(&show(&pod(name), OverviewRange::Hour), at), None);
        assert_eq!(bench.read_at(at + 99), None);
        assert_eq!(bench.state(), HistoryState::Reading);
    }
    let at = NOW + 200 + SETTLE_MS;
    let id = bench.read_at(at).expect("the Pod where it stopped");
    assert_eq!(bench.read_at(at + RETRY_MS), None, "one read at a time");
    bench.answer(id, Ok(history()), at);
    assert_eq!(bench.state(), read());
    let next = at + refresh_ms(OverviewRange::Hour);
    assert_eq!(bench.read_at(next - 1), None);
    assert!(bench.read_at(next).is_some());
}

#[test]
fn a_period_already_read_comes_back_without_a_request() {
    let mut bench = Bench::new();
    let key = pod("a");
    bench.send(&show(&key, OverviewRange::Hour), NOW);
    let id = bench.read_at(NOW + SETTLE_MS).expect("a read");
    bench.answer(id, Ok(history()), NOW + SETTLE_MS);
    // Another period of the same object does not wait.
    bench.send(&show(&key, OverviewRange::Week), NOW + 1_000);
    let id = bench.read_at(NOW + 1_000).expect("a read at once");
    bench.answer(id, Ok(history()), NOW + 1_000);
    bench.sent();

    // Back and forth, then another tab of the detail: nothing is asked while it is fresh.
    for range in [OverviewRange::Hour, OverviewRange::Week] {
        assert_eq!(bench.send(&show(&key, range), NOW + 5_000), None);
        assert_eq!(bench.state(), read());
        assert_eq!(bench.read_at(NOW + 5_000), None);
        assert_eq!(bench.send(&Command::HideUsageHistory, NOW + 5_000), None);
    }
    // What is too old shows while it is read again.
    let later = NOW + refresh_ms(OverviewRange::Hour) + SETTLE_MS;
    bench.send(&show(&key, OverviewRange::Hour), later);
    assert_eq!(bench.state(), read());
    assert!(bench.read_at(later).is_some());

    // Another object starts from nothing.
    assert_eq!(
        bench.send(&show(&pod("b"), OverviewRange::Hour), later),
        Some(UsageHistoryTask::Cancel)
    );
    assert_eq!(bench.state(), HistoryState::Reading);
    bench.send(&show(&key, OverviewRange::Hour), later);
    assert_eq!(bench.state(), HistoryState::Reading);
}

#[test]
fn a_hidden_chart_asks_for_nothing_and_drops_its_answer() {
    let mut bench = Bench::new();
    bench.send(&show(&pod("a"), OverviewRange::Day), NOW);
    let id = bench.read_at(NOW + SETTLE_MS).expect("a read");
    bench.sent();
    // A hide stops whatever its context.
    assert_eq!(
        bench
            .host
            .handle(&Command::HideUsageHistory, true, true, NOW + 400),
        Some(UsageHistoryTask::Cancel)
    );
    bench.answer(id, Ok(history()), NOW + 500);
    assert!(bench.sent().is_empty());
    assert_eq!(bench.read_at(NOW + refresh_ms(OverviewRange::Week)), None);
}

#[test]
fn a_failure_is_tried_again_and_a_refusal_is_left_alone() {
    let mut bench = Bench::new();
    bench.send(&show(&pod("a"), OverviewRange::Hour), NOW);
    let mut at = NOW + SETTLE_MS;
    let id = bench.read_at(at).expect("a read");
    bench.answer(id, Err(Code::UsageHistoryTimeout), at);
    assert_eq!(bench.state(), failed(Code::UsageHistoryTimeout));
    assert_eq!(bench.read_at(at + RETRY_MS - 1), None);
    at += RETRY_MS;
    let id = bench.read_at(at).expect("another try");
    bench.answer(id, Err(Code::UsageHistoryForbidden), at);
    assert_eq!(bench.state(), failed(Code::UsageHistoryForbidden));

    // Every object of the same Service gets the same answer, without a request.
    bench.send(&show(&pod("b"), OverviewRange::Day), at + 1_000);
    assert_eq!(bench.state(), failed(Code::UsageHistoryForbidden));
    assert_eq!(bench.read_at(at + REFUSED_MS - 1), None);
    assert!(bench.read_at(at + REFUSED_MS).is_some());
}

#[test]
fn opening_the_setting_tries_a_refused_service_again() {
    let mut bench = Bench::new();
    bench.send(&show(&pod("a"), OverviewRange::Hour), NOW);
    let at = NOW + SETTLE_MS;
    let id = bench.read_at(at).expect("a read");
    bench.answer(id, Err(Code::UsageHistoryNotFound), at);
    bench.sent();
    let Some(UsageHistoryTask::Find { id }) = bench.send(&Command::FindPrometheus, at + 1) else {
        panic!("a search");
    };
    assert_eq!(
        bench.sent(),
        [Event::PrometheusFound {
            search: PrometheusSearch::Searching
        }]
    );
    assert!(bench.read_at(at + 1).is_some());
    // One search at a time.
    assert_eq!(bench.send(&Command::FindPrometheus, at + 2), None);
    bench.sent();
    let targets = vec![target()];
    let result = Ok(targets.clone());
    bench
        .host
        .apply(UsageHistoryInput::Found { id, result }, at + 3);
    assert_eq!(
        bench.sent(),
        [Event::PrometheusFound {
            search: PrometheusSearch::Found { targets }
        }]
    );
}

#[test]
fn a_session_that_ends_is_read_again_by_the_next_one() {
    let mut bench = Bench::new();
    bench.send(&show(&pod("a"), OverviewRange::Hour), NOW);
    let old = bench.read_at(NOW + SETTLE_MS).expect("a read");
    bench.send(&Command::FindPrometheus, NOW + SETTLE_MS);
    bench.sent();
    bench.host.session_ended();
    assert!(matches!(
        bench.sent().as_slice(),
        [Event::PrometheusFound {
            search: PrometheusSearch::Failed { .. }
        }]
    ));
    assert_eq!(bench.host.tick(NOW + 1_000, false, &bench.kinds), None);
    let new = bench.read_at(NOW + 2_000).expect("connected again");
    bench.answer(old, Err(Code::UsageHistoryForbidden), NOW + 2_000);
    assert!(bench.sent().is_empty(), "the answer of the old session");
    bench.answer(new, Ok(history()), NOW + 2_000);
    assert_eq!(bench.state(), read());
    // Offline, the search says so.
    assert_eq!(
        bench
            .host
            .handle(&Command::FindPrometheus, false, false, NOW + 3_000),
        None
    );
    assert_eq!(bench.sent().len(), 1);
}

#[test]
fn a_command_of_another_context_asks_for_nothing() {
    let mut bench = Bench::new();
    let command = show(&pod("a"), OverviewRange::Hour);
    assert_eq!(bench.host.handle(&command, true, true, NOW), None);
    let find = Command::FindPrometheus;
    assert_eq!(bench.host.handle(&find, true, true, NOW), None);
    assert!(bench.sent().is_empty());
    assert_eq!(bench.read_at(NOW + SETTLE_MS), None);
    // The same charts again, after a new engine: the UI is told where they stand.
    bench.send(&command, NOW);
    bench.sent();
    bench.send(&command, NOW + 10);
    assert_eq!(bench.state(), HistoryState::Reading);
    assert!(bench.read_at(NOW + SETTLE_MS).is_some());
}

#[test]
fn a_clock_that_goes_back_does_not_stop_the_reads() {
    let mut bench = Bench::new();
    bench.send(&show(&pod("a"), OverviewRange::Hour), NOW);
    let id = bench.read_at(NOW + SETTLE_MS).expect("a read");
    bench.answer(id, Ok(history()), NOW + SETTLE_MS);
    let day = 24 * 60 * 60_000;
    assert!(bench.read_at(NOW - day).is_some());
}
