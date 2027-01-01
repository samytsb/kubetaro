//! A Rollout of Argo Rollouts in its detail: the sentence of where it stands, its steps as
//! high as the weight each one leaves, its versions, its analyses and their tab, then what the
//! popup of an order adds to the popup of one object ([`super::protected`]). What they say is
//! in [`crate::argo_rollout`].

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::argo_rollout::{
    AnalysisRun, Plan, RolloutDepth, RolloutOrder, RolloutPhase, RolloutPod, RolloutRuns,
    RunMetric, RunPhase, RunsRefused, VersionRole, VersionSide,
};
use kd_api::detail::{DetailTab, DetailView};
use kd_api::protected::{ConfirmationRequest, ProtectedAction, WriteFacts};
use kd_api::rows::Severity;
use kd_catalog::application::keys as argo;
use kd_catalog::argo_rollout::{self as words, keys};
use kd_catalog::keys as text;

use super::argo_tabs::{nothing, scroller};
use super::detail::section;
use super::protected::{guarded_class, reason_text};
use super::{View, icons};
use crate::actions::{ObjectAction, Surface};
use crate::argo_rollout::{
    self as logic, ChangeRow, FEW_RUNS, Runs, Stair, StairState, chosen, depth, number_of,
    run_name, runs_of,
};
use crate::argo_tabs::{List, RUN_ROW};
use crate::logs::line_window;
use crate::state::DetailUi;
use crate::text::display_safe;

fn safe(value: &str) -> String {
    display_safe(value).into_owned()
}

/// The analyses of the Rollout of `detail`, which stands at `depth`.
fn runs<'v>(view: &'v View, detail: &DetailView, depth: &RolloutDepth) -> Runs<'v> {
    runs_of(&view.data.rollout_runs, &detail.key, depth)
}

/// The class of a dot by how it goes: full when it went well, a ring while it moves, red
/// when it failed.
fn dot(severity: Severity) -> &'static str {
    match severity {
        Severity::Failing => "arx-dot crit",
        Severity::Warning => "arx-dot warn",
        Severity::Progressing | Severity::Unknown => "arx-dot wait",
        Severity::Healthy => "arx-dot",
    }
}

/// The class of the word of a phase.
fn word_class(phase: RunPhase) -> &'static str {
    match phase.severity() {
        Severity::Failing => "s crit",
        Severity::Warning => "s warn",
        _ => "s",
    }
}

/// The word of its phase, as Argo Rollouts says it, for the badge of the detail when the list
/// does not hold its row. `None`: another kind, or a phase nobody wrote.
pub(super) fn status(detail: &DetailView) -> Option<(Severity, &'static str)> {
    let phase = depth(detail)?.phase;
    let word = match phase {
        RolloutPhase::Healthy => "Healthy",
        RolloutPhase::Progressing => "Progressing",
        RolloutPhase::Paused => "Paused",
        RolloutPhase::Degraded => "Degraded",
        RolloutPhase::Unknown => return None,
    };
    Some((phase.severity(), word))
}

// ------------------------------------------------------------------ in the Overview

/// The first words of the Overview of a Rollout: where it stands and why, what it means for
/// the traffic, what the controller says, and the way on. Nothing when it is healthy.
pub(super) fn banner(view: &View, detail: &DetailView) -> Option<Element> {
    let depth = depth(detail)?;
    let catalog = view.catalog();
    let read = runs(view, detail, depth).read();
    let said = logic::said(catalog, view.frame.now, depth, read)?;
    let retry = said.aborted.then(|| retry_button(view, &detail.key));
    let analysis = said.run.clone().map(|run| {
        let label = catalog.text(keys::SEE_ANALYSIS);
        let open_view = view.clone();
        rsx! {
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| {
                    let run = run.clone();
                    open_view.update(move |ui| logic::open_run(ui, Some(run)))
                },
                "{label}"
            }
        }
    });
    let goes = retry.is_some() || analysis.is_some();
    Some(rsx! {
        div { class: "pbanner dbanner arx-banner", role: "status",
            p { class: "lede", "{said.lede}" }
            if let Some(sub) = said.sub {
                p { class: "arx-sub", "{sub}" }
            }
            if let Some(raw) = said.raw {
                p { class: "arx-raw selectable", "{raw}" }
            }
            if goes {
                div { class: "arx-go",
                    {retry}
                    {analysis}
                }
            }
        }
    })
}

