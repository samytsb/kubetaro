//! A group action without threads: one popup, then the single request of each object, at
//! most four in flight, and a report that accounts for every object.

use kd_api::edit::EditCause;
use kd_api::group::{GroupConfirmation, GroupEnd, GroupProgress, GroupReport};

use super::*;
use crate::live_runtime::group_target::{GroupTarget, ResolvedObject};

/// The time of the first tick.
const NOW: UnixMillis = 1_800_000_000_000;

fn name(index: usize) -> String {
    format!("api-{index}")
}

fn uid(index: usize) -> String {
    format!("00000000-0000-4000-8000-{index:012x}")
}

/// `count` Pods to delete, `api-0` first.
fn pods(count: usize) -> ResolvedGroup {
    let object = |index: usize| ResolvedObject {
        key: ObjectKey::namespaced(Kind::Pod, "payments", &name(index)),
        target: GroupTarget::Delete(DeleteTarget {
            group: String::new(),
            version: "v1".to_string(),
            plural: "pods".to_string(),
            namespaced: true,
            namespace: Some("payments".to_string()),
            name: name(index),
            uid: uid(index),
            kind_name: "Pod".to_string(),
            consequences: Vec::new(),
            force: false,
        }),
    };
    ResolvedGroup {
        objects: (0..count).map(object).collect(),
        notes: Vec::new(),
        skipped: Vec::new(),
    }
}

/// Asks for the delete of `count` Pods and returns the popup.
fn popup(host: &mut ProtectedHost, count: usize, gate: &Gate<'_>) -> GroupConfirmation {
    host.request_group(TableId::Pods, GroupAction::Delete, Ok(pods(count)), gate);
    match sent(host).as_slice() {
        [Event::GroupConfirmationRequired { confirmation }] => (**confirmation).clone(),
        other => panic!("{other:?}"),
    }
}

/// Presses the button of the popup and returns the first requests.
fn press(host: &mut ProtectedHost, request: u64, gate: &Gate<'_>) -> Vec<ProtectedTask> {
    let tasks = host.handle(&Command::ConfirmGroupAction { request }, gate);
    assert!(tasks.is_empty(), "the requests go with the pump");
    host.pump_group(gate)
}

/// The id, the name and the uid of each delete.
fn deletes(tasks: &[ProtectedTask]) -> Vec<(u64, String, String)> {
    tasks
        .iter()
        .map(|task| match task {
            ProtectedTask::Delete { id, target } => (*id, target.name.clone(), target.uid.clone()),
            other => panic!("not a delete: {other:?}"),
        })
        .collect()
}

fn accept(host: &mut ProtectedHost, id: u64) {
    host.apply(ProtectedInput::Delete {
        id,
        result: DeleteResult::Requested,
    });
}

fn fail(host: &mut ProtectedHost, id: u64, code: Code, params: &[(&str, &str)]) {
    host.apply(ProtectedInput::Delete {
        id,
        result: DeleteResult::Failed {
            code,
            params: params
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        },
    });
}

/// The one report among the events, once; its numbers add up.
fn report(host: &mut ProtectedHost) -> GroupReport {
    let events = sent(host);
    let [Event::GroupFinished { report }] = events.as_slice() else {
        panic!("not one report: {events:?}");
    };
    let refused: usize = report
        .refused
        .iter()
        .map(|reason| reason.objects.len())
        .sum();
    assert_eq!(
        report.accepted as usize + refused + report.not_sent.len(),
        report.total as usize,
        "{report:?}"
    );
    (**report).clone()
}

fn rejected_code(events: &[Event]) -> Option<Code> {
    match events {
        [Event::GroupRejected { code, .. }] => Some(*code),
        _ => None,
    }
}

