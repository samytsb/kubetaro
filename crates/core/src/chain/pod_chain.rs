//! The chain of a Pod: "Why is this Pod not Ready?".
//!
//! From the Pod, the chain follows its Secret and ConfigMap references; ESO is the deep
//! branch of a Secret. Rules, by priority (see [`kd_api::codes::RULE_PRIORITY`]):
//! - Secret absent: certain only with a live Secret watch or a targeted GET 404;
//! - key absent with sync failed, key not mapped, cause undetermined;
//! - stale Secret (a warning: the Pod runs with old values);
//! - ConfigMap absent or key absent (same rules, without the ESO branch);
//! - imagePullSecret: an error when the registry denied the pull, a warning when the
//!   pull Secret is absent or forbidden and a message names it, else nothing;
//! - forbidden link (403): the node is always shown, inferred from its referrer (the
//!   ExternalSecrets of a Secret from its ownerReferences, else from its name); its lead
//!   is an error only when a message names the object, else a probable warning;
//! - cause not tracked: the Pod fails and no rule explains it.
//!
//! A Secret or a ConfigMap is blamed only when a kubelet message or an Event names it.
//! An `optional: true` reference never gives an error.

use std::collections::BTreeSet;

use kd_api::chain::{Certainty, TrackSeverity};
use kd_api::codes::param;
use kd_api::{Code, Freshness, Kind, ObjectKey, Params, UnixMillis};

use crate::model::{ConfigMapMeta, KeyNames, Pod, SecretMeta, State};

use super::draft::{ChainDraft, EdgeDraft, Finding, FixDraft, NodeDraft, fix, params};
use super::eso_branch::{
    EsoBranch, add_branch_findings, add_eso_branch, check_can_i_fix, forbidden_finding,
    forbidden_writers, has_unmanaged_target, object_params, scope_certainty, writers_of,
};
use super::evidence::PodEvidence;
use super::lookup::{Presence, certainty_of, lookup, node_freshness, weakest};
use super::pod_node::{PodFacts, add_owner_and_siblings, pod_facts, pod_node};
use super::references::{Reference, pod_references};

/// Words of an image pull message that mean the registry refused the credentials.
const ACCESS_DENIED_WORDS: &[&str] = &["unauthorized", "denied", "authentication required"];

/// Everything the rules of one Pod chain read.
struct PodContext<'a> {
    state: &'a State,
    start: &'a ObjectKey,
    facts: PodFacts,
    evidence: PodEvidence<'a>,
    now: UnixMillis,
}

impl PodContext<'_> {
    /// The end of every track: the object, then the starting Pod.
    fn downstream(&self, target: &ObjectKey) -> Vec<ObjectKey> {
        vec![target.clone(), self.start.clone()]
    }
}

/// Builds the chain of the Pod `start`.
pub(crate) fn pod_chain(
    state: &State,
    start: &ObjectKey,
    pod: &Pod,
    now: UnixMillis,
) -> ChainDraft {
    let namespace = start.namespace.as_deref().unwrap_or_default();
    let mut draft = ChainDraft::new(start);
    draft.cross_object(start);
    draft.cross(Kind::Event, start.namespace.as_deref());
    draft.add_node(pod_node(state, start, pod));
    add_owner_and_siblings(&mut draft, state, start, pod);

    let context = PodContext {
        state,
        start,
        facts: pod_facts(state, start, pod),
        evidence: PodEvidence::collect(state, start, pod),
        now,
    };
    let references = pod_references(namespace, pod);
    for target_references in references.chunk_by(|first, second| first.target == second.target) {
        let target = &target_references[0].target;
        for reference in target_references {
            draft.add_edge(reference_edge(start, reference));
        }
        match target.kind {
            Kind::Secret => add_secret_target(&mut draft, &context, target, target_references),
            Kind::ConfigMap => {
                add_config_map_target(&mut draft, &context, target, target_references);
            }
            _ => {}
        }
    }

    if !context.facts.healthy && !draft.has_error() {
        draft.add_finding(cause_untracked(&context));
    }
    draft
}

fn reference_edge(start: &ObjectKey, reference: &Reference) -> EdgeDraft {
    EdgeDraft {
        from: start.clone(),
        to: reference.target.clone(),
        code: reference.edge,
        key: reference.key.as_ref().map(|key| key.to_string()),
        container: reference.container.as_ref().map(|name| name.to_string()),
        optional: reference.optional,
    }
}

