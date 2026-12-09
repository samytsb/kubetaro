//! The ExternalSecret decoder.
//!
//! Wire structs declare only the fields the core keeps:
//! `spec.secretStoreRef`, `spec.target` (`name`, `creationPolicy`, and the presence of
//! `template`), `spec.refreshInterval` and `spec.refreshPolicy`, `spec.data[]`
//! (`secretKey`, `remoteRef.key`, `sourceRef`), `spec.dataFrom[].sourceRef`, and
//! `status` (`conditions`, `refreshTime`, `binding.name`). serde skips everything else
//! without allocating it, in particular template bodies, `dataFrom[].rewrite` templates
//! and `remoteRef` options.

use kd_api::{Code, Kind};
use serde::Deserialize;
use serde::de::IgnoredAny;

use super::api_version::object_version;
use super::condition::{WireCondition, convert_conditions};
use super::duration::parse_go_duration_ms;
use super::shared::{
    ItemDefaults, check_kind, intern_non_empty, null_as_default, require_namespace, required,
    undecoded_record,
};
use crate::model::eso::{
    CreationPolicy, DataEntry, DataFromEntry, ExternalSecretStatus, GeneratorRef, SecretTarget,
    SourceRef, StoreKind, StoreRef,
};
use crate::model::wire::{WireMeta, from_json, parse_time, split_list};
use crate::model::{DecodeError, DecodedList, ExternalSecret, Interner};

/// An ExternalSecret as the API server sends it, reduced to the kept fields.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireExternalSecret {
    kind: Option<String>,
    api_version: Option<String>,
    metadata: WireMeta,
    #[serde(deserialize_with = "null_as_default")]
    spec: WireSpec,
    #[serde(deserialize_with = "null_as_default")]
    status: WireStatus,
}

/// `spec`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireSpec {
    secret_store_ref: Option<WireStoreRef>,
    #[serde(deserialize_with = "null_as_default")]
    target: WireTarget,
    refresh_interval: Option<String>,
    refresh_policy: Option<String>,
    #[serde(deserialize_with = "null_as_default")]
    data: Vec<WireDataEntry>,
    #[serde(deserialize_with = "null_as_default")]
    data_from: Vec<WireDataFromEntry>,
}

/// `spec.secretStoreRef`, or `sourceRef.storeRef`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireStoreRef {
    kind: Option<String>,
    name: Option<String>,
}

/// `spec.target`. The `template` body is skipped: only its presence is read.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireTarget {
    name: Option<String>,
    creation_policy: Option<String>,
    template: Option<IgnoredAny>,
}

/// One `spec.data[]` entry.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireDataEntry {
    secret_key: Option<String>,
    remote_ref: Option<WireRemoteRef>,
    source_ref: Option<WireSourceRef>,
}

/// `remoteRef`: only `key` (a path in the provider, never a value).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireRemoteRef {
    key: Option<String>,
}

/// `sourceRef` of a `data[]` or `dataFrom[]` entry.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireSourceRef {
    store_ref: Option<WireStoreRef>,
    generator_ref: Option<WireGeneratorRef>,
}

/// `sourceRef.generatorRef` (its `apiVersion` is skipped).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireGeneratorRef {
    kind: Option<String>,
    name: Option<String>,
}

/// One `spec.dataFrom[]` entry: only `sourceRef` (`extract`, `find` and `rewrite` are
/// skipped).
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireDataFromEntry {
    source_ref: Option<WireSourceRef>,
}

/// `status`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireStatus {
    #[serde(deserialize_with = "null_as_default")]
    conditions: Vec<WireCondition>,
    refresh_time: Option<String>,
    binding: Option<WireBinding>,
}

/// `status.binding`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireBinding {
    name: Option<String>,
}

