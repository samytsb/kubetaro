//! An object as a map of facts, each named by what it is about: comparing two objects is
//! comparing two maps.
//!
//! - A value somebody typed is never kept: only a [`Mark`] of it is, made with a key drawn for
//!   one comparison. Two marks say whether two values are the same, and nothing else.
//! - **Nothing is dropped here**: a value that says as much as its absence is kept as a
//!   [`Fact`] that is `usual`. Whoever has both sides leaves it out, or shows it.
//! - Two facts never have one name: the second one gets a number.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{BuildHasher, RandomState};

use kd_api::compare::{COMPARE_MAX_TEXT, ComparedField, ComparedValue};
use kd_api::text::display_safe;
use serde_json::{Map, Value};

use super::rules::{
    Author, HIDDEN_PARENTS, KEPT_EMPTY, KEPT_FALSE, LIST_KEYS, Owner, SHOWN_LISTS, SHOWN_TEXTS,
    TYPED_KEYS, base_of, is_default, is_of_rancher, is_tool_annotation, says_release,
};
use crate::kinds::parse_quantity;

/// What stands for a value that is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Mark(u64, u64);

/// Makes the marks of one comparison: both sides need the same one.
#[derive(Clone, Default)]
pub struct Marks(RandomState, RandomState);

impl Marks {
    fn of(&self, text: &str) -> Mark {
        Mark(self.0.hash_one(text), self.1.hash_one(text))
    }
}

/// An object, by its kind and its name.
pub(super) type Named = (String, String);

/// What the two sides call by two names, and is one thing.
#[derive(Debug, Default)]
pub(super) struct Names {
    /// The objects of the right side whose pair has another name: that name.
    pairs: BTreeMap<Named, String>,
    /// The objects of the left side whose pair has another name.
    moved: BTreeSet<Named>,
    /// The names of the release of two objects that were paired.
    releases: BTreeSet<(String, String)>,
}

impl Names {
    /// The object `left` is the object `right` of the other side.
    pub(super) fn pair(&mut self, kind: &str, left: &str, right: &str) {
        if left != right {
            let own = |name: &str| (kind.to_string(), name.to_string());
            self.pairs.insert(own(right), left.to_string());
            self.moved.insert(own(left));
        }
    }

    /// The owners of two objects that were paired.
    pub(super) fn owners(&mut self, left: &Owner, right: &Owner) {
        let [left, right] = left.releases(right);
        for own in left {
            let others = right.iter().filter(|other| own != **other);
            let both = others.map(|other| (own.clone(), (*other).clone()));
            self.releases.extend(both);
        }
    }

