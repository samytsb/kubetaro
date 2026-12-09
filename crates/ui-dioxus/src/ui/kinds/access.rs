//! The detail hooks of the "Contrôle d'accès" group (ServiceAccounts, Roles,
//! ClusterRoles, RoleBindings, ClusterRoleBindings).
//!
//! [`summary`] draws the rules of a Role or ClusterRole as a table (API groups,
//! resources, verbs) and the subjects of a binding as a table (type, namespace, name;
//! a ServiceAccount opens its detail). Both come from the summary fields of kd-core
//! (`kinds.field.rbac_rule`: `apiGroups | resources | verbs`,
//! `kinds.field.rbac_subject`: `kind | namespace | name`); the generic summary leaves
//! these lines to this file ([`draws_field`]). Every text comes from the catalog.

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::detail::DetailTab;
use kd_api::resources::{ResourceKind, ResourceSummary};
use kd_catalog::kinds::access::keys;

use crate::keys::open_detail;
use crate::text::display_safe;
use crate::ui::View;

/// Inline styles of the two tables (the stylesheet has no detail table yet).
const TABLE_STYLE: &str = "width: 100%; border-collapse: collapse; font-size: var(--fs-sm);";
const HEAD_STYLE: &str = "text-align: left; font-weight: var(--fw-medium); color: var(--text-3); padding: var(--space-1) var(--space-2); border-bottom: var(--border) solid var(--line);";
const CELL_STYLE: &str = "padding: var(--space-1) var(--space-2); border-bottom: var(--border) solid var(--line); vertical-align: top; overflow-wrap: anywhere; font-family: var(--mono); color: var(--text);";
const LINK_STYLE: &str = "cursor: pointer; text-decoration: underline;";

/// Whether the generic summary leaves a field to this file (drawn as a table here).
pub fn draws_field(label: &str) -> bool {
    label == keys::FIELD_RULE || label == keys::FIELD_SUBJECT
}

/// The extra part of the Overview tab of a kind of the group, `None` for none.
pub fn summary(view: &View, kind: &ResourceKind, summary: &ResourceSummary) -> Option<Element> {
    if summary.metadata_only {
        return None;
    }
    match kind.plural.as_str() {
        "roles" | "clusterroles" => Some(rules_table(view, summary)),
        "rolebindings" | "clusterrolebindings" => Some(subjects_table(view, summary)),
        _ => None,
    }
}

/// The parts of one encoded line: the first part, the middle, and the last part
/// (`a | b | c`). The middle keeps any extra separator.
fn three_parts(value: &str) -> (String, String, String) {
    let (first, rest) = value.split_once(" | ").unwrap_or(("", value));
    let (middle, last) = rest.rsplit_once(" | ").unwrap_or((rest, ""));
    let clean = |text: &str| {
        let text = display_safe(text.trim()).into_owned();
        if text.is_empty() {
            "—".to_string()
        } else {
            text
        }
    };
    (clean(first), clean(middle), clean(last))
}

/// The lines of one label, split in three.
fn lines(summary: &ResourceSummary, label: &str) -> Vec<(String, String, String)> {
    summary
        .fields
        .iter()
        .filter(|field| field.label == label)
        .map(|field| three_parts(&field.value))
        .collect()
}

fn header(view: &View, titles: [&str; 3]) -> Element {
    let catalog = view.catalog();
    let titles: Vec<String> = titles.iter().map(|key| catalog.text(key)).collect();
    rsx! {
        thead {
            tr {
                for (index , title) in titles.into_iter().enumerate() {
                    th { key: "{index}", style: HEAD_STYLE, scope: "col", "{title}" }
                }
            }
        }
    }
}

fn rules_table(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::RULES);
    let rules = lines(summary, keys::FIELD_RULE);
    if rules.is_empty() {
        let empty = catalog.text(keys::NO_RULES);
        return rsx! {
            section { class: "dsec",
                h3 { "{title}" }
                p { class: "muted", "{empty}" }
            }
        };
    }
    let head = header(view, [keys::API_GROUPS, keys::RESOURCES, keys::VERBS]);
    rsx! {
        section { class: "dsec",
            h3 { "{title}" }
            table { style: TABLE_STYLE,
                {head}
                tbody {
                    for (index , (groups , resources , verbs)) in rules.into_iter().enumerate() {
                        tr { key: "{index}",
                            td { style: CELL_STYLE, "{groups}" }
                            td { style: CELL_STYLE, "{resources}" }
                            td { style: CELL_STYLE, "{verbs}" }
                        }
                    }
                }
            }
        }
    }
}

/// The key to open a subject: the ServiceAccount relation of the same name, when its
/// kind is known.
fn subject_key(
    summary: &ResourceSummary,
    kind: &str,
    namespace: &str,
    name: &str,
) -> Option<ObjectKey> {
    if kind != "ServiceAccount" {
        return None;
    }
    summary
        .relations
        .iter()
        .find(|related| {
            related.kind_name == "ServiceAccount"
                && related.name == name
                && related.namespace.as_deref().unwrap_or_default() == namespace
        })
        .and_then(|related| related.key.clone())
}

fn subjects_table(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::SUBJECTS);
    let subjects = lines(summary, keys::FIELD_SUBJECT);
    if subjects.is_empty() {
        let empty = catalog.text(keys::NO_SUBJECTS);
        return rsx! {
            section { class: "dsec",
                h3 { "{title}" }
                p { class: "muted", "{empty}" }
            }
        };
    }
    let head = header(
        view,
        [
            keys::SUBJECT_KIND,
            keys::SUBJECT_NAMESPACE,
            keys::SUBJECT_NAME,
        ],
    );
    let rows: Vec<Element> = subjects
        .into_iter()
        .enumerate()
        .map(|(index, (kind, namespace, name))| {
            let raw_namespace = if namespace == "—" {
                ""
            } else {
                namespace.as_str()
            };
            let target = subject_key(summary, &kind, raw_namespace, &name);
            let name_style = if target.is_some() {
                format!("{CELL_STYLE} {LINK_STYLE}")
            } else {
                CELL_STYLE.to_string()
            };
            let click_view = view.clone();
            rsx! {
                tr { key: "{index}",
                    td { style: CELL_STYLE, "{kind}" }
                    td { style: CELL_STYLE, "{namespace}" }
                    td {
                        style: "{name_style}",
                        onclick: move |_| {
                            if let Some(key) = target.clone() {
                                click_view
                                    .update(move |ui| {
                                        let table = ui.active_table();
                                        open_detail(ui, table, key, DetailTab::Overview)
                                    })
                            }
                        },
                        "{name}"
                    }
                }
            }
        })
        .collect();
    rsx! {
        section { class: "dsec",
            h3 { "{title}" }
            table { style: TABLE_STYLE,
                {head}
                tbody { {rows.into_iter()} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_lines_split_in_three() {
        assert_eq!(
            three_parts("apps | deployments [web] | get, list"),
            (
                "apps".to_string(),
                "deployments [web]".to_string(),
                "get, list".to_string()
            )
        );
        assert_eq!(
            three_parts(" | /healthz | get"),
            ("—".to_string(), "/healthz".to_string(), "get".to_string())
        );
        assert_eq!(
            three_parts("Group |  | developers"),
            (
                "Group".to_string(),
                "—".to_string(),
                "developers".to_string()
            )
        );
    }
}
