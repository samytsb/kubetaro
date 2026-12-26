//! The ApplicationSet open in the detail, without drawing: the sentence of why it creates
//! nothing, or not what was expected, and the rows of the Applications it made, by step when
//! its progressive sync has some.
//!
//! Everything comes from the ApplicationSet itself ([`depth`]): neither the Overview nor the
//! tab sends anything.

use kd_api::UnixMillis;
use kd_api::application_set::{ApplicationSetDepth, MadeApplication, SetWhy, StepState};
use kd_api::detail::{DetailSummary, DetailView};
use kd_catalog::Catalog;
use kd_catalog::application_set::keys;
use kd_catalog::argo_rollout::{keys as shared, tidy};

use crate::text::display_safe;

/// How many Applications the Overview shows, the ones to look at first.
pub const FEW_APPLICATIONS: usize = 5;

/// How many names a line writes before it counts the rest.
const NAMES: usize = 3;

/// What the ApplicationSet of `detail` makes, when it is one the host read.
pub fn depth(detail: &DetailView) -> Option<&ApplicationSetDepth> {
    match &detail.summary {
        DetailSummary::Resource(summary) => summary.application_set.as_deref(),
        _ => None,
    }
}

fn safe(value: &str) -> String {
    display_safe(value).into_owned()
}

/// What the Overview says first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Said {
    /// Why it is where it is, in one sentence.
    pub lede: String,
    /// What it means for the Applications.
    pub sub: Option<String>,
    /// What Argo CD says, word for word: its reason, then its message.
    pub raw: Option<String>,
}

/// The sentence of an ApplicationSet that does not make what was expected. `None` when all is
/// well.
pub fn said(catalog: &Catalog, now: UnixMillis, depth: &ApplicationSetDepth) -> Option<Said> {
    let why = depth.why?;
    let since = depth.since.map_or_else(String::new, |at| {
        catalog.text_with(shared::SINCE, &[("age", &catalog.age(at, now))])
    });
    let mut tops = depth
        .generators
        .iter()
        .filter(|generator| !generator.nested);
    let lede = match why {
        SetWhy::Generator => match (tops.next(), tops.next()) {
            // The message names no generator: only one can be named here.
            (Some(only), None) => catalog.text_with(
                keys::SAY_GENERATOR,
                &[("kind", &safe(&only.kind)), ("since", &since)],
            ),
            _ => catalog.text_with(keys::SAY_GENERATORS, &[("since", &since)]),
        },
        SetWhy::Template => catalog.text_with(keys::SAY_TEMPLATE, &[("since", &since)]),
        SetWhy::Invalid => catalog.text(keys::SAY_INVALID),
        SetWhy::Write => catalog.text(keys::SAY_WRITE),
        SetWhy::Error => catalog.text(keys::SAY_ERROR),
        SetWhy::Empty => catalog.text(keys::SAY_EMPTY),
        SetWhy::NotSeen => catalog.text(keys::SAY_NOT_SEEN),
        SetWhy::Waiting => match depth.current_step() {
            Some(step) => catalog.text_with(
                keys::SAY_WAITING,
                &[
                    ("step", &step.to_string()),
                    ("count", &depth.steps.len().to_string()),
                ],
            ),
            None => catalog.text(keys::SAY_WAITING_UNKNOWN),
        },
    };
    let made = depth.count();
    let sub = match why {
        // Nothing is made nor changed: what is there stays as it was.
        SetWhy::Generator | SetWhy::Template if made > 0 => {
            Some(catalog.text_count(keys::SUB_KEPT, u64::try_from(made).unwrap_or(u64::MAX), &[]))
        }
        _ if why.fails() && made == 0 && depth.listed => Some(catalog.text(keys::SUB_NONE)),
        SetWhy::Empty => Some(catalog.text(keys::SUB_EMPTY)),
        SetWhy::NotSeen => Some(catalog.text(keys::SUB_NOT_SEEN)),
        SetWhy::Waiting => Some(catalog.text(keys::SUB_WAITING)),
        _ => None,
    };
    let raw = why.fails().then(|| raw(depth)).flatten();
    Some(Said {
        lede: tidy(&lede, catalog.locale()),
        sub,
        raw,
    })
}

/// The reason and the message of Argo CD, the reason once.
fn raw(depth: &ApplicationSetDepth) -> Option<String> {
    let reason = depth.reason.as_deref().map(safe);
    let message = depth.message.as_deref().map(safe);
    match (reason, message) {
        (Some(reason), Some(message)) if message.starts_with(&reason) => Some(message),
        (Some(reason), Some(message)) => Some(format!("{reason}: {message}")),
        (reason, message) => message.or(reason),
    }
}

/// One row of the Applications.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Item<'a> {
    /// The title of a step, from 1.
    Stage(u32),
    /// The title of the Applications no step takes.
    NoStage,
    /// An Application.
    Made(&'a MadeApplication),
}

/// Whether the Applications are shown by step: it has some, and Argo CD wrote the one of at
/// least one Application.
pub fn by_step(depth: &ApplicationSetDepth) -> bool {
    !depth.steps.is_empty()
        && depth
            .applications
            .iter()
            .any(|application| application.step.is_some())
}

/// The rows of the Applications, by step when there are some; the ones to look at first in
/// each. A step without an Application keeps its title.
pub fn items(depth: &ApplicationSetDepth) -> Vec<Item<'_>> {
    let made = |step: Option<u32>| {
        depth
            .applications
            .iter()
            .filter(move |application| application.step == step)
            .map(Item::Made)
    };
    if !by_step(depth) {
        return depth.applications.iter().map(Item::Made).collect();
    }
    let last = u32::try_from(depth.steps.len()).unwrap_or(u32::MAX);
    let mut items = Vec::new();
    for step in 1..=last {
        items.push(Item::Stage(step));
        items.extend(made(Some(step)));
    }
    // In no step, or in one the spec does not have any more.
    let others: Vec<Item<'_>> = depth
        .applications
        .iter()
        .filter(|application| application.step.is_none_or(|step| step == 0 || step > last))
        .map(Item::Made)
        .collect();
    if !others.is_empty() {
        items.push(Item::NoStage);
        items.extend(others);
    }
    items
}

/// What the next step waits for: its number, the one before, and the names of those that are
/// not healthy yet. `None` when nothing waits.
pub fn waits(depth: &ApplicationSetDepth) -> Option<(u32, u32, Vec<String>)> {
    let step = depth.current_step()?;
    let next = depth
        .applications
        .iter()
        .filter(|application| application.state == Some(StepState::Waiting))
        .filter_map(|application| application.step)
        .filter(|waiting| *waiting > step)
        .min()?;
    let names = depth
        .applications
        .iter()
        .filter(|application| application.step == Some(step))
        .filter(|application| application.state != Some(StepState::Healthy))
        .map(|application| safe(&application.name))
        .collect();
    Some((next, step, names))
}

/// The names of a line: the first ones, then how many others (`more`, already written).
pub fn few(names: &[String], more: impl Fn(usize) -> String) -> String {
    let shown = names.iter().take(NAMES).cloned().collect::<Vec<_>>();
    match names.len().saturating_sub(NAMES) {
        0 => shown.join(", "),
        left => format!("{} {}", shown.join(", "), more(left)),
    }
}

/// The word of Argo CD for where an Application stands in its step.
pub const fn state_word(state: StepState) -> &'static str {
    match state {
        StepState::Waiting => "Waiting",
        StepState::Pending => "Pending",
        StepState::Progressing => "Progressing",
        StepState::Healthy => "Healthy",
    }
}

#[cfg(test)]
mod tests;
