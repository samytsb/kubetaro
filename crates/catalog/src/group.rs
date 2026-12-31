//! The strings of the checked rows of a list, of their bar and of the popup of a group
//! action (V10, L8).
//!
//! `{kind}` follows the count: the singular name when the plural form is `one`, else the
//! plural one. The words the single actions already have (`confirm.*`, `delete.action`,
//! `delete.consequence.final`) are used again and are not here.

use kd_api::codes::param;
use kd_api::group::{GroupAction, GroupEnd};
use kd_api::{Code, Params};

/// Keys of the group actions, so that the UI never spells a key by hand.
pub mod keys {
    /// "Selection actions": the accessible name of the bar.
    pub const BAR_NAME: &str = "group.bar.name";
    /// "{count} {kind} selected" (counted): the bar, and the first line of the menu.
    pub const BAR_COUNT: &str = "group.bar.count";
    /// "{count} hidden by the filter" (counted), after the count.
    pub const BAR_HIDDEN: &str = "group.bar.hidden";
    /// "{count} hidden" (counted): the same in a narrow list.
    pub const BAR_HIDDEN_SHORT: &str = "group.bar.hidden_short";
    /// "Clear selection": the cross of the bar.
    pub const BAR_CLEAR: &str = "group.bar.clear";
    /// "Copy names".
    pub const BAR_COPY_NAMES: &str = "group.bar.copy_names";
    /// "{count} names copied" (counted): the toast.
    pub const NAMES_COPIED: &str = "group.names_copied";
    /// "Select {name}": the box of a row.
    pub const CHECK_ROW: &str = "group.check.row";
    /// "Select every row shown": the box of the header.
    pub const CHECK_ALL: &str = "group.check.all";

    /// "Delete {count} {kind}": the title of a popup.
    pub const TITLE_DELETE: &str = "group.title.delete";
    /// "Restart {count} {kind}".
    pub const TITLE_RESTART: &str = "group.title.restart";
    /// "Scale {count} {kind}".
    pub const TITLE_SCALE: &str = "group.title.scale";
    /// "Cordon {count} {kind}".
    pub const TITLE_CORDON: &str = "group.title.cordon";
    /// "Uncordon {count} {kind}".
    pub const TITLE_UNCORDON: &str = "group.title.uncordon";
    /// "Suspend {count} {kind}".
    pub const TITLE_SUSPEND: &str = "group.title.suspend";
    /// "Resume {count} {kind}".
    pub const TITLE_RESUME: &str = "group.title.resume";
    /// "Trigger {count} {kind}".
    pub const TITLE_TRIGGER: &str = "group.title.trigger";
    /// "Create {count} Jobs" (counted): the button of a trigger.
    pub const SUBMIT_TRIGGER: &str = "group.submit.trigger";
    /// "Refresh {count} {kind}".
    pub const TITLE_REFRESH: &str = "group.title.refresh";
    /// "Sync {count} {kind}".
    pub const TITLE_SYNC: &str = "group.title.sync";
    /// "Resync {count} {kind}".
    pub const TITLE_RESYNC: &str = "group.title.resync";

    /// "Objects": the head of the box of names.
    pub const OBJECTS: &str = "group.objects";
    /// "Namespaces": the line of the recap.
    pub const NAMESPACES: &str = "group.namespaces";
    /// "{name} ({count})": one namespace, or one controller, with its objects.
    pub const NAMESPACE_COUNT: &str = "group.namespace_count";
    /// "and {count} more": the end of a list of names.
    pub const MORE: &str = "group.more";
    /// "{count} objects skipped: {reason}" (counted).
    pub const SKIPPED: &str = "group.skipped";
    /// The content of the Namespaces goes with them (counted, `{names}`).
    pub const NOTE_NAMESPACES: &str = "group.note.namespaces";
    /// The objects of the definitions go with them (`{names}`).
    pub const NOTE_DEFINITIONS: &str = "group.note.definitions";
    /// Managed objects will probably be created again (counted, `{owners}`).
    pub const NOTE_RECREATED: &str = "group.note.recreated";
    /// The dependents go too, in the background.
    pub const NOTE_DEPENDENTS: &str = "group.note.dependents";
    /// The same with how many the app knows (counted).
    pub const NOTE_DEPENDENTS_KNOWN: &str = "group.note.dependents_known";
    /// A HorizontalPodAutoscaler may change the number (counted, `{names}`).
    pub const NOTE_AUTOSCALER: &str = "group.note.autoscaler";
    /// Argo CD may undo the action (counted, `{names}`).
    pub const NOTE_ARGO: &str = "group.note.argo";