    /// The name on the left side of the object `name` of the right side. None when the left
    /// side calls another object so: that one has its pair, under another name.
    fn here<'a>(&'a self, (kind, name): (&str, &'a str)) -> Option<&'a str> {
        let own = (kind.to_string(), name.to_string());
        match self.pairs.get(&own) {
            Some(left) => Some(left),
            None => (!self.moved.contains(&own)).then_some(name),
        }
    }

    /// Whether the two values of the label `key` of a selector say the same.
    fn label(&self, key: &str, left: &Value, right: &Value) -> bool {
        let release = |left: &str, right: &str| {
            says_release(key)
                && self
                    .releases
                    .contains(&(left.to_string(), right.to_string()))
        };
        left == right
            || is_of_rancher(key)
            || matches!((left, right), (Value::String(a), Value::String(b)) if release(a, b))
    }

    /// Whether two parts of a list say the same.
    fn alike(&self, left: &Value, right: &Value) -> bool {
        match (left, right) {
            (Value::Object(left), Value::Object(right)) => {
                // `key: the label, values: [its values]`.
                let label =
                    |own: &'_ Map<String, Value>| own.get("key")?.as_str().map(str::to_string);
                let label = label(left).filter(|own| Some(own) == label(right).as_ref());
                left.len() == right.len()
                    && left.iter().all(|(key, own)| {
                        let Some(other) = right.get(key) else {
                            return false;
                        };
                        let values = match (key.as_str(), &label, own, other) {
                            ("values", Some(label), Value::Array(a), Value::Array(b)) => {
                                a.len() == b.len()
                                    && a.iter().zip(b).all(|(a, b)| self.label(label, a, b))
                            }
                            _ => false,
                        };
                        values || self.label(key, own, other) || self.alike(own, other)
                    })
            }
            (Value::Array(left), Value::Array(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(own, other)| self.alike(own, other))
            }
            _ => left == right,
        }
    }

    /// The same entries, in any order.
    fn same_list(&self, left: &[Value], right: &[Value]) -> bool {
        let mut rest: Vec<&Value> = right.iter().collect();
        left.len() == right.len()
            && left.iter().all(|own| {
                let found = rest.iter().position(|other| self.alike(own, other));
                found.map(|at| rest.swap_remove(at)).is_some()
            })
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
    /// Other objects, in any order.
    References(Vec<Named>),
    /// What runs, or is read, one after the other: the order of what both sides have counts.
    Order(Vec<Named>),
    /// A list on one line for the page, and its entries for the comparison.
    Listed { shown: String, told: Vec<Value> },
    /// The name of the object itself, or its namespace: each side has its own.
    Own(String),
    /// The bounds of a HorizontalPodAutoscaler.
    Range(u32, u32),
    /// A certificate that names no Secret.
    NoSecret,
}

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
                kind == other_kind
                    && key == other_key
                    && names.here((kind, other)) == Some(name.as_str())
            }
            (Worth::References(left), Worth::References(right)) => {
                let left = left.iter().map(|(kind, name)| (kind, Some(&**name)));
                let right = right.iter();
                let right = right.map(|(kind, name)| (kind, names.here((kind, name))));
                left.collect::<BTreeSet<_>>() == right.collect()
            }
            (Worth::Order(left), Worth::Order(right)) => {
                let left = left.iter().map(|(kind, name)| (kind, Some(&**name)));
                let left: Vec<_> = left.collect();
                let right = right.iter();
                let right = right.map(|(kind, name)| (kind, names.here((kind, name))));
                let right: Vec<_> = right.collect();
                let first = left.iter().filter(|own| right.contains(own));
                first.eq(right.iter().filter(|own| left.contains(own)))
            }
            (Worth::Listed { told: left, .. }, Worth::Listed { told: right, .. }) => {
                names.same_list(left, right)
            }
            (Worth::Own(_), Worth::Own(_)) => true,
            (Worth::Own(left), Worth::Shown(right)) | (Worth::Shown(left), Worth::Own(right)) => {
                left == right
            }
            _ => self == right,
        }
    }

    /// What the page gets.
    pub(super) fn shown(&self) -> ComparedValue {
        match self {
            Worth::There(text)
            | Worth::Shown(text)
            | Worth::Quantity(text)
            | Worth::Own(text)
            | Worth::Listed { shown: text, .. } => ComparedValue::Text(clean(text)),
            Worth::Hidden(_) => ComparedValue::Hidden,
            Worth::Reference { kind, name, key } => ComparedValue::Reference {
                kind: clean(kind),
                name: clean(name),
                key: key.as_deref().map(clean),
            },
            Worth::References(objects) if objects.len() == 1 => ComparedValue::Reference {
                kind: clean(&objects[0].0),
                name: clean(&objects[0].1),
                key: None,
            },
            Worth::References(objects) | Worth::Order(objects) => {
                let names: Vec<&str> = objects.iter().map(|(_, name)| name.as_str()).collect();
                ComparedValue::Text(clean(&names.join(", ")))
            }
            Worth::Range(min, max) => ComparedValue::Range {
                min: *min,
                max: *max,
            },
            Worth::NoSecret => ComparedValue::NoSecret,
        }
    }

    /// The objects it points to.
    pub(super) fn objects(&self) -> Vec<Named> {
        match self {
            Worth::Reference { kind, name, .. } => vec![(kind.clone(), name.clone())],
            Worth::References(objects) => objects.clone(),
            _ => Vec::new(),
        }
    }
}

/// Another object of the cluster.
pub(super) fn reference(kind: &str, name: String, key: Option<String>) -> Worth {
    Worth::Reference {
        kind: kind.to_string(),
        name,
        key,
    }
}