/// The references that can make the Pod fail: not optional, not `imagePullSecrets`.
fn required(references: &[Reference]) -> Vec<&Reference> {
    references
        .iter()
        .filter(|reference| !reference.optional && !reference.is_image_pull())
        .collect()
}

// ---- Secrets ----

/// The ExternalSecrets that write one Secret: those the chain can read, with their
/// branch, and those inferred because the ExternalSecrets of the namespace cannot be read.
struct SecretWriters<'a> {
    /// The readable writers, in key order.
    branches: Vec<EsoBranch<'a>>,
    /// The writers inferred from the Secret, because reading ExternalSecrets is
    /// forbidden (403), in key order.
    forbidden: Vec<ObjectKey>,
}

impl<'a> SecretWriters<'a> {
    /// The branch a track goes through: the first failing ExternalSecret, else the first
    /// one.
    fn preferred(&self) -> Option<&EsoBranch<'a>> {
        self.branches
            .iter()
            .find(|branch| branch.failing)
            .or_else(|| self.branches.first())
    }

    /// The first branch that may be the cause of a problem (see
    /// [`EsoBranch::is_suspect`]).
    fn suspect(&self) -> Option<&EsoBranch<'a>> {
        self.branches.iter().find(|branch| branch.is_suspect())
    }

    /// The upstream part of a track, cause first: through `branch` when there is one,
    /// else through the first forbidden writer, if any.
    fn upstream(&self, branch: Option<&EsoBranch<'_>>) -> Vec<ObjectKey> {
        match branch {
            Some(branch) => branch.upstream(),
            None => self.forbidden.iter().take(1).cloned().collect(),
        }
    }
}

/// Adds one Secret that the Pod references: its node, the ExternalSecrets that write it,
/// and the findings of its rules.
fn add_secret_target(
    draft: &mut ChainDraft,
    context: &PodContext<'_>,
    target: &ObjectKey,
    references: &[Reference],
) {
    let state = context.state;
    draft.cross_object(target);
    draft.cross(Kind::ExternalSecret, target.namespace.as_deref());
    let presence = lookup(state, &state.secrets, target);
    let freshness = node_freshness(state, target, &presence, context.now);
    let writers = add_writers(draft, context, target, presence.object());

    let required = required(references);
    let mut findings = secret_findings(context, target, &presence, &freshness, &required, &writers);
    findings.extend(image_pull_finding(
        context,
        target,
        references,
        &presence,
        certainty_of(&freshness),
    ));

    let unmanaged = writers.branches.is_empty()
        && writers.forbidden.is_empty()
        && has_unmanaged_target(state, target);
    let blames_target = findings.iter().any(|finding| is_missing_rule(finding.rule));
    if unmanaged && blames_target {
        findings.push(Finding {
            rule: Code::RuleSecretUnmanaged,
            severity: TrackSeverity::Warning,
            certainty: weakest(
                certainty_of(&freshness),
                external_secret_certainty(state, target),
            ),
            blamed: target.clone(),
            params: Params::new(),
            path: context.downstream(target),
            fixes: Vec::new(),
        });
    }

    let has_key_finding = findings
        .iter()
        .any(|finding| is_key_rule(finding.rule) && finding.blamed == *target);
    // With `creationPolicy: None` the node always says "not managed by ESO"; a missing
    // key then shows through the rule of the node.
    let reason = match &presence {
        Presence::Present(_) if unmanaged => Code::ReasonNotManagedByEso,
        Presence::Present(_) if has_key_finding => Code::ReasonKeyAbsent,
        Presence::Present(_) => Code::ReasonHealthy,
        Presence::Absent => Code::ReasonObjectAbsent,
        Presence::Forbidden => Code::ReasonObjectForbidden,
        Presence::Undecoded { .. } => Code::ReasonObjectUndecoded,
    };
    let mut node = NodeDraft::new(target.clone(), reason, freshness);
    if let Presence::Undecoded { api_version } = presence {
        node.undecoded_version = api_version.map(str::to_string);
    }
    draft.add_node(node);
    for finding in findings {
        draft.add_finding(finding);
    }
}