#[test]
fn a_group_sends_the_objects_of_its_popup_in_order_four_at_a_time() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let confirmation = popup(&mut host, 7, &gate);
    assert_eq!(confirmation.context, CONTEXT);
    assert_eq!(
        confirmation.identity,
        "arn:aws:iam::123456789012:role/admin"
    );
    assert_eq!(confirmation.kind_name, "Pod");
    assert_eq!(confirmation.namespaces[0].count, 7);
    let shown: Vec<(String, String)> = confirmation
        .objects
        .iter()
        .map(|object| (object.name.clone(), object.uid.clone()))
        .collect();
    assert!(
        host.pump_group(&gate).is_empty(),
        "nothing before the button"
    );

    let mut waiting: VecDeque<(u64, String, String)> =
        deletes(&press(&mut host, confirmation.request, &gate)).into();
    assert_eq!(waiting.len(), 4);
    assert!(host.pump_group(&gate).is_empty(), "no room");
    // The same button twice sends nothing more and rejects nothing.
    assert!(press(&mut host, confirmation.request, &gate).is_empty());
    assert!(sent(&mut host).is_empty());

    let mut order = Vec::new();
    while let Some((id, name, uid)) = waiting.pop_front() {
        order.push((name, uid));
        accept(&mut host, id);
        waiting.extend(deletes(&host.pump_group(&gate)));
        assert!(waiting.len() <= 4);
    }
    assert_eq!(order, shown, "the objects and the uids the popup showed");
    let report = report(&mut host);
    assert_eq!((report.accepted, report.end), (7, GroupEnd::Done));
    assert!(report.refused.is_empty() && report.not_sent.is_empty());
    let (table, keys) = host.take_group_accepted().expect("the accepted objects");
    assert_eq!((table, keys.len()), (TableId::Pods, 7));
    assert!(host.take_group_accepted().is_none(), "once");
    assert!(host.pump_group(&gate).is_empty() && sent(&mut host).is_empty());
}

#[test]
fn a_confirm_that_is_not_the_one_of_the_popup_sends_nothing() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let other_identity = IdentityStatus::Confirmed {
        user: "jane".to_string(),
        groups: Vec::new(),
    };
    let unconfirmed = IdentityStatus::Unconfirmed;
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    let cases = [
        (live(&other_identity, CONTEXT), Code::ProtectedRequestStale),
        (live(&identity, OTHER_CONTEXT), Code::ProtectedRequestStale),
        (
            live(&unconfirmed, CONTEXT),
            Code::ProtectedIdentityUnconfirmed,
        ),
        (offline, Code::ProtectedOffline),
    ];
    for (changed, code) in cases {
        let mut host = ProtectedHost::new();
        let request = popup(&mut host, 2, &gate).request;
        assert!(press(&mut host, request, &changed).is_empty());
        assert_eq!(rejected_code(&sent(&mut host)), Some(code));
        // The popup is gone: the right session does not bring it back.
        assert!(press(&mut host, request, &gate).is_empty());
        assert_eq!(
            rejected_code(&sent(&mut host)),
            Some(Code::ProtectedRequestStale)
        );
    }

    // Another number, then a cancel, then a popup replaced by another one.
    let mut host = ProtectedHost::new();
    let request = popup(&mut host, 2, &gate).request;
    assert!(press(&mut host, request + 9, &gate).is_empty());
    assert_eq!(
        rejected_code(&sent(&mut host)),
        Some(Code::ProtectedRequestStale)
    );
    host.handle(&Command::CancelGroupAction, &gate);
    assert!(press(&mut host, request, &gate).is_empty());
    assert_eq!(
        rejected_code(&sent(&mut host)),
        Some(Code::ProtectedRequestStale)
    );
    let first = popup(&mut host, 2, &gate).request;
    let single = super::request(&mut host, exec_action(), &gate);
    assert!(matches!(
        single.as_slice(),
        [Event::ConfirmationRequired { .. }]
    ));
    assert!(press(&mut host, first, &gate).is_empty());
    assert_eq!(
        rejected_code(&sent(&mut host)),
        Some(Code::ProtectedRequestStale)
    );
    popup(&mut host, 2, &gate);
    assert!(host.pending().is_none(), "a group replaces a single popup");
    assert!(host.take_group_accepted().is_none());
}

#[test]
fn a_group_without_a_popup_says_why() {
    let identity = confirmed();
    let unconfirmed = IdentityStatus::Unavailable;
    let gate = live(&identity, CONTEXT);
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    let mut host = ProtectedHost::new();
    let code = |host: &mut ProtectedHost, resolved, gate: &Gate<'_>| {
        host.request_group(TableId::Pods, GroupAction::Delete, resolved, gate);
        match sent(host).as_slice() {
            [Event::GroupUnavailable { code, .. }] => *code,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        code(&mut host, Ok(pods(2)), &live(&unconfirmed, CONTEXT)),
        Code::ProtectedIdentityUnconfirmed
    );
    assert_eq!(
        code(&mut host, Ok(pods(2)), &offline),
        Code::ProtectedOffline
    );
    assert_eq!(
        code(
            &mut host,
            Err((Code::GroupNothingToSend, Params::new())),
            &gate
        ),
        Code::GroupNothingToSend
    );
    // One group at a time.
    let request = popup(&mut host, 5, &gate).request;
    assert_eq!(press(&mut host, request, &gate).len(), 4);
    assert_eq!(code(&mut host, Ok(pods(2)), &gate), Code::GroupRunning);
}

