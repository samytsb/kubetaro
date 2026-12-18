//! The read-only YAML of an object, for two readers.
//!
//! - [`yaml_tab_from_json`] turns one object, as the API server sent it in JSON, into
//!   the text of the UI's YAML tab. UI YAML tab only: the assistant never calls it.
//!   [`yaml_tab_with_base`] gives the same text and the [`EditBase`] the host keeps to
//!   check an edit of that text ([`crate::edit`]).
//! - [`object_yaml`] is the assistant's view (and the YAML tab's fallback after a 403
//!   on a Secret, built from the metadata the host holds): a Secret keeps its metadata
//!   only, and a store's provider is redacted.
//!
//! The text is built for display only: it is never stored by the core or the host.
//!
//! The JSON body of the tab is read with the rule of the single metadata sanitizer
//! ([`crate::model::wire`]): what the tab never shows is skipped with
//! [`serde::de::IgnoredAny`] while the body is read, so it is never allocated (an
//! annotation value outside the allowlist, `managedFields`, the `stringData` and
//! `binaryData` of a Secret).
//!
//! # What is removed
//!
//! For both readers:
//!
//! - `metadata.managedFields` (kubectl hides it too);
//! - every annotation outside [`crate::model::meta::ANNOTATION_ALLOWLIST`], key and
//!   value, so that `kubectl.kubernetes.io/last-applied-configuration` never shows (it
//!   may hold a whole Secret).
//!
//! For the YAML tab ([`yaml_tab_from_json`]):
//!
//! - a Secret keeps `metadata`, `data` (in base64, as `kubectl get secret -o yaml`
//!   prints it), `type` and `immutable`; `stringData` (write-only: the API never
//!   returns it) and anything else is skipped. The tab shows what the account may read:
//!   the host reads a Secret in full only for the tab, and on request.
//!
//! For the assistant ([`object_yaml`]):
//!
//! - a Secret keeps `metadata` only: no `data`, `stringData` nor `type`, even for a
//!   full object handed here, and even when the body says `kind: Secret` under another
//!   [`Kind`];
//! - for a SecretStore or ClusterSecretStore, every string and number under
//!   `spec.provider` becomes [`REDACTED`]: the provider configuration may hold literal
//!   secrets in any field (the `fake` provider's `value` and `valueMap`, the `webhook`
//!   provider's `headers` and `body`, inline tokens), so only its keys, booleans and
//!   structure are shown.
//!
//! Every key and string goes through [`kd_api::text::display_safe`] (C0 and C1 controls
//! and bidi controls removed). A string that YAML could read as something else
//! (a number, a boolean, a date, a string with `: ` or ` #`) is written in double
//! quotes, with JSON escapes, which YAML reads the same way.
//!
//! The top level comes in the kubectl order (`apiVersion`, `kind`, `metadata`, `spec`,
//! `data`, `status`), the metadata with its name and namespace first; other keys come
//! in alphabetical order. The same object always gives the same text.
//!
//! Depends only on [`crate::model`] (the annotation allowlist), [`crate::edit`] (the
//! type of its base) and `kd-api`.

use std::fmt;

use kd_api::text::display_safe;
use kd_api::{Kind, YamlText};
use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::edit::EditBase;
use crate::model::meta::is_allowed_annotation;
use crate::model::text::REDACTED;

/// Largest JSON body the YAML tab reads, in bytes (an etcd object is at most about
/// 1.5 MiB; a larger answer is refused with `detail.too_large`).
pub const MAX_YAML_SOURCE_BYTES: usize = 8 * 1024 * 1024;

/// The order of the top-level keys (kubectl order); other keys follow.
const TOP_LEVEL_ORDER: [&str; 8] = [
    "apiVersion",
    "kind",
    "metadata",
    "spec",
    "data",
    "binaryData",
    "type",
    "status",
];

/// The order of the first `metadata` keys; other keys follow.
const METADATA_ORDER: [&str; 6] = [
    "name",
    "namespace",
    "uid",
    "resourceVersion",
    "generation",
    "creationTimestamp",
];

/// Spaces per indentation level.
const INDENT: usize = 2;

