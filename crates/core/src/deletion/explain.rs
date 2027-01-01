//! What keeps an object, from what was read and the Pods the engine watches. See the rules of
//! [`super`].

use kd_api::deletion::{
    Block, BlockGravity, BlockKind, ControllerHop, ControllerSeen, Deletion, FinalizerHop,
    KnownFinalizer, LeftHop, LeftIn, LeftKind, LeftObject, MAX_FINALIZERS, MAX_PODS, PodUse, Said,
    is_stuck,
};
use kd_api::freshness::Freshness;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::{Kind, ObjectKey, UnixMillis};

use super::controllers::controller_of;
use super::read::{Behind, DeletionFacts, Owned, sorted};
use crate::model::pod_status::display_status;
use crate::model::{Pod, State};
use crate::reach::{count, forbidden};

/// The deletion of the object of `facts` at `now`, what keeps it first. `warning`: the newest
/// Warning Event about it that the app holds.
pub fn explain(
    facts: &DeletionFacts,
    warning: Option<&Said>,
    state: &State,
    now: UnixMillis,
) -> Deletion {
    let finalizers = finalizers_of(facts, state);
    let mut blocks = behind(facts, &finalizers, state);
    let rest = by_finalizer(&finalizers, &blocks);
    blocks.extend(rest);
    // A stable sort: the order of the object stays among equals.
    blocks.sort_by_key(|block| match (block.gravity, block.was_proven()) {
        (BlockGravity::Broken, true) => 0,
        (BlockGravity::Broken, false) => 1,
        (BlockGravity::Waits, true) => 2,
        (BlockGravity::Waits, false) => 3,
    });
    // An Event from before the deletion says nothing of it.
    let warning = warning.filter(|said| said.at.is_some_and(|at| at >= facts.requested_at));
    let mut unread = facts.unread.clone();
    if let Some(read) = hidden_pods(facts, &finalizers, state)
        && !unread.contains(&read)
    {
        unread.push(read);
    }
    Deletion {
        object: facts.object.clone(),
        kind_name: facts.kind_name.clone(),
        resource: facts.resource.clone(),
        read_at: now,
        requested_at: facts.requested_at,
        due_at: facts.due_at,
        grace_seconds: facts.grace_seconds,
        stuck: is_stuck(facts.due_at, now),
        more_finalizers: count(facts.finalizers.len().saturating_sub(MAX_FINALIZERS)),
        finalizers,
        blocks,
        said: warning
            .into_iter()
            .chain(&facts.said)
            .max_by_key(|said| said.at)
            .cloned(),
        unread,
    }
}

fn finalizers_of(facts: &DeletionFacts, state: &State) -> Vec<FinalizerHop> {
    let hop = |name: &str, known: Option<KnownFinalizer>| FinalizerHop {
        name: name.to_string(),
        known,
        controller: known.map(|known| controller_of(known, &facts.group, state)),
    };
    facts
        .keeps_content
        .then(|| hop("kubernetes", Some(KnownFinalizer::NamespaceContent)))
        .into_iter()
        .chain(
            facts
                .finalizers
                .iter()
                .take(MAX_FINALIZERS)
                .map(|name| hop(name, KnownFinalizer::named(name))),
        )
        .collect()
}

fn block(what: BlockKind, gravity: BlockGravity, certain: bool, finalizers: Vec<usize>) -> Block {
    Block {
        what,
        gravity,
        certain,
        finalizers,
    }
}

/// The indexes of the finalizers that are `known`.
fn those(finalizers: &[FinalizerHop], known: KnownFinalizer) -> Vec<usize> {
    let is = |(index, hop): (usize, &FinalizerHop)| (hop.known == Some(known)).then_some(index);
    finalizers.iter().enumerate().filter_map(is).collect()
}

