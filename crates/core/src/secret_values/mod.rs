//! The full read of one Secret, on the user's request: "Afficher les valeurs" and the
//! YAML tab of its detail.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_api::{Kind, ObjectKey};
//! use kd_core::secret_values::{SecretRead, SecretValuesOutcome, read_secret_values};
//!
//! let key = ObjectKey::namespaced(Kind::Secret, "payments", "db");
//! let Some(read) = SecretRead::of(&key) else { return };
//! match read_secret_values(&*transport, &read).await {
//!     SecretValuesOutcome::Read(values) => { /* the UI only */ let _ = values; }
//!     SecretValuesOutcome::Failed { code, params } => { let _ = (code, params); }
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **One request**: `GET /api/v1/namespaces/{ns}/secrets/{name}`, with the full media
//!   type `application/json` and nothing else. The path is built from the namespace and
//!   the name, both checked as Kubernetes names: never a collection URL (an empty name
//!   would list every Secret of the namespace). This is the only place where the core
//!   reads a whole Secret, and only when the user asks ([`read_secret_values`]) or
//!   opens the YAML tab of a Secret ([`read_secret_yaml`]).
//! - **The body** is read into a zeroizing buffer (at most [`MAX_SECRET_BODY_BYTES`],
//!   sized from `Content-Length`, and grown only by copying into a new buffer and
//!   wiping the old one).
//! - **The values** ([`read_secret_values`]): a hand-written visitor keeps `kind` (it
//!   must be `Secret`), `metadata.name`, `metadata.namespace` (they must be the ones
//!   asked), `metadata.resourceVersion`, and every key of `data`; every other value
//!   (annotations, `last-applied-configuration` included, `stringData`, `type`) is
//!   skipped with [`serde::de::IgnoredAny`], without allocating it. Each base64 value is
//!   decoded into a zeroizing buffer, then held as UTF-8 text, or else as its base64
//!   form labelled [`RevealedEncoding::Base64`], in a [`secrecy::SecretString`]
//!   ([`RevealedValue`]).
//! - **The YAML** ([`read_secret_yaml`]): the same single GET, rendered by
//!   [`crate::yaml::yaml_tab_with_base`] (`data` in base64, as `kubectl get secret -o
//!   yaml` prints it; no `managedFields`, no annotation outside the allowlist, no
//!   `stringData`). A 403 is [`SecretYamlOutcome::Forbidden`]: the caller shows the
//!   metadata it already holds (a second GET would be refused by the same rule).
//! - **Answers**: 403 is `reveal.forbidden` (the host adds the `kubectl auth can-i get
//!   secrets` command and the user); 404 is `reveal.secret_absent`; a body over the cap
//!   is `reveal.too_large`; another media type, another kind, another name or
//!   namespace, or a value that is not base64 is `reveal.invalid_answer`; a transport
//!   failure or another status gives its code, and the deadline `watch.unreachable`.
//!   The parameters are the namespace and the name: never a value.
//! - **Nothing is formatted**: an error met on the way (serde, base64, UTF-8) is mapped
//!   to a code and dropped, never written into a log, a parameter or a panic (a serde
//!   error can hold the string it refused, a base64 error one byte of the value).
//!
//! The values go only to the UI, through the host's events. They never reach an engine
//! state, the store, a log, the diagnostic report or the assistant, whose reads use the
//! metadata GET ([`crate::watch::get_metadata`]) and [`crate::yaml::object_yaml`].
//!
//! Known limits: the TLS and HTTP buffers of the transport, the intermediate JSON tree
//! and the text of the YAML, and the heap of the webview are not wiped.
//!
//! Depends only on [`crate::live`], [`crate::model`] (deltas), [`crate::yaml`] and
//! `kd-api`.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::{HeaderValue, Method, StatusCode, header};
use kd_api::codes::param;
use kd_api::secret_values::{RevealedEncoding, RevealedValue, SecretValue, is_readable};
use kd_api::{Code, Kind, ObjectKey, Params, YamlText};
use secrecy::SecretString;
use serde::Deserialize;
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use zeroize::Zeroizing;

use crate::edit::EditBase;
use crate::live::{ApiRequest, ApiTransport, HasCode, ResourceSpec, code_for_status, params_of};
use crate::model::delta::Delta;
use crate::yaml::yaml_tab_with_base;

