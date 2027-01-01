//! The edit of one object from its YAML tab: the draft, its JSON merge patch, and the
//! two `PATCH` requests (the dry run, then the one confirmed in the popup).
//!
//! # Use
//!
//! 1. The YAML tab is read with [`crate::yaml::yaml_tab_with_base`] (or
//!    [`crate::secret_values::read_secret_yaml`] for a Secret): the host keeps the
//!    [`EditBase`] (the object read, without what the tab never shows) beside the text
//!    it sends to the UI. The base never leaves the host: not the UI, not the store, not
//!    a log.
//! 2. [`plan_edit`] compares the edited text with the text the tab showed and gives the
//!    [`EditPlan`]: the merge patch and the changed paths for the popup, or an
//!    [`EditRefusal`] (nothing is sent).
//! 3. [`send_edit`] sends the patch once as a dry run, then once for real after the
//!    confirmation ([`EditRequest`]).
//!
//! # Rules of the patch
//!
//! - **The draft** is parsed with serde-saphyr (duplicate keys refused); it must be one
//!   YAML mapping and at most [`kd_api::edit::MAX_DRAFT_BYTES`]. A parse error gives its
//!   line and column only: the parser's message can quote the draft.
//! - **The identity stays**: `apiVersion`, `kind`, `metadata.name`,
//!   `metadata.namespace`, `metadata.uid` and `metadata.resourceVersion` must be the
//!   ones shown, present or absent alike (`edit.identity_changed`, with the path). The
//!   resourceVersion ties the draft to the read it started from: a draft of an older
//!   read is refused, never compared with a newer one.
//! - **The patch** is the JSON merge patch (RFC 7386) between the object as shown (the
//!   tab text read back) and the draft: a changed or added key carries its new value, a
//!   removed key `null`, a mapping only its changed keys, a list its whole new value (the
//!   popup still goes down into it, as [`crate::rollout`] compares two templates).
//!   What the tab never shows (`managedFields`, the annotations outside the allowlist,
//!   the `stringData` of a Secret) is in neither, so the patch never touches it; removing
//!   `metadata.annotations` sends `null` for each annotation shown, never for the whole
//!   mapping.
//! - **Nothing is written from a cleaned copy**: the tab shows every string
//!   display-safe ([`kd_api::text::display_safe`]). When a value the draft changes (a
//!   string, a list, any value it replaces whole), or a key it changes or removes,
//!   differs between the tab and the object read, the edit is refused
//!   (`edit.lossy_list`, with the path): the patch would write the cleaned copy and
//!   lose the characters the tab removed (a CR, an escape, a bidi mark).
//! - **The lock**: the patch always carries `metadata.uid` and
//!   `metadata.resourceVersion` of the object read, so the API server refuses it with a
//!   409 when the object changed or was replaced since it was read.
//! - **No change** is `edit.no_change`: nothing is sent.
//! - **A Secret**: the paths under `data` and `stringData` are masked in the popup
//!   ([`EditChange::masked`]); the answers of the API server lose their messages
//!   ([`send_edit`]).
//!
//! `Debug` of [`EditBase`], [`EditPlan`] and [`EditRequest`] prints no value of the
//! object: they may hold Secret data.
//!
//! Depends only on [`crate::yaml`], [`crate::live`] and `kd-api`.

mod request;

#[cfg(test)]
mod tests;

use std::fmt;

use kd_api::codes::param;
use kd_api::edit::{
    EditChange, EditChangeKind, MAX_CHANGE_VALUE_CHARS, MAX_DRAFT_BYTES, MAX_EDIT_CHANGES,
};
use kd_api::text::display_safe;
use kd_api::{Code, Kind, Params};
use serde_json::{Map, Value};

use crate::rollout::differences;

pub use self::request::{EDIT_DEADLINE, EditOutcome, EditRequest, send_edit};
/// The parsing of a `Status` answer, shared with the scale and the restart
/// ([`crate::workload`]).
pub(crate) use self::request::{refusal_status, refused_by_a_rule, status_answer};