/// "Réessayer…", as on the line of the actions: it only asks the host for its popup.
fn retry_button(view: &View, key: &ObjectKey) -> Element {
    let action = ObjectAction::Rollout(RolloutOrder::Retry);
    let label = super::actions::label(view, action);
    let reason = crate::actions::block(&view.frame, &view.data.protected, key, action)
        .map(|(code, params)| reason_text(view, code, &params));
    let class = guarded_class(view, "btn primary");
    let disabled = reason.is_some();
    let click_view = view.clone();
    let key = key.clone();
    rsx! {
        span { class: "dact", title: reason,
            button {
                class: "{class}",
                r#type: "button",
                "aria-disabled": if disabled { "true" },
                onclick: move |_| {
                    if disabled {
                        return;
                    }
                    let key = key.clone();
                    click_view
                        .update(move |ui| {
                            crate::actions::click(ui, Surface::Detail, &key, action)
                        })
                },
                {icons::restart(14)}
                "{label}"
            }
        }
    }
}

/// "Étapes" and "Versions", in the main column.
pub(super) fn main_sections(view: &View, detail: &DetailView) -> Option<Element> {
    let depth = depth(detail)?;
    let read = runs(view, detail, depth).read();
    let steps = steps_section(view, depth, read);
    let versions = versions_section(view, depth, read);
    Some(rsx! {
        {steps}
        {versions}
    })
}

/// "Étapes": one column a step, as high as the weight it leaves, then the end.
fn steps_section(view: &View, depth: &RolloutDepth, read: Option<&RolloutRuns>) -> Option<Element> {
    let Plan::Canary { steps, .. } = &depth.plan else {
        return None;
    };
    let catalog = view.catalog();
    let title = catalog.text(keys::STEPS);
    if steps.is_empty() {
        let none = catalog.text(keys::NO_STEPS);
        return Some(section(
            title,
            None,
            rsx! {
                p { class: "muted", "{none}" }
            },
        ));
    }
    let share = |weight: Option<u32>| {
        weight.map_or_else(
            || catalog.text(text::TABLE_CELL_EMPTY),
            |weight| logic::share(catalog, weight, depth.whole()),
        )
    };
    let labels = [keys::WANTED, keys::ACTUAL].map(|key| catalog.text(key));
    let (wanted, actual) = (share(depth.wanted), share(depth.actual));
    let weights = rsx! {
        span { class: "arx-now",
            span { "{labels[0]} " b { "{wanted}" } }
            span { "{labels[1]} " b { "{actual}" } }
        }
    };
    let stairs: Vec<Element> = logic::stairs(catalog, depth, read)
        .into_iter()
        .map(|stair| stair_column(view, stair))
        .collect();
    Some(section(
        title.clone(),
        Some(weights),
        rsx! {
            div { class: "arx-room",
                ol { class: "arx-stairs", "aria-label": "{title}", {stairs.into_iter()} }
            }
        },
    ))
}

/// How much of its column the whole weight takes: its number is over it.
const STAIR_SCALE: f64 = 0.86;

fn stair_column(view: &View, stair: Stair) -> Element {
    let catalog = view.catalog();
    let (class, state) = match stair.state {
        StairState::Done => ("done", keys::STEP_DONE),
        StairState::Now => ("now", keys::STEP_NOW),
        StairState::Stopped => ("stop", keys::STEP_STOPPED),
        StairState::Next => ("next", keys::STEP_NEXT),
    };
    let state = catalog.text(state);
    let weight = catalog.percent(stair.weight);
    let changes = (stair.weight - stair.from).abs() > f64::EPSILON;
    let first = stair.number == Some(1);
    let height = |weight: f64| format!("{:.2}%", weight.clamp(0.0, 100.0) * STAIR_SCALE);
    let (top, low) = (height(stair.weight), height(stair.from.min(stair.weight)));
    let rise = height((stair.weight - stair.from).abs());
    let number = match (stair.state, stair.number) {
        (StairState::Stopped, _) => icons::close(11),
        (_, Some(number)) => rsx! { "{number}" },
        (_, None) => rsx! {},
    };
    let title = match stair.number {
        Some(number) => format!(
            "{} · {} {} · {weight} · {state}",
            catalog.text_with(keys::STEP_NUMBER, &[("step", &number.to_string())]),
            stair.name,
            stair.what,
        ),
        None => format!("{} · {}", stair.name, stair.what),
    };
    let id = stair.number.unwrap_or(0);
    let current = (stair.state == StairState::Now).then_some("step");
    rsx! {
        li {
            key: "{id}",
            class: "arx-step {class}",
            title: "{title}",
            "aria-current": current,
            div { class: "arx-plot", "aria-hidden": "true",
                i { class: "arx-fill", height: "{top}" }
                if changes && !first {
                    i { class: "arx-rise", bottom: "{low}", height: "{rise}" }
                }
                if changes {
                    span { class: "arx-w", bottom: "{top}", "{weight}" }
                }
            }
            div { class: "arx-lab",
                span { class: "arx-n", {number} }
                b { "{stair.name}" }
                small { "{stair.what}" }
                span { class: "vh", "{state}" }
            }
        }
    }
}

