//! The detail hooks of the "Configuration" group (ConfigMaps, Secrets, HPAs, PDBs, ResourceQuotas, LimitRanges, PriorityClasses).
//!
//! [`summary`] draws an extra part of the Overview tab above the generic one
//! (conditions, fields, metadata):
//! - Secret: its type and key count, read from its row of the open table, then its
//!   keys with "Afficher les valeurs" ([`crate::ui::secret_values::values_part`]; the
//!   values are read only on that click);
//! - HPA: the replicas between their bounds, as a gauge;
//! - PDB: a warning when no disruption is allowed;
//! - ResourceQuota: one gauge per resource (used against hard).
//!
//! The values come from the fields of the kd-core hooks (labels `kinds.field.…`,
//! written below as the core writes them); every text comes from the catalog.

use dioxus::prelude::*;
use kd_api::detail::KeyList;
use kd_api::resources::{CellValue, ResourceKind, ResourceSummary};

use crate::text::display_safe;
use crate::ui::View;

/// Field labels emitted by the hooks of kd-core (`kd_core::kinds` config file).
const FIELD_QUOTA: &str = "kinds.field.quota_usage";
const FIELD_HPA_MIN: &str = "kinds.field.hpa_min_replicas";
const FIELD_HPA_MAX: &str = "kinds.field.hpa_max_replicas";
const FIELD_HPA_CURRENT: &str = "kinds.field.hpa_current_replicas";
const FIELD_HPA_DESIRED: &str = "kinds.field.hpa_desired_replicas";
const FIELD_PDB_ALLOWED: &str = "kinds.field.pdb_allowed_disruptions";

/// Catalog keys of the parts drawn here.
const SECRET_TYPE: &str = "kinds.config.secret_type";
const SECRET_KEY_COUNT: &str = "kinds.config.secret_key_count";
const QUOTA_TITLE: &str = "kinds.config.quota_title";
const HPA_TITLE: &str = "kinds.config.hpa_replicas_title";
const HPA_REPLICAS: &str = "kinds.config.hpa_replicas";
const PDB_BLOCKING: &str = "kinds.config.pdb_blocking";

/// A gauge used at this ratio or more shows as a warning.
const WARNING_RATIO: f64 = 0.9;

/// The extra part of the Overview tab of a kind of the group, `None` for none.
pub fn summary(view: &View, kind: &ResourceKind, summary: &ResourceSummary) -> Option<Element> {
    match kind.plural.as_str() {
        "secrets" => secret_part(view, kind),
        "horizontalpodautoscalers" => hpa_part(view, summary),
        "poddisruptionbudgets" => pdb_part(view, summary),
        "resourcequotas" => quota_part(view, summary),
        _ => None,
    }
}

/// The value of the first field with this label.
fn field_value<'a>(summary: &'a ResourceSummary, label: &str) -> Option<&'a str> {
    summary
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.as_str())
}

/// A cell as text (text, integer or number).
fn cell_text(cell: &CellValue) -> Option<String> {
    match cell {
        CellValue::Text(text) => Some(display_safe(text).into_owned()),
        CellValue::Integer(value) => Some(value.to_string()),
        CellValue::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

/// Type and key count of a Secret (from its row in the open table, when the open table
/// is the Secrets one), then its keys with "Afficher les valeurs", always (the key
/// names come with the values).
fn secret_part(view: &View, kind: &ResourceKind) -> Option<Element> {
    let key = &view.ui.detail.as_ref()?.key;
    let lines = secret_lines(view, kind, key);
    let values = crate::ui::secret_values::values_part(view, key, &KeyList::Unknown);
    Some(rsx! {
        if let Some(lines) = lines {
            {lines}
        }
        {values}
    })
}

/// Type and key count of a Secret, from its row in the open table.
fn secret_lines(view: &View, kind: &ResourceKind, key: &kd_api::ObjectKey) -> Option<Element> {
    let catalog = view.catalog();
    let kind_view = &view.frame.kind_view;
    if kind_view.kind != Some(kind.id) {
        return None;
    }
    let row = kind_view.table.rows.iter().find(|row| row.key == *key)?;
    let cell = |name: &str| {
        let index = kind_view
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))?;
        row.cells.get(index).and_then(cell_text)
    };
    let mut lines = Vec::new();
    if let Some(secret_type) = cell("Type") {
        lines.push((catalog.text(SECRET_TYPE), secret_type));
    }
    if let Some(count) = cell("Data") {
        lines.push((catalog.text(SECRET_KEY_COUNT), count));
    }
    if lines.is_empty() {
        return None;
    }
    Some(rsx! {
        dl { class: "kv",
            for (index , (label , value)) in lines.into_iter().enumerate() {
                div { key: "{index}", class: "kv-row",
                    dt { "{label}" }
                    dd { class: "mono", "{value}" }
                }
            }
        }
    })
}