/// Largest Secret body read: a Secret holds at most 1 MiB of data, base64 makes it
/// larger, and the metadata comes on top.
pub const MAX_SECRET_BODY_BYTES: usize = 3 * 1024 * 1024;

/// The whole read (request, headers and body) has this deadline (`watch.unreachable`
/// after it).
pub const SECRET_READ_DEADLINE: Duration = Duration::from_secs(30);

/// The one media type asked for (a single `Accept` value).
const JSON_MEDIA_TYPE: &str = "application/json";

/// One Secret to read in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRead {
    /// Namespace of the Secret.
    pub namespace: String,
    /// Name of the Secret.
    pub name: String,
}

impl SecretRead {
    /// The read of `key`; `None` unless it is a Secret whose namespace and name are
    /// Kubernetes names ([`kd_api::secret_values::is_readable`]).
    pub fn of(key: &ObjectKey) -> Option<SecretRead> {
        if !is_readable(key) {
            return None;
        }
        Some(SecretRead {
            namespace: key.namespace.clone()?,
            name: key.name.clone(),
        })
    }

    /// The parameters of every failure: namespace and name.
    pub fn params(&self) -> Params {
        params_of([
            (param::NAMESPACE, Some(self.namespace.clone())),
            (param::NAME, Some(self.name.clone())),
        ])
    }

    /// `GET /api/v1/namespaces/{ns}/secrets/{name}`, `Accept: application/json` only.
    ///
    /// The path is the object path, whose namespace and name are checked again
    /// (non-empty, lower-case DNS characters, not `.` nor `..`):
    /// `protected.invalid_target` otherwise. It is never a collection path.
    fn build(&self) -> Result<ApiRequest, Code> {
        let secrets = ResourceSpec {
            kind: Kind::Secret,
            group: String::new(),
            version: "v1".to_string(),
            plural: "secrets".to_string(),
            namespaced: true,
            metadata_only: false,
        };
        let path = secrets
            .object_path(Some(&self.namespace), &self.name)
            .map_err(|_| Code::ProtectedInvalidTarget)?;
        http::Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::ACCEPT, HeaderValue::from_static(JSON_MEDIA_TYPE))
            .body(Vec::new())
            .map_err(|_| Code::ProtectedInvalidTarget)
    }
}

/// The values of one Secret, sorted by key. `Debug` prints the key names only.
pub struct SecretValues {
    /// `metadata.resourceVersion` of the Secret read.
    pub resource_version: Option<String>,
    /// Every key of `data`, sorted by key.
    pub values: Vec<SecretValue>,
}

impl fmt::Debug for SecretValues {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SecretValues")
            .field("resource_version", &self.resource_version)
            .field(
                "keys",
                &self
                    .values
                    .iter()
                    .map(|pair| pair.key.as_str())
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// What "Afficher les valeurs" gave.
pub enum SecretValuesOutcome {
    /// Every value of the Secret.
    Read(SecretValues),
    /// Why they could not be read.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (namespace and name).
        params: Params,
    },
}

impl fmt::Debug for SecretValuesOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // `SecretValues` prints the key names only.
            SecretValuesOutcome::Read(values) => {
                formatter.debug_tuple("Read").field(values).finish()
            }
            SecretValuesOutcome::Failed { code, params } => formatter
                .debug_struct("Failed")
                .field("code", code)
                .field("params", params)
                .finish(),
        }
    }
}

/// What the full read of a Secret for its YAML tab gave. `Debug` prints the variant
/// and the length of the text only ([`YamlText`], [`EditBase`]).
#[derive(Debug)]
pub enum SecretYamlOutcome {
    /// The YAML, `data` in base64, and the object it shows as it was read (kept by the
    /// host to check an edit of the tab: [`crate::edit`]).
    Ready(YamlText, EditBase),
    /// 403: the caller shows the metadata it already holds, without another GET.
    Forbidden,
    /// 404.
    Absent,
    /// Any other failure.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (namespace and name).
        params: Params,
    },
}