#[test]
fn a_stop_a_lost_connection_or_another_identity_sends_nothing_more() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let other_identity = IdentityStatus::Confirmed {
        user: "jane".to_string(),
        groups: Vec::new(),
    };
    let mut offline = live(&identity, CONTEXT);
    offline.connected = false;
    type Break<'a> = Box<dyn Fn(&mut ProtectedHost, u64) + 'a>;
    let cases: [(Break<'_>, GroupEnd); 4] = [
        (
            Box::new(|host, request| {
                host.handle(&Command::StopGroupAction { request }, &gate);
            }),
            GroupEnd::Stopped,
        ),
        (
            Box::new(|host, _| host.watch_group(&offline)),
            GroupEnd::Disconnected,
        ),
        (
            Box::new(|host, _| host.watch_group(&live(&other_identity, CONTEXT))),
            GroupEnd::IdentityChanged,
        ),
        (
            Box::new(|host, _| host.watch_group(&live(&identity, OTHER_CONTEXT))),
            GroupEnd::IdentityChanged,
        ),
    ];
    for (cut, end) in cases {
        let mut host = ProtectedHost::new();
        let request = popup(&mut host, 7, &gate).request;
        let first = deletes(&press(&mut host, request, &gate));
        // A stop for another group changes nothing.
        host.handle(
            &Command::StopGroupAction {
                request: request + 1,
            },
            &gate,
        );
        accept(&mut host, first[0].0);
        assert_eq!(host.pump_group(&gate).len(), 1);
        cut(&mut host, request);
        host.tick_group(NOW);
        assert!(matches!(
            sent(&mut host).as_slice(),
            [Event::GroupProgressed {
                progress: GroupProgress { stopping: true, .. }
            }]
        ));
        // The session comes back as it was: the group does not go on. The report waits
        // for the four requests in flight.
        for (id, _, _) in &first[1..] {
            accept(&mut host, *id);
            assert!(host.pump_group(&gate).is_empty());
            assert!(sent(&mut host).is_empty(), "one request is in flight");
        }
        accept(&mut host, first[3].0 + 1);
        assert!(host.pump_group(&gate).is_empty());
        let report = report(&mut host);
        assert_eq!((report.accepted, report.end), (5, end));
        let not_sent: Vec<&str> = report
            .not_sent
            .iter()
            .map(|key| key.name.as_str())
            .collect();
        assert_eq!(not_sent, ["api-5", "api-6"]);
        assert!(host.pump_group(&gate).is_empty() && sent(&mut host).is_empty());
    }
}

#[test]
fn a_stop_once_everything_is_sent_changes_nothing() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let request = popup(&mut host, 2, &gate).request;
    let tasks = deletes(&press(&mut host, request, &gate));
    host.handle(&Command::StopGroupAction { request }, &gate);
    for (id, _, _) in tasks {
        accept(&mut host, id);
    }
    host.pump_group(&gate);
    assert_eq!(report(&mut host).end, GroupEnd::Done);
}

#[test]
fn four_requests_in_a_row_without_an_answer_end_the_group() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let request = popup(&mut host, 12, &gate).request;
    let mut waiting: VecDeque<u64> = press(&mut host, request, &gate)
        .iter()
        .map(|task| match task {
            ProtectedTask::Delete { id, .. } => *id,
            other => panic!("{other:?}"),
        })
        .collect();
    let mut sent_count = waiting.len();
    let mut answer = |host: &mut ProtectedHost, answered: bool| {
        let id = waiting.pop_front().expect("a request in flight");
        if answered {
            accept(host, id);
        } else {
            fail(host, id, Code::DeleteNoAnswer, &[]);
        }
        for (id, _, _) in deletes(&host.pump_group(&gate)) {
            waiting.push_back(id);
            sent_count += 1;
        }
        (waiting.len(), sent_count)
    };
    // Three, then an answer: the count starts again.
    for answered in [false, false, false, true, false, false, false] {
        answer(&mut host, answered);
    }
    assert_eq!(answer(&mut host, false), (3, 11), "the fourth in a row");
    assert_eq!(answer(&mut host, false), (2, 11));
    answer(&mut host, true);
    assert!(sent(&mut host).is_empty());
    answer(&mut host, true);
    let report = report(&mut host);
    assert_eq!(report.end, GroupEnd::NoAnswer);
    assert_eq!((report.accepted, report.not_sent.len()), (3, 1));
    assert_eq!(report.refused[0].code, Code::DeleteNoAnswer);
    assert_eq!(report.refused[0].objects.len(), 8);
}

