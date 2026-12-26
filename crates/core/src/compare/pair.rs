//! Which object of the left side is which one of the right side (S3 of `docs/behaviour.md`): the
//! same name, then the same name without the hash of Kustomize, then the same
//! `app.kubernetes.io/name` when one object only has it on each side.
//!
//! Kustomize leaves the objects of the hashes before. The ones that count are those an object of
//! the side points to, else the newest one; the others are set aside, and counted.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::compare::ComparedKind;

use super::facts::Named;
use super::reduce::Reduced;
use super::rules::base_of;

/// The objects of one kind, paired.
#[derive(Debug, Default)]
pub(super) struct Paired {
    pub(super) both: Vec<(Reduced, Reduced)>,
    pub(super) left: Vec<Reduced>,
    pub(super) right: Vec<Reduced>,
    /// How many old objects of Kustomize each side has.
    pub(super) aside: [usize; 2],
}

/// The objects of a side, by name.
type Side = BTreeMap<String, Reduced>;

/// Pairs the objects of a kind. `used` has the objects each side points to.
pub(super) fn pair(
    kind: ComparedKind,
    sides: [Vec<Reduced>; 2],
    used: &[BTreeSet<Named>; 2],
) -> Paired {
    let [left, right] = sides;
    let (mut left, old_left) = without_old(kind, left, &used[0]);
    let (mut right, old_right) = without_old(kind, right, &used[1]);
    // Counted on the whole side: an object that has a pair has its label too.
    let labels = [lone_labels(&left), lone_labels(&right)];
    let mut both = Vec::new();
    let mut join = |left: &mut Side, right: &mut Side, a: &str, b: &str| {
        if left.contains_key(a) && right.contains_key(b) {
            both.extend(left.remove(a).zip(right.remove(b)));
        }
    };
    for name in left.keys().cloned().collect::<Vec<_>>() {
        join(&mut left, &mut right, &name, &name);
    }
    let bases = newest_by_base(kind, &right);
    for (base, name) in newest_by_base(kind, &left) {
        if let Some(other) = bases.get(&base) {
            join(&mut left, &mut right, &name, other);
        }
    }
    for (label, name) in &labels[0] {
        if let Some(other) = labels[1].get(label) {
            join(&mut left, &mut right, name, other);
        }
    }
    both.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    Paired {
        both,
        left: left.into_values().collect(),
        right: right.into_values().collect(),
        aside: [old_left, old_right],
    }
}

/// The objects of a side without the old ones of Kustomize, and how many of those there are.
fn without_old(kind: ComparedKind, objects: Vec<Reduced>, used: &BTreeSet<Named>) -> (Side, usize) {
    let mut side = Side::new();
    let mut hashed: BTreeMap<String, Vec<Reduced>> = BTreeMap::new();
    for own in objects {
        let base = base_of(kind.name(), &own.name);
        if base == own.name {
            side.insert(own.name.clone(), own);
        } else {
            hashed.entry(base.to_string()).or_default().push(own);
        }
    }
    let mut old = 0;
    for (_, mut objects) in hashed {
        let count = objects.len();
        let is_used = |own: &Reduced| used.contains(&(kind.name().to_string(), own.name.clone()));
        if objects.iter().any(is_used) {
            objects.retain(is_used);
        } else {
            objects.sort_by(|a, b| (a.created, &a.name).cmp(&(b.created, &b.name)));
            objects.drain(..count - 1);
        }
        old += count - objects.len();
        side.extend(objects.into_iter().map(|own| (own.name.clone(), own)));
    }
    (side, old)
}

/// The name of the newest object of each name without its hash.
fn newest_by_base(kind: ComparedKind, side: &Side) -> BTreeMap<String, String> {
    let mut newest: BTreeMap<String, &Reduced> = BTreeMap::new();
    for own in side.values() {
        let base = base_of(kind.name(), &own.name).to_string();
        let held = newest.entry(base).or_insert(own);
        if (held.created, &held.name) < (own.created, &own.name) {
            *held = own;
        }
    }
    let named = newest.into_iter();
    named.map(|(base, own)| (base, own.name.clone())).collect()
}

/// The labels one object only has, with its name.
fn lone_labels(side: &Side) -> BTreeMap<String, String> {
    let mut labels: BTreeMap<&String, Option<&String>> = BTreeMap::new();
    for (name, own) in side {
        if let Some(label) = &own.pair {
            labels
                .entry(label)
                .and_modify(|held| *held = None)
                .or_insert(Some(name));
        }
    }
    let lone = labels.into_iter();
    lone.filter_map(|(label, name)| Some((label.clone(), name?.clone())))
        .collect()
}
