//! The texts of a Rollout of Argo Rollouts: the sentence of where it stands, its steps, its
//! versions, its analyses, and the popups of its orders. The words of a step, of a phase or of
//! a role are picked here; the sentences are made in the UI, from the object.

use kd_api::argo_rollout::{RolloutOrder, RunPhase, StepKind, VersionRole};

/// The keys, each with its English text.
pub mod keys {
    /// "Abort…".
    pub const ABORT_ACTION: &str = "argo_rollout.abort.action";
    /// "Abort requested: {kind} {name}".
    pub const ABORT_APPLIED: &str = "argo_rollout.abort.applied";
    /// "Abort the update".
    pub const ABORT_SUBMIT: &str = "argo_rollout.abort.submit";
    /// "Abort the update of {kind} {name}".
    pub const ABORT_TITLE: &str = "argo_rollout.abort.title";
    /// "Actual weight".
    pub const ACTUAL: &str = "argo_rollout.actual";
    /// "{age} ago".
    pub const AGO: &str = "argo_rollout.ago";
    /// "Analyses".
    pub const ANALYSES: &str = "argo_rollout.analyses";
    /// "All the traffic goes back to the stable version. The Pods of the new version are
    /// then stopped.".
    pub const EFFECT_ABORT: &str = "argo_rollout.effect.abort";
    /// "The Pods of the new version are replaced by Pods of the stable version.".
    pub const EFFECT_ABORT_PODS: &str = "argo_rollout.effect.abort_pods";
    /// "The traffic does not change: it stayed on the active version. The Pods in preview
    /// are then stopped.".
    pub const EFFECT_ABORT_PREVIEW: &str = "argo_rollout.effect.abort_preview";
    /// "The manifest does not change: it still asks for the new version. The Rollout stays
    /// Degraded until a retry or another version.".
    pub const EFFECT_ABORT_SPEC: &str = "argo_rollout.effect.abort_spec";
    /// "Unavailable at the same time: {count} at most (maxUnavailable), and always at least
    /// one Pod at a time.".
    pub const EFFECT_AT_A_TIME: &str = "argo_rollout.effect.at_a_time";
    /// "The new version takes all the traffic as soon as its Pods are ready.".
    pub const EFFECT_FULL: &str = "argo_rollout.effect.full";
    /// "This is the last step: the new version takes all the traffic and becomes the stable
    /// version.".
    pub const EFFECT_LAST: &str = "argo_rollout.effect.last";
    /// "The Pods are replaced by new ones, with the same version. No step is run again and
    /// the traffic does not change.".
    pub const EFFECT_RESTART: &str = "argo_rollout.effect.restart";
    /// "The update begins again from the start, with the same version. If the cause is
    /// still there, it fails again.".
    pub const EFFECT_RETRY: &str = "argo_rollout.effect.retry";
    /// "The Rollout then goes to the end without waiting for another promotion.".
    pub const EFFECT_RUNS_ON: &str = "argo_rollout.effect.runs_on";
    /// "This promotion does not change the Pods: the new version keeps {weight} of them.".
    pub const EFFECT_SAME_PODS: &str = "argo_rollout.effect.same_pods";
    /// "This promotion does not change the traffic: the new version keeps {weight}.".
    pub const EFFECT_SAME_WEIGHT: &str = "argo_rollout.effect.same_weight";
    /// "The steps and the pauses left are not run.".
    pub const EFFECT_SKIPS: &str = "argo_rollout.effect.skips";
    /// "The analyses left are not run: nothing checks this version any more.".
    pub const EFFECT_SKIPS_ANALYSES: &str = "argo_rollout.effect.skips_analyses";
    /// "The Rollout stops again at step {step}, until the next promotion.".
    pub const EFFECT_STOPS: &str = "argo_rollout.effect.stops";
    /// "The active Service switches at once: all the traffic goes to the new version.".
    pub const EFFECT_SWITCH: &str = "argo_rollout.effect.switch";
    /// "The active Service already sends all the traffic to the new version.".
    pub const EFFECT_SWITCHED: &str = "argo_rollout.effect.switched";
    /// "The new version gets {weight} of the traffic as soon as its Pods are ready.".
    pub const EFFECT_WEIGHT: &str = "argo_rollout.effect.weight";
    /// "The new version gets {weight} of the Pods. Without a traffic router, the Service
    /// spreads the requests over all the Pods.".
    pub const EFFECT_WEIGHT_PODS: &str = "argo_rollout.effect.weight_pods";
    /// "This canary has no steps: it replaces its Pods as a Deployment does.".
    pub const NO_STEPS: &str = "argo_rollout.no_steps";
    /// "Promote…".
    pub const PROMOTE_ACTION: &str = "argo_rollout.promote.action";
    /// "Promotion requested: {kind} {name}".
    pub const PROMOTE_APPLIED: &str = "argo_rollout.promote.applied";
    /// "Promote".
    pub const PROMOTE_SUBMIT: &str = "argo_rollout.promote.submit";
    /// "Promote {kind} {name} by one step".
    pub const PROMOTE_TITLE: &str = "argo_rollout.promote.title";
    /// "Promote to the end…".
    pub const PROMOTE_FULL_ACTION: &str = "argo_rollout.promote_full.action";
    /// "Promote to the end".
    pub const PROMOTE_FULL_SUBMIT: &str = "argo_rollout.promote_full.submit";
    /// "Promote {kind} {name} to the end".
    pub const PROMOTE_FULL_TITLE: &str = "argo_rollout.promote_full.title";
    /// "Reading the Rollout…".
    pub const READING: &str = "argo_rollout.reading";
    /// "Restart".
    pub const RESTART_SUBMIT: &str = "argo_rollout.restart.submit";
    /// "Restart {kind} {name}".
    pub const RESTART_TITLE: &str = "argo_rollout.restart.title";
    /// "Retry…".
    pub const RETRY_ACTION: &str = "argo_rollout.retry.action";
    /// "Retry requested: {kind} {name}".
    pub const RETRY_APPLIED: &str = "argo_rollout.retry.applied";
    /// "Retry".
    pub const RETRY_SUBMIT: &str = "argo_rollout.retry.submit";
    /// "Retry the update of {kind} {name}".
    pub const RETRY_TITLE: &str = "argo_rollout.retry.title";
    /// "Traffic shared by".
    pub const ROUTER: &str = "argo_rollout.router";
    /// "the number of Pods".
    pub const ROUTER_NONE: &str = "argo_rollout.router_none";
    /// "end".
    pub const ROW_END: &str = "argo_rollout.row.end";
    /// "Share of the Pods".
    pub const ROW_PODS: &str = "argo_rollout.row.pods";
    /// "Step".
    pub const ROW_STEP: &str = "argo_rollout.row.step";
    /// "of {count}".
    pub const ROW_STEP_OF: &str = "argo_rollout.row.step_of";
    /// "to the new version".
    pub const ROW_TO_NEW: &str = "argo_rollout.row.to_new";
    /// "Traffic".
    pub const ROW_TRAFFIC: &str = "argo_rollout.row.traffic";
    /// "in the background".
    pub const RUN_BACKGROUND: &str = "argo_rollout.run.background";
    /// "does not decide (dryRun)".
    pub const RUN_DRY_RUN: &str = "argo_rollout.run.dry_run";
    /// "Error".
    pub const RUN_ERROR: &str = "argo_rollout.run.error";
    /// "Failed".
    pub const RUN_FAILED: &str = "argo_rollout.run.failed";
    /// "{count} failed measurements out of {total}, limit: {allowed}" (counted).
    pub const RUN_FAILURES: &str = "argo_rollout.run.failures";
    /// "Inconclusive".
    pub const RUN_INCONCLUSIVE: &str = "argo_rollout.run.inconclusive";
    /// "{count} measurements" (counted).
    pub const RUN_MEASURES: &str = "argo_rollout.run.measures";
    /// "Waiting".
    pub const RUN_PENDING: &str = "argo_rollout.run.pending";
    /// "after the promotion".
    pub const RUN_POST_PROMOTION: &str = "argo_rollout.run.post_promotion";
    /// "before the promotion".
    pub const RUN_PRE_PROMOTION: &str = "argo_rollout.run.pre_promotion";
    /// "Running".
    pub const RUN_RUNNING: &str = "argo_rollout.run.running";
    /// "started {date}".
    pub const RUN_STARTED: &str = "argo_rollout.run.started";
    /// "step {step}".
    pub const RUN_STEP: &str = "argo_rollout.run.step";
    /// "Passed".
    pub const RUN_SUCCESSFUL: &str = "argo_rollout.run.successful";
    /// "took {time}".
    pub const RUN_TOOK: &str = "argo_rollout.run.took";
    /// "The measured values and the arguments are not shown: they can hold a password.".
    pub const RUNS_HIDDEN: &str = "argo_rollout.runs.hidden";
    /// "{count} older analyses are not shown" (counted).
    pub const RUNS_MORE: &str = "argo_rollout.runs.more";
    /// "No analysis has run for this version yet.".
    pub const RUNS_NONE: &str = "argo_rollout.runs.none";
    /// "This Rollout has no analysis.".
    pub const RUNS_NOT_ASKED: &str = "argo_rollout.runs.not_asked";
    /// "Reading the analyses…".
    pub const RUNS_READING: &str = "argo_rollout.runs.reading";
    /// "Update aborted {ago}.".
    pub const SAY_ABORTED: &str = "argo_rollout.say.aborted";
    /// "Update aborted {ago}: an analysis failed.".
    pub const SAY_ABORTED_ANALYSIS: &str = "argo_rollout.say.aborted_analysis";
    /// "Update aborted {ago}: the analysis {name} failed.".
    pub const SAY_ABORTED_RUN: &str = "argo_rollout.say.aborted_run";
    /// "Aborted at step {step} of {count} {ago}: the analysis {name} failed.".
    pub const SAY_ABORTED_STEP: &str = "argo_rollout.say.aborted_step";
    /// "Step {step} of {count}: an analysis checks the new version.".
    pub const SAY_ANALYSIS: &str = "argo_rollout.say.analysis";
    /// "The new version did not come in time (progressDeadlineSeconds).".
    pub const SAY_DEADLINE: &str = "argo_rollout.say.deadline";
    /// "The Rollout is degraded.".
    pub const SAY_DEGRADED: &str = "argo_rollout.say.degraded";
    /// "Step {step} of {count}: an experiment runs.".
    pub const SAY_EXPERIMENT: &str = "argo_rollout.say.experiment";
    /// "An analysis said neither yes nor no: the Rollout waits for a promotion or an
    /// abort.".
    pub const SAY_INCONCLUSIVE: &str = "argo_rollout.say.inconclusive";
    /// "The analysis of step {step} of {count} said neither yes nor no: the Rollout waits
    /// for a promotion or an abort.".
    pub const SAY_INCONCLUSIVE_STEP: &str = "argo_rollout.say.inconclusive_step";
    /// "Argo Rollouts refuses this manifest: nothing goes on.".
    pub const SAY_INVALID: &str = "argo_rollout.say.invalid";
    /// "Argo Rollouts has not read the last change yet. If this lasts, its controller may
    /// not be running.".
    pub const SAY_NOT_OBSERVED: &str = "argo_rollout.say.not_observed";
    /// "The Pods of the new version are coming: {count} of {pods} ready." (counted).
    pub const SAY_PODS: &str = "argo_rollout.say.pods";
    /// "Its Pods are coming: {count} of {pods} ready." (counted): no new version comes.
    pub const SAY_PODS_SAME: &str = "argo_rollout.say.pods_same";
    /// "Step {step} of {steps}: the Pods of the new version are coming, {count} of {pods}
    /// ready." (counted).
    pub const SAY_PODS_STEP: &str = "argo_rollout.say.pods_step";
    /// "An analysis checks the new version, which already has all the traffic.".
    pub const SAY_POST_PROMOTION: &str = "argo_rollout.say.post_promotion";
    /// "An analysis checks the new version before the promotion.".
    pub const SAY_PRE_PROMOTION: &str = "argo_rollout.say.pre_promotion";
    /// "{version} has been ready in preview {since}: it waits for a promotion.".
    pub const SAY_PREVIEW: &str = "argo_rollout.say.preview";
    /// "{version} is ready in preview: it will be promoted by itself ({time}).".
    pub const SAY_PREVIEW_UNTIL: &str = "argo_rollout.say.preview_until";
    /// "The Rollout is paused in its manifest (spec.paused): nothing goes on without a
    /// promotion.".
    pub const SAY_SPEC_PAUSED: &str = "argo_rollout.say.spec_paused";
    /// "Paused at step {step} of {count} {since}: the Rollout will not go on without a
    /// promotion.".
    pub const SAY_STEP_PAUSE: &str = "argo_rollout.say.step_pause";
    /// "Paused at step {step} of {count}: the Rollout goes on by itself ({time}).".
    pub const SAY_STEP_PAUSE_UNTIL: &str = "argo_rollout.say.step_pause_until";
    /// "See the analysis".
    pub const SEE_ANALYSIS: &str = "argo_rollout.see_analysis";
    /// "for {age}".
    pub const SINCE: &str = "argo_rollout.since";
    /// "Analysis".
    pub const STEP_ANALYSIS: &str = "argo_rollout.step.analysis";
    /// "done".
    pub const STEP_DONE: &str = "argo_rollout.step.done";
    /// "Done".
    pub const STEP_END: &str = "argo_rollout.step.end";
    /// "becomes stable".
    pub const STEP_END_WHAT: &str = "argo_rollout.step.end_what";
    /// "Experiment".
    pub const STEP_EXPERIMENT: &str = "argo_rollout.step.experiment";
    /// "Route by header".
    pub const STEP_HEADER: &str = "argo_rollout.step.header";
    /// "Traffic copy".
    pub const STEP_MIRROR: &str = "argo_rollout.step.mirror";
    /// "to come".
    pub const STEP_NEXT: &str = "argo_rollout.step.next";
    /// "current".
    pub const STEP_NOW: &str = "argo_rollout.step.now";
    /// "Step {step}".
    pub const STEP_NUMBER: &str = "argo_rollout.step.number";
    /// "Other step".
    pub const STEP_OTHER: &str = "argo_rollout.step.other";
    /// "Pause".
    pub const STEP_PAUSE: &str = "argo_rollout.step.pause";
    /// "until a promotion".
    pub const STEP_PAUSE_FOREVER: &str = "argo_rollout.step.pause_forever";
    /// "Plugin".
    pub const STEP_PLUGIN: &str = "argo_rollout.step.plugin";
    /// "Number of Pods".
    pub const STEP_SCALE: &str = "argo_rollout.step.scale";
    /// "stopped here".
    pub const STEP_STOPPED: &str = "argo_rollout.step.stopped";
    /// "Weight".
    pub const STEP_WEIGHT: &str = "argo_rollout.step.weight";
    /// "Steps".
    pub const STEPS: &str = "argo_rollout.steps";
    /// "Strategy".
    pub const STRATEGY: &str = "argo_rollout.strategy";
    /// "All the traffic is back on the stable version. The manifest still asks for the new
    /// version: fix it, or retry.".
    pub const SUB_ABORTED: &str = "argo_rollout.sub.aborted";
    /// "{version} has {weight} of the Pods. Without a traffic router, the Service spreads
    /// the requests over all the Pods.".
    pub const SUB_PODS: &str = "argo_rollout.sub.pods";
    /// "No traffic reaches it yet through the active Service. The promotion switches it at
    /// once.".
    pub const SUB_PREVIEW: &str = "argo_rollout.sub.preview";
    /// "{version} gets {weight} of the traffic, the stable version gets the rest.".
    pub const SUB_TRAFFIC: &str = "argo_rollout.sub.traffic";
    /// "Pod template".
    pub const TEMPLATE: &str = "argo_rollout.template";
    /// "The new version".
    pub const THE_NEW: &str = "argo_rollout.the_new";
    /// "Version {version}".
    pub const THE_VERSION: &str = "argo_rollout.the_version";
    /// "Active".
    pub const VERSION_ACTIVE: &str = "argo_rollout.version.active";
    /// "New".
    pub const VERSION_NEW: &str = "argo_rollout.version.new";
    /// "No Pods".
    pub const VERSION_NO_PODS: &str = "argo_rollout.version.no_pods";
    /// "version {version}".
    pub const VERSION_NUMBER: &str = "argo_rollout.version.number";
    /// "of the Pods".
    pub const VERSION_OF_PODS: &str = "argo_rollout.version.of_pods";
    /// "of the traffic".
    pub const VERSION_OF_TRAFFIC: &str = "argo_rollout.version.of_traffic";
    /// "{count} of {total} Pods ready" (counted on the ready ones).
    pub const VERSION_PODS: &str = "argo_rollout.version.pods";
    /// "Preview".
    pub const VERSION_PREVIEW: &str = "argo_rollout.version.preview";
    /// "Stable".
    pub const VERSION_STABLE: &str = "argo_rollout.version.stable";
    /// "Versions".
    pub const VERSIONS: &str = "argo_rollout.versions";
    /// "Weight wanted".
    pub const WANTED: &str = "argo_rollout.wanted";
}

