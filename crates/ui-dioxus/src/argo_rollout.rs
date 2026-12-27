//! The Rollout of Argo Rollouts open in the detail, without drawing: which orders its state
//! takes, the sentence of where it stands, its steps, its versions, its analyses, and what the
//! popup of an order says.
//!
//! The Rollout itself comes with its detail ([`depth`]). The numbers of its versions and its
//! analyses come after it, from two more reads of the host ([`Event::RolloutRunsUpdated`]);
//! the UI asks for nothing. A Rollout with nothing in progress and no analysis is not read
//! further: no event comes, and that is said, not waited for ([`Runs::NotAsked`]).

use kd_api::argo_rollout::{
    AnalysisRun, Plan, RolloutDepth, RolloutFacts, RolloutOrder, RolloutPhase, RolloutRuns,
    RolloutRunsState, RunMoment, RunPhase, StepKind, VersionSide, Why, percent,
};
use kd_api::detail::{DetailSummary, DetailTab, DetailView};
use kd_api::protected::ProtectedAction;
use kd_api::resources::CellValue;
use kd_api::rows::Severity;
use kd_api::{Command, Event, ObjectKey, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::argo_rollout::{self as words, keys};
use kd_catalog::format::chosen_duration;

use crate::actions::ObjectAction;
use crate::keys::{Effect, FocusTarget, select_tab};
use crate::source::Frame;
use crate::state::UiState;
use crate::text::display_safe;

/// How many analyses the Overview shows, the newest ones.
pub const FEW_RUNS: usize = 4;

/// The column of the phase in the list of Rollouts (kd-core names it).
const PHASE_COLUMN: &str = "Phase";

// ------------------------------------------------------------------ the orders

/// Where a Rollout stands, for the orders it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RolloutStage {
    /// Nothing comes, or nobody knows.
    #[default]
    Still,
    /// Nothing comes, and its manifest holds it (`spec.paused`).
    Held,
    /// A version comes.
    Moves,
    /// The version that came was aborted.
    Aborted,
}

/// Where `key` stands: its detail when it is held, else its row of the list shown.
pub fn stage_of(frame: &Frame, detail: Option<&DetailView>, key: &ObjectKey) -> RolloutStage {
    if let Some(depth) = detail.filter(|detail| &detail.key == key).and_then(depth) {
        return match depth.why {
            Some(Why::Aborted { .. }) => RolloutStage::Aborted,
            _ if depth.in_progress => RolloutStage::Moves,
            Some(Why::SpecPaused) => RolloutStage::Held,
            _ => RolloutStage::Still,
        };
    }
    let view = &frame.kind_view;
    let row = view.table.rows.iter().find(|row| &row.key == key);
    let phase = row.and_then(|row| row.cell_named(&view.columns, PHASE_COLUMN));
    let Some(CellValue::Text(phase)) = phase else {
        return RolloutStage::Still;
    };
    match RolloutPhase::of(phase) {
        RolloutPhase::Paused | RolloutPhase::Progressing => RolloutStage::Moves,
        RolloutPhase::Degraded => RolloutStage::Aborted,
        RolloutPhase::Healthy | RolloutPhase::Unknown => RolloutStage::Still,
    }
}

/// The orders a Rollout takes where it stands, in order. The host asks the cluster again: one
/// that does not apply any more is refused with its reason.
pub const fn orders(stage: RolloutStage) -> &'static [RolloutOrder] {
    match stage {
        RolloutStage::Still => &[RolloutOrder::Restart],
        RolloutStage::Held => &[RolloutOrder::Promote, RolloutOrder::Restart],
        RolloutStage::Moves => &[
            RolloutOrder::Promote,
            RolloutOrder::Abort,
            RolloutOrder::PromoteFull,
            RolloutOrder::Restart,
        ],
        RolloutStage::Aborted => &[RolloutOrder::Retry, RolloutOrder::Restart],
    }
}

/// Whether `action` is never on the line of a detail, only in its "⋯": the promotion that
/// skips every check, and a restart while something more urgent is there.
pub fn stays_folded(action: ObjectAction, all: &[ObjectAction]) -> bool {
    match action {
        ObjectAction::Rollout(RolloutOrder::PromoteFull) => true,
        ObjectAction::Rollout(RolloutOrder::Restart) => all.iter().any(
            |other| matches!(other, ObjectAction::Rollout(order) if *order != RolloutOrder::Restart),
        ),
        _ => false,
    }
}

