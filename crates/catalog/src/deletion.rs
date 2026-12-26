//! The texts of the "Pourquoi ?" of an object that somebody deleted and that is still there:
//! what keeps it, what each finalizer waits for, who removes it, what stays behind when it is
//! removed by hand, and the two actions of that page. The words shared with the other
//! "Pourquoi ?" are in [`crate::why`] and [`crate::reach`]. Kubernetes words (a finalizer, a
//! Node, `Terminating`) are never translated.

use kd_api::deletion::KnownFinalizer;

/// The keys, each with its English text.
pub mod keys {
    /// "Reading what keeps it…": the line while the object is read.
    pub const READING: &str = "deletion.reading";
    /// "The deletion of {name}": the heading before it is read.
    pub const HEADING: &str = "deletion.heading";

    // What keeps it: the headline of the page.

    /// "{count} Pods still use {name}": counted: the Pods that use a claim.
    pub const TITLE_PODS: &str = "deletion.title.pods";
    /// "The claim {claim} is still bound to {name}": a volume still bound.
    pub const TITLE_BOUND: &str = "deletion.title.bound";
    /// "{count} objects remain in {name}": counted: what a Namespace still holds.
    pub const TITLE_LEFT_NAMESPACE: &str = "deletion.title.left_namespace";
    /// "{count} objects defined by {name} remain": counted: the objects of a
    /// CustomResourceDefinition.
    pub const TITLE_LEFT_DEFINITION: &str = "deletion.title.left_definition";
    /// "{name} waits for {count} objects that it owns": counted: what the object owns.
    pub const TITLE_LEFT_OWNER: &str = "deletion.title.left_owner";
    /// "{name} waits for objects that remain": the cluster did not say how many.
    pub const TITLE_LEFT_SOME: &str = "deletion.title.left_some";
    /// "The API {api} does not answer: {name} cannot be emptied": an APIService does not answer.
    pub const TITLE_API: &str = "deletion.title.api";
    /// "The API {api} did not answer the last time Kubernetes looked at {name}": it did not
    /// answer when Kubernetes last looked.
    pub const TITLE_API_LEAD: &str = "deletion.title.api_lead";
    /// "The deletion of {name} fails: {reason}": the cluster says that deleting failed.
    pub const TITLE_FAILED: &str = "deletion.title.failed";
    /// "The Node {node} does not answer: nothing says that {name} has stopped": the Node of a Pod
    /// does not answer.
    pub const TITLE_NODE: &str = "deletion.title.node";
    /// "The Node {node} no longer exists: nothing says that {name} has stopped": the Node of a
    /// Pod does not exist.
    pub const TITLE_NODE_GONE: &str = "deletion.title.node_gone";
    /// "{name} has not stopped on {node}": the Node answers, the Pod did not stop.
    pub const TITLE_RUNNING: &str = "deletion.title.running";
    /// "{controller} is not ready, and it is what lets {name} go": no Pod of the controller is
    /// ready.
    pub const TITLE_CONTROLLER: &str = "deletion.title.controller";
    /// "{controller} was not found, and it is what lets {name} go": no Pod has the label of the
    /// controller.
    pub const TITLE_CONTROLLER_MISSING: &str = "deletion.title.controller_missing";
    /// "{count} finalizers keep {name}": counted: nothing more is known.
    pub const TITLE_FINALIZER: &str = "deletion.title.finalizer";
    /// "Nothing the app can see keeps {name}": no finalizer, nothing seen.
    pub const TITLE_NOTHING: &str = "deletion.title.nothing";
    /// "{name} is being deleted": too early to say that it is stuck.
    pub const TITLE_RECENT: &str = "deletion.title.recent";

    // When.

    /// "Nothing is late: the app says that an object is stuck 2 minutes after the time it had to
    /// go": under the title of a deletion that has just begun.
    pub const RECENT: &str = "deletion.recent";
    /// "Deletion requested": the label of when it was asked for.
    pub const REQUESTED: &str = "deletion.requested";
    /// "{duration} ago": its value.
    pub const AGO: &str = "deletion.ago";
    /// "Grace period": the label of the grace period of a Pod.
    pub const GRACE: &str = "deletion.grace";
    /// "{grace}, over for {duration}": its value once it is over.
    pub const GRACE_OVER: &str = "deletion.grace_over";

    // What each step of the chain says.

