//! What the readings of a rule have in common: the few fields every object has, and the texts,
//! cleaned and cut as those of the reports.

use kd_api::UnixMillis;
use kd_api::compliance::{
    ModeFixed, PolicyDoes, PolicyFamily, PolicyHealth, PolicyManager, PolicyMode, PolicyOverride,
    PolicyPart, PolicyStance, PolicyTargets,
};
use kd_api::scans::FlawSeverity;
use serde::Deserialize;
use serde_json::Value;

use crate::model::time::parse_rfc3339_millis;
use crate::rollout::argo_cd;
use crate::scans::{clean, message};

/// The most names kept of a list of kinds, of namespaces or of names.
pub(super) const MAX_NAMES: usize = 30;

/// The most parts kept of a rule.
pub(super) const MAX_PARTS: usize = 50;

/// A rule as it is written, before anybody says who breaks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub(super) family: PolicyFamily,
    /// Its Kubernetes kind.
    pub(super) kind: String,
    pub(super) namespace: Option<String>,
    pub(super) name: String,
    pub(super) uid: String,
    pub(super) title: String,
    pub(super) says: String,
    pub(super) severity: FlawSeverity,
    pub(super) does: PolicyDoes,
    pub(super) stance: PolicyStance,
    pub(super) parts: Vec<PolicyPart>,
    pub(super) overrides: Vec<PolicyOverride>,
    pub(super) offers: Vec<PolicyMode>,
    pub(super) fixed: Option<ModeFixed>,
    pub(super) health: PolicyHealth,
    pub(super) targets: PolicyTargets,
    pub(super) manager: Option<PolicyManager>,
    /// The engine looks at what exists already.
    pub(super) background: bool,
    /// What breaks it already can still be changed.
    pub(super) tolerates: bool,
    /// What the audit of Gatekeeper wrote in it.
    pub(super) audit: Option<Audit>,
    /// The namespaces a constraint leaves out, with their reasons.
    pub(super) excluded: Vec<(String, String)>,
}

/// What the audit of Gatekeeper wrote in a constraint.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Audit {
    /// When it ran; `None`: never.
    pub(super) at: Option<UnixMillis>,
    /// The violations, all counted.
    pub(super) total: u32,
    /// Those that are listed.
    pub(super) violations: Vec<Violation>,
}

/// A violation an audit lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Violation {
    /// The group of the object, when it is said.
    pub(super) group: Option<String>,
    pub(super) kind: String,
    pub(super) namespace: Option<String>,
    pub(super) name: String,
    pub(super) message: String,
}

/// The items of a page of a list, and the token of the next one. `None`: it is not a list, and
/// that is not an empty one.
pub(super) fn items(body: &[u8]) -> Option<(Vec<Value>, Option<String>)> {
    #[derive(Deserialize)]
    struct Page {
        kind: String,
        #[serde(default)]
        metadata: PageMeta,
        items: Option<Vec<Value>>,
    }
    #[derive(Default, Deserialize)]
    struct PageMeta {
        #[serde(rename = "continue")]
        next: Option<String>,
    }
    let page: Page = serde_json::from_slice(body).ok()?;
    if !page.kind.ends_with("List") {
        return None;
    }
    let next = page.metadata.next.filter(|next| !next.is_empty());
    Some((page.items.unwrap_or_default(), next))
}

/// The text at `pointer`, as it is written. `None`: there is none, or it is empty.
pub(super) fn raw<'v>(value: &'v Value, pointer: &str) -> Option<&'v str> {
    value
        .pointer(pointer)?
        .as_str()
        .filter(|text| !text.is_empty())
}

/// The text at `pointer`, cleaned; empty when there is none.
pub(super) fn words(value: &Value, pointer: &str) -> String {
    raw(value, pointer).map(clean).unwrap_or_default()
}

/// The entries of the list at `pointer`.
pub(super) fn list<'v>(value: &'v Value, pointer: &str) -> impl Iterator<Item = &'v Value> {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The texts of the list at `pointer`, cleaned and cut at [`MAX_NAMES`].
pub(super) fn names(value: &Value, pointer: &str) -> Vec<String> {
    list(value, pointer)
        .filter_map(Value::as_str)
        .map(clean)
        .take(MAX_NAMES)
        .collect()
}

