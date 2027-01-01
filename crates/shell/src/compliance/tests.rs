//! When the rules and the reports are read and what the page is told, without a thread and
//! without a cluster.

use std::cell::RefCell;
use std::sync::Arc;

use kd_api::resources::KindList;
use kd_api::scans::{FlawCounts, ScanRead};
use kd_api::{Code, Freshness, Kind, Scope};
use kd_core::discovery::{DiscoveredResource, build_kind_list};
use kd_core::engine::EngineChannels;
use kd_core::kinds::builtin_kinds;
use kd_core::model::State;
use kd_core::scans::{About, ReportKind, RuleHead};

use super::*;
use crate::kinds::KindHost;
use crate::scans::FRESH_MS;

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

/// What a cluster serves, with Kyverno and its reports or without.
fn served(kyverno: bool) -> KindList {
    let resource = |group: &str, version: &str, plural: &str, kind: &str| DiscoveredResource {
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        kind: kind.to_string(),
        namespaced: plural != "clusterpolicies",
        verbs: vec!["get".to_string(), "list".to_string()],
    };
    let mut kinds = vec![resource("", "v1", "pods", "Pod")];
    if kyverno {
        kinds.extend([
            resource("kyverno.io", "v1", "clusterpolicies", "ClusterPolicy"),
            resource(
                "wgpolicyk8s.io",
                "v1alpha2",
                "policyreports",
                "PolicyReport",
            ),
        ]);
    }
    build_kind_list(&kinds, NOW)
}

/// `broken` reports with a broken rule, then `clean` ones without.
fn lists(broken: u32, clean: u32) -> Box<Lists> {
    let kind = Arc::new(ReportKind {
        read: ScanRead::Policies,
        group: "wgpolicyk8s.io".to_string(),
        version: "v1alpha2".to_string(),
        plural: "policyreports".to_string(),
        namespaced: true,
    });
    let head = |index: u32| RuleHead {
        at: ReportRef {
            kind: kind.clone(),
            namespace: Some("shop".to_string()),
            name: format!("r-{index:04}"),
        },
        about: Some(About {
            group: None,
            kind: "Deployment".to_string(),
            namespace: Some("shop".to_string()),
            name: format!("api-{index}"),
        }),
        weight: FlawCounts {
            critical: u32::from(index < broken),
            ..FlawCounts::default()
        },
        written_at: Some(NOW),
    };
    Box::new(Lists {
        rules: (0..broken + clean).map(head).collect(),
        ..Lists::default()
    })
}

struct Bench {
    host: ComplianceHost,
    kinds: KindHost,
    state: State,
    holds_pods: bool,
    connected: bool,
}

impl Bench {
    fn new(kinds: KindList) -> Self {
        let mut bench = Bench {
            host: ComplianceHost::new(),
            kinds: KindHost::new(&EngineChannels::new(8), kinds, true),
            state: State::new(),
            holds_pods: false,
            connected: true,
        };
        bench.pods_are(Freshness::Forbidden { at: NOW });
        bench
    }

    fn pods_are(&mut self, freshness: Freshness) {
        let everywhere = Scope {
            kind: Kind::Pod,
            namespace: None,
        };
        self.state.set_freshness(everywhere, freshness);
    }

    fn send(&mut self, command: &Command) -> Option<ComplianceTask> {
        self.host.handle(command, false, NOW)
    }

    fn ask(&mut self, namespaces: &[&str]) -> Option<ComplianceTask> {
        self.ask_at(namespaces, NOW)
    }

    fn ask_at(&mut self, namespaces: &[&str], now: UnixMillis) -> Option<ComplianceTask> {
        let namespaces = namespaces.iter().map(ToString::to_string).collect();
        self.host
            .handle(&Command::AskCompliance { namespaces }, false, now)
    }

    fn tick(&mut self) -> Vec<ComplianceTask> {
        let sees = Sees {
            state: &self.state,
            holds_pods: self.holds_pods,
            kinds: &self.kinds,
        };
        self.host.tick(self.connected, sees, NOW)
    }

    /// What the page was told last.
    fn told(&mut self) -> Option<ComplianceReport> {
        let sink = Sink(RefCell::new(Vec::new()));
        self.host.flush(Generation::default(), &sink);
        match sink.0.into_inner().pop() {
            Some(Event::ComplianceUpdated { report }) => Some(*report),
            None => None,
            other => panic!("{other:?}"),
        }
    }

    fn page(&mut self) -> ComplianceReport {
        self.told().expect("the page is told")
    }

    fn give_rules(&mut self, id: u64, gaps: Vec<ComplianceGap>) {
        let found = Box::default();
        self.host
            .apply(ComplianceInput::Rules { id, found, gaps }, NOW);
    }