/// What a fact is about: the order of the lines is the order of the keys.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct About {
    pub(super) field: ComparedField,
    pub(super) container: Option<String>,
    pub(super) name: Option<String>,
}

/// The name of a fact, when it holds the one of an object: the two sides can have two.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct By {
    pub(super) before: String,
    pub(super) object: Named,
    pub(super) after: String,
}

impl By {
    fn name(&self) -> String {
        let (kind, name) = &self.object;
        format!("{}{}{}", self.before, base_of(kind, name), self.after)
    }
}

/// One fact of an object.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fact {
    pub(super) worth: Worth,
    /// It says as much as its absence: the server writes it when nobody does.
    pub(super) usual: bool,
    /// Helm wrote it: it says nothing, whatever the other side has.
    pub(super) tool: bool,
    by: Option<By>,
}

impl Fact {
    pub(super) fn new(worth: Worth) -> Fact {
        Fact {
            worth,
            usual: false,
            tool: false,
            by: None,
        }
    }

    /// Whether it counts among the lines that are the same.
    pub(super) fn counts(&self) -> bool {
        !self.usual && !matches!(self.worth, Worth::There(_))
    }
}

/// The facts of an object.
pub(super) type Held = BTreeMap<About, Fact>;

/// Adds a fact. A name that is taken gets a number: nothing is replaced.
pub(super) fn add(held: &mut Held, mut about: About, fact: Fact) {
    let name = about.name.clone();
    let mut rank = 1;
    while held.contains_key(&about) {
        rank += 1;
        about.name = Some(match &name {
            Some(name) => format!("{name} ({rank})"),
            None => format!("({rank})"),
        });
    }
    held.insert(about, fact);
}

/// The facts of an object of the right side, with the names of the left side where they hold the
/// name of an object that was paired.
pub(super) fn follow(facts: Held, names: &Names) -> Held {
    let mut held = Held::new();
    for (mut about, mut fact) in facts {
        if let Some(by) = &mut fact.by {
            let (kind, name) = &by.object;
            let left = names.here((kind, name)).filter(|left| left != name);
            if let Some(left) = left.map(str::to_string) {
                by.object.1 = left;
                about.name = Some(clean(&by.name()));
            }
        }
        add(&mut held, about, fact);
    }
    held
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

/// The field of the facts of a part of an object, and the container it is in.
#[derive(Clone, Copy)]
pub(super) struct Part<'a> {
    pub(super) field: ComparedField,
    pub(super) container: Option<&'a str>,
}

impl Part<'_> {
    /// A part of the object itself.
    pub(super) fn of(field: ComparedField) -> Part<'static> {
        Part {
            field,
            container: None,
        }
    }
}

/// What stands above a value.
#[derive(Clone, Copy, Default)]
struct Under {
    /// Something that can hold what somebody typed: nothing is shown.
    closed: bool,
    /// Keys somebody typed: there is no default, and an empty text is a value.
    typed: bool,
    /// What the keys right under it are, in the metadata of a part of the object.
    keys: Keys,
}

/// What the keys of a map are.
#[derive(Clone, Copy, Default, PartialEq)]
enum Keys {
    Labels,
    Annotations,
    #[default]
    Other,
}

impl Under {
    fn key(self, key: &str) -> Under {
        Under {
            closed: self.closed || HIDDEN_PARENTS.contains(&key),
            ..self
        }
    }

    /// Under the members of `key`.
    fn members(self, key: &str) -> Under {
        Under {
            typed: self.typed || TYPED_KEYS.contains(&key),
            keys: match key {
                "labels" => Keys::Labels,
                "annotations" => Keys::Annotations,
                _ => Keys::Other,
            },
            ..self
        }
    }
}

/// The facts of one object, while they are gathered.
pub(super) struct Facts<'a> {
    marks: &'a Marks,
    /// What the tools wrote in the labels of the object.
    pub(super) owner: Owner,
    /// The namespace of the object.
    pub(super) namespace: Option<String>,
    pub(super) held: Held,
}

impl<'a> Facts<'a> {
    pub(super) fn new(marks: &'a Marks, owner: Owner) -> Self {
        Facts {
            marks,
            owner,
            namespace: None,
            held: Held::new(),
        }
    }