/// Adds the ExternalSecrets that write `target`: the readable ones with their branch,
/// its "writes" edge and its leads; and, when reading ExternalSecrets is forbidden (403),
/// the ones inferred from the Secret, as forbidden nodes with their "writes" edge.
fn add_writers<'a>(
    draft: &mut ChainDraft,
    context: &PodContext<'a>,
    target: &ObjectKey,
    secret: Option<&SecretMeta>,
) -> SecretWriters<'a> {
    let state = context.state;
    let downstream = context.downstream(target);
    let branches: Vec<EsoBranch<'a>> = writers_of(state, target, secret)
        .iter()
        .map(|(key, external_secret)| {
            add_eso_branch(draft, state, key, external_secret, context.now)
        })
        .collect();
    for branch in &branches {
        draft.add_edge(EdgeDraft::plain(&branch.key, target, Code::EdgeWrites));
        add_branch_findings(draft, state, branch, &downstream, TrackSeverity::Warning);
    }

    let forbidden: Vec<ObjectKey> = forbidden_writers(state, target, secret)
        .into_iter()
        .filter(|writer| branches.iter().all(|branch| branch.key != *writer))
        .collect();
    let scope_freshness = state.freshness_for(Kind::ExternalSecret, target.namespace.as_deref());
    for writer in &forbidden {
        draft.add_node(NodeDraft::new(
            writer.clone(),
            Code::ReasonObjectForbidden,
            scope_freshness.clone(),
        ));
        draft.add_edge(EdgeDraft::plain(writer, target, Code::EdgeWrites));
    }
    SecretWriters {
        branches,
        forbidden,
    }
}

/// The findings of one Secret, from what the state says about it.
fn secret_findings(
    context: &PodContext<'_>,
    target: &ObjectKey,
    presence: &Presence<'_, SecretMeta>,
    freshness: &Freshness,
    required: &[&Reference],
    writers: &SecretWriters<'_>,
) -> Vec<Finding> {
    let mut findings = forbidden_writer_findings(context, target, required, writers);
    match presence {
        Presence::Forbidden => {
            let upstream = writers.upstream(writers.suspect());
            findings.extend(forbidden_link_finding(context, target, required, upstream));
        }
        Presence::Absent => {
            if names_any(context, required) {
                findings.push(secret_missing(context, target, freshness, writers));
            }
        }
        Presence::Present(secret) => {
            let missing_keys = missing_key_findings(context, target, secret, required, writers);
            if missing_keys.is_empty()
                && let Some(failing) = writers.branches.iter().find(|branch| branch.failing)
            {
                findings.push(secret_stale(context, target, failing));
            }
            findings.extend(missing_keys);
        }
        Presence::Undecoded { .. } => {}
    }
    findings
}

/// Whether a kubelet message or an Event names the object of one of `references`.
fn names_any(context: &PodContext<'_>, references: &[&Reference]) -> bool {
    references
        .iter()
        .any(|reference| context.evidence.names_reference(reference))
}

/// The lead of a Secret or a ConfigMap that cannot be read (403), when the Pod fails and
/// reads it. Its node is always shown, but the lead is an error only when
/// a message names the object; otherwise it is a warning, and "cause not tracked"
/// stays the main track. The track starts with `upstream` (cause first).
fn forbidden_link_finding(
    context: &PodContext<'_>,
    target: &ObjectKey,
    required: &[&Reference],
    upstream: Vec<ObjectKey>,
) -> Option<Finding> {
    if context.facts.healthy || required.is_empty() {
        return None;
    }
    let severity = if names_any(context, required) {
        TrackSeverity::Error
    } else {
        TrackSeverity::Warning
    };
    let path = path_through(context, upstream, target);
    Some(forbidden_finding(target, severity, path))
}

/// One warning lead per ExternalSecret inferred because reading ExternalSecrets is
/// forbidden, when the Pod fails and reads the Secret it may write.
fn forbidden_writer_findings(
    context: &PodContext<'_>,
    target: &ObjectKey,
    required: &[&Reference],
    writers: &SecretWriters<'_>,
) -> Vec<Finding> {
    if context.facts.healthy || required.is_empty() {
        return Vec::new();
    }
    writers
        .forbidden
        .iter()
        .map(|writer| {
            let path = path_through(context, vec![writer.clone()], target);
            forbidden_finding(writer, TrackSeverity::Warning, path)
        })
        .collect()
}