/// The object a YAML tab showed, as it was read: what the draft is compared with.
///
/// It holds the object without what the tab never shows (see [`crate::yaml`]), its
/// strings as the server sent them (the tab shows them display-safe). `Debug` prints
/// its kind only: a Secret's base holds its data.
#[derive(Clone, PartialEq, Eq)]
pub struct EditBase {
    kind: Kind,
    object: Value,
}

impl fmt::Debug for EditBase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "EditBase({})", self.kind.as_str())
    }
}

impl EditBase {
    /// The base of an object of `kind` already cleaned for the tab.
    pub(crate) fn new(kind: Kind, object: Value) -> Self {
        EditBase { kind, object }
    }

    /// The kind it was read as.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Whether it is a Secret (its key, or the body's own `kind`).
    pub fn is_secret(&self) -> bool {
        self.kind == Kind::Secret
            || self.object.get("kind").and_then(Value::as_str) == Some("Secret")
    }

    fn text_at(&self, pointer: &str) -> Option<&str> {
        self.object
            .pointer(pointer)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    }

    /// `metadata.uid` of the object read.
    pub fn uid(&self) -> Option<&str> {
        self.text_at("/metadata/uid")
    }

    /// `metadata.resourceVersion` of the object read.
    pub fn resource_version(&self) -> Option<&str> {
        self.text_at("/metadata/resourceVersion")
    }

    /// `metadata.name` of the object read.
    pub fn name(&self) -> Option<&str> {
        self.text_at("/metadata/name")
    }

    /// `metadata.namespace` of the object read.
    pub fn namespace(&self) -> Option<&str> {
        self.text_at("/metadata/namespace")
    }

    /// The group and version of its `apiVersion` (`("apps", "v1")`, `("", "v1")`): the
    /// patch goes to the version that was read.
    pub fn group_version(&self) -> Option<(String, String)> {
        let api_version = self.text_at("/apiVersion")?;
        match api_version.split_once('/') {
            Some((group, version)) => Some((group.to_string(), version.to_string())),
            None => Some((String::new(), api_version.to_string())),
        }
    }

    /// The text the YAML tab showed for this base.
    fn shown_text(&self) -> String {
        crate::yaml::tab_text(&self.object).as_str().to_string()
    }
}

/// What an accepted draft gives: the merge patch and the changed paths.
///
/// `Debug` prints the number of changes only: the patch of a Secret holds its data.
#[derive(Clone, PartialEq, Eq)]
pub struct EditPlan {
    /// The JSON merge patch, with `metadata.uid` and `metadata.resourceVersion` of the
    /// object read.
    pub patch: Value,
    /// The changed paths for the popup, in path order, at most
    /// [`MAX_EDIT_CHANGES`]; masked under `data` and `stringData` of a Secret.
    pub changes: Vec<EditChange>,
    /// How many more changed paths there are.
    pub more: u32,
}

impl fmt::Debug for EditPlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "EditPlan({} changes, {} more)",
            self.changes.len(),
            self.more
        )
    }
}

/// Why a draft is refused before anything is sent: a code and its parameters (a line
/// and a column, or a path; never a value of the draft).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditRefusal {
    /// The code (`edit.*`, `detail.too_large`).
    pub code: Code,
    /// Its parameters.
    pub params: Params,
}

impl EditRefusal {
    fn new(code: Code) -> Self {
        EditRefusal {
            code,
            params: Params::new(),
        }
    }

    fn at(code: Code, path: &[String]) -> Self {
        let mut params = Params::new();
        params.insert(param::JSON_PATH.to_string(), display_path(path));
        EditRefusal { code, params }
    }
}

/// The identity paths: the draft keeps them as shown, and the patch leaves them out
/// (it carries the uid and the resourceVersion of the object read).
const IDENTITY: [&[&str]; 6] = [
    &["apiVersion"],
    &["kind"],
    &["metadata", "name"],
    &["metadata", "namespace"],
    &["metadata", "uid"],
    &["metadata", "resourceVersion"],
];

/// The fields of a Secret whose values the popup masks.
const SECRET_VALUE_FIELDS: [&str; 2] = ["data", "stringData"];