/// The request of `order`: the host answers with its popup or why it cannot run.
pub fn request(rollout: &ObjectKey, order: RolloutOrder) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::OrderRollout {
            object: rollout.clone(),
            order,
        },
    }
}

// ------------------------------------------------------------------ what is held

/// Where the Rollout of `detail` stands, when it is one the host read.
pub fn depth(detail: &DetailView) -> Option<&RolloutDepth> {
    match &detail.summary {
        DetailSummary::Resource(summary) => summary.rollout.as_deref(),
        _ => None,
    }
}

/// What the host said of the analyses and the versions of a Rollout.
#[derive(Debug, Clone, PartialEq)]
pub struct RunsData {
    /// The Rollout.
    pub rollout: ObjectKey,
    /// Where the reads stand.
    pub state: RolloutRunsState,
}

/// Keeps the reads of `event` ([`Event::RolloutRunsUpdated`]).
pub fn apply(data: &mut Option<RunsData>, event: Event) {
    if let Event::RolloutRunsUpdated { update } = event {
        *data = Some(RunsData {
            rollout: update.key,
            state: update.state,
        });
    }
}

/// The analyses of the Rollout open in the detail.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Runs<'d> {
    /// Nothing comes and its strategy names none: they are not asked for.
    NotAsked,
    /// They are asked for.
    Reading,
    /// They are read.
    Read(&'d RolloutRuns),
}

impl<'d> Runs<'d> {
    /// What was read.
    pub fn read(self) -> Option<&'d RolloutRuns> {
        match self {
            Runs::Read(runs) => Some(runs),
            Runs::NotAsked | Runs::Reading => None,
        }
    }
}

/// The analyses of `rollout`, which stands at `depth`.
pub fn runs_of<'d>(
    data: &'d Option<RunsData>,
    rollout: &ObjectKey,
    depth: &RolloutDepth,
) -> Runs<'d> {
    match data.as_ref().filter(|data| data.rollout == *rollout) {
        Some(RunsData {
            state: RolloutRunsState::Read { runs },
            ..
        }) => Runs::Read(runs),
        None if !depth.in_progress && !depth.has_analyses => Runs::NotAsked,
        _ => Runs::Reading,
    }
}

/// The analysis chosen: the one named, else the newest.
pub fn chosen<'r>(runs: &'r RolloutRuns, name: Option<&str>) -> Option<&'r AnalysisRun> {
    name.and_then(|name| runs.runs.iter().find(|run| run.name == name))
        .or_else(|| runs.runs.first())
}

/// Shows the analysis `run` in its tab.
pub fn open_run(ui: &mut UiState, run: Option<String>) -> Vec<Effect> {
    let table = ui.active_table();
    let mut effects = select_tab(ui, table, DetailTab::Analyses);
    if let Some(detail) = ui.detail.as_mut() {
        detail.argo.run = run;
    }
    effects.push(Effect::Focus(FocusTarget::Detail));
    effects
}

// ------------------------------------------------------------------ where it stands

fn safe(value: &str) -> String {
    display_safe(value).into_owned()
}

/// `weight` of `whole`, as the reader sees it: `20 %`.
pub fn share(catalog: &Catalog, weight: u32, whole: u32) -> String {
    catalog.percent(percent(weight, whole))
}

/// What names an analysis: its templates.
pub fn run_name(run: &AnalysisRun) -> String {
    if run.templates.is_empty() {
        return safe(&run.name);
    }
    safe(&run.templates.join(", "))
}

/// The number of the version `side`, at the place `index` of the versions of `depth`: from
/// its ReplicaSet, else, for the one the template asks for, from the Rollout.
pub fn number_of(
    depth: &RolloutDepth,
    runs: Option<&RolloutRuns>,
    index: usize,
    side: &VersionSide,
) -> Option<u64> {
    runs.and_then(|runs| runs.revision(&side.hash))
        .or(depth.revision.filter(|_| index == 0))
}

/// "La version 13", or "La nouvelle version" while nobody knows its number.
fn the_version(catalog: &Catalog, depth: &RolloutDepth) -> String {
    match depth.revision {
        Some(revision) => {
            catalog.text_with(keys::THE_VERSION, &[("version", &revision.to_string())])
        }
        None => catalog.text(keys::THE_NEW),
    }
}

/// What the Overview says first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Said {
    /// Where it stands and why, in one sentence.
    pub lede: String,
    /// What it means for the traffic.
    pub sub: Option<String>,
    /// What the controller says, word for word.
    pub raw: Option<String>,
    /// It was aborted: a retry is the way on.
    pub aborted: bool,
    /// The analysis to look at.
    pub run: Option<String>,
}

