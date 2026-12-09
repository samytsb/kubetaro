//! Recorded deltas of the tests: a reader ([`parse_deltas`], [`read_deltas`]) and a
//! [`DeltaRecorder`] that writes them. The engine decodes and applies them
//! ([`crate::engine::Engine::replay`]). Tests and the `testkit` feature only.
//!
//! Format: JSON Lines, one [`Delta`] per line, in `seq` order; blank lines are skipped.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Write;
use std::path::Path;

use kd_api::Kind;
use serde::Deserialize;
use serde::de::IgnoredAny;

use super::error::StoreError;
use crate::model::Delta;
use crate::model::meta::is_allowed_annotation;
use crate::model::wire::from_json;

/// Parses recorded deltas. A bad line gives [`StoreError::InvalidPayload`] with its
/// 1-based line number and JSON path.
///
/// The result is sorted by `seq` (a stable sort, so equal `seq` keep the file order).
pub fn parse_deltas(text: &str) -> Result<Vec<Delta>, StoreError> {
    let mut deltas = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        deltas.push(parse_line(line, index + 1)?);
    }
    deltas.sort_by_key(|delta| delta.seq);
    Ok(deltas)
}

/// Reads a recorded deltas file.
pub fn read_deltas(path: &Path) -> Result<Vec<Delta>, StoreError> {
    let text = std::fs::read_to_string(path)?;
    parse_deltas(&text)
}

fn parse_line(line: &str, line_number: usize) -> Result<Delta, StoreError> {
    from_json::<Delta>(line)
        .map_err(|error| StoreError::invalid_payload(line_number, &error.json_path))
}

/// Writes deltas as JSON Lines, the format [`parse_deltas`] reads, to record a stream
/// from a cluster.
///
/// The raw objects are written as received, so the recorder refuses any object that holds
/// a field the core must never store, whatever the
/// `kind` of the delta says:
/// - Secrets and ConfigMaps in any form but `PartialObjectMetadata`, and an object whose
///   own `kind` is not the kind of the delta;
/// - a top-level `data`, `stringData` or `binaryData`;
/// - an annotation outside [`crate::model::meta::ANNOTATION_ALLOWLIST`] (a
///   `last-applied-configuration` copies the whole object);
/// - an env literal `value` in any container of a Pod;
/// - provider settings of a SecretStore (a provider reduced to its name, such as
///   `{"vault": {}}`, is accepted);
/// - an ExternalSecret `spec.target.template`.
///
/// It never rewrites an object: the caller strips such fields before recording. Raw
/// messages (Events, conditions) are written as received and redacted when decoded.
///
/// Its `Debug` form shows only the number of lines written, never the output.
pub struct DeltaRecorder<W: Write> {
    output: W,
    lines_written: usize,
}

impl<W: Write> fmt::Debug for DeltaRecorder<W> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeltaRecorder")
            .field("lines_written", &self.lines_written)
            .finish_non_exhaustive()
    }
}

impl<W: Write> DeltaRecorder<W> {
    /// A recorder writing to `output` (a file, or a `Vec<u8>` in tests).
    pub fn new(output: W) -> Self {
        DeltaRecorder {
            output,
            lines_written: 0,
        }
    }

    /// Writes one delta as one line. A refused delta gives
    /// [`StoreError::InvalidPayload`] with the line it would have had.
    pub fn record(&mut self, delta: &Delta) -> Result<(), StoreError> {
        let line_number = self.lines_written + 1;
        check_recordable(delta, line_number)?;
        serde_json::to_writer(&mut self.output, delta).map_err(std::io::Error::from)?;
        self.output.write_all(b"\n")?;
        self.lines_written = line_number;
        Ok(())
    }

    /// Number of deltas written.
    pub fn len(&self) -> usize {
        self.lines_written
    }

    /// Whether no delta was written yet.
    pub fn is_empty(&self) -> bool {
        self.lines_written == 0
    }

    /// Flushes and gives the output back.
    pub fn finish(mut self) -> Result<W, StoreError> {
        self.output.flush()?;
        Ok(self.output)
    }
}

/// The only fields read to check an object before recording it. Values are skipped with
/// `IgnoredAny` and never allocated; only the kind, annotation keys and provider names
/// are. A missing or `null` field is `None`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordCheck {
    kind: Option<String>,
    metadata: Option<CheckMetadata>,
    data: Option<IgnoredAny>,
    string_data: Option<IgnoredAny>,
    binary_data: Option<IgnoredAny>,
    spec: Option<CheckSpec>,
}

#[derive(Deserialize)]
struct CheckMetadata {
    annotations: Option<BTreeMap<String, IgnoredAny>>,
}

/// The parts of `spec` that can hold a value: Pod containers, the provider of a
/// SecretStore, the target of an ExternalSecret.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckSpec {
    containers: Option<Vec<CheckContainer>>,
    init_containers: Option<Vec<CheckContainer>>,
    ephemeral_containers: Option<Vec<CheckContainer>>,
    /// Provider name to its settings.
    provider: Option<BTreeMap<String, Option<BTreeMap<String, IgnoredAny>>>>,
    target: Option<CheckTarget>,
}

#[derive(Deserialize)]
struct CheckContainer {
    env: Option<Vec<CheckEnv>>,
}

