//! What the Deployments of the engines say: their version, whether they run, and where Kyverno
//! takes exceptions from. Its settings are the arguments of its containers.

use std::collections::BTreeSet;

use kd_api::compliance::{ExceptionPlace, PolicyEngine, PolicyTool};
use serde_json::Value;

use super::wire::{label, list, raw};
use crate::scans::clean;

/// The label that says which part of Kyverno a Deployment is.
const COMPONENT: &str = "app.kubernetes.io/component";

/// The one of Gatekeeper.
const GATEKEEPER_PART: &str = "control-plane";

/// The labels a list of the Deployments of an engine asks for.
pub(super) fn selector(tool: PolicyTool) -> &'static str {
    match tool {
        PolicyTool::Kyverno => {
            "app.kubernetes.io/component in (admission-controller,reports-controller)"
        }
        PolicyTool::Gatekeeper => "gatekeeper.sh/system=yes",
    }
}

fn containers(deployment: &Value) -> impl Iterator<Item = &Value> {
    list(deployment, "/spec/template/spec/containers")
}

/// Whether a Deployment is of `tool`: other products have an `admission-controller` too.
fn is_of(deployment: &Value, tool: PolicyTool) -> bool {
    match tool {
        PolicyTool::Kyverno => containers(deployment)
            .filter_map(|container| raw(container, "/image"))
            .any(|image| image.contains("kyverno")),
        PolicyTool::Gatekeeper => true,
    }
}

/// The version the tag of an image writes: `v1.19.2`, without its `v`. Without one, the label,
/// where the chart of Kyverno may write its own version.
fn version(deployment: &Value) -> Option<String> {
    let number = |text: &str| {
        let number = text.trim_start_matches('v');
        number
            .starts_with(|first: char| first.is_ascii_digit())
            .then(|| clean(number))
    };
    let of_image = containers(deployment)
        .filter_map(|container| raw(container, "/image"))
        .filter_map(|image| {
            let plain = image.split('@').next()?;
            let (path, tag) = plain.rsplit_once(':')?;
            // `registry:5000/kyverno`: a port, not a tag.
            (!tag.contains('/') && !path.is_empty()).then_some(tag)
        })
        .next();
    let of_label = || label(deployment, "app.kubernetes.io/version").and_then(number);
    of_image.and_then(number).or_else(of_label)
}

/// The first two numbers of a version.
fn minor(version: &str) -> Option<(u32, u32)> {
    let mut numbers = version.split(['.', '-', '+']).map(str::parse::<u32>);
    Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
}

/// Whether a Pod of the Deployment is ready. `None`: it says nothing.
fn runs(deployment: &Value) -> Option<bool> {
    let status = deployment.get("status")?;
    let ready = status
        .get("readyReplicas")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Some(ready > 0)
}

/// What a flag of a program of Go was given.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Flag {
    /// It is not there.
    Absent,
    /// It has no value: `--flag`.
    Bare,
    /// Its value.
    Given(String),
}

/// The flag `name` of the containers of `deployment`: `--name=value`, `-name value`.
fn flag(deployment: &Value, name: &str) -> Flag {
    let mut found = Flag::Absent;
    for container in containers(deployment) {
        let words: Vec<&str> = list(container, "/command")
            .chain(list(container, "/args"))
            .filter_map(Value::as_str)
            .collect();
        for (at, word) in words.iter().enumerate() {
            let Some(own) = word.strip_prefix('-') else {
                continue;
            };
            let own = own.strip_prefix('-').unwrap_or(own);
            // The last one wins, as in Go.
            if let Some((_, value)) = own.split_once('=').filter(|(own, _)| *own == name) {
                found = Flag::Given(value.to_string());
            } else if own == name {
                found = match words.get(at + 1).filter(|next| !next.starts_with('-')) {
                    Some(next) => Flag::Given((*next).to_string()),
                    None => Flag::Bare,
                };
            }
        }
    }
    found
}

/// Whether Kyverno takes exceptions. `None`: not known.
fn takes_exceptions(deployment: &Value, version: Option<&str>) -> Option<bool> {
    match flag(deployment, "enablePolicyException") {
        Flag::Bare => Some(true),
        Flag::Given(value) => match value.to_ascii_lowercase().as_str() {
            "true" | "t" | "1" => Some(true),
            "false" | "f" | "0" => Some(false),
            // A variable of the environment.
            _ => None,
        },
        // Its default changed twice.
        Flag::Absent => match minor(version?)? {
            (1, 11 | 12) => Some(true),
            (1, minor) if minor >= 13 => Some(false),
            _ => None,
        },
    }
}

/// Where Kyverno takes exceptions from, for the second family and for the first one: without a
/// namespace, the second takes them from everywhere and the first from nowhere.
fn places(deployment: &Value, version: Option<&str>) -> (ExceptionPlace, ExceptionPlace) {
    let same = |place: ExceptionPlace| (place.clone(), place);
    match takes_exceptions(deployment, version) {
        None => return same(ExceptionPlace::Unknown),
        Some(false) => return same(ExceptionPlace::Off),
        Some(true) => {}
    }
    match flag(deployment, "exceptionNamespace") {
        Flag::Absent | Flag::Bare => (ExceptionPlace::Anywhere, ExceptionPlace::NoNamespace),
        Flag::Given(name) if name.is_empty() => {
            (ExceptionPlace::Anywhere, ExceptionPlace::NoNamespace)
        }
        Flag::Given(name) if name == "*" => same(ExceptionPlace::Anywhere),
        Flag::Given(name) if name.contains('$') => same(ExceptionPlace::Unknown),
        Flag::Given(name) => same(ExceptionPlace::In(clean(&name))),
    }
}

/// What `deployments` say of `tool`.
pub(super) fn read_engine(tool: PolicyTool, deployments: &[Value]) -> PolicyEngine {
    let mut engine = PolicyEngine::unknown(tool);
    let own: Vec<&Value> = deployments
        .iter()
        .filter(|deployment| is_of(deployment, tool))
        .collect();
    let part = |deployment: &Value| {
        let name = match tool {
            PolicyTool::Kyverno => COMPONENT,
            PolicyTool::Gatekeeper => GATEKEEPER_PART,
        };
        label(deployment, name).unwrap_or_default().to_string()
    };
    let (guard, look) = match tool {
        PolicyTool::Kyverno => ("admission-controller", "reports-controller"),
        PolicyTool::Gatekeeper => ("controller-manager", "audit-controller"),
    };
    let find = |name: &str| own.iter().find(|deployment| part(deployment) == name);
    let namespaces: BTreeSet<&str> = own
        .iter()
        .filter_map(|deployment| raw(deployment, "/metadata/namespace"))
        .collect();
    engine.namespace = namespaces.into_iter().next().map(str::to_string);
    engine.guards = find(guard).and_then(|deployment| runs(deployment));
    engine.looks = find(look).and_then(|deployment| runs(deployment));
    let main = find(guard).or(own.first());
    if let Some(main) = main {
        engine.version = version(main);
        if tool == PolicyTool::Kyverno {
            (engine.exceptions, engine.exceptions_old) = places(main, engine.version.as_deref());
        }
    }
    if tool == PolicyTool::Gatekeeper {
        engine.exceptions = ExceptionPlace::Anywhere;
        engine.exceptions_old = ExceptionPlace::Anywhere;
    }
    engine
}
