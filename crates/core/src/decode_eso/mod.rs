//! ExternalSecret, SecretStore and ClusterSecretStore decoders.
//!
//! Hand-written, tolerant types limited to the used fields. Each decoder works in two
//! steps (see [`crate::model::wire`]): private wire structs that declare only the kept
//! fields, then conversion into the allowlist projection of [`crate::model::eso`],
//! interning strings with the engine [`Interner`].
//!
//! Security: `spec.provider` is read by a visitor that keeps
//! only the provider name (its single key) and skips its configuration with
//! `IgnoredAny`; `spec.target.template` only sets `has_template` and its body is skipped;
//! `dataFrom` entries keep only `sourceRef`. None of these values is ever allocated.
//!
//! Tolerance: unknown enum values go to `Other`. Only `v1` and
//! `v1beta1` (same shapes for the used fields) are decoded; any other version of
//! the ESO group (`v1alpha1`, a future `v2`) is refused with
//! `decode.unsupported_version`, because its fields may have moved and would silently
//! read as empty. The decoders therefore never produce [`EsoVersion::Other`]. In a list,
//! an item that fails to decode becomes an [`crate::model::Undecoded`] record (kind,
//! namespace, name, `apiVersion`, code, JSON path), counted per (kind, namespace), and
//! the other items are kept.
//!
//! Interpretation choices:
//! - `refreshInterval` absent gives `None` (the model applies the one-hour ESO
//!   default); `0` (or a negative interval) and a non-periodic `refreshPolicy`
//!   (`CreatedOnce`, `OnChange`) give `Some(0)`: no expected cadence;
//! - ExternalSecrets and SecretStores need `metadata.namespace`; a ClusterSecretStore
//!   never has one;
//! - a missing `spec.secretStoreRef` is accepted only when there is at least one entry
//!   and every `data[]` and `dataFrom[]` entry names its own store or generator in its
//!   `sourceRef`. [`ExternalSecret::store_ref`] is not optional in the model, so that
//!   case gives `StoreRef::default()`: a `SecretStore` with an empty name, which means
//!   "no main store". Otherwise the object is refused with `decode.missing_field` at
//!   `spec.secretStoreRef`;
//! - a store reference (main or per entry) with an empty `name` is refused with
//!   `decode.missing_field`, so an empty name always means "no main store".
//!
//! Depends only on [`crate::model`] and `kd-api`.

mod api_version;
mod condition;
mod duration;
mod external_secret;
mod secret_store;
mod shared;

pub use api_version::ESO_GROUP;

use crate::model::eso::EsoVersion;
use crate::model::{DecodeError, DecodedList, ExternalSecret, Interner, SecretStore};
use shared::ItemDefaults;

/// Decodes one ExternalSecret (`external-secrets.io/v1` or `v1beta1`; other versions give
/// `decode.unsupported_version`).
///
/// Errors carry a `decode.*` code and the JSON path of the failing field; the serde text
/// is never kept.
pub fn decode_external_secret(
    json: &str,
    interner: &mut Interner,
) -> Result<ExternalSecret, DecodeError> {
    external_secret::decode(json, ItemDefaults::default(), interner)
}

/// Decodes an `ExternalSecretList`; bad items go to [`DecodedList::undecoded`].
///
/// Items without their own `kind` or `apiVersion` use the ones of the list. Fails only
/// when the list itself is not valid.
pub fn decode_external_secret_list(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<ExternalSecret>, DecodeError> {
    external_secret::decode_list(json, interner)
}

/// Decodes one SecretStore or ClusterSecretStore; the `kind` field sets
/// [`crate::model::StoreScope`] (a ClusterSecretStore has `namespace: None`).
pub fn decode_secret_store(
    json: &str,
    interner: &mut Interner,
) -> Result<SecretStore, DecodeError> {
    secret_store::decode(json, ItemDefaults::default(), interner)
}

/// Decodes a `SecretStoreList` or `ClusterSecretStoreList`; bad items go to
/// [`DecodedList::undecoded`].
///
/// Items without their own `kind` use the kind given by the list. Fails only when the
/// list itself is not valid.
pub fn decode_secret_store_list(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<SecretStore>, DecodeError> {
    secret_store::decode_list(json, interner)
}

/// Reads an ESO CustomResourceDefinition and returns the version to request: its storage
/// version when it is served and supported (`v1` or `v1beta1`), else a served supported
/// version (`v1` first), else a [`kd_api::Code::DecodeUnsupportedVersion`] error.
///
/// A CRD of another group or another `kind` gives
/// [`kd_api::Code::DecodeUnexpectedKind`].
pub fn preferred_version(crd_json: &str) -> Result<EsoVersion, DecodeError> {
    api_version::preferred_version(crd_json)
}
