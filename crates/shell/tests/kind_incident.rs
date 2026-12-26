//! The incident report of a container that crashes, on a real cluster: the warnings, how it
//! ended and its last log lines, without the value of the Secret it wrote in them.
//!
//! What hides a value knows how a password is written (`password=…`, the account of a URL), not
//! the values of the Secrets: a container that prints one alone, with nothing around it, is not
//! covered here, and the dialog says that hiding is no guarantee.
//!
//! The parts of the report are chosen by the window: here a small one is made of the same facts,
//! with the same writer.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=plain` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh image` (see `kind_support`).

mod kind_support;

use kd_api::detail::ContainerStateView;
use kd_api::incident::{IncidentFacts, IncidentLog, IncidentObject, IncidentRequest};
use kd_api::issues::{Issue, IssueReason};
use kd_api::{Command, Event};
use kd_catalog::Catalog;
use kd_catalog::incident::{Block, Length, Line, LogText, Report, Section, Words};
use kd_shell::incident::hide;
use kind_support::drive::{Session, apply, deployment, namespace, secret_value, wants};

/// What stands for a password.
const WITNESS: &str = "kd-it-witness-incident-c84f";

/// The Markdown of what `facts` hold about `issue`, and how many values were hidden in it.
fn written(issue: &Issue, facts: &IncidentFacts) -> (String, u32) {
    let IncidentLog::Read { lines, .. } = &facts.log else {
        panic!("{:?}", facts.log);
    };
    let said = |text: &Option<String>| Words::Said(text.clone().unwrap_or_default());
    let warnings = facts.events.iter();
    let warnings = warnings.map(|event| Line(vec![said(&event.reason), said(&event.message)]));
    let log = lines.iter().map(|line| LogText {
        text: line.text.clone(),
        hidden: line.hidden,
    });
    let report = Report {
        title: issue.cause.key.name.clone(),
        notes: String::new(),
        sections: vec![Section {
            title: None,
            blocks: vec![
                Block::Lines(vec![Line(vec![said(&issue.cause.message)])]),
                Block::Items(warnings.collect()),
                Block::Log(log.collect()),
            ],
        }],
        length: Length::Full,
        at: issue.since.unwrap_or_default(),
    };
    let hiding = |text: &str| {
        let hidden = hide(text);
        (hidden.text, hidden.count)
    };
    let written = Catalog::english_utc().write_incident(&report, &hiding);
    (written.text, written.hidden)
}

#[test]
fn the_report_of_a_crash_holds_no_value_of_a_secret() {
    let test = "the_report_of_a_crash_holds_no_value_of_a_secret";
    if !wants(test, "plain") {
        return;
    }
    let ns = "kd-it-incident";
    namespace(ns);
    // It writes its password in two ways, then fails. Its last lines are also in its status:
    // the kubelet puts them there with this policy.
    apply(&format!(
        "apiVersion: v1\n\
         kind: Secret\n\
         metadata: {{name: shop, namespace: {ns}}}\n\
         stringData: {{password: {WITNESS}}}\n\
         ---\n\
         apiVersion: apps/v1\n\
         kind: Deployment\n\
         metadata: {{name: api, namespace: {ns}}}\n\
         spec:\n\
         \x20 selector: {{matchLabels: {{app: api}}}}\n\
         \x20 template:\n\
         \x20   metadata: {{labels: {{app: api}}}}\n\
         \x20   spec:\n\
         \x20     terminationGracePeriodSeconds: 0\n\
         \x20     containers:\n\
         \x20       - name: main\n\
         \x20         image: __IMAGE__\n\
         \x20         terminationMessagePolicy: FallbackToLogsOnError\n\
         \x20         env:\n\
         \x20           - name: PASSWORD\n\
         \x20             valueFrom: {{secretKeyRef: {{name: shop, key: password}}}}\n\
         \x20         command:\n\
         \x20           - sh\n\
         \x20           - -c\n\
         \x20           - |\n\
         \x20             echo starting the shop\n\
         \x20             echo \"password=$PASSWORD\"\n\
         \x20             echo \"cannot reach postgres://shop:$PASSWORD@db:5432/shop\"\n\
         \x20             exit 3\n"
    ));
    assert_eq!(secret_value(ns, "shop", "password"), WITNESS);

    let mut session = Session::start();
    session.send(Command::SubscribeIssues);
    let api = deployment(ns, "api");
    let pick = |event| match event {
        Event::IssuesUpdated { issues } => {
            let mut open = issues.open.into_iter();
            open.find(|issue| issue.cause.key == api)
        }
        _ => None,
    };
    let issue = session.answer("the problem", pick, |issue| {
        issue.reason == IssueReason::CrashLoopBackOff
    });

    // What the dialog asks when it opens.
    session.send(Command::Incident {
        request: IncidentRequest::Ask {
            id: 1,
            objects: vec![IncidentObject {
                key: api.clone(),
                kind: issue.cause.kind.clone(),
            }],
            since: issue.since,
            until: None,
        },
    });
    let pick = |event| match event {
        Event::IncidentUpdated { facts } => Some(facts),
        _ => None,
    };
    let facts = session.answer("the log", pick, |facts| facts.log != IncidentLog::Reading);
    assert_eq!(facts.id, 1);
    let back_off = |reason: &Option<String>| reason.as_deref() == Some("BackOff");
    assert!(
        facts.events.iter().any(|event| back_off(&event.reason)),
        "{:#?}",
        facts.events
    );
    let container = facts.container.as_ref().expect("the container that fails");
    assert_eq!(container.view.name, "main");
    assert!(container.view.restart_count > 0);
    assert!(matches!(
        container.view.state,
        ContainerStateView::Waiting { .. } | ContainerStateView::Terminated { .. }
    ));
    let ended = container.view.last_terminated.as_ref();
    assert_eq!(ended.map(|ended| ended.exit_code), Some(3));
    let IncidentLog::Read { lines, more, .. } = &facts.log else {
        panic!("{:?}", facts.log);
    };
    let hidden: Vec<u32> = lines.iter().map(|line| line.hidden).collect();
    assert_eq!((hidden, *more), (vec![0, 1, 1], false));
    assert_eq!(lines[0].text, "starting the shop");

    let (text, hidden) = written(&issue, &facts);
    // Not shown: its value would be in the log of this test.
    assert!(!text.contains(WITNESS), "a value in the report");
    assert_eq!(hidden, 2);
    for expected in ["starting the shop", "password=[REDACTED", "db:5432/shop"] {
        assert!(text.contains(expected), "no {expected}");
    }
    session.send(Command::Incident {
        request: IncidentRequest::Leave,
    });
    session.end(&[WITNESS]);
}
