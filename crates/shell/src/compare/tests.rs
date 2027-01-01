//! When the two sides are read, without a thread and without a cluster.

use std::cell::RefCell;

use kd_api::Code;
use kd_api::compare::{CompareGap, ComparedKind, ComparedRead, GapWhy};

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;

struct Sink(RefCell<Vec<CompareReport>>);

impl EventSink for Sink {
    fn waiting(&self) -> usize {
        0
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        if let Event::CompareUpdated { report } = message.body {
            self.0.borrow_mut().push(*report);
        }
        None
    }
}

/// The last report `host` has to send, if any.
fn told(host: &mut CompareHost) -> Option<CompareReport> {
    let sink = Sink(RefCell::new(Vec::new()));
    host.flush(Generation::default(), &sink);
    sink.0.into_inner().pop()
}

fn right(context: Option<&str>) -> ComparedPlace {
    ComparedPlace {
        context: context.map(str::to_string),
        namespace: "shop-staging".to_string(),
    }
}

fn ask(context: Option<&str>) -> CompareRequest {
    CompareRequest::Ask {
        left: "shop".to_string(),
        right: right(context),
    }
}

fn read_other() -> CompareRequest {
    CompareRequest::Read {
        namespace: "shop-staging".to_string(),
    }
}

fn read(id: u64, context: Option<&str>) -> CompareTask {
    CompareTask::Read {
        id,
        left: "shop".to_string(),
        right: right(context),
    }
}

fn look_up(id: u64) -> CompareTask {
    CompareTask::LookUp {
        id,
        context: "eks-francfort".to_string(),
    }
}

fn done(id: u64) -> CompareInput {
    CompareInput {
        id,
        part: ComparePart::Done {
            absent: Vec::new(),
            answer: Box::default(),
        },
    }
}

fn step(id: u64, part: ComparePart) -> CompareInput {
    CompareInput { id, part }
}

fn access() -> OtherAccess {
    OtherAccess {
        server: "https://francfort.test".to_string(),
        plugin: Some("aws".to_string()),
        approved: false,
    }
}

fn approval() -> PluginApprovalRequest {
    PluginApprovalRequest {
        context: "eks-francfort".to_string(),
        plugin: "aws".to_string(),
        program: "/bin/aws".to_string(),
        kubeconfig_file: "/config".to_string(),
        fingerprint: "f".repeat(64),
    }
}

/// A page open on another cluster, which was looked up only.
fn looked_up() -> CompareHost {
    let mut host = CompareHost::new();
    host.handle(&ask(Some("eks-francfort")), false, NOW);
    assert_eq!(host.tick(true), Some(look_up(1)));
    host.apply(step(1, ComparePart::Access(access())), NOW);
    assert_eq!(host.tick(true), None);
    host
}

#[test]
fn two_namespaces_of_the_open_cluster_are_read_at_once_and_kept_for_a_while() {
    let mut host = CompareHost::new();
    assert_eq!(host.tick(true), None);
    host.handle(&ask(None), false, NOW);
    assert_eq!(host.tick(false), None, "no session");
    assert!(told(&mut host).expect("it waits").reading);
    assert_eq!(host.tick(true), Some(read(1, None)));
    assert_eq!(host.tick(true), None, "once");
    host.apply(done(1), NOW);
    host.tick(true);
    let report = told(&mut host).expect("read");
    assert!(!report.reading && report.answer.is_some());
    assert_eq!((report.read_at, report.other), (Some(NOW), None));

    host.handle(&CompareRequest::Leave, false, NOW);
    host.handle(&ask(None), false, NOW + FRESH_MS - 1);
    assert_eq!(host.tick(true), None);
    assert!(told(&mut host).expect("shown again").answer.is_some());
    host.handle(&CompareRequest::Leave, false, NOW);
    host.handle(&ask(None), false, NOW + FRESH_MS);
    assert_eq!(host.tick(true), Some(read(2, None)));
}

#[test]
fn offline_two_namespaces_stay_as_they_were_read() {
    let mut host = CompareHost::new();
    host.handle(&ask(None), false, NOW);
    assert!(!host.holds(), "asking replaces nothing");
    host.tick(true);
    host.apply(done(1), NOW);
    host.tick(true);
    told(&mut host);
    host.handle(&CompareRequest::Refresh, false, NOW + 1);
    assert!(host.holds());
    assert_eq!(host.tick(false), None);
    let report = told(&mut host).expect("a report");
    assert_eq!((report.reading, report.read_at), (false, Some(NOW)));
    assert!(report.answer.is_some());
    assert_eq!(host.tick(true), Some(read(2, None)));
    assert!(told(&mut host).expect("a report").reading);
}

