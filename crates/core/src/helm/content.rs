//! The content of one revision of a release, on the user's request.
//!
//! - **One request**: the full `GET` of [`crate::secret_values`], for the Secret of that
//!   revision (its name comes from the release and the revision).
//! - **Unpacked with a limit**: base64, then gzip (Helm also reads a content that is not
//!   compressed). The size gzip announces is checked against [`MAX_CONTENT_BYTES`]
//!   before anything is allocated, and nothing is read past it.
//! - **Kept**: the chart (its name and versions), the description, the notes, the values
//!   the user set, all the values, and the identity of the objects of the manifest. The
//!   templates and the files of the chart are skipped while the text is read; the
//!   manifest is never kept (it may hold the data of a Secret).
//! - **All the values** are the ones the user set over the defaults of the chart, merged
//!   as `helm get values --all` does ([`merge_values`]).
//! - **Nothing is formatted**: an error met on the way is mapped to a code and dropped,
//!   never written into a log, a parameter or a panic.
//!
//! The buffers are wiped when dropped. Known limits, as for the YAML of a Secret: the
//! window of the decompressor, the tree of the values and the text of their YAML while it
//! is written are not.

use std::io::Read;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::read::GzDecoder;
use kd_api::helm::{MAX_OBJECTS, ReleaseChart, ReleaseContent, ReleaseObject};
use kd_api::secret_values::{RevealedEncoding, RevealedValue};
use kd_api::text::display_safe;
use kd_api::{Code, Kind, ObjectKey, Params};
use secrecy::SecretString;
use serde::Deserialize;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use super::secret_name;
use crate::live::ApiTransport;
use crate::secret_values::{SecretRead, SecretValuesOutcome, read_secret_values};
use crate::yaml::tab_text;

/// Largest content unpacked. A Secret holds at most 1 MiB, compressed: the largest charts
/// stay far under it, and a content made to fill the memory stops here.
pub const MAX_CONTENT_BYTES: usize = 32 * 1024 * 1024;

/// The key of the Secret that holds the release.
const DATA_KEY: &str = "release";

/// The first bytes of a gzip stream, as Helm tests them.
const GZIP_MAGIC: [u8; 3] = [0x1f, 0x8b, 0x08];

/// What the read of a content gave. `Debug` never prints the content.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentOutcome {
    /// The content of the revision.
    Read(Box<ReleaseContent>),
    /// Why it could not be read.
    Failed {
        /// The code (`reveal.*`, `protected.invalid_target` or a transport code).
        code: Code,
        /// Its parameters: the namespace and the name of the Secret, never a value.
        params: Params,
    },
}

/// Reads `revision` of `release`: one `GET` of one Secret, unpacked.
pub async fn read_content(
    transport: &dyn ApiTransport,
    release: &ObjectKey,
    revision: u32,
) -> ContentOutcome {
    match read_packed(transport, release, revision, decode).await {
        Ok(content) => ContentOutcome::Read(Box::new(content)),
        Err((code, params)) => ContentOutcome::Failed { code, params },
    }
}

/// Reads the Secret of `revision` of `release` (one `GET`), and what `read` finds in its
/// data, given with the name of the release and the revision.
pub(super) async fn read_packed<T: Send + 'static>(
    transport: &dyn ApiTransport,
    release: &ObjectKey,
    revision: u32,
    read: fn(&[u8], &str, u32) -> Result<T, Code>,
) -> Result<T, (Code, Params)> {
    let secret = ObjectKey {
        kind: Kind::Secret,
        namespace: release.namespace.clone(),
        name: secret_name(&release.name, revision),
    };
    let Some(secret) = SecretRead::of(&secret).filter(|_| kd_api::helm::is_release(release.kind))
    else {
        return Err((Code::ProtectedInvalidTarget, Params::new()));
    };
    let failed = |code: Code| (code, secret.params());
    let values = match read_secret_values(transport, &secret).await {
        SecretValuesOutcome::Read(values) => values.values,
        SecretValuesOutcome::Failed { code, params } => return Err((code, params)),
    };
    let Some(packed) = values.into_iter().find(|value| value.key == DATA_KEY) else {
        return Err(failed(Code::RevealInvalidAnswer));
    };
    let name = release.name.clone();
    // Unpacking a large chart takes a while: not on the thread of the watches.
    tokio::task::spawn_blocking(move || read(packed.value.expose().as_bytes(), &name, revision))
        .await
        .unwrap_or(Err(Code::RevealInvalidAnswer))
        .map_err(failed)
}