/// The longest path shown in the popup, in characters (then "…").
const MAX_PATH_CHARS: usize = 200;

/// Compares `draft` with the text the YAML tab showed for `base` and gives the patch to
/// send, or why nothing may be sent.
pub fn plan_edit(base: &EditBase, draft: &str) -> Result<EditPlan, EditRefusal> {
    if draft.len() > MAX_DRAFT_BYTES {
        return Err(EditRefusal::new(Code::DetailTooLarge));
    }
    let Some(shown) = parse_yaml(&base.shown_text()).ok().and_then(into_map) else {
        return Err(EditRefusal::new(Code::EditNotRead));
    };
    let Value::Object(raw) = &base.object else {
        return Err(EditRefusal::new(Code::EditNotRead));
    };
    let draft = match parse_yaml(draft) {
        Ok(Value::Object(map)) => map,
        Ok(_) => return Err(EditRefusal::new(Code::EditInvalidYaml)),
        Err(refusal) => return Err(refusal),
    };
    check_identity(&shown, &draft)?;
    let mut diff = Diff {
        secret: base.is_secret(),
        changes: Vec::new(),
    };
    let mut path = Vec::new();
    let mut patch = diff.maps(&mut path, &shown, &draft, raw)?;
    if patch.is_empty() {
        return Err(EditRefusal::new(Code::EditNoChange));
    }
    let (Some(uid), Some(resource_version)) = (base.uid(), base.resource_version()) else {
        return Err(EditRefusal::new(Code::EditNotRead));
    };
    let metadata = patch
        .entry("metadata".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(metadata) = metadata {
        metadata.insert("uid".to_string(), Value::from(uid));
        metadata.insert("resourceVersion".to_string(), Value::from(resource_version));
    }
    let mut changes = diff.changes;
    let total = changes.len();
    changes.truncate(MAX_EDIT_CHANGES);
    let more = u32::try_from(total - changes.len()).unwrap_or(u32::MAX);
    Ok(EditPlan {
        patch: Value::Object(patch),
        changes,
        more,
    })
}

/// Parses one YAML document into JSON; a failure gives its line and column only.
fn parse_yaml(text: &str) -> Result<Value, EditRefusal> {
    parse_with(text, serde_saphyr::Options::default())
}

/// Parses one manifest to create, as [`parse_yaml`] does, but with the octal numbers of
/// YAML 1.1 (`0400`), as kubectl reads them.
pub(crate) fn parse_manifest(text: &str) -> Result<Value, EditRefusal> {
    let mut options = serde_saphyr::Options::default();
    options.legacy_octal_numbers = true;
    parse_with(text, options)
}

fn parse_with(text: &str, mut options: serde_saphyr::Options) -> Result<Value, EditRefusal> {
    options.duplicate_keys = serde_saphyr::DuplicateKeyPolicy::Error;
    // The error's message is never read; no snippet of the draft is kept in it.
    options.with_snippet = false;
    serde_saphyr::from_str_with_options::<Value>(text, options).map_err(|error| {
        // Only the location is read: the message of a parse error can quote the text.
        let mut refusal = EditRefusal::new(Code::EditInvalidYaml);
        if let Some(location) = error.location()
            && location.line() > 0
        {
            refusal
                .params
                .insert(param::LINE.to_string(), location.line().to_string());
            if location.column() > 0 {
                refusal
                    .params
                    .insert(param::COLUMN.to_string(), location.column().to_string());
            }
        }
        refusal
    })
}

fn into_map(value: Value) -> Option<Map<String, Value>> {
    match value {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// The value at `path` in `map`.
fn value_at<'v>(map: &'v Map<String, Value>, path: &[&str]) -> Option<&'v Value> {
    let (first, rest) = path.split_first()?;
    rest.iter()
        .try_fold(map.get(*first)?, |value, key| value.get(*key))
}

/// Refuses a draft that changes, adds or removes an identity path.
fn check_identity(
    shown: &Map<String, Value>,
    draft: &Map<String, Value>,
) -> Result<(), EditRefusal> {
    for path in IDENTITY {
        if value_at(shown, path) != value_at(draft, path) {
            let owned: Vec<String> = path.iter().map(|part| (*part).to_string()).collect();
            return Err(EditRefusal::at(Code::EditIdentityChanged, &owned));
        }
    }
    Ok(())
}

/// Whether `path` is an identity path (left out of the patch).
fn is_fixed(path: &[String]) -> bool {
    IDENTITY
        .iter()
        .any(|fixed| fixed.len() == path.len() && fixed.iter().zip(path).all(|(a, b)| a == b))
}

/// The merge patch being built, and its changed paths.
struct Diff {
    secret: bool,
    changes: Vec<EditChange>,
}

impl Diff {
    /// The patch of the mapping at `path`: `shown` as the tab showed it, `draft` as
    /// edited, `raw` as read.
    fn maps(
        &mut self,
        path: &mut Vec<String>,
        shown: &Map<String, Value>,
        draft: &Map<String, Value>,
        raw: &Map<String, Value>,
    ) -> Result<Map<String, Value>, EditRefusal> {
        let mut patch = Map::new();
        for (key, before) in shown {
            path.push(key.clone());
            let entry = self.shown_key(path, key, before, draft.get(key), raw)?;
            path.pop();
            if let Some(value) = entry {
                patch.insert(key.clone(), value);
            }
        }
        for (key, after) in draft {
            if shown.contains_key(key) || after.is_null() {
                continue;
            }
            path.push(key.clone());
            if !is_fixed(path) {
                self.record(path, EditChangeKind::Added, None, Some(after));
                patch.insert(key.clone(), after.clone());
            }
            path.pop();
        }
        Ok(patch)
    }

    /// The patch entry of one key the tab showed (`None`: unchanged).
    fn shown_key(
        &mut self,
        path: &mut Vec<String>,
        key: &str,
        before: &Value,
        after: Option<&Value>,
        raw: &Map<String, Value>,
    ) -> Result<Option<Value>, EditRefusal> {
        if is_fixed(path) || after == Some(before) {
            return Ok(None);
        }
        // The key is written or removed: it must be the key read, not a cleaned copy.
        let Some(raw_value) = raw.get(key) else {
            return Err(EditRefusal::at(Code::EditLossyList, path));
        };
        let after = after.filter(|after| !after.is_null());
        match (before, after) {
            (Value::Object(shown), Some(Value::Object(draft))) => {
                let Value::Object(raw) = raw_value else {
                    return Err(EditRefusal::at(Code::EditLossyList, path));
                };
                let patch = self.maps(path, shown, draft, raw)?;
                Ok((!patch.is_empty()).then_some(Value::Object(patch)))
            }
            (_, None) => {
                self.record(path, EditChangeKind::Removed, Some(before), None);
                if is_annotations(path)
                    && let Value::Object(shown) = before
                {
                    // Annotations outside the allowlist are not shown: never remove the
                    // whole mapping, only the annotations shown.
                    let nulls = shown
                        .keys()
                        .map(|key| (key.clone(), Value::Null))
                        .collect::<Map<String, Value>>();
                    for key in shown.keys() {
                        if !matches!(raw_value, Value::Object(raw) if raw.contains_key(key)) {
                            path.push(key.clone());
                            let refusal = EditRefusal::at(Code::EditLossyList, path);
                            path.pop();
                            return Err(refusal);
                        }
                    }
                    return Ok(Some(Value::Object(nulls)));
                }
                Ok(Some(Value::Null))
            }
            (_, Some(after)) => {
                // The new value replaces the value read whole (a string, a number, a
                // list, or a mapping replaced by another type): refused when the tab
                // showed a cleaned copy of it, whose hidden characters would be lost.
                if raw_value != before {
                    return Err(EditRefusal::at(Code::EditLossyList, path));
                }
                if before.is_array() && after.is_array() && !self.is_masked(path) {
                    self.record_list(path, before, after);
                } else {
                    self.record(path, EditChangeKind::Changed, Some(before), Some(after));
                }
                Ok(Some(after.clone()))
            }
        }
    }

    /// Records what changes inside a list, which the patch writes whole.
    fn record_list(&mut self, path: &[String], before: &Value, after: &Value) {
        let list = display_path(path);
        let inside = differences(before, after);
        self.changes.extend(inside.iter().map(|change| EditChange {
            path: format!("{list}{}", change.path),
            ..change.shown()
        }));
    }

    /// Whether `path` is one of the values of a Secret.
    fn is_masked(&self, path: &[String]) -> bool {
        self.secret
            && path
                .first()
                .is_some_and(|first| SECRET_VALUE_FIELDS.contains(&first.as_str()))
    }

    fn record(
        &mut self,
        path: &[String],
        kind: EditChangeKind,
        before: Option<&Value>,
        after: Option<&Value>,
    ) {
        let masked = self.is_masked(path);
        let (before, after) = if masked {
            (None, None)
        } else {
            change_values(before, after)
        };
        self.changes.push(EditChange {
            path: display_path(path),
            kind,
            before,
            after,
            masked,
        });
    }
}

/// Whether `path` is `metadata.annotations`.
fn is_annotations(path: &[String]) -> bool {
    matches!(path, [metadata, annotations] if metadata == "metadata" && annotations == "annotations")
}

/// A path as the popup shows it: `spec.replicas`, `metadata.labels["app.kubernetes.io/name"]`,
/// display-safe and cut at [`MAX_PATH_CHARS`].
pub(crate) fn display_path(path: &[String]) -> String {
    let mut text = String::new();
    for key in path {
        let safe = display_safe(key);
        let plain = !safe.is_empty()
            && safe
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "_-".contains(character));
        if plain {
            if !text.is_empty() {
                text.push('.');
            }
            text.push_str(&safe);
        } else {
            text.push('[');
            text.push_str(
                &serde_json::to_string(safe.as_ref()).unwrap_or_else(|_| "\"\"".to_string()),
            );
            text.push(']');
        }
    }
    cut(text, MAX_PATH_CHARS)
}

