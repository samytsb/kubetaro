//! The builder of the command palette index ([`crate::palette`]), run by the live engine
//! loop. Private: it reads kd-core types.
//!
//! It reads memory only (the engine's state and tables, the rows the generic browser
//! already holds): no request, no watch, no LIST, and no Secret data (a Secret is a key
//! and nothing else).

use std::collections::BTreeSet;

use kd_api::resources::{CellValue, ColumnDef, GenericRow, argo, cert_manager};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_core::engine::Engine;
use kd_core::model::{ConditionStatus, SecretStore, State};

use crate::kinds::KindHost;
use crate::palette::{MAX_AGE_MS, PaletteCell, PaletteEntry, PaletteIndex, REFRESH_MS};

/// What the index was built from: when it changes, the index is built again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourceMark {
    context_gen: u64,
    view_gen: u64,
    kinds: u64,
    stores: usize,
    secrets: usize,
}

/// Keeps the index of a host up to date while the UI wants it.
#[derive(Debug)]
pub(crate) struct PalettePublisher {
    cell: PaletteCell,
    last: Option<(SourceMark, UnixMillis)>,
    /// The UI wanted the index at the previous tick.
    was_wanted: bool,
    revision: u64,
}

impl PalettePublisher {
    /// A publisher into `cell` (the cell the UI holds).
    pub(crate) fn new(cell: PaletteCell) -> PalettePublisher {
        PalettePublisher {
            cell,
            last: None,
            was_wanted: false,
            revision: 0,
        }
    }

    /// One tick at `now`: builds and publishes the index when the UI wants it and what
    /// the host holds changed (at once when the UI just asked, else at most every
    /// [`REFRESH_MS`], and at least every [`MAX_AGE_MS`]). Returns whether it published
    /// (the UI has news).
    pub(crate) fn tick(&mut self, now: UnixMillis, engine: &Engine, kinds: &KindHost) -> bool {
        let wanted = self.cell.wanted();
        let just_asked = wanted && !self.was_wanted;
        self.was_wanted = wanted;
        if !wanted {
            return false;
        }
        let state = engine.state();
        let mark = SourceMark {
            context_gen: engine.context_gen(),
            view_gen: engine.view_gen(),
            kinds: kinds.revision(),
            stores: state.secret_stores.len(),
            secrets: state.secrets.len(),
        };
        let due = match self.last {
            None => true,
            Some((last, at)) => {
                let age = now - at;
                (last != mark && (just_asked || age >= REFRESH_MS)) || age >= MAX_AGE_MS
            }
        };
        if !due {
            return false;
        }
        let entries = build_entries(engine, kinds);
        self.revision += 1;
        self.cell.publish(PaletteIndex {
            revision: self.revision,
            entries,
        });
        self.last = Some((mark, now));
        true
    }
}

/// The entries of the index: the engine's objects (Pods, ExternalSecrets, stores, the
/// Secrets it watches), then the rows of the generic tables the host holds, then the
/// Deployments and the Applications that the periodic readings named, one entry per key.
/// Events are left out (they are not objects one opens from the palette).
pub(crate) fn build_entries(engine: &Engine, kinds: &KindHost) -> Vec<PaletteEntry> {
    let state = engine.state();
    let mut entries = Vec::with_capacity(
        state.pods.len()
            + state.external_secrets.len()
            + state.secret_stores.len()
            + state.secrets.len(),
    );
    for row in engine.pod_table_rows() {
        entries.push(PaletteEntry::new(
            row.key.clone(),
            row.status.clone(),
            row.severity,
        ));
    }
    for row in engine.external_secret_table_rows() {
        let reason = state
            .external_secrets
            .get(&row.key)
            .and_then(|object| object.ready_condition())
            .and_then(|ready| ready.reason.as_ref())
            .map(|reason| reason.to_string())
            .unwrap_or_default();
        entries.push(PaletteEntry::new(row.key.clone(), reason, row.severity));
    }
    for (key, store) in &state.secret_stores {
        let (state_text, severity) = store_state(store);
        entries.push(PaletteEntry::new(key.clone(), state_text, severity));
    }
    entries.extend(secret_entries(state));
    let mut seen: BTreeSet<ObjectKey> = entries.iter().map(|entry| entry.key.clone()).collect();
    for (columns, row) in kinds.held_rows() {
        if row.deleted || row.key.kind == Kind::Event || !seen.insert(row.key.clone()) {
            continue;
        }
        let state_text = if row.key.kind == Kind::Secret {
            // A Secret of the generic Secrets table: its name only, like the engine's.
            String::new()
        } else {
            generic_state(columns, row)
        };
        entries.push(PaletteEntry::new(row.key.clone(), state_text, row.severity));
    }
    for key in engine.read_objects() {
        // Deleted since the reading, when the table that is watched does not have it.
        if !kinds.watches(key) && seen.insert(key.clone()) {
            let entry = PaletteEntry::new(key.clone(), String::new(), Severity::Unknown);
            entries.push(entry);
        }
    }
    entries
}

