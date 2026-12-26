//! The texts of an ApplicationSet of Argo CD: why it makes nothing, the Applications it made,
//! its generators and the steps of its progressive sync. What Argo CD writes (`Synced`,
//! `Degraded`, `Waiting`) stays as it writes it.

/// The keys, each with its English text.
pub mod keys {
    /// "State".
    pub const COLUMN_STATE: &str = "application_set.column.state";
    /// "Copy the message".
    pub const COPY_MESSAGE: &str = "application_set.copy_message";
    /// "clusters registered in Argo CD".
    pub const GENERATOR_CLUSTERS: &str = "application_set.generator.clusters";
    /// "{count} elements" (counted).
    pub const GENERATOR_ELEMENTS: &str = "application_set.generator.elements";
    /// "paths {paths}".
    pub const GENERATOR_PATHS: &str = "application_set.generator.paths";
    /// "revision {revision}".
    pub const GENERATOR_REVISION: &str = "application_set.generator.revision";
    /// "filtered by labels".
    pub const GENERATOR_SELECTED: &str = "application_set.generator.selected";
    /// "Generators".
    pub const GENERATORS: &str = "application_set.generators";
    /// "Applications created".
    pub const MADE: &str = "application_set.made";
    /// "{count} more are not shown" (counted).
    pub const MORE: &str = "application_set.more";
    /// "No Application was created.".
    pub const NONE: &str = "application_set.none";
    /// "This version of Argo CD does not write the list of its Applications in the
    /// ApplicationSet: it does from version 2.12 on.".
    pub const NOT_LISTED: &str = "application_set.not_listed";
    /// "What it may do".
    pub const POLICY: &str = "application_set.policy";
    /// "create, delete".
    pub const POLICY_CREATE_DELETE: &str = "application_set.policy.create_delete";
    /// "create".
    pub const POLICY_CREATE_ONLY: &str = "application_set.policy.create_only";
    /// "create, change".
    pub const POLICY_CREATE_UPDATE: &str = "application_set.policy.create_update";
    /// "create, change, delete".
    pub const POLICY_SYNC: &str = "application_set.policy.sync";
    /// "Progressive sync".
    pub const PROGRESSIVE: &str = "application_set.progressive";
    /// "no".
    pub const PROGRESSIVE_NO: &str = "application_set.progressive.no";
    /// "{count} steps" (counted).
    pub const PROGRESSIVE_STEPS: &str = "application_set.progressive.steps";
    /// "Project of the template".
    pub const PROJECT: &str = "application_set.project";
    /// "The generators find nothing: there is no Application to create.".
    pub const SAY_EMPTY: &str = "application_set.say.empty";
    /// "Argo CD reports an error on this ApplicationSet.".
    pub const SAY_ERROR: &str = "application_set.say.error";
    /// "Argo CD cannot read the {kind} generator: nothing has been created or updated
    /// {since}.".
    pub const SAY_GENERATOR: &str = "application_set.say.generator";
    /// "Argo CD cannot read one of the generators: nothing has been created or updated
    /// {since}.".
    pub const SAY_GENERATORS: &str = "application_set.say.generators";
    /// "Some Applications are not valid: Argo CD does not create or update them.".
    pub const SAY_INVALID: &str = "application_set.say.invalid";
    /// "Argo CD has written nothing on this ApplicationSet yet.".
    pub const SAY_NOT_SEEN: &str = "application_set.say.not_seen";
    /// "The template does not fit what the generators give: nothing has been created or
    /// updated {since}.".
    pub const SAY_TEMPLATE: &str = "application_set.say.template";
    /// "Sync by steps: Argo CD is at step {step} of {count}.".
    pub const SAY_WAITING: &str = "application_set.say.waiting";
    /// "Sync by steps: some Applications wait for their turn.".
    pub const SAY_WAITING_UNKNOWN: &str = "application_set.say.waiting_unknown";
    /// "Argo CD could not create, change or delete an Application.".
    pub const SAY_WRITE: &str = "application_set.say.write";
    /// "Step {step}".
    pub const STAGE: &str = "application_set.stage";
    /// "{count} at a time".
    pub const STAGE_AT_A_TIME: &str = "application_set.stage.at_a_time";
    /// "{count} Applications" (counted).
    pub const STAGE_COUNT: &str = "application_set.stage.count";
    /// "In no step".
    pub const STAGE_NONE: &str = "application_set.stage.none";
    /// "Argo CD will not sync them".
    pub const STAGE_NONE_WHY: &str = "application_set.stage.none_why";
    /// "This ApplicationSet describes steps, but nothing says that Argo CD follows them:
    /// progressive syncs are off until they are turned on in Argo CD.".
    pub const STEPS_OFF: &str = "application_set.steps_off";
    /// "Argo CD does not take this for an error. Look at the paths, the revision and the
    /// labels the generators search for.".
    pub const SUB_EMPTY: &str = "application_set.sub.empty";
    /// "{count} Applications already created stay as they were. A new one comes only once
    /// the error is fixed." (counted).
    pub const SUB_KEPT: &str = "application_set.sub.kept";
    /// "No Application has been created yet.".
    pub const SUB_NONE: &str = "application_set.sub.none";
    /// "The controller argocd-applicationset-controller may not be running, or does not
    /// watch this namespace.".
    pub const SUB_NOT_SEEN: &str = "application_set.sub.not_seen";
    /// "A step begins only once all the Applications of the step before are Healthy.".
    pub const SUB_WAITING: &str = "application_set.sub.waiting";
    /// "Step {next} waits for step {step}.".
    pub const WAITS: &str = "application_set.waits";
    /// "Not Healthy yet: {names}.".
    pub const WAITS_WHY: &str = "application_set.waits_why";
}

