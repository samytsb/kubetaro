//! An object as a map of facts, each named by what it is about: comparing two objects is
//! comparing two maps.
//!
//! A value somebody typed is never kept: only a [`Mark`] of it is, made with a key drawn for one
//! comparison. Two marks say whether two values are the same, and nothing else.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};

use kd_api::compare::{COMPARE_MAX_TEXT, ComparedField, ComparedValue};
use kd_api::text::display_safe;
use serde_json::{Map, Value};

use super::rules::{
    HIDDEN_PARENTS, KEPT_FALSE, LIST_KEYS, SHOWN_LISTS, SHOWN_TEXTS, base_name, is_default,
};
use crate::kinds::parse_quantity;

/// What stands for a value that is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Mark(u64, u64);

/// Makes the marks of one comparison: both sides need the same one.
#[derive(Clone, Default)]
pub struct Marks(RandomState, RandomState);

impl Marks {
    pub(super) fn of(&self, text: &str) -> Mark {
        Mark(self.0.hash_one(text), self.1.hash_one(text))
    }
}

/// What a fact is worth.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Worth {
    /// It is there; its text is for the page, and does not count.
    There(String),
    /// A text the page shows.
    Shown(String),
    /// A quantity: `1Gi` is `1024Mi`.
    Quantity(String),
    /// A value the page does not show.
    Hidden(Mark),
    /// Another object of the cluster.
    Reference {
        kind: String,
        name: String,
        key: Option<String>,
    },
    /// The bounds of a HorizontalPodAutoscaler.
    Range(u32, u32),
}

/// The names the objects of the right side have on the left one, by kind and name, when a label
/// paired two of them.
pub(super) type Names = BTreeMap<(String, String), String>;

impl Worth {
    /// Whether `self`, of the left side, is the same as `right`.
    pub(super) fn is(&self, right: &Worth, names: &Names) -> bool {
        match (self, right) {
            (Worth::There(_), Worth::There(_)) => true,
            (Worth::Quantity(left), Worth::Quantity(right)) => {
                match (parse_quantity(left), parse_quantity(right)) {
                    (Some(a), Some(b)) => (a - b).abs() <= a.abs().max(b.abs()) * 1e-9,
                    _ => left == right,
                }
            }
            (
                Worth::Reference { kind, name, key },
                Worth::Reference {
                    kind: other_kind,
                    name: other,
                    key: other_key,
                },
            ) => {
                let other = base_name(other);
                let here = names
                    .get(&(other_kind.clone(), other.to_string()))
                    .map_or(other, String::as_str);
                kind == other_kind && key == other_key && base_name(name) == here
            }
            _ => self == right,
        }
    }

    /// What the page gets.
    pub(super) fn shown(&self) -> ComparedValue {
        match self {
            Worth::There(text) | Worth::Shown(text) | Worth::Quantity(text) => {
                ComparedValue::Text(clean(text))
            }
            Worth::Hidden(_) => ComparedValue::Hidden,
            Worth::Reference { kind, name, key } => ComparedValue::Reference {
                kind: clean(kind),
                name: clean(name),
                key: key.as_deref().map(clean),
            },
            Worth::Range(min, max) => ComparedValue::Range {
                min: *min,
                max: *max,
            },
        }
    }
}

/// What a fact is about: the order of the lines is the order of the keys.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct About {
    pub(super) field: ComparedField,
    pub(super) container: Option<String>,
    pub(super) name: Option<String>,
}

/// `text` for the page: display-safe, and cut.
pub(super) fn clean(text: &str) -> String {
    let safe = display_safe(text);
    if safe.chars().count() <= COMPARE_MAX_TEXT {
        return safe.into_owned();
    }
    let mut short: String = safe.chars().take(COMPARE_MAX_TEXT).collect();
    short.push('…');
    short
}

/// The facts of one object, while they are gathered.
pub(super) struct Facts<'a> {
    marks: &'a Marks,
    pub(super) held: BTreeMap<About, Worth>,
}

impl<'a> Facts<'a> {
    pub(super) fn new(marks: &'a Marks) -> Self {
        Facts {
            marks,
            held: BTreeMap::new(),
        }
    }

    /// Notes one fact of the object, or of one of its containers.
    pub(super) fn put(
        &mut self,
        field: ComparedField,
        container: Option<&str>,
        name: Option<&str>,
        worth: Worth,
    ) {
        let about = About {
            field,
            container: container.map(clean),
            name: name.map(clean),
        };
        self.held.insert(about, worth);
    }

    /// A value the page does not show.
    pub(super) fn hidden(&self, value: &Value) -> Worth {
        Worth::Hidden(match value {
            Value::String(text) => self.marks.of(text),
            other => self.marks.of(&other.to_string()),
        })
    }

