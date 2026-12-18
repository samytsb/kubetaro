//! The strings of the "Cluster" group of the generic browser: Nodes, Namespaces, the
//! "Événements" page, CustomResourceDefinitions, APIServices, FlowSchemas and
//! PriorityLevelConfigurations.
//!
//! Sidebar labels of its kinds (`kinds.label.<group>.<plural>`; Kubernetes kinds are
//! never translated), the labels of the summary fields (`kinds.field.…`) and relations
//! (`kinds.relation.…`) emitted by the hooks of kd-core (`kinds/cluster.rs`), and the
//! texts of the "Résumé" part of the UI (`kinds.cluster.…`).

/// Every key of this file.
pub const KEYS: &[&str] = &[
    "kinds.label..nodes",
    "kinds.label..namespaces",
    "kinds.label..events",
    "kinds.label.apiextensions.k8s.io.customresourcedefinitions",
    "kinds.label.apiregistration.k8s.io.apiservices",
    "kinds.label.flowcontrol.apiserver.k8s.io.flowschemas",
    "kinds.label.flowcontrol.apiserver.k8s.io.prioritylevelconfigurations",
    "kinds.field.node_status",
    "kinds.field.node_roles",
    "kinds.field.node_kubelet",
    "kinds.field.node_internal_ip",
    "kinds.field.node_external_ip",
    "kinds.field.node_os",
    "kinds.field.node_kernel",
    "kinds.field.node_runtime",
    "kinds.field.node_cpu",
    "kinds.field.node_memory",
    "kinds.field.node_pods",
    "kinds.field.node_pressure",
    "kinds.field.node_taints",
    "kinds.field.node_cordoned",
    "kinds.field.namespace_phase",
    "kinds.field.event_type",
    "kinds.field.event_reason",
    "kinds.field.event_object",
    "kinds.field.event_field_path",
    "kinds.field.event_message",
    "kinds.field.event_count",
    "kinds.field.event_source",
    "kinds.field.event_first_seen",
    "kinds.field.event_last_seen",
    "kinds.field.crd_group",
    "kinds.field.crd_kind",
    "kinds.field.crd_plural",
    "kinds.field.crd_scope",
    "kinds.field.crd_versions",
    "kinds.field.crd_storage",
    "kinds.field.crd_short_names",
    "kinds.relation.node_pod_healthy",
    "kinds.relation.node_pod_progressing",
    "kinds.relation.node_pod_warning",
    "kinds.relation.node_pod_failing",
    "kinds.relation.node_pod_unknown",
    "kinds.relation.namespace_count",
    "kinds.relation.event_object",
    "kinds.relation.crd_object",
    "kinds.cluster.node_cordoned",
    "kinds.cluster.node_pressure",
    "kinds.cluster.node_pods",
    "kinds.cluster.node_no_pods",
    "kinds.cluster.node_pods_healthy.one",
    "kinds.cluster.node_pods_healthy.other",
    "kinds.cluster.node_pods_progressing.one",
    "kinds.cluster.node_pods_progressing.other",
    "kinds.cluster.node_pods_warning.one",
    "kinds.cluster.node_pods_warning.other",
    "kinds.cluster.node_pods_failing.one",
    "kinds.cluster.node_pods_failing.other",
    "kinds.cluster.node_pods_unknown.one",
    "kinds.cluster.node_pods_unknown.other",
    "kinds.cluster.node_pods_attention",
    "kinds.cluster.namespace_loaded",
    "kinds.cluster.namespace_loaded_note",
    "kinds.cluster.namespace_nothing_loaded",
    "kinds.cluster.event_open_object",
    "kinds.cluster.event_object_unknown",
    "kinds.cluster.crd_open_table",
    "kinds.cluster.crd_not_served",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cluster_key_has_a_text_and_the_kinds_prefix() {
        for locale in crate::Locale::ALL {
            for key in KEYS {
                assert!(key.starts_with("kinds."), "{key}");
                assert!(
                    crate::strings::lookup(locale, key).is_some(),
                    "{locale}: {key}"
                );
            }
        }
    }
}