/// The sentence of where the Rollout stands. `None` when there is nothing to say: it is
/// healthy, or the controller has not said why.
pub fn said(
    catalog: &Catalog,
    now: UnixMillis,
    depth: &RolloutDepth,
    runs: Option<&RolloutRuns>,
) -> Option<Said> {
    let why = depth.why.as_ref()?;
    let count = depth.step().map_or(0, |(_, count)| count);
    let age = |key: &str| {
        depth.since.map_or_else(String::new, |at| {
            catalog.text_with(key, &[("age", &catalog.age(at, now))])
        })
    };
    let step_text = |key: &str, step: u32| {
        catalog.text_with(
            key,
            &[("step", &step.to_string()), ("count", &count.to_string())],
        )
    };
    let failed = runs.and_then(RolloutRuns::failed);
    let version = the_version(catalog, depth);
    // An analysis that said neither yes nor no is the one to read.
    let mut run = runs
        .filter(|_| matches!(why, Why::Inconclusive { .. }))
        .and_then(|runs| {
            let mut runs = runs.runs.iter();
            runs.find(|run| run.phase == RunPhase::Inconclusive)
        })
        .map(|run| run.name.clone());
    let lede = match why {
        Why::StepPause { step, until } => {
            let (key, date) = match until {
                Some(until) => (
                    keys::SAY_STEP_PAUSE_UNTIL,
                    ("time", catalog.date_time(*until, now)),
                ),
                None => (keys::SAY_STEP_PAUSE, ("since", age(keys::SINCE))),
            };
            catalog.text_with(
                key,
                &[
                    ("step", &step.to_string()),
                    ("count", &count.to_string()),
                    (date.0, &date.1),
                ],
            )
        }
        Why::PreviewPause { until: Some(until) } => catalog.text_with(
            keys::SAY_PREVIEW_UNTIL,
            &[
                ("version", &version),
                ("time", &catalog.date_time(*until, now)),
            ],
        ),
        Why::PreviewPause { until: None } => catalog.text_with(
            keys::SAY_PREVIEW,
            &[("version", &version), ("since", &age(keys::SINCE))],
        ),
        Why::Inconclusive { step: Some(step) } => step_text(keys::SAY_INCONCLUSIVE_STEP, *step),
        Why::Inconclusive { step: None } => catalog.text(keys::SAY_INCONCLUSIVE),
        Why::SpecPaused => catalog.text(keys::SAY_SPEC_PAUSED),
        Why::Analysis { step } => step_text(keys::SAY_ANALYSIS, *step),
        Why::PrePromotion => catalog.text(keys::SAY_PRE_PROMOTION),
        Why::PostPromotion => catalog.text(keys::SAY_POST_PROMOTION),
        Why::Experiment { step } => step_text(keys::SAY_EXPERIMENT, *step),
        Why::Pods { step, ready, pods } => {
            let ready = u64::from(*ready);
            let pods = catalog.count(u64::from(*pods));
            match step {
                Some(step) => catalog.text_count(
                    keys::SAY_PODS_STEP,
                    ready,
                    &[
                        ("step", &step.to_string()),
                        ("steps", &count.to_string()),
                        ("pods", &pods),
                    ],
                ),
                None => {
                    let said = if depth.in_progress {
                        keys::SAY_PODS
                    } else {
                        keys::SAY_PODS_SAME
                    };
                    catalog.text_count(said, ready, &[("pods", &pods)])
                }
            }
        }
        Why::Aborted { by_analysis } => {
            let ago = age(keys::AGO);
            match failed.filter(|_| *by_analysis) {
                Some(failed) => {
                    run = Some(failed.name.clone());
                    let name = run_name(failed);
                    match failed.moment {
                        RunMoment::Step { step } if count > 0 => catalog.text_with(
                            keys::SAY_ABORTED_STEP,
                            &[
                                ("step", &step.to_string()),
                                ("count", &count.to_string()),
                                ("ago", &ago),
                                ("name", &name),
                            ],
                        ),
                        _ => catalog
                            .text_with(keys::SAY_ABORTED_RUN, &[("ago", &ago), ("name", &name)]),
                    }
                }
                None if *by_analysis => {
                    catalog.text_with(keys::SAY_ABORTED_ANALYSIS, &[("ago", &ago)])
                }
                None => catalog.text_with(keys::SAY_ABORTED, &[("ago", &ago)]),
            }
        }
        Why::Deadline => catalog.text(keys::SAY_DEADLINE),
        Why::InvalidSpec => catalog.text(keys::SAY_INVALID),
        Why::Degraded => catalog.text(keys::SAY_DEGRADED),
        Why::NotObserved => catalog.text(keys::SAY_NOT_OBSERVED),
    };
    let traffic = || {
        let weight = depth.actual.filter(|_| depth.in_progress)?;
        let key = if depth.by_pods {
            keys::SUB_PODS
        } else {
            keys::SUB_TRAFFIC
        };
        let weight = share(catalog, weight, depth.whole());
        Some(catalog.text_with(key, &[("version", &version), ("weight", &weight)]))
    };
    let sub = match why {
        Why::PreviewPause { .. } | Why::PrePromotion => Some(catalog.text(keys::SUB_PREVIEW)),
        Why::Aborted { .. } => Some(catalog.text(keys::SUB_ABORTED)),
        Why::PostPromotion | Why::InvalidSpec | Why::NotObserved => None,
        _ => traffic(),
    };
    let speaks = depth.phase == RolloutPhase::Degraded || matches!(why, Why::Inconclusive { .. });
    Some(Said {
        lede: words::tidy(&lede, catalog.locale()),
        sub,
        raw: depth.message.as_deref().filter(|_| speaks).map(safe),
        aborted: matches!(why, Why::Aborted { .. }),
        run,
    })
}