/// "Versions": the one that comes, then the one to go back to.
fn versions_section(
    view: &View,
    depth: &RolloutDepth,
    read: Option<&RolloutRuns>,
) -> Option<Element> {
    if depth.versions.is_empty() {
        return None;
    }
    let rows: Vec<Element> = depth
        .versions
        .iter()
        .enumerate()
        .map(|(index, side)| {
            let number = number_of(depth, read, index, side);
            version_row(view, depth, read, side, number)
        })
        .collect();
    Some(section(
        view.catalog().text(keys::VERSIONS),
        None,
        rsx! {
            div { class: "arx-vers", {rows.into_iter()} }
        },
    ))
}

fn version_row(
    view: &View,
    depth: &RolloutDepth,
    read: Option<&RolloutRuns>,
    side: &VersionSide,
    number: Option<u64>,
) -> Element {
    let catalog = view.catalog();
    let role = catalog.text(words::role(side.role));
    // Without its number, the hash that ends the name of its ReplicaSet.
    let number = match number {
        Some(number) => {
            catalog.text_with(keys::VERSION_NUMBER, &[("version", &number.to_string())])
        }
        None => safe(&side.hash),
    };
    let images = if side.images.is_empty() {
        read.and_then(|runs| {
            runs.versions
                .iter()
                .find(|version| version.hash == side.hash)
        })
        .map_or(&side.images, |version| &version.images)
    } else {
        &side.images
    };
    let images: Vec<String> = images.iter().map(|image| safe(image)).collect();
    let weight = side
        .weight
        .map(|weight| logic::share(catalog, weight, depth.whole()));
    let of = if depth.by_pods {
        keys::VERSION_OF_PODS
    } else {
        keys::VERSION_OF_TRAFFIC
    };
    let of = catalog.text(of);
    let pods = if side.pod_count == 0 {
        catalog.text(keys::VERSION_NO_PODS)
    } else {
        catalog.text_count(
            keys::VERSION_PODS,
            u64::from(side.ready),
            &[("total", &catalog.count(u64::from(side.pod_count)))],
        )
    };
    let discs: Vec<Element> = side
        .pods
        .iter()
        .enumerate()
        .map(|(index, pod)| pod_disc(index, pod))
        .collect();
    let id = format!("{}-{:?}", side.hash, side.role);
    let coming = matches!(side.role, VersionRole::New | VersionRole::Preview);
    rsx! {
        div { key: "{id}", class: if coming { "arx-ver new" } else { "arx-ver" },
            div { class: "arx-who",
                b { "{role}" }
                span { title: "{side.hash}", "{number}" }
            }
            div { class: "arx-what",
                for (index , image) in images.into_iter().enumerate() {
                    div { key: "{index}", class: "arx-img selectable", title: "{image}", "{image}" }
                }
                div { class: "arx-pods",
                    {discs.into_iter()}
                    span { "{pods}" }
                }
            }
            if let Some(weight) = weight {
                div { class: "arx-tr",
                    b { "{weight}" }
                    span { "{of}" }
                }
            }
        }
    }
}

fn pod_disc(index: usize, pod: &RolloutPod) -> Element {
    let class = match (pod.severity, pod.ready) {
        (Severity::Failing, _) => "arx-pod bad",
        (_, true) => "arx-pod",
        (_, false) => "arx-pod wait",
    };
    rsx! {
        i { key: "{index}", class: class, title: "{pod.name}", "aria-hidden": "true" }
    }
}

