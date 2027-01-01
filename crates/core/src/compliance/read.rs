//! The reads of the rules: when the page opens, when the user asks again, and never by
//! themselves.
//!
//! - **Whole objects**, within the limits of `crate::upgrade`: 20 000 of a kind and 60 s for a
//!   list. A cluster has a few hundred rules.
//! - **The kinds of Gatekeeper** are as many as its models: [`MAX_CONSTRAINT_KINDS`] at most.
//! - **One refusal is one part less.** The others go on, and the page says which right is missing.
//! - **The engines** are found by the labels of their Deployments, in any namespace.

use std::sync::Arc;

use futures_util::StreamExt;
use futures_util::stream;
use kd_api::compliance::{
    ComplianceGap, ComplianceRead, GATEKEEPER_TEMPLATES, GATEKEEPER_TEMPLATES_GROUP,
    KYVERNO_EXCEPTIONS, PolicyEngine, PolicyFamily, PolicyTool, is_policy,
};
use kd_api::resources::KindList;
use kd_api::upgrade::GapWhy;
use kd_api::{Kind, ObjectKey};
use serde_json::Value;

use super::exception::Exception;
use super::gatekeeper::{Templates, read_constraint, read_template};
use super::kyverno::{read_exception, read_new, read_old};
use super::wire::{Definition, items};
use super::{engine, gatekeeper};
use crate::identity::CanICheck;
use crate::live::ApiTransport;
use crate::overview::probe::percent_encode;
use crate::upgrade::{Form, pages};

/// The most kinds of rules of Gatekeeper read.
pub const MAX_CONSTRAINT_KINDS: usize = 200;

/// The lists read at the same time.
const LISTS_AT_ONCE: usize = 4;

/// The Deployments of the cluster.
const DEPLOYMENTS: &str = "/apis/apps/v1/deployments";

/// What the objects of a kind are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Role {
    Rule(PolicyFamily),
    Exception(PolicyFamily),
    Template,
}

/// A kind of rules, of exceptions or of models the cluster serves.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PolicyKind {
    role: Role,
    /// Its Kubernetes kind.
    pub name: String,
    /// Its API group.
    pub group: String,
    /// The version the cluster prefers.
    pub version: String,
    /// Its name in the addresses.
    pub plural: String,
    /// Its objects live in a namespace.
    pub namespaced: bool,
    /// The kind of the keys of its objects.
    pub kind: Kind,
}

impl PolicyKind {
    fn list(&self, namespace: Option<&str>) -> String {
        let root = format!("/apis/{}/{}", self.group, self.version);
        match namespace {
            Some(namespace) => format!(
                "{root}/namespaces/{}/{}",
                percent_encode(namespace),
                self.plural
            ),
            None => format!("{root}/{}", self.plural),
        }
    }

    fn read(&self) -> ComplianceRead {
        match self.role {
            Role::Rule(_) => ComplianceRead::Rules,
            Role::Exception(_) => ComplianceRead::Exceptions,
            Role::Template => ComplianceRead::Templates,
        }
    }
}

/// The kinds the cluster serves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PolicyKinds {
    kinds: Vec<Arc<PolicyKind>>,
    /// Gatekeeper has more kinds of rules than those kept.
    more: bool,
}

impl PolicyKinds {
    /// Those of what discovery found.
    pub fn of(kinds: &KindList) -> PolicyKinds {
        let mut found = PolicyKinds::default();
        let mut constraints = 0usize;
        for kind in &kinds.kinds {
            let (group, plural) = (kind.group.as_str(), kind.plural.as_str());
            let family = PolicyFamily::of_group(group);
            let role = if group == GATEKEEPER_TEMPLATES_GROUP && plural == GATEKEEPER_TEMPLATES {
                Role::Template
            } else if let Some(family) = family.filter(|_| is_policy(group, plural)) {
                if family == PolicyFamily::Gatekeeper {
                    constraints += 1;
                    if constraints > MAX_CONSTRAINT_KINDS {
                        found.more = true;
                        continue;
                    }
                }
                Role::Rule(family)
            } else if let Some(family) = family.filter(|_| plural == KYVERNO_EXCEPTIONS) {
                Role::Exception(family)
            } else {
                continue;
            };
            found.kinds.push(Arc::new(PolicyKind {
                role,
                name: kind.name.clone(),
                group: kind.group.clone(),
                version: kind.version.clone(),
                plural: kind.plural.clone(),
                namespaced: kind.namespaced,
                kind: kind.kind,
            }));
        }
        found
    }