/// UI YAML tab only; the assistant uses [`object_yaml`].
///
/// The YAML text of the JSON body `json`, an object of `kind` as the API server sent
/// it; `None` when the body is not valid JSON. What the tab never shows is skipped
/// while the body is read (see the module documentation). A Secret keeps its `data`
/// in base64, and a store its provider as the server sent it.
pub fn yaml_tab_from_json(kind: Kind, json: &str) -> Option<YamlText> {
    let object = read_source(kind, json)?;
    Some(render(kind, &object, Audience::Tab))
}

/// UI YAML tab only, like [`yaml_tab_from_json`]: the same text, and the object it
/// shows as it was read (the strings before [`display_safe`]), which the host keeps to
/// check an edit of that text ([`crate::edit::plan_edit`]). The base never leaves the
/// host.
pub fn yaml_tab_with_base(kind: Kind, json: &str) -> Option<(YamlText, EditBase)> {
    let object = read_source(kind, json)?;
    let shown = clean_object(kind, &object, Audience::Tab);
    let text = tab_text(&shown);
    Some((text, EditBase::new(kind, shown)))
}

/// The YAML text of an object already cleaned for its reader (for an [`EditBase`]: the
/// text its YAML tab showed).
pub(crate) fn tab_text(object: &Value) -> YamlText {
    let mut text = String::new();
    match object {
        Value::Object(map) => write_map(&mut text, map, 0, &TOP_LEVEL_ORDER),
        other => {
            text.push_str(&scalar(other));
            text.push('\n');
        }
    }
    YamlText::new(text)
}

/// Reads the JSON body of an object of `kind`, skipping without allocation what the
/// YAML tab never shows; `None` when the body is not valid JSON.
fn read_source(kind: Kind, json: &str) -> Option<Value> {
    let mut deserializer = serde_json::Deserializer::from_str(json);
    let object = Clean(Rule::Object(kind))
        .deserialize(&mut deserializer)
        .ok()?;
    // Only whitespace may follow the object.
    deserializer.end().ok()?;
    Some(object)
}

/// How one JSON value is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Kept as it is.
    Keep,
    /// The top level of an object of this kind.
    Object(Kind),
    /// `metadata`: no `managedFields`, annotations reduced to the allowlist.
    Metadata,
    /// `metadata.annotations`: the values outside the allowlist are skipped.
    Annotations,
}

impl Rule {
    /// The rule of the value of `key` in a mapping read with `self`; `None` when the
    /// value is skipped without being allocated.
    fn child(self, key: &str) -> Option<Rule> {
        match self {
            Rule::Keep => Some(Rule::Keep),
            // A Secret keeps its metadata, its data (base64), its type and whether it
            // is immutable: never `stringData`, `binaryData` or anything else.
            Rule::Object(Kind::Secret) => match key {
                "metadata" => Some(Rule::Metadata),
                "data" | "type" | "immutable" => Some(Rule::Keep),
                _ => None,
            },
            Rule::Object(_) => Some(match key {
                "metadata" => Rule::Metadata,
                _ => Rule::Keep,
            }),
            Rule::Metadata => match key {
                "managedFields" => None,
                "annotations" => Some(Rule::Annotations),
                _ => Some(Rule::Keep),
            },
            Rule::Annotations => is_allowed_annotation(key).then_some(Rule::Keep),
        }
    }
}

/// Reads one JSON value with its [`Rule`].
#[derive(Debug, Clone, Copy)]
struct Clean(Rule);

impl<'de> DeserializeSeed<'de> for Clean {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        match self.0 {
            Rule::Keep => Value::deserialize(deserializer),
            _ => deserializer.deserialize_any(self),
        }
    }
}

impl Clean {
    /// A string or a number read with this rule.
    fn scalar(self, value: impl FnOnce() -> Value) -> Value {
        match self.0 {
            // Annotations that are not a mapping are not shown.
            Rule::Annotations => Value::Null,
            _ => value(),
        }
    }
}