/// A key used only to ask for the scope of the ExternalSecrets of a namespace.
fn external_secret_scope_key(target: &ObjectKey) -> ObjectKey {
    ObjectKey {
        kind: Kind::ExternalSecret,
        namespace: target.namespace.clone(),
        name: String::new(),
    }
}

/// Certain when the ExternalSecrets of the namespace of `target` are read live: every
/// verdict on a Secret depends on them, even when none writes it.
fn external_secret_certainty(state: &State, target: &ObjectKey) -> Certainty {
    scope_certainty(state, &external_secret_scope_key(target))
}

/// The rules that say the Secret (or a key of it) is missing.
fn is_missing_rule(rule: Code) -> bool {
    rule == Code::RuleSecretMissing || is_key_rule(rule)
}

/// The three "key absent" rules.
fn is_key_rule(rule: Code) -> bool {
    matches!(
        rule,
        Code::RuleKeyMissingSyncFailed | Code::RuleKeyUnmapped | Code::RuleKeyMissingUndetermined
    )
}

/// A track from `upstream` (cause first) through `target` down to the starting Pod.
fn path_through(
    context: &PodContext<'_>,
    upstream: Vec<ObjectKey>,
    target: &ObjectKey,
) -> Vec<ObjectKey> {
    let mut path = upstream;
    path.extend(context.downstream(target));
    path
}

fn secret_missing(
    context: &PodContext<'_>,
    target: &ObjectKey,
    freshness: &Freshness,
    writers: &SecretWriters<'_>,
) -> Finding {
    let branch = writers.preferred();
    let mut fixes = branch.map(|branch| branch.fixes(None)).unwrap_or_default();
    if fixes.is_empty() {
        fixes.push(fix(Code::FixCreateSecret, &object_params(target)));
    }
    Finding {
        rule: Code::RuleSecretMissing,
        severity: TrackSeverity::Error,
        certainty: weakest(
            certainty_of(freshness),
            external_secret_certainty(context.state, target),
        ),
        blamed: target.clone(),
        params: Params::new(),
        path: path_through(context, writers.upstream(branch), target),
        fixes,
    }
}

fn secret_stale(context: &PodContext<'_>, target: &ObjectKey, failing: &EsoBranch<'_>) -> Finding {
    Finding {
        rule: Code::RuleSecretStale,
        severity: TrackSeverity::Warning,
        certainty: weakest(
            scope_certainty(context.state, target),
            scope_certainty(context.state, &failing.key),
        ),
        blamed: target.clone(),
        params: Params::new(),
        path: path_through(context, failing.upstream(), target),
        fixes: failing.fixes(None),
    }
}

/// One finding per key that a required reference reads, that the Secret does not have,
/// and that a kubelet message or an Event names.
fn missing_key_findings(
    context: &PodContext<'_>,
    target: &ObjectKey,
    secret: &SecretMeta,
    required: &[&Reference],
    writers: &SecretWriters<'_>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let certainty = weakest(
        scope_certainty(context.state, target),
        external_secret_certainty(context.state, target),
    );
    for (reference, key) in missing_keys(&secret.keys, context, required) {
        let (rule, branch) = classify_missing_key(&writers.branches, key);
        findings.push(Finding {
            rule,
            severity: TrackSeverity::Error,
            certainty,
            blamed: target.clone(),
            params: key_params(reference, key),
            path: path_through(context, writers.upstream(branch), target),
            fixes: missing_key_fixes(context, rule, branch, reference, key),
        });
    }
    findings
}

/// The missing keys of a Secret or of a ConfigMap, each once, with the first reference that a
/// message names: of a key read by a variable and by a volume, the kubelet may name one only.
fn missing_keys<'r>(
    keys: &KeyNames,
    context: &PodContext<'_>,
    required: &[&'r Reference],
) -> Vec<(&'r Reference, &'r str)> {
    let mut seen_keys = BTreeSet::new();
    required
        .iter()
        .filter_map(|reference| Some((*reference, reference.key.as_deref()?)))
        .filter(|(reference, key)| {
            is_key_missing(keys, context, reference, key) && seen_keys.insert(*key)
        })
        .collect()
}

