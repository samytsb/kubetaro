//! What a change of a release does, object by object, from two of its revisions.
//!
//! # What is hidden
//!
//! The values of the Secrets, and every other text that repeats one: a password is often in
//! the values of the user, in a Secret of the chart, and sometimes in the environment of a
//! container. So the texts of every Secret of both revisions are gathered first ([`Hidden`]),
//! and a change that shows one of them, or a part of one, says where it is and not what it
//! is. When a Secret cannot be read, nothing can be told apart: every value is hidden.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use kd_api::edit::{EditChange, EditChangeKind, MAX_EDIT_CHANGES};
use kd_api::helm::ReleaseObject;
use kd_api::helm_change::{
    ChangeGoal, ChangeHook, ChangeReview, MAX_CHANGED_OBJECTS, ObjectChange,
};
use kd_api::text::display_safe;
use serde_json::Value;

use super::content::objects_of;
use super::revision::Revision;
use crate::edit::parse_manifest;
use crate::rollout::{Difference, differences};

/// The label Flux puts on every object of a release it deploys.
const FLUX_LABEL: &str = "helm.toolkit.fluxcd.io/name";

/// The shortest text looked for inside another one: a shorter one is in everything.
const MIN_PART: usize = 4;

/// The same for a number: ports and sizes are everywhere.
const MIN_NUMBER_PART: usize = 6;

/// What `goal` changes in a release of `namespace`, whose latest revision is `before`.
pub fn review(
    before: &Revision,
    after: &Revision,
    goal: ChangeGoal,
    namespace: &str,
) -> ChangeReview {
    let old = documents(&before.manifest, namespace);
    let new = documents(&after.manifest, namespace);
    let mut hidden = Hidden::default();
    for document in old.iter().chain(&new) {
        hidden.learn(document);
    }
    for hook in before.hooks.iter().chain(&after.hooks) {
        for document in documents(&hook.manifest, namespace) {
            hidden.learn(&document);
        }
    }

    let mut left: BTreeMap<Id<'_>, &Document<'_>> = old
        .iter()
        .map(|document| (document.id(), document))
        .collect();
    let mut objects = Vec::new();
    let mut same = 0_u32;
    for document in &new {
        match left.remove(&document.id()) {
            None => objects.push(document.change(EditChangeKind::Added)),
            Some(before) => match document.changed_from(before, &hidden) {
                Some(change) => objects.push(change),
                None => same += 1,
            },
        }
    }
    let removed = old
        .iter()
        .filter(|document| left.contains_key(&document.id()))
        .map(|document| document.change(EditChangeKind::Removed));
    objects.extend(removed);

    let more_objects = cut(&mut objects, MAX_CHANGED_OBJECTS);
    let (values, more_values) = hidden.shown(&changed_values(before, after));
    ChangeReview {
        chart_before: before.chart.clone(),
        chart_after: after.chart.clone(),
        objects,
        more_objects,
        same_objects: same,
        values,
        more_values,
        hooks: hooks(after, goal),
        flux: old.iter().any(Document::is_of_flux),
    }
}

/// The values of the user that change.
fn changed_values(before: &Revision, after: &Revision) -> Vec<Difference> {
    let map = |values: &Value| match values {
        Value::Object(_) => values.clone(),
        _ => Value::Object(serde_json::Map::new()),
    };
    differences(&map(&before.values), &map(&after.values))
}

/// What the chart of `after` runs for `goal`, in the order of `helm`: before, then after.
fn hooks(after: &Revision, goal: ChangeGoal) -> Vec<ChangeHook> {
    let (pre, post) = match goal {
        ChangeGoal::Upgrade => ("pre-upgrade", "post-upgrade"),
        ChangeGoal::Rollback { .. } => ("pre-rollback", "post-rollback"),
    };
    let at = |event: &'static str, before: bool| {
        after
            .hooks
            .iter()
            .filter(move |hook| hook.events.iter().any(|known| known == event))
            .map(move |hook| ChangeHook {
                kind: display_safe(&hook.kind).into_owned(),
                name: display_safe(&hook.name).into_owned(),
                before,
            })
    };
    at(pre, true).chain(at(post, false)).collect()
}

/// Cuts `list` at `most`; returns how many are left out.
fn cut<T>(list: &mut Vec<T>, most: usize) -> u32 {
    let more = list.len().saturating_sub(most);
    list.truncate(most);
    u32::try_from(more).unwrap_or(u32::MAX)
}

/// What makes two objects the same one: the group, not the version, which a chart moves.
type Id<'a> = (&'a str, &'a str, Option<&'a str>, &'a str);

/// One object of a manifest.
struct Document<'a> {
    object: ReleaseObject,
    /// `None`: its YAML is not read; only its text is compared.
    value: Option<Value>,
    text: &'a str,
}

/// The objects of `manifest`, those of a `List` one by one, as `kubectl` applies them.
fn documents<'a>(manifest: &'a str, namespace: &str) -> Vec<Document<'a>> {
    let mut found = Vec::new();
    for text in split(manifest) {
        match parse_manifest(text) {
            Ok(Value::Null) => {}
            Ok(value) => add(&mut found, value, text, namespace),
            Err(_) => found.extend(objects_of(text).into_iter().map(|object| Document {
                object,
                value: None,
                text,
            })),
        }
    }
    found
}

