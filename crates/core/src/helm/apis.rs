//! The versions of the APIs a revision of a release names, for the page of the upgrade
//! ([`crate::upgrade`]): the same one `GET` as the content, of which only the `apiVersion` and
//! the `kind` of the objects are kept.

use std::collections::BTreeSet;

use kd_api::{Code, ObjectKey, Params};
use serde::Deserialize;
use zeroize::Zeroizing;

use super::content::{objects_of, read_packed, unpack};
use crate::live::ApiTransport;

/// The `apiVersion` and the `kind` of the objects of `revision` of `release`, once each, its
/// hooks too: Helm applies them the same way.
pub async fn read_apis(
    transport: &dyn ApiTransport,
    release: &ObjectKey,
    revision: u32,
) -> Result<Vec<(String, String)>, (Code, Params)> {
    read_packed(transport, release, revision, decode).await
}

/// The JSON of a release: the values, the chart and the notes are skipped while it is read.
#[derive(Deserialize)]
struct WireRelease {
    #[serde(default)]
    name: String,
    version: Option<u64>,
    manifest: Option<String>,
    hooks: Option<Vec<WireHook>>,
}

#[derive(Deserialize)]
struct WireHook {
    manifest: Option<String>,
}

fn decode(packed: &[u8], name: &str, revision: u32) -> Result<Vec<(String, String)>, Code> {
    let bytes = unpack(packed)?;
    let release: WireRelease =
        serde_json::from_slice(&bytes).map_err(|_| Code::RevealInvalidAnswer)?;
    drop(bytes);
    // Wiped when dropped, as in the content: a manifest may hold the data of a Secret.
    let manifests: Vec<Zeroizing<String>> = release
        .hooks
        .unwrap_or_default()
        .into_iter()
        .map(|hook| hook.manifest)
        .chain([release.manifest])
        .flatten()
        .map(Zeroizing::new)
        .collect();
    if release.name != name || release.version != Some(u64::from(revision)) {
        return Err(Code::RevealInvalidAnswer);
    }
    let named: BTreeSet<(String, String)> = manifests
        .iter()
        .flat_map(|manifest| objects_of(manifest))
        .map(|object| (object.api_version, object.kind))
        .collect();
    Ok(named.into_iter().collect())
}