/// A key is missing when the object is not known to have it and a message names it.
fn is_key_missing(
    keys: &KeyNames,
    context: &PodContext<'_>,
    reference: &Reference,
    key: &str,
) -> bool {
    keys.contains(key) != Some(true) && context.evidence.names_key(reference, key)
}

/// Which "key absent" rule applies, and through which ExternalSecret.
fn classify_missing_key<'b, 'a>(
    branches: &'b [EsoBranch<'a>],
    key: &str,
) -> (Code, Option<&'b EsoBranch<'a>>) {
    let mapping: Vec<&EsoBranch<'a>> = branches
        .iter()
        .filter(|branch| branch.external_secret.maps_key(key))
        .collect();
    if let Some(failing) = mapping.iter().find(|branch| branch.failing) {
        return (Code::RuleKeyMissingSyncFailed, Some(*failing));
    }
    if let Some(first) = mapping.first() {
        return (Code::RuleKeyMissingUndetermined, Some(*first));
    }
    let open = branches.iter().find(|branch| {
        !branch.external_secret.data_from.is_empty() || branch.external_secret.has_template
    });
    if let Some(open) = open {
        return (Code::RuleKeyMissingUndetermined, Some(open));
    }
    match branches.first() {
        Some(first) => (Code::RuleKeyUnmapped, Some(first)),
        None => (Code::RuleKeyMissingUndetermined, None),
    }
}

fn key_params(reference: &Reference, key: &str) -> Params {
    let mut result = params(&[(param::KEY, key)]);
    if let Some(container) = &reference.container {
        result.insert(param::CONTAINER.to_string(), container.to_string());
    }
    result
}

fn missing_key_fixes(
    context: &PodContext<'_>,
    rule: Code,
    branch: Option<&EsoBranch<'_>>,
    reference: &Reference,
    key: &str,
) -> Vec<FixDraft> {
    match (rule, branch) {
        (Code::RuleKeyMissingSyncFailed, Some(branch)) => {
            let fixes = branch.fixes(Some(key));
            if fixes.is_empty() {
                vec![branch.inspect_remote_key_fix(Some(key))]
            } else {
                fixes
            }
        }
        (Code::RuleKeyUnmapped, Some(branch)) => {
            let mut pairs = object_params(&branch.key);
            pairs.push((param::KEY, key));
            vec![fix(Code::FixAddKeyToSpecData, &pairs)]
        }
        (_, Some(branch)) => vec![branch.inspect_remote_key_fix(Some(key))],
        (_, None) => vec![mark_optional_fix(context.start, reference, key)],
    }
}

fn mark_optional_fix(start: &ObjectKey, reference: &Reference, key: &str) -> FixDraft {
    let mut pairs = object_params(start);
    pairs.push((param::KEY, key));
    let mut draft = fix(Code::FixMarkOptional, &pairs);
    if let Some(container) = &reference.container {
        draft
            .params
            .insert(param::CONTAINER.to_string(), container.to_string());
    }
    draft
}

/// The imagePullSecret rule:
/// - an error when the registry denied the pull (the kubelet message says so);
/// - a warning when the pull Secret is absent or cannot be read and a message names it
///   (the kubelet Event "Unable to retrieve some image pull secrets (regcred)");
/// - nothing otherwise: a pull that fails for another reason (tag not found) does not
///   involve the pull Secret.
fn image_pull_finding(
    context: &PodContext<'_>,
    target: &ObjectKey,
    references: &[Reference],
    presence: &Presence<'_, SecretMeta>,
    certainty: Certainty,
) -> Option<Finding> {
    let reference = references
        .iter()
        .find(|reference| reference.is_image_pull())?;
    let denied = context
        .facts
        .image_pull_message
        .as_deref()
        .is_some_and(says_access_denied);
    let unreadable = matches!(presence, Presence::Absent | Presence::Forbidden);
    let severity = if denied {
        TrackSeverity::Error
    } else if unreadable && context.evidence.names_reference(reference) {
        TrackSeverity::Warning
    } else {
        return None;
    };
    let fixes = match presence {
        Presence::Absent => vec![fix(Code::FixCreateSecret, &object_params(target))],
        Presence::Forbidden => vec![check_can_i_fix(target)],
        _ => Vec::new(),
    };
    Some(Finding {
        rule: Code::RuleImagePullSecret,
        severity,
        certainty,
        blamed: target.clone(),
        params: Params::new(),
        path: context.downstream(target),
        fixes,
    })
}