    /// "The Pods are replaced as the update strategy of each object says."
    pub const EFFECT_RESTART: &str = "group.effect.restart";
    /// "No new Pod is placed on these Nodes. Their Pods keep running."
    pub const EFFECT_CORDON: &str = "group.effect.cordon";
    /// "New Pods can be placed on these Nodes again."
    pub const EFFECT_UNCORDON: &str = "group.effect.uncordon";
    /// "Scheduled runs start again at the next time of each schedule."
    pub const EFFECT_RESUME: &str = "group.effect.resume";
    /// "The Jobs start now, outside the schedules."
    pub const EFFECT_TRIGGER: &str = "group.effect.trigger";
    /// "Argo CD compares them with their source again. …"
    pub const EFFECT_REFRESH: &str = "group.effect.refresh";
    /// "Argo CD deploys each one at the target revision of its own spec."
    pub const EFFECT_SYNC: &str = "group.effect.sync";
    /// "Argo CD deletes from the cluster what is no longer in the source of each one."
    pub const EFFECT_SYNC_PRUNE: &str = "group.effect.sync_prune";
    /// "External Secrets reads the provider of each one again now …"
    pub const EFFECT_RESYNC: &str = "group.effect.resync";
    /// "{count} objects have no periodic refresh: …" (counted).
    pub const NOTE_NO_PERIODIC: &str = "group.note.no_periodic";

    /// "{done} of {total}": the answers received.
    pub const PROGRESS: &str = "group.progress";
    /// "{count} not accepted" (counted), while it runs: refused or without an answer,
    /// which the numbers of a running group do not tell apart.
    pub const NOT_ACCEPTED: &str = "group.not_accepted";
    /// "Stop".
    pub const STOP: &str = "group.stop";
    /// "What is already sent cannot be cancelled".
    pub const STOP_NOTE: &str = "group.stop_note";
    /// "Stopping… {count} answers awaited" (counted).
    pub const STOPPING: &str = "group.stopping";

    /// "{count} accepted of {total}" (counted): the title of the result.
    pub const RESULT_ACCEPTED: &str = "group.result.accepted";
    /// "{count} refused: {reason}" (counted).
    pub const RESULT_REFUSED: &str = "group.result.refused";
    /// "{count} failed: {reason}" (counted).
    pub const RESULT_FAILED: &str = "group.result.failed";
    /// "{count} without an answer from the cluster: these objects may have been deleted"
    /// (counted). Never said "refused": the cluster may have done it. The same for the four
    /// below.
    pub const RESULT_UNANSWERED_DELETE: &str = "group.result.unanswered_delete";
    /// "{count} without an answer from the cluster: the restarts may have started" (counted).
    pub const RESULT_UNANSWERED_RESTART: &str = "group.result.unanswered_restart";
    /// "{count} without an answer from the cluster: the scale may have been applied"
    /// (counted).
    pub const RESULT_UNANSWERED_SCALE: &str = "group.result.unanswered_scale";
    /// "{count} without an answer from the cluster: the changes may have been applied"
    /// (counted): a cordon, a suspend and their opposites, and the requests of an operator.
    pub const RESULT_UNANSWERED_CHANGE: &str = "group.result.unanswered_change";
    /// "{count} without an answer from the cluster: the Jobs may have been created"
    /// (counted).
    pub const RESULT_UNANSWERED_TRIGGER: &str = "group.result.unanswered_trigger";
    /// "{count} not sent: {reason}" (counted).
    pub const RESULT_NOT_SENT: &str = "group.result.not_sent";
    /// "What was not accepted stays selected".
    pub const RESULT_STILL_CHECKED: &str = "group.result.still_checked";
    /// "stopped at your request".
    pub const END_STOPPED: &str = "group.end.stopped";
    /// "connection lost".
    pub const END_DISCONNECTED: &str = "group.end.disconnected";
    /// "the identity changed".
    pub const END_IDENTITY_CHANGED: &str = "group.end.identity_changed";
    /// "the cluster no longer answers".
    pub const END_NO_ANSWER: &str = "group.end.no_answer";

