//! Fixture data of objects that are being deleted and do not go away: a claim that a Pod uses,
//! a Namespace that still holds objects or that an API does not answer for, an Argo CD
//! Application whose controller does not run, a Pod on a Node that does not answer. Every name
//! is invented.

use kd_api::deletion::{
    ApiServiceHop, Block, BlockGravity, BlockKind, ControllerHop, ControllerSeen, Deletion,
    DeletionState, FinalizerFacts, FinalizerHop, KnownFinalizer, LeftHop, LeftIn, LeftKind,
    LeftObject, NodeHop, PodUse, Said, api_services, nodes,
};
use kd_api::protected::{ConfirmationRequest, DeleteConsequence, ProtectedAction};
use kd_api::resources::argo::applications;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindCategory, ResourceId, ResourceKind};
use kd_api::{Kind, ObjectKey};

use super::NOW;
use crate::deletion::DeletionData;
use crate::protected::fixture::{delete_confirmation, write_confirmation};
use crate::source::Fixture;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// The name an Argo CD Application keeps its resources with.
pub const ARGO: &str = "resources-finalizer.argocd.argoproj.io";

/// A finalizer the app does not know.
pub const UNKNOWN: &str = "platform.example.com/audit";

/// The PersistentVolumeClaims.
pub fn claims() -> Kind {
    Kind::Resource(ResourceId::of("", "persistentvolumeclaims"))
}

/// The Namespaces.
pub fn namespaces() -> Kind {
    Kind::Resource(ResourceId::of("", "namespaces"))
}

/// What the host says once `deletion` is read.
pub fn read(deletion: Deletion) -> DeletionState {
    DeletionState::Read {
        deletion: Box::new(deletion),
    }
}

/// What the UI keeps of `deletion`.
pub fn data(deletion: Deletion) -> DeletionData {
    DeletionData {
        object: deletion.object.clone(),
        state: read(deletion),
    }
}

fn finalizer(name: &str, controller: Option<(&str, ControllerSeen)>) -> FinalizerHop {
    let controller = controller.map(|(name, seen)| ControllerHop {
        name: name.to_string(),
        seen,
    });
    FinalizerHop {
        name: name.to_string(),
        known: KnownFinalizer::named(name),
        controller,
    }
}

fn block(what: BlockKind, gravity: BlockGravity, certain: bool, finalizers: Vec<usize>) -> Block {
    Block {
        what,
        gravity,
        certain,
        finalizers,
    }
}

/// A deletion of `object` asked for `ago` before now.
fn asked(object: ObjectKey, kind_name: &str, resource: &str, ago: i64) -> Deletion {
    Deletion {
        object,
        kind_name: kind_name.to_string(),
        resource: resource.to_string(),
        read_at: NOW,
        requested_at: NOW - ago,
        due_at: NOW - ago,
        grace_seconds: 0,
        stuck: true,
        finalizers: Vec::new(),
        more_finalizers: 0,
        blocks: Vec::new(),
        said: None,
        unread: Vec::new(),
    }
}

/// The Pod that uses the claim.
pub fn postgres() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", "postgres-0")
}

/// A claim that the Pod [`postgres`] uses.
pub fn claim_held() -> Deletion {
    let object = ObjectKey::namespaced(claims(), "payments", "data-postgres-0");
    let ago = 62 * HOUR;
    let mut deletion = asked(
        object,
        "PersistentVolumeClaim",
        "persistentvolumeclaims",
        ago,
    );
    let controller = ("pvc-protection-controller", ControllerSeen::ControlPlane);
    deletion.finalizers = vec![finalizer("kubernetes.io/pvc-protection", Some(controller))];
    let pods = vec![PodUse {
        key: postgres(),
        status: "Running".to_string(),
        ended: false,
        due_at: None,
    }];
    let what = BlockKind::PodsUseClaim { pods, more: 0 };
    deletion.blocks = vec![block(what, BlockGravity::Waits, true, vec![0])];
    deletion
}