/// "Afficher les valeurs": one GET of the Secret `read`, every key of `data` decoded.
pub async fn read_secret_values(
    transport: &dyn ApiTransport,
    read: &SecretRead,
) -> SecretValuesOutcome {
    let failed = |code: Code| SecretValuesOutcome::Failed {
        code,
        params: read.params(),
    };
    let body = match read_full(transport, read).await {
        Ok(body) => body,
        Err(Refused::Forbidden) => return failed(Code::RevealForbidden),
        Err(Refused::Absent) => return failed(Code::RevealSecretAbsent),
        Err(Refused::Failed(code)) => return failed(code),
    };
    match values_of(&body, read) {
        Ok(values) => SecretValuesOutcome::Read(values),
        Err(code) => failed(code),
    }
}

/// The YAML tab of a Secret: the same single GET, rendered by
/// [`crate::yaml::yaml_tab_with_base`]. The body buffer is wiped when this returns.
pub async fn read_secret_yaml(
    transport: &dyn ApiTransport,
    read: &SecretRead,
) -> SecretYamlOutcome {
    let failed = |code: Code| SecretYamlOutcome::Failed {
        code,
        params: read.params(),
    };
    let body = match read_full(transport, read).await {
        Ok(body) => body,
        Err(Refused::Forbidden) => return SecretYamlOutcome::Forbidden,
        Err(Refused::Absent) => return SecretYamlOutcome::Absent,
        Err(Refused::Failed(code)) => return failed(code),
    };
    if header_of(&body, read).is_err() {
        return failed(Code::RevealInvalidAnswer);
    }
    let Ok(text) = std::str::from_utf8(&body) else {
        return failed(Code::RevealInvalidAnswer);
    };
    match yaml_tab_with_base(Kind::Secret, text) {
        Some((yaml, base)) => SecretYamlOutcome::Ready(yaml, base),
        None => failed(Code::RevealInvalidAnswer),
    }
}

/// The key and `metadata.resourceVersion` of the object of a Secret delta (metadata
/// form); `None` for a delta without an object, of another kind, or whose object has
/// no name or namespace.
pub fn delta_version(delta: &Delta) -> Option<(ObjectKey, Option<String>)> {
    if delta.kind != Kind::Secret {
        return None;
    }
    let object: DeltaObject = serde_json::from_str(delta.object_json()?).ok()?;
    let name = object.metadata.name.filter(|name| !name.is_empty())?;
    let namespace = object
        .metadata
        .namespace
        .filter(|namespace| !namespace.is_empty())
        .or_else(|| delta.namespace.clone())?;
    Some((
        ObjectKey::namespaced(Kind::Secret, &namespace, &name),
        object.metadata.resource_version,
    ))
}

/// The object of a delta: its metadata only (everything else is skipped).
#[derive(Deserialize)]
struct DeltaObject {
    #[serde(default)]
    metadata: DeltaMeta,
}

/// The name, namespace and resource version of a delta object.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeltaMeta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    namespace: Option<String>,
    #[serde(default)]
    resource_version: Option<String>,
}

/// Why the full GET gave no body.
enum Refused {
    /// 403.
    Forbidden,
    /// 404.
    Absent,
    /// Anything else.
    Failed(Code),
}

/// One GET of the Secret in full, with its deadline: the zeroizing body, or a failure.
async fn read_full(
    transport: &dyn ApiTransport,
    read: &SecretRead,
) -> Result<Zeroizing<Vec<u8>>, Refused> {
    match tokio::time::timeout(SECRET_READ_DEADLINE, read_full_unbounded(transport, read)).await {
        Ok(result) => result,
        Err(_) => Err(Refused::Failed(Code::WatchUnreachable)),
    }
}

/// [`read_full`] without its deadline.
async fn read_full_unbounded(
    transport: &dyn ApiTransport,
    read: &SecretRead,
) -> Result<Zeroizing<Vec<u8>>, Refused> {
    let built = read.build().map_err(Refused::Failed)?;
    let response = match transport.send(built).await {
        Ok(response) => response,
        Err(error) => return Err(Refused::Failed(error.code())),
    };
    let status = response.status();
    match status {
        StatusCode::FORBIDDEN => return Err(Refused::Forbidden),
        StatusCode::NOT_FOUND => return Err(Refused::Absent),
        _ if !status.is_success() => {
            return Err(Refused::Failed(
                code_for_status(status).unwrap_or(Code::WatchError),
            ));
        }
        _ => {}
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !is_plain_json(content_type) {
        return Err(Refused::Failed(Code::RevealInvalidAnswer));
    }
    let announced = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<usize>().ok());
    if announced.is_some_and(|length| length > MAX_SECRET_BODY_BYTES) {
        return Err(Refused::Failed(Code::RevealTooLarge));
    }
    let mut body = response.into_body();
    // The whole body, in a buffer wiped when dropped, and never grown in place.
    let mut buffer = BodyBuffer::new(announced);
    while let Some(chunk) = body.next_chunk().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => return Err(Refused::Failed(error.code())),
        };
        if buffer.push(&chunk).is_err() {
            return Err(Refused::Failed(Code::RevealTooLarge));
        }
    }
    drop(body);
    Ok(buffer.into_bytes())
}

