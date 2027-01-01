//! Why an object that somebody deleted is still there: its finalizers, what each one waits
//! for and who removes it, and what stands behind: the objects a Namespace still holds, the
//! Pods that use a claim, the Node of a Pod.
//!
//! # What the UI receives
//!
//! While the detail of an object that is being deleted is open, the host reads what stands in
//! the way and sends [`crate::Event::DeletionUpdated`] with a [`DeletionState`]. The UI asks
//! for nothing.
//!
//! # What it says, and what it does not
//!
//! - Nothing is said to be stuck before [`STUCK_AFTER_MS`] ([`Deletion::stuck`]): a deletion
//!   takes time.
//! - [`Deletion::blocks`] is in the order of what matters: the first one is the cause shown.
//!   A block is [`Block::certain`] when what the cluster says proves it, a lead otherwise.
//! - A step that could not be read says so ([`Deletion::unread`]) and proves nothing; the
//!   others stay.
//! - Of a Secret or a ConfigMap, the metadata only are read: its finalizers and its times.

use serde::{Deserialize, Serialize};

use crate::key::{Kind, ObjectKey};
use crate::resources::ResourceId;
use crate::resources::cert_manager::ChainRead;
use crate::time::{DurationMillis, UnixMillis};

/// How long after the time Kubernetes set (`metadata.deletionTimestamp`, the end of the
/// grace period) an object that is still there is said to be stuck.
pub const STUCK_AFTER_MS: DurationMillis = 2 * 60_000;

/// How long after that same time the object is one of the Issues.
pub const ISSUE_AFTER_MS: DurationMillis = 15 * 60_000;

/// Most finalizers of one object named; [`Deletion::more_finalizers`] counts the others.
pub const MAX_FINALIZERS: usize = 10;

/// Most objects that remain named; [`LeftHop::more`] counts the others.
pub const MAX_LEFT: usize = 50;

/// Most kinds of the objects that remain whose objects are named.
pub const MAX_LEFT_KINDS: usize = 8;

/// Most Pods named, of a claim or of a controller.
pub const MAX_PODS: usize = 20;

/// Most API groups that do not answer looked at.
pub const MAX_API_SERVICES: usize = 5;

/// The id of the APIServices kind.
pub fn api_services() -> ResourceId {
    ResourceId::of("apiregistration.k8s.io", "apiservices")
}

/// The id of the Nodes kind.
pub fn nodes() -> ResourceId {
    ResourceId::of("", "nodes")
}

/// Whether an object due to go at `due_at` is stuck at `now`.
pub fn is_stuck(due_at: UnixMillis, now: UnixMillis) -> bool {
    now.saturating_sub(due_at) >= STUCK_AFTER_MS
}

/// Where the reading of a deletion stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DeletionState {
    /// It is being read for the first time.
    Reading,
    /// It was read.
    Read {
        /// What it says.
        deletion: Box<Deletion>,
    },
    /// The object itself cannot be read: nothing can be said.
    Unread {
        /// Why (never [`ChainRead::Listed`]).
        read: ChainRead,
    },
    /// The object is gone: the deletion ended.
    Gone,
}

/// The deletion of one object, as read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deletion {
    /// The object.
    pub object: ObjectKey,
    /// Its kind (`PersistentVolumeClaim`), never translated.
    pub kind_name: String,
    /// `plural.group`, as `kubectl` takes it, for the commands to copy.
    pub resource: String,
    /// When it was read.
    pub read_at: UnixMillis,
    /// When the deletion was asked for: [`Deletion::due_at`] less the grace period.
    pub requested_at: UnixMillis,
    /// `metadata.deletionTimestamp`: the end of the grace period.
    pub due_at: UnixMillis,
    /// `metadata.deletionGracePeriodSeconds`: only a Pod has one that is not 0.
    pub grace_seconds: u32,
    /// Whether it is stuck ([`is_stuck`]) at [`Deletion::read_at`].
    pub stuck: bool,
    /// Its finalizers, in its order, at most [`MAX_FINALIZERS`].
    pub finalizers: Vec<FinalizerHop>,
    /// How many more it has.
    pub more_finalizers: u32,
    /// What stands in the way, the cause first. Empty: nothing the app can see does.
    pub blocks: Vec<Block>,
    /// The last thing the cluster said is wrong with the object: a Warning Event since the
    /// deletion was asked for, or a condition that is `False`.
    pub said: Option<Said>,
    /// The steps that could not be read, once each (never [`ChainRead::Listed`]).
    pub unread: Vec<ChainRead>,
}

