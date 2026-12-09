//! The detail hooks of the "Stockage" group (PersistentVolumeClaims, PersistentVolumes, StorageClasses).
//!
//! [`summary`] draws an "Utilisation" part above the generic summary:
//! - a claim: how many Pods mount it (relations `kinds.relation.mounted_by`, from the
//!   Pod index), and a sentence for a `Pending` or `Lost` phase;
//! - a volume: a sentence for a `Released`, `Failed`, `Available` or `Pending` phase,
//!   and the Pods of its claim when it is bound;
//! - a class: the default-class note, and the count of its volumes and claims among
//!   the loaded tables (with a hint to open them when none is loaded).
//!
//! Every text comes from the catalog.

use dioxus::prelude::*;
use kd_api::resources::{ResourceKind, ResourceSummary};
use kd_catalog::kinds::storage::keys;

use crate::ui::View;

/// The extra part of the Overview tab of a kind of the group, `None` for none.
pub fn summary(view: &View, kind: &ResourceKind, summary: &ResourceSummary) -> Option<Element> {
    if summary.metadata_only {
        return None;
    }
    let lines = match kind.plural.as_str() {
        "persistentvolumeclaims" => claim_lines(view, summary),
        "persistentvolumes" => volume_lines(view, summary),
        "storageclasses" => class_lines(view, summary),
        _ => return None,
    };
    if lines.is_empty() {
        return None;
    }
    let title = view.catalog().text(keys::USAGE_TITLE);
    Some(rsx! {
        section { class: "dsec",
            h3 { "{title}" }
            for (index , line) in lines.into_iter().enumerate() {
                p { key: "{index}", "{line}" }
            }
        }
    })
}

/// The value of a summary field, if the object has it.
fn field<'a>(summary: &'a ResourceSummary, label: &str) -> Option<&'a str> {
    summary
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.as_str())
}

/// How many relations carry this label.
fn count(summary: &ResourceSummary, label: &str) -> u64 {
    let found = summary
        .relations
        .iter()
        .filter(|related| related.label.as_deref() == Some(label))
        .count();
    u64::try_from(found).unwrap_or(u64::MAX)
}

/// The sentence of a phase that needs one (catalog key), `None` for a usual phase.
fn phase_note(phase: &str) -> Option<&'static str> {
    match phase {
        "Pending" => Some(keys::PHASE_PENDING),
        "Lost" => Some(keys::PHASE_LOST),
        "Released" => Some(keys::PHASE_RELEASED),
        "Failed" => Some(keys::PHASE_FAILED),
        "Available" => Some(keys::PHASE_AVAILABLE),
        _ => None,
    }
}

/// "Monté par n Pods", or the sentence for no Pod.
fn mounted_line(view: &View, summary: &ResourceSummary) -> String {
    let catalog = view.catalog();
    let pods = count(summary, keys::RELATION_MOUNTED_BY);
    if pods == 0 {
        catalog.text(keys::NOT_MOUNTED)
    } else {
        catalog.text_count(keys::MOUNTED_BY, pods, &[])
    }
}

fn claim_lines(view: &View, summary: &ResourceSummary) -> Vec<String> {
    let catalog = view.catalog();
    let mut lines = Vec::new();
    // `Available` and `Released` are phases of volumes only.
    if let Some(note) = field(summary, keys::FIELD_PHASE)
        .filter(|phase| matches!(*phase, "Pending" | "Lost"))
        .and_then(phase_note)
    {
        lines.push(catalog.text(note));
    }
    lines.push(mounted_line(view, summary));
    lines
}

fn volume_lines(view: &View, summary: &ResourceSummary) -> Vec<String> {
    let catalog = view.catalog();
    let phase = field(summary, keys::FIELD_PHASE);
    let mut lines = Vec::new();
    if let Some(note) = phase.and_then(phase_note) {
        lines.push(catalog.text(note));
    }
    if phase == Some("Bound") {
        lines.push(mounted_line(view, summary));
    }
    lines
}

fn class_lines(view: &View, summary: &ResourceSummary) -> Vec<String> {
    let catalog = view.catalog();
    let mut lines = Vec::new();
    if field(summary, keys::FIELD_DEFAULT_CLASS).is_some() {
        lines.push(catalog.text(keys::DEFAULT_CLASS_NOTE));
    }
    let volumes = count(summary, keys::RELATION_CLASS_VOLUME);
    let claims = count(summary, keys::RELATION_CLASS_CLAIM);
    if volumes == 0 && claims == 0 {
        lines.push(catalog.text(keys::CLASS_COUNT_HINT));
    } else {
        lines.push(catalog.text_count(keys::CLASS_VOLUMES, volumes, &[]));
        lines.push(catalog.text_count(keys::CLASS_CLAIMS, claims, &[]));
    }
    lines
}
