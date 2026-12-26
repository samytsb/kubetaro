//! The texts of the requests an operator carries out: the refresh and the sync of an Argo
//! CD Application, the resync of an ExternalSecret, the renewal of a Certificate. The
//! functions here pick the text of an action, for one object (a rollback takes the ones of
//! [`crate::rollout`], the one of an Application the ones of [`crate::application`] too); a group picks its own ([`crate::group`]).

use kd_api::protected::ProtectedAction;

use crate::{application, argo_rollout, compliance, deletion, rollout};

/// The keys, each with its English text.
pub mod keys {
    /// "Refresh…": the button of an Application (the action bar, the menu of a row, the
    /// palette).
    pub const REFRESH_ACTION: &str = "argo.refresh.action";
    /// "Sync…".
    pub const SYNC_ACTION: &str = "argo.sync.action";
    /// "Resync…": the button of an ExternalSecret.
    pub const RESYNC_ACTION: &str = "eso.resync.action";
    /// "Renew…": the button of a Certificate.
    pub const RENEW_ACTION: &str = "cert.renew.action";

    /// "Refresh {kind} {name}": the title of the popup.
    pub const REFRESH_TITLE: &str = "argo.refresh.title";
    /// "Sync {kind} {name}".
    pub const SYNC_TITLE: &str = "argo.sync.title";
    /// "Resync {kind} {name}".
    pub const RESYNC_TITLE: &str = "eso.resync.title";
    /// "Renew {kind} {name}".
    pub const RENEW_TITLE: &str = "cert.renew.title";

    /// "Refresh": the action button of the popup.
    pub const REFRESH_SUBMIT: &str = "argo.refresh.submit";
    /// "Sync".
    pub const SYNC_SUBMIT: &str = "argo.sync.submit";
    /// "Sync and prune": a sync that deletes.
    pub const SYNC_SUBMIT_PRUNE: &str = "argo.sync.submit_prune";
    /// "Resync now".
    pub const RESYNC_SUBMIT: &str = "eso.resync.submit";
    /// "Renew".
    pub const RENEW_SUBMIT: &str = "cert.renew.submit";

    /// What a refresh does, in its popup.
    pub const REFRESH_EFFECT: &str = "argo.refresh.effect";
    /// What a sync does.
    pub const SYNC_EFFECT: &str = "argo.sync.effect";
    /// What a resync does.
    pub const RESYNC_EFFECT: &str = "eso.resync.effect";
    /// What a renewal does.
    pub const RENEW_EFFECT: &str = "cert.renew.effect";

    /// "Hard refresh: …": the box to tick in the popup of a refresh.
    pub const REFRESH_HARD: &str = "argo.refresh.hard";
    /// "Also delete what is no longer in the source (prune)": the one of a sync.
    pub const SYNC_PRUNE: &str = "argo.sync.prune";

    /// "Reading the Application…": the popup of a sync before it knows what it deploys.
    pub const SYNC_READING: &str = "argo.sync.reading";
    /// "Source": the repository, in the recap of a sync.
    pub const SYNC_SOURCE: &str = "argo.sync.source";
    /// "Target revision": what the spec asks for.
    pub const SYNC_TARGET: &str = "argo.sync.target";
    /// "Last compared with": the commit Argo CD saw last.
    pub const SYNC_COMPARED: &str = "argo.sync.compared";
    /// "{count} resources are no longer in the source and stay on the cluster: {names}"
    /// (counted): the prune is off.
    pub const SYNC_KEPT: &str = "argo.sync.kept";
    /// "{count} resources will be deleted from the cluster: {names}" (counted): the prune
    /// is on.
    pub const SYNC_PRUNED: &str = "argo.sync.pruned";
    /// "Argo CD found nothing to delete when it last compared. …": the prune is on.
    pub const SYNC_PRUNED_UNKNOWN: &str = "argo.sync.pruned_unknown";
    /// "It has no periodic refresh …": the note of a resync.
    pub const RESYNC_NO_PERIODIC: &str = "eso.resync.no_periodic";

    /// "Sending the request for {name}…": the popup while the request is in flight.
    pub const WAITING: &str = "operator.waiting";

    /// "Refresh requested: {kind} {name}": the toast after the API server accepted.
    pub const REFRESH_APPLIED: &str = "argo.refresh.applied";
    /// "Sync requested: {kind} {name}".
    pub const SYNC_APPLIED: &str = "argo.sync.applied";
    /// "Resync requested: {kind} {name}".
    pub const RESYNC_APPLIED: &str = "eso.resync.applied";
    /// "Renewal requested: {kind} {name}".
    pub const RENEW_APPLIED: &str = "cert.renew.applied";
}

/// Every key of these texts (the counted ones without `.one` and `.other`).
pub const ALL_KEYS: &[&str] = &[
    keys::REFRESH_ACTION,
    keys::SYNC_ACTION,
    keys::RESYNC_ACTION,
    keys::RENEW_ACTION,
    keys::REFRESH_TITLE,
    keys::SYNC_TITLE,
    keys::RESYNC_TITLE,
    keys::RENEW_TITLE,
    keys::REFRESH_SUBMIT,
    keys::SYNC_SUBMIT,
    keys::SYNC_SUBMIT_PRUNE,
    keys::RESYNC_SUBMIT,
    keys::RENEW_SUBMIT,
    keys::REFRESH_EFFECT,
    keys::SYNC_EFFECT,
    keys::RESYNC_EFFECT,
    keys::RENEW_EFFECT,
    keys::REFRESH_HARD,
    keys::SYNC_PRUNE,
    keys::SYNC_READING,
    keys::SYNC_SOURCE,
    keys::SYNC_TARGET,
    keys::SYNC_COMPARED,
    keys::SYNC_KEPT,
    keys::SYNC_PRUNED,
    keys::SYNC_PRUNED_UNKNOWN,
    keys::RESYNC_NO_PERIODIC,
    keys::WAITING,
    keys::REFRESH_APPLIED,
    keys::SYNC_APPLIED,
    keys::RESYNC_APPLIED,
    keys::RENEW_APPLIED,
];