fn namespace(ago: i64) -> Deletion {
    let object = ObjectKey::cluster(namespaces(), "checkout-old");
    let mut deletion = asked(object, "Namespace", "namespaces", ago);
    deletion.finalizers = vec![FinalizerHop {
        name: "kubernetes".to_string(),
        known: Some(KnownFinalizer::NamespaceContent),
        controller: Some(ControllerHop {
            name: "namespace-controller".to_string(),
            seen: ControllerSeen::ControlPlane,
        }),
    }];
    deletion
}

/// A Namespace that still holds four objects, three of them named.
pub fn namespace_left() -> Deletion {
    let mut deletion = namespace(3 * HOUR);
    let object = |kind: Kind, kind_name: &str, name: &str, finalizers: &[&str]| LeftObject {
        key: ObjectKey::namespaced(kind, "checkout-old", name),
        kind_name: kind_name.to_string(),
        due_at: Some(NOW - 3 * HOUR),
        finalizers: finalizers.iter().map(ToString::to_string).collect(),
    };
    let kind = |resource: &str, kind_name: &str, count: u32| LeftKind {
        resource: resource.to_string(),
        kind_name: Some(kind_name.to_string()),
        count: Some(count),
    };
    let left = LeftHop {
        inside: LeftIn::Namespace,
        kinds: vec![
            kind("externalsecrets.external-secrets.io", "ExternalSecret", 2),
            kind("persistentvolumeclaims", "PersistentVolumeClaim", 1),
            kind("pods", "Pod", 1),
        ],
        objects: vec![
            object(
                Kind::ExternalSecret,
                "ExternalSecret",
                "db-credentials",
                &["externalsecrets.external-secrets.io/externalsecret-cleanup"],
            ),
            object(
                claims(),
                "PersistentVolumeClaim",
                "data-redis-0",
                &["kubernetes.io/pvc-protection"],
            ),
            object(Kind::Pod, "Pod", "redis-0", &[]),
        ],
        total: Some(4),
    };
    let what = BlockKind::ObjectsLeft { left };
    deletion.blocks = vec![block(what, BlockGravity::Waits, true, vec![0])];
    deletion
}

/// The APIService that does not answer.
pub fn metrics_api() -> ObjectKey {
    ObjectKey::cluster(Kind::Resource(api_services()), "v1beta1.metrics.k8s.io")
}

/// A Namespace that cannot be emptied: an API does not answer.
pub fn namespace_undiscovered() -> Deletion {
    let mut deletion = namespace(25 * MINUTE);
    let service = ApiServiceHop {
        key: metrics_api(),
        group_version: "metrics.k8s.io/v1beta1".to_string(),
        read: ChainRead::Listed,
        exists: true,
        said: Some(Said {
            source: "Available".to_string(),
            reason: "MissingEndpoints".to_string(),
            message: "endpoints for service/metrics-server in \"kube-system\" have no addresses \
                      with port name \"https\""
                .to_string(),
            at: Some(NOW - 2 * HOUR),
        }),
        service: Some(ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("", "services")),
            "kube-system",
            "metrics-server",
        )),
    };
    let what = BlockKind::ApiServiceDown { service };
    deletion.blocks = vec![block(what, BlockGravity::Broken, true, vec![0])];
    deletion
}

/// The Pod of the Argo CD controller.
pub fn argo_controller() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "argocd", "argocd-application-controller-0")
}

/// An Application whose controller does not run, with a finalizer nobody knows.
pub fn application_held() -> Deletion {
    let object = ObjectKey::namespaced(Kind::Resource(applications()), "argocd", "checkout");
    let mut deletion = asked(
        object,
        "Application",
        "applications.argoproj.io",
        11 * MINUTE,
    );
    let name = "argocd-application-controller";
    let seen = ControllerSeen::Pods {
        ready: 0,
        total: 1,
        pod: argo_controller(),
        status: "CrashLoopBackOff".to_string(),
    };
    deletion.finalizers = vec![
        finalizer(ARGO, Some((name, seen.clone()))),
        finalizer(UNKNOWN, None),
    ];
    let controller = ControllerHop {
        name: name.to_string(),
        seen,
    };
    deletion.blocks = vec![
        block(
            BlockKind::ControllerDown { controller },
            BlockGravity::Broken,
            false,
            vec![0],
        ),
        block(BlockKind::Finalizer, BlockGravity::Waits, false, vec![1]),
    ];
    deletion
}