// ------------------------------------------------------------------ the steps

/// Where a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StairState {
    /// Done.
    Done,
    /// The one the Rollout is at.
    Now,
    /// The one where it was aborted.
    Stopped,
    /// To come.
    Next,
}

/// One column of the steps: as high as the weight it leaves.
#[derive(Debug, Clone, PartialEq)]
pub struct Stair {
    /// Its number, from 1; `None`: the end.
    pub number: Option<u32>,
    /// What it does.
    pub name: String,
    /// With what.
    pub what: String,
    /// The weight before it, in percent.
    pub from: f64,
    /// The weight it leaves, in percent.
    pub weight: f64,
    /// Where it stands.
    pub state: StairState,
}

/// What the step `kind` does it with.
fn step_what(catalog: &Catalog, kind: &StepKind, whole: u32) -> String {
    match kind {
        StepKind::Weight { weight } => share(catalog, *weight, whole),
        StepKind::Pause {
            seconds: Some(seconds),
        } => {
            let millis = i64::try_from(*seconds).unwrap_or(i64::MAX);
            chosen_duration(millis.saturating_mul(1_000))
        }
        StepKind::Pause { seconds: None } => catalog.text(keys::STEP_PAUSE_FOREVER),
        StepKind::Analysis { templates } => safe(&templates.join(", ")),
        StepKind::Plugin { name } => safe(name),
        StepKind::Experiment
        | StepKind::Scale
        | StepKind::HeaderRoute
        | StepKind::MirrorRoute
        | StepKind::Other => String::new(),
    }
}

/// The steps of the canary of `depth`, then its end. Empty without steps. After an abort the
/// Rollout has forgotten its step: the one of the analysis that failed stands for it, and
/// without one every step is to come.
pub fn stairs(catalog: &Catalog, depth: &RolloutDepth, runs: Option<&RolloutRuns>) -> Vec<Stair> {
    let Plan::Canary {
        steps,
        done,
        max_weight,
    } = &depth.plan
    else {
        return Vec::new();
    };
    if steps.is_empty() {
        return Vec::new();
    }
    let aborted = matches!(depth.why, Some(Why::Aborted { .. }));
    let stopped = runs
        .and_then(RolloutRuns::failed)
        .filter(|_| aborted)
        .and_then(|run| match run.moment {
            RunMoment::Step { step } => Some(step),
            _ => None,
        });
    let state = |number: u32| {
        if !depth.in_progress {
            return StairState::Done;
        }
        let (at, here) = match (aborted, stopped) {
            (true, Some(step)) => (step, StairState::Stopped),
            (true, None) => (0, StairState::Next),
            (false, _) => (done.saturating_add(1), StairState::Now),
        };
        match number.cmp(&at) {
            std::cmp::Ordering::Less => StairState::Done,
            std::cmp::Ordering::Equal => here,
            std::cmp::Ordering::Greater => StairState::Next,
        }
    };
    let mut from = 0.0;
    let mut stairs = Vec::with_capacity(steps.len() + 1);
    let mut number = 0;
    for step in steps {
        number += 1;
        let weight = percent(step.weight, *max_weight);
        stairs.push(Stair {
            number: Some(number),
            name: catalog.text(words::step(&step.kind)),
            what: step_what(catalog, &step.kind, *max_weight),
            from,
            weight,
            state: state(number),
        });
        from = weight;
    }
    stairs.push(Stair {
        number: None,
        name: catalog.text(keys::STEP_END),
        what: catalog.text(keys::STEP_END_WHAT),
        from,
        weight: 100.0,
        state: state(number + 1),
    });
    stairs
}