impl<'de> Visitor<'de> for Clean {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, flag: bool) -> Result<Value, E> {
        Ok(match self.0 {
            Rule::Annotations => Value::Null,
            _ => Value::Bool(flag),
        })
    }

    fn visit_i64<E>(self, number: i64) -> Result<Value, E> {
        Ok(self.scalar(|| Value::from(number)))
    }

    fn visit_u64<E>(self, number: u64) -> Result<Value, E> {
        Ok(self.scalar(|| Value::from(number)))
    }

    fn visit_f64<E>(self, number: f64) -> Result<Value, E> {
        Ok(self.scalar(|| Value::from(number)))
    }

    fn visit_str<E>(self, text: &str) -> Result<Value, E> {
        Ok(self.scalar(|| Value::from(text)))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        if self.0 == Rule::Annotations {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            return Ok(Value::Null);
        }
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(Clean(Rule::Keep))? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut kept = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            match self.0.child(&key) {
                Some(rule) => {
                    let value = map.next_value_seed(Clean(rule))?;
                    kept.insert(key, value);
                }
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(Value::Object(kept))
    }
}

/// The assistant's YAML of `object`, an object of `kind` as the API server sent it,
/// already read: a Secret keeps its metadata only (also a body whose own `kind` is
/// `Secret`, whatever `kind` says), and a store's provider is [`REDACTED`]. The YAML
/// tab's fallback after a 403 on a Secret uses it too (metadata only). Never the full
/// YAML of the tab: that is [`yaml_tab_from_json`].
pub fn object_yaml(kind: Kind, object: &Value) -> YamlText {
    render(kind, object, Audience::Assistant)
}

/// Who reads the YAML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Audience {
    /// The UI's YAML tab: a Secret keeps its data (base64), a store its provider.
    Tab,
    /// The assistant (and the tab's metadata fallback): a Secret keeps its metadata
    /// only, a store's provider is redacted.
    Assistant,
}

/// The YAML text of `object` for `audience`.
fn render(kind: Kind, object: &Value, audience: Audience) -> YamlText {
    tab_text(&clean_object(kind, object, audience))
}

/// The fields of a Secret the YAML tab shows besides `apiVersion`, `kind` and
/// `metadata`.
const SECRET_TAB_FIELDS: [&str; 3] = ["data", "type", "immutable"];

/// The object without what `audience` never sees (see the module documentation).
fn clean_object(kind: Kind, object: &Value, audience: Audience) -> Value {
    let Value::Object(map) = object else {
        return Value::Object(Map::new());
    };
    // A body that says it is a Secret is one, whatever kind it was asked as.
    let is_secret =
        kind == Kind::Secret || map.get("kind").and_then(Value::as_str) == Some("Secret");
    let mut cleaned = if is_secret {
        let mut secret = Map::new();
        secret.insert("apiVersion".to_string(), Value::from("v1"));
        secret.insert("kind".to_string(), Value::from("Secret"));
        if let Some(metadata) = map.get("metadata") {
            secret.insert("metadata".to_string(), metadata.clone());
        }
        if audience == Audience::Tab {
            for field in SECRET_TAB_FIELDS {
                if let Some(value) = map.get(field) {
                    secret.insert(field.to_string(), value.clone());
                }
            }
        }
        secret
    } else {
        map.clone()
    };
    if let Some(Value::Object(metadata)) = cleaned.get_mut("metadata") {
        clean_metadata(metadata);
    }
    if audience == Audience::Assistant
        && matches!(kind, Kind::SecretStore | Kind::ClusterSecretStore)
        && let Some(provider) = cleaned
            .get_mut("spec")
            .and_then(|spec| spec.get_mut("provider"))
    {
        redact_values(provider);
    }
    Value::Object(cleaned)
}

/// Removes `managedFields` and every annotation outside the allowlist.
fn clean_metadata(metadata: &mut Map<String, Value>) {
    metadata.remove("managedFields");
    let drop_annotations = match metadata.get_mut("annotations") {
        Some(Value::Object(annotations)) => {
            annotations.retain(|key, _| is_allowed_annotation(key));
            annotations.is_empty()
        }
        // Annotations that are not a mapping are not shown.
        Some(_) => true,
        None => false,
    };
    if drop_annotations {
        metadata.remove("annotations");
    }
}