/// Every key of these texts (the counted ones without `.one` and `.other`).
pub const ALL_KEYS: &[&str] = &[
    keys::ABORT_ACTION,
    keys::ABORT_APPLIED,
    keys::ABORT_SUBMIT,
    keys::ABORT_TITLE,
    keys::ACTUAL,
    keys::AGO,
    keys::ANALYSES,
    keys::EFFECT_ABORT,
    keys::EFFECT_ABORT_PODS,
    keys::EFFECT_ABORT_PREVIEW,
    keys::EFFECT_ABORT_SPEC,
    keys::EFFECT_AT_A_TIME,
    keys::EFFECT_FULL,
    keys::EFFECT_LAST,
    keys::EFFECT_RESTART,
    keys::EFFECT_RETRY,
    keys::EFFECT_RUNS_ON,
    keys::EFFECT_SAME_PODS,
    keys::EFFECT_SAME_WEIGHT,
    keys::EFFECT_SKIPS,
    keys::EFFECT_SKIPS_ANALYSES,
    keys::EFFECT_STOPS,
    keys::EFFECT_SWITCH,
    keys::EFFECT_SWITCHED,
    keys::EFFECT_WEIGHT,
    keys::EFFECT_WEIGHT_PODS,
    keys::NO_STEPS,
    keys::PROMOTE_ACTION,
    keys::PROMOTE_APPLIED,
    keys::PROMOTE_SUBMIT,
    keys::PROMOTE_TITLE,
    keys::PROMOTE_FULL_ACTION,
    keys::PROMOTE_FULL_SUBMIT,
    keys::PROMOTE_FULL_TITLE,
    keys::READING,
    keys::RESTART_SUBMIT,
    keys::RESTART_TITLE,
    keys::RETRY_ACTION,
    keys::RETRY_APPLIED,
    keys::RETRY_SUBMIT,
    keys::RETRY_TITLE,
    keys::ROUTER,
    keys::ROUTER_NONE,
    keys::ROW_END,
    keys::ROW_PODS,
    keys::ROW_STEP,
    keys::ROW_STEP_OF,
    keys::ROW_TO_NEW,
    keys::ROW_TRAFFIC,
    keys::RUN_BACKGROUND,
    keys::RUN_DRY_RUN,
    keys::RUN_ERROR,
    keys::RUN_FAILED,
    keys::RUN_FAILURES,
    keys::RUN_INCONCLUSIVE,
    keys::RUN_MEASURES,
    keys::RUN_PENDING,
    keys::RUN_POST_PROMOTION,
    keys::RUN_PRE_PROMOTION,
    keys::RUN_RUNNING,
    keys::RUN_STARTED,
    keys::RUN_STEP,
    keys::RUN_SUCCESSFUL,
    keys::RUN_TOOK,
    keys::RUNS_HIDDEN,
    keys::RUNS_MORE,
    keys::RUNS_NONE,
    keys::RUNS_NOT_ASKED,
    keys::RUNS_READING,
    keys::SAY_ABORTED,
    keys::SAY_ABORTED_ANALYSIS,
    keys::SAY_ABORTED_RUN,
    keys::SAY_ABORTED_STEP,
    keys::SAY_ANALYSIS,
    keys::SAY_DEADLINE,
    keys::SAY_DEGRADED,
    keys::SAY_EXPERIMENT,
    keys::SAY_INCONCLUSIVE,
    keys::SAY_INCONCLUSIVE_STEP,
    keys::SAY_INVALID,
    keys::SAY_NOT_OBSERVED,
    keys::SAY_PODS,
    keys::SAY_PODS_SAME,
    keys::SAY_PODS_STEP,
    keys::SAY_POST_PROMOTION,
    keys::SAY_PRE_PROMOTION,
    keys::SAY_PREVIEW,
    keys::SAY_PREVIEW_UNTIL,
    keys::SAY_SPEC_PAUSED,
    keys::SAY_STEP_PAUSE,
    keys::SAY_STEP_PAUSE_UNTIL,
    keys::SEE_ANALYSIS,
    keys::SINCE,
    keys::STEP_ANALYSIS,
    keys::STEP_DONE,
    keys::STEP_END,
    keys::STEP_END_WHAT,
    keys::STEP_EXPERIMENT,
    keys::STEP_HEADER,
    keys::STEP_MIRROR,
    keys::STEP_NEXT,
    keys::STEP_NOW,
    keys::STEP_NUMBER,
    keys::STEP_OTHER,
    keys::STEP_PAUSE,
    keys::STEP_PAUSE_FOREVER,
    keys::STEP_PLUGIN,
    keys::STEP_SCALE,
    keys::STEP_STOPPED,
    keys::STEP_WEIGHT,
    keys::STEPS,
    keys::STRATEGY,
    keys::SUB_ABORTED,
    keys::SUB_PODS,
    keys::SUB_PREVIEW,
    keys::SUB_TRAFFIC,
    keys::TEMPLATE,
    keys::THE_NEW,
    keys::THE_VERSION,
    keys::VERSION_ACTIVE,
    keys::VERSION_NEW,
    keys::VERSION_NO_PODS,
    keys::VERSION_NUMBER,
    keys::VERSION_OF_PODS,
    keys::VERSION_OF_TRAFFIC,
    keys::VERSION_PODS,
    keys::VERSION_PREVIEW,
    keys::VERSION_STABLE,
    keys::VERSIONS,
    keys::WANTED,
];