/// The Secrets the engine watches: kind, namespace and name only. Their metadata (key
/// names, labels) is never read here, and their data is never held by the engine.
fn secret_entries(state: &State) -> impl Iterator<Item = PaletteEntry> + '_ {
    state
        .secrets
        .keys()
        .map(|key| PaletteEntry::new(key.clone(), String::new(), Severity::Unknown))
}

/// The state of a SecretStore: the reason of its `Ready` condition (`Valid`,
/// `InvalidProviderConfig`), failing when it is `False`.
fn store_state(store: &SecretStore) -> (String, Severity) {
    let ready = store
        .conditions
        .iter()
        .find(|condition| condition.condition_type.as_ref() == "Ready");
    let Some(ready) = ready else {
        return (String::new(), Severity::Unknown);
    };
    let reason = ready
        .reason
        .as_ref()
        .map(|reason| reason.to_string())
        .unwrap_or_default();
    let severity = match ready.status {
        ConditionStatus::True => Severity::Healthy,
        ConditionStatus::False => Severity::Failing,
        _ => Severity::Unknown,
    };
    (reason, severity)
}

/// The state of a row of a generic table, as its table prints it: the health of an
/// Argo CD Application (its sync when it is healthy but not synced), else the first of
/// the Ready, Status and Phase columns (`2/3` for a Deployment, `Ready=False` for a
/// Certificate, `NotReady` for a Node).
fn generic_state(columns: &[ColumnDef], row: &GenericRow) -> String {
    let text = |name: &str| match row.cell_named(columns, name) {
        Some(CellValue::Text(text)) => Some(text.clone()),
        Some(CellValue::Bool(value)) => Some(value.to_string()),
        Some(CellValue::Integer(value)) => Some(value.to_string()),
        _ => None,
    };
    if let Some(health) = text(argo::columns::HEALTH) {
        let sync = text(argo::columns::SYNC);
        return match sync {
            Some(sync) if health == "Healthy" && sync != "Synced" => sync,
            _ => health,
        };
    }
    for name in [cert_manager::columns::READY, "Status", "Phase"] {
        if let Some(value) = text(name).filter(|value| !value.is_empty()) {
            // A condition column (`True`, `False`, `Unknown`) reads as the condition.
            if matches!(value.as_str(), "True" | "False" | "Unknown") {
                return format!("{name}={value}");
            }
            return value;
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::resources::{ColumnType, KindList, KindMode, KindStatus};
    use kd_api::{Code, Command, CommandMessage, Generation};
    use kd_core::changes::{ApplicationReading, DeploymentReading};
    use kd_core::engine::{EngineChannels, EngineConfig};
    use kd_core::kinds::builtin_kinds;
    use kd_core::overview::{Probe, ProbeOutcome, ProbeResult, ProbeValue};
    use kd_core::resources::KindFeed;

    use crate::kinds::{KindAction, KindInput};
    use crate::palette::PaletteCell;

    const NOW: UnixMillis = 1_800_000_000_000;

    /// The cadence of the index: built only while the UI wants it, at once when it
    /// asks, again on news at most every [`REFRESH_MS`] (and at least every
    /// [`MAX_AGE_MS`]), never once the UI stops wanting it; building it asks nothing of
    /// a source.
    #[test]
    fn the_index_is_built_again_only_on_news_and_never_unwanted() {
        let channels = EngineChannels::new(64);
        let engine =
            Engine::with_channels(EngineConfig::default(), &channels, 1, NOW).expect("engine");
        let list = KindList {
            kinds: builtin_kinds(),
            discovered_at: Some(NOW),
            failure: None,
            namespaces: None,
        };
        let mut kinds = KindHost::new(&channels, list, true);
        // The Namespaces the host keeps from its start (the namespace token).
        let held = kinds.take_actions();
        assert!(
            matches!(held.as_slice(), [KindAction::Start { kind, .. }] if kind.plural == "namespaces"),
            "{held:?}"
        );
        let cell = PaletteCell::new();
        let mut publisher = PalettePublisher::new(cell.clone());

        // Not wanted: no build.
        assert!(!publisher.tick(NOW, &engine, &kinds));
        assert_eq!(cell.builds(), 0, "never built before the UI asks");
        // Wanted: a build at once.
        cell.set_wanted(true);
        assert!(publisher.tick(NOW + 1, &engine, &kinds), "a build is news");
        assert_eq!(cell.builds(), 1);
        assert_eq!(cell.load().revision, 1);
        let built = NOW + 1;
        // News (a table of the generic browser changed): built again, but not before
        // `REFRESH_MS` after the last build.
        let open = CommandMessage {
            generation: Generation::default(),
            body: Command::OpenKind {
                kind: kd_api::resources::ResourceId::of("apps", "deployments"),
            },
        };
        assert!(kinds.intercept(&open, built + 1));
        let table = match kinds.take_actions().as_slice() {
            [KindAction::Start { table, .. }] => table.clone(),
            other => panic!("{other:?}"),
        };
        kinds.apply(KindInput::Feed {
            table,
            feed: KindFeed::ListStarted,
        });
        assert!(!publisher.tick(built + REFRESH_MS - 1, &engine, &kinds));
        assert_eq!(cell.builds(), 1);
        assert!(publisher.tick(built + REFRESH_MS, &engine, &kinds));
        assert_eq!(cell.builds(), 2);
        let rebuilt = built + REFRESH_MS;
        // Nothing changed: no build at the next ticks, until the index is `MAX_AGE_MS`
        // old.
        for later in [rebuilt + 16, rebuilt + REFRESH_MS, rebuilt + MAX_AGE_MS - 1] {
            assert!(!publisher.tick(later, &engine, &kinds));
        }
        assert_eq!(cell.builds(), 2);
        assert!(publisher.tick(rebuilt + MAX_AGE_MS, &engine, &kinds));
        assert_eq!(cell.builds(), 3);
        let aged = rebuilt + MAX_AGE_MS;
        // Unwanted again: no build, even past `MAX_AGE_MS`.
        cell.set_wanted(false);
        for later in [aged + 1, aged + MAX_AGE_MS, aged + 10 * MAX_AGE_MS] {
            assert!(!publisher.tick(later, &engine, &kinds));
        }
        assert_eq!(cell.builds(), 3);
        // Building it queued nothing for a source: no list, no watch.
        assert!(kinds.take_actions().is_empty());
    }

    /// The Deployments and the Applications of the periodic readings are found before anybody
    /// opens their page; an open table says more of them.
    #[test]
    fn what_the_readings_name_is_found_without_its_table() {
        let channels = EngineChannels::new(64);
        let mut engine =
            Engine::with_channels(EngineConfig::default(), &channels, 1, NOW).expect("engine");
        let list = KindList {
            kinds: builtin_kinds(),
            discovered_at: Some(NOW),
            failure: None,
            namespaces: None,
        };
        let mut kinds = KindHost::new(&channels, list, true);
        kinds.take_actions();
        let deployments = kd_api::resources::ResourceId::of("apps", "deployments");
        let applications = kd_api::resources::ResourceId::of("argoproj.io", "applications");
        let key = |kind, name: &str| ObjectKey::namespaced(Kind::Resource(kind), "shop", name);
        let read = |engine: &mut Engine, names: &[&str], truncated| {
            let rows = names.iter().map(|name| DeploymentReading {
                key: key(deployments, name),
                revision: None,
            });
            engine.apply_overview_reading(&ProbeOutcome {
                probe: Probe::Deployments,
                at: NOW,
                result: ProbeResult::Ready {
                    value: ProbeValue::Deployments {
                        counts: Default::default(),
                        rows: rows.collect(),
                    },
                    truncated,
                },
            });
        };
        let found = |engine: &Engine, kinds: &KindHost| -> Vec<(String, String)> {
            let entries = build_entries(engine, kinds).into_iter();
            entries.map(|entry| (entry.key.name, entry.state)).collect()
        };
        let own = |name: &str, state: &str| (name.to_string(), state.to_string());

        read(&mut engine, &["web", "old"], false);
        engine.apply_overview_reading(&ProbeOutcome {
            probe: Probe::Applications,
            at: NOW,
            result: ProbeResult::Ready {
                value: ProbeValue::Applications {
                    counts: Default::default(),
                    rows: vec![ApplicationReading {
                        key: key(applications, "site"),
                        sync: None,
                        revision: None,
                    }],
                },
                truncated: false,
            },
        });
        assert_eq!(
            found(&engine, &kinds),
            [own("web", ""), own("old", ""), own("site", "")]
        );
        // The next reading says which ones are gone.
        read(&mut engine, &["web"], false);
        assert_eq!(found(&engine, &kinds), [own("web", ""), own("site", "")]);

        let open = CommandMessage {
            generation: Generation::default(),
            body: Command::OpenKind { kind: deployments },
        };
        assert!(kinds.intercept(&open, NOW));
        let table = match kinds.take_actions().as_slice() {
            [KindAction::Start { table, .. }] => table.clone(),
            other => panic!("{other:?}"),
        };
        let ready = GenericRow {
            key: key(deployments, "web"),
            ..row(vec![
                CellValue::Text("web".to_string()),
                CellValue::Text("2/2".to_string()),
            ])
        };
        for feed in [
            KindFeed::ListStarted,
            KindFeed::Columns {
                columns: vec![column("Name"), column("Ready")],
                primary: 2,
                table_format: true,
            },
            KindFeed::Rows(vec![ready]),
            KindFeed::ListDone {
                mode: KindMode::Watching,
            },
        ] {
            let table = table.clone();
            kinds.apply(KindInput::Feed { table, feed });
        }
        assert_eq!(found(&engine, &kinds), [own("web", "2/2"), own("site", "")]);

        // An object deleted since the last reading is gone from the table that is watched.
        read(&mut engine, &["web", "old"], false);
        assert_eq!(found(&engine, &kinds), [own("web", "2/2"), own("site", "")]);
        // The watch stops: the reading knows more.
        let feed = KindFeed::Status(KindStatus::Failed {
            code: Code::WatchUnreachable,
        });
        kinds.apply(KindInput::Feed { table, feed });
        assert_eq!(
            found(&engine, &kinds),
            [own("web", "2/2"), own("old", ""), own("site", "")]
        );
    }

    fn column(name: &str) -> ColumnDef {
        ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        }
    }

    fn row(cells: Vec<CellValue>) -> GenericRow {
        GenericRow {
            key: ObjectKey::namespaced(Kind::Pod, "web", "x"),
            uid: None,
            resource_version: None,
            cells,
            primary_cells: 0,
            created_at: None,
            deleting_at: None,
            severity: Severity::Unknown,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        }
    }

    #[test]
    fn generic_rows_read_their_state_column() {
        let text = |value: &str| CellValue::Text(value.to_string());
        let argo = vec![
            column("Name"),
            column("Sync Status"),
            column("Health Status"),
        ];
        assert_eq!(
            generic_state(
                &argo,
                &row(vec![text("a"), text("OutOfSync"), text("Healthy")])
            ),
            "OutOfSync"
        );
        assert_eq!(
            generic_state(
                &argo,
                &row(vec![text("a"), text("Synced"), text("Degraded")])
            ),
            "Degraded"
        );
        let certificate = vec![column("Name"), column("Ready"), column("Secret")];
        assert_eq!(
            generic_state(
                &certificate,
                &row(vec![text("a"), text("False"), text("s")])
            ),
            "Ready=False"
        );
        let deployment = vec![column("Name"), column("Ready"), column("Up-to-date")];
        assert_eq!(
            generic_state(&deployment, &row(vec![text("a"), text("2/3"), text("3")])),
            "2/3"
        );
        assert_eq!(generic_state(&[column("Name")], &row(vec![text("a")])), "");
    }
}