fn says_access_denied(message: &str) -> bool {
    let lower = message.to_lowercase();
    ACCESS_DENIED_WORDS.iter().any(|word| lower.contains(word))
}

// ---- ConfigMaps (same rules, without the ESO branch) ----

/// Adds one ConfigMap that the Pod references: its node and the findings of its rules.
fn add_config_map_target(
    draft: &mut ChainDraft,
    context: &PodContext<'_>,
    target: &ObjectKey,
    references: &[Reference],
) {
    let state = context.state;
    draft.cross_object(target);
    let presence = lookup(state, &state.config_maps, target);
    let freshness = node_freshness(state, target, &presence, context.now);
    let required = required(references);
    let mut findings = Vec::new();
    match &presence {
        Presence::Forbidden => {
            findings.extend(forbidden_link_finding(
                context,
                target,
                &required,
                Vec::new(),
            ));
        }
        Presence::Absent => {
            if names_any(context, &required) {
                findings.push(Finding {
                    rule: Code::RuleConfigMapMissing,
                    severity: TrackSeverity::Error,
                    certainty: certainty_of(&freshness),
                    blamed: target.clone(),
                    params: Params::new(),
                    path: context.downstream(target),
                    fixes: vec![fix(Code::FixCreateConfigMap, &object_params(target))],
                });
            }
        }
        Presence::Present(config_map) => {
            findings.extend(missing_config_map_keys(
                context, target, config_map, &required,
            ));
        }
        Presence::Undecoded { .. } => {}
    }
    let reason = match &presence {
        Presence::Present(_) if !findings.is_empty() => Code::ReasonKeyAbsent,
        Presence::Present(_) => Code::ReasonHealthy,
        Presence::Absent => Code::ReasonObjectAbsent,
        Presence::Forbidden => Code::ReasonObjectForbidden,
        Presence::Undecoded { .. } => Code::ReasonObjectUndecoded,
    };
    let mut node = NodeDraft::new(target.clone(), reason, freshness);
    if let Presence::Undecoded { api_version } = presence {
        node.undecoded_version = api_version.map(str::to_string);
    }
    draft.add_node(node);
    for finding in findings {
        draft.add_finding(finding);
    }
}

fn missing_config_map_keys(
    context: &PodContext<'_>,
    target: &ObjectKey,
    config_map: &ConfigMapMeta,
    required: &[&Reference],
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (reference, key) in missing_keys(&config_map.keys, context, required) {
        let mut pairs = object_params(target);
        pairs.push((param::KEY, key));
        findings.push(Finding {
            rule: Code::RuleConfigMapKeyMissing,
            severity: TrackSeverity::Error,
            certainty: scope_certainty(context.state, target),
            blamed: target.clone(),
            params: key_params(reference, key),
            path: context.downstream(target),
            fixes: vec![fix(Code::FixAddKeyToConfigMap, &pairs)],
        });
    }
    findings
}

// ---- Fallback ----

/// "Cause not tracked: <kubelet message>": the Pod fails and no rule explains it. Without a
/// message to read, the parameters name its state: how the container ended, else the status of
/// the Pod.
fn cause_untracked(context: &PodContext<'_>) -> Finding {
    let facts = &context.facts;
    let mut finding_params = Params::new();
    if let Some(container) = &facts.container {
        finding_params.insert(param::CONTAINER.to_string(), container.to_string());
    }
    if facts.raw_message.is_none() {
        let ended = facts.exit_code.map(|code| {
            finding_params.insert(param::EXIT_CODE.to_string(), code.to_string());
            facts.condition_reason.as_deref().unwrap_or("Error")
        });
        let status = ended.unwrap_or(&facts.status).to_string();
        finding_params.insert(param::STATUS.to_string(), status);
    }
    Finding {
        rule: Code::RuleCauseUntracked,
        severity: TrackSeverity::Error,
        certainty: scope_certainty(context.state, context.start),
        blamed: context.start.clone(),
        params: finding_params,
        path: vec![context.start.clone()],
        fixes: Vec::new(),
    }
}
