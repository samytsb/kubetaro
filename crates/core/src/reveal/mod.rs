//! "Révéler la clé X" of one Secret.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::reveal::{RevealOutcome, RevealRequest, reveal_key};
//!
//! let request = RevealRequest { namespace: "payments", name: "db", key: "password" };
//! match reveal_key(&*transport, &request).await {
//!     RevealOutcome::Revealed(value) => { /* the reveal view only */ let _ = value; }
//!     RevealOutcome::Failed { code, params } => { let _ = (code, params); }
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **One request**: `GET /api/v1/namespaces/{ns}/secrets/{name}`, built with
//!   `kube::core::Request`, with the full media type `application/json` and
//!   nothing else. This is the only place where the core reads a whole Secret, and only
//!   after the user confirmed the reveal.
//! - **Only key X is read**: the body is read into a zeroizing buffer (at most
//!   [`MAX_SECRET_BODY_BYTES`], sized from `Content-Length`, and grown only by copying
//!   into a new buffer and wiping the old one), then deserialized with a hand-written visitor that
//!   keeps `kind` and `data[X]` and skips every other value with
//!   [`serde::de::IgnoredAny`], without allocating it (`stringData` is write-only: the
//!   API never returns it, and it would be skipped too). The base64 value is decoded
//!   into a zeroizing buffer; the buffers are wiped when dropped.
//! - **The value** is UTF-8 text, or else its base64 form labelled
//!   [`RevealedEncoding::Base64`]. It is held in a [`secrecy::SecretString`]
//!   ([`RevealedValue`]); it is never logged, stored or put in an error.
//! - **Answers**: 403 is `reveal.forbidden` (the host adds the `kubectl auth can-i get
//!   secrets` command and the user); 404 is `reveal.secret_absent`; a Secret without
//!   the key is `reveal.key_absent` ("clé absente à la lecture"); a body over the cap is
//!   `reveal.too_large`; another media type, another kind or a value that is not base64
//!   is `reveal.invalid_answer`; a transport failure or another status gives its code.
//!   The parameters are the namespace, the name and the key: never a value.
//!
//! Known limits: the TLS and HTTP buffers of the transport and the heap of
//! the webview are not wiped.
//!
//! Depends only on [`crate::live`] and `kd-api`.

use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::{HeaderValue, StatusCode, header};
use kd_api::codes::param;
use kd_api::protected::{RevealedEncoding, RevealedValue};
use kd_api::{Code, Kind, Params};
use kube_core::Request;
use kube_core::params::GetParams;
use secrecy::SecretString;
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use zeroize::Zeroizing;

use crate::live::{ApiTransport, HasCode, ResourceSpec, code_for_status, params_of};

/// Largest Secret body read: a Secret holds at most 1 MiB of data, base64 makes it
/// larger, and the metadata comes on top.
pub const MAX_SECRET_BODY_BYTES: usize = 3 * 1024 * 1024;

/// The whole request has this deadline (`watch.unreachable` after it).
const REVEAL_DEADLINE: Duration = Duration::from_secs(30);

/// The one media type asked for (a single `Accept` value).
const JSON_MEDIA_TYPE: &str = "application/json";

/// Which key of which Secret to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevealRequest<'a> {
    /// Namespace of the Secret.
    pub namespace: &'a str,
    /// Name of the Secret.
    pub name: &'a str,
    /// The key to read.
    pub key: &'a str,
}

impl RevealRequest<'_> {
    /// The parameters of every failure: namespace, name and key.
    pub fn params(&self) -> Params {
        params_of([
            (param::NAMESPACE, Some(self.namespace.to_string())),
            (param::NAME, Some(self.name.to_string())),
            (param::KEY, Some(self.key.to_string())),
        ])
    }

    /// The GET request; `None` when a name cannot go in a URL.
    fn build(&self) -> Option<crate::live::ApiRequest> {
        let secrets = ResourceSpec {
            kind: Kind::Secret,
            group: String::new(),
            version: "v1".to_string(),
            plural: "secrets".to_string(),
            namespaced: true,
            metadata_only: false,
        };
        // `object_path` checks the name; the request is built on the collection.
        secrets.object_path(Some(self.namespace), self.name).ok()?;
        let collection = secrets.collection_path(Some(self.namespace)).ok()?;
        let mut built = Request::new(collection)
            .get(self.name, &GetParams::default())
            .ok()?;
        let headers = built.headers_mut();
        headers.insert(header::ACCEPT, HeaderValue::from_static(JSON_MEDIA_TYPE));
        headers.remove(header::CONTENT_TYPE);
        Some(built)
    }
}

/// What a reveal gave.
pub enum RevealOutcome {
    /// The value of the key.
    Revealed(RevealedValue),
    /// Why it could not be read.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (namespace, name, key).
        params: Params,
    },
}