#[test]
fn an_object_the_session_never_sent_is_not_sent_and_ends_the_group() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let request = popup(&mut host, 6, &gate).request;
    let tasks = deletes(&press(&mut host, request, &gate));
    // The end of the session as the I/O side tells it: what was sent has no answer, what
    // comes after was refused without a request.
    fail(&mut host, tasks[0].0, Code::DeleteNoAnswer, &[]);
    let next = deletes(&host.pump_group(&gate));
    for (id, _, _) in &tasks[1..] {
        fail(&mut host, *id, Code::DeleteNoAnswer, &[]);
    }
    fail(&mut host, next[0].0, Code::ProtectedOffline, &[]);
    assert!(host.pump_group(&gate).is_empty());
    let report = report(&mut host);
    assert_eq!(report.end, GroupEnd::Disconnected);
    assert_eq!(report.accepted, 0);
    assert_eq!(report.refused.len(), 1);
    let not_sent: Vec<&str> = report
        .not_sent
        .iter()
        .map(|key| key.name.as_str())
        .collect();
    assert_eq!(not_sent, ["api-4", "api-5"]);
}

/// The network goes away and the app still reads "connected": each request fails before
/// it leaves. The cluster refused nothing, and the objects after it are not tried.
#[test]
fn a_server_out_of_reach_is_not_a_refusal_and_ends_the_group() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    for (code, refused, end) in [
        (Code::WatchUnreachable, 0, GroupEnd::Disconnected),
        (Code::WatchProxyFailed, 0, GroupEnd::Disconnected),
        (Code::AuthTlsFailed, 0, GroupEnd::Disconnected),
        (Code::AuthPluginFailed, 0, GroupEnd::Disconnected),
        // The cluster answered.
        (Code::AuthUnauthorized, 6, GroupEnd::Done),
    ] {
        let mut host = ProtectedHost::new();
        let request = popup(&mut host, 6, &gate).request;
        let mut waiting = deletes(&press(&mut host, request, &gate));
        let mut tried = 0;
        while !waiting.is_empty() {
            for (id, _, _) in std::mem::take(&mut waiting) {
                tried += 1;
                fail(&mut host, id, code, &[]);
            }
            waiting = deletes(&host.pump_group(&gate));
        }
        let report = report(&mut host);
        assert_eq!((report.accepted, report.end), (0, end), "{code}");
        assert_eq!(report.not_sent.len(), 6 - refused, "{code}");
        assert_eq!(tried, if refused == 0 { 4 } else { 6 }, "{code}");
    }
}

#[test]
fn a_refusal_does_not_stop_a_group_and_the_reasons_are_grouped() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let request = popup(&mut host, 6, &gate).request;
    let tasks = deletes(&press(&mut host, request, &gate));
    let check = "kubectl auth can-i delete pods --namespace=payments";
    let forbidden = |message| [(param::COMMAND, check), (param::MESSAGE, message)];
    // Answered out of order: the first object of the list gives the message.
    fail(
        &mut host,
        tasks[2].0,
        Code::DeleteForbidden,
        &forbidden("third"),
    );
    fail(
        &mut host,
        tasks[0].0,
        Code::DeleteForbidden,
        &forbidden("first"),
    );
    // Already gone: what was asked for.
    fail(&mut host, tasks[1].0, Code::DeleteNotFound, &[]);
    fail(&mut host, tasks[3].0, Code::DeleteConflict, &[]);
    let last = deletes(&host.pump_group(&gate));
    assert_eq!(last.len(), 2);
    for (id, _, _) in last {
        accept(&mut host, id);
    }
    host.pump_group(&gate);
    let report = report(&mut host);
    assert_eq!((report.accepted, report.end), (3, GroupEnd::Done));
    let [first, second] = report.refused.as_slice() else {
        panic!("{:?}", report.refused);
    };
    assert_eq!(
        (first.code, first.objects.len()),
        (Code::DeleteForbidden, 2)
    );
    assert_eq!(first.objects[0].name, "api-0");
    let param = |name: &str| first.params.get(name).map(String::as_str);
    assert_eq!(param(param::MESSAGE), Some("first"));
    assert_eq!(param(param::COMMAND), Some(check));
    assert_eq!(param(param::KIND), Some("Pod"));
    assert_eq!((param(param::NAME), param(param::NAMESPACE)), (None, None));
    assert_eq!(second.code, Code::DeleteConflict);
    assert_eq!(
        second.params.get(param::NAME).map(String::as_str),
        Some("api-3"),
        "one object: its name"
    );
    // The refused ones keep their check.
    let (_, keys) = host.take_group_accepted().expect("the accepted objects");
    let names: Vec<&str> = keys.iter().map(|key| key.name.as_str()).collect();
    assert_eq!(names, ["api-1", "api-4", "api-5"]);
}