    fn give_reports(&mut self, id: u64, lists: Box<Lists>) {
        let gaps = Vec::new();
        self.host
            .apply(ComplianceInput::Reports { id, lists, gaps }, NOW);
    }

    /// Opens the page and reads both sides.
    fn opened(&mut self, namespaces: &[&str], lists: Box<Lists>) {
        assert_eq!(self.ask(namespaces), None);
        let (rules, reports) = both(&self.tick(), namespaces);
        self.give_rules(rules, Vec::new());
        self.give_reports(reports, lists);
    }

    /// Answers the whole reports of the page until none is read: how many tasks there were,
    /// and the names.
    fn read_all(&mut self) -> (usize, Vec<String>) {
        let (mut count, mut read) = (0, Vec::new());
        loop {
            let tasks = self.tick();
            let [ComplianceTask::Wholes { id, reports }] = tasks.as_slice() else {
                assert_eq!(tasks, [], "one task at a time");
                return (count, read);
            };
            count += 1;
            read.extend(reports.iter().map(|at| at.name.clone()));
            let reports = reports
                .iter()
                .map(|at| (at.clone(), Ok(RuleReport::default())))
                .collect();
            let id = *id;
            self.host
                .apply(ComplianceInput::Wholes { id, reports }, NOW);
        }
    }
}

/// The numbers of the two readings of `wanted`, which must be the only tasks.
fn both(tasks: &[ComplianceTask], wanted: &[&str]) -> (u64, u64) {
    match tasks {
        [
            ComplianceTask::Rules {
                id: rules,
                namespaces: own,
                ..
            },
            ComplianceTask::Reports {
                id: reports,
                namespaces: others,
                ..
            },
        ] => {
            assert_eq!(own, wanted);
            assert_eq!(others, wanted);
            (*rules, *reports)
        }
        other => panic!("{other:?}"),
    }
}

fn only_rules(tasks: &[ComplianceTask]) -> u64 {
    match tasks {
        [ComplianceTask::Rules { id, .. }] => *id,
        other => panic!("{other:?}"),
    }
}

fn gap_of_a_list() -> ComplianceGap {
    ComplianceGap {
        read: ComplianceRead::Rules,
        resource: "clusterpolicies.kyverno.io".to_string(),
        why: GapWhy::Forbidden,
        namespace: None,
        command: None,
        user: None,
    }
}

#[test]
fn nothing_is_read_before_the_page_opens_nor_without_the_tools() {
    let mut bench = Bench::new(served(false));
    assert!(!bench.host.is_open());
    assert_eq!(bench.tick(), []);
    assert_eq!(bench.told(), None);

    bench.ask(&[]);
    assert_eq!(bench.tick(), [], "the cluster has none of the tools");
    let page = bench.page();
    assert!(!page.tools.any() && !page.tools_unknown && !page.reading);

    let failed = KindList {
        kinds: builtin_kinds(),
        failure: Some(Code::WatchUnreachable),
        ..KindList::default()
    };
    let mut bench = Bench::new(failed);
    bench.ask(&[]);
    assert_eq!(bench.tick(), []);
    assert!(bench.page().tools_unknown, "not the same as none");
}

#[test]
fn the_rules_do_not_wait_for_the_pods_and_the_reports_do() {
    let mut bench = Bench::new(served(true));
    bench.pods_are(Freshness::Untracked);
    bench.connected = false;
    bench.ask(&[]);
    assert_eq!(bench.tick(), [], "no session");
    bench.connected = true;
    let rules = only_rules(&bench.tick());
    bench.give_rules(rules, Vec::new());
    assert_eq!(bench.tick(), []);
    let page = bench.page();
    assert!(page.read_at.is_some(), "the rules show");
    assert!(page.reading, "who breaks them is not known yet");
    bench.holds_pods = true;
    let tasks = bench.tick();
    assert!(matches!(tasks.as_slice(), [ComplianceTask::Reports { .. }]));
    assert_eq!(bench.tick(), [], "once");
}