    /// Notes one fact of the object, or of one of its containers.
    pub(super) fn put(&mut self, part: Part<'_>, name: Option<&str>, worth: Worth) {
        self.put_as(part, name, worth, false);
    }

    /// The same, for a value that can be `usual`.
    pub(super) fn put_as(&mut self, part: Part<'_>, name: Option<&str>, worth: Worth, usual: bool) {
        let fact = Fact {
            usual,
            ..Fact::new(worth)
        };
        self.note(part, name, fact);
    }

    /// The same, for a fact whose name holds the one of an object.
    pub(super) fn put_by(&mut self, part: Part<'_>, by: By, worth: Worth, usual: bool) {
        let name = by.name();
        let fact = Fact {
            usual,
            by: Some(by),
            ..Fact::new(worth)
        };
        self.note(part, Some(&name), fact);
    }

    /// The label `key`, unless a tool writes it on any object. One of Helm is kept: only both
    /// sides say that it is one.
    pub(super) fn put_label(&mut self, part: Part<'_>, name: &str, key: &str, worth: Worth) {
        let author = self.owner.author(key);
        if author != Author::Tool {
            let fact = Fact {
                tool: author == Author::Helm,
                ..Fact::new(worth)
            };
            self.note(part, Some(name), fact);
        }
    }

    fn note(&mut self, part: Part<'_>, name: Option<&str>, fact: Fact) {
        let about = About {
            field: part.field,
            container: part.container.map(clean),
            name: name.map(clean),
        };
        add(&mut self.held, about, fact);
    }

    /// The facts of `map` alone, by their path in it.
    pub(super) fn apart(&self, field: ComparedField, map: Map<String, Value>) -> Held {
        let mut own = Facts::new(self.marks, self.owner.clone());
        own.leaves(Part::of(field), "", map);
        own.held
    }

    /// A value the page does not show.
    pub(super) fn hidden(&self, value: &Value) -> Worth {
        self.hidden_as("", value)
    }

    /// The same, for a value that is not the same thing as its text.
    pub(super) fn hidden_as(&self, what: &str, value: &Value) -> Worth {
        let text = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        Worth::Hidden(self.marks.of(&if what.is_empty() {
            text
        } else {
            format!("{what}\0{text}")
        }))
    }

    /// Every member of `map` as facts of `part`, named by their path after `prefix`.
    pub(super) fn leaves(&mut self, part: Part<'_>, prefix: &str, map: Map<String, Value>) {
        self.members(part, prefix, map, Under::default());
    }

    fn members(&mut self, part: Part<'_>, path: &str, map: Map<String, Value>, under: Under) {
        for (key, value) in map {
            self.leaf(part, &member(path, &key), &key, value, under.key(&key));
        }
    }

    /// One value, at `path`, under the member `key`.
    fn leaf(&mut self, part: Part<'_>, path: &str, key: &str, value: Value, under: Under) {
        if is_empty(&value) || under.keys == Keys::Annotations && is_tool_annotation(key) {
            return;
        }
        if under.keys == Keys::Labels {
            let worth = match under.closed {
                true => self.hidden(&value),
                false => Worth::Shown(compact(&value)),
            };
            return self.put_label(part, path, key, worth);
        }
        let usual = !under.typed
            && (is_nothing(key, &value) || is_default(part.container.is_some(), path, &value));
        let worth = match value {
            Value::Object(map) => return self.members(part, path, map, under.members(key)),
            Value::Array(list) if list.iter().any(Value::is_object) => {
                if under.closed && named(&list).is_none() {
                    self.hidden(&Value::Array(list))
                } else if !under.closed && key == "imagePullSecrets" {
                    Worth::References(secrets(&list))
                } else if !under.closed && SHOWN_LISTS.contains(&key) {
                    listed(list)
                } else {
                    return self.entries(part, path, list, under.members(key));
                }
            }
            Value::String(name) if !under.closed && object_kind(path, key).is_some() => {
                reference(object_kind(path, key).unwrap_or_default(), name, None)
            }
            shown if !under.closed && may_show(path, key, &shown) => Worth::Shown(compact(&shown)),
            other => self.hidden(&other),
        };
        self.put_as(part, Some(path), worth, usual);
    }

