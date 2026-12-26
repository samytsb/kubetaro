//! When the volumes are read, without a thread and without a cluster.

use std::cell::RefCell;
use std::collections::HashMap;

use kd_api::resources::{CellValue, GenericRow, KindList, KindMode, ResourceId};
use kd_api::rows::Severity;
use kd_api::volume_usage::{Unmeasured, VolumeUse};
use kd_api::{CommandMessage, Kind};
use kd_core::engine::{EngineChannels, EngineConfig};
use kd_core::kinds::builtin_kinds;
use kd_core::resources::KindFeed;
use kd_core::usage_history::MeasuredVolume;

use super::*;
use crate::kinds::{KindInput, TableRef};

const NOW: UnixMillis = 1_800_000_000_000;

fn claim(namespace: &str, name: &str) -> ObjectKey {
    let kind = Kind::Resource(ResourceId::of("", "persistentvolumeclaims"));
    ObjectKey::namespaced(kind, namespace, name)
}

fn show_from(service: &str, namespaces: &[&str], claim: Option<ObjectKey>) -> Command {
    Command::ShowVolumes {
        prometheus: PrometheusTarget::parse(service).expect("a Service"),
        namespaces: namespaces.iter().map(ToString::to_string).collect(),
        claim,
    }
}

fn show(namespaces: &[&str], claim: Option<ObjectKey>) -> Command {
    show_from("monitoring/prometheus-operated:9090", namespaces, claim)
}

