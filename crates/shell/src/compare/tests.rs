//! When the two sides are read, without a thread and without a cluster.

use std::cell::RefCell;

use kd_api::Code;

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
    let context = "eks-francfort".to_string();
    assert_eq!(
        host.tick(true),
        Some(CompareTask::LookUp { id: 1, context })
    );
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
fn another_cluster_waits_for_a_click_and_is_never_read_again_by_itself() {
    let mut host = looked_up();
    let asks = OtherCluster::Ask {
        access: Some(access()),
    };
    let report = told(&mut host).expect("how it would be reached");
    assert_eq!((report.other, report.reading), (Some(asks), false));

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
    assert_eq!(host.tick(true), None);
    let report = told(&mut host).expect("shown again");
    assert_eq!(report.read_at, Some(NOW));
    host.handle(&CompareRequest::Refresh, false, later);
    assert_eq!(host.tick(true), Some(read(3, Some("eks-francfort"))));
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
            None => host.session_ended(),
        }
        assert_eq!(host.tick(true), None, "it waits for another click");
        let report = told(&mut host).expect("it asks");
        assert!(matches!(report.other, Some(OtherCluster::Ask { .. })));
        assert!(!report.reading);
        // What was running answers nobody.
        host.apply(done(2), NOW);
        assert_eq!(host.tick(true), None);
        assert_eq!(told(&mut host), None);
    }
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
    assert_eq!(host.tick(true), None);
    let other = told(&mut host).expect("told").other;
    assert!(matches!(other, Some(OtherCluster::Ask { access: Some(_) })));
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
    assert_eq!(host.tick(true), None, "not by itself");
    let other = told(&mut host).expect("told").other;
    assert_eq!(other, Some(OtherCluster::Failed(failure)));
    host.handle(&read_other(), false, NOW);
    assert_eq!(host.tick(true), Some(read(3, Some("eks-francfort"))));
}