/// "Analyses", in the side column: the newest ones, each a click away from its metrics.
/// `None` when they are not asked for.
pub(super) fn side_section(view: &View, detail: &DetailView) -> Option<Element> {
    let depth = depth(detail)?;
    let catalog = view.catalog();
    let title = catalog.text(keys::ANALYSES);
    let read = match runs(view, detail, depth) {
        Runs::NotAsked => return None,
        // It only waits for the numbers of its versions then.
        Runs::Reading if !depth.has_analyses => return None,
        Runs::Reading => {
            let reading = catalog.text(keys::RUNS_READING);
            return Some(section(
                title,
                None,
                rsx! {
                    p { class: "muted", role: "status", "{reading}" }
                },
            ));
        }
        Runs::Read(read) => read,
    };
    if let Some(refused) = &read.refused {
        let refused = refusal(view, refused);
        return Some(section(
            title,
            None,
            rsx! {
                p { class: "muted", "{refused}" }
            },
        ));
    }
    if read.runs.is_empty() {
        if !depth.has_analyses {
            return None;
        }
        let none = catalog.text(keys::RUNS_NONE);
        return Some(section(
            title,
            None,
            rsx! {
                p { class: "muted", "{none}" }
            },
        ));
    }
    let count = catalog.count(u64::try_from(count_of(read)).unwrap_or(u64::MAX));
    let link = {
        let label = catalog.text_with(argo::ALL_LINK, &[("count", &count)]);
        let open_view = view.clone();
        rsx! {
            button {
                class: "lnk",
                r#type: "button",
                onclick: move |_| open_view.update(|ui| logic::open_run(ui, None)),
                "{label}"
            }
        }
    };
    let rows: Vec<Element> = read
        .runs
        .iter()
        .take(FEW_RUNS)
        .map(|run| few_row(view, run))
        .collect();
    Some(section(
        title,
        Some(link),
        rsx! {
            div { class: "arx-runs", {rows.into_iter()} }
        },
    ))
}

fn few_row(view: &View, run: &AnalysisRun) -> Element {
    let catalog = view.catalog();
    let name = run_name(run);
    let phase = catalog.text(words::run(run.phase));
    let line = logic::run_line(catalog, view.frame.now, run);
    let open_view = view.clone();
    let id = run.name.clone();
    rsx! {
        div { key: "{run.name}", class: "arx-run",
            i { class: dot(run.phase.severity()), "aria-hidden": "true" }
            button {
                class: "rlink",
                r#type: "button",
                title: "{run.name}",
                onclick: move |_| {
                    let run = id.clone();
                    open_view.update(move |ui| logic::open_run(ui, Some(run)))
                },
                "{name}"
            }
            span { class: word_class(run.phase), "{phase}" }
            small { title: "{line}", "{line}" }
        }
    }
}

/// The lines of its properties: how it brings a version, what shares the traffic, where its
/// Pod template is. Each with whether it is a name of the cluster.
pub(super) fn properties(view: &View, detail: &DetailView) -> Vec<(String, String, bool)> {
    let Some(depth) = depth(detail) else {
        return Vec::new();
    };
    let catalog = view.catalog();
    // Kubernetes words, never translated.
    let (strategy, canary) = match depth.plan {
        Plan::Canary { .. } => ("Canary", true),
        Plan::BlueGreen => ("Blue-green", false),
        Plan::None => ("", false),
    };
    let mut list = Vec::new();
    if !strategy.is_empty() {
        list.push((catalog.text(keys::STRATEGY), strategy.to_string(), false));
    }
    if canary {
        list.push(match &depth.router {
            Some(router) => (catalog.text(keys::ROUTER), safe(router), true),
            None => (
                catalog.text(keys::ROUTER),
                catalog.text(keys::ROUTER_NONE),
                false,
            ),
        });
    }
    if let Some((kind, name)) = &depth.workload {
        list.push((
            catalog.text(keys::TEMPLATE),
            format!("{} {}", safe(kind), safe(name)),
            true,
        ));
    }
    list
}

// ------------------------------------------------------------------ the tab

fn count_of(read: &RolloutRuns) -> usize {
    read.runs
        .len()
        .saturating_add(usize::try_from(read.more).unwrap_or(usize::MAX))
}

/// How many analyses there are, for the button of their tab.
pub(super) fn count(view: &View, detail: &DetailView) -> Option<usize> {
    let depth = depth(detail)?;
    runs(view, detail, depth).read().map(count_of)
}

/// The names of the analyses the tab shows, for the keys.
pub(super) fn names(view: &View, detail: &DetailView) -> Vec<String> {
    let read = depth(detail).and_then(|depth| runs(view, detail, depth).read());
    read.map_or_else(Vec::new, |read| {
        read.runs.iter().map(|run| run.name.clone()).collect()
    })
}

fn refusal(view: &View, refused: &RunsRefused) -> String {
    reason_text(view, refused.code, &refused.params)
}

