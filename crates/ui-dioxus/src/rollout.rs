//! The versions of the Deployment open in the detail, without drawing: what the host said
//! of them, and "Revenir à cette version…".
//!
//! The UI asks for nothing: opening the detail of a Deployment makes the host read its
//! ReplicaSets ([`kd_api::rollout`]) and send [`Event::RolloutUpdated`], again each time it
//! reads them again. [`apply`] keeps the last one. Before it comes the versions are being
//! read ([`state_of`]).
//!
//! "Revenir en arrière…" of the action bar, the menu of a row and the palette goes back to
//! the version before the current one; the button of a version goes back to that one
//! ([`request`]). Both only ask the host for its popup.

use kd_api::protected::ProtectedAction;
use kd_api::rollout::RolloutState;
use kd_api::{Command, Event, ObjectKey};

use crate::state::UiState;

/// What the host said of the versions of a Deployment.
#[derive(Debug, Clone, PartialEq)]
pub struct RolloutData {
    /// The Deployment.
    pub deployment: ObjectKey,
    /// Where its versions stand.
    pub state: RolloutState,
}

/// What the UI owns about the versions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RolloutUi {
    /// The version whose changes are unfolded, and its Deployment.
    pub open: Option<(ObjectKey, u64)>,
}

/// Keeps the versions of `event` ([`Event::RolloutUpdated`]).
pub fn apply(data: &mut Option<RolloutData>, event: Event) {
    if let Event::RolloutUpdated { deployment, state } = event {
        *data = Some(RolloutData { deployment, state });
    }
}

/// Where the versions of `deployment` stand: being read until the host says more.
pub fn state_of<'d>(data: &'d Option<RolloutData>, deployment: &ObjectKey) -> &'d RolloutState {
    data.as_ref()
        .filter(|data| data.deployment == *deployment)
        .map_or(&RolloutState::Reading, |data| &data.state)
}

/// The request of a rollback of `deployment` to `revision` (`None`: to the version before
/// the current one): the host answers with its popup or why it cannot run.
pub fn request(deployment: &ObjectKey, revision: Option<u64>) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Rollback {
            object: deployment.clone(),
            revision,
        },
    }
}

/// "Revenir à cette version…" clicked: the command to send. `None` while the click guard
/// of the detail runs ([`UiState::detail_click_guarded`]).
pub fn request_click(ui: &UiState, deployment: &ObjectKey, revision: u64) -> Option<Command> {
    (!ui.detail_click_guarded()).then(|| request(deployment, Some(revision)))
}

/// Whether the changes of `revision` of `deployment` are unfolded.
pub fn is_open(ui: &RolloutUi, deployment: &ObjectKey, revision: u64) -> bool {
    ui.open
        .as_ref()
        .is_some_and(|(open, at)| open == deployment && *at == revision)
}

/// Unfolds the changes of `revision` of `deployment` (one version at a time), or folds
/// them.
pub fn toggle(ui: &mut RolloutUi, deployment: &ObjectKey, revision: u64) {
    ui.open = (!is_open(ui, deployment, revision)).then(|| (deployment.clone(), revision));
}

#[cfg(test)]
mod tests {
    use kd_api::rollout::RolloutHistory;

    use super::*;
    use crate::protected::fixture::{application, deployment};

    #[test]
    fn the_versions_of_another_deployment_are_never_shown() {
        let mut data = None;
        let read = RolloutState::Read {
            history: RolloutHistory::default(),
        };
        assert_eq!(state_of(&data, &deployment()), &RolloutState::Reading);
        apply(
            &mut data,
            Event::RolloutUpdated {
                deployment: deployment(),
                state: read.clone(),
            },
        );
        assert_eq!(state_of(&data, &deployment()), &read);
        assert_eq!(state_of(&data, &application()), &RolloutState::Reading);
    }

    #[test]
    fn one_version_is_unfolded_at_a_time() {
        let mut ui = RolloutUi::default();
        toggle(&mut ui, &deployment(), 3);
        assert!(is_open(&ui, &deployment(), 3) && !is_open(&ui, &deployment(), 2));
        assert!(!is_open(&ui, &application(), 3));
        toggle(&mut ui, &deployment(), 2);
        assert!(is_open(&ui, &deployment(), 2) && !is_open(&ui, &deployment(), 3));
        toggle(&mut ui, &deployment(), 2);
        assert_eq!(ui, RolloutUi::default());
    }

    #[test]
    fn a_click_names_its_version() {
        let ui = UiState::default();
        let Some(Command::RequestProtectedAction { action }) = request_click(&ui, &deployment(), 3)
        else {
            panic!("a request");
        };
        assert!(action.has_valid_target());
        assert_eq!(
            action,
            ProtectedAction::Rollback {
                object: deployment(),
                revision: Some(3),
            }
        );
    }
}