    /// "Delete requested: {count} {kind}": the toast when everything was accepted.
    pub const TOAST_DELETE: &str = "group.toast.delete";
    /// "Restart requested: {count} {kind}".
    pub const TOAST_RESTART: &str = "group.toast.restart";
    /// "Scale requested: {count} {kind} to {replicas}".
    pub const TOAST_SCALE: &str = "group.toast.scale";
    /// "Cordon accepted: {count} {kind}".
    pub const TOAST_CORDON: &str = "group.toast.cordon";
    /// "Uncordon accepted: {count} {kind}".
    pub const TOAST_UNCORDON: &str = "group.toast.uncordon";
    /// "Suspend accepted: {count} {kind}".
    pub const TOAST_SUSPEND: &str = "group.toast.suspend";
    /// "Resume accepted: {count} {kind}".
    pub const TOAST_RESUME: &str = "group.toast.resume";
    /// "Jobs created: {count}".
    pub const TOAST_TRIGGER: &str = "group.toast.trigger";
    /// "Refresh requested: {count} {kind}".
    pub const TOAST_REFRESH: &str = "group.toast.refresh";
    /// "Sync requested: {count} {kind}".
    pub const TOAST_SYNC: &str = "group.toast.sync";
    /// "Resync requested: {count} {kind}".
    pub const TOAST_RESYNC: &str = "group.toast.resync";
    /// The line of the confirmation of a context switch while a group runs.
    pub const SWITCH_NOTE: &str = "group.switch_note";

    /// "Check the row" (`x`), in the shortcuts sheet.
    pub const SHORTCUTS_CHECK: &str = "shortcuts.check";
    /// "Extend the selection" (⇧↑ ⇧↓).
    pub const SHORTCUTS_CHECK_EXTEND: &str = "shortcuts.check_extend";
    /// "Check every row shown" (⌘A).
    pub const SHORTCUTS_CHECK_ALL: &str = "shortcuts.check_all";
    /// "Clear selection" (Escape).
    pub const SHORTCUTS_CHECK_CLEAR: &str = "shortcuts.check_clear";
}

/// Every key of the group actions (the counted ones without `.one` and `.other`).
pub const ALL_KEYS: &[&str] = &[
    keys::BAR_NAME,
    keys::BAR_COUNT,
    keys::BAR_HIDDEN,
    keys::BAR_HIDDEN_SHORT,
    keys::BAR_CLEAR,
    keys::BAR_COPY_NAMES,
    keys::NAMES_COPIED,
    keys::CHECK_ROW,
    keys::CHECK_ALL,
    keys::TITLE_DELETE,
    keys::TITLE_RESTART,
    keys::TITLE_SCALE,
    keys::TITLE_CORDON,
    keys::TITLE_UNCORDON,
    keys::TITLE_SUSPEND,
    keys::TITLE_RESUME,
    keys::TITLE_TRIGGER,
    keys::SUBMIT_TRIGGER,
    keys::TITLE_REFRESH,
    keys::TITLE_SYNC,
    keys::TITLE_RESYNC,
    keys::OBJECTS,
    keys::NAMESPACES,
    keys::NAMESPACE_COUNT,
    keys::MORE,
    keys::SKIPPED,
    keys::NOTE_NAMESPACES,
    keys::NOTE_DEFINITIONS,
    keys::NOTE_RECREATED,
    keys::NOTE_DEPENDENTS,
    keys::NOTE_DEPENDENTS_KNOWN,
    keys::NOTE_AUTOSCALER,
    keys::NOTE_ARGO,
    keys::EFFECT_RESTART,
    keys::EFFECT_CORDON,
    keys::EFFECT_UNCORDON,
    keys::EFFECT_RESUME,
    keys::EFFECT_TRIGGER,
    keys::EFFECT_REFRESH,
    keys::EFFECT_SYNC,
    keys::EFFECT_SYNC_PRUNE,
    keys::EFFECT_RESYNC,
    keys::NOTE_NO_PERIODIC,
    keys::PROGRESS,
    keys::NOT_ACCEPTED,
    keys::STOP,
    keys::STOP_NOTE,
    keys::STOPPING,
    keys::RESULT_ACCEPTED,
    keys::RESULT_REFUSED,
    keys::RESULT_FAILED,
    keys::RESULT_UNANSWERED_DELETE,
    keys::RESULT_UNANSWERED_RESTART,
    keys::RESULT_UNANSWERED_SCALE,
    keys::RESULT_UNANSWERED_CHANGE,
    keys::RESULT_UNANSWERED_TRIGGER,
    keys::RESULT_NOT_SENT,
    keys::RESULT_STILL_CHECKED,
    keys::END_STOPPED,
    keys::END_DISCONNECTED,
    keys::END_IDENTITY_CHANGED,
    keys::END_NO_ANSWER,
    keys::TOAST_DELETE,
    keys::TOAST_RESTART,
    keys::TOAST_SCALE,
    keys::TOAST_CORDON,
    keys::TOAST_UNCORDON,
    keys::TOAST_SUSPEND,
    keys::TOAST_RESUME,
    keys::TOAST_TRIGGER,
    keys::TOAST_REFRESH,
    keys::TOAST_SYNC,
    keys::TOAST_RESYNC,
    keys::SWITCH_NOTE,
    keys::SHORTCUTS_CHECK,
    keys::SHORTCUTS_CHECK_EXTEND,
    keys::SHORTCUTS_CHECK_ALL,
    keys::SHORTCUTS_CHECK_CLEAR,
];