/// The tab of the analyses: they are at the left, the metrics of the one chosen at the right.
pub(super) fn analyses(view: &View, state: &DetailUi, detail: &DetailView) -> Element {
    let Some(depth) = depth(detail) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let read = match runs(view, detail, depth) {
        Runs::NotAsked => return nothing(catalog.text(keys::RUNS_NOT_ASKED)),
        Runs::Reading => return nothing(catalog.text(keys::RUNS_READING)),
        Runs::Read(read) => read,
    };
    if let Some(refused) = &read.refused {
        return nothing(refusal(view, refused));
    }
    let Some(chosen) = chosen(read, state.argo.run.as_deref()) else {
        return nothing(catalog.text(if depth.has_analyses {
            keys::RUNS_NONE
        } else {
            keys::RUNS_NOT_ASKED
        }));
    };
    let hidden = catalog.text(keys::RUNS_HIDDEN);
    let more =
        (read.more > 0).then(|| catalog.text_count(keys::RUNS_MORE, u64::from(read.more), &[]));
    rsx! {
        div { class: "ag",
            div { class: "arx-cols",
                {run_list(view, state, read, &chosen.name)}
                {run_panel(view, chosen)}
            }
            div { class: "ag-foot",
                span { title: "{hidden}", "{hidden}" }
                if let Some(more) = more {
                    span { class: "more", "{more}" }
                }
            }
        }
    }
}

fn run_list(view: &View, state: &DetailUi, read: &RolloutRuns, chosen: &str) -> Element {
    let catalog = view.catalog();
    let at = state.argo.at(List::Runs);
    let window = line_window(read.runs.len(), at.top, at.height, RUN_ROW);
    let rows: Vec<Element> = read
        .runs
        .iter()
        .skip(window.start)
        .take(window.len)
        .map(|run| run_item(view, run, run.name == chosen))
        .collect();
    let label = catalog.detail_tab(DetailTab::Analyses);
    rsx! {
        div { class: "arx-list", role: "listbox", "aria-label": "{label}",
            {
                scroller(
                    view,
                    List::Runs,
                    "runs",
                    at.top,
                    (window.top_spacer(), window.bottom_spacer()),
                    rows,
                )
            }
        }
    }
}

fn run_item(view: &View, run: &AnalysisRun, selected: bool) -> Element {
    let catalog = view.catalog();
    let name = run_name(run);
    let phase = catalog.text(words::run(run.phase));
    let line = logic::run_line(catalog, view.frame.now, run);
    let choose_view = view.clone();
    let id = run.name.clone();
    rsx! {
        div {
            key: "{run.name}",
            class: if selected { "arx-item on" } else { "arx-item" },
            role: "option",
            title: "{run.name}",
            "aria-selected": if selected { "true" } else { "false" },
            onclick: move |_| {
                let run = id.clone();
                choose_view
                    .update(move |ui| {
                        crate::argo_tabs::choose_run(ui, run);
                        Vec::new()
                    })
            },
            i { class: dot(run.phase.severity()), "aria-hidden": "true" }
            b { "{name}" }
            span { class: word_class(run.phase), "{phase}" }
            small { "{line}" }
        }
    }
}

/// The analysis chosen: when it ran, what the controller says of it, its metrics.
fn run_panel(view: &View, run: &AnalysisRun) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let title = run_name(run);
    let when = run
        .started_at
        .map(|at| catalog.text_with(keys::RUN_STARTED, &[("date", &catalog.date_time(at, now))]));
    let took = run.started_at.map(|at| {
        let end = run.ended_at.unwrap_or(now);
        catalog.text_with(keys::RUN_TOOK, &[("time", &catalog.age(at, end))])
    });
    let sub = [Some(logic::moment(catalog, run)), when, took]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let message = run.message.as_deref().map(safe);
    let metrics: Vec<Element> = run
        .metrics
        .iter()
        .enumerate()
        .map(|(index, metric)| metric_part(view, index, metric))
        .collect();
    rsx! {
        section { class: "ag-one arx-one", "aria-label": "{title}",
            h3 { "{title}" }
            p { class: "sub", "{sub}" }
            p { class: "arx-object selectable", "{run.name}" }
            if let Some(message) = message {
                p { class: "arx-raw selectable", "{message}" }
            }
            {metrics.into_iter()}
        }
    }
}