#[test]
fn another_cluster_waits_for_a_click_and_is_never_read_again_by_itself() {
    let mut host = looked_up();
    let report = told(&mut host).expect("how it would be reached");
    assert_eq!(report.other, Some(OtherCluster::Ask));
    assert_eq!((report.access, report.reading), (Some(access()), false));

    host.handle(&read_other(), false, NOW);
    assert_eq!(host.tick(true), Some(read(2, Some("eks-francfort"))));
    host.apply(step(2, ComparePart::Reading), NOW);
    host.tick(true);
    let other = told(&mut host).expect("read").other;
    assert_eq!(other, Some(OtherCluster::Reading));
    host.apply(done(2), NOW);
    host.tick(true);
    let other = told(&mut host).expect("done").other;
    assert_eq!(other, Some(OtherCluster::Closed));

    // Days later, the page shows what it has.
    host.handle(&CompareRequest::Leave, false, NOW);
    let later = NOW + 100 * FRESH_MS;
    host.handle(&ask(Some("eks-francfort")), false, later);
    assert_eq!(host.tick(true), Some(look_up(3)), "it reads files only");
    host.apply(step(3, ComparePart::Access(access())), later);
    assert_eq!(host.tick(true), None);
    let report = told(&mut host).expect("shown again");
    assert_eq!(report.read_at, Some(NOW));
    assert_eq!(report.other, Some(OtherCluster::Closed));
    host.handle(&CompareRequest::Refresh, false, later);
    assert_eq!(host.tick(true), Some(read(4, Some("eks-francfort"))));
}

#[test]
fn only_the_plugin_that_was_shown_is_approved() {
    let mut host = looked_up();
    let answer = |fingerprint: String| CompareRequest::Approve { fingerprint };
    let shown = approval().fingerprint;
    assert_eq!(host.handle(&answer(shown.clone()), false, NOW), None);
    host.handle(&read_other(), false, NOW);
    host.tick(true);
    host.apply(step(2, ComparePart::Approval(approval())), NOW);
    assert_eq!(host.handle(&answer("0".repeat(64)), false, NOW), None);
    let task = host.handle(&answer(shown.clone()), false, NOW);
    let approve = CompareTask::Approve {
        fingerprint: shown.clone(),
    };
    assert_eq!(task, Some(approve));
    // Pressed twice.
    assert_eq!(host.handle(&answer(shown), false, NOW), None);
    // The next click runs it without a question: the page must not promise one.
    host.handle(&CompareRequest::Stop, false, NOW);
    host.tick(true);
    let report = told(&mut host).expect("it asks again");
    assert_eq!(report.other, Some(OtherCluster::Ask));
    assert!(report.access.expect("looked up").approved);
}

#[test]
fn a_refusal_a_stop_and_the_end_of_the_session_ask_again() {
    let reject = CompareRequest::Reject {
        fingerprint: approval().fingerprint,
    };
    for request in [Some(reject), Some(CompareRequest::Stop), None] {
        let mut host = looked_up();
        host.handle(&read_other(), false, NOW);
        host.tick(true);
        host.apply(step(2, ComparePart::Approval(approval())), NOW);
        match request {
            Some(request) => {
                let task = host.handle(&request, false, NOW);
                assert_eq!(task, Some(CompareTask::Cancel));
            }
            None => assert_eq!(host.session_ended(), Some(CompareTask::Cancel)),
        }
        assert_eq!(host.tick(true), Some(look_up(3)), "it waits for a click");
        let report = told(&mut host).expect("it asks");
        assert_eq!(report.other, Some(OtherCluster::Ask));
        assert!(!report.reading);
        // What was running answers nobody.
        host.apply(done(2), NOW);
        assert_eq!(host.tick(true), None);
        assert_eq!(told(&mut host), None);
    }
}

#[test]
fn without_the_open_cluster_a_click_is_refused_at_once_and_starts_nothing_later() {
    let francfort = Some("eks-francfort");
    // The first reading, then another one of what is shown.
    for request in [read_other(), CompareRequest::Refresh] {
        let mut host = looked_up();
        let again = request == CompareRequest::Refresh;
        let mut id = 1;
        if again {
            host.handle(&read_other(), false, NOW);
            id += 1;
            assert_eq!(host.tick(true), Some(read(id, francfort)));
            host.apply(done(id), NOW);
        }
        host.handle(&request, false, NOW);
        assert_eq!(host.tick(false), None);
        let report = told(&mut host).expect("it says why");
        assert!(report.not_connected && !report.reading);
        assert_eq!(report.answer.is_some(), again, "what was read stays");
        let asks = !matches!(report.other, Some(OtherCluster::Closed));
        assert_eq!(asks, !again);

        // Connected again: the files are looked up, and nothing runs.
        assert_eq!(host.tick(true), Some(look_up(id + 1)));
        assert!(!told(&mut host).expect("connected").not_connected);
        host.apply(step(id + 1, ComparePart::Access(access())), NOW);
        assert_eq!(host.tick(true), None);
        host.handle(&request, false, NOW);
        assert_eq!(host.tick(true), Some(read(id + 2, francfort)));
    }
}