/// Decodes one ExternalSecret; `defaults` fill a missing `kind` or `apiVersion`.
pub(super) fn decode(
    json: &str,
    defaults: ItemDefaults<'_>,
    interner: &mut Interner,
) -> Result<ExternalSecret, DecodeError> {
    let wire: WireExternalSecret = from_json(json)?;
    check_kind(wire.kind.as_deref().or(defaults.kind), "ExternalSecret")?;
    let version = object_version(wire.api_version.as_deref().or(defaults.api_version))?;
    let meta = wire.metadata.into_meta(interner)?;
    require_namespace(&meta)?;
    let spec = wire.spec;
    let has_template = spec.target.template.is_some();
    let target = convert_target(spec.target, interner);
    let refresh_interval_ms = refresh_interval_ms(
        spec.refresh_interval.as_deref(),
        spec.refresh_policy.as_deref(),
    )?;
    let data = convert_data(spec.data, interner)?;
    let data_from = convert_data_from(spec.data_from, interner)?;
    let status = convert_status(wire.status, interner)?;
    // Checked last: it depends on the entries, and an error in a field is more precise.
    let store_ref = convert_main_store_ref(spec.secret_store_ref, &data, &data_from, interner)?;
    Ok(ExternalSecret {
        meta,
        version,
        store_ref,
        target,
        refresh_interval_ms,
        data,
        data_from,
        has_template,
        status,
    })
}