    /// "As long as it exists, the volume stays": a Pod that uses a claim.
    pub const POD_HOLDS: &str = "deletion.pod_holds";
    /// "It ended, but it keeps the volume until it is deleted": a Pod that ended uses a claim all
    /// the same.
    pub const POD_ENDED: &str = "deletion.pod_ended";
    /// "The volume goes once this claim is deleted": the claim of a volume.
    pub const CLAIM_HOLDS: &str = "deletion.claim_holds";
    /// "Its own deletion is {duration} late": an object that remains and should have gone.
    pub const LEFT_LATE: &str = "deletion.left_late";
    /// "Kept by {finalizers}": an object that remains, kept by its finalizers.
    pub const LEFT_HELD: &str = "deletion.left_held";
    /// "It is being deleted": an object that remains and has just been deleted.
    pub const LEFT_GOING: &str = "deletion.left_going";
    /// "Its deletion has not been requested yet": an object that remains and that nobody deletes.
    pub const LEFT_UNASKED: &str = "deletion.left_unasked";
    /// "The app could not list them": objects that remain and could not be listed.
    pub const LEFT_UNNAMED: &str = "deletion.left_unnamed";
    /// "+{count} more objects": counted: the folded objects.
    pub const MORE_LEFT: &str = "deletion.more_left";
    /// "Served by the Service {service}": an APIService.
    pub const API_SERVED: &str = "deletion.api_served";
    /// "This APIService no longer exists": an APIService that does not exist.
    pub const API_GONE: &str = "deletion.api_gone";
    /// "It answers now: Kubernetes should look at the Namespace again": an APIService that
    /// answers again.
    pub const API_BACK: &str = "deletion.api_back";
    /// "Only its kubelet can say that the Pod has stopped": the Node of a Pod.
    pub const NODE_SAYS: &str = "deletion.node_says";
    /// "Kubernetes usually removes the Pods of a Node that no longer exists": the Node of a Pod
    /// does not exist.
    pub const NODE_GONE: &str = "deletion.node_gone";
    /// "{count} containers have not stopped: {containers}": counted: the containers that did not
    /// stop.
    pub const RUNNING: &str = "deletion.running";
    /// "It answers, and has not confirmed the end of the Pod": the containers stopped, the Pod is
    /// still there.
    pub const RUNNING_NONE: &str = "deletion.running_none";
    /// "It is what removes these finalizers": the controller of finalizers, counted.
    pub const CONTROLLER_REMOVES: &str = "deletion.controller_removes";
    /// "What the cluster says of its last attempt": what the cluster says of a deletion that
    /// fails.
    pub const SAID_LAST: &str = "deletion.said_last";
    /// "Unknown to the app": a finalizer the app does not know.
    pub const UNKNOWN: &str = "deletion.unknown";
    /// "Not found": the state of a controller or a Node that is not there.
    pub const NOT_FOUND: &str = "deletion.not_found";
    /// "{ready}/{total} Pods ready": the state of a controller.
    pub const PODS_READY: &str = "deletion.pods_ready";
    /// "Goes by itself once no Pod uses it": the claim itself.
    pub const THEN_CLAIM: &str = "deletion.then_claim";
    /// "Goes by itself once it is empty": the Namespace itself.
    pub const THEN_EMPTY: &str = "deletion.then_empty";
    /// "Goes by itself once they are gone": the object that waits for others.
    pub const THEN_OBJECTS: &str = "deletion.then_objects";
    /// "Its containers may still be running": a Pod whose Node does not answer.
    pub const THEN_POD: &str = "deletion.then_pod";
    /// "Goes by itself once its {count} finalizers are removed": any other object, counted: its
    /// finalizers.
    pub const THEN_FINALIZERS: &str = "deletion.then_finalizers";
    /// "It has no finalizer: Kubernetes should remove it by itself": no finalizer and nothing
    /// seen.
    pub const THEN_NOTHING: &str = "deletion.then_nothing";

    // The names of the edges, from the object up to what keeps it.