/// Replaces every string and number in `node` with [`REDACTED`]; keys, booleans and
/// the structure stay.
fn redact_values(node: &mut Value) {
    match node {
        Value::Object(map) => map.values_mut().for_each(redact_values),
        Value::Array(items) => items.iter_mut().for_each(redact_values),
        Value::String(_) | Value::Number(_) => *node = Value::from(REDACTED),
        Value::Null | Value::Bool(_) => {}
    }
}

/// The keys of `map`: first those of `order` that are present, then the others in
/// alphabetical order.
fn ordered_keys<'m>(map: &'m Map<String, Value>, order: &[&str]) -> Vec<&'m String> {
    let mut keys: Vec<&String> = order
        .iter()
        .filter_map(|wanted| map.get_key_value(*wanted).map(|(key, _)| key))
        .collect();
    let mut others: Vec<&String> = map
        .keys()
        .filter(|key| !order.contains(&key.as_str()))
        .collect();
    others.sort();
    keys.extend(others);
    keys
}

/// Writes a mapping at `indent` spaces, one `key: value` per line.
fn write_map(out: &mut String, map: &Map<String, Value>, indent: usize, order: &[&str]) {
    for key in ordered_keys(map, order) {
        let Some(value) = map.get(key) else {
            continue;
        };
        push_indent(out, indent);
        out.push_str(&string_scalar(key));
        out.push(':');
        let child_order: &[&str] = if indent == 0 && key == "metadata" {
            &METADATA_ORDER
        } else {
            &[]
        };
        write_value_after_key(out, value, indent, child_order);
    }
}

/// Writes the value of a `key:` already written: on the same line for a scalar or an
/// empty collection, on the next lines otherwise.
fn write_value_after_key(out: &mut String, value: &Value, indent: usize, order: &[&str]) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            out.push('\n');
            write_map(out, map, indent + INDENT, order);
        }
        Value::Array(items) if !items.is_empty() => {
            out.push('\n');
            write_list(out, items, indent + INDENT);
        }
        other => {
            out.push(' ');
            out.push_str(&scalar(other));
            out.push('\n');
        }
    }
}

/// Writes a sequence at `indent` spaces, one `- item` per entry; a mapping item starts
/// on the line of its dash.
fn write_list(out: &mut String, items: &[Value], indent: usize) {
    for item in items {
        match item {
            Value::Object(map) if !map.is_empty() => {
                let mut nested = String::new();
                write_map(&mut nested, map, indent + INDENT, &[]);
                push_indent(out, indent);
                out.push_str("- ");
                out.push_str(nested.get(indent + INDENT..).unwrap_or_default());
            }
            Value::Array(inner) if !inner.is_empty() => {
                push_indent(out, indent);
                out.push_str("-\n");
                write_list(out, inner, indent + INDENT);
            }
            other => {
                push_indent(out, indent);
                out.push_str("- ");
                out.push_str(&scalar(other));
                out.push('\n');
            }
        }
    }
}

fn push_indent(out: &mut String, indent: usize) {
    out.extend(std::iter::repeat_n(' ', indent));
}

/// A scalar or an empty collection, on one line.
fn scalar(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => string_scalar(text),
        Value::Array(_) => "[]".to_string(),
        Value::Object(_) => "{}".to_string(),
    }
}

/// A string, cleaned for display, plain when YAML reads it back as the same string and
/// in double quotes otherwise.
fn string_scalar(text: &str) -> String {
    let safe = display_safe(text);
    if is_plain(&safe) {
        return safe.into_owned();
    }
    serde_json::to_string(safe.as_ref()).unwrap_or_else(|_| "\"\"".to_string())
}