/// Every key of these texts (the counted ones without `.one` and `.other`).
pub const ALL_KEYS: &[&str] = &[
    keys::COLUMN_STATE,
    keys::COPY_MESSAGE,
    keys::GENERATOR_CLUSTERS,
    keys::GENERATOR_ELEMENTS,
    keys::GENERATOR_PATHS,
    keys::GENERATOR_REVISION,
    keys::GENERATOR_SELECTED,
    keys::GENERATORS,
    keys::MADE,
    keys::MORE,
    keys::NONE,
    keys::NOT_LISTED,
    keys::POLICY,
    keys::POLICY_CREATE_DELETE,
    keys::POLICY_CREATE_ONLY,
    keys::POLICY_CREATE_UPDATE,
    keys::POLICY_SYNC,
    keys::PROGRESSIVE,
    keys::PROGRESSIVE_NO,
    keys::PROGRESSIVE_STEPS,
    keys::PROJECT,
    keys::SAY_EMPTY,
    keys::SAY_ERROR,
    keys::SAY_GENERATOR,
    keys::SAY_GENERATORS,
    keys::SAY_INVALID,
    keys::SAY_NOT_SEEN,
    keys::SAY_TEMPLATE,
    keys::SAY_WAITING,
    keys::SAY_WAITING_UNKNOWN,
    keys::SAY_WRITE,
    keys::STAGE,
    keys::STAGE_AT_A_TIME,
    keys::STAGE_COUNT,
    keys::STAGE_NONE,
    keys::STAGE_NONE_WHY,
    keys::STEPS_OFF,
    keys::SUB_EMPTY,
    keys::SUB_KEPT,
    keys::SUB_NONE,
    keys::SUB_NOT_SEEN,
    keys::SUB_WAITING,
    keys::WAITS,
    keys::WAITS_WHY,
];

/// The text of what `spec.syncPolicy.applicationsSync` lets it do; `None` for a word this app
/// does not know.
pub fn policy(word: &str) -> Option<&'static str> {
    Some(match word {
        "create-only" => keys::POLICY_CREATE_ONLY,
        "create-update" => keys::POLICY_CREATE_UPDATE,
        "create-delete" => keys::POLICY_CREATE_DELETE,
        "sync" => keys::POLICY_SYNC,
        _ => return None,
    })
}
