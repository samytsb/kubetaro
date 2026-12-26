//! Which object of the left side is which one of the right side (S3 of `docs/behaviour.md`): the
//! same name, without the hash of Kustomize, then the same `app.kubernetes.io/name` when one
//! object only has it on each side.

use std::collections::BTreeMap;

use super::reduce::Reduced;
use super::rules::base_name;

/// The objects of one kind, paired.
#[derive(Debug, Default)]
pub(super) struct Paired {
    pub(super) both: Vec<(Reduced, Reduced)>,
    pub(super) left: Vec<Reduced>,
    pub(super) right: Vec<Reduced>,
}

pub(super) fn pair(left: Vec<Reduced>, right: Vec<Reduced>) -> Paired {
    let mut left = by_name(left);
    let mut right = by_name(right);
    let mut paired = Paired::default();
    let same: Vec<String> = left
        .keys()
        .filter(|name| right.contains_key(*name))
        .cloned()
        .collect();
    for name in same {
        paired
            .both
            .extend(left.remove(&name).zip(right.remove(&name)));
    }
    let labelled = lone_labels(&left);
    let others = lone_labels(&right);
    for (label, name) in labelled {
        if let Some(other) = others.get(&label) {
            paired
                .both
                .extend(left.remove(&name).zip(right.remove(other)));
        }
    }
    paired.both.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    paired.left = left.into_values().collect();
    paired.right = right.into_values().collect();
    paired
}

/// The objects by name, without the hash of Kustomize. It leaves the objects of the hashes
/// before: only the newest one counts.
fn by_name(objects: Vec<Reduced>) -> BTreeMap<String, Reduced> {
    let mut named: BTreeMap<String, Reduced> = BTreeMap::new();
    for own in objects {
        let name = base_name(&own.name).to_string();
        let newer = named
            .get(&name)
            .is_none_or(|held| (held.created, &held.name) < (own.created, &own.name));
        if newer {
            named.insert(name, own);
        }
    }
    named
}

/// The labels one object only has, with its name.
fn lone_labels(objects: &BTreeMap<String, Reduced>) -> BTreeMap<String, String> {
    let mut labels: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (name, own) in objects {
        if let Some(label) = &own.pair {
            labels
                .entry(label.clone())
                .and_modify(|held| *held = None)
                .or_insert_with(|| Some(name.clone()));
        }
    }
    labels
        .into_iter()
        .filter_map(|(label, name)| Some((label, name?)))
        .collect()
}
