//! What a text of manifests creates: each object with its kind, its namespace and its
//! place in the order. Private: it reads the kinds of the cluster and kd-core.
//!
//! - The kind comes from discovery ([`KindList`]), by group and kind; the version is the one
//!   of the manifest. A kind the cluster did not serve when the app connected is
//!   `create.unknown_kind`, or `create.definition_first` when the same text defines it: its
//!   definition must be created, and served, before its objects.
//! - An object without a namespace goes to the one of the context, else to `default`: the
//!   popup says so. A cluster-scoped kind has none, whatever its manifest says.
//! - The Namespaces go first, then the CustomResourceDefinitions, then the order of the
//!   text. An object of a Namespace of the same text cannot be checked before it exists.
//! - Two manifests of one object are `create.duplicate`: the second would be refused.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use kd_api::codes::param;
use kd_api::create::{CreateObject, CreateProblem, DefaultedNamespace};
use kd_api::resources::KindList;
use kd_api::{Code, Params};
use kd_core::create::{CreateRequest, Manifest, read_manifests};
use serde_json::Value;

/// The namespace of an object that names none, when the context names none either.
const DEFAULT_NAMESPACE: &str = "default";

/// The group of the CustomResourceDefinitions.
const DEFINITIONS: &str = "apiextensions.k8s.io";

/// One object to create, as the popup shows it. `Debug` never prints the object.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CreateTarget {
    /// What the popup and the report show.
    pub(crate) shown: CreateObject,
    /// API group, empty for the core group.
    pub(crate) group: String,
    /// The version of the manifest.
    pub(crate) version: String,
    /// The plural name in URLs.
    pub(crate) plural: String,
    /// Whether it is a Secret: its answers keep no message.
    pub(crate) secret: bool,
    /// The object of the manifest.
    pub(crate) object: Value,
}

impl fmt::Debug for CreateTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "CreateTarget({:?})", self.shown)
    }
}

impl CreateTarget {
    /// The `POST` of this object: the dry run, or the real one.
    pub(crate) fn request(&self, dry_run: bool) -> CreateRequest {
        CreateRequest {
            group: self.group.clone(),
            version: self.version.clone(),
            plural: self.plural.clone(),
            namespace: self.shown.namespace.clone(),
            name: self.shown.name.clone(),
            kind_name: self.shown.kind_name.clone(),
            secret: self.secret,
            dry_run,
            object: self.object.clone(),
        }
    }
}

/// The objects of a text, in the order they are created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedCreate {
    pub(crate) objects: Vec<Arc<CreateTarget>>,
    pub(crate) defaulted: Option<DefaultedNamespace>,
}