/// First size of the body buffer when the answer gives no `Content-Length`.
const FIRST_BODY_CAPACITY: usize = 64 * 1024;

/// The body was larger than [`MAX_SECRET_BODY_BYTES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TooLarge;

/// The body of the Secret, in memory wiped when dropped.
///
/// A `Vec` that grows by itself frees its old memory without wiping it, and that
/// memory holds every value of the Secret. So this buffer never grows in place: it is
/// sized from `Content-Length` when the answer gives it, and when a chunk does not fit,
/// a larger buffer is allocated, the bytes copied into it, and the old one dropped
/// (which wipes it).
struct BodyBuffer {
    bytes: Zeroizing<Vec<u8>>,
}

impl BodyBuffer {
    /// An empty buffer for a body of `announced` bytes (capped at the limit), or of a
    /// first guess when the length is not known.
    fn new(announced: Option<usize>) -> Self {
        let capacity = announced
            .unwrap_or(FIRST_BODY_CAPACITY)
            .min(MAX_SECRET_BODY_BYTES);
        BodyBuffer {
            bytes: Zeroizing::new(Vec::with_capacity(capacity)),
        }
    }

    /// Appends `chunk`; [`TooLarge`] past [`MAX_SECRET_BODY_BYTES`].
    fn push(&mut self, chunk: &[u8]) -> Result<(), TooLarge> {
        let needed = self.bytes.len() + chunk.len();
        if needed > MAX_SECRET_BODY_BYTES {
            return Err(TooLarge);
        }
        if needed > self.bytes.capacity() {
            let capacity = needed
                .max(self.bytes.capacity().saturating_mul(2))
                .min(MAX_SECRET_BODY_BYTES);
            let mut larger: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::with_capacity(capacity));
            larger.extend_from_slice(&self.bytes);
            // The old buffer is wiped as it is dropped here.
            self.bytes = larger;
        }
        // It fits: no reallocation.
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }

    /// The whole body, still wiped when dropped.
    fn into_bytes(self) -> Zeroizing<Vec<u8>> {
        self.bytes
    }

    /// The bytes read so far (tests).
    #[cfg(test)]
    fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The capacity of the memory in use (tests).
    #[cfg(test)]
    fn capacity(&self) -> usize {
        self.bytes.capacity()
    }

    /// Where the memory in use starts (tests).
    #[cfg(test)]
    fn address(&self) -> *const u8 {
        self.bytes.as_ptr()
    }
}

/// Whether the answer is plain JSON (`application/json`, no `as=` parameter: never a
/// metadata or Table form).
fn is_plain_json(content_type: &str) -> bool {
    let mut parts = content_type.split(';');
    let essence = parts.next().unwrap_or_default().trim();
    essence.eq_ignore_ascii_case(JSON_MEDIA_TYPE)
        && parts.all(|part| {
            let name = part.split('=').next().unwrap_or_default().trim();
            !name.eq_ignore_ascii_case("as")
        })
}

/// Every value of the Secret JSON `body`: `reveal.invalid_answer` when the body is not
/// the Secret `read` asked for, or a value is not base64. A `null` or missing `data`
/// gives no values.
fn values_of(body: &[u8], read: &SecretRead) -> Result<SecretValues, Code> {
    let mut deserializer = serde_json::Deserializer::from_slice(body);
    // The error is dropped here: it may hold a piece of the body.
    let fields = SecretSeed { data: true }
        .deserialize(&mut deserializer)
        .map_err(|_| Code::RevealInvalidAnswer)?;
    deserializer.end().map_err(|_| Code::RevealInvalidAnswer)?;
    let resource_version = fields.header.check(read)?;
    let mut values = Vec::with_capacity(fields.data.len());
    for (key, encoded) in fields.data {
        let value = decode_value(&encoded).ok_or(Code::RevealInvalidAnswer)?;
        values.push(SecretValue { key, value });
    }
    Ok(SecretValues {
        resource_version,
        values,
    })
}

