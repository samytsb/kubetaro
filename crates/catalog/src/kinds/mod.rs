//! The strings of the generic browser: sidebar sections, the
//! generic table bar and banners, the generic detail, and one file per group of kinds
//! (`workloads`, `network`, `config`, `storage`, `cluster`, `access`) for their own
//! labels, plus `argo` (the Argo CD kinds, the table and the "Why?" of an
//! Application) and `cert_manager` (the cert-manager kinds, the table and the "Why?"
//! of a Certificate) and `helm` (the releases of Helm and their detail).
//!
//! Their texts are in the locale files ([`crate::tables`]): a UI asks
//! [`crate::Catalog::text`] for these keys like for any other.

pub mod access;
pub mod argo;
pub mod cert_manager;
mod cluster;
mod config;
pub mod helm;
mod network;
pub mod storage;
mod workloads;

use kd_api::resources::{KindCategory, ResourceKind};

use crate::Catalog;

/// Keys of the generic browser, so that the UI never spells a key by hand.
pub mod keys {
    /// "Tous les namespaces" (namespace selector of the table bar).
    pub const ALL_NAMESPACES: &str = "kinds.all_namespaces";
    /// "Rafraîchir".
    pub const REFRESH: &str = "kinds.refresh";
    /// Snapshot banner: "Instantané de {count} lignes pris à {time} : au-delà de
    /// {limit} lignes, le tableau n'est pas suivi en direct."
    pub const SNAPSHOT: &str = "kinds.snapshot";
    /// "La liste s'arrête à {count} lignes."
    pub const SNAPSHOT_TRUNCATED: &str = "kinds.snapshot_truncated";
    /// "Chargement… {count} lignes" (counted).
    pub const LOADING: &str = "kinds.loading";
    /// 406 banner: name, namespace and age only.
    pub const FALLBACK: &str = "kinds.fallback";
    /// "Vue limitée : {verb} refusé sur {resource}".
    pub const FORBIDDEN: &str = "kinds.forbidden";
    /// "kubectl auth can-i {verb} {resource}".
    pub const FORBIDDEN_COMMAND: &str = "kinds.forbidden_command";
    /// "Vue limitée : {verb} refusé sur {resource} dans tous les namespaces. Choisissez
    /// un namespace pour l'y lister." (a namespaced kind with no namespace picked).
    pub const FORBIDDEN_EVERY_NAMESPACE: &str = "kinds.forbidden_every_namespace";
    /// "kubectl auth can-i {verb} {resource} --all-namespaces".
    pub const FORBIDDEN_COMMAND_EVERY_NAMESPACE: &str = "kinds.forbidden_command_every_namespace";
    /// "kubectl auth can-i {verb} {resource} --namespace {namespace}".
    pub const FORBIDDEN_COMMAND_NAMESPACE: &str = "kinds.forbidden_command_namespace";
    /// "Lecture impossible ({code}), nouvel essai…".
    pub const FAILED: &str = "kinds.failed";
    /// "Hors ligne : ce tableau se lit sur le cluster".
    pub const OFFLINE: &str = "kinds.offline";
    /// "Aucun objet".
    pub const EMPTY: &str = "kinds.empty";
    /// "Découverte des types…".
    pub const DISCOVERING: &str = "kinds.discovering";
    /// "Namespace" (the column added for namespaced kinds).
    pub const COLUMN_NAMESPACE: &str = "kinds.column_namespace";
    /// "Version d'API".
    pub const SUMMARY_API_VERSION: &str = "kinds.summary.api_version";
    /// "Conditions".
    pub const SUMMARY_CONDITIONS: &str = "kinds.summary.conditions";
    /// "Lecture de l'objet…".
    pub const SUMMARY_LOADING: &str = "kinds.summary.loading";
    /// "Propriétaire".
    pub const RELATION_OWNER: &str = "kinds.relation.owner";
    /// "Enfant".
    pub const RELATION_CHILD: &str = "kinds.relation.child";
    /// "Lié".
    pub const RELATION_RELATED: &str = "kinds.relation.related";
}