/// One metric: how it goes, how its last measurements ended, how many failed and may, and
/// what the controller says. Never a value it measured.
fn metric_part(view: &View, index: usize, metric: &RunMetric) -> Element {
    let catalog = view.catalog();
    let phase = catalog.text(words::run(metric.phase));
    let provider = metric.provider.as_deref().map(safe);
    let dry = metric.dry_run.then(|| catalog.text(keys::RUN_DRY_RUN));
    let marks: Vec<Element> = metric
        .measurements
        .iter()
        .enumerate()
        .map(|(index, phase)| mark(view, index, *phase))
        .collect();
    let counted = if metric.failed > 0 {
        logic::failures(catalog, metric)
    } else {
        catalog.text_count(keys::RUN_MEASURES, u64::from(metric.count), &[])
    };
    let message = metric.message.as_deref().map(safe);
    let name = safe(&metric.name);
    rsx! {
        div { key: "{index}", class: "arx-metric",
            div { class: "top",
                i { class: dot(metric.phase.severity()), "aria-hidden": "true" }
                b { "{name}" }
                if let Some(provider) = provider {
                    span { class: "k", "{provider}" }
                }
                if let Some(dry) = dry {
                    span { class: "k", "{dry}" }
                }
                span { class: word_class(metric.phase), "{phase}" }
            }
            div { class: "arx-marks",
                {marks.into_iter()}
                span { "{counted}" }
            }
            if let Some(message) = message {
                p { class: "msg selectable", "{message}" }
            }
        }
    }
}

/// How one measurement ended: a tick, a cross, or a dash while it says neither.
fn mark(view: &View, index: usize, phase: RunPhase) -> Element {
    let title = view.catalog().text(words::run(phase));
    let (class, icon) = match phase {
        RunPhase::Successful => ("arx-m", icons::check(11)),
        RunPhase::Failed | RunPhase::Error => ("arx-m bad", icons::close(11)),
        RunPhase::Inconclusive | RunPhase::Pending | RunPhase::Running => {
            ("arx-m", icons::dash(11))
        }
    };
    rsx! {
        i { key: "{index}", class: class, role: "img", title: "{title}", "aria-label": "{title}",
            {icon}
        }
    }
}

// ------------------------------------------------------------------ the popup

/// The number of the version to go back to, as the detail held says it.
fn stable_number(view: &View, key: &ObjectKey) -> Option<u64> {
    let detail = view.data.detail.as_deref();
    let detail = detail.filter(|detail| &detail.key == key)?;
    let depth = depth(detail).filter(|depth| depth.in_progress)?;
    let read = runs(view, detail, depth).read();
    let (index, side) = depth.versions.iter().enumerate().nth(1)?;
    number_of(depth, read, index, side)
}

/// The order of `request`, and the Rollout.
fn order_of(request: &ConfirmationRequest) -> Option<(&ObjectKey, RolloutOrder)> {
    match &request.action {
        ProtectedAction::OrderRollout { object, order } => Some((object, *order)),
        _ => None,
    }
}

/// What an order changes, as rows of the recap: the version, the step, the weight. Nothing for
/// another action.
pub(super) fn recap_rows(view: &View, request: &ConfirmationRequest) -> Element {
    let Some((key, order)) = order_of(request) else {
        return rsx! {};
    };
    let facts = request
        .write
        .as_ref()
        .and_then(|write| write.rollout.as_deref());
    let detail = view.data.detail.as_deref();
    let held = detail.filter(|detail| &detail.key == key).and_then(depth);
    let rows = logic::change_rows(view.catalog(), order, facts, held, stable_number(view, key));
    rsx! {
        for (index , row) in rows.into_iter().enumerate() {
            {change_row(index, row)}
        }
    }
}

fn change_row(index: usize, row: ChangeRow) -> Element {
    let ChangeRow {
        label,
        before,
        after,
        note,
    } = row;
    rsx! {
        div { key: "{index}", class: "recap-row",
            dt { "{label}" }
            dd { class: "replicas",
                if let Some(before) = before {
                    code { class: "before", "{before}" }
                    span { class: "arrow", " → " }
                }
                code { class: "after", "{after}" }
                if let Some(note) = note {
                    span { class: "muted", " · {note}" }
                }
            }
        }
    }
}

/// What an order does, in plain lines, once the host read the Rollout. `None` for another
/// action.
pub(super) fn effects(
    view: &View,
    action: &ProtectedAction,
    write: &WriteFacts,
) -> Option<Vec<String>> {
    match action {
        ProtectedAction::OrderRollout { order, .. } => Some(logic::effects(
            view.catalog(),
            *order,
            write.rollout.as_deref(),
        )),
        _ => None,
    }
}