impl Deletion {
    /// Whether something is broken, once the object is stuck: what lights the dot of the Why
    /// tab. An object that waits for another one is not broken.
    pub fn fails(&self) -> bool {
        self.stuck
            && self
                .blocks
                .iter()
                .any(|block| block.gravity == BlockGravity::Broken)
    }

    /// Whether deleting the object at once is offered: a Pod whose Node does not answer, and
    /// that no finalizer keeps (it would stay all the same).
    pub fn can_force(&self) -> bool {
        self.object.kind == Kind::Pod
            && self.stuck
            && self.finalizers.is_empty()
            && self
                .blocks
                .iter()
                .any(|block| matches!(&block.what, BlockKind::NodeDown { .. }))
    }

    /// Whether the app offers to remove `finalizer`: it is in the metadata of the object, and
    /// the object is stuck.
    pub fn can_remove(&self, finalizer: &FinalizerHop) -> bool {
        self.stuck && finalizer.known != Some(KnownFinalizer::NamespaceContent)
    }
}

/// How bad a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockGravity {
    /// Something is broken: the object does not go until it is repaired.
    Broken,
    /// The object waits for another one, or for its controller.
    Waits,
}

/// One thing that keeps the object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    /// What it is.
    pub what: BlockKind,
    /// How bad.
    pub gravity: BlockGravity,
    /// Proven by what the cluster says; `false`: a lead.
    pub certain: bool,
    /// The finalizers it keeps in place: their indexes in [`Deletion::finalizers`]. Empty: it
    /// keeps the object itself.
    pub finalizers: Vec<usize>,
}

impl Block {
    /// Whether it is proven, or was when the list of Pods was last read: the Pods that keep the
    /// object are a lead only because that list is old, and keep their place (rule B6).
    pub fn was_proven(&self) -> bool {
        let of_the_list = matches!(
            self.what,
            BlockKind::PodsUseClaim { .. } | BlockKind::ObjectsLeft { .. }
        );
        self.certain || of_the_list
    }
}

/// What keeps an object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "block", rename_all = "snake_case")]
pub enum BlockKind {
    /// A group of the API does not answer: a Namespace is not removed while it lasts, since
    /// nothing says what it still holds there.
    ApiServiceDown {
        /// The APIService.
        service: ApiServiceHop,
    },
    /// The cluster says that deleting failed: what a Namespace holds, the objects of a CRD,
    /// the volume behind a PersistentVolume, the resources of an Argo CD Application.
    DeletionFailed {
        /// What it says.
        said: Said,
    },
    /// The Node of a Pod does not answer, or does not exist any more.
    NodeDown {
        /// The Node.
        node: NodeHop,
    },
    /// The Node of a Pod answers, and has not said that its containers stopped.
    StillRunning {
        /// The Node.
        node: ObjectKey,
        /// The containers it did not say stopped.
        containers: Vec<String>,
    },
    /// Pods use the claim.
    PodsUseClaim {
        /// The Pods, at most [`MAX_PODS`].
        pods: Vec<PodUse>,
        /// How many more.
        more: u32,
    },
    /// The volume is still bound to a claim.
    ClaimBound {
        /// The claim.
        claim: Option<ObjectKey>,
    },
    /// Objects have to go first.
    ObjectsLeft {
        /// The objects.
        left: LeftHop,
    },
    /// The controller that removes finalizers does not run.
    ControllerDown {
        /// The controller.
        controller: ControllerHop,
    },
    /// A finalizer is there, and nothing the app can see says why ([`Block::finalizers`] says
    /// which one).
    Finalizer,
}

