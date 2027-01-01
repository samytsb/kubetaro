//! The chain while it is being built: nodes keyed by object, edges, findings and groups.
//!
//! Rules work on object keys only. [`super::assemble`] turns a draft into the final
//! [`kd_api::ChainDocument`], where nodes get their ids, roles and rules.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::chain::{StatusCount, TrackSeverity};
use kd_api::{Code, Freshness, Kind, ObjectKey, Params, Scope, UnixMillis};

use super::lookup::Sureness;

/// One node of the chain, before ids and roles are assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NodeDraft {
    /// The object.
    pub object: ObjectKey,
    /// Real Kubernetes kind of an owner node.
    pub owner_kind: Option<String>,
    /// State of the node (a `reason.*` code).
    pub reason: Code,
    /// Parameters of the reason, replaced by the parameters of the rule shown on the node.
    pub params: Params,
    /// Raw message copied from a sanitized [`crate::model::RawMessage`].
    pub raw_message: Option<String>,
    /// Time attached to the raw message.
    pub message_at: Option<UnixMillis>,
    /// Raw reason behind the state (condition, kubelet or Event reason), sanitized.
    pub condition_reason: Option<String>,
    /// Freshness of the data behind the node.
    pub freshness: Freshness,
    /// API version of an undecoded object.
    pub undecoded_version: Option<String>,
}

impl NodeDraft {
    /// A node with a reason and a freshness, and nothing else.
    pub fn new(object: ObjectKey, reason: Code, freshness: Freshness) -> Self {
        NodeDraft {
            object,
            owner_kind: None,
            reason,
            params: Params::new(),
            raw_message: None,
            message_at: None,
            condition_reason: None,
            freshness,
            undecoded_version: None,
        }
    }
}

/// One edge, from the referencing object to the referenced one.
///
/// The field order gives the sort order of edges in the document.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EdgeDraft {
    /// Referencing object.
    pub from: ObjectKey,
    /// Referenced object.
    pub to: ObjectKey,
    /// Edge label (an `edge.*` code).
    pub code: Code,
    /// Key named by the reference.
    pub key: Option<String>,
    /// Container that holds the reference.
    pub container: Option<String>,
    /// The reference is optional.
    pub optional: bool,
}

impl EdgeDraft {
    /// An edge without key, container or optional flag.
    pub fn plain(from: &ObjectKey, to: &ObjectKey, code: Code) -> Self {
        EdgeDraft {
            from: from.clone(),
            to: to.clone(),
            code,
            key: None,
            container: None,
            optional: false,
        }
    }
}

/// A fix proposed by a finding: a `fix.*` code and its parameters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FixDraft {
    /// The fix code.
    pub code: Code,
    /// Its parameters.
    pub params: Params,
}

/// One rule that fired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    /// The rule (a `rule.*` code).
    pub rule: Code,
    /// Severity of the track it gives.
    pub severity: TrackSeverity,
    /// How sure the verdict is.
    pub sureness: Sureness,
    /// The node whose sentence is the rule sentence.
    pub blamed: ObjectKey,
    /// Parameters of the rule sentence.
    pub params: Params,
    /// The nodes of the track, cause first and starting point last.
    pub path: Vec<ObjectKey>,
    /// Proposed fixes.
    pub fixes: Vec<FixDraft>,
}

/// A group of sibling objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupDraft {
    /// Members shown as nodes.
    pub members: Vec<ObjectKey>,
    /// Counts by status over every sibling, largest first.
    pub counts: Vec<StatusCount>,
}

/// A whole chain being built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChainDraft {
    /// The starting object.
    pub start: ObjectKey,
    /// Nodes by object; the map order gives the node ids.
    pub nodes: BTreeMap<ObjectKey, NodeDraft>,
    /// Edges, sorted and without duplicates.
    pub edges: BTreeSet<EdgeDraft>,
    /// Rules that fired, in any order.
    pub findings: Vec<Finding>,
    /// Sibling groups.
    pub groups: Vec<GroupDraft>,
    /// Source scopes the chain read, for the undecoded check, the
    /// global label and the dependencies of the chain.
    pub crossed: BTreeSet<Scope>,
    /// The scope of the siblings of the start, when it has some: a change of any object
    /// of this scope can change the group counts.
    pub siblings: Option<Scope>,
}

impl ChainDraft {
    /// An empty draft for `start`.
    pub fn new(start: &ObjectKey) -> Self {
        ChainDraft {
            start: start.clone(),
            nodes: BTreeMap::new(),
            edges: BTreeSet::new(),
            findings: Vec::new(),
            groups: Vec::new(),
            crossed: BTreeSet::new(),
            siblings: None,
        }
    }

    /// Adds a node; the first node added for an object wins.
    pub fn add_node(&mut self, node: NodeDraft) {
        self.nodes.entry(node.object.clone()).or_insert(node);
    }

    /// Adds an edge.
    pub fn add_edge(&mut self, edge: EdgeDraft) {
        self.edges.insert(edge);
    }

    /// Records a rule that fired.
    pub fn add_finding(&mut self, finding: Finding) {
        self.findings.push(finding);
    }

    /// Records that the chain read the source scope of `kind` in `namespace`.
    pub fn cross(&mut self, kind: Kind, namespace: Option<&str>) {
        self.crossed.insert(Scope {
            kind,
            namespace: namespace.map(str::to_string),
        });
    }

    /// Records that the chain read the source scope of the object `key`.
    pub fn cross_object(&mut self, key: &ObjectKey) {
        self.cross(key.kind, key.namespace.as_deref());
    }

    /// Whether a finding of error severity was recorded.
    pub fn has_error(&self) -> bool {
        self.findings
            .iter()
            .any(|finding| finding.severity == TrackSeverity::Error)
    }
}

/// Parameters built from name and value pairs.
pub(crate) fn params(pairs: &[(&str, &str)]) -> Params {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// A fix with parameters built from name and value pairs.
pub(crate) fn fix(code: Code, pairs: &[(&str, &str)]) -> FixDraft {
    FixDraft {
        code,
        params: params(pairs),
    }
}
