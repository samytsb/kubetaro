//! What changes between two Pod templates, path by path. The entries of a list are matched
//! by the field that names them (`name` for the containers and their environment), so that
//! a new image is one line and not the whole list of the containers.

use kd_api::edit::{EditChange, EditChangeKind, MAX_EDIT_CHANGES};
use serde_json::{Map, Value};

use crate::edit::{change_value, change_values, display_path};

/// The fields that can name the entries of a list, in the order they are tried.
const LIST_KEYS: [&str; 6] = [
    "name",
    "mountPath",
    "devicePath",
    "containerPort",
    "topologyKey",
    "ip",
];

/// What changes from the template `before` to the template `after`: in each mapping, the
/// members of `before` sorted by name, then the new ones; at most [`MAX_EDIT_CHANGES`],
/// and how many more there are.
pub fn template_changes(before: &Value, after: &Value) -> (Vec<EditChange>, u32) {
    let mut changes = differences(before, after);
    let more = changes.len().saturating_sub(MAX_EDIT_CHANGES);
    changes.truncate(MAX_EDIT_CHANGES);
    let shown = changes.iter().map(Difference::shown).collect();
    (shown, u32::try_from(more).unwrap_or(u32::MAX))
}

/// One path that changes, with its whole values: not for the screen as they are.
pub(crate) struct Difference {
    /// The path, display-safe.
    pub(crate) path: String,
    /// The value before (`None`: the path is new).
    pub(crate) before: Option<Value>,
    /// The value after (`None`: the path goes).
    pub(crate) after: Option<Value>,
}

impl Difference {
    /// The change as a popup shows it, its values cut.
    pub(crate) fn shown(&self) -> EditChange {
        let (before, after) = change_values(self.before.as_ref(), self.after.as_ref());
        EditChange {
            path: self.path.clone(),
            kind: match (&self.before, &self.after) {
                (None, _) => EditChangeKind::Added,
                (_, None) => EditChangeKind::Removed,
                _ => EditChangeKind::Changed,
            },
            before,
            after,
            masked: false,
        }
    }
}

/// Every path that changes from `before` to `after`, as [`template_changes`] orders them.
pub(crate) fn differences(before: &Value, after: &Value) -> Vec<Difference> {
    let mut changes = Vec::new();
    compare("", before, after, &mut changes);
    changes
}

fn compare(path: &str, before: &Value, after: &Value, changes: &mut Vec<Difference>) {
    if before == after {
        return;
    }
    match (before, after) {
        (Value::Object(old), Value::Object(new)) => {
            compare_maps(old, new, |key| member(path, key), changes);
        }
        (Value::Array(old), Value::Array(new)) => {
            let named = LIST_KEYS
                .iter()
                .find_map(|key| Some((named(old, key)?, named(new, key)?)));
            let Some((old, new)) = named else {
                return record(path, Some(before), Some(after), changes);
            };
            compare_maps(
                &old.entries,
                &new.entries,
                |key| format!("{path}[{key}]"),
                changes,
            );
            if !old.names_in(&new).eq(new.names_in(&old)) {
                // The entries of both are in another order, which can count (the environment).
                record(path, Some(before), Some(after), changes);
            }
        }
        _ => record(path, Some(before), Some(after), changes),
    }
}

/// Compares the entries of two mappings: those of `old` in their order, then the new ones.
fn compare_maps(
    old: &Map<String, Value>,
    new: &Map<String, Value>,
    path_of: impl Fn(&str) -> String,
    changes: &mut Vec<Difference>,
) {
    for (key, before) in old {
        match new.get(key) {
            Some(after) => compare(&path_of(key), before, after, changes),
            None => record(&path_of(key), Some(before), None, changes),
        }
    }
    for (key, after) in new {
        if !old.contains_key(key) {
            record(&path_of(key), None, Some(after), changes);
        }
    }
}

/// The entries of a list by the field that names them.
struct Named {
    entries: Map<String, Value>,
    /// Their names, in the order of the list.
    order: Vec<String>,
}

impl Named {
    /// The names that `other` has too, in the order of this list.
    fn names_in(&self, other: &Named) -> impl Iterator<Item = &String> {
        self.order
            .iter()
            .filter(|name| other.entries.contains_key(*name))
    }
}

/// The entries of `list` by the field `key` of each; `None` when one has none, or when two
/// have the same.
fn named(list: &[Value], key: &str) -> Option<Named> {
    let mut entries = Map::new();
    let mut order = Vec::with_capacity(list.len());
    for entry in list {
        let name = match entry.get(key)? {
            Value::String(text) => change_value(&Value::String(text.clone())),
            Value::Number(number) => number.to_string(),
            _ => return None,
        };
        if entries.insert(name.clone(), entry.clone()).is_some() {
            return None;
        }
        order.push(name);
    }
    Some(Named { entries, order })
}

/// `path` with the member `key`: `spec.nodeName`, `metadata.labels["app/name"]`.
fn member(path: &str, key: &str) -> String {
    let part = display_path(&[key.to_string()]);
    if path.is_empty() || part.starts_with('[') {
        format!("{path}{part}")
    } else {
        format!("{path}.{part}")
    }
}

fn record(
    path: &str,
    before: Option<&Value>,
    after: Option<&Value>,
    changes: &mut Vec<Difference>,
) {
    changes.push(Difference {
        path: path.to_string(),
        before: before.cloned(),
        after: after.cloned(),
    });
}
