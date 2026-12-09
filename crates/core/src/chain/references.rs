//! The references of a Pod to Secrets and ConfigMaps (the edges Pod to Secret and Pod to
//! ConfigMap).
//!
//! One [`Reference`] is one edge of the chain: a `secretKeyRef`, a `configMapKeyRef`, an
//! `envFrom`, one key of a volume (or the whole volume), or an `imagePullSecrets` entry.

use kd_api::{Code, Kind, ObjectKey};

use crate::model::Sym;
use crate::model::pod::{ContainerSpec, Pod, RefKind, VolumeRef};

/// One reference from a Pod to a Secret or a ConfigMap.
///
/// The fields are ordered so that sorting references sorts them by target first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Reference {
    /// The Secret or ConfigMap referenced.
    pub target: ObjectKey,
    /// The edge label (an `edge.*` code).
    pub edge: Code,
    /// The key read (`secretKeyRef.key`, volume `items[].key`), if any.
    pub key: Option<Sym>,
    /// The container that holds the reference (env references only).
    pub container: Option<Sym>,
    /// The volume that holds the reference (volume references only).
    pub volume: Option<Sym>,
    /// The reference is `optional: true`.
    pub optional: bool,
}

impl Reference {
    /// Whether this reference comes from `imagePullSecrets`.
    pub fn is_image_pull(&self) -> bool {
        self.edge == Code::EdgeImagePull
    }
}

/// Every reference of a Pod, sorted and without duplicates.
///
/// `namespace` is the namespace of the Pod: references never leave it.
pub(crate) fn pod_references(namespace: &str, pod: &Pod) -> Vec<Reference> {
    let mut references = Vec::new();
    for container in pod.all_containers() {
        push_container_references(namespace, container, &mut references);
    }
    for volume in &pod.volumes {
        push_volume_references(namespace, volume, &mut references);
    }
    for name in &pod.image_pull_secrets {
        references.push(Reference {
            target: ObjectKey::namespaced(Kind::Secret, namespace, name),
            edge: Code::EdgeImagePull,
            key: None,
            container: None,
            volume: None,
            optional: false,
        });
    }
    references.sort();
    references.dedup();
    references
}

/// The key of the object a reference kind points to.
fn target_key(kind: RefKind, namespace: &str, name: &str) -> ObjectKey {
    let kind = match kind {
        RefKind::Secret => Kind::Secret,
        RefKind::ConfigMap => Kind::ConfigMap,
    };
    ObjectKey::namespaced(kind, namespace, name)
}

fn push_container_references(
    namespace: &str,
    container: &ContainerSpec,
    references: &mut Vec<Reference>,
) {
    for env in &container.env_key_refs {
        let edge = match env.kind {
            RefKind::Secret => Code::EdgeSecretKeyRef,
            RefKind::ConfigMap => Code::EdgeConfigMapKeyRef,
        };
        references.push(Reference {
            target: target_key(env.kind, namespace, &env.name),
            edge,
            key: Some(env.key.clone()),
            container: Some(container.name.clone()),
            volume: None,
            optional: env.optional,
        });
    }
    for env_from in &container.env_from {
        references.push(Reference {
            target: target_key(env_from.kind, namespace, &env_from.name),
            edge: Code::EdgeEnvFrom,
            key: None,
            container: Some(container.name.clone()),
            volume: None,
            optional: env_from.optional,
        });
    }
}

fn push_volume_references(namespace: &str, volume: &VolumeRef, references: &mut Vec<Reference>) {
    let target = target_key(volume.kind, namespace, &volume.name);
    let one_reference = |key: Option<Sym>| Reference {
        target: target.clone(),
        edge: Code::EdgeVolume,
        key,
        container: None,
        volume: Some(volume.volume.clone()),
        optional: volume.optional,
    };
    if volume.items.is_empty() {
        references.push(one_reference(None));
    } else {
        for item in &volume.items {
            references.push(one_reference(Some(item.clone())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::pod::{EnvFromRef, EnvKeyRef};

    #[test]
    fn collects_every_kind_of_reference() {
        let pod = Pod {
            containers: vec![ContainerSpec {
                name: Sym::new("api"),
                env_key_refs: vec![EnvKeyRef {
                    kind: RefKind::Secret,
                    name: Sym::new("db"),
                    key: Sym::new("password"),
                    optional: false,
                }],
                env_from: vec![EnvFromRef {
                    kind: RefKind::ConfigMap,
                    name: Sym::new("settings"),
                    optional: true,
                }],
                ..ContainerSpec::default()
            }],
            volumes: vec![VolumeRef {
                volume: Sym::new("creds"),
                kind: RefKind::Secret,
                name: Sym::new("db"),
                items: vec![Sym::new("user"), Sym::new("password")],
                ..VolumeRef::default()
            }],
            image_pull_secrets: vec![Sym::new("regcred")],
            ..Pod::default()
        };
        let references = pod_references("payments", &pod);
        let edges: Vec<(Code, &str, Option<&str>)> = references
            .iter()
            .map(|reference| {
                (
                    reference.edge,
                    reference.target.name.as_str(),
                    reference.key.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            edges,
            vec![
                (Code::EdgeSecretKeyRef, "db", Some("password")),
                (Code::EdgeVolume, "db", Some("password")),
                (Code::EdgeVolume, "db", Some("user")),
                (Code::EdgeImagePull, "regcred", None),
                (Code::EdgeEnvFrom, "settings", None),
            ]
        );
        assert!(references[4].optional);
    }
}