#[derive(Deserialize)]
struct CheckEnv {
    value: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct CheckTarget {
    template: Option<IgnoredAny>,
}

/// Refuses a delta whose raw object holds a field that may not be stored. The error
/// names the line and the JSON path of the first such field.
fn check_recordable(delta: &Delta, line_number: usize) -> Result<(), StoreError> {
    let Some(json) = delta.object_json() else {
        return Ok(());
    };
    let check: RecordCheck = from_json(json).map_err(|error| {
        StoreError::invalid_payload(line_number, &object_path(&error.json_path))
    })?;
    match forbidden_field(delta.kind, &check) {
        Some(json_path) => Err(StoreError::invalid_payload(line_number, &json_path)),
        None => Ok(()),
    }
}

/// A JSON path inside the object, as a path inside the delta line.
fn object_path(json_path: &str) -> String {
    if json_path.is_empty() || json_path == "." {
        "object".to_string()
    } else {
        format!("object.{json_path}")
    }
}

/// The JSON path of the first field that may not be recorded, if any.
fn forbidden_field(delta_kind: Kind, check: &RecordCheck) -> Option<String> {
    if !is_recordable_kind(delta_kind, check.kind.as_deref()) {
        return Some("object.kind".to_string());
    }
    if check.data.is_some() {
        return Some("object.data".to_string());
    }
    if check.string_data.is_some() {
        return Some("object.stringData".to_string());
    }
    if check.binary_data.is_some() {
        return Some("object.binaryData".to_string());
    }
    if has_other_annotation(check.metadata.as_ref()) {
        return Some("object.metadata.annotations".to_string());
    }
    check.spec.as_ref().and_then(forbidden_spec_field)
}

/// Secrets and ConfigMaps only in `PartialObjectMetadata` form; any other object only
/// when its own `kind` (if it has one) is the kind of the delta.
fn is_recordable_kind(delta_kind: Kind, object_kind: Option<&str>) -> bool {
    let metadata_only = matches!(delta_kind, Kind::Secret | Kind::ConfigMap);
    match object_kind {
        Some("PartialObjectMetadata") => true,
        _ if metadata_only => false,
        Some(kind) => kind == delta_kind.as_str(),
        None => true,
    }
}

/// Whether an annotation key is outside the allowlist.
fn has_other_annotation(metadata: Option<&CheckMetadata>) -> bool {
    let Some(annotations) = metadata.and_then(|metadata| metadata.annotations.as_ref()) else {
        return false;
    };
    annotations.keys().any(|key| !is_allowed_annotation(key))
}

/// The JSON path of the first forbidden field of `spec`, if any.
fn forbidden_spec_field(spec: &CheckSpec) -> Option<String> {
    let container_lists = [
        ("containers", &spec.containers),
        ("initContainers", &spec.init_containers),
        ("ephemeralContainers", &spec.ephemeral_containers),
    ];
    for (list_name, containers) in container_lists {
        let Some(containers) = containers else {
            continue;
        };
        if let Some(path) = env_value_path(list_name, containers) {
            return Some(path);
        }
    }
    if let Some(provider) = &spec.provider {
        let configured = provider.iter().find(|(_, settings)| {
            settings
                .as_ref()
                .is_some_and(|settings| !settings.is_empty())
        });
        if let Some((name, _)) = configured {
            return Some(format!("object.spec.provider.{name}"));
        }
    }
    let has_template = spec
        .target
        .as_ref()
        .is_some_and(|target| target.template.is_some());
    has_template.then(|| "object.spec.target.template".to_string())
}

/// The path of the first env literal `value` of a container list, if any.
fn env_value_path(list_name: &str, containers: &[CheckContainer]) -> Option<String> {
    for (container_index, container) in containers.iter().enumerate() {
        let Some(env) = &container.env else {
            continue;
        };
        if let Some(env_index) = env.iter().position(|entry| entry.value.is_some()) {
            return Some(format!(
                "object.spec.{list_name}[{container_index}].env[{env_index}].value"
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::model::DeltaOp;

    use super::*;

    #[test]
    fn blank_lines_are_skipped_and_deltas_sorted_by_seq() {
        let text = "\n{\"seq\":2,\"at_ms\":20,\"kind\":\"Pod\",\"op\":\"heartbeat\"}\n   \n\
                    {\"seq\":1,\"at_ms\":10,\"kind\":\"Pod\",\"op\":\"init_started\"}\n";
        let deltas = parse_deltas(text).unwrap();
        let seqs: Vec<u64> = deltas.iter().map(|delta| delta.seq).collect();
        assert_eq!(seqs, vec![1, 2]);
        assert_eq!(deltas[0].op, DeltaOp::InitStarted);
    }

    #[test]
    fn a_bad_line_reports_its_number_and_path() {
        let text = "{\"seq\":1,\"at_ms\":10,\"kind\":\"Pod\",\"op\":\"heartbeat\"}\n\
                    {\"seq\":2,\"at_ms\":20,\"kind\":\"Pod\",\"op\":\"upsert\"}\n";
        let error = parse_deltas(text).unwrap_err();
        assert!(
            matches!(&error, StoreError::InvalidPayload { line: 2, json_path } if json_path == "op"),
            "{error:?}"
        );
    }
}