#[test]
fn the_reports_with_broken_rules_come_first_and_the_next_ones_on_a_click() {
    let mut bench = Bench::new(served(true));
    let (broken, clean) = (BROKEN + 30, CLEAN + 5);
    let number = |count: usize| u32::try_from(count).expect("a small number");
    bench.opened(&[], lists(number(broken), number(clean)));
    let (tasks, read) = bench.read_all();
    assert_eq!(read.len(), BROKEN + CLEAN);
    assert_eq!(tasks, read.len().div_ceil(GROUP), "the page is told often");
    let first: Vec<&String> = read.iter().take(BROKEN).collect();
    assert!(first.iter().all(|name| ***name < *format!("r-{broken:04}")));
    let page = bench.page();
    assert!(!page.reading && !page.reading_whole);
    assert_eq!(
        (page.reports_read.read, page.reports_read.total),
        (100, 130)
    );

    bench.send(&Command::ReadMoreCompliance);
    assert_eq!(bench.read_all().1.len(), 30 + 5);
    bench.send(&Command::ReadMoreCompliance);
    assert_eq!(bench.read_all().1.len(), 0, "all of them are read");
}

#[test]
fn what_was_read_everywhere_answers_for_a_namespace_unless_a_part_is_missing() {
    let mut bench = Bench::new(served(true));
    bench.opened(&[], lists(0, 0));
    bench.read_all();
    assert_eq!(bench.ask(&["shop"]), None);
    assert_eq!(bench.tick(), [], "nothing to read");
    // Other namespaces than those picked are read.
    let mut bench = Bench::new(served(true));
    bench.opened(&["shop"], lists(0, 0));
    bench.ask(&["web"]);
    both(&bench.tick(), &["web"]);

    let mut bench = Bench::new(served(true));
    bench.ask(&[]);
    let (rules, reports) = both(&bench.tick(), &[]);
    bench.give_rules(rules, vec![gap_of_a_list()]);
    bench.give_reports(reports, lists(0, 0));
    bench.tick();
    assert_eq!(bench.page().gaps, [gap_of_a_list()]);
    bench.ask(&["shop"]);
    only_rules(&bench.tick());
}

/// The model of a rule was just created: the kind of the rule comes with the next reading of
/// what the cluster serves.
#[test]
fn a_kind_of_rules_that_comes_later_is_read_at_once() {
    let mut bench = Bench::new(served(false));
    bench.ask(&[]);
    assert!(bench.tick().is_empty());
    let _ = bench.told();
    let serve = |bench: &mut Bench, kyverno: bool, at: UnixMillis| {
        let mut list = served(kyverno);
        list.discovered_at = Some(at);
        bench.kinds.apply(crate::kinds::KindInput::Kinds(list));
    };
    // The same kinds, read again.
    serve(&mut bench, false, NOW + 1);
    assert!(bench.tick().is_empty());
    let _ = bench.told();

    serve(&mut bench, true, NOW + 2);
    both(&bench.tick(), &[]);
    assert!(bench.told().is_some_and(|page| page.reading));
    assert!(bench.tick().is_empty(), "once");
}

#[test]
fn a_page_opened_again_reads_only_what_is_old() {
    let mut bench = Bench::new(served(true));
    bench.opened(&[], lists(0, 0));
    bench.send(&Command::LeaveCompliance);
    assert!(!bench.host.is_open());
    bench.ask_at(&[], NOW + FRESH_MS - 1);
    assert_eq!(bench.tick(), []);
    assert!(bench.page().read_at.is_some(), "at once");
    bench.send(&Command::LeaveCompliance);
    bench.ask_at(&[], NOW + FRESH_MS);
    both(&bench.tick(), &[]);
    let page = bench.page();
    assert!(
        page.reading && page.read_at.is_some(),
        "what was read stays"
    );
}

#[test]
fn a_change_made_in_the_app_reads_the_rules_again_and_not_the_reports() {
    let mut bench = Bench::new(served(true));
    bench.opened(&[], lists(0, 0));
    bench.tick();
    bench.host.acted();
    let first = only_rules(&bench.tick());
    // Another change while they are read: what comes may be from before it.
    bench.host.acted();
    assert_eq!(bench.tick(), []);
    bench.give_rules(first, Vec::new());
    only_rules(&bench.tick());

    // The page is closed: what was read is not shown again.
    bench.send(&Command::LeaveCompliance);
    bench.host.acted();
    bench.ask(&[]);
    only_rules(&bench.tick());
}

