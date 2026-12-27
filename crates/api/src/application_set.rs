//! An ApplicationSet of Argo CD: the Applications it made, and why it makes none, or not the
//! ones expected. Everything comes from the object itself; no request is sent to fill it.
//!
//! # What is not here
//!
//! The parameters its generators give, the elements of a list, the values of its template (the
//! Helm values too): they can hold what somebody typed as a password. A generator has its
//! kind, and the repository it reads without the user name and the password of its address.

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::resources::argo;
use crate::rows::Severity;
use crate::time::UnixMillis;

/// The plural of ApplicationSets, in the group `argoproj.io`.
pub const APPLICATION_SETS: &str = "applicationsets";

/// Most Applications of one ApplicationSet kept, the ones to look at first;
/// [`ApplicationSetDepth::more`] counts the rest.
pub const MAX_APPLICATIONS: usize = 1_000;

/// Most generators kept.
pub const MAX_GENERATORS: usize = 50;

/// Why an ApplicationSet is where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetWhy {
    /// A generator could not give its parameters: nothing is created or updated.
    Generator,
    /// The parameters do not fit the template: nothing is created or updated.
    Template,
    /// Some Applications are not valid (a project or a destination that is not known, two
    /// with the same name): these ones are not created or updated.
    Invalid,
    /// Argo CD could not create, update or delete an Application.
    Write,
    /// Another error: the message says it.
    Error,
    /// Nothing is wrong, and its generators match nothing.
    Empty,
    /// The controller has written nothing yet: it has not seen it, or it does not run.
    NotSeen,
    /// Its Applications are updated step by step, and one step waits.
    Waiting,
}

impl SetWhy {
    /// It is an error, not a wait.
    pub const fn fails(self) -> bool {
        matches!(
            self,
            Self::Generator | Self::Template | Self::Invalid | Self::Write | Self::Error
        )
    }
}

/// One generator. A matrix or a merge has the ones it is made of right after it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Generator {
    /// Its kind, as the spec writes it (`git`, `clusters`, `list`).
    pub kind: String,
    /// The repository, the project or the organisation it reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The revision it reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The paths of the directories or of the files it looks for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// How many elements a list has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elements: Option<u32>,
    /// It keeps a part of what it finds only (a selector).
    #[serde(default)]
    pub selected: bool,
    /// It is a part of the generator before it.
    #[serde(default)]
    pub nested: bool,
}

/// Where a progressive sync stands for one Application (`status.applicationStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// It has a change to deploy, and its turn has not come.
    Waiting,
    /// Its sync is asked for.
    Pending,
    /// It deploys.
    Progressing,
    /// It is done.
    Healthy,
}

/// One Application of an ApplicationSet.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MadeApplication {
    /// Its name.
    pub name: String,
    /// Its namespace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<ObjectKey>,
    /// Its sync status, as Argo CD says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<String>,
    /// Its health, as Argo CD says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<String>,
    /// Its step in a progressive sync, from 1; `None`: in none, or there are no steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    /// Where it stands in its step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StepState>,
    /// What Argo CD says of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl MadeApplication {
    /// How it goes, as in the list of Applications.
    pub fn severity(&self) -> Severity {
        argo::application_severity(self.sync.as_deref(), self.health.as_deref())
    }
}

/// One step of a progressive sync.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncStep {
    /// The labels it takes, as written (`env in (prod)`); none: every Application.
    pub labels: Vec<String>,
    /// How many at a time (`maxUpdate`), as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_a_time: Option<String>,
}

/// What an ApplicationSet makes, and why not more.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ApplicationSetDepth {
    /// Why it is where it is; `None` when all is well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<SetWhy>,
    /// The reason of the controller (`ApplicationGenerationFromParamsError`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Its message, word for word, without the password of an address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Since when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<UnixMillis>,
    /// Its generators.
    pub generators: Vec<Generator>,
    /// The Applications it made.
    pub applications: Vec<MadeApplication>,
    /// The ones not kept, here or by Argo CD itself.
    #[serde(default)]
    pub more: u32,
    /// Argo CD lists the Applications it made. False: an Argo CD before 2.12, whose status
    /// does not say them while the app holds one.
    pub listed: bool,
    /// The steps of its progressive sync; none: all its Applications at once.
    pub steps: Vec<SyncStep>,
    /// It has steps, and nothing says that the controller follows them: progressive syncs
    /// are off unless they were turned on.
    pub steps_off: bool,
    /// The project its template names, when it is written there and not made of parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// What it may do to its Applications (`create-only`), when the spec says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
}

impl ApplicationSetDepth {
    /// How many Applications it made.
    pub fn count(&self) -> usize {
        self.applications.len() + usize::try_from(self.more).unwrap_or(usize::MAX)
    }

    /// The first step that is not done, and its Applications that are not healthy; `None`
    /// without steps, or when they are all done.
    pub fn current_step(&self) -> Option<u32> {
        self.applications
            .iter()
            .filter(|application| application.state != Some(StepState::Healthy))
            .filter_map(|application| application.step)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_step_that_waits_is_the_first_one_not_done() {
        let application = |step: Option<u32>, state: Option<StepState>| MadeApplication {
            step,
            state,
            ..MadeApplication::default()
        };
        let mut set = ApplicationSetDepth {
            applications: vec![
                application(Some(1), Some(StepState::Healthy)),
                application(Some(3), Some(StepState::Waiting)),
                application(Some(2), Some(StepState::Progressing)),
                application(None, Some(StepState::Waiting)),
            ],
            more: 2,
            ..ApplicationSetDepth::default()
        };
        assert_eq!((set.current_step(), set.count()), (Some(2), 6));
        set.applications.truncate(1);
        assert_eq!(set.current_step(), None);
    }

    #[test]
    fn an_application_nothing_says_is_not_healthy() {
        let mut application = MadeApplication::default();
        assert_eq!(application.severity(), Severity::Unknown);
        application.sync = Some("OutOfSync".to_string());
        application.health = Some("Healthy".to_string());
        assert_eq!(application.severity(), Severity::Warning);
    }

    /// As in the list of Applications.
    #[test]
    fn an_application_argo_cd_cannot_judge_is_unknown() {
        for (sync, health) in [("Unknown", "Healthy"), ("Synced", "Unknown")] {
            let application = MadeApplication {
                sync: Some(sync.to_string()),
                health: Some(health.to_string()),
                ..MadeApplication::default()
            };
            assert_eq!(application.severity(), Severity::Unknown, "{sync} {health}");
        }
    }
}