    /// "waits for the end of": the finalizer of a claim to a Pod.
    pub const EDGE_USED: &str = "deletion.edge.used";
    /// "kept by": an object to its finalizer.
    pub const EDGE_HELD: &str = "deletion.edge.held";
    /// "still contains": a Namespace to what it holds.
    pub const EDGE_CONTAINS: &str = "deletion.edge.contains";
    /// "waits for an answer from": a Namespace to an APIService.
    pub const EDGE_ANSWER: &str = "deletion.edge.answer";
    /// "removed by": a finalizer to its controller.
    pub const EDGE_REMOVED: &str = "deletion.edge.removed";
    /// "runs on": a Pod to its Node.
    pub const EDGE_RUNS: &str = "deletion.edge.runs";
    /// "still bound to": a volume to its claim.
    pub const EDGE_BOUND: &str = "deletion.edge.bound";
    /// "waits for": a finalizer or an object to what goes first.
    pub const EDGE_WAITS: &str = "deletion.edge.waits";
    /// "the cluster says": an object or a finalizer to what the cluster says.
    pub const EDGE_SAYS: &str = "deletion.edge.says";

    // The blocks under the chain.

    /// "What remains": the block of what a Namespace still holds.
    pub const LEFT_TITLE: &str = "deletion.left_title";
    /// "unknown number": a number the cluster did not give.
    pub const LEFT_UNCOUNTED: &str = "deletion.left_uncounted";
    /// "Finalizer": the title of the block of one finalizer, and a line of its popup.
    pub const FINALIZER: &str = "deletion.finalizer";
    /// "Its role": its first label.
    pub const WAITS_FOR: &str = "deletion.waits_for";
    /// "Removed by": its label.
    pub const REMOVED_BY: &str = "deletion.removed_by";
    /// "By hand": its label: what stays when it is removed by hand.
    pub const BY_HAND: &str = "deletion.by_hand";
    /// "Kubernetes itself ({controller})": a controller of Kubernetes.
    pub const BY_KUBERNETES: &str = "deletion.by_kubernetes";
    /// "{controller}. The app cannot see whether it runs": a controller the app cannot see.
    pub const BY_UNSEEN: &str = "deletion.by_unseen";
    /// "{controller}. No Pod has its usual label, {label}: it is gone, or installed another way":
    /// a controller without a Pod.
    pub const BY_MISSING: &str = "deletion.by_missing";
    /// "{controller} · {ready}/{total} Pods ready": a controller and its Pods.
    pub const BY_PODS: &str = "deletion.by_pods";
    /// "The app does not know this finalizer. Its domain, {domain}, only says who may have set
    /// it": a finalizer the app does not know.
    pub const BY_DOMAIN: &str = "deletion.by_domain";
    /// "The app does not know this finalizer, and its name does not say who set it": the same,
    /// without a domain.
    pub const BY_NOBODY: &str = "deletion.by_nobody";
    /// "{count} more finalizers are not shown": counted: the finalizers not shown.
    pub const MORE_FINALIZERS: &str = "deletion.more_finalizers";
    /// "{source} · {reason}: {message}": the last thing the cluster said is wrong with the
    /// object.
    pub const SAID: &str = "deletion.said";
    /// "Copy the command": the button that copies the kubectl command.
    pub const COPY: &str = "deletion.copy";

    // The two actions.

    /// "Remove this finalizer…": the button.
    pub const REMOVE_ACTION: &str = "deletion.remove.action";
    /// "Remove a finalizer: {kind} {name}": the title of its popup.
    pub const REMOVE_TITLE: &str = "deletion.remove.title";
    /// "Remove": its button.
    pub const REMOVE_SUBMIT: &str = "deletion.remove.submit";
    /// "Reading the finalizers…": its popup before the object was read.
    pub const REMOVE_READING: &str = "deletion.remove.reading";
    /// "Remaining": its line: the finalizers that stay.
    pub const REMOVE_LEFT: &str = "deletion.remove.left";
    /// "{count} other finalizers: the object will not go yet": counted: its value.
    pub const REMOVE_OTHERS: &str = "deletion.remove.others";
    /// "No other finalizer: the object disappears at once": its value when none stays.
    pub const REMOVE_NONE: &str = "deletion.remove.none";
    /// "A finalizer that is removed cannot be put back on an object being deleted.": the warning
    /// of the popup.
    pub const REMOVE_FINAL: &str = "deletion.remove.final";
    /// "Removing the finalizer of {name}…": the popup while the change is sent.
    pub const REMOVE_WAITING: &str = "deletion.remove.waiting";
    /// "Finalizer removed: {kind} {name}": the toast.
    pub const REMOVE_APPLIED: &str = "deletion.remove.applied";
    /// "Force the deletion": the block of a Pod whose Node does not answer, and the button of the
    /// popup.
    pub const FORCE: &str = "deletion.force.title";
    /// "Force the deletion…": the button.
    pub const FORCE_ACTION: &str = "deletion.force.action";
    /// "Force the deletion of {kind} {name}": the title of its popup.
    pub const FORCE_OBJECT: &str = "deletion.force.object";
    /// "The Pod would leave the list, but not necessarily the machine: a StatefulSet could start
    /// a second one on the same disk": what it does.
    pub const FORCE_RISK: &str = "deletion.force.risk";
    /// "The Node {node} has not said that the Pod stopped: its containers may still be running
    /// there": the first line of its popup.
    pub const FORCE_NODE: &str = "deletion.force.node";
    /// "What its controller had to clean up could stay, and the app cannot say what": a finalizer
    /// the app does not know, removed by hand.
    pub const BY_HAND_UNKNOWN: &str = "deletion.known.unknown.by_hand";
}