#[test]
fn offline_the_page_keeps_what_was_read_with_its_time() {
    let mut bench = Bench::new(served(true));
    bench.ask(&[]);
    assert!(!bench.host.holds(), "asking replaces nothing");
    let (rules, _) = both(&bench.tick(), &[]);
    // The network goes before the reports are read.
    bench.give_rules(rules, Vec::new());
    bench.host.session_ended();
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    assert!(bench.page().reading, "the reports are still to be read");
    bench.connected = true;
    let tasks = bench.tick();
    let [ComplianceTask::Reports { id, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    bench.give_reports(*id, lists(1, 1));
    bench.read_all();
    bench.page();

    bench.send(&Command::RefreshCompliance);
    assert!(bench.host.holds());
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    let page = bench.page();
    assert_eq!((page.reading, page.read_at), (false, Some(NOW)));
    bench.connected = true;
    both(&bench.tick(), &[]);
}

#[test]
fn closing_the_page_or_losing_the_session_leaves_nothing_behind() {
    let mut bench = Bench::new(served(true));
    bench.ask(&[]);
    let (rules, reports) = both(&bench.tick(), &[]);
    bench.host.session_ended();
    bench.give_rules(rules, Vec::new());
    assert!(bench.host.rules.kept.is_none(), "nobody waits for it");
    let (rules, _) = both(&bench.tick(), &[]);
    assert_eq!(
        bench.send(&Command::LeaveCompliance),
        Some(ComplianceTask::Cancel)
    );
    bench.give_rules(rules, Vec::new());
    bench.give_reports(reports, lists(1, 0));
    assert_eq!(bench.tick(), []);
    assert_eq!(bench.told(), None);
    assert!(bench.host.rules.kept.is_none() && bench.host.reports.kept.is_none());

    // A command of the cluster before opens nothing.
    let stale = Command::AskCompliance {
        namespaces: Vec::new(),
    };
    assert_eq!(bench.host.handle(&stale, true, NOW), None);
    assert!(!bench.host.is_open());
}

/// Both sides, read without a network.
fn lost(rules: u64, reports: u64) -> [ComplianceInput; 2] {
    let gap = || ComplianceGap {
        why: GapWhy::Failed,
        ..gap_of_a_list()
    };
    [
        ComplianceInput::Rules {
            id: rules,
            found: Box::default(),
            gaps: vec![gap()],
        },
        ComplianceInput::Reports {
            id: reports,
            lists: Box::default(),
            gaps: vec![gap()],
        },
    ]
}

#[test]
fn a_reading_that_the_network_cuts_leaves_the_page_as_it_was() {
    let mut bench = Bench::new(served(true));
    bench.opened(&[], lists(1, 1));
    bench.read_all();
    bench.tick();
    let before = bench.page();
    bench.send(&Command::RefreshCompliance);
    let (rules, reports) = both(&bench.tick(), &[]);
    for input in lost(rules, reports) {
        assert!(bench.host.cut(input, NOW + 60_000));
    }
    assert!(bench.host.holds());
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    let kept = bench.page();
    assert_eq!((kept.read_at, kept.reading), (Some(NOW), false));
    assert_eq!((&kept.gaps, &kept.rules), (&before.gaps, &before.rules));
    bench.connected = true;
    both(&bench.tick(), &[]);

    // A first reading says why, and is read again; so does the page opened again soon.
    let mut bench = Bench::new(served(true));
    bench.ask(&[]);
    for _ in 0..2 {
        bench.connected = true;
        let (rules, reports) = both(&bench.tick(), &[]);
        for input in lost(rules, reports) {
            assert!(bench.host.cut(input, NOW));
        }
        assert!(bench.host.holds(), "or it would be read again and again");
        bench.connected = false;
        assert_eq!(bench.tick(), []);
        let said = bench.page();
        assert_eq!((said.gaps.len(), said.reading), (2, false));
        assert!(said.nothing_read, "the page was only tried");
    }
    bench.send(&Command::LeaveCompliance);
    bench.ask(&[]);
    bench.connected = true;
    let (rules, reports) = both(&bench.tick(), &[]);
    // The reports are read, and there is none: the rules alone are missing.
    let [without_rules, _] = lost(rules, reports);
    bench.host.apply(without_rules, NOW);
    bench.give_reports(
        reports,
        Box::new(Lists {
            answered: true,
            ..Lists::default()
        }),
    );
    bench.tick();
    let said = bench.page();
    assert_eq!((said.gaps.len(), said.nothing_read), (1, false));
}

#[test]
fn whole_reports_that_the_network_cuts_are_read_again() {
    let mut bench = Bench::new(served(true));
    bench.opened(&[], lists(2, 0));
    let tasks = bench.tick();
    let [ComplianceTask::Wholes { id, reports }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    let answer = ComplianceInput::Wholes {
        id: *id,
        reports: vec![
            (reports[0].clone(), Ok(RuleReport::default())),
            (reports[1].clone(), Err(GapWhy::Failed)),
        ],
    };
    assert!(bench.host.cut(answer, NOW));
    assert!(bench.host.holds(), "or they would be read again and again");
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    assert!(!bench.page().reading_whole);
    bench.connected = true;
    let (count, again) = bench.read_all();
    assert_eq!((count, again), (1, vec![reports[1].name.clone()]));
}
