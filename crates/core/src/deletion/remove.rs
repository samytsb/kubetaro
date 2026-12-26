//! One finalizer taken away from an object that is being deleted, after the user confirmed it
//! in its popup.
//!
//! - **One read, one change**: one `GET` of the metadata of the object, then one JSON merge
//!   `PATCH` of its finalizers without that one ([`removal_body`]). Never the others, never
//!   the finalizer a Namespace keeps in its spec.
//! - The patch carries the uid the popup showed and the `resourceVersion` just read: a change
//!   in between is a 409, and nothing is lost of what another controller wrote.
//! - **Nothing is sent** when nobody deletes the object (`write.not_deleting`), when it does
//!   not have the finalizer any more (`write.finalizer_gone`), or when what the popup said
//!   would keep it after that changed (`write.conflict`).
//! - The metadata form is asked for both ways: a Secret keeps its values.
//! - The answers, the deadlines and the other codes are the ones of [`crate::confirmed`].

use http::{HeaderValue, Method, header};
use kd_api::Code;
use kd_api::codes::param;
use kd_api::deletion::{FinalizerFacts, KnownFinalizer};
use kd_api::text::display_safe;
use serde_json::{Value, json};

use crate::confirmed::{
    MERGE_PATCH_MEDIA_TYPE, Refused, WriteObject, WriteStep, json_request, read_metadata,
    send_change,
};
use crate::decode_meta::METADATA_OBJECT_MEDIA_TYPE;
use crate::live::ApiTransport;
use crate::reach::count;

/// Reads what taking `finalizer` away from `object` does, for its popup.
pub async fn read_finalizer(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    finalizer: &str,
) -> Result<FinalizerFacts, Refused> {
    let metadata = read_metadata(transport, object).await?;
    checked(object, &metadata, finalizer)
}

/// Takes the finalizer `shown` in the popup away from `object`: the HTTP status of the
/// accepted change.
pub async fn send_removal(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    shown: &FinalizerFacts,
) -> Result<u16, Refused> {
    let metadata = read_metadata(transport, object).await?;
    if checked(object, &metadata, &shown.finalizer)? != *shown {
        return Err(Refused::of(object, Code::WriteConflict, WriteStep::Read));
    }
    let body = removal_body(&metadata, &shown.finalizer);
    let mut request = object
        .path()
        .and_then(|path| json_request(Method::PATCH, &path, MERGE_PATCH_MEDIA_TYPE, &body))
        .ok_or_else(|| Refused::of(object, Code::ProtectedInvalidTarget, WriteStep::Read))?;
    // The answer is dropped unread; it holds nothing of the object all the same.
    request.headers_mut().insert(
        header::ACCEPT,
        HeaderValue::from_static(METADATA_OBJECT_MEDIA_TYPE),
    );
    send_change(transport, object, request).await
}

/// The merge patch that takes `finalizer` away from the object of `metadata` (as read).
pub fn removal_body(metadata: &Value, finalizer: &str) -> Value {
    let kept: Vec<&str> = finalizers(metadata)
        .filter(|name| *name != finalizer)
        .collect();
    let read = |name: &str| metadata.pointer(&format!("/metadata/{name}")).cloned();
    json!({
        "metadata": {
            "uid": read("uid"),
            "resourceVersion": read("resourceVersion"),
            "finalizers": kept,
        }
    })
}

fn finalizers(metadata: &Value) -> impl Iterator<Item = &str> {
    metadata
        .pointer("/metadata/finalizers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// What taking `finalizer` away does, or why it cannot be done.
fn checked(
    object: &WriteObject,
    metadata: &Value,
    finalizer: &str,
) -> Result<FinalizerFacts, Refused> {
    let deleting = metadata
        .pointer("/metadata/deletionTimestamp")
        .is_some_and(|at| !at.is_null());
    if !deleting {
        return Err(Refused::of(object, Code::WriteNotDeleting, WriteStep::Read));
    }
    if !finalizers(metadata).any(|name| name == finalizer) {
        let mut refused = Refused::of(object, Code::WriteFinalizerGone, WriteStep::Read);
        refused.params.insert(
            param::FINALIZER.to_string(),
            display_safe(finalizer).into_owned(),
        );
        return Err(refused);
    }
    Ok(FinalizerFacts {
        finalizer: finalizer.to_string(),
        known: KnownFinalizer::named(finalizer),
        others: count(
            finalizers(metadata)
                .filter(|name| *name != finalizer)
                .count(),
        ),
    })
}
