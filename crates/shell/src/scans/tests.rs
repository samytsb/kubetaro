//! When the reports are read and what the page and the tab are told, without a thread and
//! without a cluster.

use std::cell::RefCell;
use std::sync::Arc;

use kd_api::resources::KindList;
use kd_api::scans::{FlawCounts, ScanRead, TRIVY_CHECKS, TRIVY_GROUP, TRIVY_IMAGES};
use kd_api::{Code, Scope};
use kd_core::decode_pod::decode_pod;
use kd_core::discovery::{DiscoveredResource, build_kind_list};
use kd_core::engine::EngineChannels;
use kd_core::kinds::builtin_kinds;
use kd_core::model::{FirstList, Interner};
use kd_core::scans::{ImageHead, ReportKind};
use serde_json::json;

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

/// What a cluster serves, with Trivy Operator or without.
fn served(trivy: bool) -> KindList {
    let resource = |group: &str, version: &str, plural: &str, kind: &str| DiscoveredResource {
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        kind: kind.to_string(),
        namespaced: true,
        verbs: vec!["get".to_string(), "list".to_string(), "watch".to_string()],
    };
    let mut kinds = vec![
        resource("", "v1", "pods", "Pod"),
        resource("apps", "v1", "deployments", "Deployment"),
    ];
    if trivy {
        kinds.push(resource(
            TRIVY_GROUP,
            "v1alpha1",
            TRIVY_IMAGES,
            "VulnerabilityReport",
        ));
        kinds.push(resource(
            TRIVY_GROUP,
            "v1alpha1",
            TRIVY_CHECKS,
            "ConfigAuditReport",
        ));
    }
    build_kind_list(&kinds, NOW)
}

fn report(read: ScanRead, namespace: &str, name: &str) -> ReportRef {
    let plural = match read {
        ScanRead::Images => TRIVY_IMAGES,
        _ => TRIVY_CHECKS,
    };
    ReportRef {
        kind: Arc::new(ReportKind {
            read,
            group: TRIVY_GROUP.to_string(),
            version: "v1alpha1".to_string(),
            plural: plural.to_string(),
            namespaced: true,
        }),
        namespace: Some(namespace.to_string()),
        name: name.to_string(),
    }
}

fn serious(critical: u32) -> FlawCounts {
    FlawCounts {
        critical,
        ..FlawCounts::default()
    }
}

/// `count` images, in `shop` and `web` in turn: the StatefulSet `db-0` has the most.
fn lists(count: u32) -> Box<Lists> {
    let mut lists = Lists::default();
    for index in 0..count {
        let namespace = if index % 2 == 0 { "shop" } else { "web" };
        let name = format!("db-{index}");
        lists.images.push(ImageHead {
            at: report(ScanRead::Images, namespace, &name),
            owner: ("StatefulSet".to_string(), name),
            container: "app".to_string(),
            repository: format!("shop/db-{index}"),
            tag: "1".to_string(),
            counts: serious(1_000 - index),
            written_at: Some(NOW),
        });
    }
    Box::new(lists)
}

struct Bench {
    host: ScansHost,
    kinds: KindHost,
    state: State,
    holds_pods: bool,
    connected: bool,
}

impl Bench {
    /// A cluster with `count` StatefulSets of one Pod.
    fn new(kinds: KindList, count: u32) -> Self {
        let mut state = State::new();
        let mut interner = Interner::default();
        for index in 0..count {
            let namespace = if index % 2 == 0 { "shop" } else { "web" };
            let name = format!("db-{index}-0");
            let pod = json!({
                "metadata": {
                    "namespace": namespace, "name": name,
                    "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3e",
                    "ownerReferences": [{"kind": "StatefulSet", "name": format!("db-{index}"),
                        "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3f", "controller": true}],
                },
                "spec": {"containers": [{"name": "app", "image": format!("shop/db-{index}:1")}]},
                "status": {"phase": "Running"},
            });
            let pod = decode_pod(&pod.to_string(), &mut interner).expect("a Pod");
            state
                .pods
                .insert(ObjectKey::namespaced(Kind::Pod, namespace, &name), pod);
        }
        let mut bench = Bench {
            host: ScansHost::new(),
            kinds: KindHost::new(&EngineChannels::new(8), kinds, true),
            state,
            holds_pods: true,
            connected: true,
        };
        bench.pods_are(Freshness::Live);
        bench
    }