/// The volume `shop/data` half full at `at`, read with every other one.
fn volumes(at: UnixMillis) -> Volumes {
    let half = MeasuredVolume {
        used: 5,
        size: Some(10),
        capacity: 10,
        inodes: None,
        forecast: None,
    };
    Volumes {
        at,
        namespaces: Vec::new(),
        measured: HashMap::from([(("shop".to_string(), "data".to_string()), half)]),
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

struct Bench {
    host: VolumeUsageHost,
    kinds: KindHost,
    engine: Engine,
    /// What the rows were filled with last.
    filled: Option<VolumesSeen>,
}

impl Bench {
    fn new() -> Self {
        let list = KindList {
            kinds: builtin_kinds(),
            discovered_at: Some(NOW),
            failure: None,
            namespaces: None,
        };
        let channels = EngineChannels::new(8);
        Bench {
            host: VolumeUsageHost::new(),
            kinds: KindHost::new(&channels, list, true),
            engine: Engine::with_channels(EngineConfig::default(), &channels, 1, NOW)
                .expect("an engine"),
            filled: None,
        }
    }

    fn send(&mut self, command: &Command, now: UnixMillis) -> Option<VolumeUsageTask> {
        self.host.handle(command, false, now)
    }

    /// The number and the namespaces of the read that starts at `now`, if one does.
    fn read_at(&mut self, now: UnixMillis) -> Option<(u64, Vec<String>)> {
        let (task, seen) = self.host.tick(now, true, &self.engine, &self.kinds);
        if seen.is_some() {
            self.filled = seen;
        }
        match task {
            Some(VolumeUsageTask::Read { id, namespaces, .. }) => Some((id, namespaces)),
            None => None,
            other => panic!("{other:?}"),
        }
    }

    fn answer(&mut self, id: u64, result: Result<Volumes, Code>, now: UnixMillis) {
        let result = result.map_err(|code| (code, Params::new()));
        self.host.apply(VolumeUsageInput { id, result }, now);
    }

    /// Reads once at `now` and answers.
    fn read(&mut self, result: Result<Volumes, Code>, now: UnixMillis) {
        let (id, _) = self.read_at(now).expect("a read");
        self.answer(id, result, now);
        assert_eq!(self.read_at(now), None);
    }

    /// The last state sent and the volume of the claim, `None` when nothing was sent.
    fn told(&mut self) -> Option<(VolumesState, Option<VolumeUse>)> {
        let sink = Sink(RefCell::new(Vec::new()));
        self.host.flush(Generation::default(), &sink);
        match sink.0.take().pop()? {
            Event::VolumesUpdated { state, claim } => {
                Some((state, claim.and_then(|claim| claim.volume)))
            }
            other => panic!("{other:?}"),
        }
    }

    fn has_numbers(&self) -> bool {
        self.filled
            .as_ref()
            .is_some_and(|seen| seen.volumes.is_some())
    }
}

fn failed(code: Code) -> VolumesState {
    VolumesState::Failed {
        code,
        params: Params::new(),
    }
}

fn read_state(at: UnixMillis) -> VolumesState {
    VolumesState::Read {
        at,
        none_measured: false,
    }
}

#[test]
fn the_list_is_read_once_it_stays_then_at_a_slow_pace() {
    let mut bench = Bench::new();
    assert_eq!(bench.read_at(NOW), None, "nothing before the claims show");
    assert_eq!(bench.told(), None);
    bench.send(&show(&[], None), NOW);
    assert_eq!(bench.told(), Some((VolumesState::Reading, None)));
    assert_eq!(bench.read_at(NOW + SETTLE_MS - 1), None);
    let at = NOW + SETTLE_MS;
    let (id, _) = bench.read_at(at).expect("the read");
    assert_eq!(bench.read_at(at + RETRY_MS), None, "one read at a time");
    bench.answer(id, Ok(volumes(at)), at);
    assert_eq!(bench.told(), Some((read_state(at), None)));
    assert_eq!(bench.told(), None, "said once");
    assert_eq!(bench.read_at(at + REFRESH_MS - 1), None);
    assert!(bench.has_numbers());
    assert!(bench.read_at(at + REFRESH_MS).is_some());
    // Hidden: the read stops, and nothing is asked any more.
    let hide = &Command::HideVolumes;
    assert_eq!(
        bench.host.handle(hide, true, at),
        Some(VolumeUsageTask::Cancel)
    );
    assert_eq!(bench.read_at(at + 3 * REFRESH_MS), None);
}

#[test]
fn a_claim_opened_from_the_list_sends_nothing() {
    let mut bench = Bench::new();
    bench.send(&show(&[], None), NOW);
    let at = NOW + SETTLE_MS;
    bench.read(Ok(volumes(at)), at);
    bench.told();
    let data = Some(claim("shop", "data"));
    bench.send(&show(&["shop"], data), at + 1_000);
    assert_eq!(bench.read_at(at + 1_000), None);
    let (state, volume) = bench.told().expect("the claim");
    assert_eq!(state, read_state(at));
    let share = volume.and_then(|volume| volume.meter()?.permille());
    assert_eq!(share, Some(500));
    // Another one, that nobody measured. This engine holds no Pod: it cannot say why.
    bench.send(&show(&["shop"], Some(claim("shop", "other"))), at + 2_000);
    assert_eq!(bench.read_at(at + 2_000), None);
    let (_, volume) = bench.told().expect("the other claim");
    let why = Unmeasured::Unknown;
    assert_eq!(volume, Some(VolumeUse::Unmeasured { why }));
    // Its refresh asks for its namespace only, and the whole list is then read again.
    let (id, namespaces) = bench.read_at(at + REFRESH_MS).expect("a refresh");
    assert_eq!(namespaces, ["shop"]);
    let only = Volumes {
        namespaces,
        ..volumes(at + REFRESH_MS)
    };
    bench.answer(id, Ok(only), at + REFRESH_MS);
    let later = at + REFRESH_MS + 1_000;
    bench.send(&show(&[], None), later);
    assert_eq!(bench.told(), Some((VolumesState::Reading, None)));
    assert!(bench.read_at(later + SETTLE_MS).is_some());
}

#[test]
fn only_an_answer_for_every_namespace_says_that_nothing_is_measured() {
    let empty = |at: UnixMillis, namespaces: &[&str]| Volumes {
        at,
        namespaces: namespaces.iter().map(ToString::to_string).collect(),
        measured: HashMap::new(),
    };
    let at = NOW + SETTLE_MS;
    let data = Some(claim("shop", "data"));
    let mut bench = Bench::new();
    bench.send(&show(&["shop"], data.clone()), NOW);
    bench.read(Ok(empty(at, &["shop"])), at);
    let why = Unmeasured::Unknown;
    assert_eq!(
        bench.told(),
        Some((read_state(at), Some(VolumeUse::Unmeasured { why })))
    );

    let mut bench = Bench::new();
    bench.send(&show(&[], data), NOW);
    bench.read(Ok(empty(at, &[])), at);
    let nothing = VolumesState::Read {
        at,
        none_measured: true,
    };
    assert_eq!(bench.told(), Some((nothing, None)));
}

#[test]
fn old_numbers_go_when_nothing_newer_comes() {
    let mut bench = Bench::new();
    bench.send(&show(&["shop"], Some(claim("shop", "data"))), NOW);
    let at = NOW + SETTLE_MS;
    bench.read(Ok(volumes(at)), at);
    bench.told();
    let mut now = at + REFRESH_MS;
    bench.read(Err(Code::UsageHistoryTimeout), now);
    let (state, volume) = bench.told().expect("a failure");
    assert_eq!(state, failed(Code::UsageHistoryTimeout));
    assert!(volume.is_some() && bench.has_numbers(), "still recent");
    while now + RETRY_MS < at + KEEP_MS {
        now += RETRY_MS;
        bench.read(Err(Code::UsageHistoryTimeout), now);
    }
    bench.told();
    bench.read_at(at + KEEP_MS);
    assert!(!bench.has_numbers());
    assert_eq!(
        bench.told(),
        Some((failed(Code::UsageHistoryTimeout), None))
    );

    // They go too while nothing shows, or the next list would open on them.
    let mut bench = Bench::new();
    bench.send(&show(&[], None), NOW);
    bench.read(Ok(volumes(at)), at);
    bench.send(&Command::HideVolumes, at);
    bench.read_at(at + KEEP_MS);
    assert!(!bench.has_numbers());
}

#[test]
fn a_service_that_refuses_is_left_alone_until_the_setting_opens() {
    let mut bench = Bench::new();
    bench.send(&show(&[], None), NOW);
    let at = NOW + SETTLE_MS;
    bench.read(Err(Code::UsageHistoryForbidden), at);
    let refused = Some((failed(Code::UsageHistoryForbidden), None));
    assert_eq!(bench.told(), refused);
    bench.send(&Command::HideVolumes, at);
    bench.send(&show(&[], None), at + 1_000);
    assert_eq!(bench.told(), refused);
    assert_eq!(bench.read_at(at + REFUSED_MS - 1), None);
    bench.host.setting_opened(at + 2_000);
    assert!(bench.read_at(at + 2_000).is_some());

    // Too many claims at once: fewer namespaces are worth a try.
    let mut bench = Bench::new();
    bench.send(&show(&[], None), NOW);
    bench.read(Err(Code::UsageHistoryTooLarge), at);
    bench.send(&show(&["shop"], None), at + 1_000);
    assert!(bench.read_at(at + 1_000 + SETTLE_MS).is_some());
}

#[test]
fn another_prometheus_starts_from_nothing() {
    let mut bench = Bench::new();
    bench.send(&show(&[], None), NOW);
    let at = NOW + SETTLE_MS;
    bench.read(Ok(volumes(at)), at);
    let (old, _) = bench.read_at(at + REFRESH_MS).expect("a refresh");
    let other = show_from("monitoring/thanos-query:9090", &[], None);
    let now = at + REFRESH_MS;
    assert_eq!(bench.send(&other, now), Some(VolumeUsageTask::Cancel));
    bench.answer(old, Ok(volumes(now)), now);
    assert_eq!(bench.read_at(now), None);
    assert!(
        !bench.has_numbers(),
        "the answer of the other one is dropped"
    );
    assert_eq!(bench.told(), Some((VolumesState::Reading, None)));
}

#[test]
fn a_session_that_ends_is_read_again_and_another_context_never() {
    let mut bench = Bench::new();
    let command = show(&[], None);
    assert_eq!(bench.host.handle(&command, true, NOW), None);
    assert_eq!(bench.read_at(NOW + SETTLE_MS), None);
    bench.send(&command, NOW);
    let (old, _) = bench.read_at(NOW + SETTLE_MS).expect("a read");
    bench.host.session_ended();
    let (offline, _) = bench
        .host
        .tick(NOW + 1_000, false, &bench.engine, &bench.kinds);
    assert_eq!(offline, None);
    let (new, _) = bench.read_at(NOW + 2_000).expect("connected again");
    bench.answer(old, Err(Code::UsageHistoryForbidden), NOW + 2_000);
    bench.answer(new, Ok(volumes(NOW + 2_000)), NOW + 2_000);
    assert_eq!(bench.told(), Some((read_state(NOW + 2_000), None)));
}

/// The assistant is given the rows the tables hold: the numbers go to the list on screen only.
#[test]
fn the_rows_the_assistant_reads_hold_no_volume() {
    let channels = EngineChannels::new(8);
    let list = KindList {
        kinds: builtin_kinds(),
        discovered_at: Some(NOW),
        failure: None,
        namespaces: None,
    };
    let mut kinds = KindHost::new(&channels, list, true);
    let engine =
        Engine::with_channels(EngineConfig::default(), &channels, 1, NOW).expect("an engine");
    let key = claim("shop", "data");
    let Kind::Resource(kind) = key.kind else {
        panic!("a claim");
    };
    let open = CommandMessage {
        generation: Generation::default(),
        body: Command::OpenKind { kind },
    };
    kinds.handle(&open, NOW);
    let row = GenericRow {
        key: key.clone(),
        uid: None,
        resource_version: None,
        primary_cells: 1,
        cells: vec![CellValue::Text("data".to_string())],
        created_at: None,
        deleting_at: None,
        severity: Severity::Healthy,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    };
    let mode = KindMode::Watching;
    for feed in [
        KindFeed::ListStarted,
        KindFeed::Rows(vec![row]),
        KindFeed::ListDone { mode },
    ] {
        let table = TableRef {
            kind,
            namespace: None,
        };
        kinds.apply(KindInput::Feed { table, feed });
    }
    kinds.set_volumes(VolumesSeen {
        volumes: Some(Arc::new(volumes(NOW))),
        ..VolumesSeen::default()
    });
    kinds.tick(NOW, &engine, &channels);
    let view = channels.kind_view().load();
    let shown = view.table.rows.first().expect("the claim on screen");
    let share = shown.volume.and_then(|volume| volume.meter()?.permille());
    assert_eq!(share, Some(500));
    let held: Vec<&GenericRow> = kinds.held_rows().map(|(_, row)| row).collect();
    let claims: Vec<_> = held.iter().filter(|row| row.key == key).collect();
    assert_eq!(claims.len(), 1);
    assert!(held.iter().all(|row| row.volume.is_none()));
}