/// The `kind`, name and namespace of the Secret JSON `body`, checked against `read`
/// (its `data` is skipped): the resource version, or `reveal.invalid_answer`.
fn header_of(body: &[u8], read: &SecretRead) -> Result<Option<String>, Code> {
    let mut deserializer = serde_json::Deserializer::from_slice(body);
    let fields = SecretSeed { data: false }
        .deserialize(&mut deserializer)
        .map_err(|_| Code::RevealInvalidAnswer)?;
    fields.header.check(read)
}

/// Decodes a base64 value: UTF-8 text, or else the base64 text itself, labelled. Its
/// errors are dropped (a base64 error holds a byte of the value).
fn decode_value(encoded: &str) -> Option<RevealedValue> {
    let estimate = encoded.len() / 4 * 3 + 3;
    let mut decoded: Zeroizing<Vec<u8>> = Zeroizing::new(vec![0; estimate]);
    let length = STANDARD
        .decode_slice(encoded.as_bytes(), &mut decoded)
        .ok()?;
    decoded.truncate(length);
    // `Box<str>` from a `&str` allocates exactly once, with the exact length: no copy
    // is left behind by a reallocation.
    let (encoding, text): (RevealedEncoding, Box<str>) = match std::str::from_utf8(&decoded) {
        Ok(text) => (RevealedEncoding::Text, Box::from(text)),
        Err(_) => (RevealedEncoding::Base64, Box::from(encoded)),
    };
    Some(RevealedValue::new(encoding, SecretString::from(text)))
}

/// What the `kind` field said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KindSeen {
    /// No `kind` field.
    Missing,
    /// `"Secret"`.
    Secret,
    /// Anything else.
    Other,
}

/// The identity of the Secret read: its kind and metadata.
#[derive(Debug)]
struct Header {
    kind: KindSeen,
    name: Option<String>,
    namespace: Option<String>,
    resource_version: Option<String>,
}

impl Header {
    /// The resource version when the body is the Secret `read` asked for, else
    /// `reveal.invalid_answer` (a proxy that answers with another Secret never shows
    /// its values under this name).
    fn check(self, read: &SecretRead) -> Result<Option<String>, Code> {
        let same = self.kind == KindSeen::Secret
            && self.name.as_deref() == Some(read.name.as_str())
            && self.namespace.as_deref() == Some(read.namespace.as_str());
        if same {
            Ok(self.resource_version)
        } else {
            Err(Code::RevealInvalidAnswer)
        }
    }
}

/// The fields kept from the Secret.
struct SecretFields {
    header: Header,
    /// The base64 text of every key of `data`, each wiped when dropped.
    data: BTreeMap<String, Zeroizing<String>>,
}

/// Deserializes a Secret, keeping `kind`, the metadata of [`Header`] and, with `data`,
/// the `data` map; everything else is skipped without being allocated.
struct SecretSeed {
    data: bool,
}

impl<'de> DeserializeSeed<'de> for SecretSeed {
    type Value = SecretFields;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for SecretSeed {
    type Value = SecretFields;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a Secret object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut fields = SecretFields {
            header: Header {
                kind: KindSeen::Missing,
                name: None,
                namespace: None,
                resource_version: None,
            },
            data: BTreeMap::new(),
        };
        while let Some(field) = map.next_key::<TopField>()? {
            match field {
                TopField::Kind => fields.header.kind = map.next_value::<KindValue>()?.0,
                TopField::Metadata => {
                    let metadata = map.next_value_seed(MetadataSeed)?;
                    fields.header.name = metadata.name;
                    fields.header.namespace = metadata.namespace;
                    fields.header.resource_version = metadata.resource_version;
                }
                TopField::Data if self.data => {
                    // A repeated `data`: the last one wins, the earlier values are wiped.
                    fields.data = map.next_value_seed(DataSeed)?;
                }
                TopField::Data | TopField::Other => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(fields)
    }
}

/// A top-level field name, compared without being kept.
enum TopField {
    Kind,
    Metadata,
    Data,
    Other,
}

impl<'de> de::Deserialize<'de> for TopField {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;
        impl Visitor<'_> for FieldVisitor {
            type Value = TopField;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a field name")
            }

            fn visit_str<E: de::Error>(self, name: &str) -> Result<TopField, E> {
                Ok(match name {
                    "kind" => TopField::Kind,
                    "metadata" => TopField::Metadata,
                    "data" => TopField::Data,
                    _ => TopField::Other,
                })
            }
        }
        deserializer.deserialize_identifier(FieldVisitor)
    }
}