/// The title of the popup of an action: what it does to how many objects.
pub fn title_key(action: GroupAction) -> &'static str {
    match action {
        GroupAction::Delete => keys::TITLE_DELETE,
        GroupAction::Restart => keys::TITLE_RESTART,
        GroupAction::Scale { .. } => keys::TITLE_SCALE,
        GroupAction::Cordon {
            unschedulable: true,
        } => keys::TITLE_CORDON,
        GroupAction::Cordon {
            unschedulable: false,
        } => keys::TITLE_UNCORDON,
        GroupAction::Suspend { suspend: true } => keys::TITLE_SUSPEND,
        GroupAction::Suspend { suspend: false } => keys::TITLE_RESUME,
        GroupAction::Trigger => keys::TITLE_TRIGGER,
        GroupAction::Refresh { .. } => keys::TITLE_REFRESH,
        GroupAction::Sync { .. } => keys::TITLE_SYNC,
        GroupAction::Resync => keys::TITLE_RESYNC,
    }
}

/// What an action does to the objects, in a plain line of its popup. A suspend uses the
/// line of one object: it names none. A scale says its count in the recap, a delete its
/// consequences.
pub fn effect_key(action: GroupAction) -> Option<&'static str> {
    match action {
        GroupAction::Restart => Some(keys::EFFECT_RESTART),
        GroupAction::Cordon {
            unschedulable: true,
        } => Some(keys::EFFECT_CORDON),
        GroupAction::Cordon {
            unschedulable: false,
        } => Some(keys::EFFECT_UNCORDON),
        GroupAction::Suspend { suspend: true } => Some(crate::keys::SUSPEND_EFFECT),
        GroupAction::Suspend { suspend: false } => Some(keys::EFFECT_RESUME),
        GroupAction::Trigger => Some(keys::EFFECT_TRIGGER),
        GroupAction::Refresh { .. } => Some(keys::EFFECT_REFRESH),
        GroupAction::Sync { .. } => Some(keys::EFFECT_SYNC),
        GroupAction::Resync => Some(keys::EFFECT_RESYNC),
        GroupAction::Delete | GroupAction::Scale { .. } => None,
    }
}

/// The toast of an action every object accepted.
pub fn toast_key(action: GroupAction) -> &'static str {
    match action {
        GroupAction::Delete => keys::TOAST_DELETE,
        GroupAction::Restart => keys::TOAST_RESTART,
        GroupAction::Scale { .. } => keys::TOAST_SCALE,
        GroupAction::Cordon {
            unschedulable: true,
        } => keys::TOAST_CORDON,
        GroupAction::Cordon {
            unschedulable: false,
        } => keys::TOAST_UNCORDON,
        GroupAction::Suspend { suspend: true } => keys::TOAST_SUSPEND,
        GroupAction::Suspend { suspend: false } => keys::TOAST_RESUME,
        GroupAction::Trigger => keys::TOAST_TRIGGER,
        GroupAction::Refresh { .. } => keys::TOAST_REFRESH,
        GroupAction::Sync { .. } => keys::TOAST_SYNC,
        GroupAction::Resync => keys::TOAST_RESYNC,
    }
}