/// The texts of one order: its button, the title of its popup (`{kind}`, `{name}`), the button
/// of this popup and its toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderTexts {
    /// The button of the detail and of the menus.
    pub action: &'static str,
    /// The title of its popup.
    pub title: &'static str,
    /// The action button of its popup.
    pub submit: &'static str,
    /// Its toast.
    pub applied: &'static str,
}

/// The texts of `order`. A restart has the words of the one of a Deployment.
pub const fn order(order: RolloutOrder) -> OrderTexts {
    let (action, title, submit, applied) = match order {
        RolloutOrder::Promote => (
            keys::PROMOTE_ACTION,
            keys::PROMOTE_TITLE,
            keys::PROMOTE_SUBMIT,
            keys::PROMOTE_APPLIED,
        ),
        RolloutOrder::PromoteFull => (
            keys::PROMOTE_FULL_ACTION,
            keys::PROMOTE_FULL_TITLE,
            keys::PROMOTE_FULL_SUBMIT,
            keys::PROMOTE_APPLIED,
        ),
        RolloutOrder::Abort => (
            keys::ABORT_ACTION,
            keys::ABORT_TITLE,
            keys::ABORT_SUBMIT,
            keys::ABORT_APPLIED,
        ),
        RolloutOrder::Retry => (
            keys::RETRY_ACTION,
            keys::RETRY_TITLE,
            keys::RETRY_SUBMIT,
            keys::RETRY_APPLIED,
        ),
        RolloutOrder::Restart => (
            crate::keys::RESTART_ACTION,
            keys::RESTART_TITLE,
            keys::RESTART_SUBMIT,
            crate::keys::RESTART_APPLIED,
        ),
    };
    OrderTexts {
        action,
        title,
        submit,
        applied,
    }
}