#[test]
fn an_open_cluster_that_fails_stops_the_other_one_and_says_why() {
    let mut host = looked_up();
    host.handle(&read_other(), false, NOW);
    host.tick(true);
    host.apply(step(2, ComparePart::Approval(approval())), NOW);
    assert_eq!(host.connection_failed(), Some(CompareTask::Cancel));
    assert_eq!(host.tick(false), None);
    let report = told(&mut host).expect("it says why");
    assert!(report.not_connected && !report.reading);
    assert_eq!(report.other, Some(OtherCluster::Ask));
    // Connected again: only a click reads it.
    assert_eq!(host.tick(true), Some(look_up(3)));
    assert!(!told(&mut host).expect("connected").not_connected);
    // Nothing is said of what was not being read.
    assert_eq!(host.connection_failed(), None);
    host.apply(step(3, ComparePart::Access(access())), NOW);
    assert_eq!(host.tick(false), None);
    assert!(!told(&mut host).expect("looked up").not_connected);
}

#[test]
fn an_answer_the_open_cluster_cut_is_read_again() {
    let cut = |id: u64, why: GapWhy| {
        let gap = CompareGap {
            side: Side::Left,
            read: ComparedRead::Kind(ComparedKind::Deployment),
            why,
            command: None,
            user: None,
            unchecked: false,
        };
        let answer = Comparison {
            gaps: vec![gap],
            ..Comparison::default()
        };
        let absent = Vec::new();
        let answer = Box::new(answer);
        step(id, ComparePart::Done { absent, answer })
    };
    // Its end came before the failure was known, or after.
    for ended in [true, false] {
        let mut host = CompareHost::new();
        host.handle(&ask(None), false, NOW);
        assert_eq!(host.tick(true), Some(read(1, None)));
        if ended {
            host.apply(cut(1, GapWhy::Unreachable), NOW);
        }
        let stopped = host.connection_failed();
        assert_eq!(stopped, (!ended).then_some(CompareTask::Cancel));
        assert_eq!(host.tick(false), None);
        host.apply(cut(1, GapWhy::Failed), NOW);
        assert_eq!(host.tick(true), Some(read(2, None)), "ended: {ended}");
    }
    // A refusal is an answer.
    let mut host = CompareHost::new();
    host.handle(&ask(None), false, NOW);
    host.tick(true);
    host.apply(cut(1, GapWhy::Forbidden), NOW);
    assert_eq!(host.connection_failed(), None);
    assert_eq!(host.tick(true), None);
}

#[test]
fn a_look_up_that_fails_leaves_what_was_read() {
    let mut host = looked_up();
    host.handle(&read_other(), false, NOW);
    host.tick(true);
    host.apply(done(2), NOW);
    host.handle(&CompareRequest::Leave, false, NOW);
    host.handle(&ask(Some("eks-francfort")), false, NOW);
    assert_eq!(host.tick(true), Some(look_up(3)));
    let failure = ConnectionFailure::new(Code::WatchUnreachable, Default::default());
    host.apply(step(3, ComparePart::Failed(failure)), NOW);
    assert_eq!(host.tick(true), None);
    let report = told(&mut host).expect("told");
    assert_eq!(report.other, Some(OtherCluster::Closed));
    assert!(report.answer.is_some());
    assert_eq!(report.access, None, "nobody knows");
}

#[test]
fn the_page_that_closes_stops_what_is_read() {
    let mut host = looked_up();
    host.handle(&read_other(), false, NOW);
    host.tick(true);
    // Whatever its generation.
    let task = host.handle(&CompareRequest::Leave, true, NOW);
    assert_eq!(task, Some(CompareTask::Cancel));
    assert_eq!(host.tick(true), None);
    host.handle(&ask(Some("eks-francfort")), false, NOW);
    assert_eq!(host.tick(true), Some(look_up(3)));
    let report = told(&mut host).expect("told");
    assert_eq!(report.other, Some(OtherCluster::Ask));
    assert_eq!(report.access, Some(access()));
}

#[test]
fn another_side_forgets_the_one_before() {
    let mut host = CompareHost::new();
    host.handle(&ask(None), false, NOW);
    host.tick(true);
    let task = host.handle(&ask(Some("eks-francfort")), false, NOW);
    assert_eq!(task, Some(CompareTask::Cancel));
    host.apply(done(1), NOW);
    assert!(matches!(host.tick(true), Some(CompareTask::LookUp { .. })));
    let report = told(&mut host).expect("told");
    assert_eq!((report.answer, report.read_at), (None, None));
    // A request of another context changes nothing.
    assert_eq!(host.handle(&ask(None), true, NOW), None);
    assert_eq!(host.tick(true), None);
}

#[test]
fn a_cluster_that_cannot_be_reached_can_be_tried_again() {
    let mut host = looked_up();
    host.handle(&read_other(), false, NOW);
    host.tick(true);
    let failure = ConnectionFailure::new(Code::WatchUnreachable, Default::default());
    host.apply(step(2, ComparePart::Failed(failure.clone())), NOW);
    assert_eq!(host.tick(true), Some(look_up(3)), "not by itself");
    let other = told(&mut host).expect("told").other;
    assert_eq!(other, Some(OtherCluster::Failed(failure)));
    let task = host.handle(&read_other(), false, NOW);
    assert_eq!(task, Some(CompareTask::Cancel), "the look-up");
    assert_eq!(host.tick(true), Some(read(4, Some("eks-francfort"))));
}