    /// The entries of a list, by their name, else by their place. That an entry is there is a
    /// fact: all its members can be usual ones.
    fn entries(&mut self, part: Part<'_>, path: &str, list: Vec<Value>, under: Under) {
        let entries: Vec<(String, Value)> = match named(&list) {
            Some((by, names)) => {
                let without = |entry| match entry {
                    Value::Object(mut entry) => {
                        entry.remove(by);
                        Value::Object(entry)
                    }
                    other => other,
                };
                names
                    .into_iter()
                    .zip(list.into_iter().map(without))
                    .collect()
            }
            None => list
                .into_iter()
                .enumerate()
                .map(|(at, entry)| (at.to_string(), entry))
                .collect(),
        };
        for (name, entry) in entries {
            let path = format!("{path}[{name}]");
            self.put(part, Some(&path), Worth::There(name));
            match entry {
                Value::Object(entry) => self.members(part, &path, entry, under),
                other => {
                    let worth = self.hidden(&other);
                    self.put(part, Some(&path), worth);
                }
            }
        }
    }
}

/// A list on one line, in an order that does not depend on the one it was written in.
pub(super) fn listed(list: Vec<Value>) -> Worth {
    let mut shown: Vec<String> = list.iter().map(compact).collect();
    shown.sort();
    Worth::Listed {
        shown: shown.join("; "),
        told: list,
    }
}

/// What picks Pods by their labels.
pub(super) fn selector(labels: Map<String, Value>) -> Worth {
    let shown = labels
        .iter()
        .map(|(key, value)| format!("{key}={}", compact(value)));
    Worth::Listed {
        shown: shown.collect::<Vec<_>>().join(", "),
        told: vec![Value::Object(labels)],
    }
}

/// The Secrets of a list of names.
fn secrets(list: &[Value]) -> Vec<Named> {
    let names = list.iter().filter_map(|own| own.get("name")?.as_str());
    names
        .map(|name| ("Secret".to_string(), name.to_string()))
        .collect()
}

/// `path` with the member `key`.
pub(super) fn member(path: &str, key: &str) -> String {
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

/// Whether there is no value at all.
fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(list) => list.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

/// Whether the value of `key` says as much as its absence.
fn is_nothing(key: &str, value: &Value) -> bool {
    match value {
        Value::Bool(value) => !value && !KEPT_FALSE.contains(&key),
        Value::String(text) => text.is_empty() && !KEPT_EMPTY.contains(&key),
        _ => false,
    }
}

/// The kind of the object the text at `path` names, when it names one.
fn object_kind(path: &str, key: &str) -> Option<&'static str> {
    match key {
        "claimName" => Some("PersistentVolumeClaim"),
        "secretName" => Some("Secret"),
        "serviceName" => Some("Service"),
        "name" => match path.strip_suffix(".name")?.rsplit('.').next()? {
            "configMap" | "configMapRef" => Some("ConfigMap"),
            "secret" => Some("Secret"),
            parent if parent.ends_with("ecretRef") => Some("Secret"),
            _ => None,
        },
        _ => None,
    }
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

/// The field that names every entry of a list, and their names, when each has its own.
fn named(list: &[Value]) -> Option<(&'static str, Vec<String>)> {
    LIST_KEYS.iter().find_map(|by| {
        let mut seen = BTreeSet::new();
        let names: Option<Vec<String>> = list
            .iter()
            .map(|entry| {
                let name = match entry.as_object()?.get(*by)? {
                    Value::String(text) => text.clone(),
                    Value::Number(number) => number.to_string(),
                    _ => return None,
                };
                seen.insert(name.clone()).then_some(name)
            })
            .collect();
        Some((*by, names?))
    })
}

/// A value on one line: `effect=NoSchedule key=spot`.
pub(super) fn compact(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(list) => list.iter().map(compact).collect::<Vec<_>>().join(", "),
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| match value {
                // The labels say what they are.
                Value::Object(_) if key == "matchLabels" => compact(value),
                Value::Object(_) | Value::Array(_) => format!("{key}=({})", compact(value)),
                _ => format!("{key}={}", compact(value)),
            })
            .collect::<Vec<_>>()
            .join(" "),
        other => other.to_string(),
    }
}