// ------------------------------------------------------------------ the analyses

/// When `run` runs: "étape 7", "en continu".
pub fn moment(catalog: &Catalog, run: &AnalysisRun) -> String {
    match run.moment {
        RunMoment::Step { step } => {
            catalog.text_with(keys::RUN_STEP, &[("step", &step.to_string())])
        }
        RunMoment::Background => catalog.text(keys::RUN_BACKGROUND),
        RunMoment::PrePromotion => catalog.text(keys::RUN_PRE_PROMOTION),
        RunMoment::PostPromotion => catalog.text(keys::RUN_POST_PROMOTION),
    }
}

/// The line under an analysis of a list: when it runs, then what stands out of it (the
/// measurements that failed, how many were made while it runs, else when it ended).
pub fn run_line(catalog: &Catalog, now: UnixMillis, run: &AnalysisRun) -> String {
    let bad = run
        .metrics
        .iter()
        .find(|metric| metric.phase.severity() == Severity::Failing && metric.failed > 0);
    let made: u32 = run
        .metrics
        .iter()
        .fold(0, |made, metric| made.saturating_add(metric.count));
    let rest = match (bad, run.ended_at) {
        (Some(metric), _) => Some(failures(catalog, metric)),
        (None, None) => Some(catalog.text_count(keys::RUN_MEASURES, u64::from(made), &[])),
        (None, Some(at)) => Some(catalog.text_with(keys::AGO, &[("age", &catalog.age(at, now))])),
    };
    [Some(moment(catalog, run)), rest]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// How many measurements of `metric` failed, of how many, and how many may.
pub fn failures(catalog: &Catalog, metric: &kd_api::argo_rollout::RunMetric) -> String {
    catalog.text_count(
        keys::RUN_FAILURES,
        u64::from(metric.failed),
        &[
            ("total", &metric.count.to_string()),
            ("allowed", &metric.allowed.to_string()),
        ],
    )
}

// ------------------------------------------------------------------ the popup

/// One row "before → after" of the popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRow {
    /// Its label.
    pub label: String,
    /// The value now; `None`: nothing to compare with.
    pub before: Option<String>,
    /// The value after.
    pub after: String,
    /// What to know of it.
    pub note: Option<String>,
}

/// A value the popup waits for.
const WAITED: &str = "…";

/// What the popup of `order` changes, in rows. `facts`: what the host read, `None` while it
/// reads: the rows the detail (`held`) lets expect are there at once, so that nothing moves.
/// `stable`: the number of the version to go back to, when it is known.
pub fn change_rows(
    catalog: &Catalog,
    order: RolloutOrder,
    facts: Option<&RolloutFacts>,
    held: Option<&RolloutDepth>,
    stable: Option<u64>,
) -> Vec<ChangeRow> {
    let version = |before: Option<String>, after: String| ChangeRow {
        label: catalog.text(kd_catalog::rollout::keys::VERSION),
        before,
        after,
        note: None,
    };
    let step_row = |before: Option<String>, after: String, note: Option<String>| ChangeRow {
        label: catalog.text(keys::ROW_STEP),
        before,
        after,
        note,
    };
    let traffic_row = |by_pods: bool, before: String, after: String, note: Option<String>| {
        let label = if by_pods {
            keys::ROW_PODS
        } else {
            keys::ROW_TRAFFIC
        };
        ChangeRow {
            label: catalog.text(label),
            before: Some(before),
            after,
            note,
        }
    };
    let wait = || Some(WAITED.to_string());
    let Some(facts) = facts else {
        let mut rows = vec![version(None, WAITED.to_string())];
        let steps = held.is_some_and(|depth| depth.in_progress && depth.step().is_some());
        if steps && !matches!(order, RolloutOrder::Abort | RolloutOrder::Restart) {
            rows.push(step_row(wait(), WAITED.to_string(), None));
        }
        if let Some(depth) = held.filter(|depth| {
            depth.wanted.is_some() && depth.in_progress && order != RolloutOrder::Restart
        }) {
            rows.push(traffic_row(
                depth.by_pods,
                WAITED.to_string(),
                WAITED.to_string(),
                None,
            ));
        }
        return rows;
    };
    let mut rows = Vec::new();
    if let Some(revision) = facts.revision {
        let new = revision.to_string();
        let stable = stable
            .filter(|stable| *stable != revision && order != RolloutOrder::Restart)
            .map(|stable| stable.to_string());
        rows.push(match (order, stable) {
            // The traffic goes back.
            (RolloutOrder::Abort, Some(stable)) => version(Some(new), stable),
            (_, stable) => version(stable, new),
        });
    }
    if let Some(step) = &facts.step {
        let after = match step.to {
            Some(to) => to.to_string(),
            None => catalog.text(keys::ROW_END),
        };
        let count = catalog.text_with(keys::ROW_STEP_OF, &[("count", &step.count.to_string())]);
        rows.push(step_row(
            step.from.map(|from| from.to_string()),
            after,
            Some(count),
        ));
    }
    if let Some((from, to)) = facts.weight {
        rows.push(traffic_row(
            facts.by_pods,
            share(catalog, from, facts.max_weight),
            share(catalog, to, facts.max_weight),
            Some(catalog.text(keys::ROW_TO_NEW)),
        ));
    }
    rows
}

