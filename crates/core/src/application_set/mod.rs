//! An ApplicationSet of Argo CD: the Applications it made, and why it makes none, or not the
//! ones expected ([`depth`]). From the object alone: no request, no Argo CD server.
//!
//! # Rules
//!
//! - **Why** comes from its conditions: `ErrorOccurred` with its reason and its message. When
//!   a generator or the template fails, Argo CD creates and updates nothing, and the
//!   Applications it made stay as they were.
//! - **No error, no Application** is said too: a generator that matches nothing writes no
//!   error. **No condition at all**: the controller has not seen the object.
//! - **Its Applications** are `status.resources` (Argo CD 2.12 and later), with their sync and
//!   their health; the ones of a progressive sync have their step and where they stand
//!   (`status.applicationStatus`).
//! - **A step `-1`** (Argo CD 3) is no step at all: Argo CD does not sync such an Application.
//! - **What can hold a password** never leaves this module: the parameters of the generators,
//!   the elements of a list, the values of the template. [`hide_set_values`] takes them out of
//!   the object the assistant reads.

#[cfg(test)]
mod tests;

use kd_api::application_set::{
    APPLICATION_SETS, ApplicationSetDepth, Generator, MAX_APPLICATIONS, MAX_GENERATORS,
    MadeApplication, SetWhy, StepState, SyncStep,
};
use kd_api::key::Kind;
use kd_api::resources::ResourceId;
use kd_api::resources::argo::GROUP;
use kd_api::rows::Severity;
use serde_json::{Value, json};

use crate::application::KeyOf;
use crate::argo_rollout::{array, number, said, text, time};
use crate::auth::sanitize::REDACTED;
use crate::operate::{shown, without_credentials};

/// The settings of a generator that are not the generator.
const SELECTOR: &str = "selector";

/// The most paths of a generator shown.
const MAX_PATHS: usize = 20;

/// Whether `kind` is the ApplicationSets of Argo CD.
pub fn is_application_set(kind: Kind) -> bool {
    kind == Kind::Resource(ResourceId::of(GROUP, APPLICATION_SETS))
}

/// What the ApplicationSet `set` (as read) makes, and why not more. `made`: the app holds an
/// Application that belongs to it. `key_of` gives the key of an Application.
pub fn depth(set: &Value, made: bool, key_of: KeyOf<'_>) -> ApplicationSetDepth {
    let steps = steps(set);
    let mut applications = applications(set);
    let own = text(set, "/metadata/namespace");
    for application in &mut applications {
        if application.namespace.is_none() {
            application.namespace.clone_from(&own);
        }
        application.key = key_of(
            GROUP,
            "Application",
            application.namespace.as_deref(),
            &application.name,
        );
    }
    applications.sort_by(|a, b| {
        (rank(a.severity()), &a.name, &a.namespace).cmp(&(
            rank(b.severity()),
            &b.name,
            &b.namespace,
        ))
    });
    let held = applications.len();
    // Argo CD can write a part of them only, and how many there are (3.2).
    let whole = number(set, "/status/resourcesCount")
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(held)
        .max(held);
    applications.truncate(MAX_APPLICATIONS);
    let more = u32::try_from(whole - applications.len()).unwrap_or(u32::MAX);
    let mut read = ApplicationSetDepth {
        generators: generators(set),
        more,
        // With no Application Argo CD writes no list either: only one of them proves that this
        // Argo CD writes none.
        listed: held > 0 || set.pointer("/status/resourcesCount").is_some() || !made,
        steps_off: !steps.is_empty()
            && !applications.is_empty()
            && array(set, "/status/applicationStatus").next().is_none()
            && condition(set, "RolloutProgressing").is_none(),
        steps,
        project: text(set, "/spec/template/spec/project").filter(|project| !project.contains("{{")),
        policy: text(set, "/spec/syncPolicy/applicationsSync"),
        applications,
        ..ApplicationSetDepth::default()
    };
    why(set, &mut read);
    read
}

fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Failing => 0,
        Severity::Warning => 1,
        Severity::Progressing => 2,
        Severity::Unknown => 3,
        Severity::Healthy => 4,
    }
}

/// The condition `kind` of `set`.
fn condition<'v>(set: &'v Value, kind: &str) -> Option<&'v Value> {
    array(set, "/status/conditions")
        .find(|held| held.get("type").and_then(Value::as_str) == Some(kind))
}

fn holds(condition: Option<&Value>) -> bool {
    condition
        .and_then(|held| held.get("status"))
        .and_then(Value::as_str)
        == Some("True")
}