/// A horizontal gauge: the share filled, its color by the ratio.
fn gauge(ratio: f64, tone_by_ratio: bool) -> Element {
    let width = (ratio.clamp(0.0, 1.0) * 100.0).round();
    let color = if !tone_by_ratio {
        "var(--s1)"
    } else if ratio > 1.0 {
        "var(--critical)"
    } else if ratio >= WARNING_RATIO {
        "var(--warning)"
    } else {
        "var(--good)"
    };
    rsx! {
        div {
            style: "flex: 1; min-width: 80px; height: 6px; border-radius: var(--radius-pill); background: var(--line); overflow: hidden;",
            div { style: "width: {width}%; height: 100%; background: {color};" }
        }
    }
}

/// One line of the quota field (`requests.cpu: 4/20 (20%)`): resource, usage text and
/// ratio.
fn parse_quota_line(line: &str) -> Option<(String, String, Option<f64>)> {
    let (resource, rest) = line.split_once(": ")?;
    let (usage, percent) = match rest.split_once(" (") {
        Some((usage, percent)) => (
            usage,
            percent
                .trim_end_matches(')')
                .trim_end_matches('%')
                .parse::<f64>()
                .ok()
                .map(|value| value / 100.0),
        ),
        None => (rest, None),
    };
    Some((resource.to_string(), usage.to_string(), percent))
}

/// One gauge per resource of the quota.
fn quota_part(view: &View, summary: &ResourceSummary) -> Option<Element> {
    let catalog = view.catalog();
    let lines: Vec<(String, String, Option<f64>)> = summary
        .fields
        .iter()
        .filter(|field| field.label == FIELD_QUOTA)
        .filter_map(|field| parse_quota_line(&field.value))
        .collect();
    if lines.is_empty() {
        return None;
    }
    let title = catalog.text(QUOTA_TITLE);
    let rows: Vec<Element> = lines
        .into_iter()
        .enumerate()
        .map(|(index, (resource, usage, ratio))| {
            rsx! {
                div {
                    key: "{index}",
                    style: "display: flex; align-items: center; gap: var(--space-2); margin: var(--space-1) 0;",
                    span { class: "mono", style: "flex: 0 0 160px; overflow: hidden; text-overflow: ellipsis;", "{resource}" }
                    if let Some(ratio) = ratio {
                        {gauge(ratio, true)}
                    }
                    span { class: "mono", style: "flex: none; color: var(--text-2);", "{usage}" }
                }
            }
        })
        .collect();
    Some(rsx! {
        section { class: "dsec",
            h3 { "{title}" }
            {rows.into_iter()}
        }
    })
}

/// The replicas of an HPA between their bounds.
fn hpa_part(view: &View, summary: &ResourceSummary) -> Option<Element> {
    let catalog = view.catalog();
    let number =
        |label: &str| field_value(summary, label).and_then(|value| value.parse::<i64>().ok());
    let min = number(FIELD_HPA_MIN)?;
    let max = number(FIELD_HPA_MAX)?;
    let current = number(FIELD_HPA_CURRENT)?;
    let desired = number(FIELD_HPA_DESIRED).unwrap_or(current);
    let (min_text, max_text) = (min.to_string(), max.to_string());
    let (current_text, desired_text) = (current.to_string(), desired.to_string());
    let line = catalog.text_with(
        HPA_REPLICAS,
        &[
            ("current", &current_text),
            ("desired", &desired_text),
            ("min", &min_text),
            ("max", &max_text),
        ],
    );
    let ratio = if max > 0 {
        current as f64 / max as f64
    } else {
        0.0
    };
    let title = catalog.text(HPA_TITLE);
    Some(rsx! {
        section { class: "dsec",
            h3 { "{title}" }
            div { style: "display: flex; align-items: center; gap: var(--space-2);",
                {gauge(ratio, false)}
                span { style: "flex: none; color: var(--text-2);", "{line}" }
            }
        }
    })
}

/// A warning when the PDB allows no disruption.
fn pdb_part(view: &View, summary: &ResourceSummary) -> Option<Element> {
    if field_value(summary, FIELD_PDB_ALLOWED)? != "0" {
        return None;
    }
    let text = view.catalog().text(PDB_BLOCKING);
    Some(rsx! {
        p { style: "color: var(--warning-text);", "{text}" }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_lines_give_resource_usage_and_ratio() {
        assert_eq!(
            parse_quota_line("requests.cpu: 4/20 (20%)"),
            Some(("requests.cpu".to_string(), "4/20".to_string(), Some(0.2)))
        );
        assert_eq!(
            parse_quota_line("count/jobs: 1/x"),
            Some(("count/jobs".to_string(), "1/x".to_string(), None))
        );
    }
}
