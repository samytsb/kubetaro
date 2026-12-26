//! The requests an operator carries out, without drawing: "Actualiser…" and
//! "Synchroniser…" of an Argo CD Application, "Resynchroniser…" of an ExternalSecret,
//! "Renouveler…" of a Certificate. Each one only asks the host for its popup
//! ([`request`]); on several checked rows the group does ([`group_action`]). A renewal has
//! no group: each one asks the issuer for a certificate, and some issuers count them.
//!
//! # The option of a popup
//!
//! The popup of a refresh and of a sync has one box to tick ("Actualisation forcée",
//! "Supprimer aussi ce qui n'est plus dans la source"), never ticked at first. The host
//! holds what the popup says: a tick asks it for the same popup with the other choice
//! ([`Command::ChangeProtectedOption`], or the same group again). That popup has a new
//! number and is still the same one on screen: the focus stays where it is, and its
//! action button waits for its guard again, since it does something else now
//! ([`crate::protected::reconcile_popup`]).
//!
//! # The popup of a sync
//!
//! It opens at once and the host reads the Application: until then it says so and its
//! action button is off ([`reads`]). The one of a rollback ([`crate::rollout`]) and the one
//! of an order of a Rollout ([`crate::argo_rollout`]) do the same.

use kd_api::group::GroupAction;
use kd_api::protected::{ProtectedAction, is_application, is_certificate, is_external_secret};
use kd_api::view::TableId;
use kd_api::{Command, ObjectKey};

use crate::actions::ObjectAction;
use crate::protected::{ActionKind, ProtectedData};
use crate::state::{CLICK_GUARD, UiState};

/// The actions of `key` an operator carries out, in order. None for another kind.
pub fn actions(key: &ObjectKey) -> Vec<ObjectAction> {
    if key.namespace.is_none() {
        Vec::new()
    } else if is_application(key.kind) {
        vec![ObjectAction::Refresh, ObjectAction::Sync]
    } else if is_external_secret(key.kind) {
        vec![ObjectAction::Resync]
    } else if is_certificate(key.kind) {
        vec![ObjectAction::Renew]
    } else {
        Vec::new()
    }
}

/// The request of `action` of `key`: the host answers with its popup or why it cannot run.
/// Nothing changes in the cluster before the button of that popup. The option is off.
pub fn request(key: &ObjectKey, action: ObjectAction) -> Option<Command> {
    let object = key.clone();
    let action = match action {
        ObjectAction::Refresh => ProtectedAction::Refresh {
            object,
            hard: false,
        },
        ObjectAction::Sync => ProtectedAction::Sync {
            object,
            prune: false,
        },
        ObjectAction::Resync => ProtectedAction::Resync { object },
        ObjectAction::Renew => ProtectedAction::Renew { object },
        ObjectAction::Rollout(order) => ProtectedAction::OrderRollout { object, order },
        _ => return None,
    };
    Some(Command::RequestProtectedAction { action })
}

/// The group action of `action`, its option off. None for a renewal, one at a time.
pub fn group_action(action: ObjectAction) -> Option<GroupAction> {
    match action {
        ObjectAction::Refresh => Some(GroupAction::Refresh { hard: false }),
        ObjectAction::Sync => Some(GroupAction::Sync { prune: false }),
        ObjectAction::Resync => Some(GroupAction::Resync),
        _ => None,
    }
}

/// The gate of `action`, when an operator carries it out, or for a rollback.
pub fn kind_of(action: &ProtectedAction) -> Option<ActionKind> {
    match action {
        ProtectedAction::Refresh { .. } => Some(ActionKind::Refresh),
        ProtectedAction::Sync { .. } => Some(ActionKind::Sync),
        ProtectedAction::Resync { .. } => Some(ActionKind::Resync),
        ProtectedAction::Renew { .. } => Some(ActionKind::Renew),
        ProtectedAction::Rollback { .. }
        | ProtectedAction::RollBackRelease { .. }
        | ProtectedAction::RollBackApplication { .. } => Some(ActionKind::Rollback),
        ProtectedAction::UpgradeRelease { .. } => Some(ActionKind::Upgrade),
        ProtectedAction::OrderRollout { .. } => Some(ActionKind::Rollout),
        ProtectedAction::OrderPolicy { .. } => Some(ActionKind::Policy),
        _ => None,
    }
}