/// The `kind` value, compared without being kept.
struct KindValue(KindSeen);

impl<'de> de::Deserialize<'de> for KindValue {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KindVisitor;
        impl Visitor<'_> for KindVisitor {
            type Value = KindValue;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a kind")
            }

            fn visit_str<E: de::Error>(self, kind: &str) -> Result<KindValue, E> {
                Ok(KindValue(if kind == "Secret" {
                    KindSeen::Secret
                } else {
                    KindSeen::Other
                }))
            }
        }
        deserializer.deserialize_str(KindVisitor)
    }
}

/// The metadata kept: name, namespace and resource version (not secret).
struct MetadataFields {
    name: Option<String>,
    namespace: Option<String>,
    resource_version: Option<String>,
}

/// Deserializes `metadata`, keeping [`MetadataFields`]; the annotations
/// (`last-applied-configuration` included), the labels and `managedFields` are skipped
/// without being allocated.
struct MetadataSeed;

impl<'de> DeserializeSeed<'de> for MetadataSeed {
    type Value = MetadataFields;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for MetadataSeed {
    type Value = MetadataFields;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the metadata of a Secret")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut fields = MetadataFields {
            name: None,
            namespace: None,
            resource_version: None,
        };
        while let Some(field) = map.next_key::<MetaField>()? {
            match field {
                MetaField::Name => fields.name = Some(map.next_value::<String>()?),
                MetaField::Namespace => fields.namespace = Some(map.next_value::<String>()?),
                MetaField::ResourceVersion => {
                    fields.resource_version = Some(map.next_value::<String>()?);
                }
                MetaField::Other => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(fields)
    }
}

/// A `metadata` field name, compared without being kept.
enum MetaField {
    Name,
    Namespace,
    ResourceVersion,
    Other,
}

impl<'de> de::Deserialize<'de> for MetaField {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;
        impl Visitor<'_> for FieldVisitor {
            type Value = MetaField;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a field name")
            }

            fn visit_str<E: de::Error>(self, name: &str) -> Result<MetaField, E> {
                Ok(match name {
                    "name" => MetaField::Name,
                    "namespace" => MetaField::Namespace,
                    "resourceVersion" => MetaField::ResourceVersion,
                    _ => MetaField::Other,
                })
            }
        }
        deserializer.deserialize_identifier(FieldVisitor)
    }
}

/// The `data` map: every key, and its base64 text in a buffer wiped when dropped.
struct DataSeed;

impl<'de> DeserializeSeed<'de> for DataSeed {
    type Value = BTreeMap<String, Zeroizing<String>>;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_option(self)
    }
}

impl<'de> Visitor<'de> for DataSeed {
    type Value = BTreeMap<String, Zeroizing<String>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the data map of a Secret")
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(BTreeMap::new())
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(BTreeMap::new())
    }

    fn visit_some<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut values = BTreeMap::new();
        while let Some(key) = map.next_key::<String>()? {
            // A repeated key: the last one wins, the earlier value is wiped.
            values.insert(key, map.next_value_seed(ValueSeed)?);
        }
        Ok(values)
    }
}

/// The base64 text of one value, copied once into a buffer wiped when dropped.
struct ValueSeed;

impl<'de> DeserializeSeed<'de> for ValueSeed {
    type Value = Zeroizing<String>;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for ValueSeed {
    type Value = Zeroizing<String>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a base64 string")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        let mut copy = Zeroizing::new(String::with_capacity(value.len()));
        copy.push_str(value);
        Ok(copy)
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
        Ok(Zeroizing::new(value))
    }
}

#[cfg(test)]
mod tests;