    /// Every member of `map` as facts of `field`, named by their path after `prefix`.
    pub(super) fn leaves(
        &mut self,
        field: ComparedField,
        container: Option<&str>,
        prefix: &str,
        map: Map<String, Value>,
    ) {
        for (key, value) in map {
            self.leaf(
                field,
                container,
                &member(prefix, &key),
                &key,
                value,
                hides(&key),
            );
        }
    }

    /// One value, at `path`, under the member `key`. `closed`: something above it can hold what
    /// somebody typed, so nothing of it is shown.
    fn leaf(
        &mut self,
        field: ComparedField,
        container: Option<&str>,
        path: &str,
        key: &str,
        value: Value,
        closed: bool,
    ) {
        if is_nothing(key, &value) || is_default(path, &value) {
            return;
        }
        let worth = match value {
            Value::Object(map) => {
                for (key, value) in map {
                    let path = member(path, &key);
                    let closed = closed || hides(&key);
                    self.leaf(field, container, &path, &key, value, closed);
                }
                return;
            }
            Value::Array(list) if list.iter().any(Value::is_object) => {
                if !closed && SHOWN_LISTS.contains(&key) {
                    let mut entries: Vec<String> = list.iter().map(compact).collect();
                    entries.sort();
                    Worth::Shown(entries.join("; "))
                } else if let Some((by, entries)) = named(&list) {
                    for (name, mut entry) in entries {
                        entry.remove(by);
                        let path = format!("{path}[{name}]");
                        if entry.is_empty() {
                            self.put(field, container, Some(&path), Worth::Shown(name));
                        }
                        for (key, value) in entry {
                            let path = member(&path, &key);
                            let closed = closed || hides(&key);
                            self.leaf(field, container, &path, &key, value, closed);
                        }
                    }
                    return;
                } else {
                    self.hidden(&Value::Array(list))
                }
            }
            shown if !closed && may_show(path, key, &shown) => Worth::Shown(compact(&shown)),
            other => self.hidden(&other),
        };
        self.put(field, container, Some(path), worth);
    }
}

/// `path` with the member `key`.
fn member(path: &str, key: &str) -> String {
    let plain = !key.is_empty()
        && key
            .chars()
            .all(|own| own.is_ascii_alphanumeric() || "_-".contains(own));
    match (path.is_empty(), plain) {
        (true, true) => key.to_string(),
        (false, true) => format!("{path}.{key}"),
        (_, false) => format!("{path}[{key}]"),
    }
}

/// Whether `key` says as much as its absence.
fn is_nothing(key: &str, value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(value) => !value && !KEPT_FALSE.contains(&key),
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::Object(map) => map.is_empty(),
        Value::Number(_) => false,
    }
}

fn hides(key: &str) -> bool {
    HIDDEN_PARENTS.contains(&key)
}

/// Whether a value without members can be shown: a number and a yes or no always are, a text
/// only when its field holds a name or a word of Kubernetes.
fn may_show(path: &str, key: &str, value: &Value) -> bool {
    let text = |text: &str| {
        let named = SHOWN_TEXTS.contains(&key) || path.contains("nodeSelector");
        // The path of a probe can carry a token.
        named && !(key == "path" && text.contains('?'))
    };
    match value {
        Value::String(value) => text(value),
        Value::Array(list) => list.iter().all(|own| own.as_str().is_none_or(text)),
        _ => true,
    }
}

/// The entries of a list, each with its name.
type Named = Vec<(String, Map<String, Value>)>;

/// The entries of a list by the field that names them, when one names them all.
fn named(list: &[Value]) -> Option<(&'static str, Named)> {
    LIST_KEYS.iter().find_map(|by| {
        let mut seen = std::collections::BTreeSet::new();
        let entries: Option<Vec<_>> = list
            .iter()
            .map(|entry| {
                let entry = entry.as_object()?;
                let name = match entry.get(*by)? {
                    Value::String(text) => text.clone(),
                    Value::Number(number) => number.to_string(),
                    _ => return None,
                };
                seen.insert(name.clone()).then(|| (name, entry.clone()))
            })
            .collect();
        Some((*by, entries?))
    })
}

/// A value on one line: `key=spot effect=NoSchedule`. An object of one member is its value.
pub(super) fn compact(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(list) => list.iter().map(compact).collect::<Vec<_>>().join(", "),
        Value::Object(map) if map.len() == 1 => {
            map.values().next().map(compact).unwrap_or_default()
        }
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| match value {
                Value::Object(_) | Value::Array(_) => format!("{key}=({})", compact(value)),
                _ => format!("{key}={}", compact(value)),
            })
            .collect::<Vec<_>>()
            .join(" "),
        other => other.to_string(),
    }
}