/// What the cluster says of the object: a condition, a status, an Event.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Said {
    /// What says it: the type of the condition (`DeletionError`), or `Event`.
    pub source: String,
    /// Its reason (`FailedKillPod`).
    pub reason: String,
    /// Its message, as the cluster wrote it.
    pub message: String,
    /// When.
    pub at: Option<UnixMillis>,
}

/// One finalizer of the object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalizerHop {
    /// Its name, as the object has it.
    pub name: String,
    /// What it is; `None`: the app does not know it, and only its domain says who may have
    /// put it there.
    pub known: Option<KnownFinalizer>,
    /// The controller that removes it, when it is known.
    pub controller: Option<ControllerHop>,
}

impl FinalizerHop {
    /// The domain of its name (`example.com` of `example.com/cleanup`), a hint of who put it
    /// there; `None` when it has none.
    pub fn domain(&self) -> Option<&str> {
        let domain = self.name.split('/').next().unwrap_or_default();
        domain.contains('.').then_some(domain)
    }
}

/// A finalizer the app knows: what it waits for and what stays behind when it is removed by
/// hand are sentences of the catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnownFinalizer {
    /// `kubernetes`, in the spec of a Namespace: what it holds goes first. It is not in the
    /// metadata, and the app never removes it.
    NamespaceContent,
    /// `kubernetes.io/pvc-protection`: no Pod uses the claim.
    ClaimProtection,
    /// `kubernetes.io/pv-protection`: the volume is not bound any more.
    VolumeProtection,
    /// `foregroundDeletion`: what the object owns goes first.
    Foreground,
    /// `orphan`: what the object owns is let go first.
    Orphan,
    /// `customresourcecleanup.apiextensions.k8s.io`: the objects of the CRD go first.
    DefinitionCleanup,
    /// `service.kubernetes.io/load-balancer-cleanup`: the load balancer of the cloud goes
    /// first.
    LoadBalancer,
    /// `external-provisioner.volume.kubernetes.io/finalizer`, `kubernetes.io/pv-controller`:
    /// the disk behind the volume goes first.
    VolumeDisk,
    /// `external-attacher/…`: the volume is detached from every Node.
    VolumeAttachment,
    /// `snapshot.storage.kubernetes.io/…`: the snapshots and what they are made from.
    Snapshot,
    /// `batch.kubernetes.io/job-tracking`: the Pod is counted in its Job.
    JobTracking,
    /// `resources-finalizer.argocd.argoproj.io`: what the Application deployed goes first.
    ArgoResources,
    /// `pre-delete-finalizer.argocd.argoproj.io`, `post-delete-finalizer.argocd.argoproj.io`:
    /// the hooks of the Application run.
    ArgoHooks,
    /// `externalsecrets.external-secrets.io/externalsecret-cleanup`.
    ExternalSecret,
    /// `pushsecret.externalsecrets.io/finalizer`: the secrets pushed are deleted at the
    /// provider.
    PushSecret,
    /// `secretstore.externalsecrets.io/finalizer`: no PushSecret needs the store to delete
    /// what it pushed.
    SecretStore,
    /// `elbv2.k8s.aws/resources`, `ingress.k8s.aws/resources`, `group.ingress.k8s.aws/…`,
    /// `service.k8s.aws/resources`: the load balancer of AWS goes first.
    AwsLoadBalancer,
    /// `karpenter.sh/termination`: the Pods leave the Node, then the machine stops.
    Karpenter,
    /// `finalizers.fluxcd.io`: Flux removes what it applied.
    Flux,
    /// `finalizer.acme.cert-manager.io`, `acme.cert-manager.io/finalizer`: the answer to the
    /// challenge is taken down.
    AcmeChallenge,
}

