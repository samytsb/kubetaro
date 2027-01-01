//! Helpers shared by the `kinds_*` integration tests: the kinds that the app knows, and the
//! related objects as plain values.

use kd_api::resources::{KindList, RelatedObject, ResourceKind};
use kd_core::kinds::builtin_kinds;

/// The kinds of a cluster that serves only what the app knows.
pub fn kinds() -> KindList {
    KindList {
        kinds: builtin_kinds(),
        discovered_at: None,
        failure: None,
        namespaces: None,
    }
}

/// The builtin kind `plural`.
pub fn kind_of(plural: &str) -> ResourceKind {
    builtin_kinds()
        .into_iter()
        .find(|kind| kind.plural == plural)
        .unwrap_or_else(|| panic!("no kind {plural}"))
}

/// Of each object: why it is related, `Kind:name`, and whether the app can open it.
pub fn labels(relations: &[RelatedObject]) -> Vec<(String, String, bool)> {
    relations
        .iter()
        .map(|related| {
            (
                related.label.clone().unwrap_or_default(),
                format!("{}:{}", related.kind_name, related.name),
                related.key.is_some(),
            )
        })
        .collect()
}