/// The content in `packed`, the data of the Secret of `revision` of `name`.
pub(super) fn decode(packed: &[u8], name: &str, revision: u32) -> Result<ReleaseContent, Code> {
    let bytes = unpack(packed)?;
    let release: WireRelease =
        serde_json::from_slice(&bytes).map_err(|_| Code::RevealInvalidAnswer)?;
    drop(bytes);
    if release.name != name || release.version != Some(u64::from(revision)) {
        return Err(Code::RevealInvalidAnswer);
    }
    Ok(content_of(release))
}

/// Decodes the base64 of `packed`, then the gzip inside, when there is one.
pub(super) fn unpack(packed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Code> {
    let bytes = STANDARD
        .decode(packed.trim_ascii())
        .map(Zeroizing::new)
        .map_err(|_| Code::RevealInvalidAnswer)?;
    if !bytes.starts_with(&GZIP_MAGIC) {
        return Ok(bytes);
    }
    // The last four bytes of a gzip stream are the size of what it holds.
    let size = bytes
        .last_chunk::<4>()
        .map(|size| u32::from_le_bytes(*size))
        .and_then(|size| usize::try_from(size).ok())
        .ok_or(Code::RevealInvalidAnswer)?;
    if size > MAX_CONTENT_BYTES {
        return Err(Code::RevealTooLarge);
    }
    let mut content = Zeroizing::new(vec![0; size]);
    let mut decoder = GzDecoder::new(bytes.as_slice());
    decoder
        .read_exact(&mut content)
        .map_err(|_| Code::RevealInvalidAnswer)?;
    // Nothing may follow: a stream that holds more than it says is refused, and its end
    // checks the sum of what was read.
    match decoder.read(&mut [0; 1]) {
        Ok(0) => Ok(content),
        Ok(_) => Err(Code::RevealTooLarge),
        Err(_) => Err(Code::RevealInvalidAnswer),
    }
}

/// The JSON of a release: what the app shows, everything else is skipped.
#[derive(Deserialize)]
struct WireRelease {
    #[serde(default)]
    name: String,
    version: Option<u64>,
    info: Option<WireInfo>,
    chart: Option<WireChart>,
    /// The values the user set.
    config: Option<Value>,
    manifest: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WireInfo {
    description: Option<String>,
    notes: Option<String>,
}

#[derive(Deserialize)]
struct WireChart {
    metadata: Option<WireChartMeta>,
    /// The defaults of the chart.
    values: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireChartMeta {
    name: Option<String>,
    version: Option<String>,
    app_version: Option<String>,
}

fn content_of(release: WireRelease) -> ReleaseContent {
    let info = release.info.unwrap_or_default();
    let (chart, defaults) = match release.chart {
        Some(chart) => (chart.metadata, chart.values),
        None => (None, None),
    };
    let user = release.config.unwrap_or(Value::Null);
    let user_values = yaml_of(&user);
    let all = merge_values(user, defaults.unwrap_or(Value::Null));
    let manifest = Zeroizing::new(release.manifest.unwrap_or_default());
    let mut objects = objects_of(&manifest);
    let more_objects = objects.len().saturating_sub(MAX_OBJECTS);
    objects.truncate(MAX_OBJECTS);
    let safe = |text: Option<String>| display_safe(&text.unwrap_or_default()).into_owned();
    ReleaseContent {
        chart: chart.map(|chart| ReleaseChart {
            name: safe(chart.name),
            version: safe(chart.version),
            app_version: Some(safe(chart.app_version)).filter(|version| !version.is_empty()),
        }),
        description: text_of(info.description),
        notes: text_of(info.notes),
        user_values,
        all_values: yaml_of(&all),
        objects,
        more_objects: u32::try_from(more_objects).unwrap_or(u32::MAX),
    }
}

fn revealed(text: String) -> RevealedValue {
    RevealedValue::new(RevealedEncoding::Text, SecretString::from(text))
}

/// A text of Helm, without its empty lines at both ends; `None` when nothing is left.
fn text_of(text: Option<String>) -> Option<RevealedValue> {
    let text = Zeroizing::new(text?);
    let shown = text.trim_matches('\n').trim_end();
    (!shown.trim().is_empty()).then(|| revealed(display_safe(shown).into_owned()))
}

/// Values as YAML; `None` when there is none.
fn yaml_of(values: &Value) -> Option<RevealedValue> {
    match values {
        Value::Object(map) if !map.is_empty() => {
            Some(revealed(tab_text(values).as_str().to_string()))
        }
        _ => None,
    }
}

/// The values the user set (`user`) over the defaults of the chart, as Helm merges them:
/// maps merge key by key, anything else of the user replaces the default, and a `null` of
/// the user removes the default.
fn merge_values(user: Value, defaults: Value) -> Value {
    match (user, defaults) {
        (Value::Object(user), Value::Object(defaults)) => Value::Object(merge_maps(user, defaults)),
        (Value::Null, defaults) => defaults,
        (user, _) => user,
    }
}

fn merge_maps(mut user: Map<String, Value>, defaults: Map<String, Value>) -> Map<String, Value> {
    for (key, default) in defaults {
        match user.remove(&key) {
            None => {
                user.insert(key, default);
            }
            Some(Value::Null) => {}
            Some(set) => {
                user.insert(key, merge_values(set, default));
            }
        }
    }
    user
}

/// The identity of each object of a manifest, in its order: its `apiVersion`, `kind`,
/// name and namespace. A document without a kind or a name is skipped.
pub(super) fn objects_of(manifest: &str) -> Vec<ReleaseObject> {
    let mut objects = Vec::new();
    let mut head = Head::default();
    for line in manifest.lines() {
        if line.starts_with("---") {
            objects.extend(std::mem::take(&mut head).object());
        } else {
            head.read(line);
        }
    }
    objects.extend(head.object());
    objects
}

/// What identifies the object of one YAML document, read line by line: Helm writes the
/// manifest itself, in block style, and only these lines are ever kept.
#[derive(Default)]
struct Head {
    api_version: Option<String>,
    kind: Option<String>,
    namespace: Option<String>,
    name: Option<String>,
    /// The indentation of the keys of `metadata`, while inside it.
    metadata: Option<Option<usize>>,
}

impl Head {
    fn read(&mut self, line: &str) {
        let text = line.trim_start();
        if text.is_empty() || text.starts_with('#') {
            return;
        }
        let indent = line.len() - text.len();
        let Some((key, value)) = text.split_once(':') else {
            return;
        };
        if indent == 0 {
            self.metadata = (key == "metadata").then_some(None);
            match key {
                "apiVersion" => self.api_version = scalar(value),
                "kind" => self.kind = scalar(value),
                _ => {}
            }
            return;
        }
        let Some(first) = &mut self.metadata else {
            return;
        };
        // The keys of `metadata` share the indentation of its first one: a `name` deeper
        // is a label or an owner.
        if *first.get_or_insert(indent) != indent {
            return;
        }
        match key {
            "name" => self.name = scalar(value),
            "namespace" => self.namespace = scalar(value),
            _ => {}
        }
    }

    fn object(self) -> Option<ReleaseObject> {
        Some(ReleaseObject {
            api_version: self.api_version?,
            kind: self.kind?,
            namespace: self.namespace,
            name: self.name?,
        })
    }
}

/// A plain or quoted scalar of one line, without its comment; `None` when it is empty.
fn scalar(value: &str) -> Option<String> {
    let value = value.trim();
    let text = match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].split(quote).next().unwrap_or_default(),
        '#' => return None,
        _ => value.split(" #").next().unwrap_or_default().trim_end(),
    };
    (!text.is_empty()).then(|| display_safe(text).into_owned())
}