    /// Whether there is none: nothing is read then.
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    /// The tools they are of.
    fn tools(&self) -> Vec<PolicyTool> {
        let has = |tool: PolicyTool| {
            self.kinds.iter().any(|kind| match kind.role {
                Role::Rule(family) | Role::Exception(family) => family.tool() == tool,
                Role::Template => tool == PolicyTool::Gatekeeper,
            })
        };
        [PolicyTool::Kyverno, PolicyTool::Gatekeeper]
            .into_iter()
            .filter(|tool| has(*tool))
            .collect()
    }

    /// The version the exceptions of a family are served in.
    pub fn exception_version(&self, family: PolicyFamily) -> Option<&str> {
        self.kinds
            .iter()
            .find(|kind| kind.role == Role::Exception(family))
            .map(|kind| kind.version.as_str())
    }

    /// The kind of the keys of the rules of a Kubernetes kind.
    pub(super) fn key_kind(&self, family: PolicyFamily, name: &str) -> Option<Kind> {
        self.kinds
            .iter()
            .find(|kind| kind.role == Role::Rule(family) && kind.name == name)
            .map(|kind| kind.kind)
    }

    /// The same for the exceptions.
    pub(super) fn exception_kind(&self, family: PolicyFamily) -> Option<Kind> {
        self.kinds
            .iter()
            .find(|kind| kind.role == Role::Exception(family))
            .map(|kind| kind.kind)
    }
}

/// Something that was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRead {
    /// What.
    pub read: ComplianceRead,
    /// Its API group.
    pub group: String,
    /// Its name in the addresses.
    pub plural: String,
    /// The namespace, when only one was asked for.
    pub namespace: Option<String>,
    /// Why.
    pub why: GapWhy,
}

/// What was read of the rules.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Definitions {
    /// The rules.
    pub(super) rules: Vec<Definition>,
    /// The exceptions of Kyverno.
    pub(super) exceptions: Vec<Exception>,
    /// The engines.
    pub(super) engines: Vec<PolicyEngine>,
    /// What could not be read.
    pub missing: Vec<NotRead>,
    /// One of the lists could be, empty or not.
    pub answered: bool,
}

impl Definitions {
    /// How many rules there are.
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The uid of a rule or of an exception; `kinds` are those they were read of.
    pub fn uid_of(&self, kinds: &PolicyKinds, object: &ObjectKey) -> Option<String> {
        let role = kinds
            .kinds
            .iter()
            .find(|kind| kind.kind == object.kind)
            .map(|kind| (kind.role, kind.name.as_str()))?;
        let uid = match role {
            (Role::Rule(family), kind) => {
                let rule = self.rules.iter().find(|rule| {
                    rule.family == family
                        && rule.kind == kind
                        && rule.name == object.name
                        && rule.namespace == object.namespace
                })?;
                &rule.uid
            }
            (Role::Exception(family), _) => {
                let exception = self.exceptions.iter().find(|exception| {
                    exception.family == family
                        && exception.name == object.name
                        && object.namespace.as_ref() == Some(&exception.namespace)
                })?;
                &exception.uid
            }
            (Role::Template, _) => return None,
        };
        (!uid.is_empty()).then(|| uid.clone())
    }

    /// The namespace `tool` runs in.
    pub fn engine_namespace(&self, tool: PolicyTool) -> Option<&str> {
        self.engines
            .iter()
            .find(|engine| engine.tool == tool)?
            .namespace
            .as_deref()
    }
}

/// The objects of a list, whole.
async fn objects(
    transport: &dyn ApiTransport,
    path: &str,
    query: &str,
) -> Result<Vec<Value>, GapWhy> {
    pages(transport, path, query, Form::Whole, items, Some).await
}

/// What the Deployments of `tool` say.
pub(super) async fn read_engine(
    transport: &dyn ApiTransport,
    tool: PolicyTool,
) -> Result<PolicyEngine, GapWhy> {
    let query = format!("&labelSelector={}", percent_encode(engine::selector(tool)));
    let deployments = objects(transport, DEPLOYMENTS, &query).await?;
    Ok(engine::read_engine(tool, &deployments))
}