/// What `text` creates, or every reason why it cannot be created as written.
pub(crate) fn resolve(
    kinds: &KindList,
    context_namespace: Option<&str>,
    text: &str,
) -> Result<ResolvedCreate, Vec<CreateProblem>> {
    let manifests = read_manifests(text).map_err(|refusals| {
        refusals
            .into_iter()
            .map(|refusal| CreateProblem {
                object: None,
                line: refusal.line,
                code: refusal.code,
                params: refusal.params,
                causes: Vec::new(),
            })
            .collect::<Vec<_>>()
    })?;
    let own_namespace = context_namespace
        .filter(|namespace| !namespace.is_empty())
        .unwrap_or(DEFAULT_NAMESPACE);
    let new_namespaces: BTreeSet<String> = manifests
        .iter()
        .filter(|manifest| is_namespace(manifest) && !manifest.generated)
        .map(|manifest| manifest.name.clone())
        .collect();
    let defined: BTreeSet<(String, String)> = manifests.iter().filter_map(defines).collect();
    let mut problems = Vec::new();
    let mut objects = Vec::new();
    let mut seen = BTreeSet::new();
    let mut defaulted: u32 = 0;
    for manifest in manifests {
        let rank = if is_namespace(&manifest) {
            0
        } else if is_definition(&manifest) {
            1
        } else {
            2
        };
        let kind = kinds
            .kinds
            .iter()
            .find(|kind| kind.group == manifest.group && kind.name == manifest.kind_name);
        let Some(kind) = kind else {
            let code = if defined.contains(&(manifest.group.clone(), manifest.kind_name.clone())) {
                Code::CreateDefinitionFirst
            } else {
                Code::CreateUnknownKind
            };
            let namespace = manifest.namespace.clone();
            problems.push(problem(shown(&manifest, namespace, false), code));
            continue;
        };
        let namespace = match (&manifest.namespace, kind.namespaced) {
            (_, false) => None,
            (Some(namespace), true) => Some(namespace.clone()),
            (None, true) => {
                defaulted += 1;
                Some(own_namespace.to_string())
            }
        };
        let unchecked = namespace
            .as_ref()
            .is_some_and(|namespace| new_namespaces.contains(namespace));
        let shown = shown(&manifest, namespace, unchecked);
        let target = CreateTarget {
            group: manifest.group,
            version: manifest.version,
            plural: kind.plural.clone(),
            secret: kind.is_secret(),
            object: manifest.object,
            shown,
        };
        // A namespace or a version that cannot go in the path is refused before anything.
        if target.request(true).build().is_none() {
            problems.push(problem(target.shown, Code::ProtectedInvalidTarget));
            continue;
        }
        let identity = (
            target.group.clone(),
            target.plural.clone(),
            target.shown.namespace.clone(),
            target.shown.name.clone(),
        );
        if !target.shown.generated && !seen.insert(identity) {
            problems.push(problem(target.shown, Code::CreateDuplicate));
            continue;
        }
        objects.push((rank, Arc::new(target)));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    // Stable: the order of the text is kept inside each rank.
    objects.sort_by_key(|(rank, _)| *rank);
    Ok(ResolvedCreate {
        objects: objects.into_iter().map(|(_, target)| target).collect(),
        defaulted: (defaulted > 0).then(|| DefaultedNamespace {
            namespace: own_namespace.to_string(),
            objects: defaulted,
        }),
    })
}

fn is_namespace(manifest: &Manifest) -> bool {
    manifest.group.is_empty() && manifest.kind_name == "Namespace"
}

fn is_definition(manifest: &Manifest) -> bool {
    manifest.group == DEFINITIONS && manifest.kind_name == "CustomResourceDefinition"
}

/// The group and the kind a CustomResourceDefinition defines.
fn defines(manifest: &Manifest) -> Option<(String, String)> {
    if !is_definition(manifest) {
        return None;
    }
    let text = |pointer: &str| {
        manifest
            .object
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    Some((text("/spec/group")?, text("/spec/names/kind")?))
}

/// What the popup shows of `manifest`.
fn shown(manifest: &Manifest, namespace: Option<String>, unchecked: bool) -> CreateObject {
    let api_version = if manifest.group.is_empty() {
        manifest.version.clone()
    } else {
        format!("{}/{}", manifest.group, manifest.version)
    };
    CreateObject {
        kind_name: manifest.kind_name.clone(),
        api_version,
        namespace,
        name: manifest.name.clone(),
        generated: manifest.generated,
        line: manifest.line,
        unchecked,
    }
}

/// `object` cannot be created, for `code`.
fn problem(object: CreateObject, code: Code) -> CreateProblem {
    CreateProblem {
        line: Some(object.line),
        params: params(&object),
        object: Some(object),
        code,
        causes: Vec::new(),
    }
}

/// The parameters of a problem of `object`: its version, its kind, its namespace, its name.
fn params(object: &CreateObject) -> Params {
    let mut params = Params::from([
        (param::KIND.to_string(), object.kind_name.clone()),
        (param::VERSION.to_string(), object.api_version.clone()),
        (param::NAME.to_string(), object.name.clone()),
    ]);
    if let Some(namespace) = &object.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params
}
