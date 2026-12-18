//! Pod decoder.
//!
//! Decodes a Pod (or a PodList) sent by the API server straight into the compact
//! [`Pod`], in two steps (see [`crate::model::wire`]):
//! 1. private wire structs (`wire.rs`) that declare only the kept fields, read with
//!    [`crate::model::wire::from_json`]; serde skips everything else without allocating it;
//! 2. conversion (`convert.rs`) into the model, interning strings with the engine
//!    [`Interner`] and sanitizing kubelet and condition messages.
//!
//! Kept fields: see [`crate::model::pod`] (with the image and the declared ports of each
//! container, for the detail).
//! Never allocated: `env[].value`, commands, probes, termination messages, annotation
//! values outside the allowlist, anything else of the spec.
//!
//! The Status column is not computed here: see [`crate::model::display_status`], shared
//! with the table and the chain.
//!
//! Depends only on [`crate::model`] and `kd-api`.

mod convert;
mod wire;

use kd_api::{Code, Kind};

use crate::model::wire::{from_json, split_list};
use crate::model::{DecodeError, DecodedList, Interner, Pod, Undecoded};

/// `kind` of a Pod object.
const POD_KIND: &str = "Pod";

/// `kind` values accepted for a list: `PodList` from the API server, `List` from
/// `kubectl get pods -o json` (handy to record fixtures).
const LIST_KINDS: &[&str] = &["PodList", "List"];

/// Decodes one Pod object (a list item or the object of a watch event).
///
/// Errors carry a `decode.*` code and the JSON path of the failing field; the serde text
/// is never kept. An object whose `kind` is present and is not `Pod` gives
/// [`Code::DecodeUnexpectedKind`].
pub fn decode_pod(json: &str, interner: &mut Interner) -> Result<Pod, DecodeError> {
    let wire: wire::WirePod = from_json(json)?;
    check_kind(wire.kind.as_deref(), &[POD_KIND])?;
    convert::pod_from_wire(wire, interner)
}

/// Decodes a `PodList`. Items that fail are recorded in [`DecodedList::undecoded`]
/// (with [`crate::model::Undecoded::from_failure`]); the others are kept.
///
/// The JSON path of an undecoded item is relative to the item, as for a watch event
/// object. Fails only when the list itself is not valid.
pub fn decode_pod_list(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<Pod>, DecodeError> {
    let list = split_list(json)?;
    check_kind(list.kind.as_deref(), LIST_KINDS)?;
    let mut decoded = DecodedList {
        items: Vec::with_capacity(list.items.len()),
        undecoded: Vec::new(),
        resource_version: list.metadata.resource_version,
    };
    for item in list.items {
        let item_json = item.get();
        match decode_pod(item_json, interner) {
            Ok(pod) => decoded.items.push(pod),
            Err(error) => {
                let undecoded = Undecoded::from_failure(Kind::Pod, item_json, &error, interner);
                decoded.undecoded.push(undecoded);
            }
        }
    }
    Ok(decoded)
}

/// Accepts a missing `kind` (list items have none) or one of `expected`.
fn check_kind(kind: Option<&str>, expected: &[&str]) -> Result<(), DecodeError> {
    match kind {
        Some(kind) if !expected.contains(&kind) => {
            Err(DecodeError::new(Code::DecodeUnexpectedKind, "kind"))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_pod_decodes() {
        let mut interner = Interner::new();
        let pod = decode_pod(
            r#"{"kind":"Pod","metadata":{"name":"a","namespace":"n"}}"#,
            &mut interner,
        )
        .unwrap();
        assert_eq!(pod.meta.name.as_str(), "a");
        assert_eq!(pod.meta.namespace.as_deref(), Some("n"));
        assert!(pod.containers.is_empty());
        assert_eq!(pod.phase, None);
    }

    #[test]
    fn other_kind_is_rejected() {
        let mut interner = Interner::new();
        let error = decode_pod(
            r#"{"kind":"Secret","metadata":{"name":"a"}}"#,
            &mut interner,
        )
        .unwrap_err();
        assert_eq!(error, DecodeError::new(Code::DecodeUnexpectedKind, "kind"));
    }

    #[test]
    fn other_list_kind_is_rejected() {
        let mut interner = Interner::new();
        let error =
            decode_pod_list(r#"{"kind":"SecretList","items":[]}"#, &mut interner).unwrap_err();
        assert_eq!(error.code, Code::DecodeUnexpectedKind);
    }
}