impl KnownFinalizer {
    /// Every one, for the catalog and its tests.
    pub const ALL: [KnownFinalizer; 20] = [
        KnownFinalizer::NamespaceContent,
        KnownFinalizer::ClaimProtection,
        KnownFinalizer::VolumeProtection,
        KnownFinalizer::Foreground,
        KnownFinalizer::Orphan,
        KnownFinalizer::DefinitionCleanup,
        KnownFinalizer::LoadBalancer,
        KnownFinalizer::VolumeDisk,
        KnownFinalizer::VolumeAttachment,
        KnownFinalizer::Snapshot,
        KnownFinalizer::JobTracking,
        KnownFinalizer::ArgoResources,
        KnownFinalizer::ArgoHooks,
        KnownFinalizer::ExternalSecret,
        KnownFinalizer::PushSecret,
        KnownFinalizer::SecretStore,
        KnownFinalizer::AwsLoadBalancer,
        KnownFinalizer::Karpenter,
        KnownFinalizer::Flux,
        KnownFinalizer::AcmeChallenge,
    ];

    /// The finalizer of the metadata named `name`; `None` for one the app does not know.
    /// (`kubernetes` is in the spec of a Namespace, never in its metadata.)
    pub fn named(name: &str) -> Option<KnownFinalizer> {
        let argo = "resources-finalizer.argocd.argoproj.io";
        Some(match name {
            "kubernetes.io/pvc-protection" => KnownFinalizer::ClaimProtection,
            "kubernetes.io/pv-protection" => KnownFinalizer::VolumeProtection,
            "foregroundDeletion" => KnownFinalizer::Foreground,
            "orphan" => KnownFinalizer::Orphan,
            "customresourcecleanup.apiextensions.k8s.io" => KnownFinalizer::DefinitionCleanup,
            "service.kubernetes.io/load-balancer-cleanup" => KnownFinalizer::LoadBalancer,
            "external-provisioner.volume.kubernetes.io/finalizer"
            | "kubernetes.io/pv-controller" => KnownFinalizer::VolumeDisk,
            "batch.kubernetes.io/job-tracking" => KnownFinalizer::JobTracking,
            "externalsecrets.external-secrets.io/externalsecret-cleanup" => {
                KnownFinalizer::ExternalSecret
            }
            "pushsecret.externalsecrets.io/finalizer" => KnownFinalizer::PushSecret,
            "secretstore.externalsecrets.io/finalizer" => KnownFinalizer::SecretStore,
            "elbv2.k8s.aws/resources"
            | "ingress.k8s.aws/resources"
            | "service.k8s.aws/resources" => KnownFinalizer::AwsLoadBalancer,
            "karpenter.sh/termination" => KnownFinalizer::Karpenter,
            "finalizers.fluxcd.io" => KnownFinalizer::Flux,
            "finalizer.acme.cert-manager.io" | "acme.cert-manager.io/finalizer" => {
                KnownFinalizer::AcmeChallenge
            }
            _ if name == argo || name.starts_with(&format!("{argo}/")) => {
                KnownFinalizer::ArgoResources
            }
            _ if ["pre-delete-finalizer", "post-delete-finalizer"]
                .iter()
                .any(|hook| name.starts_with(&format!("{hook}.argocd.argoproj.io"))) =>
            {
                KnownFinalizer::ArgoHooks
            }
            _ if name.starts_with("external-attacher/") => KnownFinalizer::VolumeAttachment,
            _ if name.starts_with("snapshot.storage.kubernetes.io/") => KnownFinalizer::Snapshot,
            _ if name.starts_with("group.ingress.k8s.aws/") => KnownFinalizer::AwsLoadBalancer,
            _ => return None,
        })
    }
}

/// The controller that removes a finalizer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControllerHop {
    /// Its name (`argocd-application-controller`), never translated.
    pub name: String,
    /// Whether the app sees it run.
    pub seen: ControllerSeen,
}

