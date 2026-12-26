//! The creation of objects from a text of YAML manifests: the reading of the text, and the
//! `POST` requests (a dry run, then the one confirmed in the popup).
//!
//! # The text
//!
//! - **Documents** are separated by a line that starts with `---` (or `...`): such a line is
//!   a mark of YAML wherever it stands, even in a block of text. A document that is empty or
//!   holds comments only is skipped. Each one keeps the line it starts at, so that an error
//!   names the line of the whole text.
//! - Each document is read like the draft of an edit (duplicate keys refused, a parse error
//!   gives its line and column only), with the octal numbers of YAML 1.1, as kubectl reads
//!   them: `defaultMode: 0400` is a mode, not four hundred.
//! - **A list** (`kind: List`, or any `…List` with `items`) stands for its items.
//! - A manifest has an `apiVersion`, a `kind`, and a `metadata.name` or a
//!   `metadata.generateName`; anything else is `create.not_an_object`.
//! - What the server alone writes in `metadata` ([`SERVER_FIELDS`]) is left out: the YAML of
//!   an object that was read can be created again under another name.
//!
//! `Debug` of [`Manifest`] prints no value: it may hold the data of a Secret.
//!
//! Depends only on [`crate::edit`], [`crate::live`] and `kd-api`.

mod request;

#[cfg(test)]
mod tests;

use std::fmt;

use kd_api::codes::param;
use kd_api::create::MAX_CREATE_OBJECTS;
use kd_api::edit::MAX_DRAFT_BYTES;
use kd_api::{Code, Params};
use serde_json::{Map, Value};

pub use self::request::{CREATE_DEADLINE, CreateOutcome, CreateRequest, send_create};

/// The fields of `metadata` the server writes: they mean nothing in a new object, and it
/// refuses some of them.
pub const SERVER_FIELDS: [&str; 6] = [
    "uid",
    "resourceVersion",
    "creationTimestamp",
    "generation",
    "managedFields",
    "selfLink",
];

/// One object of the text.
#[derive(Clone, PartialEq, Eq)]
pub struct Manifest {
    /// The line its document starts at, from 1 (its first line with something on it).
    pub line: u32,
    /// The group of its `apiVersion`, empty for the core group.
    pub group: String,
    /// The version of its `apiVersion`.
    pub version: String,
    /// Its `kind`.
    pub kind_name: String,
    /// Its `metadata.namespace`.
    pub namespace: Option<String>,
    /// Its `metadata.name`, or its `metadata.generateName`.
    pub name: String,
    /// The name is a `generateName`.
    pub generated: bool,
    /// The whole object, to send.
    pub object: Value,
}

impl fmt::Debug for Manifest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Manifest")
            .field("line", &self.line)
            .field("group", &self.group)
            .field("version", &self.version)
            .field("kind_name", &self.kind_name)
            .field("namespace", &self.namespace)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Why a document is not an object to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestRefusal {
    /// The line of the text, from 1.
    pub line: Option<u32>,
    /// The code (`create.*`, `edit.invalid_yaml`, `detail.too_large`).
    pub code: Code,
    /// Its parameters: never a value of the text.
    pub params: Params,
}

impl ManifestRefusal {
    fn new(line: Option<u32>, code: Code) -> Self {
        ManifestRefusal {
            line,
            code,
            params: Params::new(),
        }
    }
}

/// Reads every manifest of `text`, in order, or says every reason why it cannot.
pub fn read_manifests(text: &str) -> Result<Vec<Manifest>, Vec<ManifestRefusal>> {
    if text.len() > MAX_DRAFT_BYTES {
        return Err(vec![ManifestRefusal::new(None, Code::DetailTooLarge)]);
    }
    let mut manifests = Vec::new();
    let mut refusals = Vec::new();
    for document in documents(text) {
        match crate::edit::parse_manifest(&document.text) {
            // `--- null`, or a document of tags only: nothing to create.
            Ok(Value::Null) => {}
            Ok(value) => read_object(value, document.line, &mut manifests, &mut refusals),
            Err(refusal) => {
                let mut refusal = ManifestRefusal {
                    line: None,
                    code: refusal.code,
                    params: refusal.params,
                };
                // The parser counts from the start of the document: the user reads the
                // whole text.
                let at = refusal
                    .params
                    .get(param::LINE)
                    .and_then(|line| line.parse::<u32>().ok())
                    .map(|line| document.offset + line);
                if let Some(at) = at {
                    refusal
                        .params
                        .insert(param::LINE.to_string(), at.to_string());
                }
                refusal.line = at.or(Some(document.line));
                refusals.push(refusal);
            }
        }
        if manifests.len() > MAX_CREATE_OBJECTS {
            let mut refusal = ManifestRefusal::new(None, Code::CreateTooMany);
            refusal
                .params
                .insert(param::COUNT.to_string(), MAX_CREATE_OBJECTS.to_string());
            return Err(vec![refusal]);
        }
    }
    if !refusals.is_empty() {
        return Err(refusals);
    }
    if manifests.is_empty() {
        return Err(vec![ManifestRefusal::new(None, Code::CreateEmpty)]);
    }
    Ok(manifests)
}

