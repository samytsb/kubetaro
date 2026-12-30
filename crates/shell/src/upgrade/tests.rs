//! When the cluster is read, without a thread and without a cluster.

use std::cell::RefCell;

use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::upgrade::{read, read_calls, read_manifests};

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;

struct Sink(RefCell<Vec<UpgradeReport>>);

impl EventSink for Sink {
    fn waiting(&self) -> usize {
        0
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        if let Event::UpgradeUpdated { report } = message.body {
            self.0.borrow_mut().push(*report);
        }
        None
    }
}

/// The last report `host` has to send, if any.
fn told(host: &mut UpgradeHost) -> Option<UpgradeReport> {
    let sink = Sink(RefCell::new(Vec::new()));
    host.flush(Generation::default(), &sink);
    sink.0.into_inner().pop()
}

fn ask(target: Option<u32>) -> Command {
    Command::AskUpgrade {
        target: target.map(Minor),
    }
}

fn run<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime")
        .block_on(future)
}

/// A cluster in 1.31 with one release of Helm, that refuses nothing and lists nothing else.
fn server() -> FakeApiServer {
    let server = FakeApiServer::new();
    for (path, body) in [
        ("/version", r#"{"gitVersion":"v1.31.4"}"#),
        (
            "/api/v1/secrets",
            r#"{"kind":"PartialObjectMetadataList","items":[{"metadata":{"namespace":"shop",
                "name":"sh.helm.release.v1.web.v3",
                "labels":{"owner":"helm","name":"web","version":"3","status":"deployed"}}}]}"#,
        ),
    ] {
        server.always(RouteMatch::get(path), FakeResponse::json(200, body));
    }
    server
}

fn cluster(id: u64) -> UpgradeInput {
    let reading = run(read(&server()));
    UpgradeInput {
        id,
        part: UpgradePart::Cluster(Box::new(reading), Vec::new()),
    }
}

fn refused(why: GapWhy) -> UpgradeGap {
    UpgradeGap {
        read: UpgradeRead::Calls,
        why,
        command: None,
        user: None,
    }
}

fn calls(id: u64) -> UpgradeInput {
    UpgradeInput {
        id,
        part: UpgradePart::Calls(Err(refused(GapWhy::Forbidden))),
    }
}

/// A host whose page is open and whose cluster was read at [`NOW`].
fn read_once() -> UpgradeHost {
    let mut host = UpgradeHost::new();
    host.handle(&ask(None), false, NOW);
    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 1 }));
    host.apply(cluster(1), NOW);
    host.apply(calls(1), NOW);
    assert_eq!(host.tick(true), None);
    host
}

#[test]
fn nothing_is_read_before_the_page_opens_nor_before_the_session() {
    let mut host = UpgradeHost::new();
    assert_eq!(host.tick(true), None);
    assert_eq!(told(&mut host), None);
    host.handle(&ask(None), false, NOW);
    assert_eq!(host.tick(false), None);
    let report = told(&mut host).expect("it is waiting");
    assert!(report.reading);
    assert_eq!(report.answer, None);
    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 1 }));
    // Once.
    assert_eq!(host.tick(true), None);
}

#[test]
fn the_page_does_not_wait_for_the_counter() {
    let mut host = UpgradeHost::new();
    host.handle(&ask(None), false, NOW);
    host.tick(true);
    host.apply(cluster(1), NOW);
    host.tick(true);
    let report = told(&mut host).expect("the cluster was read");
    assert!(!report.reading);
    assert_eq!(report.read_at, Some(NOW));
    let answer = report.answer.expect("its version is known");
    assert!(answer.apis.reading_calls);
    host.apply(calls(1), NOW);
    host.tick(true);
    let report = told(&mut host).expect("the counter answered");
    assert_eq!(report.gaps, [refused(GapWhy::Forbidden)]);
    assert!(!report.answer.expect("the same").apis.reading_calls);
}

#[test]
fn another_target_asks_the_cluster_nothing() {
    let mut host = read_once();
    host.handle(&ask(Some(34)), false, NOW + 1);
    assert_eq!(host.tick(true), None);
    let answer = told(&mut host).expect("told").answer.expect("an answer");
    assert_eq!(answer.target, Minor(34));
    // Something old is read again, and what is known stays on the page meanwhile.
    host.handle(&ask(Some(33)), false, NOW + FRESH_MS);
    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 2 }));
    let report = told(&mut host).expect("told");
    assert!(report.reading);
    assert_eq!(report.answer.expect("the old one").target, Minor(33));
    // The counter of the reading before does not speak of this one.
    assert_eq!(report.gaps, []);
}

#[test]
fn a_refresh_reads_again_and_an_old_answer_is_dropped() {
    let mut host = read_once();
    host.handle(&Command::RefreshUpgrade, false, NOW + 1);
    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 2 }));
    host.apply(cluster(1), NOW + 2);
    host.tick(true);
    assert!(told(&mut host).expect("told").reading, "1 is not 2");
    host.apply(cluster(2), NOW + 3);
    host.tick(true);
    assert_eq!(told(&mut host).expect("told").read_at, Some(NOW + 3));
}