/// What stands behind the object by its kind.
fn behind(facts: &DeletionFacts, finalizers: &[FinalizerHop], state: &State) -> Vec<Block> {
    use BlockGravity::{Broken, Waits};
    let of = |known: KnownFinalizer| those(finalizers, known);
    let mut blocks = Vec::new();
    let failed = |failed: &Option<Said>, held: Vec<usize>| {
        let said = failed.clone()?;
        let what = BlockKind::DeletionFailed { said };
        Some(block(what, Broken, true, held))
    };
    match &facts.behind {
        Behind::Nothing => {}
        Behind::Namespace {
            services,
            left,
            failed: refused,
        } => {
            let held = of(KnownFinalizer::NamespaceContent);
            for service in services {
                // One that answers now, or that could not be read: the Namespace may not have
                // been looked at again since.
                let down = service.said.is_some()
                    || (!service.exists && service.read == ChainRead::Listed);
                let what = BlockKind::ApiServiceDown {
                    service: service.clone(),
                };
                blocks.push(block(what, Broken, down, held.clone()));
            }
            blocks.extend(failed(refused, held.clone()));
            blocks.extend(left.clone().map(|left| {
                let what = BlockKind::ObjectsLeft { left };
                block(what, Waits, true, held)
            }));
        }
        Behind::Definition {
            left,
            failed: refused,
        } => {
            let held = of(KnownFinalizer::DefinitionCleanup);
            blocks.extend(failed(refused, held.clone()));
            blocks.extend(left.clone().map(|left| {
                let what = BlockKind::ObjectsLeft { left };
                block(what, Waits, true, held)
            }));
        }
        Behind::Pod {
            node,
            running,
            ended,
        } => match node {
            Some(Ok(node)) if !node.exists => {
                // Kubernetes removes the Pods of a Node that is gone, but for a finalizer.
                let gravity = if finalizers.is_empty() { Broken } else { Waits };
                let certain = finalizers.is_empty();
                let what = BlockKind::NodeDown { node: node.clone() };
                blocks.push(block(what, gravity, certain, Vec::new()));
            }
            Some(Ok(node)) if node.said.is_some() => {
                let what = BlockKind::NodeDown { node: node.clone() };
                blocks.push(block(what, Broken, true, Vec::new()));
            }
            Some(Ok(node)) if !ended && (finalizers.is_empty() || !running.is_empty()) => {
                let what = BlockKind::StillRunning {
                    node: node.key.clone(),
                    containers: running.clone(),
                };
                blocks.push(block(what, Waits, false, Vec::new()));
            }
            _ => {}
        },
        Behind::Volume {
            bound,
            claim,
            failed: refused,
        } => {
            blocks.extend(failed(refused, of(KnownFinalizer::VolumeDisk)));
            let held = of(KnownFinalizer::VolumeProtection);
            if *bound && !held.is_empty() {
                let what = BlockKind::ClaimBound {
                    claim: claim.clone(),
                };
                blocks.push(block(what, Waits, true, held));
            }
        }
        Behind::Application { failed: refused } => {
            blocks.extend(failed(refused, of(KnownFinalizer::ArgoResources)));
        }
    }
    // What an older list of Pods says is a lead.
    let live = pods_are_live(facts.object.namespace.as_deref(), state);
    let claim = of(KnownFinalizer::ClaimProtection);
    if !claim.is_empty()
        && let Some((pods, more)) = pods_of_claim(&facts.object, state)
    {
        let what = BlockKind::PodsUseClaim { pods, more };
        blocks.push(block(what, Waits, live, claim));
    }
    let foreground = of(KnownFinalizer::Foreground);
    let left = match &facts.owned {
        Owned::Left(left) if !left.objects.is_empty() => Some(left.clone()),
        Owned::Pods => owned_pods(facts, state),
        Owned::Left(_) | Owned::Unknown => None,
    };
    if let Some(left) = left {
        let what = BlockKind::ObjectsLeft { left };
        let certain = live || facts.owned != Owned::Pods;
        blocks.push(block(what, Waits, certain, foreground));
    }
    blocks
}