/// Every key of these texts (the counted ones without `.one` and `.other`), but those of
/// [`waits_key`] and [`by_hand_key`].
pub const ALL_KEYS: &[&str] = &[
    keys::READING,
    keys::HEADING,
    keys::TITLE_PODS,
    keys::TITLE_BOUND,
    keys::TITLE_LEFT_NAMESPACE,
    keys::TITLE_LEFT_DEFINITION,
    keys::TITLE_LEFT_OWNER,
    keys::TITLE_LEFT_SOME,
    keys::TITLE_API,
    keys::TITLE_API_LEAD,
    keys::TITLE_FAILED,
    keys::TITLE_NODE,
    keys::TITLE_NODE_GONE,
    keys::TITLE_RUNNING,
    keys::TITLE_CONTROLLER,
    keys::TITLE_CONTROLLER_MISSING,
    keys::TITLE_FINALIZER,
    keys::TITLE_NOTHING,
    keys::TITLE_RECENT,
    keys::RECENT,
    keys::REQUESTED,
    keys::AGO,
    keys::GRACE,
    keys::GRACE_OVER,
    keys::POD_HOLDS,
    keys::POD_ENDED,
    keys::CLAIM_HOLDS,
    keys::LEFT_LATE,
    keys::LEFT_HELD,
    keys::LEFT_GOING,
    keys::LEFT_UNASKED,
    keys::LEFT_UNNAMED,
    keys::MORE_LEFT,
    keys::API_SERVED,
    keys::API_GONE,
    keys::API_BACK,
    keys::NODE_SAYS,
    keys::NODE_GONE,
    keys::RUNNING,
    keys::RUNNING_NONE,
    keys::CONTROLLER_REMOVES,
    keys::SAID_LAST,
    keys::UNKNOWN,
    keys::NOT_FOUND,
    keys::PODS_READY,
    keys::THEN_CLAIM,
    keys::THEN_EMPTY,
    keys::THEN_OBJECTS,
    keys::THEN_POD,
    keys::THEN_FINALIZERS,
    keys::THEN_NOTHING,
    keys::EDGE_USED,
    keys::EDGE_HELD,
    keys::EDGE_CONTAINS,
    keys::EDGE_ANSWER,
    keys::EDGE_REMOVED,
    keys::EDGE_RUNS,
    keys::EDGE_BOUND,
    keys::EDGE_WAITS,
    keys::EDGE_SAYS,
    keys::LEFT_TITLE,
    keys::LEFT_UNCOUNTED,
    keys::FINALIZER,
    keys::WAITS_FOR,
    keys::REMOVED_BY,
    keys::BY_HAND,
    keys::BY_KUBERNETES,
    keys::BY_UNSEEN,
    keys::BY_MISSING,
    keys::BY_PODS,
    keys::BY_DOMAIN,
    keys::BY_NOBODY,
    keys::MORE_FINALIZERS,
    keys::SAID,
    keys::COPY,
    keys::REMOVE_ACTION,
    keys::REMOVE_TITLE,
    keys::REMOVE_SUBMIT,
    keys::REMOVE_READING,
    keys::REMOVE_LEFT,
    keys::REMOVE_OTHERS,
    keys::REMOVE_NONE,
    keys::REMOVE_FINAL,
    keys::REMOVE_WAITING,
    keys::REMOVE_APPLIED,
    keys::FORCE,
    keys::FORCE_ACTION,
    keys::FORCE_OBJECT,
    keys::FORCE_RISK,
    keys::FORCE_NODE,
    keys::BY_HAND_UNKNOWN,
];

