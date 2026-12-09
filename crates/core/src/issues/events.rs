//! Warning Events: they move the `since` of an issue earlier and count its warnings when
//! they name its cause or one of its objects; they never make an issue on their own.

use std::collections::HashMap;

use kd_api::UnixMillis;

use super::Draft;
use crate::model::State;
use crate::model::event::EventType;

/// The Warning Events of the state by the object they name (kind, namespace, name):
/// the earliest first time, and the occurrences.
#[derive(Debug, Default)]
pub(crate) struct WarningIndex {
    by_object: HashMap<(String, Option<String>, String), (UnixMillis, u32)>,
}

impl WarningIndex {
    /// The index of the Warning Events of `state`.
    pub(crate) fn of(state: &State) -> WarningIndex {
        let mut by_object: HashMap<(String, Option<String>, String), (UnixMillis, u32)> =
            HashMap::new();
        for event in state.events.values() {
            if event.event_type != EventType::Warning {
                continue;
            }
            let first = event
                .first_at
                .or(event.last_at)
                .unwrap_or(event.meta.created_at);
            let object = (
                event.involved.kind.to_string(),
                event
                    .involved
                    .namespace
                    .as_ref()
                    .map(|namespace| namespace.to_string()),
                event.involved.name.to_string(),
            );
            let entry = by_object.entry(object).or_insert((first, 0));
            entry.0 = entry.0.min(first);
            entry.1 = entry.1.saturating_add(event.count.max(1));
        }
        WarningIndex { by_object }
    }

    fn get(&self, kind: &str, namespace: Option<&str>, name: &str) -> Option<(UnixMillis, u32)> {
        self.by_object
            .get(&(
                kind.to_string(),
                namespace.map(str::to_string),
                name.to_string(),
            ))
            .copied()
    }
}

/// Applies the Warning Events of `state` to every draft.
pub(crate) fn apply_warnings(state: &State, drafts: &mut [Draft]) {
    let index = WarningIndex::of(state);
    if index.by_object.is_empty() {
        return;
    }
    for draft in drafts.iter_mut() {
        let cause = &draft.issue.cause;
        let mut named: Vec<(String, Option<String>, String)> = vec![(
            cause.kind.clone(),
            cause.key.namespace.clone(),
            cause.key.name.clone(),
        )];
        named.extend(
            draft.objects.iter().map(|(key, object)| {
                (object.kind.clone(), key.namespace.clone(), key.name.clone())
            }),
        );
        named.extend(draft.event_objects.iter().cloned());
        named.sort();
        named.dedup();
        let mut earliest: Option<UnixMillis> = None;
        let mut warnings = 0u32;
        for (kind, namespace, name) in &named {
            if let Some((first, count)) = index.get(kind, namespace.as_deref(), name) {
                earliest = Some(earliest.map_or(first, |known| known.min(first)));
                warnings = warnings.saturating_add(count);
            }
        }
        draft.since_at(earliest);
        draft.issue.warnings = warnings;
    }
}
