//! What the running tables hold about the objects of a protected request, read in one
//! pass over their rows.
//!
//! A request reads the row of its object, the HorizontalPodAutoscalers that drive it and
//! the objects it owns. For a group of 1 000 objects, a walk of every row per object is
//! too much, so [`super::delete_target`] and [`super::write_target`] read them from this
//! index, for one object as for a group: a group and a single action cannot disagree on
//! what they show or send.

use std::collections::{BTreeSet, HashMap, HashSet};

use kd_api::resources::{CellValue, ColumnDef, GenericRow, ResourceId};
use kd_api::{Kind, ObjectKey};
use kd_core::engine::Engine;
use kd_core::kinds::RowCells;
use kd_core::model::{OwnerRef, Uid};

use crate::kinds::KindHost;

/// The group and plural of the HorizontalPodAutoscalers.
const HPA: (&str, &str) = ("autoscaling", "horizontalpodautoscalers");

/// The rows held of some objects, and the HorizontalPodAutoscalers held.
pub(crate) struct HeldIndex<'a> {
    rows: HashMap<&'a ObjectKey, HeldRow<'a>>,
    /// The names of the HorizontalPodAutoscalers, by namespace and `Reference`
    /// (`Deployment/web`).
    autoscalers: HashMap<(Option<&'a str>, &'a str), BTreeSet<&'a str>>,
    /// The uid a page read itself, for an index of one object.
    pub(super) uid: Option<String>,
}

/// The row of one object (it can sit in two tables).
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeldRow<'a> {
    /// The columns of the table of `row`.
    pub(crate) columns: &'a [ColumnDef],
    /// The first row held.
    pub(crate) row: &'a GenericRow,
    /// The first row held that knows the uid of the object.
    pub(crate) identified: Option<&'a GenericRow>,
}

impl<'a> HeldRow<'a> {
    /// The cells of the row, by column name.
    pub(crate) fn cells(&self) -> RowCells<'a> {
        RowCells {
            columns: self.columns,
            cells: &self.row.cells,
            now: None,
        }
    }

    /// The boolean of a column (the text "true" is read too).
    pub(crate) fn boolean(&self, name: &str) -> Option<bool> {
        match self.cells().cell(name)? {
            CellValue::Bool(value) => Some(*value),
            CellValue::Text(text) => text.trim().to_ascii_lowercase().parse().ok(),
            _ => None,
        }
    }
}

impl<'a> HeldIndex<'a> {
    /// The index, with the uid a page read itself: no table holds the object.
    pub(super) fn with_uid(mut self, uid: Option<String>) -> HeldIndex<'a> {
        self.uid = uid;
        self
    }

    /// The index of `objects`: one walk of the rows held.
    pub(crate) fn of<'k>(
        kinds: &'a KindHost,
        objects: impl IntoIterator<Item = &'k ObjectKey>,
    ) -> HeldIndex<'a> {
        let wanted: HashSet<&ObjectKey> = objects.into_iter().collect();
        let hpa = Kind::Resource(ResourceId::of(HPA.0, HPA.1));
        let mut index = HeldIndex {
            rows: HashMap::with_capacity(wanted.len()),
            autoscalers: HashMap::new(),
            uid: None,
        };
        for (columns, row) in kinds.held_rows() {
            if wanted.contains(&row.key) {
                let held = index.rows.entry(&row.key).or_insert(HeldRow {
                    columns,
                    row,
                    identified: None,
                });
                if held.identified.is_none()
                    && row.uid.as_deref().is_some_and(|uid| !uid.is_empty())
                {
                    held.identified = Some(row);
                }
            }
            if row.key.kind == hpa {
                let cells = RowCells {
                    columns,
                    cells: &row.cells,
                    now: None,
                };
                if let Some(reference) = cells.text("Reference") {
                    index
                        .autoscalers
                        .entry((row.key.namespace.as_deref(), reference))
                        .or_default()
                        .insert(&row.key.name);
                }
            }
        }
        index
    }

    /// The row held of `object`.
    pub(crate) fn row(&self, object: &ObjectKey) -> Option<HeldRow<'a>> {
        self.rows.get(object).copied()
    }

    /// The names of the HorizontalPodAutoscalers of `namespace` whose `Reference` is
    /// `kind_name/name`, sorted.
    pub(crate) fn autoscalers(
        &self,
        namespace: Option<&str>,
        kind_name: &str,
        name: &str,
    ) -> Vec<String> {
        let reference = format!("{kind_name}/{name}");
        self.autoscalers
            .get(&(namespace, reference.as_str()))
            .into_iter()
            .flatten()
            .map(|name| name.to_string())
            .collect()
    }
}

/// How many objects the app holds that each of some objects owns.
#[derive(Debug, Default)]
pub(crate) struct Dependents(HashMap<String, usize>);

impl Dependents {
    /// The objects whose `ownerReferences` carry one of `uids`: the engine Pods and
    /// Secrets, and the rows of the running generic tables (each object once per owner).
    /// One walk.
    pub(crate) fn of<'u>(
        engine: &Engine,
        kinds: &KindHost,
        uids: impl IntoIterator<Item = &'u str>,
    ) -> Dependents {
        let mut held: HashMap<String, BTreeSet<&ObjectKey>> = uids
            .into_iter()
            .map(|uid| (uid.to_ascii_lowercase(), BTreeSet::new()))
            .collect();
        let parsed: HashMap<Uid, String> = held
            .keys()
            .filter_map(|uid| Some((Uid::parse(uid).ok()?, uid.clone())))
            .collect();
        let state = engine.state();
        let engine_held = state
            .pods
            .iter()
            .map(|(key, pod)| (key, &pod.meta.owner_references))
            .chain(
                state
                    .secrets
                    .iter()
                    .map(|(key, secret)| (key, &secret.meta.owner_references)),
            );
        let mut note = |uid: &str, key| {
            if let Some(owned) = held.get_mut(uid) {
                owned.insert(key);
            }
        };
        for (key, owners) in engine_held {
            for OwnerRef { uid, .. } in owners {
                if let Some(uid) = parsed.get(uid) {
                    note(uid, key);
                }
            }
        }
        for (_, row) in kinds.held_rows() {
            for owner in &row.owners {
                note(&owner.uid.to_ascii_lowercase(), &row.key);
            }
        }
        Dependents(
            held.into_iter()
                .map(|(uid, owned)| {
                    let count = owned.iter().filter(|key| key.kind != Kind::Owner).count();
                    (uid, count)
                })
                .collect(),
        )
    }

    /// How many objects held the object of `uid` owns.
    pub(crate) fn count(&self, uid: &str) -> usize {
        self.0.get(&uid.to_ascii_lowercase()).copied().unwrap_or(0)
    }
}