/// Key of what a finalizer waits for ("Keeps the volume while a Pod uses it").
pub fn waits_key(known: KnownFinalizer) -> &'static str {
    match known {
        KnownFinalizer::NamespaceContent => "deletion.known.namespace_content.waits",
        KnownFinalizer::ClaimProtection => "deletion.known.claim_protection.waits",
        KnownFinalizer::VolumeProtection => "deletion.known.volume_protection.waits",
        KnownFinalizer::Foreground => "deletion.known.foreground.waits",
        KnownFinalizer::Orphan => "deletion.known.orphan.waits",
        KnownFinalizer::DefinitionCleanup => "deletion.known.definition_cleanup.waits",
        KnownFinalizer::LoadBalancer => "deletion.known.load_balancer.waits",
        KnownFinalizer::VolumeDisk => "deletion.known.volume_disk.waits",
        KnownFinalizer::VolumeAttachment => "deletion.known.volume_attachment.waits",
        KnownFinalizer::Snapshot => "deletion.known.snapshot.waits",
        KnownFinalizer::JobTracking => "deletion.known.job_tracking.waits",
        KnownFinalizer::ArgoResources => "deletion.known.argo_resources.waits",
        KnownFinalizer::ArgoHooks => "deletion.known.argo_hooks.waits",
        KnownFinalizer::ExternalSecret => "deletion.known.external_secret.waits",
        KnownFinalizer::PushSecret => "deletion.known.push_secret.waits",
        KnownFinalizer::SecretStore => "deletion.known.secret_store.waits",
        KnownFinalizer::AwsLoadBalancer => "deletion.known.aws_load_balancer.waits",
        KnownFinalizer::Karpenter => "deletion.known.karpenter.waits",
        KnownFinalizer::Flux => "deletion.known.flux.waits",
        KnownFinalizer::AcmeChallenge => "deletion.known.acme_challenge.waits",
    }
}

/// Key of what stays behind when a finalizer is removed by hand.
pub fn by_hand_key(known: KnownFinalizer) -> &'static str {
    match known {
        KnownFinalizer::NamespaceContent => "deletion.known.namespace_content.by_hand",
        KnownFinalizer::ClaimProtection => "deletion.known.claim_protection.by_hand",
        KnownFinalizer::VolumeProtection => "deletion.known.volume_protection.by_hand",
        KnownFinalizer::Foreground => "deletion.known.foreground.by_hand",
        KnownFinalizer::Orphan => "deletion.known.orphan.by_hand",
        KnownFinalizer::DefinitionCleanup => "deletion.known.definition_cleanup.by_hand",
        KnownFinalizer::LoadBalancer => "deletion.known.load_balancer.by_hand",
        KnownFinalizer::VolumeDisk => "deletion.known.volume_disk.by_hand",
        KnownFinalizer::VolumeAttachment => "deletion.known.volume_attachment.by_hand",
        KnownFinalizer::Snapshot => "deletion.known.snapshot.by_hand",
        KnownFinalizer::JobTracking => "deletion.known.job_tracking.by_hand",
        KnownFinalizer::ArgoResources => "deletion.known.argo_resources.by_hand",
        KnownFinalizer::ArgoHooks => "deletion.known.argo_hooks.by_hand",
        KnownFinalizer::ExternalSecret => "deletion.known.external_secret.by_hand",
        KnownFinalizer::PushSecret => "deletion.known.push_secret.by_hand",
        KnownFinalizer::SecretStore => "deletion.known.secret_store.by_hand",
        KnownFinalizer::AwsLoadBalancer => "deletion.known.aws_load_balancer.by_hand",
        KnownFinalizer::Karpenter => "deletion.known.karpenter.by_hand",
        KnownFinalizer::Flux => "deletion.known.flux.by_hand",
        KnownFinalizer::AcmeChallenge => "deletion.known.acme_challenge.by_hand",
    }
}

/// Every key [`waits_key`] and [`by_hand_key`] can give.
pub fn known_keys() -> Vec<&'static str> {
    KnownFinalizer::ALL
        .into_iter()
        .flat_map(|known| [waits_key(known), by_hand_key(known)])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    #[test]
    fn every_known_finalizer_has_its_own_two_sentences_in_every_locale() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            let texts: std::collections::BTreeSet<String> = known_keys()
                .into_iter()
                .map(|key| {
                    let text = catalog.text(key);
                    assert_ne!(text, key, "{locale}");
                    text
                })
                .collect();
            assert_eq!(texts.len(), known_keys().len(), "{locale}");
        }
    }
}