/// The rules of `kinds`, their exceptions and their engines. The rules that live in a namespace
/// are those of `namespaces`, or of all of them when none is given.
pub async fn read_definitions(
    transport: &dyn ApiTransport,
    kinds: &PolicyKinds,
    namespaces: &[String],
) -> Definitions {
    let mut found = Definitions::default();
    if kinds.is_empty() {
        return found;
    }
    // The models first: they say what the rules of Gatekeeper check.
    let mut templates = Templates::new();
    for kind in kinds
        .kinds
        .iter()
        .filter(|kind| kind.role == Role::Template)
    {
        match objects(transport, &kind.list(None), "").await {
            Ok(objects) => {
                found.answered = true;
                templates.extend(objects.iter().filter_map(read_template));
            }
            Err(why) => found.missing.push(not_read(kind, None, why)),
        }
    }
    let mut asked: Vec<(Arc<PolicyKind>, Option<String>)> = Vec::new();
    for kind in kinds
        .kinds
        .iter()
        .filter(|kind| kind.role != Role::Template)
    {
        // An exception can be in another namespace than what it covers.
        let by_namespace =
            matches!(kind.role, Role::Rule(_)) && kind.namespaced && !namespaces.is_empty();
        if by_namespace {
            asked.extend(
                namespaces
                    .iter()
                    .map(|namespace| (kind.clone(), Some(namespace.clone()))),
            );
        } else {
            asked.push((kind.clone(), None));
        }
    }
    let lists = stream::iter(asked)
        .map(|(kind, namespace)| async move {
            let read = objects(transport, &kind.list(namespace.as_deref()), "").await;
            (kind, namespace, read)
        })
        .buffered(LISTS_AT_ONCE);
    let engines = async {
        let mut read = Vec::new();
        for tool in kinds.tools() {
            read.push((tool, read_engine(transport, tool).await));
        }
        read
    };
    let (lists, engines) = tokio::join!(lists.collect::<Vec<_>>(), engines);
    for (kind, namespace, read) in lists {
        let objects = match read {
            Ok(objects) => objects,
            Err(why) => {
                found.missing.push(not_read(&kind, namespace, why));
                continue;
            }
        };
        found.answered = true;
        match kind.role {
            Role::Rule(family) => found.rules.extend(
                objects
                    .iter()
                    .filter_map(|object| read_rule(object, family, &kind.name, &templates)),
            ),
            Role::Exception(family) => found.exceptions.extend(
                objects
                    .iter()
                    .filter_map(|object| read_exception(object, family)),
            ),
            Role::Template => {}
        }
    }
    if kinds.more {
        found.missing.push(NotRead {
            read: ComplianceRead::Rules,
            group: kd_api::compliance::GATEKEEPER_GROUP.to_string(),
            plural: "*".to_string(),
            namespace: None,
            why: GapWhy::TooMuch,
        });
    }
    let mut unread = None;
    for (tool, read) in engines {
        match read {
            Ok(engine) => {
                found.answered = true;
                found.engines.push(engine);
            }
            Err(why) => {
                found.engines.push(PolicyEngine::unknown(tool));
                unread = Some(why);
            }
        }
    }
    found.missing.extend(unread.map(|why| NotRead {
        read: ComplianceRead::Engines,
        group: "apps".to_string(),
        plural: "deployments".to_string(),
        namespace: None,
        why,
    }));
    found
}

fn not_read(kind: &PolicyKind, namespace: Option<String>, why: GapWhy) -> NotRead {
    NotRead {
        read: kind.read(),
        group: kind.group.clone(),
        plural: kind.plural.clone(),
        namespace,
        why,
    }
}

/// Reads a rule, whatever its family. `None`: it is not one.
pub(super) fn read_rule(
    object: &Value,
    family: PolicyFamily,
    kind: &str,
    templates: &gatekeeper::Templates,
) -> Option<Definition> {
    match family {
        PolicyFamily::KyvernoOld => read_old(object, kind),
        PolicyFamily::Kyverno => read_new(object, kind),
        PolicyFamily::Gatekeeper => read_constraint(object, kind, templates),
    }
}

/// `missing` for the page: a refusal has the command that says the same, for `context`, and the
/// account when it is known.
pub fn gap(missing: &NotRead, context: &str, user: Option<&str>) -> ComplianceGap {
    let refused = missing.why == GapWhy::Forbidden;
    let resource = format!("{}.{}", missing.plural, missing.group);
    let check = CanICheck {
        verb: "list".to_string(),
        resource: resource.clone(),
        namespace: missing.namespace.clone(),
    };
    ComplianceGap {
        read: missing.read,
        resource,
        why: missing.why,
        namespace: missing.namespace.clone(),
        command: refused.then(|| check.command_line(Some(context))).flatten(),
        user: user.filter(|_| refused).map(str::to_string),
    }
}