/// What the popup on screen asks, its option aside: the same popup as long as it does not
/// change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// An action on one object.
    One(ProtectedAction),
    /// An action on the checked rows of a list.
    Group(TableId, GroupAction),
}

/// What the popup on screen asks. None without a popup.
pub fn asked(data: &ProtectedData) -> Option<Asked> {
    if let Some(group) = &data.group.confirmation {
        return Some(Asked::Group(group.table, group.action.with_option(false)));
    }
    data.confirmation
        .as_ref()
        .map(|pending| Asked::One(pending.action.clone().with_option(false)))
}

/// Whether the box of the popup on screen is ticked. None: its action has no option.
pub fn option(data: &ProtectedData) -> Option<bool> {
    match &data.group.confirmation {
        Some(group) => group.action.option(),
        None => data.confirmation.as_ref()?.action.option(),
    }
}

/// Whether the popup on screen waits for what the host reads: its action button is off.
pub fn reads(data: &ProtectedData) -> bool {
    data.confirmation.as_ref().is_some_and(|pending| {
        let facts = pending.write.as_ref();
        match pending.action {
            ProtectedAction::Sync { .. } => facts.is_none_or(|facts| facts.sync.is_none()),
            ProtectedAction::Rollback { .. } => facts.is_none_or(|facts| facts.rollback.is_none()),
            ProtectedAction::RollBackApplication { .. } => {
                facts.is_none_or(|facts| facts.application.is_none())
            }
            ProtectedAction::OrderRollout { .. } => {
                facts.is_none_or(|facts| facts.rollout.is_none())
            }
            ProtectedAction::OrderPolicy { .. } => facts.is_none_or(|facts| facts.policy.is_none()),
            ProtectedAction::RemoveFinalizer { .. } => {
                facts.is_none_or(|facts| facts.finalizer.is_none())
            }
            ProtectedAction::Exec { .. } => {
                crate::debug_shell::facts(pending).is_some_and(|debug| debug.ready().is_none())
            }
            _ => false,
        }
    })
}

/// What a tick asks the host.
#[derive(Debug, Clone, PartialEq)]
pub enum Tick {
    /// This command: the popup of one object with the other choice.
    One(Command),
    /// The popup of the group again, with this action on the checked rows of this list.
    Group(TableId, GroupAction),
}