fn add<'a>(found: &mut Vec<Document<'a>>, value: Value, text: &'a str, namespace: &str) {
    let word = |pointer: &str| {
        value
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(|word| display_safe(word).into_owned())
    };
    let kind = word("/kind").unwrap_or_default();
    if kind.ends_with("List")
        && let Some(Value::Array(items)) = value.get("items")
    {
        for item in items {
            add(found, item.clone(), text, namespace);
        }
        return;
    }
    let object = ReleaseObject {
        api_version: word("/apiVersion").unwrap_or_default(),
        kind,
        // Written or not, it is the one of the release.
        namespace: word("/metadata/namespace").filter(|written| written != namespace),
        name: word("/metadata/name").unwrap_or_default(),
    };
    found.push(Document {
        object,
        value: Some(value),
        text,
    });
}

/// The YAML documents of a manifest: Helm writes `---` at the start of a line between them.
fn split(manifest: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut at) = (0, 0);
    for line in manifest.split_inclusive('\n') {
        if line.starts_with("---") {
            parts.push(&manifest[start..at]);
            start = at + line.len();
        }
        at += line.len();
    }
    parts.push(&manifest[start..]);
    parts.retain(|part| !part.trim().is_empty());
    parts
}

impl Document<'_> {
    fn id(&self) -> Id<'_> {
        let group = self.object.api_version.split_once('/');
        (
            group.map_or("", |(group, _)| group),
            &self.object.kind,
            self.object.namespace.as_deref(),
            &self.object.name,
        )
    }

    fn is_secret(&self) -> bool {
        self.object.kind == "Secret" && self.object.api_version == "v1"
    }

    fn is_of_flux(&self) -> bool {
        self.value.as_ref().is_some_and(|value| {
            value
                .pointer("/metadata/labels")
                .is_some_and(|labels| labels.get(FLUX_LABEL).is_some())
        })
    }

    fn change(&self, kind: EditChangeKind) -> ObjectChange {
        ObjectChange {
            object: self.object.clone(),
            kind,
            fields: Vec::new(),
            more_fields: 0,
        }
    }

    /// What changes from `before`, the same object; `None`: nothing.
    fn changed_from(&self, before: &Document<'_>, hidden: &Hidden) -> Option<ObjectChange> {
        let (Some(old), Some(new)) = (&before.value, &self.value) else {
            return (before.text != self.text).then(|| self.change(EditChangeKind::Changed));
        };
        let changes = differences(old, new);
        if changes.is_empty() {
            return None;
        }
        let (mut fields, more_fields) = hidden.shown(&changes);
        if self.is_secret() {
            for field in fields.iter_mut().filter(|field| is_data(&field.path)) {
                mask(field);
            }
        }
        Some(ObjectChange {
            fields,
            more_fields,
            ..self.change(EditChangeKind::Changed)
        })
    }
}

/// Whether `path` is in the values of a Secret.
fn is_data(path: &str) -> bool {
    let first = path.split(['.', '[']).next();
    first == Some("data") || first == Some("stringData")
}

fn mask(change: &mut EditChange) {
    change.before = None;
    change.after = None;
    change.masked = true;
}

/// The texts of the Secrets of a release, which no change shows.
#[derive(Default)]
struct Hidden {
    texts: BTreeSet<String>,
    /// A Secret was not read: every value is hidden.
    all: bool,
}

impl Hidden {
    fn learn(&mut self, document: &Document<'_>) {
        // A text that is not read may still be the one of a Secret.
        let Some(value) = &document.value else {
            self.all |= document.object.kind == "Secret";
            return;
        };
        if !document.is_secret() {
            return;
        }
        for (field, encoded) in [("data", true), ("stringData", false)] {
            let entries = value.get(field).and_then(Value::as_object);
            for text in entries.into_iter().flat_map(|entries| entries.values()) {
                let Some(text) = text_of(text) else {
                    continue;
                };
                if encoded
                    && let Ok(bytes) = STANDARD.decode(text.trim())
                    && let Ok(decoded) = String::from_utf8(bytes)
                {
                    self.add(&decoded);
                }
                self.add(&text);
            }
        }
    }

    fn add(&mut self, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            self.texts.insert(text.to_string());
        }
    }

    /// `changes` as the screen shows them, and how many are left out.
    fn shown(&self, changes: &[Difference]) -> (Vec<EditChange>, u32) {
        let shown = changes
            .iter()
            .take(MAX_EDIT_CHANGES)
            .map(|change| {
                let mut shown = change.shown();
                if [&change.before, &change.after]
                    .into_iter()
                    .flatten()
                    .any(|value| self.holds(value))
                {
                    mask(&mut shown);
                }
                shown
            })
            .collect();
        let more = changes.len().saturating_sub(MAX_EDIT_CHANGES);
        (shown, u32::try_from(more).unwrap_or(u32::MAX))
    }

    /// Whether `value`, or something in it, repeats the text of a Secret.
    fn holds(&self, value: &Value) -> bool {
        match value {
            _ if self.all => true,
            Value::Array(items) => items.iter().any(|item| self.holds(item)),
            Value::Object(map) => map.values().any(|item| self.holds(item)),
            Value::String(text) => self.repeats(text.trim(), MIN_PART),
            Value::Number(number) => self.repeats(&number.to_string(), MIN_NUMBER_PART),
            Value::Null | Value::Bool(_) => false,
        }
    }

    fn repeats(&self, text: &str, min_part: usize) -> bool {
        self.texts.contains(text)
            || self.texts.iter().any(|secret| {
                text.len() >= min_part && secret.contains(text)
                    || secret.len() >= MIN_PART && text.contains(secret.as_str())
            })
    }
}

/// The text of a scalar.
fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