/// Whether the value at `pointer` says something: neither `null` nor empty.
pub(super) fn says_something(value: &Value, pointer: &str) -> bool {
    match value.pointer(pointer) {
        None | Some(Value::Null) => false,
        Some(Value::Array(entries)) => !entries.is_empty(),
        Some(Value::Object(fields)) => !fields.is_empty(),
        Some(Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

/// The annotation `name` of an object.
pub(super) fn annotation<'v>(object: &'v Value, name: &str) -> Option<&'v str> {
    object
        .pointer("/metadata/annotations")?
        .get(name)?
        .as_str()
        .filter(|text| !text.is_empty())
}

/// The label `name` of an object.
pub(super) fn label<'v>(object: &'v Value, name: &str) -> Option<&'v str> {
    object
        .pointer("/metadata/labels")?
        .get(name)?
        .as_str()
        .filter(|text| !text.is_empty())
}

/// The time at `pointer`.
pub(super) fn time(value: &Value, pointer: &str) -> Option<UnixMillis> {
    parse_rfc3339_millis(raw(value, pointer)?).ok()
}

/// What an engine says at `pointer`: it can quote a value of an object.
pub(super) fn engine_words(value: &Value, pointer: &str) -> String {
    raw(value, pointer).map(message).unwrap_or_default()
}

/// Adds `more` to `names`, each once, up to [`MAX_NAMES`].
pub(super) fn add_names(names: &mut Vec<String>, more: Vec<String>) {
    for name in more {
        if names.len() < MAX_NAMES && !names.contains(&name) {
            names.push(name);
        }
    }
}

/// The tool that applied `object`, and would undo a change of it.
pub(super) fn manager(object: &Value) -> Option<PolicyManager> {
    if let Some(tracked) = argo_cd(object) {
        return Some(PolicyManager::ArgoCd {
            application: tracked.application,
        });
    }
    let flux = [
        "kustomize.toolkit.fluxcd.io/name",
        "helm.toolkit.fluxcd.io/name",
    ];
    if let Some(name) = flux.into_iter().find_map(|name| label(object, name)) {
        return Some(PolicyManager::Flux { name: clean(name) });
    }
    annotation(object, "meta.helm.sh/release-name").map(|release| PolicyManager::Helm {
        release: clean(release),
    })
}

/// The mode of a rule from those of its parts.
pub(super) fn stance_of(modes: impl IntoIterator<Item = PolicyMode>) -> PolicyStance {
    let mut modes = modes.into_iter();
    let Some(first) = modes.next() else {
        return PolicyStance::None;
    };
    let (mut strongest, mut same) = (first, true);
    for mode in modes {
        same &= mode == first;
        strongest = strongest.min(mode);
    }
    if same {
        PolicyStance::One(first)
    } else {
        PolicyStance::Mixed(strongest)
    }
}

/// Whether `pattern` stands for `name`: `*` is any text, `?` is one character.
pub(super) fn stands_for(pattern: &str, name: &str) -> bool {
    let (pattern, name): (Vec<char>, Vec<char>) =
        (pattern.chars().collect(), name.chars().collect());
    let (mut at, mut own) = (0, 0);
    // Where the last `*` was, and the first character it did not take.
    let mut star: Option<(usize, usize)> = None;
    while at < name.len() {
        match pattern.get(own) {
            Some('*') => {
                star = Some((own, at));
                own += 1;
            }
            Some(wanted) if *wanted == '?' || Some(wanted) == name.get(at) => {
                own += 1;
                at += 1;
            }
            _ => match star {
                Some((place, taken)) => {
                    star = Some((place, taken + 1));
                    own = place + 1;
                    at = taken + 1;
                }
                None => return false,
            },
        }
    }
    pattern
        .get(own..)
        .is_none_or(|rest| rest.iter().all(|left| *left == '*'))
}