/// Fills why `read` is where it is.
fn why(set: &Value, read: &mut ApplicationSetDepth) {
    let mut say = |why: SetWhy, held: Option<&Value>| {
        read.why = Some(why);
        read.reason = held.and_then(|held| shown(held.get("reason")));
        read.message = held.and_then(|held| said(held.get("message")));
        read.since = held.and_then(|held| time(held.get("lastTransitionTime")));
    };
    let error = condition(set, "ErrorOccurred");
    if holds(error) {
        let reason = error
            .and_then(|held| held.get("reason"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        say(why_of(reason), error);
        return;
    }
    if array(set, "/status/conditions").next().is_none() {
        // An old controller writes its list before its conditions: it has seen it then.
        if read.applications.is_empty() {
            say(SetWhy::NotSeen, None);
        }
        return;
    }
    if read.applications.is_empty() && read.more == 0 && read.listed {
        say(SetWhy::Empty, None);
        read.since = condition(set, "ResourcesUpToDate")
            .and_then(|held| time(held.get("lastTransitionTime")));
        return;
    }
    let waits = read
        .applications
        .iter()
        .any(|application| application.state == Some(StepState::Waiting));
    if !read.steps.is_empty() && waits {
        say(SetWhy::Waiting, condition(set, "RolloutProgressing"));
    }
}

/// Why, from the reason of an error.
fn why_of(reason: &str) -> SetWhy {
    match reason {
        "ApplicationGenerationFromParamsError" => SetWhy::Generator,
        "RenderTemplateParamsError" => SetWhy::Template,
        "ApplicationValidationError" => SetWhy::Invalid,
        "CreateApplicationError"
        | "UpdateApplicationError"
        | "DeleteApplicationError"
        | "RefreshApplicationError"
        | "SyncApplicationError" => SetWhy::Write,
        _ => SetWhy::Error,
    }
}

/// The Applications `set` made, as its status lists them, with their step.
fn applications(set: &Value) -> Vec<MadeApplication> {
    let mut made: Vec<MadeApplication> = array(set, "/status/resources")
        .filter(|held| held.get("kind").and_then(Value::as_str) == Some("Application"))
        .filter_map(|held| {
            Some(MadeApplication {
                name: text(held, "/name")?,
                namespace: text(held, "/namespace"),
                sync: text(held, "/status"),
                health: text(held, "/health/status"),
                message: said(held.pointer("/health/message")),
                ..MadeApplication::default()
            })
        })
        .collect();
    for held in array(set, "/status/applicationStatus") {
        let Some(name) = text(held, "/application") else {
            continue;
        };
        let place = match made.iter().position(|application| application.name == name) {
            Some(place) => place,
            // An Argo CD before 2.12 lists them here only.
            None => {
                made.push(MadeApplication {
                    name,
                    ..MadeApplication::default()
                });
                made.len() - 1
            }
        };
        let application = &mut made[place];
        // `-1`: no step takes it.
        application.step = text(held, "/step")
            .and_then(|step| step.parse().ok())
            .filter(|step| *step > 0);
        application.state = match held.get("status").and_then(Value::as_str) {
            Some("Waiting") => Some(StepState::Waiting),
            Some("Pending") => Some(StepState::Pending),
            Some("Progressing") => Some(StepState::Progressing),
            Some("Healthy") => Some(StepState::Healthy),
            _ => None,
        };
        application.message = said(held.get("message")).or(application.message.take());
    }
    made
}

/// The steps of the progressive sync of `set`.
fn steps(set: &Value) -> Vec<SyncStep> {
    if text(set, "/spec/strategy/type").as_deref() != Some("RollingSync") {
        return Vec::new();
    }
    array(set, "/spec/strategy/rollingSync/steps")
        .map(|step| SyncStep {
            labels: array(step, "/matchExpressions")
                .filter_map(|wanted| {
                    let values: Vec<String> = array(wanted, "/values")
                        .filter_map(|value| shown(Some(value)))
                        .collect();
                    let operator = match text(wanted, "/operator")?.as_str() {
                        "In" => "in",
                        "NotIn" => "notin",
                        _ => return None,
                    };
                    let key = text(wanted, "/key")?;
                    Some(format!("{key} {operator} ({})", values.join(", ")))
                })
                .collect(),
            at_a_time: step.get("maxUpdate").and_then(|most| match most {
                Value::Number(most) => Some(most.to_string()),
                other => shown(Some(other)),
            }),
        })
        .collect()
}

/// The generators of `set`, each one followed by the ones it is made of.
fn generators(set: &Value) -> Vec<Generator> {
    let mut read = Vec::new();
    for entry in array(set, "/spec/generators") {
        generator(entry, false, &mut read);
    }
    read.truncate(MAX_GENERATORS);
    read
}

fn generator(entry: &Value, nested: bool, read: &mut Vec<Generator>) {
    let Some((kind, body)) = entry.as_object().and_then(|fields| {
        fields
            .iter()
            .find(|(name, value)| name.as_str() != SELECTOR && !value.is_null())
    }) else {
        return;
    };
    let source = text(body, "/repoURL")
        .map(|url| without_credentials(&url))
        .or_else(|| text(body, "/configMapRef/name"))
        .or_else(|| text(body, "/configMapRef"))
        .or_else(|| forge(body));
    let list = kind == "list";
    read.push(Generator {
        kind: kd_api::text::display_safe(kind).into_owned(),
        source,
        revision: text(body, "/revision"),
        paths: array(body, "/directories")
            .chain(array(body, "/files"))
            .filter(|path| path.get("exclude").and_then(Value::as_bool) != Some(true))
            .filter_map(|path| text(path, "/path"))
            .take(MAX_PATHS)
            .collect(),
        elements: list.then(|| u32::try_from(array(body, "/elements").count()).unwrap_or(u32::MAX)),
        selected: entry.get(SELECTOR).is_some_and(|value| !blank(value))
            || body.get(SELECTOR).is_some_and(|value| !blank(value)),
        nested,
    });
    // The parts of a matrix or of a merge.
    for part in array(body, "/generators") {
        if read.len() >= MAX_GENERATORS {
            return;
        }
        generator(part, true, read);
    }
}

/// What a generator of a forge reads: `github · acme/shop`.
fn forge(body: &Value) -> Option<String> {
    let (name, forge) = body
        .as_object()?
        .iter()
        .find(|(name, value)| value.is_object() && !matches!(name.as_str(), "values" | SELECTOR))?;
    let first = |names: &[&str]| names.iter().find_map(|name| shown(forge.get(*name)));
    let owner = first(&["organization", "owner", "group", "project", "workspace"]);
    let repository = first(&["repo", "repoSlug"]);
    let place = match (owner, repository) {
        (Some(owner), Some(repository)) => format!("{owner}/{repository}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => return None,
    };
    Some(format!("{} · {place}", kd_api::text::display_safe(name)))
}

fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// The cell "Status" of the list.
pub(crate) fn status_cell(set: &Value) -> Value {
    let read = depth(set, false, &|_, _, _, _| None);
    match read.why {
        Some(why) if why.fails() => json!("Error"),
        Some(SetWhy::NotSeen) => Value::Null,
        Some(SetWhy::Empty) => json!("Empty"),
        Some(SetWhy::Waiting) => json!("Progressing"),
        _ if holds(condition(set, "RolloutProgressing")) => json!("Progressing"),
        _ => json!("Up to date"),
    }
}

/// The cell "Applications" of the list.
pub(crate) fn count_cell(set: &Value) -> Value {
    let read = depth(set, false, &|_, _, _, _| None);
    json!(read.count())
}

/// The severity of an ApplicationSet of the list, from its cell "Status".
pub(crate) fn severity(status: Option<&str>) -> Severity {
    match status {
        Some("Error") => Severity::Failing,
        Some("Empty") => Severity::Warning,
        Some("Progressing") => Severity::Progressing,
        Some("Up to date") => Severity::Healthy,
        _ => Severity::Unknown,
    }
}

/// Replaces what the generators and the template of an ApplicationSet can hold of a password
/// with `[REDACTED]` in `object`: how many there were. Any other object is left as it is; the
/// settings of a source of the template are the matter of
/// [`crate::application::hide_source_settings`].
pub fn hide_set_values(object: &mut Value) -> u32 {
    let mut hidden = 0u32;
    if object
        .pointer("/spec/generators")
        .is_none_or(|list| !list.is_array())
    {
        return hidden;
    }
    if let Some(generators) = object.pointer_mut("/spec/generators") {
        hidden = hidden.saturating_add(hide_generator_values(generators));
    }
    if let Some(patch) = object
        .pointer_mut("/spec/templatePatch")
        .filter(|patch| !blank(patch))
    {
        *patch = json!(REDACTED);
        hidden = hidden.saturating_add(1);
    }
    hidden
}

fn hide_generator_values(value: &mut Value) -> u32 {
    match value {
        Value::Object(fields) => fields
            .iter_mut()
            .map(|(name, value)| {
                let typed = matches!(
                    name.as_str(),
                    "elements" | "elementsYaml" | "values" | "parameters" | "params"
                );
                if typed && !blank(value) {
                    *value = json!(REDACTED);
                    1
                } else {
                    hide_generator_values(value)
                }
            })
            .fold(0, u32::saturating_add),
        Value::Array(items) => items
            .iter_mut()
            .map(hide_generator_values)
            .fold(0, u32::saturating_add),
        _ => 0,
    }
}