/// The box of the popup was ticked or cleared. None without a box, once the action was
/// sent, and for [`CLICK_GUARD`] after the popup opened: the second click of a double
/// click never ticks "Supprimer aussi…".
pub fn tick(ui: &UiState, data: &ProtectedData) -> Option<Tick> {
    let on = !option(data)?;
    let popup = &ui.protected.popup;
    let request = crate::protected::pending_request(data);
    let opened = popup
        .first
        .is_none_or(|(_, at)| ui.clock.now() >= at + CLICK_GUARD);
    if popup.request != request || popup.sent || !opened {
        return None;
    }
    if let Some(group) = &data.group.confirmation {
        return Some(Tick::Group(group.table, group.action.with_option(on)));
    }
    request.map(|request| Tick::One(Command::ChangeProtectedOption { request, on }))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use kd_api::Event;
    use kd_api::protected::SyncFacts;

    use super::*;
    use crate::protected::fixture::{application, certificate, sync_confirmation};
    use crate::protected::{ConfirmButton, press_action, reconcile_popup};
    use crate::state::Clock;

    #[test]
    fn each_kind_has_its_own_requests_and_a_renewal_has_no_group() {
        use ObjectAction::*;
        let external_secret = ObjectKey::namespaced(kd_api::Kind::ExternalSecret, "payments", "db");
        assert_eq!(actions(&application()), [Refresh, Sync]);
        assert_eq!(actions(&external_secret), [Resync]);
        assert_eq!(actions(&certificate()), [Renew]);
        assert!(actions(&crate::protected::fixture::deployment()).is_empty());
        for key in [application(), external_secret, certificate()] {
            for action in actions(&key) {
                let Some(Command::RequestProtectedAction { action: asked }) = request(&key, action)
                else {
                    panic!("{action:?}");
                };
                assert_eq!(asked.object(), &key);
                assert!(asked.has_valid_target(), "{asked:?}");
                assert_ne!(asked.option(), Some(true), "never ticked at first");
                assert_eq!(kind_of(&asked), action.gate());
                assert_eq!(group_action(action).is_none(), action == Renew);
            }
        }
    }

    /// The popup of a sync: it reads, then shows what it deploys, then prunes. One popup
    /// for the user, a new number each time for the host.
    #[test]
    fn a_tick_and_a_read_keep_the_popup_and_its_focus() {
        let t0 = Instant::now();
        let mut data = ProtectedData::default();
        let mut ui = UiState::default();
        let show = |data: &mut ProtectedData, ui: &mut UiState, request, prune, facts, at| {
            ui.clock = Clock::Fixed(at);
            data.apply(Event::ConfirmationRequired {
                request: Box::new(sync_confirmation(request, prune, facts)),
            });
            reconcile_popup(&mut ui.protected, data, at);
        };
        show(&mut data, &mut ui, 4, false, None, t0);
        assert!(reads(&data));
        assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Cancel));
        // The second click of a double click ticks nothing.
        assert_eq!(tick(&ui, &data), None);

        // Read: the focus stays, the button can be pressed once its guard ends.
        let read = t0 + CLICK_GUARD;
        ui.protected.popup.focus = Some(ConfirmButton::Option);
        show(
            &mut data,
            &mut ui,
            5,
            false,
            Some(SyncFacts::default()),
            read,
        );
        assert!(!reads(&data));
        assert_eq!(ui.protected.popup.first, Some((4, t0)));
        assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Option));
        assert_eq!(press_action(&mut ui, &data), None, "its guard runs again");
        assert_eq!(
            tick(&ui, &data),
            Some(Tick::One(Command::ChangeProtectedOption {
                request: 5,
                on: true
            }))
        );

        let pruned = read + CLICK_GUARD;
        show(
            &mut data,
            &mut ui,
            6,
            true,
            Some(SyncFacts::default()),
            pruned,
        );
        assert_eq!(option(&data), Some(true));
        assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Option));
        assert_eq!(press_action(&mut ui, &data), None);
        ui.clock = Clock::Fixed(pruned + CLICK_GUARD);
        assert_eq!(
            press_action(&mut ui, &data),
            Some(Command::ConfirmProtectedAction { request: 6 })
        );
        assert_eq!(tick(&ui, &data), None, "sent");

        // Another popup is a new one: "Annuler" again.
        data.confirmation = None;
        reconcile_popup(&mut ui.protected, &data, pruned);
        show(&mut data, &mut ui, 9, false, None, pruned);
        assert_eq!(ui.protected.popup.first, Some((9, pruned)));
        assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Cancel));
    }

    #[test]
    fn a_popup_that_reads_cannot_be_confirmed() {
        let opened = Instant::now();
        let mut data = ProtectedData::default();
        data.apply(Event::ConfirmationRequired {
            request: Box::new(sync_confirmation(3, false, None)),
        });
        let mut ui = UiState::default();
        reconcile_popup(&mut ui.protected, &data, opened);
        ui.clock = Clock::Fixed(opened + CLICK_GUARD);
        assert_eq!(press_action(&mut ui, &data), None);
    }
}