/// The finalizers nothing in `found` explains: by their controller when it does not run, else
/// by themselves.
fn by_finalizer(finalizers: &[FinalizerHop], found: &[Block]) -> Vec<Block> {
    use BlockGravity::{Broken, Waits};
    let mut blocks: Vec<Block> = Vec::new();
    for (index, finalizer) in finalizers.iter().enumerate() {
        if let Some(controller) = finalizer.controller.as_ref().filter(|hop| is_missing(hop)) {
            let known = blocks.iter_mut().find(|block| {
                matches!(&block.what, BlockKind::ControllerDown { controller: held }
                    if held == controller)
            });
            match known {
                Some(known) => known.finalizers.push(index),
                None => {
                    // No Pod at all may be another install: said, not called broken.
                    let gravity = if controller.seen.is_down() {
                        Broken
                    } else {
                        Waits
                    };
                    let what = BlockKind::ControllerDown {
                        controller: controller.clone(),
                    };
                    blocks.push(block(what, gravity, false, vec![index]));
                }
            }
            continue;
        }
        let explained = found.iter().any(|block| block.finalizers.contains(&index));
        if !explained {
            blocks.push(block(BlockKind::Finalizer, Waits, true, vec![index]));
        }
    }
    blocks
}

/// Whether the app looked for the Pods of a controller and found none that is ready.
fn is_missing(controller: &ControllerHop) -> bool {
    controller.seen.is_down() || matches!(controller.seen, ControllerSeen::NotFound { .. })
}

/// Why the Pods that keep the object cannot be known, when the cluster refuses to list them.
fn hidden_pods(
    facts: &DeletionFacts,
    finalizers: &[FinalizerHop],
    state: &State,
) -> Option<ChainRead> {
    let needed = facts.owned == Owned::Pods
        || !those(finalizers, KnownFinalizer::ClaimProtection).is_empty();
    let namespace = facts.object.namespace.as_deref();
    let refused = matches!(
        state.freshness_for(Kind::Pod, namespace),
        Freshness::Forbidden { .. }
    );
    (needed && refused).then(|| forbidden("list", "pods"))
}

/// Whether what the engine holds of the Pods of `namespace` is what the cluster has now.
fn pods_are_live(namespace: Option<&str>, state: &State) -> bool {
    state.freshness_for(Kind::Pod, namespace).is_live()
}

/// The Pods that use the claim `claim`, and how many more; `None` when none does. A Pod that
/// ended still holds it; one that has no Node yet does not.
fn pods_of_claim(claim: &ObjectKey, state: &State) -> Option<(Vec<PodUse>, u32)> {
    let mut pods: Vec<PodUse> = state
        .pods
        .iter()
        .filter(|(key, pod)| {
            key.namespace == claim.namespace
                && pod.node_name.is_some()
                && pod
                    .pvc_claims
                    .iter()
                    .any(|name| name.as_str() == claim.name)
        })
        .map(|(key, pod)| PodUse {
            key: key.clone(),
            status: display_status(pod).status,
            ended: pod.has_ended(),
            due_at: pod.meta.deleted_at,
        })
        .collect();
    let more = count(pods.len().saturating_sub(MAX_PODS));
    pods.truncate(MAX_PODS);
    (!pods.is_empty()).then_some((pods, more))
}

/// The Pods the object of `facts` owns; `None` when the engine holds none.
fn owned_pods(facts: &DeletionFacts, state: &State) -> Option<LeftHop> {
    let owns = |pod: &Pod| {
        pod.meta
            .owner_references
            .iter()
            .any(|owner| owner.controller && owner.uid.to_string() == facts.uid)
    };
    let objects: Vec<LeftObject> = state
        .pods
        .iter()
        .filter(|(key, pod)| key.namespace == facts.object.namespace && owns(pod))
        .map(|(key, pod)| LeftObject {
            key: key.clone(),
            kind_name: Kind::Pod.as_str().to_string(),
            due_at: pod.meta.deleted_at,
            finalizers: Vec::new(),
        })
        .collect();
    let total = Some(count(objects.len()));
    (!objects.is_empty()).then(|| LeftHop {
        inside: LeftIn::Owner,
        kinds: vec![LeftKind {
            resource: "pods".to_string(),
            kind_name: Some(Kind::Pod.as_str().to_string()),
            count: total,
        }],
        objects: sorted(objects),
        total,
    })
}