/// The texts of one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Texts {
    /// The title of its popup (`{kind}`, `{name}`).
    pub title: &'static str,
    /// Its action button.
    pub submit: &'static str,
    /// What it does.
    pub effect: &'static str,
    /// The box to tick, when it has an option.
    pub option: Option<&'static str>,
    /// Its toast (`{kind}`, `{name}`).
    pub applied: &'static str,
}

/// The texts of `action`; `None` for an action no operator carries out.
pub fn texts(action: &ProtectedAction) -> Option<Texts> {
    Some(match action {
        ProtectedAction::Refresh { .. } => Texts {
            title: keys::REFRESH_TITLE,
            submit: keys::REFRESH_SUBMIT,
            effect: keys::REFRESH_EFFECT,
            option: Some(keys::REFRESH_HARD),
            applied: keys::REFRESH_APPLIED,
        },
        ProtectedAction::Sync { prune, .. } => Texts {
            title: keys::SYNC_TITLE,
            submit: if *prune {
                keys::SYNC_SUBMIT_PRUNE
            } else {
                keys::SYNC_SUBMIT
            },
            effect: keys::SYNC_EFFECT,
            option: Some(keys::SYNC_PRUNE),
            applied: keys::SYNC_APPLIED,
        },
        ProtectedAction::Resync { .. } => Texts {
            title: keys::RESYNC_TITLE,
            submit: keys::RESYNC_SUBMIT,
            effect: keys::RESYNC_EFFECT,
            option: None,
            applied: keys::RESYNC_APPLIED,
        },
        ProtectedAction::Renew { .. } => Texts {
            title: keys::RENEW_TITLE,
            submit: keys::RENEW_SUBMIT,
            effect: keys::RENEW_EFFECT,
            option: None,
            applied: keys::RENEW_APPLIED,
        },
        ProtectedAction::Rollback { .. } => Texts {
            title: rollout::keys::TITLE,
            submit: rollout::keys::SUBMIT,
            effect: rollout::keys::EFFECT,
            option: None,
            applied: rollout::keys::APPLIED,
        },
        ProtectedAction::RollBackApplication { prune, .. } => Texts {
            title: rollout::keys::TITLE,
            submit: if *prune {
                application::keys::SUBMIT_PRUNE
            } else {
                rollout::keys::SUBMIT
            },
            effect: application::keys::EFFECT,
            option: Some(application::keys::PRUNE),
            applied: rollout::keys::APPLIED,
        },
        // What a new mode refuses depends on the rule: the popup says it once it is read.
        ProtectedAction::OrderPolicy { order, .. } => {
            let own = compliance::order(order);
            Texts {
                title: own.title,
                submit: own.submit,
                effect: compliance::keys::POPUP_READING,
                option: None,
                applied: own.applied,
            }
        }
        // What happens to the traffic depends on the Rollout: the popup says it once it is read.
        ProtectedAction::OrderRollout { order, .. } => {
            let own = argo_rollout::order(*order);
            Texts {
                title: own.title,
                submit: own.submit,
                effect: argo_rollout::keys::READING,
                option: None,
                applied: own.applied,
            }
        }
        // What stays behind depends on the finalizer: the popup adds it.
        ProtectedAction::RemoveFinalizer { .. } => Texts {
            title: deletion::keys::REMOVE_TITLE,
            submit: deletion::keys::REMOVE_SUBMIT,
            effect: deletion::keys::REMOVE_FINAL,
            option: None,
            applied: deletion::keys::REMOVE_APPLIED,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};
    use kd_api::{Kind, ObjectKey};

    #[test]
    fn every_key_has_a_text_in_every_locale() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            for key in ALL_KEYS {
                let text = if crate::strings::is_counted(key) {
                    catalog.text_count(key, 2, &[])
                } else {
                    catalog.text(key)
                };
                assert!(!text.is_empty() && text != *key, "{locale} {key}");
            }
        }
    }

    #[test]
    fn a_text_says_the_option_of_its_action_and_a_prune() {
        let object = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db");
        let actions = [
            ProtectedAction::Refresh {
                object: object.clone(),
                hard: false,
            },
            ProtectedAction::Sync {
                object: object.clone(),
                prune: false,
            },
            ProtectedAction::Resync {
                object: object.clone(),
            },
            ProtectedAction::Renew {
                object: object.clone(),
            },
            ProtectedAction::RollBackApplication {
                object: object.clone(),
                version: 12,
                prune: false,
            },
        ];
        for action in &actions {
            let said = texts(action).expect("its texts");
            assert_eq!(said.option.is_some(), action.option().is_some());
        }
        for kept in [&actions[1], &actions[4]] {
            let pruned = kept.clone().with_option(true);
            assert_ne!(
                texts(&pruned).map(|said| said.submit),
                texts(kept).map(|said| said.submit)
            );
        }
        assert_eq!(texts(&ProtectedAction::Delete { object }), None);
    }
}