/// The word of what a step does.
pub const fn step(kind: &StepKind) -> &'static str {
    match kind {
        StepKind::Weight { .. } => keys::STEP_WEIGHT,
        StepKind::Pause { .. } => keys::STEP_PAUSE,
        StepKind::Analysis { .. } => keys::STEP_ANALYSIS,
        StepKind::Experiment => keys::STEP_EXPERIMENT,
        StepKind::Scale => keys::STEP_SCALE,
        StepKind::HeaderRoute => keys::STEP_HEADER,
        StepKind::MirrorRoute => keys::STEP_MIRROR,
        StepKind::Plugin { .. } => keys::STEP_PLUGIN,
        StepKind::Other => keys::STEP_OTHER,
    }
}

/// The word of what a version is.
pub const fn role(role: VersionRole) -> &'static str {
    match role {
        VersionRole::New => keys::VERSION_NEW,
        VersionRole::Stable => keys::VERSION_STABLE,
        VersionRole::Active => keys::VERSION_ACTIVE,
        VersionRole::Preview => keys::VERSION_PREVIEW,
    }
}

/// The word of how an analysis, or one of its metrics, goes.
pub const fn run(phase: RunPhase) -> &'static str {
    match phase {
        RunPhase::Pending => keys::RUN_PENDING,
        RunPhase::Running => keys::RUN_RUNNING,
        RunPhase::Successful => keys::RUN_SUCCESSFUL,
        RunPhase::Failed => keys::RUN_FAILED,
        RunPhase::Error => keys::RUN_ERROR,
        RunPhase::Inconclusive => keys::RUN_INCONCLUSIVE,
    }
}

/// `text` where a part in its middle may be empty (a date nobody wrote): without the space
/// that part leaves. French keeps the space before its colon.
pub fn tidy(text: &str, locale: crate::Locale) -> String {
    let mut text = text.replace("  ", " ").replace(" .", ".");
    if locale != crate::Locale::Fr {
        text = text.replace(" :", ":");
    }
    text.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Locale;

    #[test]
    fn a_sentence_without_its_date_has_no_hole() {
        assert_eq!(
            tidy("Paused at step 5 : wait", Locale::En),
            "Paused at step 5: wait"
        );
        assert_eq!(
            tidy("À l'étape 5  : rien", Locale::Fr),
            "À l'étape 5 : rien"
        );
        assert_eq!(tidy("Abandonné .", Locale::Fr), "Abandonné.");
    }

    #[test]
    fn each_order_has_its_own_button() {
        let texts: std::collections::BTreeSet<&str> = RolloutOrder::ALL
            .into_iter()
            .map(|wanted| order(wanted).action)
            .collect();
        assert_eq!(texts.len(), RolloutOrder::ALL.len());
    }
}