/// Every key of the generic browser (tests check each has a text).
pub fn all_keys() -> Vec<&'static str> {
    let mut all = vec![
        keys::ALL_NAMESPACES,
        keys::REFRESH,
        keys::SNAPSHOT,
        keys::SNAPSHOT_TRUNCATED,
        keys::LOADING,
        keys::FALLBACK,
        keys::FORBIDDEN,
        keys::FORBIDDEN_COMMAND,
        keys::FORBIDDEN_EVERY_NAMESPACE,
        keys::FORBIDDEN_COMMAND_EVERY_NAMESPACE,
        keys::FORBIDDEN_COMMAND_NAMESPACE,
        keys::FAILED,
        keys::OFFLINE,
        keys::EMPTY,
        keys::DISCOVERING,
        keys::COLUMN_NAMESPACE,
        keys::SUMMARY_API_VERSION,
        keys::SUMMARY_CONDITIONS,
        keys::SUMMARY_LOADING,
        keys::RELATION_OWNER,
        keys::RELATION_CHILD,
        keys::RELATION_RELATED,
    ];
    all.extend(
        KindCategory::ALL
            .iter()
            .map(|category| category_key(*category)),
    );
    for group in [
        workloads::KEYS,
        network::KEYS,
        config::KEYS,
        storage::KEYS,
        cluster::KEYS,
        access::KEYS,
        argo::KEYS,
        cert_manager::KEYS,
        helm::KEYS,
    ] {
        all.extend_from_slice(group);
    }
    all
}

/// The key of a sidebar section: `kinds.category.<section>`.
pub fn category_key(category: KindCategory) -> &'static str {
    match category {
        KindCategory::Workloads => "kinds.category.workloads",
        KindCategory::Network => "kinds.category.network",
        KindCategory::Config => "kinds.category.config",
        KindCategory::Storage => "kinds.category.storage",
        KindCategory::Cluster => "kinds.category.cluster",
        KindCategory::Access => "kinds.category.access",
        KindCategory::Helm => "kinds.category.helm",
        KindCategory::Custom => "kinds.category.custom",
    }
}

/// The key of the sidebar label of a kind: `kinds.label.<group>.<plural>`.
pub fn label_key(group: &str, plural: &str) -> String {
    format!("kinds.label.{group}.{plural}")
}

impl Catalog {
    /// The sidebar label of a kind: the label of its group file, else its Kubernetes
    /// kind (CRD kinds, never translated).
    pub fn kind_label(&self, kind: &ResourceKind) -> String {
        match crate::strings::lookup(self.locale(), &label_key(&kind.group, &kind.plural)) {
            Some(text) => text.to_string(),
            None => kind.name.clone(),
        }
    }

    /// The title of a sidebar section.
    pub fn category_label(&self, category: KindCategory) -> String {
        self.text(category_key(category))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::resources::ResourceId;

    #[test]
    fn every_key_has_a_text_in_every_locale() {
        for locale in crate::Locale::ALL {
            for key in all_keys() {
                assert!(
                    crate::strings::is_counted(key)
                        || crate::strings::lookup(locale, key).is_some(),
                    "{locale}: {key}"
                );
            }
        }
    }

    #[test]
    fn kinds_have_their_label_or_their_kubernetes_name() {
        let catalog = Catalog::french_utc();
        let kind = |group: &str, plural: &str, name: &str| ResourceKind {
            id: ResourceId::of(group, plural),
            kind: kd_api::Kind::Resource(ResourceId::of(group, plural)),
            name: name.to_string(),
            group: group.to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Workloads,
            dedicated_page: false,
        };
        assert_eq!(
            catalog.kind_label(&kind("apps", "deployments", "Deployment")),
            "Deployments"
        );
        assert_eq!(
            catalog.kind_label(&kind("cert-manager.io", "certificates", "Certificate")),
            "Certificates"
        );
        for (plural, name) in [
            ("clusterexternalsecrets", "ClusterExternalSecret"),
            ("clusterpushsecrets", "ClusterPushSecret"),
            ("clustersecretstores", "ClusterSecretStore"),
            ("pushsecrets", "PushSecret"),
            ("secretstores", "SecretStore"),
        ] {
            assert_eq!(
                catalog.kind_label(&kind("external-secrets.io", plural, name)),
                format!("{name}s")
            );
        }
        // A kind without a label of its own shows its Kubernetes kind.
        assert_eq!(
            catalog.kind_label(&kind(
                "monitoring.coreos.com",
                "servicemonitors",
                "ServiceMonitor"
            )),
            "ServiceMonitor"
        );
        assert_eq!(catalog.category_label(KindCategory::Storage), "Stockage");
    }
}