/// What `order` does, in plain lines: the traffic first. That the Rollout is being read
/// while `facts` are not there.
pub fn effects(
    catalog: &Catalog,
    order: RolloutOrder,
    facts: Option<&RolloutFacts>,
) -> Vec<String> {
    let Some(facts) = facts else {
        return vec![catalog.text(keys::READING)];
    };
    let say = |key: &str| catalog.text(key);
    let stops = || {
        facts
            .stops_at
            .map(|step| catalog.text_with(keys::EFFECT_STOPS, &[("step", &step.to_string())]))
    };
    let mut lines = Vec::new();
    match order {
        RolloutOrder::Promote if !facts.canary => lines.push(say(if facts.switched {
            keys::EFFECT_SWITCHED
        } else {
            keys::EFFECT_SWITCH
        })),
        RolloutOrder::Promote => {
            let ends = facts.step.as_ref().is_some_and(|step| step.to.is_none());
            match facts.weight {
                _ if ends => lines.push(say(keys::EFFECT_LAST)),
                Some((from, to)) => {
                    let key = match (from == to, facts.by_pods) {
                        (false, false) => keys::EFFECT_WEIGHT,
                        (false, true) => keys::EFFECT_WEIGHT_PODS,
                        (true, false) => keys::EFFECT_SAME_WEIGHT,
                        (true, true) => keys::EFFECT_SAME_PODS,
                    };
                    let weight = share(catalog, to, facts.max_weight);
                    lines.push(catalog.text_with(key, &[("weight", &weight)]));
                }
                None => {}
            }
            if !ends {
                lines.push(stops().unwrap_or_else(|| say(keys::EFFECT_RUNS_ON)));
            }
        }
        RolloutOrder::PromoteFull => {
            lines.push(say(if facts.switched {
                keys::EFFECT_SWITCHED
            } else {
                keys::EFFECT_FULL
            }));
            if facts.step.is_some() {
                lines.push(say(keys::EFFECT_SKIPS));
            }
            if facts.skips_analyses {
                lines.push(say(keys::EFFECT_SKIPS_ANALYSES));
            }
        }
        RolloutOrder::Abort => {
            lines.push(say(match (facts.canary, facts.by_pods, facts.switched) {
                (true, true, _) => keys::EFFECT_ABORT_PODS,
                (true, false, _) | (false, _, true) => keys::EFFECT_ABORT,
                (false, _, false) => keys::EFFECT_ABORT_PREVIEW,
            }));
            lines.push(say(keys::EFFECT_ABORT_SPEC));
        }
        RolloutOrder::Retry => {
            lines.push(say(keys::EFFECT_RETRY));
            lines.extend(stops());
        }
        RolloutOrder::Restart => {
            lines.push(say(keys::EFFECT_RESTART));
            lines.extend(facts.at_a_time.as_deref().map(|count| {
                catalog.text_with(keys::EFFECT_AT_A_TIME, &[("count", &safe(count))])
            }));
        }
    }
    lines
}

#[cfg(test)]
mod tests;