#[test]
fn the_manifests_are_read_on_a_click_only() {
    let mut host = read_once();
    let releases = |host: &mut UpgradeHost| {
        let report = told(host).expect("told");
        report.answer.expect("an answer").releases
    };
    let before = releases(&mut host);
    assert_eq!(
        (before.total, before.reading, before.read),
        (Some(1), false, None)
    );

    host.handle(&Command::ReadUpgradeManifests, false, NOW);
    let Some(UpgradeTask::Manifests {
        id: 1,
        releases: asked,
    }) = host.tick(true)
    else {
        panic!("the manifests");
    };
    assert_eq!(asked.len(), 1);
    assert!(releases(&mut host).reading);
    // A second click while they are read asks nothing more.
    host.handle(&Command::ReadUpgradeManifests, false, NOW);
    assert_eq!(host.tick(true), None);
    let manifests = run(read_manifests(&server(), asked));
    let input = UpgradeInput {
        id: 1,
        part: UpgradePart::Manifests(manifests),
    };
    host.apply(input, NOW + 5);
    host.tick(true);
    let read = releases(&mut host).read.expect("read");
    assert_eq!((read.at, read.count, read.failed), (NOW + 5, 0, 1));

    // The cluster read again forgets them: only another click reads them.
    host.handle(&Command::RefreshUpgrade, false, NOW + 6);
    host.tick(true);
    host.apply(cluster(2), NOW + 7);
    assert_eq!(host.tick(true), None);
    assert_eq!(releases(&mut host).read, None);
}

#[test]
fn closing_the_page_stops_what_is_read() {
    let mut host = read_once();
    // Nothing runs: nothing to stop, and what was read is kept.
    assert_eq!(host.handle(&Command::LeaveUpgrade, true, NOW), None);
    host.handle(&ask(None), false, NOW + 1);
    assert_eq!(host.tick(true), None);
    assert!(told(&mut host).expect("told").answer.is_some());

    host.handle(&Command::RefreshUpgrade, false, NOW + 2);
    host.tick(true);
    host.apply(cluster(2), NOW + 3);
    let stop = host.handle(&Command::LeaveUpgrade, true, NOW + 4);
    assert_eq!(stop, Some(UpgradeTask::Cancel));
    assert_eq!(told(&mut host), None);
    // The counter was not read to its end: the page reads all again.
    host.handle(&ask(None), false, NOW + 5);
    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 3 }));
}

#[test]
fn a_session_that_ends_reads_again_once_connected() {
    let mut host = UpgradeHost::new();
    host.handle(&ask(None), false, NOW);
    host.tick(true);
    host.session_ended();
    assert_eq!(host.tick(false), None);
    assert!(told(&mut host).expect("told").reading);
    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 2 }));
}

/// "Nobody calls it" is only said of a counter that was read.
#[test]
fn a_counter_cut_by_the_network_says_that_it_was_not_read() {
    let mut host = UpgradeHost::new();
    host.handle(&ask(None), false, NOW);
    host.tick(true);
    host.apply(cluster(1), NOW);
    host.session_ended();
    assert_eq!(host.tick(false), None);
    let report = told(&mut host).expect("told");
    assert_eq!((report.reading, report.read_at), (false, Some(NOW)));
    assert_eq!(report.gaps, [refused(GapWhy::Unreachable)]);
    assert!(!report.answer.expect("it stays").apis.reading_calls);

    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 2 }));
    let report = told(&mut host).expect("told");
    assert_eq!(report.gaps, []);
    assert!(report.answer.expect("it stays").apis.reading_calls);

    // Nothing of the new reading came: the counter shown is the one of the cluster shown.
    let mut host = read_once();
    host.handle(&Command::RefreshUpgrade, false, NOW + 1);
    host.tick(true);
    host.session_ended();
    assert_eq!(host.tick(false), None);
    let report = told(&mut host).expect("told");
    assert_eq!((report.reading, report.read_at), (false, Some(NOW)));
    assert_eq!(report.gaps, [refused(GapWhy::Forbidden)]);
}

#[test]
fn a_command_of_another_context_asks_nothing() {
    let mut host = UpgradeHost::new();
    host.handle(&ask(None), true, NOW);
    host.handle(&Command::RefreshUpgrade, false, NOW);
    host.handle(&Command::ReadUpgradeManifests, false, NOW);
    assert_eq!(host.tick(true), None);
    assert_eq!(told(&mut host), None);
}