    fn pods_are(&mut self, freshness: Freshness) {
        let everywhere = Scope {
            kind: Kind::Pod,
            namespace: None,
        };
        self.state.set_freshness(everywhere, freshness);
    }

    fn send(&mut self, command: &Command) -> Option<ScansTask> {
        self.host.handle(command, false, NOW)
    }

    fn tick(&mut self) -> Vec<ScansTask> {
        self.tick_at(NOW)
    }

    fn tick_at(&mut self, now: UnixMillis) -> Vec<ScansTask> {
        let sees = Sees {
            state: &self.state,
            holds_pods: self.holds_pods,
            kinds: &self.kinds,
        };
        self.host.tick(self.connected, sees, now)
    }

    /// What the page and the tab were told last.
    fn told(&mut self) -> (Option<ScansReport>, Option<WorkloadScans>) {
        let sink = Sink(RefCell::new(Vec::new()));
        self.host.flush(Generation::default(), &sink);
        let (mut page, mut tab) = (None, None);
        for event in sink.0.into_inner() {
            match event {
                Event::ScansUpdated { report } => page = Some(*report),
                Event::WorkloadScansUpdated { scans } => tab = Some(*scans),
                other => panic!("{other:?}"),
            }
        }
        (page, tab)
    }

    fn page(&mut self) -> ScansReport {
        self.told().0.expect("the page is told")
    }

    /// Opens the page and gives it the lists of `count` images.
    fn listed(&mut self, count: u32) {
        assert_eq!(self.send(&ask(&[])), None);
        let id = lists_of(&self.tick(), &[]);
        self.host.apply(
            ScansInput::Lists {
                id,
                lists: lists(count),
                gaps: Vec::new(),
            },
            NOW,
        );
    }

    /// Answers the whole reports of `tasks`, then goes on until nothing is read. How many
    /// tasks there were, and the reports.
    fn read_all(&mut self) -> (usize, Vec<ReportRef>) {
        let (mut count, mut read) = (0, Vec::new());
        loop {
            let tasks = self.tick();
            let [ScansTask::Wholes { id, reports }] = tasks.as_slice() else {
                assert_eq!(tasks, [], "one task at a time");
                return (count, read);
            };
            count += 1;
            read.extend(reports.clone());
            self.answer(*id, reports);
        }
    }

    fn answer(&mut self, id: u64, reports: &[ReportRef]) {
        let reports = reports
            .iter()
            .map(|at| {
                assert_eq!(
                    at.kind.read,
                    ScanRead::Images,
                    "the rules are of another page"
                );
                (at.clone(), Ok(Default::default()))
            })
            .collect();
        self.host.apply(ScansInput::Wholes { id, reports }, NOW);
    }
}

fn ask(namespaces: &[&str]) -> Command {
    Command::AskScans {
        namespaces: namespaces.iter().map(ToString::to_string).collect(),
    }
}

/// The number of the only task, which must list the reports of `wanted`.
fn lists_of(tasks: &[ScansTask], wanted: &[&str]) -> u64 {
    match tasks {
        [ScansTask::Lists { id, namespaces, .. }] => {
            assert_eq!(namespaces, wanted);
            *id
        }
        other => panic!("{other:?}"),
    }
}

fn count_of(reports: &[ReportRef], read: ScanRead) -> usize {
    reports.iter().filter(|at| at.kind.read == read).count()
}