/// The whole sentence of the objects whose request got no answer, by the code they have: it
/// says that nobody answered and what the cluster may have done, so the message of the code
/// is not written after it. `None`: the code is an answer ([`is_refusal`]).
pub fn unanswered_key(code: Code) -> Option<&'static str> {
    match code {
        Code::DeleteNoAnswer => Some(keys::RESULT_UNANSWERED_DELETE),
        Code::RestartNoAnswer => Some(keys::RESULT_UNANSWERED_RESTART),
        Code::ScaleNoAnswer => Some(keys::RESULT_UNANSWERED_SCALE),
        Code::CordonNoAnswer | Code::SuspendNoAnswer | Code::WriteNoAnswer => {
            Some(keys::RESULT_UNANSWERED_CHANGE)
        }
        Code::TriggerNoAnswer => Some(keys::RESULT_UNANSWERED_TRIGGER),
        _ => None,
    }
}

/// Whether the cluster refused the request that has this code and these `params`: the identity
/// (401), a missing right (403), or the change itself, as its rules or what it asks of an object
/// say. Any other code is a failure. A delete that its rules refuse has no code of its own: its
/// status says it.
pub fn is_refusal(code: Code, params: &Params) -> bool {
    if code == Code::DeleteFailed {
        let status = params.get(param::STATUS).map(String::as_str);
        return matches!(status, Some("400" | "422"));
    }
    let code = code.as_str();
    code == Code::AuthUnauthorized.as_str()
        || code.ends_with(".forbidden")
        || code.ends_with(".invalid")
}

/// Why the rest of a group was not sent. A group that sent everything has no such line.
pub fn end_key(end: GroupEnd) -> Option<&'static str> {
    match end {
        GroupEnd::Done => None,
        GroupEnd::Stopped => Some(keys::END_STOPPED),
        GroupEnd::Disconnected => Some(keys::END_DISCONNECTED),
        GroupEnd::IdentityChanged => Some(keys::END_IDENTITY_CHANGED),
        GroupEnd::NoAnswer => Some(keys::END_NO_ANSWER),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    #[test]
    fn every_group_key_has_a_text_in_every_locale() {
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

    /// The cluster refuses a change it understood; an error of its own is not a refusal.
    #[test]
    fn only_an_answer_that_says_no_is_a_refusal() {
        let answered =
            |status: &str| Params::from([(param::STATUS.to_string(), status.to_string())]);
        let none = Params::new();
        for (code, params) in [
            (Code::AuthUnauthorized, &none),
            (Code::DeleteForbidden, &none),
            (Code::RestartForbidden, &none),
            (Code::WriteInvalid, &none),
            (Code::DeleteFailed, &answered("422")),
        ] {
            assert!(is_refusal(code, params), "{code:?}");
        }
        for (code, params) in [
            (Code::DeleteFailed, &none),
            (Code::DeleteFailed, &answered("500")),
            (Code::ScaleFailed, &none),
            (Code::WriteNotFound, &none),
            (Code::RestartConflict, &none),
            (Code::WatchUnreachable, &none),
        ] {
            assert!(!is_refusal(code, params), "{code:?}");
        }
    }

    /// An unanswered request may have been applied: no language says it was refused.
    #[test]
    fn an_unanswered_request_is_never_said_refused() {
        // A group never edits, nor creates from a text: every other action has its sentence.
        let others = [Code::EditNoAnswer, Code::CreateNoAnswer];
        let unanswered: Vec<&str> = Code::ALL
            .iter()
            .filter(|code| code.as_str().ends_with(".no_answer") && !others.contains(code))
            .map(|code| unanswered_key(*code).expect("a sentence for no answer"))
            .collect();
        assert_eq!(unanswered.len(), 7);
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            let refused = catalog.text_count(keys::RESULT_REFUSED, 2, &[("reason", "")]);
            let word = |text: &str| text.trim_matches(|c: char| !c.is_alphabetic()).to_string();
            for key in &unanswered {
                let said = catalog.text_count(key, 2, &[]);
                assert!(!said.contains(&word(&refused)), "{locale}: {said}");
            }
            // While it runs the numbers do not tell them apart, and the word fits both.
            let running = catalog.text_count(keys::NOT_ACCEPTED, 2, &[]);
            assert!(!running.contains(&word(&refused)), "{locale}: {running}");
        }
    }
}