impl fmt::Debug for RevealOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // `RevealedValue` hides its value.
            RevealOutcome::Revealed(value) => {
                formatter.debug_tuple("Revealed").field(value).finish()
            }
            RevealOutcome::Failed { code, params } => formatter
                .debug_struct("Failed")
                .field("code", code)
                .field("params", params)
                .finish(),
        }
    }
}

/// Reads key `request.key` of the Secret `request.namespace/request.name`.
pub async fn reveal_key(
    transport: &dyn ApiTransport,
    request: &RevealRequest<'_>,
) -> RevealOutcome {
    match tokio::time::timeout(REVEAL_DEADLINE, reveal_unbounded(transport, request)).await {
        Ok(outcome) => outcome,
        Err(_) => failed(Code::WatchUnreachable, request),
    }
}

/// [`reveal_key`] without its deadline.
async fn reveal_unbounded(
    transport: &dyn ApiTransport,
    request: &RevealRequest<'_>,
) -> RevealOutcome {
    let Some(built) = request.build() else {
        return failed(Code::ProtectedInvalidTarget, request);
    };
    let response = match transport.send(built).await {
        Ok(response) => response,
        Err(error) => return failed(error.code(), request),
    };
    let status = response.status();
    match status {
        StatusCode::FORBIDDEN => return failed(Code::RevealForbidden, request),
        StatusCode::NOT_FOUND => return failed(Code::RevealSecretAbsent, request),
        _ if !status.is_success() => {
            return failed(code_for_status(status).unwrap_or(Code::WatchError), request);
        }
        _ => {}
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !is_plain_json(content_type) {
        return failed(Code::RevealInvalidAnswer, request);
    }
    let announced = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<usize>().ok());
    if announced.is_some_and(|length| length > MAX_SECRET_BODY_BYTES) {
        return failed(Code::RevealTooLarge, request);
    }
    let mut body = response.into_body();
    // The whole body, in a buffer wiped when dropped, and never grown in place.
    let mut buffer = BodyBuffer::new(announced);
    while let Some(chunk) = body.next_chunk().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => return failed(error.code(), request),
        };
        if buffer.push(&chunk).is_err() {
            return failed(Code::RevealTooLarge, request);
        }
    }
    drop(body);
    match value_of_key(buffer.bytes(), request.key) {
        Ok(value) => RevealOutcome::Revealed(value),
        Err(code) => failed(code, request),
    }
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

    /// The bytes read so far.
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

/// A failure with the parameters of `request`.
fn failed(code: Code, request: &RevealRequest<'_>) -> RevealOutcome {
    RevealOutcome::Failed {
        code,
        params: request.params(),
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

/// The value of `key` in the Secret JSON `body`: `reveal.key_absent` when the Secret has
/// no such key, `reveal.invalid_answer` when the body is not a Secret or the value is
/// not base64.
pub fn value_of_key(body: &[u8], key: &str) -> Result<RevealedValue, Code> {
    let mut deserializer = serde_json::Deserializer::from_slice(body);
    let fields = SecretSeed { key }
        .deserialize(&mut deserializer)
        .map_err(|_| Code::RevealInvalidAnswer)?;
    if fields.kind != KindSeen::Secret {
        return Err(Code::RevealInvalidAnswer);
    }
    let Some(encoded) = fields.value else {
        return Err(Code::RevealKeyAbsent);
    };
    decode_value(&encoded).ok_or(Code::RevealInvalidAnswer)
}

/// Decodes a base64 value: UTF-8 text, or else the base64 text itself, labelled.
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

/// The two fields kept from the Secret.
struct SecretFields {
    kind: KindSeen,
    /// The base64 text of `data[key]`, wiped when dropped.
    value: Option<Zeroizing<String>>,
}

/// Deserializes a Secret, keeping `kind` and `data[key]` only.
struct SecretSeed<'k> {
    key: &'k str,
}

impl<'de> DeserializeSeed<'de> for SecretSeed<'_> {
    type Value = SecretFields;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for SecretSeed<'_> {
    type Value = SecretFields;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a Secret object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut fields = SecretFields {
            kind: KindSeen::Missing,
            value: None,
        };
        while let Some(field) = map.next_key::<TopField>()? {
            match field {
                TopField::Kind => fields.kind = map.next_value::<KindValue>()?.0,
                TopField::Data => {
                    if let Some(value) = map.next_value_seed(DataSeed { key: self.key })? {
                        fields.value = Some(value);
                    }
                }
                TopField::Other => {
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

/// The `data` map: only the value of `key` is read; every other value is skipped.
struct DataSeed<'k> {
    key: &'k str,
}

impl<'de> DeserializeSeed<'de> for DataSeed<'_> {
    type Value = Option<Zeroizing<String>>;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_option(self)
    }
}

impl<'de> Visitor<'de> for DataSeed<'_> {
    type Value = Option<Zeroizing<String>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the data map of a Secret")
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_some<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found = None;
        while let Some(is_wanted) = map.next_key_seed(KeyIs { key: self.key })? {
            if is_wanted {
                // A repeated key: the last one wins, the earlier value is wiped.
                found = Some(map.next_value_seed(ValueSeed)?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(found)
    }
}

/// Whether a key of `data` is the wanted one, compared without being kept.
struct KeyIs<'k> {
    key: &'k str,
}

impl<'de> DeserializeSeed<'de> for KeyIs<'_> {
    type Value = bool;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<bool, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for KeyIs<'_> {
    type Value = bool;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a key name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<bool, E> {
        Ok(name == self.key)
    }
}