/// One value as the popup shows it: a string as is, anything else in compact JSON;
/// display-safe and cut at [`MAX_CHANGE_VALUE_CHARS`].
pub(crate) fn change_value(value: &Value) -> String {
    cut(value_text(value), MAX_CHANGE_VALUE_CHARS)
}

/// What two long values have in common that is shown before what differs.
const CHARS_BEFORE_A_CHANGE: usize = 40;

/// The two sides of a change as [`change_value`] shows them; in JSON when the type alone
/// changes ("8080" and 8080). When the cut would hide what differs, they start shortly
/// before it.
pub(crate) fn change_values(
    before: Option<&Value>,
    after: Option<&Value>,
) -> (Option<String>, Option<String>) {
    if let (Some(old), Some(new)) = (before, after) {
        let (mut before, mut after) = (value_text(old), value_text(new));
        if before == after {
            let json = |value: &Value| display_safe(&value.to_string()).into_owned();
            (before, after) = (json(old), json(new));
        }
        let same = (before.chars().zip(after.chars()))
            .take_while(|(old, new)| old == new)
            .count();
        let is_cut = |text: &str| text.chars().count() > MAX_CHANGE_VALUE_CHARS;
        if same + CHARS_BEFORE_A_CHANGE > MAX_CHANGE_VALUE_CHARS
            && (is_cut(&before) || is_cut(&after))
            && before != after
        {
            let start = same - CHARS_BEFORE_A_CHANGE;
            let around = |text: String| {
                let rest: String = text.chars().skip(start).collect();
                Some(format!("…{}", cut(rest, MAX_CHANGE_VALUE_CHARS)))
            };
            return (around(before), around(after));
        }
        let whole = |text: String| Some(cut(text, MAX_CHANGE_VALUE_CHARS));
        return (whole(before), whole(after));
    }
    (before.map(change_value), after.map(change_value))
}

fn value_text(value: &Value) -> String {
    let text = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    display_safe(&text).into_owned()
}

/// `text` cut at `max` characters, with "…".
fn cut(text: String, max: usize) -> String {
    if text.chars().count() <= max {
        return text;
    }
    let mut short: String = text.chars().take(max).collect();
    short.push('…');
    short
}
