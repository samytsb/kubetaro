//! The strings of the "Réseau" group of the generic browser.
//!
//! Sidebar labels of its kinds (`kinds.label.<group>.<plural>`; Kubernetes kinds are
//! never translated). Add here the labels of the summary fields and relations this
//! group's hooks emit (`kinds.field.…`, `kinds.relation.…`), with their key in
//! [`KEYS`].

/// Every key of this file.
pub const KEYS: &[&str] = &[
    "kinds.label..services",
    "kinds.label..endpoints",
    "kinds.label.discovery.k8s.io.endpointslices",
    "kinds.label.networking.k8s.io.ingresses",
    "kinds.label.networking.k8s.io.ingressclasses",
    "kinds.label.networking.k8s.io.networkpolicies",
    // Summary fields (kd-core `kinds::network::keys`).
    "kinds.field.service_type",
    "kinds.field.cluster_ip",
    "kinds.field.external_name",
    "kinds.field.external_ips",
    "kinds.field.load_balancer",
    "kinds.field.service_port",
    "kinds.field.service_selector",
    "kinds.field.session_affinity",
    "kinds.field.traffic_policy",
    "kinds.field.address_type",
    "kinds.field.endpoint_service",
    "kinds.field.endpoints_ready",
    "kinds.field.endpoints_not_ready",
    "kinds.field.endpoint_port",
    "kinds.field.ingress_class",
    "kinds.field.ingress_rule",
    "kinds.field.ingress_default_backend",
    "kinds.field.ingress_tls",
    "kinds.field.ingress_address",
    "kinds.field.ingress_controller",
    "kinds.field.ingress_parameters",
    "kinds.field.policy_pod_selector",
    "kinds.field.policy_types",
    "kinds.field.policy_ingress_rules",
    "kinds.field.policy_egress_rules",
    // Relations.
    "kinds.relation.selected_pod_ready",
    "kinds.relation.selected_pod_not_ready",
    "kinds.relation.endpoint_slice",
    "kinds.relation.endpoint_ready",
    "kinds.relation.endpoint_not_ready",
    "kinds.relation.slice_service",
    "kinds.relation.ingress_backend",
    "kinds.relation.tls_secret",
    "kinds.relation.ingress_class",
    "kinds.relation.policy_pod",
    // The extra "Résumé" part of the Dioxus UI.
    "kinds.network.endpoints.one",
    "kinds.network.endpoints.other",
    "kinds.network.endpoints_none",
    "kinds.network.endpoints_more",
    "kinds.network.policy_all_pods",
    "kinds.network.policy_deny_ingress",
    "kinds.network.policy_deny_egress",
    "kinds.network.policy_selected",
    "kinds.network.policy_selected_more",
    "kinds.network.tls_note",
];