/// A Pod whose Node does not answer any more.
pub fn pod_lost() -> Deletion {
    let mut deletion = asked(postgres(), "Pod", "pods", 18 * MINUTE);
    deletion.grace_seconds = 30;
    deletion.due_at = deletion.requested_at + 30_000;
    let node = NodeHop {
        key: ObjectKey::cluster(Kind::Resource(nodes()), "worker-2"),
        exists: true,
        said: Some(Said {
            source: "Ready".to_string(),
            reason: "NodeStatusUnknown".to_string(),
            message: "Kubelet stopped posting node status.".to_string(),
            at: Some(NOW - 24 * MINUTE),
        }),
    };
    let what = BlockKind::NodeDown { node };
    deletion.blocks = vec![block(what, BlockGravity::Broken, true, Vec::new())];
    deletion
}

/// `deletion` as it was a few seconds after it was asked for: not stuck.
pub fn just_asked(mut deletion: Deletion) -> Deletion {
    let grace = deletion.due_at - deletion.requested_at;
    deletion.requested_at = NOW - 4_000;
    deletion.due_at = deletion.requested_at + grace;
    deletion.stuck = false;
    deletion
}

/// The popup of the finalizer [`ARGO`] taken away from the Application; `facts`: what the host
/// read, `None` while it reads.
pub fn remove_confirmation(request: u64, facts: Option<FinalizerFacts>) -> ConfirmationRequest {
    let action = ProtectedAction::RemoveFinalizer {
        object: application_held().object,
        finalizer: ARGO.to_string(),
    };
    let mut popup = write_confirmation(request, action, "Application", Vec::new());
    if let Some(write) = popup.write.as_mut() {
        write.finalizer = facts;
    }
    popup
}

/// What the host read of the Application: another finalizer stays.
pub fn remove_facts(others: u32) -> FinalizerFacts {
    FinalizerFacts {
        finalizer: ARGO.to_string(),
        known: KnownFinalizer::named(ARGO),
        others,
    }
}

/// The popup of the Pod deleted at once.
pub fn force_confirmation(request: u64) -> ConfirmationRequest {
    let node = "worker-2".to_string();
    let consequences = vec![DeleteConsequence::Forced { node }];
    let mut popup = delete_confirmation(request, postgres(), "Pod", consequences);
    popup.action = ProtectedAction::ForceDelete { object: postgres() };
    popup
}

/// Serves the kinds of these objects in `fixture`: their sidebar entries and names show.
pub fn serve(fixture: &mut Fixture) {
    let kind = |id: ResourceId, name: &str, group: &str, plural: &str, namespaced, category| {
        ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: name.to_string(),
            group: group.to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced,
            can_list: true,
            can_watch: true,
            category,
            dedicated_page: false,
        }
    };
    let mut kinds = (*fixture.kinds).clone();
    let served = [
        kind(
            ResourceId::of("", "persistentvolumeclaims"),
            "PersistentVolumeClaim",
            "",
            "persistentvolumeclaims",
            true,
            KindCategory::Storage,
        ),
        kind(
            ResourceId::of("", "namespaces"),
            "Namespace",
            "",
            "namespaces",
            false,
            KindCategory::Cluster,
        ),
        kind(nodes(), "Node", "", "nodes", false, KindCategory::Cluster),
        kind(
            applications(),
            "Application",
            "argoproj.io",
            "applications",
            true,
            KindCategory::Custom,
        ),
    ];
    let new = served
        .into_iter()
        .filter(|kind| kinds.get(kind.id).is_none());
    let new: Vec<ResourceKind> = new.collect();
    kinds.kinds.extend(new);
    fixture.kinds = std::sync::Arc::new(kinds);
}