/// Whether the app sees a controller run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "seen", rename_all = "snake_case")]
pub enum ControllerSeen {
    /// It is a part of Kubernetes itself: nothing in the cluster says whether it runs.
    ControlPlane,
    /// The app cannot know: nothing says which Pods are its own, or the app does not follow
    /// the Pods of every namespace.
    Unknown,
    /// No Pod of the cluster has the label of its usual install: it is not there any more, or
    /// it is installed another way.
    NotFound {
        /// The label looked for (`app.kubernetes.io/name=karpenter`).
        label: String,
    },
    /// Its Pods.
    Pods {
        /// How many are ready.
        ready: u32,
        /// How many there are.
        total: u32,
        /// One that is not ready, else the first one.
        pod: ObjectKey,
        /// The status of that Pod, as `kubectl get pods` shows it.
        status: String,
    },
}

impl ControllerSeen {
    /// Whether it has Pods and none is ready.
    pub fn is_down(&self) -> bool {
        matches!(self, ControllerSeen::Pods { ready: 0, .. })
    }
}

/// One group of the API that an extension serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiServiceHop {
    /// The APIService (`v1beta1.metrics.k8s.io`).
    pub key: ObjectKey,
    /// The group and its version (`metrics.k8s.io/v1beta1`).
    pub group_version: String,
    /// How it was read ([`ChainRead::Listed`]: the cluster answered).
    pub read: ChainRead,
    /// Whether it exists, once the cluster answered.
    pub exists: bool,
    /// Its `Available` condition says that it does not answer; `None` when it says it does.
    pub said: Option<Said>,
    /// The Service it goes through.
    pub service: Option<ObjectKey>,
}

/// The Node of a Pod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeHop {
    /// The Node.
    pub key: ObjectKey,
    /// Whether it exists.
    pub exists: bool,
    /// What its `Ready` condition says, when it is not `True`.
    pub said: Option<Said>,
}

/// One Pod that uses a claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodUse {
    /// The Pod.
    pub key: ObjectKey,
    /// Its status, as `kubectl get pods` shows it.
    pub status: String,
    /// It ended, and still holds the claim: only its deletion frees it.
    pub ended: bool,
    /// When its own deletion was due, when it is being deleted too.
    pub due_at: Option<UnixMillis>,
}

/// What the popup of a finalizer taken away says, as the object was read when it opened.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FinalizerFacts {
    /// Its name.
    pub finalizer: String,
    /// What it is, when the app knows it.
    pub known: Option<KnownFinalizer>,
    /// How many others the object has: with none, it goes at once.
    pub others: u32,
}

/// Why objects have to go first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftIn {
    /// They are in the Namespace.
    Namespace,
    /// They are of the kind the CustomResourceDefinition defines.
    Definition,
    /// The object owns them.
    Owner,
}

/// The objects that remain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftHop {
    /// Why they have to go first.
    pub inside: LeftIn,
    /// How many of each kind, in the order of the cluster.
    pub kinds: Vec<LeftKind>,
    /// Those the app could name, those a finalizer keeps first, at most [`MAX_LEFT`].
    pub objects: Vec<LeftObject>,
    /// How many there are in all, the ones not named too; `None` when the cluster did not say.
    pub total: Option<u32>,
}

/// One kind of the objects that remain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftKind {
    /// `plural.group` (`persistentvolumeclaims`).
    pub resource: String,
    /// Its kind, when the cluster serves it (`PersistentVolumeClaim`).
    pub kind_name: Option<String>,
    /// How many remain; `None` when the cluster did not say.
    pub count: Option<u32>,
}