#[test]
fn nothing_is_read_before_the_page_opens_nor_without_the_tools() {
    let mut bench = Bench::new(served(false), 2);
    assert!(!bench.host.is_open());
    assert_eq!(bench.tick(), []);
    assert_eq!(bench.told(), (None, None));

    bench.send(&ask(&[]));
    assert_eq!(bench.tick(), [], "the cluster has none of the tools");
    let page = bench.page();
    assert!(!page.tools.any() && !page.tools_unknown);
    assert!(!page.reading && page.read_at.is_none());
}

#[test]
fn a_tool_installed_while_the_app_runs_is_read_at_once() {
    let mut bench = Bench::new(served(false), 2);
    bench.send(&ask(&[]));
    assert_eq!(bench.tick(), []);
    let mut later = served(true);
    later.discovered_at = Some(NOW + 1);
    bench.kinds.apply(crate::kinds::KindInput::Kinds(later));
    lists_of(&bench.tick(), &[]);
    assert!(bench.page().tools.images);
    assert_eq!(bench.tick(), [], "once");
}

#[test]
fn a_cluster_that_does_not_say_what_it_serves_is_not_one_without_the_tools() {
    let not_yet = KindList {
        kinds: builtin_kinds(),
        ..KindList::default()
    };
    let mut bench = Bench::new(not_yet.clone(), 0);
    bench.send(&ask(&[]));
    assert_eq!(bench.tick(), []);
    let page = bench.page();
    assert!(page.reading && !page.tools_unknown, "it is waiting");

    let failed = KindList {
        failure: Some(Code::WatchUnreachable),
        ..not_yet
    };
    let mut bench = Bench::new(failed, 0);
    bench.send(&ask(&[]));
    assert_eq!(bench.tick(), []);
    let page = bench.page();
    assert!(page.tools_unknown && !page.reading);
}

#[test]
fn the_lists_wait_for_the_session_and_for_the_pods() {
    let mut bench = Bench::new(served(true), 2);
    bench.connected = false;
    bench.send(&ask(&[]));
    assert_eq!(bench.tick(), []);
    bench.connected = true;
    bench.holds_pods = false;
    bench.pods_are(Freshness::Untracked);
    assert_eq!(bench.tick(), [], "nothing says what runs");
    assert!(bench.page().reading);
    // They will not come: the page shows what the reports name.
    bench.pods_are(Freshness::Forbidden { at: NOW });
    lists_of(&bench.tick(), &[]);
    assert_eq!(bench.tick(), [], "once");
}

/// The first list of the Pods failed: the page does not wait for it, and is made again when it
/// comes.
#[test]
fn the_lists_do_not_wait_for_pods_that_failed() {
    let mut bench = Bench::new(served(true), 2);
    bench.holds_pods = false;
    bench.pods_are(Freshness::Untracked);
    let everywhere = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    let awaited = &mut bench.state.awaited;
    awaited.insert(everywhere.clone(), FirstList::Reading);
    bench.send(&ask(&[]));
    assert_eq!(bench.tick(), [], "they are being read");
    bench.state.awaited.insert(everywhere, FirstList::Failed);
    lists_of(&bench.tick(), &[]);
}

#[test]
fn the_worst_are_read_by_itself_and_the_next_ones_on_a_click() {
    let mut bench = Bench::new(served(true), 130);
    bench.listed(130);
    let (tasks, read) = bench.read_all();
    assert_eq!(count_of(&read, ScanRead::Images), IMAGES);
    assert_eq!((tasks, read.len()), (IMAGES / GROUP, IMAGES));
    // The worst first.
    let first: Vec<&str> = read.iter().take(3).map(|at| at.name.as_str()).collect();
    assert_eq!(first, ["db-0", "db-1", "db-2"]);
    let page = bench.page();
    assert_eq!((page.images_read.read, page.images_read.left()), (20, 110));
    assert!(!page.reading && !page.reading_whole);

    bench.send(&Command::ReadMoreScans);
    assert_eq!(bench.read_all().1.len(), IMAGES);
}