/// Whether `text` can be written without quotes: YAML reads it back as this string.
fn is_plain(text: &str) -> bool {
    let Some(first) = text.chars().next() else {
        return false;
    };
    let starts_like_a_number =
        first.is_ascii_digit() || matches!(first, '.' | '+' | '-') && text.len() > 1;
    let reserved = [
        "true", "false", "null", "yes", "no", "on", "off", "y", "n", "~",
    ]
    .iter()
    .any(|word| text.eq_ignore_ascii_case(word));
    let indicator = "-?:,[]{}#&*!|>'\"%@`".contains(first) || first == ' ';
    let allowed = text
        .chars()
        .all(|character| character.is_alphanumeric() || "-_./:@+=,()~ ".contains(character));
    !starts_like_a_number
        && !reserved
        && !indicator
        && allowed
        && !text.ends_with(' ')
        && !text.ends_with(':')
        && !text.contains(": ")
        && !text.contains(" #")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_pod_reads_as_kubectl_writes_it() {
        let pod = json!({
            "kind": "Pod",
            "apiVersion": "v1",
            "status": {"phase": "Running"},
            "metadata": {
                "uid": "1234",
                "name": "api-0",
                "namespace": "payments",
                "creationTimestamp": "2026-11-14T08:00:00Z",
                "labels": {"app": "api"},
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration": "{\"data\":{\"password\":\"aHVudGVyMg==\"}}",
                    "kubernetes.io/description": "the API",
                    "team": "payments",
                },
                "managedFields": [{"manager": "kubectl", "fieldsV1": {"f:data": {}}}],
            },
            "spec": {
                "containers": [
                    {"name": "app", "image": "registry.example/api:1.4.2", "ports": [{"containerPort": 8080}]},
                ],
                "nodeName": "node-1",
                "tolerations": [],
            },
        });
        let text = object_yaml(Kind::Pod, &pod);
        let expected = "\
apiVersion: v1
kind: Pod
metadata:
  name: api-0
  namespace: payments
  uid: \"1234\"
  creationTimestamp: \"2026-11-14T08:00:00Z\"
  annotations:
    kubernetes.io/description: the API
  labels:
    app: api
spec:
  containers:
    - image: registry.example/api:1.4.2
      name: app
      ports:
        - containerPort: 8080
  nodeName: node-1
  tolerations: []
status:
  phase: Running
";
        assert_eq!(text.as_str(), expected);
        assert!(!text.as_str().contains("last-applied"));
        assert!(!text.as_str().contains("managedFields"));
        assert!(!text.as_str().contains("aHVudGVyMg"));
    }

    #[test]
    fn a_secret_keeps_its_metadata_only() {
        let secret = json!({
            "kind": "Secret",
            "apiVersion": "v1",
            "metadata": {"name": "db-credentials", "namespace": "payments"},
            "type": "Opaque",
            "data": {"password": "aHVudGVyMg=="},
            "stringData": {"token": "plain"},
        });
        let text = object_yaml(Kind::Secret, &secret);
        assert_eq!(
            text.as_str(),
            "apiVersion: v1\nkind: Secret\nmetadata:\n  name: db-credentials\n  namespace: payments\n"
        );
        // A metadata-only body gives the same text.
        let partial = json!({
            "kind": "PartialObjectMetadata",
            "apiVersion": "meta.k8s.io/v1",
            "metadata": {"name": "db-credentials", "namespace": "payments"},
        });
        assert_eq!(object_yaml(Kind::Secret, &partial), text);
    }

    /// A store whose provider holds the witness in every field that can carry a
    /// literal secret.
    fn store_with_witnesses(kind: &str) -> Value {
        json!({
            "kind": kind,
            "apiVersion": "external-secrets.io/v1",
            "metadata": {"name": "store", "namespace": "payments"},
            "spec": {
                "refreshInterval": 60,
                "provider": {
                    "fake": {"data": [
                        {"key": "db", "value": "kd-witness-value", "version": "v1"},
                        {"key": "map", "valueMap": {"password": "kd-witness-value-map", "name": "kd-witness-map-name"}},
                    ]},
                    "webhook": {
                        "url": "https://hooks.example/kd-witness-url",
                        "headers": {"Authorization": "Bearer kd-witness-header"},
                        "body": "{\"token\":\"kd-witness-body\"}",
                        "timeout": 5,
                        "insecure": false,
                    },
                },
            },
        })
    }

    const STORE_WITNESSES: [&str; 6] = [
        "kd-witness-value",
        "kd-witness-value-map",
        "kd-witness-map-name",
        "kd-witness-url",
        "kd-witness-header",
        "kd-witness-body",
    ];

    #[test]
    fn every_store_provider_value_is_redacted() {
        // The assistant's view: `object_yaml`.
        for (kind, name) in [
            (Kind::SecretStore, "SecretStore"),
            (Kind::ClusterSecretStore, "ClusterSecretStore"),
        ] {
            let store = store_with_witnesses(name);
            let text = object_yaml(kind, &store);
            let text = text.as_str();
            for witness in STORE_WITNESSES {
                assert!(!text.contains(witness), "{witness} in {text}");
            }
            // The keys, booleans and structure stay; the rest of the spec too.
            assert!(text.contains("- key: \"[redacted]\""), "{text}");
            assert!(text.contains("valueMap:\n"), "{text}");
            assert!(text.contains("Authorization: \"[redacted]\""), "{text}");
            assert!(text.contains("body: \"[redacted]\""), "{text}");
            assert!(text.contains("insecure: false"), "{text}");
            assert!(text.contains("refreshInterval: 60"), "{text}");
        }
        // Another kind keeps its spec as it is.
        let other = object_yaml(Kind::ConfigMap, &store_with_witnesses("ConfigMap"));
        assert!(other.as_str().contains("kd-witness-header"));
    }

    #[test]
    fn the_tab_shows_the_data_of_a_secret_and_the_provider_of_a_store() {
        let value = STANDARD_BASE64_WITNESS;
        let secret = json!({
            "kind": "Secret",
            "apiVersion": "v1",
            "metadata": {
                "name": "db-credentials",
                "namespace": "payments",
                "resourceVersion": "42",
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration": "{\"stringData\":{\"token\":\"kd-witness-last-applied\"}}",
                },
                "managedFields": [{"manager": "kd-witness-manager", "fieldsV1": {"f:data": {"f:password": {}}}}],
            },
            "type": "Opaque",
            "immutable": true,
            "data": {"password": value},
            "stringData": {"token": "kd-witness-string-data"},
            "binaryData": {"blob": "kd-witness-binary-data"},
        });
        let text = yaml_tab_from_json(Kind::Secret, &secret.to_string())
            .unwrap_or_else(|| YamlText::new(String::new()));
        let expected = format!(
            "\
apiVersion: v1
kind: Secret
metadata:
  name: db-credentials
  namespace: payments
  resourceVersion: \"42\"
data:
  password: {value}
type: Opaque
immutable: true
"
        );
        assert_eq!(text.as_str(), expected);
        for witness in [
            "kd-witness-last-applied",
            "kd-witness-manager",
            "kd-witness-string-data",
            "kd-witness-binary-data",
        ] {
            assert!(!text.as_str().contains(witness), "{witness}");
        }
        // What the tab never shows is never read into the source.
        let source = read_source(Kind::Secret, &secret.to_string()).unwrap_or_default();
        let source = source.to_string();
        for witness in [
            "kd-witness-string-data",
            "kd-witness-binary-data",
            "kd-witness-manager",
        ] {
            assert!(!source.contains(witness), "{witness} in {source}");
        }
        // A store's provider is shown as the server sent it.
        for (kind, name) in [
            (Kind::SecretStore, "SecretStore"),
            (Kind::ClusterSecretStore, "ClusterSecretStore"),
        ] {
            let store = store_with_witnesses(name);
            let text = yaml_tab_from_json(kind, &store.to_string())
                .unwrap_or_else(|| YamlText::new(String::new()));
            for witness in STORE_WITNESSES {
                assert!(text.as_str().contains(witness), "{witness}");
            }
            assert!(!text.as_str().contains("[redacted]"));
        }
    }

    /// `base64("kd-witness-secret-value")`.
    const STANDARD_BASE64_WITNESS: &str = "a2Qtd2l0bmVzcy1zZWNyZXQtdmFsdWU=";

    #[test]
    fn the_assistant_yaml_drops_the_data_of_any_secret_body() {
        let secret = json!({
            "kind": "Secret",
            "apiVersion": "v1",
            "metadata": {
                "name": "db",
                "namespace": "payments",
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration": "{\"data\":{\"password\":\"kd-witness-last-applied\"}}",
                },
            },
            "type": "Opaque",
            "data": {"password": STANDARD_BASE64_WITNESS},
            "stringData": {"password": "kd-witness-string-data"},
        });
        // Whatever kind it is handed as, a body that says Secret keeps its metadata.
        for kind in [
            Kind::Secret,
            Kind::ConfigMap,
            Kind::Pod,
            Kind::Resource(kd_api::ResourceId::of("", "secrets")),
        ] {
            let text = object_yaml(kind, &secret);
            assert_eq!(
                text.as_str(),
                "apiVersion: v1\nkind: Secret\nmetadata:\n  name: db\n  namespace: payments\n",
                "{kind:?}"
            );
            for witness in [
                STANDARD_BASE64_WITNESS,
                "kd-witness-last-applied",
                "kd-witness-string-data",
                "Opaque",
            ] {
                assert!(!text.as_str().contains(witness), "{kind:?}: {witness}");
            }
        }
    }

    #[test]
    fn what_the_tab_never_shows_is_skipped_while_reading() {
        let witness = "kd-witness-last-applied";
        // A Secret created with `kubectl apply`: its last applied configuration holds
        // the whole Secret.
        let full = json!({
            "kind": "Secret",
            "apiVersion": "v1",
            "metadata": {
                "name": "db-credentials",
                "namespace": "payments",
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration": format!("{{\"data\":{{\"password\":\"{witness}\"}}}}"),
                    "kubernetes.io/description": "credentials",
                },
                "managedFields": [{"manager": witness, "fieldsV1": {"f:data": {"f:password": {}}}}],
            },
            "data": {"password": STANDARD_BASE64_WITNESS},
            "stringData": {"password": witness},
            "binaryData": {"blob": witness},
        });
        let json = full.to_string();
        let source = read_source(Kind::Secret, &json).unwrap_or_default();
        // The data is kept (base64, as sent); stringData, managedFields and the
        // annotations outside the allowlist are never read.
        assert_eq!(
            source,
            json!({
                "metadata": {
                    "name": "db-credentials",
                    "namespace": "payments",
                    "annotations": {"kubernetes.io/description": "credentials"},
                },
                "data": {"password": STANDARD_BASE64_WITNESS},
            })
        );
        let text =
            yaml_tab_from_json(Kind::Secret, &json).unwrap_or_else(|| YamlText::new(String::new()));
        assert!(!text.as_str().contains(witness));
        assert!(text.as_str().contains(STANDARD_BASE64_WITNESS));
        assert!(
            text.as_str()
                .contains("kubernetes.io/description: credentials")
        );
        // The same rule for any other kind.
        let mut pod = full.clone();
        pod["kind"] = json!("Pod");
        let source = read_source(Kind::Pod, &pod.to_string()).unwrap_or_default();
        let metadata = source.get("metadata").cloned().unwrap_or_default();
        assert!(!metadata.to_string().contains(witness), "{metadata}");
        assert!(metadata.get("managedFields").is_none());
        // Annotations that are not a mapping are not shown.
        let odd = json!({"metadata": {"name": "x", "annotations": witness}});
        let text = yaml_tab_from_json(Kind::Pod, &odd.to_string())
            .unwrap_or_else(|| YamlText::new(String::new()));
        assert_eq!(text.as_str(), "metadata:\n  name: x\n");
        // A body that is not JSON, or JSON followed by something else, is refused.
        assert!(yaml_tab_from_json(Kind::Pod, "{").is_none());
        assert!(yaml_tab_from_json(Kind::Pod, "{} {}").is_none());
    }

    #[test]
    fn strings_that_yaml_would_misread_are_quoted() {
        let object = json!({
            "a": "true", "b": "12:30", "c": "1h", "d": "a: b", "e": "x #y", "f": "",
            "g": "multi\nline", "h": "-dash", "i": "plain text", "j": "\u{202e}evil\u{1b}[2J",
            "k": null, "l": 3, "m": false, "nested": [["x"]], "o": {}, "y": "n",
        });
        let text = object_yaml(Kind::ConfigMap, &object);
        let expected = "\
a: \"true\"
b: \"12:30\"
c: \"1h\"
d: \"a: b\"
e: \"x #y\"
f: \"\"
g: \"multi\\nline\"
h: \"-dash\"
i: plain text
j: \"evil[2J\"
k: null
l: 3
m: false
nested:
  -
    - x
o: {}
\"y\": \"n\"
";
        assert_eq!(text.as_str(), expected);
    }
}