/// One object that remains.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftObject {
    /// The object.
    pub key: ObjectKey,
    /// Its kind.
    pub kind_name: String,
    /// When its own deletion was due; `None`: nobody asked for it yet.
    pub due_at: Option<UnixMillis>,
    /// Its finalizers, at most [`MAX_FINALIZERS`].
    pub finalizers: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deletion(kind: Kind, blocks: Vec<Block>) -> Deletion {
        Deletion {
            object: ObjectKey::namespaced(kind, "shop", "web-0"),
            kind_name: "Pod".to_string(),
            resource: "pods".to_string(),
            read_at: 500_000,
            requested_at: 100_000,
            due_at: 130_000,
            grace_seconds: 30,
            stuck: true,
            finalizers: Vec::new(),
            more_finalizers: 0,
            blocks,
            said: None,
            unread: Vec::new(),
        }
    }

    fn node_down() -> Block {
        Block {
            what: BlockKind::NodeDown {
                node: NodeHop {
                    key: ObjectKey::cluster(Kind::Resource(nodes()), "worker-2"),
                    exists: true,
                    said: None,
                },
            },
            gravity: BlockGravity::Broken,
            certain: true,
            finalizers: Vec::new(),
        }
    }

    #[test]
    fn an_object_is_stuck_two_minutes_after_its_time() {
        assert!(!is_stuck(1_000, 1_000));
        assert!(!is_stuck(1_000, 1_000 + STUCK_AFTER_MS - 1));
        assert!(is_stuck(1_000, 1_000 + STUCK_AFTER_MS));
        // The clock of this computer may be behind the one of the cluster.
        assert!(!is_stuck(1_000, 0));
    }

    #[test]
    fn only_what_is_broken_lights_the_dot() {
        let mut found = deletion(Kind::Pod, vec![node_down()]);
        assert!(found.fails());
        found.stuck = false;
        assert!(!found.fails(), "a deletion that has just begun");
        let waits = Block {
            gravity: BlockGravity::Waits,
            ..node_down()
        };
        assert!(!deletion(Kind::Pod, vec![waits]).fails());
        assert!(!deletion(Kind::Pod, Vec::new()).fails());
    }

    #[test]
    fn only_a_stuck_pod_of_a_dead_node_can_be_forced() {
        let mut found = deletion(Kind::Pod, vec![node_down()]);
        assert!(found.can_force());
        found.finalizers = vec![FinalizerHop {
            name: "example.com/cleanup".to_string(),
            known: None,
            controller: None,
        }];
        assert!(!found.can_force(), "a finalizer would keep it all the same");
        found.finalizers.clear();
        found.stuck = false;
        assert!(!found.can_force());
        assert!(!deletion(Kind::Pod, Vec::new()).can_force());
        let claims = Kind::Resource(ResourceId::of("", "persistentvolumeclaims"));
        assert!(!deletion(claims, vec![node_down()]).can_force());
    }

    #[test]
    fn the_known_finalizers_are_known_by_name() {
        for (name, known) in [
            (
                "kubernetes.io/pvc-protection",
                Some(KnownFinalizer::ClaimProtection),
            ),
            (
                "resources-finalizer.argocd.argoproj.io",
                Some(KnownFinalizer::ArgoResources),
            ),
            (
                "resources-finalizer.argocd.argoproj.io/background",
                Some(KnownFinalizer::ArgoResources),
            ),
            (
                "post-delete-finalizer.argocd.argoproj.io/cleanup",
                Some(KnownFinalizer::ArgoHooks),
            ),
            (
                "external-attacher/ebs-csi-aws-com",
                Some(KnownFinalizer::VolumeAttachment),
            ),
            (
                "group.ingress.k8s.aws/shop",
                Some(KnownFinalizer::AwsLoadBalancer),
            ),
            ("example.com/cleanup", None),
            // Only in the spec of a Namespace.
            ("kubernetes", None),
        ] {
            assert_eq!(KnownFinalizer::named(name), known, "{name}");
        }
    }

    #[test]
    fn a_domain_is_only_a_hint_of_who_put_a_finalizer() {
        let domain = |name: &str| {
            let finalizer = FinalizerHop {
                name: name.to_string(),
                known: None,
                controller: None,
            };
            finalizer.domain().map(str::to_string)
        };
        assert_eq!(
            domain("example.com/cleanup").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            domain("finalizer.example.com").as_deref(),
            Some("finalizer.example.com")
        );
        assert_eq!(domain("cleanup"), None);
    }

    #[test]
    fn a_state_goes_through_json() {
        let state = DeletionState::Read {
            deletion: Box::new(deletion(Kind::Pod, vec![node_down()])),
        };
        let json = serde_json::to_string(&state).unwrap_or_default();
        assert_eq!(
            serde_json::from_str::<DeletionState>(&json).ok(),
            Some(state)
        );
    }
}