/// The base64 text of the wanted key, copied once into a buffer wiped when dropped.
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
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    const OTHER_WITNESS: &str = "kd-witness-other-key";
    const WANTED: &str = "kd-witness-wanted-value";

    fn base64(text: &[u8]) -> String {
        STANDARD.encode(text)
    }

    fn secret(data: serde_json::Value) -> String {
        json!({
            "kind": "Secret",
            "apiVersion": "v1",
            "metadata": {
                "name": "db",
                "namespace": "payments",
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration":
                        format!("{{\"data\":{{\"other\":\"{OTHER_WITNESS}\"}}}}"),
                },
            },
            "type": "Opaque",
            "data": data,
        })
        .to_string()
    }

    fn request() -> RevealRequest<'static> {
        RevealRequest {
            namespace: "payments",
            name: "db",
            key: "password",
        }
    }

    #[test]
    fn only_the_wanted_key_is_decoded() {
        let body = secret(json!({
            "other": base64(OTHER_WITNESS.as_bytes()),
            "password": base64(WANTED.as_bytes()),
            "zzz": base64(OTHER_WITNESS.as_bytes()),
        }));
        let value = value_of_key(body.as_bytes(), "password").unwrap_or_else(|code| {
            panic!("{code}");
        });
        assert_eq!(value.encoding(), RevealedEncoding::Text);
        assert_eq!(value.expose(), WANTED);
        assert!(!format!("{value:?}").contains(WANTED));
    }

    #[test]
    fn a_missing_key_a_null_data_and_another_kind_are_told_apart() {
        let body = secret(json!({"other": base64(b"x")}));
        assert_eq!(
            value_of_key(body.as_bytes(), "password").err(),
            Some(Code::RevealKeyAbsent)
        );
        let body = json!({"kind": "Secret", "data": null}).to_string();
        assert_eq!(
            value_of_key(body.as_bytes(), "password").err(),
            Some(Code::RevealKeyAbsent)
        );
        let body = json!({"kind": "Secret"}).to_string();
        assert_eq!(
            value_of_key(body.as_bytes(), "password").err(),
            Some(Code::RevealKeyAbsent)
        );
        let body = json!({"kind": "PartialObjectMetadata", "data": {"password": base64(b"x")}})
            .to_string();
        assert_eq!(
            value_of_key(body.as_bytes(), "password").err(),
            Some(Code::RevealInvalidAnswer)
        );
        let body = json!({"kind": "Secret", "data": {"password": "not base64 !"}}).to_string();
        assert_eq!(
            value_of_key(body.as_bytes(), "password").err(),
            Some(Code::RevealInvalidAnswer)
        );
        assert_eq!(
            value_of_key(b"{not json", "password").err(),
            Some(Code::RevealInvalidAnswer)
        );
    }

    #[test]
    fn a_value_that_is_not_utf8_is_shown_as_labelled_base64() {
        let raw = [0xff_u8, 0xfe, 0x00, 0x41];
        let body = secret(json!({"password": base64(&raw)}));
        let value = value_of_key(body.as_bytes(), "password").unwrap_or_else(|code| {
            panic!("{code}");
        });
        assert_eq!(value.encoding(), RevealedEncoding::Base64);
        assert_eq!(value.expose(), base64(&raw));
        let empty = secret(json!({"password": ""}));
        let value = value_of_key(empty.as_bytes(), "password").unwrap_or_else(|code| {
            panic!("{code}");
        });
        assert!(value.is_empty());
        assert_eq!(value.encoding(), RevealedEncoding::Text);
    }

    #[test]
    fn the_body_buffer_is_sized_once_from_the_announced_length() {
        let chunk = [b'x'; 1000];
        let mut buffer = BodyBuffer::new(Some(10 * chunk.len()));
        let (capacity, address) = (buffer.capacity(), buffer.address());
        assert_eq!(capacity, 10 * chunk.len());
        for _ in 0..10 {
            assert_eq!(buffer.push(&chunk), Ok(()));
            assert_eq!(buffer.capacity(), capacity, "never grown in place");
            assert_eq!(buffer.address(), address, "never moved by Vec itself");
        }
        assert_eq!(buffer.bytes().len(), 10 * chunk.len());
        // An announced length over the cap starts at the cap.
        assert_eq!(
            BodyBuffer::new(Some(usize::MAX)).capacity(),
            MAX_SECRET_BODY_BYTES
        );
    }

    #[test]
    fn the_body_buffer_grows_only_by_hand_and_stops_at_the_cap() {
        let chunk = vec![b'y'; FIRST_BODY_CAPACITY / 2 + 1];
        let mut buffer = BodyBuffer::new(None);
        let first = buffer.capacity();
        assert_eq!(first, FIRST_BODY_CAPACITY);
        assert_eq!(buffer.push(&chunk), Ok(()));
        assert_eq!(buffer.capacity(), first, "the first chunk fits");
        // The second chunk does not fit: a new buffer, the bytes copied, the old one
        // dropped (and wiped). Every growth comes from `push`, never from `Vec`.
        assert_eq!(buffer.push(&chunk), Ok(()));
        assert!(buffer.capacity() >= 2 * chunk.len());
        assert_eq!(
            buffer.bytes(),
            [chunk.as_slice(), chunk.as_slice()].concat()
        );
        let mut capped = BodyBuffer::new(None);
        let big = vec![b'z'; MAX_SECRET_BODY_BYTES];
        assert_eq!(capped.push(&big), Ok(()));
        assert_eq!(capped.capacity(), MAX_SECRET_BODY_BYTES);
        assert_eq!(capped.push(b"!"), Err(TooLarge));
    }

    fn served(response: FakeResponse) -> Arc<FakeApiServer> {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get("/api/v1/namespaces/payments/secrets/db"),
            response,
        );
        Arc::new(server)
    }

    fn failure(outcome: RevealOutcome) -> (Code, Params) {
        match outcome {
            RevealOutcome::Failed { code, params } => (code, params),
            RevealOutcome::Revealed(_) => panic!("revealed"),
        }
    }

    #[tokio::test]
    async fn the_request_is_one_full_get_and_its_answers_map_to_codes() {
        let body = secret(json!({
            "other": base64(OTHER_WITNESS.as_bytes()),
            "password": base64(WANTED.as_bytes()),
        }));
        let server = served(FakeResponse::json(200, &body));
        let outcome = reveal_key(&*server, &request()).await;
        let RevealOutcome::Revealed(value) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(value.expose(), WANTED);
        let sent = server.requests();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].path, "/api/v1/namespaces/payments/secrets/db");
        assert_eq!(sent[0].accept(), Some("application/json"));

        let forbidden = served(FakeResponse::kube_status(
            403,
            "Forbidden",
            "secrets is forbidden",
        ));
        let (code, params) = failure(reveal_key(&*forbidden, &request()).await);
        assert_eq!(code, Code::RevealForbidden);
        assert_eq!(params.get(param::NAME).map(String::as_str), Some("db"));
        assert_eq!(params.get(param::KEY).map(String::as_str), Some("password"));

        let absent = served(FakeResponse::kube_status(404, "NotFound", "not found"));
        assert_eq!(
            failure(reveal_key(&*absent, &request()).await).0,
            Code::RevealSecretAbsent
        );

        let no_key = served(FakeResponse::json(
            200,
            &secret(json!({"other": base64(b"x")})),
        ));
        assert_eq!(
            failure(reveal_key(&*no_key, &request()).await).0,
            Code::RevealKeyAbsent
        );

        let table = served(
            FakeResponse::json(200, &body)
                .content_type("application/json;as=Table;g=meta.k8s.io;v=v1"),
        );
        assert_eq!(
            failure(reveal_key(&*table, &request()).await).0,
            Code::RevealInvalidAnswer
        );

        let huge = format!(
            "{{\"kind\":\"Secret\",\"data\":{{\"password\":\"{}\"}}}}",
            "A".repeat(MAX_SECRET_BODY_BYTES)
        );
        let large = served(FakeResponse::json(200, &huge));
        assert_eq!(
            failure(reveal_key(&*large, &request()).await).0,
            Code::RevealTooLarge
        );

        let invalid = RevealRequest {
            namespace: "payments",
            name: "../db",
            key: "password",
        };
        assert_eq!(
            failure(reveal_key(&*server, &invalid).await).0,
            Code::ProtectedInvalidTarget
        );
    }
}