/// One document of the text.
struct Document {
    /// The lines of the text before its first line.
    offset: u32,
    /// Its first line that holds something, from 1.
    line: u32,
    text: String,
}

/// The documents of `text` that hold something.
fn documents(text: &str) -> Vec<Document> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut documents = Vec::new();
    let mut current = Document {
        offset: 0,
        line: 0,
        text: String::new(),
    };
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        let mut line = line;
        let opened;
        if let Some(rest) = after_mark(line, "---").or_else(|| after_mark(line, "...")) {
            let ended = std::mem::replace(
                &mut current,
                Document {
                    offset: index,
                    line: 0,
                    text: String::new(),
                },
            );
            documents.push(ended);
            // What follows the mark on its line belongs to the document, at its column.
            opened = format!("   {rest}");
            line = &opened;
        }
        if current.line == 0 && holds_something(line) {
            current.line = index.saturating_add(1);
        }
        current.text.push_str(line);
    }
    documents.push(current);
    documents.retain(|document| document.line != 0);
    documents
}

/// What follows `mark` when `line` starts with it as a mark of YAML: alone, or before a
/// blank.
pub(crate) fn after_mark<'l>(line: &'l str, mark: &str) -> Option<&'l str> {
    line.strip_prefix(mark)
        .filter(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '\r', '\n']))
}

/// Whether a line is more than blanks, a comment or a directive of YAML (`%YAML 1.2`).
pub(crate) fn holds_something(line: &str) -> bool {
    let trimmed = line.trim();
    !(trimmed.is_empty() || trimmed.starts_with('#') || line.starts_with('%'))
}

/// Adds the object `value`, or the items of a list, or why it is not one.
fn read_object(
    value: Value,
    line: u32,
    manifests: &mut Vec<Manifest>,
    refusals: &mut Vec<ManifestRefusal>,
) {
    let not_an_object = || ManifestRefusal::new(Some(line), Code::CreateNotAnObject);
    let Value::Object(mut object) = value else {
        refusals.push(not_an_object());
        return;
    };
    let is_list = text_of(&object, "kind").is_some_and(|kind| kind.ends_with("List"));
    if is_list && let Some(Value::Array(items)) = object.get_mut("items") {
        for item in std::mem::take(items) {
            // A list of lists is not one of Kubernetes.
            if matches!(&item, Value::Object(item) if !item.contains_key("items")) {
                read_object(item, line, manifests, refusals);
            } else {
                refusals.push(not_an_object());
            }
        }
        return;
    }
    match manifest(object, line) {
        Some(manifest) => manifests.push(manifest),
        None => refusals.push(not_an_object()),
    }
}

/// The manifest `object`, `None` without the fields that name it.
fn manifest(mut object: Map<String, Value>, line: u32) -> Option<Manifest> {
    let api_version = text_of(&object, "apiVersion")?.to_string();
    let kind_name = text_of(&object, "kind")?.to_string();
    let Some(Value::Object(metadata)) = object.get_mut("metadata") else {
        return None;
    };
    for field in SERVER_FIELDS {
        metadata.remove(field);
    }
    let (name, generated) = match text_of(metadata, "name") {
        Some(name) => (name.to_string(), false),
        None => (text_of(metadata, "generateName")?.to_string(), true),
    };
    let namespace = text_of(metadata, "namespace").map(str::to_string);
    let (group, version) = match api_version.split_once('/') {
        Some((group, version)) => (group.to_string(), version.to_string()),
        None => (String::new(), api_version),
    };
    Some(Manifest {
        line,
        group,
        version,
        kind_name,
        namespace,
        name,
        generated,
        object: Value::Object(object),
    })
}

/// The text of `field`, when it is one and is not empty.
fn text_of<'m>(map: &'m Map<String, Value>, field: &str) -> Option<&'m str> {
    map.get(field)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}