#[test]
fn a_counter_without_an_error_has_no_gap() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get("/metrics"),
        FakeResponse::status(200).content_type("text/plain"),
    );
    let mut host = UpgradeHost::new();
    host.handle(&ask(None), false, NOW);
    host.tick(true);
    host.apply(cluster(1), NOW);
    let part = UpgradePart::Calls(Ok(run(read_calls(&server)).expect("read")));
    host.apply(UpgradeInput { id: 1, part }, NOW);
    host.tick(true);
    assert_eq!(told(&mut host).expect("told").gaps, []);
}

fn cluster_cut(id: u64) -> UpgradeInput {
    UpgradeInput {
        id,
        part: UpgradePart::Cluster(Box::default(), vec![refused(GapWhy::Failed)]),
    }
}

fn calls_cut(id: u64) -> UpgradeInput {
    UpgradeInput {
        id,
        part: UpgradePart::Calls(Err(refused(GapWhy::Failed))),
    }
}

#[test]
fn a_reading_that_the_network_cuts_leaves_the_answer_on_the_page() {
    // Whichever part says it first: the counter is of no use without its cluster.
    for (first, second) in [
        (cluster_cut(2), calls_cut(2)),
        (calls_cut(2), cluster_cut(2)),
    ] {
        let mut host = read_once();
        host.handle(&Command::ReadUpgradeManifests, false, NOW);
        assert!(host.tick(true).is_some());
        let part = UpgradePart::Manifests(Vec::new());
        host.apply(UpgradeInput { id: 1, part }, NOW);
        host.tick(true);
        let before = told(&mut host).expect("a report");

        let later = NOW + 60_000;
        host.handle(&Command::RefreshUpgrade, false, later);
        assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 2 }));
        let calls_first = matches!(first.part, UpgradePart::Calls(_));
        assert!(host.cut(first, later));
        assert_eq!(host.cut(second, later), calls_first);
        assert!(host.holds());
        assert_eq!(host.tick(false), None);
        assert_eq!(told(&mut host), Some(before));
        assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 3 }));
    }
}

/// The counter is the longest answer: a proxy can cut it each time and let the others go.
#[test]
fn a_counter_that_the_network_cuts_does_not_lose_the_cluster_read_beside_it() {
    let mut host = read_once();
    let later = NOW + 60_000;
    host.handle(&Command::RefreshUpgrade, false, later);
    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 2 }));
    assert!(host.cut(calls_cut(2), later));
    assert_eq!(host.tick(false), None);
    let report = told(&mut host).expect("a report");
    assert_eq!((report.reading, report.read_at), (true, Some(NOW)));
    assert_eq!(report.gaps, [refused(GapWhy::Forbidden)]);
    assert_eq!(host.tick(true), None, "the cluster is still being read");

    host.apply(cluster(2), later);
    assert_eq!(host.tick(false), None);
    let report = told(&mut host).expect("a report");
    assert_eq!((report.reading, report.read_at), (false, Some(later)));
    assert_eq!(report.gaps, [refused(GapWhy::Failed)]);
    assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 3 }));

    // What was cut of one reading does not speak of the next one.
    host.apply(calls(3), later);
    host.apply(cluster(3), later);
    host.tick(true);
    let report = told(&mut host).expect("a report");
    assert_eq!(report.gaps, [refused(GapWhy::Forbidden)]);
}

#[test]
fn what_the_network_cuts_of_a_first_reading_is_said_and_read_again() {
    // The whole reading, then its counter alone, before the cluster answered or after.
    for order in [
        ["cluster cut", "calls cut"],
        ["calls cut", "cluster"],
        ["cluster", "calls cut"],
    ] {
        let mut host = UpgradeHost::new();
        host.handle(&ask(None), false, NOW);
        host.tick(true);
        for part in order {
            match part {
                "cluster" => host.apply(cluster(1), NOW),
                "cluster cut" => assert!(host.cut(cluster_cut(1), NOW)),
                _ => assert!(host.cut(calls_cut(1), NOW)),
            }
        }
        assert!(
            host.holds(),
            "{order:?}: or it would be read again and again"
        );
        assert_eq!(host.tick(false), None);
        let said = told(&mut host).expect("a report");
        assert!(!said.reading && !said.gaps.is_empty(), "{order:?}");
        assert_eq!(host.tick(true), Some(UpgradeTask::Read { id: 2 }));

        // The page opened again soon does not take it for an answer.
        host.handle(&Command::LeaveUpgrade, false, NOW);
        host.handle(&ask(None), false, NOW + 1_000);
        assert!(host.tick(true).is_some(), "{order:?}");
    }
}

#[test]
fn manifests_that_the_network_cuts_are_read_again() {
    let mut host = read_once();
    host.handle(&Command::ReadUpgradeManifests, false, NOW);
    assert!(host.tick(true).is_some());
    let part = UpgradePart::Manifests(Vec::new());
    assert!(host.cut(UpgradeInput { id: 1, part }, NOW));
    assert!(host.holds());
    assert_eq!(host.tick(false), None);
    assert!(matches!(
        host.tick(true),
        Some(UpgradeTask::Manifests { .. })
    ));
}