#[test]
fn a_write_group_sends_the_single_action_and_keeps_its_causes() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let deployments = Kind::Resource(kd_api::resources::ResourceId::of("apps", "deployments"));
    let key = ObjectKey::namespaced(deployments, "payments", "web");
    let target = WriteTarget {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: "deployments".to_string(),
        namespace: Some("payments".to_string()),
        name: "web".to_string(),
        kind_name: "Deployment".to_string(),
        uid: uid(1),
        replicas: Some(2),
        job: None,
        sync: None,
        rollback: None,
        application: None,
        finalizer: None,
        rollout: None,
        policy: None,
        notes: Vec::new(),
    };
    let action = GroupAction::Scale { replicas: 5 };
    let resolved = ResolvedGroup {
        objects: vec![ResolvedObject {
            key: key.clone(),
            target: GroupTarget::Write(target.clone()),
        }],
        notes: Vec::new(),
        skipped: Vec::new(),
    };
    host.request_group(TableId::Resources, action, Ok(resolved), &gate);
    let events = sent(&mut host);
    let [Event::GroupConfirmationRequired { confirmation }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(confirmation.objects[0].replicas, Some(2));
    let tasks = press(&mut host, confirmation.request, &gate);
    let [
        ProtectedTask::Write {
            id,
            action: single,
            target: sent_target,
        },
    ] = tasks.as_slice()
    else {
        panic!("{tasks:?}");
    };
    assert_eq!(
        *single,
        ProtectedAction::Scale {
            object: key,
            replicas: 5
        }
    );
    assert_eq!(*sent_target, target);
    let causes = vec![EditCause {
        field: Some("spec.replicas".to_string()),
        reason: None,
        message: Some("too big".to_string()),
    }];
    host.apply(ProtectedInput::Write {
        id: *id,
        result: EditResult::Failed {
            code: Code::ScaleInvalid,
            params: Params::new(),
            causes: causes.clone(),
        },
    });
    host.pump_group(&gate);
    let report = report(&mut host);
    assert_eq!(report.refused[0].causes, causes);
    assert_eq!(report.kind_name, "Deployment");
}

#[test]
fn the_progress_is_sent_at_most_once_per_interval() {
    let mut host = ProtectedHost::new();
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let request = popup(&mut host, 9, &gate).request;
    host.tick_group(NOW);
    assert!(sent(&mut host).is_empty(), "no group runs");
    let tasks = deletes(&press(&mut host, request, &gate));
    let progress = |events: &[Event]| match events {
        [Event::GroupProgressed { progress }] => Some(*progress),
        [] => None,
        other => panic!("{other:?}"),
    };
    host.tick_group(NOW);
    assert_eq!(
        progress(&sent(&mut host)),
        Some(GroupProgress {
            request,
            total: 9,
            accepted: 0,
            refused: 0,
            in_flight: 4,
            stopping: false,
        }),
        "at once when it starts"
    );
    host.tick_group(NOW + 1_000);
    assert_eq!(progress(&sent(&mut host)), None, "no number changed");
    accept(&mut host, tasks[0].0);
    host.tick_group(NOW + 1_001);
    // Not read yet, then another one: only the last is sent.
    accept(&mut host, tasks[1].0);
    host.tick_group(NOW + 1_100);
    host.tick_group(NOW + 1_201);
    let last = progress(&sent(&mut host)).expect("one progress");
    assert_eq!((last.accepted, last.in_flight), (2, 2));
    accept(&mut host, tasks[2].0);
    host.tick_group(NOW + 1_300);
    assert_eq!(progress(&sent(&mut host)), None, "too soon");
    // None after the report.
    host.handle(&Command::StopGroupAction { request }, &gate);
    host.tick_group(NOW + 2_000);
    accept(&mut host, tasks[3].0);
    host.pump_group(&gate);
    host.tick_group(NOW + 3_000);
    assert_eq!(report(&mut host).accepted, 4);
}
