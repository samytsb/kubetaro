//! The detail hooks of the "Réseau" group (Services, EndpointSlices, Ingresses, IngressClasses, NetworkPolicies).
//!
//! [`summary`] may draw an extra part of the Overview tab for a kind of the group,
//! above the generic one (conditions, fields, metadata); `None` keeps the generic
//! summary only. Match on `kind.plural`; every text comes from the catalog.

//!
//! - Service: how many selected Pods are ready (its endpoints), or a note when none;
//! - NetworkPolicy: how many Pods it selects, and what an empty selector or an empty
//!   rule list means (every Pod, all traffic refused);
//! - Ingress: a note that TLS Secrets are cited by name only.

use dioxus::prelude::*;
use kd_api::resources::{ResourceKind, ResourceSummary};

use crate::ui::View;

/// Most Pods kd-core lists in its relations (the Why tab) (`kinds::network::MAX_SELECTED_PODS`): a
/// count that reaches it may be truncated.
const MAX_SELECTED_PODS: usize = 100;

/// Catalog keys of kd-core (`kinds::network::keys`) read here.
const SERVICE_SELECTOR: &str = "kinds.field.service_selector";
const SELECTED_POD_READY: &str = "kinds.relation.selected_pod_ready";
const SELECTED_POD_NOT_READY: &str = "kinds.relation.selected_pod_not_ready";
const POLICY_POD_SELECTOR: &str = "kinds.field.policy_pod_selector";
const POLICY_INGRESS_RULES: &str = "kinds.field.policy_ingress_rules";
const POLICY_EGRESS_RULES: &str = "kinds.field.policy_egress_rules";
const POLICY_POD: &str = "kinds.relation.policy_pod";
const TLS_SECRET: &str = "kinds.relation.tls_secret";

/// The extra part of the Overview tab of a kind of the group, `None` for none.
pub fn summary(view: &View, kind: &ResourceKind, summary: &ResourceSummary) -> Option<Element> {
    // Nothing to add while the object is not read yet.
    if summary.fields.is_empty() {
        return None;
    }
    let lines = match kind.plural.as_str() {
        "services" => service_lines(view, summary),
        "networkpolicies" => policy_lines(view, summary),
        "ingresses" => ingress_lines(view, summary),
        _ => Vec::new(),
    };
    if lines.is_empty() {
        return None;
    }
    Some(rsx! {
        section { class: "dsec network-summary",
            for (index , line) in lines.into_iter().enumerate() {
                p { key: "{index}", class: "muted", "{line}" }
            }
        }
    })
}

/// The value of a summary field.
fn field<'a>(summary: &'a ResourceSummary, label: &str) -> Option<&'a str> {
    summary
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.as_str())
}

/// How many relations have this label.
fn count(summary: &ResourceSummary, label: &str) -> usize {
    summary
        .relations
        .iter()
        .filter(|related| related.label.as_deref() == Some(label))
        .count()
}

fn service_lines(view: &View, summary: &ResourceSummary) -> Vec<String> {
    // A Service without selector has endpoints managed by hand: nothing to count.
    if field(summary, SERVICE_SELECTOR).is_none() {
        return Vec::new();
    }
    let catalog = view.catalog();
    let ready = count(summary, SELECTED_POD_READY);
    let total = ready + count(summary, SELECTED_POD_NOT_READY);
    if total == 0 {
        return vec![catalog.text("kinds.network.endpoints_none")];
    }
    let mut lines = vec![catalog.text_with(
        "kinds.network.endpoints",
        &[("ready", &ready.to_string()), ("total", &total.to_string())],
    )];
    if total >= MAX_SELECTED_PODS {
        lines.push(catalog.text_with(
            "kinds.network.endpoints_more",
            &[("count", &total.to_string())],
        ));
    }
    lines
}

fn policy_lines(view: &View, summary: &ResourceSummary) -> Vec<String> {
    let catalog = view.catalog();
    let mut lines = Vec::new();
    let selected = count(summary, POLICY_POD).to_string();
    if count(summary, POLICY_POD) >= MAX_SELECTED_PODS {
        lines.push(catalog.text_with(
            "kinds.network.policy_selected_more",
            &[("count", &selected)],
        ));
    } else {
        lines.push(catalog.text_with("kinds.network.policy_selected", &[("count", &selected)]));
    }
    if field(summary, POLICY_POD_SELECTOR) == Some("{}") {
        lines.push(catalog.text("kinds.network.policy_all_pods"));
    }
    if field(summary, POLICY_INGRESS_RULES) == Some("0") {
        lines.push(catalog.text("kinds.network.policy_deny_ingress"));
    }
    if field(summary, POLICY_EGRESS_RULES) == Some("0") {
        lines.push(catalog.text("kinds.network.policy_deny_egress"));
    }
    lines
}

fn ingress_lines(view: &View, summary: &ResourceSummary) -> Vec<String> {
    if count(summary, TLS_SECRET) == 0 {
        return Vec::new();
    }
    vec![view.catalog().text("kinds.network.tls_note")]
}