#[test]
fn an_unfolded_image_is_read_beside_the_others() {
    let mut bench = Bench::new(served(true), 60);
    bench.listed(60);
    let first = bench.tick();
    let open = |image: &str| Command::OpenScan {
        image: image.to_string(),
    };
    bench.send(&open("shop/db-50:1"));
    let tasks = bench.tick();
    let [ScansTask::Wholes { id, reports }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    assert_eq!(reports, &[report(ScanRead::Images, "shop", "db-50")]);
    // One that is being read, and one the page does not have, ask nothing.
    bench.send(&open("shop/db-0:1"));
    assert_eq!(bench.tick(), []);
    bench.send(&open("other:1"));
    assert_eq!(bench.tick(), []);

    bench.answer(*id, reports);
    bench.tick();
    let page = bench.page();
    assert_eq!(page.images_read.read, 1);
    let of = |image: &str| page.images.iter().find(|scan| scan.image == image);
    assert!(of("shop/db-50:1").is_some_and(|scan| scan.fixes.is_some()));
    // Read once: unfolding it again asks nothing.
    bench.send(&open("shop/db-50:1"));
    assert_eq!(bench.tick(), []);
    let [ScansTask::Wholes { id, .. }] = first.as_slice() else {
        panic!("{first:?}");
    };
    assert_ne!(*id, 0);
}

#[test]
fn other_namespaces_are_taken_from_the_lists_of_all_of_them() {
    let mut bench = Bench::new(served(true), 6);
    bench.listed(6);
    bench.read_all();
    assert_eq!(bench.page().images_total, 6);

    assert_eq!(bench.send(&ask(&["web"])), None);
    assert_eq!(bench.tick(), [], "listed and read already");
    let page = bench.page();
    assert_eq!(page.images_total, 3);
    assert!(
        page.images
            .iter()
            .all(|scan| scan.runs[0].namespace == "web")
    );
}

#[test]
fn a_list_that_was_refused_is_asked_again_for_the_namespaces_picked() {
    let mut bench = Bench::new(served(true), 2);
    bench.send(&ask(&[]));
    let id = lists_of(&bench.tick(), &[]);
    let gap = ScanGap {
        read: ScanRead::Images,
        why: GapWhy::Forbidden,
        namespace: None,
        command: None,
        user: None,
    };
    // Another list was read, and is empty.
    let answer = |id: u64, gaps: Vec<ScanGap>| ScansInput::Lists {
        id,
        lists: Box::new(Lists {
            answered: true,
            ..Lists::default()
        }),
        gaps,
    };
    bench.host.apply(answer(id, vec![gap.clone()]), NOW);
    bench.tick();
    let page = bench.page();
    assert_eq!(page.gaps, [gap]);
    assert!(!page.nothing_read);

    bench.send(&ask(&["shop"]));
    let id = lists_of(&bench.tick(), &["shop"]);
    // Another choice before the answer: the reading stops, and its answer is dropped.
    assert_eq!(bench.send(&ask(&["web"])), Some(ScansTask::Cancel));
    lists_of(&bench.tick(), &["web"]);
    bench.host.apply(answer(id, Vec::new()), NOW);
    bench.tick();
    assert!(bench.page().reading);
}

#[test]
fn reading_again_keeps_the_reports_that_did_not_change() {
    let mut bench = Bench::new(served(true), 4);
    bench.listed(4);
    assert_eq!(bench.read_all().1.len(), 4);
    bench.send(&Command::RefreshScans);
    let id = lists_of(&bench.tick(), &[]);
    let mut again = lists(4);
    again.images[1].written_at = Some(NOW + 1);
    let later = NOW + 60_000;
    bench.host.apply(
        ScansInput::Lists {
            id,
            lists: again,
            gaps: Vec::new(),
        },
        later,
    );
    let (_, read) = bench.read_all();
    assert_eq!(read, [report(ScanRead::Images, "web", "db-1")]);
    assert_eq!(bench.page().read_at, Some(later));
}

#[test]
fn closing_the_page_stops_and_opening_it_again_soon_asks_nothing() {
    let mut bench = Bench::new(served(true), 4);
    bench.listed(4);
    let tasks = bench.tick();
    assert_eq!(tasks.len(), 1);
    assert_eq!(bench.send(&Command::LeaveScans), Some(ScansTask::Cancel));
    assert!(!bench.host.is_open());
    assert_eq!(bench.told().0, None);

    bench.send(&ask(&[]));
    assert_eq!(bench.read_all().1.len(), 4, "the whole ones never answered");
    bench.send(&Command::LeaveScans);
    bench.host.handle(&ask(&[]), false, NOW + FRESH_MS);
    lists_of(&bench.tick_at(NOW + FRESH_MS), &[]);
}

#[test]
fn a_session_that_ends_reads_again_what_did_not_answer() {
    let mut bench = Bench::new(served(true), 4);
    bench.listed(4);
    let first = bench.tick();
    bench.host.session_ended();
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    bench.connected = true;
    let again = bench.tick();
    let ids = [&first, &again].map(|tasks| match tasks.as_slice() {
        [ScansTask::Wholes { reports, .. }] => reports.clone(),
        other => panic!("{other:?}"),
    });
    assert_eq!(ids[0], ids[1]);
}

#[test]
fn the_board_is_made_again_when_the_pods_come() {
    let mut bench = Bench::new(served(true), 0);
    bench.holds_pods = false;
    bench.pods_are(Freshness::Forbidden { at: NOW });
    bench.listed(2);
    bench.read_all();
    let page = bench.page();
    assert!(page.blind);
    assert_eq!((page.images_total, page.idle), (2, 0));
    bench.holds_pods = true;
    bench.pods_are(Freshness::Live);
    bench.host.changed = true;
    bench.tick();
    let page = bench.page();
    assert!(!page.blind);
    assert_eq!(page.images_total, 0, "no Pod runs them");
}

#[test]
fn a_command_of_another_context_only_stops() {
    let mut bench = Bench::new(served(true), 2);
    let key = ObjectKey::namespaced(Kind::Pod, "shop", "db-0-0");
    let tab = Command::AskWorkloadScans {
        key: Some(key.clone()),
    };
    for command in [&ask(&[]), &tab] {
        assert_eq!(bench.host.handle(command, true, NOW), None);
        assert!(!bench.host.is_open());
    }
    bench.send(&ask(&[]));
    bench.send(&tab);
    bench.tick();
    let stops = [
        (Command::LeaveScans, ScansTask::Cancel),
        (
            Command::AskWorkloadScans { key: None },
            ScansTask::CancelWorkload,
        ),
    ];
    for (command, task) in stops {
        assert_eq!(bench.host.handle(&command, true, NOW), Some(task));
    }
    assert!(!bench.host.is_open());
}

#[test]
fn the_tab_reads_its_workload_alone_and_again_when_asked() {
    let mut bench = Bench::new(served(true), 2);
    let key = ObjectKey::namespaced(Kind::Pod, "shop", "db-0-0");
    let tab = Command::AskWorkloadScans {
        key: Some(key.clone()),
    };
    let number = |tasks: &[ScansTask]| match tasks {
        [ScansTask::Workload { id, subject, .. }] => {
            assert_eq!(*subject.key(), key);
            *id
        }
        other => panic!("{other:?}"),
    };
    bench.send(&tab);
    let id = number(&bench.tick());
    let (page, told) = bench.told();
    assert_eq!(page, None, "the page is closed");
    assert!(told.is_some_and(|scans| scans.reading && scans.read_at.is_none()));

    let mut read = WorkloadScans::new(key.clone());
    read.read_at = Some(NOW);
    let answer = |id: u64| ScansInput::Workload {
        id,
        scans: Box::new(read.clone()),
    };
    bench.host.apply(answer(id + 7), NOW);
    bench.host.apply(answer(id), NOW);
    assert_eq!(bench.tick(), []);
    let told = bench.told().1.expect("told");
    assert!(!told.reading && told.tools.images && !told.tools.policies);
    assert_eq!(told.read_at, Some(NOW));

    // Asked again soon: the same answer.
    bench.send(&tab);
    assert_eq!(bench.tick(), []);
    assert!(bench.told().1.is_some());
    bench.send(&Command::RefreshWorkloadScans);
    number(&bench.tick());
    assert_eq!(
        bench.send(&Command::AskWorkloadScans { key: None }),
        Some(ScansTask::CancelWorkload)
    );
}

#[test]
fn offline_the_page_and_the_tab_keep_what_was_read_with_its_time() {
    let mut bench = Bench::new(served(true), 2);
    bench.listed(2);
    bench.read_all();
    let images = bench.page().images;
    bench.connected = false;
    // Read again, then opened again when it is old.
    for command in [Command::RefreshScans, ask(&[])] {
        if command != Command::RefreshScans {
            bench.send(&Command::LeaveScans);
        }
        let later = NOW + 24 * 3_600_000;
        assert_eq!(bench.host.handle(&command, false, later), None);
        assert!(bench.host.holds());
        assert_eq!(bench.tick_at(later), []);
        let page = bench.page();
        assert_eq!((page.reading, page.read_at), (false, Some(NOW)));
        assert_eq!(page.images.len(), images.len());
        assert!(!page.images.is_empty());
    }
    bench.connected = true;
    lists_of(&bench.tick(), &[]);
    assert!(bench.page().reading);
    bench.send(&Command::LeaveScans);

    let key = ObjectKey::namespaced(Kind::Pod, "shop", "db-0-0");
    let mut read = WorkloadScans::new(key.clone());
    read.read_at = Some(NOW);
    bench.send(&Command::AskWorkloadScans { key: Some(key) });
    assert!(!bench.host.holds());
    let tasks = bench.tick();
    let [ScansTask::Workload { id, .. }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    let scans = Box::new(read);
    bench
        .host
        .apply(ScansInput::Workload { id: *id, scans }, NOW);
    bench.send(&Command::RefreshWorkloadScans);
    assert!(bench.host.holds());
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    let tab = bench.told().1.expect("told");
    assert_eq!((tab.reading, tab.read_at), (false, Some(NOW)));
}

#[test]
fn a_tab_of_a_cluster_without_the_tools_asks_nothing() {
    let mut bench = Bench::new(served(false), 2);
    bench.send(&Command::AskWorkloadScans {
        key: Some(ObjectKey::namespaced(Kind::Pod, "shop", "db-0-0")),
    });
    assert_eq!(bench.tick(), []);
    let told = bench.told().1.expect("told");
    assert!(!told.reading && !told.tools.any());
}

fn gap_of(why: GapWhy) -> ScanGap {
    ScanGap {
        read: ScanRead::Images,
        why,
        namespace: None,
        command: None,
        user: None,
    }
}

#[test]
fn lists_that_the_network_cuts_leave_the_page_as_it_was() {
    let mut bench = Bench::new(served(true), 2);
    bench.listed(2);
    bench.read_all();
    bench.told();
    bench.send(&Command::RefreshScans);
    let lost = |id| ScansInput::Lists {
        id,
        lists: Box::default(),
        gaps: vec![gap_of(GapWhy::Failed)],
    };
    let later = NOW + 60_000;
    let id = lists_of(&bench.tick(), &[]);
    assert!(bench.host.cut(lost(id), later));
    assert!(bench.host.holds());
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    let kept = bench.page();
    assert_eq!((kept.read_at, kept.reading), (Some(NOW), false));
    assert_eq!((kept.images.len(), kept.gaps.len()), (2, 0));
    assert!(!kept.nothing_read);
    bench.connected = true;
    lists_of(&bench.tick(), &[]);

    // A first reading says why, and is read again; so does the page opened again soon.
    let mut bench = Bench::new(served(true), 2);
    bench.send(&ask(&[]));
    let id = lists_of(&bench.tick(), &[]);
    assert!(bench.host.cut(lost(id), NOW));
    assert!(bench.host.holds());
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    let said = bench.page();
    assert_eq!((said.gaps.len(), said.reading), (1, false));
    assert!(said.nothing_read, "the page was only tried");
    bench.connected = true;
    let id = lists_of(&bench.tick(), &[]);
    assert!(bench.host.cut(lost(id), NOW));
    bench.send(&Command::LeaveScans);
    bench.send(&ask(&[]));
    lists_of(&bench.tick(), &[]);
}

#[test]
fn lists_that_the_network_cut_are_no_answer_for_the_namespaces_picked_back() {
    let mut bench = Bench::new(served(true), 2);
    bench.send(&ask(&["shop"]));
    let id = lists_of(&bench.tick(), &["shop"]);
    let lost = ScansInput::Lists {
        id,
        lists: Box::default(),
        gaps: vec![gap_of(GapWhy::Failed)],
    };
    assert!(bench.host.cut(lost, NOW));
    bench.send(&ask(&["web"]));
    lists_of(&bench.tick(), &["web"]);
    bench.send(&ask(&["shop"]));
    lists_of(&bench.tick(), &["shop"]);
}

#[test]
fn whole_reports_that_the_network_cuts_are_read_again() {
    let mut bench = Bench::new(served(true), 2);
    bench.listed(2);
    let tasks = bench.tick();
    let [ScansTask::Wholes { id, reports }] = tasks.as_slice() else {
        panic!("{tasks:?}");
    };
    let read = |at: &ReportRef, whole: Whole| (at.clone(), whole);
    let answer = ScansInput::Wholes {
        id: *id,
        reports: vec![
            read(&reports[0], Ok(Default::default())),
            read(&reports[1], Err(GapWhy::Unreachable)),
        ],
    };
    assert!(bench.host.cut(answer, NOW));
    assert!(bench.host.holds(), "or they would be read again and again");
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    assert!(!bench.page().reading_whole);
    bench.connected = true;
    let (count, again) = bench.read_all();
    assert_eq!((count, again.as_slice()), (1, &reports[1..]));
}

#[test]
fn a_tab_that_the_network_cuts_keeps_what_was_read() {
    let mut bench = Bench::new(served(true), 1);
    let key = ObjectKey::namespaced(Kind::Pod, "shop", "db-0-0");
    let ask = Command::AskWorkloadScans {
        key: Some(key.clone()),
    };
    bench.send(&ask);
    let reads = |tasks: Vec<ScansTask>| match tasks.as_slice() {
        [ScansTask::Workload { id, .. }] => *id,
        other => panic!("{other:?}"),
    };
    let scans = |at: Option<UnixMillis>, gaps: Vec<ScanGap>| {
        Box::new(WorkloadScans {
            read_at: at,
            gaps,
            ..WorkloadScans::new(key.clone())
        })
    };
    let lost = || scans(Some(NOW + 1), vec![gap_of(GapWhy::Failed)]);
    let id = reads(bench.tick());
    let first = lost();
    assert!(
        bench
            .host
            .cut(ScansInput::Workload { id, scans: first }, NOW)
    );
    assert!(bench.host.holds());
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    let said = bench.told().1.expect("the tab is told");
    assert_eq!((said.gaps.len(), said.reading), (1, false));
    bench.connected = true;
    let id = reads(bench.tick());
    let whole = scans(Some(NOW), Vec::new());
    bench
        .host
        .apply(ScansInput::Workload { id, scans: whole }, NOW);
    bench.send(&Command::RefreshWorkloadScans);
    let id = reads(bench.tick());
    let again = lost();
    assert!(
        bench
            .host
            .cut(ScansInput::Workload { id, scans: again }, NOW)
    );
    bench.connected = false;
    assert_eq!(bench.tick(), []);
    let kept = bench.told().1.expect("the tab is told");
    assert_eq!((kept.read_at, kept.gaps.len()), (Some(NOW), 0));
    assert!(!kept.reading);
}