/// Decodes an `ExternalSecretList`; items that fail become [`crate::model::Undecoded`]
/// records instead of failing the list.
pub(super) fn decode_list(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<ExternalSecret>, DecodeError> {
    let list = split_list(json)?;
    check_kind(list.kind.as_deref(), "ExternalSecretList")?;
    let defaults = ItemDefaults {
        kind: Some("ExternalSecret"),
        api_version: list.api_version.as_deref(),
    };
    let mut decoded = DecodedList {
        items: Vec::with_capacity(list.items.len()),
        undecoded: Vec::new(),
        resource_version: list.metadata.resource_version.clone(),
    };
    for item in &list.items {
        let item_json = item.get();
        match decode(item_json, defaults, interner) {
            Ok(external_secret) => decoded.items.push(external_secret),
            Err(error) => decoded.undecoded.push(undecoded_record(
                Kind::ExternalSecret,
                item_json,
                &error,
                defaults,
                interner,
            )),
        }
    }
    Ok(decoded)
}

/// `spec.secretStoreRef`, the main store of the ExternalSecret.
///
/// ESO allows the field to be absent only when every `data[]` and `dataFrom[]` entry
/// names its own source (a store or a generator in its `sourceRef`). The model has no
/// "no main store" value yet, so that case gives `StoreRef::default()`: a `SecretStore`
/// with an empty name. The empty name is unambiguous because a present reference must
/// have a non-empty name (see [`convert_store_ref`]).
///
/// An object without `secretStoreRef` where some entry has no own source (or that has
/// no entry at all) reads from no store: it is refused with `decode.missing_field` at
/// `spec.secretStoreRef`, so that it becomes an [`crate::model::Undecoded`] record
/// instead of a reference to a store named `""`.
fn convert_main_store_ref(
    store_ref: Option<WireStoreRef>,
    data: &[DataEntry],
    data_from: &[DataFromEntry],
    interner: &mut Interner,
) -> Result<StoreRef, DecodeError> {
    match store_ref {
        Some(store_ref) => convert_store_ref(store_ref, "spec.secretStoreRef", interner),
        None if every_entry_has_own_source(data, data_from) => Ok(StoreRef::default()),
        None => Err(DecodeError::new(
            Code::DecodeMissingField,
            "spec.secretStoreRef",
        )),
    }
}

/// True when there is at least one entry and every `data[]` and `dataFrom[]` entry has
/// its own store or generator, so that no entry needs `spec.secretStoreRef`.
fn every_entry_has_own_source(data: &[DataEntry], data_from: &[DataFromEntry]) -> bool {
    let has_entries = !data.is_empty() || !data_from.is_empty();
    let data_sourced = data
        .iter()
        .all(|entry| has_own_source(entry.source_ref.as_ref()));
    let data_from_sourced = data_from
        .iter()
        .all(|entry| has_own_source(entry.source_ref.as_ref()));
    has_entries && data_sourced && data_from_sourced
}

/// True when a `sourceRef` names a store or a generator. An empty `sourceRef: {}` names
/// neither, so its entry falls back to `spec.secretStoreRef`.
fn has_own_source(source_ref: Option<&SourceRef>) -> bool {
    source_ref.is_some_and(|source| source.store_ref.is_some() || source.generator_ref.is_some())
}

/// A store reference; `json_path` names it in errors.
///
/// The `name` is required and must not be empty: an empty name is reserved for "no main
/// store" (see [`convert_main_store_ref`]).
fn convert_store_ref(
    store_ref: WireStoreRef,
    json_path: &str,
    interner: &mut Interner,
) -> Result<StoreRef, DecodeError> {
    let name = store_ref.name.filter(|name| !name.is_empty());
    let name = required(name, &format!("{json_path}.name"))?;
    Ok(StoreRef {
        kind: store_kind(store_ref.kind.as_deref(), interner),
        name: interner.intern(&name),
    })
}

/// The `kind` of a store reference; missing means `SecretStore` (the ESO default).
fn store_kind(kind: Option<&str>, interner: &mut Interner) -> StoreKind {
    match kind {
        None | Some("SecretStore") => StoreKind::SecretStore,
        Some("ClusterSecretStore") => StoreKind::ClusterSecretStore,
        Some(other) => StoreKind::Other(interner.intern(other)),
    }
}

/// `spec.target`, without its template.
fn convert_target(target: WireTarget, interner: &mut Interner) -> SecretTarget {
    SecretTarget {
        name: intern_non_empty(target.name.as_deref(), interner),
        creation_policy: creation_policy(target.creation_policy.as_deref(), interner),
    }
}

/// `spec.target.creationPolicy`; missing means `Owner` (the ESO default).
fn creation_policy(policy: Option<&str>, interner: &mut Interner) -> CreationPolicy {
    match policy {
        None | Some("Owner") => CreationPolicy::Owner,
        Some("Merge") => CreationPolicy::Merge,
        Some("Orphan") => CreationPolicy::Orphan,
        Some("None") => CreationPolicy::None,
        Some(other) => CreationPolicy::Other(interner.intern(other)),
    }
}

/// `spec.refreshInterval` in milliseconds, as the model reads it:
/// - `None` when the field is absent (the ESO default of one hour applies);
/// - `Some(0)` when there is no expected cadence: an interval of 0 (or below), or a
///   non-periodic `refreshPolicy` (`CreatedOnce`, `OnChange`).
fn refresh_interval_ms(
    interval: Option<&str>,
    policy: Option<&str>,
) -> Result<Option<i64>, DecodeError> {
    // ESO ignores the interval under these policies: an unreadable one is not used, so it
    // must not refuse the object.
    if matches!(policy, Some("CreatedOnce" | "OnChange")) {
        return Ok(Some(0));
    }
    let interval_ms = match interval {
        Some(text) => {
            let millis = parse_go_duration_ms(text).ok_or_else(|| {
                DecodeError::new(Code::DecodeInvalidValue, "spec.refreshInterval")
            })?;
            Some(millis.max(0))
        }
        None => None,
    };
    Ok(interval_ms)
}

/// `spec.data[]`.
fn convert_data(
    entries: Vec<WireDataEntry>,
    interner: &mut Interner,
) -> Result<Vec<DataEntry>, DecodeError> {
    let mut converted = Vec::with_capacity(entries.len());
    for (index, entry) in entries.into_iter().enumerate() {
        let entry_path = format!("spec.data[{index}]");
        let secret_key = required(entry.secret_key, &format!("{entry_path}.secretKey"))?;
        let remote_key = entry.remote_ref.and_then(|remote_ref| remote_ref.key);
        let source_ref = match entry.source_ref {
            Some(source_ref) => Some(convert_source_ref(
                source_ref,
                &format!("{entry_path}.sourceRef"),
                interner,
            )?),
            None => None,
        };
        converted.push(DataEntry {
            secret_key: interner.intern(&secret_key),
            remote_key: interner.intern_opt(remote_key.as_deref()),
            source_ref,
        });
    }
    Ok(converted)
}

/// `spec.dataFrom[]`: one entry per item, keeping only its `sourceRef`.
fn convert_data_from(
    entries: Vec<WireDataFromEntry>,
    interner: &mut Interner,
) -> Result<Vec<DataFromEntry>, DecodeError> {
    let mut converted = Vec::with_capacity(entries.len());
    for (index, entry) in entries.into_iter().enumerate() {
        let source_ref = match entry.source_ref {
            Some(source_ref) => Some(convert_source_ref(
                source_ref,
                &format!("spec.dataFrom[{index}].sourceRef"),
                interner,
            )?),
            None => None,
        };
        converted.push(DataFromEntry { source_ref });
    }
    Ok(converted)
}

/// A `sourceRef` (a store, a generator, or both as ESO writes them).
fn convert_source_ref(
    source_ref: WireSourceRef,
    json_path: &str,
    interner: &mut Interner,
) -> Result<SourceRef, DecodeError> {
    let store_ref = match source_ref.store_ref {
        Some(store_ref) => Some(convert_store_ref(
            store_ref,
            &format!("{json_path}.storeRef"),
            interner,
        )?),
        None => None,
    };
    let generator_ref = match source_ref.generator_ref {
        Some(generator_ref) => Some(convert_generator_ref(
            generator_ref,
            &format!("{json_path}.generatorRef"),
            interner,
        )?),
        None => None,
    };
    Ok(SourceRef {
        store_ref,
        generator_ref,
    })
}

/// A `generatorRef`.
fn convert_generator_ref(
    generator_ref: WireGeneratorRef,
    json_path: &str,
    interner: &mut Interner,
) -> Result<GeneratorRef, DecodeError> {
    let kind = required(generator_ref.kind, &format!("{json_path}.kind"))?;
    let name = required(generator_ref.name, &format!("{json_path}.name"))?;
    Ok(GeneratorRef {
        kind: interner.intern(&kind),
        name: interner.intern(&name),
    })
}

/// `status`: conditions, `refreshTime` (`null` means never synced) and `binding.name`.
fn convert_status(
    status: WireStatus,
    interner: &mut Interner,
) -> Result<ExternalSecretStatus, DecodeError> {
    let refresh_time = match status.refresh_time.as_deref() {
        Some(text) => Some(parse_time(text, "status.refreshTime")?),
        None => None,
    };
    let binding_name = status.binding.and_then(|binding| binding.name);
    Ok(ExternalSecretStatus {
        conditions: convert_conditions(status.conditions, "status.conditions", interner)?,
        refresh_time,
        binding_name: intern_non_empty(binding_name.as_deref(), interner),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sym;
    use crate::model::eso::EsoVersion;

    fn decode_one(json: &str) -> Result<ExternalSecret, DecodeError> {
        decode(json, ItemDefaults::default(), &mut Interner::new())
    }

    const MINIMAL: &str = r#"{
        "apiVersion": "external-secrets.io/v1",
        "kind": "ExternalSecret",
        "metadata": {"name": "db", "namespace": "payments"},
        "spec": {"secretStoreRef": {"name": "vault"}}
    }"#;

    #[test]
    fn applies_eso_defaults() {
        let external_secret = decode_one(MINIMAL).unwrap();
        assert_eq!(external_secret.version, EsoVersion::V1);
        assert_eq!(external_secret.store_ref.kind, StoreKind::SecretStore);
        assert_eq!(external_secret.store_ref.name, Sym::new("vault"));
        assert_eq!(
            external_secret.target.creation_policy,
            CreationPolicy::Owner
        );
        assert_eq!(external_secret.target_secret_name().as_str(), "db");
        assert_eq!(external_secret.refresh_interval_ms, None);
        assert!(!external_secret.has_template);
        assert_eq!(external_secret.status, ExternalSecretStatus::default());
    }

    #[test]
    fn null_fields_read_as_empty() {
        let json = r#"{
            "apiVersion": "external-secrets.io/v1",
            "metadata": {"name": "db", "namespace": "payments"},
            "spec": {"target": null, "data": null, "dataFrom": null,
                     "secretStoreRef": {"name": "vault"}},
            "status": {"conditions": null, "refreshTime": null, "binding": null}
        }"#;
        let external_secret = decode_one(json).unwrap();
        assert!(external_secret.data.is_empty());
        assert!(external_secret.data_from.is_empty());
        assert!(!external_secret.has_template);
        assert_eq!(external_secret.status.refresh_time, None);
        assert_eq!(external_secret.store_ref.name, Sym::new("vault"));
    }

    /// An ExternalSecret without `spec.secretStoreRef` and with the given `spec` entries.
    fn without_main_store(entries: &str) -> String {
        format!(
            r#"{{"apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
                "metadata": {{"name": "db", "namespace": "payments"}},
                "spec": {{{entries}}}}}"#
        )
    }

    #[test]
    fn generator_only_external_secret_has_no_main_store() {
        // Every entry names its own source: `secretStoreRef` is not needed.
        let json = without_main_store(
            r#""data": [{"secretKey": "password",
                         "sourceRef": {"generatorRef": {"kind": "Password", "name": "pw"}}},
                        {"secretKey": "user", "remoteRef": {"key": "db/user"},
                         "sourceRef": {"storeRef": {"kind": "ClusterSecretStore",
                                                    "name": "shared"}}}],
               "dataFrom": [{"sourceRef": {"generatorRef": {"kind": "ECRAuthorizationToken",
                                                            "name": "ecr"}}}]"#,
        );
        let external_secret = decode_one(&json).unwrap();
        // "No main store": the default reference, with an empty name.
        assert_eq!(external_secret.store_ref, StoreRef::default());
        assert!(external_secret.store_ref.name.is_empty());
        assert_eq!(external_secret.data.len(), 2);
        assert_eq!(external_secret.data_from.len(), 1);
    }

    #[test]
    fn missing_main_store_is_refused_when_an_entry_needs_it() {
        let cases = [
            // A data entry without sourceRef.
            r#""data": [{"secretKey": "user", "remoteRef": {"key": "db/user"}},
                        {"secretKey": "pw",
                         "sourceRef": {"generatorRef": {"kind": "Password", "name": "pw"}}}]"#,
            // A dataFrom entry without sourceRef.
            r#""data": [{"secretKey": "pw",
                         "sourceRef": {"generatorRef": {"kind": "Password", "name": "pw"}}}],
               "dataFrom": [{"extract": {"key": "db"}}]"#,
            // A sourceRef that names neither a store nor a generator.
            r#""data": [{"secretKey": "user", "sourceRef": {}}]"#,
            // No entry at all: nothing names a store.
            r#""target": {"name": "db"}"#,
            // `secretStoreRef: null` is the same as an absent field.
            r#""secretStoreRef": null, "data": [{"secretKey": "user"}]"#,
        ];
        for entries in cases {
            let error = decode_one(&without_main_store(entries)).unwrap_err();
            assert_eq!(error.code, Code::DecodeMissingField, "{entries}");
            assert_eq!(error.json_path, "spec.secretStoreRef", "{entries}");
        }
    }

    #[test]
    fn store_names_must_not_be_empty() {
        let empty_main = MINIMAL.replace(r#""name": "vault""#, r#""name": """#);
        let error = decode_one(&empty_main).unwrap_err();
        assert_eq!(error.code, Code::DecodeMissingField);
        assert_eq!(error.json_path, "spec.secretStoreRef.name");

        let empty_entry_store = without_main_store(
            r#""data": [{"secretKey": "user", "sourceRef": {"storeRef": {"name": ""}}}]"#,
        );
        let error = decode_one(&empty_entry_store).unwrap_err();
        assert_eq!(error.code, Code::DecodeMissingField);
        assert_eq!(error.json_path, "spec.data[0].sourceRef.storeRef.name");
    }

    #[test]
    fn unsupported_version_is_refused() {
        // A future version with the v1 shape: it would decode, but its fields may mean
        // something else, so it must show as undecoded.
        let future = MINIMAL.replace("external-secrets.io/v1", "external-secrets.io/v2");
        let error = decode_one(&future).unwrap_err();
        assert_eq!(error.code, Code::DecodeUnsupportedVersion);
        assert_eq!(error.json_path, "apiVersion");
    }

    #[test]
    fn template_presence_without_body() {
        let json = MINIMAL.replace(
            r#""spec": {"#,
            r#""spec": {"target": {"template": {"data": {"k": "v"}}}, "#,
        );
        assert!(decode_one(&json).unwrap().has_template);
        let null_template =
            MINIMAL.replace(r#""spec": {"#, r#""spec": {"target": {"template": null}, "#);
        assert!(!decode_one(&null_template).unwrap().has_template);
    }

    #[test]
    fn refresh_interval_follows_e6() {
        assert_eq!(refresh_interval_ms(None, None), Ok(None));
        assert_eq!(refresh_interval_ms(Some("0s"), None), Ok(Some(0)));
        assert_eq!(refresh_interval_ms(Some("-5m"), None), Ok(Some(0)));
        assert_eq!(refresh_interval_ms(Some("15m"), None), Ok(Some(900_000)));
        assert_eq!(
            refresh_interval_ms(Some("15m"), Some("Periodic")),
            Ok(Some(900_000))
        );
        assert_eq!(
            refresh_interval_ms(Some("15m"), Some("OnChange")),
            Ok(Some(0))
        );
        assert_eq!(refresh_interval_ms(None, Some("CreatedOnce")), Ok(Some(0)));
        assert_eq!(
            refresh_interval_ms(Some("soon"), Some("OnChange")),
            Ok(Some(0))
        );
        let error = refresh_interval_ms(Some("soon"), None).unwrap_err();
        assert_eq!(error.code, Code::DecodeInvalidValue);
        assert_eq!(error.json_path, "spec.refreshInterval");
    }

    #[test]
    fn rejects_other_kinds_and_missing_identity() {
        let pod = MINIMAL.replace(r#""kind": "ExternalSecret""#, r#""kind": "Pod""#);
        assert_eq!(
            decode_one(&pod).unwrap_err().code,
            Code::DecodeUnexpectedKind
        );
        let no_namespace = MINIMAL.replace(r#", "namespace": "payments""#, "");
        assert_eq!(
            decode_one(&no_namespace).unwrap_err().json_path,
            "metadata.namespace"
        );
        let no_version = MINIMAL.replace(r#""apiVersion": "external-secrets.io/v1","#, "");
        assert_eq!(decode_one(&no_version).unwrap_err().json_path, "apiVersion");
    }

    #[test]
    fn errors_name_the_failing_entry() {
        let json = MINIMAL.replace(
            r#""spec": {"#,
            r#""spec": {"data": [{"secretKey": "a"},
                {"secretKey": "b", "sourceRef": {"generatorRef": {"kind": "Password"}}}], "#,
        );
        let error = decode_one(&json).unwrap_err();
        assert_eq!(error.code, Code::DecodeMissingField);
        assert_eq!(error.json_path, "spec.data[1].sourceRef.generatorRef.name");
    }
}
