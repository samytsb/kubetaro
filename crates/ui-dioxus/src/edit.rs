//! The editor of the YAML tab ("Éditer", ⌘E), as plain data. Drawn by
//! [`crate::ui::edit`].
//!
//! # Flow
//!
//! - "Éditer" (the action bar, the menu of a row, the palette, ⌘E, the button of the
//!   YAML tab) shows the detail on its YAML tab in edit mode ([`start`]). The editor
//!   starts from the YAML the tab read ([`reconcile`]): a mono text field with line
//!   numbers. Nothing is sent while the user types.
//! - "Vérifier…" ([`check`]) sends the draft to the host ([`Command::ReviewEdit`]). A
//!   draft equal to the YAML read says so (`edit.no_change`) and sends nothing. The host
//!   checks the draft with one dry run, then opens its confirmation popup with the
//!   changed paths ([`crate::ui::protected`]); a refusal comes back to the editor
//!   ([`EditProblem`]), the draft kept. "Appliquer" of the popup sends the one `PATCH`.
//!   Applied, the editor closes and the YAML is read again; refused (a conflict, a 403…),
//!   the editor shows why and keeps the draft, with "Recharger" where a new read helps
//!   ([`reload`]: the draft is replaced by the object as it is now).
//! - "Annuler" ([`cancel`]) leaves edit mode and drops the draft (a check under way is
//!   cancelled with it).
//!
//! # Leaving a changed draft
//!
//! A change that would leave the object, the YAML tab or the context while the draft
//! differs from the YAML read asks first ([`hold_leave`]): the change waits, and the
//! dialog "Abandonner les modifications ?" opens with "Continuer l'édition" focused.
//! "Abandonner" drops the draft and runs the change; Escape or "Continuer l'édition"
//! keeps the draft and the editor. A context switch asks in its own confirmation
//! ([`crate::live::choose_context`]). The draft is never kept once its object, its tab or
//! its context is left: it may hold the values of a Secret. It goes without a question
//! only when the app must drop it: the object was deleted, the YAML read failed or holds
//! the metadata only, the context changed. When the YAML read goes (the full YAML of a
//! Secret that changed while its values were shown, the end of the connection), a
//! changed draft stays, with why and "Recharger" ([`reconcile`]). An answer of the host
//! that no editor takes shows as the banner of the protected actions: a failed edit is
//! never silent.
//!
//! # Keys
//!
//! While the text field has the focus its keys type: the single-letter shortcuts, ⌘E,
//! ⌘⌫ and ⇧F are off ([`crate::keys::in_text_field`]); Escape gives the focus back to the
//! drawer; Tab goes to the next region (no indent: the field never keeps the focus). The
//! chords (⌘K, ⌘[, ⌘J…) still work. The field is read only while a check is under way.
//!
//! # Secrets
//!
//! The draft is an [`EditDraft`] and the text read a [`YamlText`]: their `Debug` form
//! shows their length only, so the UI state never prints them. Neither is sent anywhere
//! but to the host, in [`Command::ReviewEdit`].

use std::sync::Arc;

use kd_api::detail::DetailTab;
use kd_api::edit::{EditCause, EditDraft};
use kd_api::view::TableId;
use kd_api::{Code, Command, ObjectKey, Params, YamlText};

use crate::keys::{Effect, FocusTarget, open_detail};
use crate::protected::{EditAnswer, ProtectedData};
use crate::secret_values::{SecretValuesData, ValuesState};
use crate::source::YamlAnswer;
use crate::state::{Region, UiState};

/// What the UI owns about the editor of the YAML tab.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditUi {
    /// The YAML the editor started from (the last read of the tab); `None` until it
    /// arrives.
    pub base: Option<Arc<YamlText>>,
    /// The text of the editor.
    pub draft: Arc<EditDraft>,
    /// The text field has the focus: its keys type.
    pub focused: bool,
    /// "Vérifier…" was sent: the count of answers of the host then
    /// ([`ProtectedData::answers`]). The check ends at the next answer (the popup, a
    /// refusal, the action unavailable).
    pub checking: Option<u64>,
    /// Why the last check or the `PATCH` failed, shown over the text field.
    pub problem: Option<EditProblem>,
    /// A change that would drop this changed draft, waiting for the answer of the
    /// dialog "Abandonner les modifications ?".
    pub leaving: Option<Box<Leave>>,
    /// The text read went while the draft was changed (a Secret that changed while its
    /// values were shown, the end of the connection): the draft stays, and
    /// [`EditUi::problem`] said why once ([`reconcile`]).
    pub stale: bool,
    /// The values the page "Right-sizing" proposes: the draft starts with them, once the
    /// YAML is there ([`start_with`]).
    pub proposal: Option<crate::sizing::Proposal>,
}

impl EditUi {
    /// Whether the draft differs from the YAML read.
    pub fn changed(&self) -> bool {
        self.base
            .as_ref()
            .is_some_and(|base| base.as_str() != self.draft.as_str())
    }
}

/// Why a check or an edit failed: a code of the `edit.*` family (or
/// `detail.too_large`) and the causes the server gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditProblem {
    /// Why.
    pub code: Code,
    /// Its parameters.
    pub params: Params,
    /// The causes of the server (field and reason; no message for a Secret).
    pub causes: Vec<EditCause>,
}

/// A change of the UI state held while the dialog "Abandonner les modifications ?" is
/// open: the state it led to, without the editor, and its effects.
#[derive(Debug, Clone, PartialEq)]
pub struct Leave {
    /// The state after the change.
    pub next: UiState,
    /// What the change does once it runs.
    pub effects: Vec<Effect>,
}

/// The editor of the open detail, when its YAML tab edits.
pub fn editor(ui: &UiState) -> Option<&EditUi> {
    ui.detail
        .as_ref()
        .filter(|detail| detail.tab == DetailTab::Yaml)
        .and_then(|detail| detail.edit.as_ref())
}

fn editor_mut(ui: &mut UiState) -> Option<&mut EditUi> {
    ui.detail
        .as_mut()
        .filter(|detail| detail.tab == DetailTab::Yaml)
        .and_then(|detail| detail.edit.as_mut())
}

/// Whether the open detail edits a draft that differs from the YAML read, or the upgrade of a
/// Helm release ([`crate::release_changes`]).
pub fn changed(ui: &UiState) -> bool {
    editor(ui).is_some_and(EditUi::changed) || crate::release_changes::changed(ui)
}

/// "Éditer" of `key` (the action bar, the menu of a row, the palette, ⌘E, the button of
/// the YAML tab): its detail opens, or shows, on the YAML tab in edit mode, the focus
/// in the drawer. The text field takes the focus when it shows (once the YAML is there,
/// [`crate::ui::edit`]); an editor already open gets it back. Nothing is sent to the
/// cluster but the YAML read of the tab.
pub fn start(ui: &mut UiState, table: TableId, key: ObjectKey) -> Vec<Effect> {
    let mut effects = open_detail(ui, table, key, DetailTab::Yaml);
    let Some(detail) = ui
        .detail
        .as_mut()
        .filter(|detail| detail.tab == DetailTab::Yaml)
    else {
        return effects;
    };
    match &detail.edit {
        Some(edit) if edit.base.is_some() => effects.push(Effect::Focus(FocusTarget::Editor)),
        Some(_) => {}
        None => detail.edit = Some(EditUi::default()),
    }
    effects
}

/// "Éditer…" of the page "Right-sizing": [`start`], with the values proposed written into the
/// draft of an editor that just opened. The user reads them before "Vérifier…".
pub fn start_with(
    ui: &mut UiState,
    table: TableId,
    key: ObjectKey,
    proposal: crate::sizing::Proposal,
) -> Vec<Effect> {
    let effects = start(ui, table, key);
    if let Some(edit) = editor_mut(ui).filter(|edit| edit.base.is_none()) {
        edit.proposal = Some(proposal);
    }
    effects
}

/// The text field changed: the draft follows (nothing is sent).
pub fn input(ui: &mut UiState, text: String) {
    if let Some(edit) = editor_mut(ui).filter(|edit| edit.checking.is_none()) {
        edit.draft = Arc::new(EditDraft::new(text));
    }
}

/// The text field took (`true`) or lost the focus.
pub fn focused(ui: &mut UiState, focused: bool) {
    if let Some(edit) = editor_mut(ui) {
        edit.focused = focused;
    }
}

/// "Vérifier…": the draft goes to the host ([`Command::ReviewEdit`]), which checks it
/// with one dry run and opens its popup, or says why it cannot. A draft equal to the
/// YAML read says `edit.no_change` and sends nothing; nothing is sent while a check is
/// under way or before the YAML is there. `answers`: [`ProtectedData::answers`] now.
pub fn check(ui: &mut UiState, answers: u64) -> Vec<Effect> {
    let table = ui.active_table();
    let Some(detail) = ui
        .detail
        .as_mut()
        .filter(|detail| detail.tab == DetailTab::Yaml)
    else {
        return Vec::new();
    };
    let object = detail.key.clone();
    let Some(edit) = detail.edit.as_mut() else {
        return Vec::new();
    };
    if edit.checking.is_some() || edit.base.is_none() {
        return Vec::new();
    }
    if !edit.changed() {
        edit.problem = Some(EditProblem {
            code: Code::EditNoChange,
            params: Params::new(),
            causes: Vec::new(),
        });
        return Vec::new();
    }
    edit.problem = None;
    edit.checking = Some(answers);
    vec![Effect::Send {
        table,
        command: Command::ReviewEdit {
            object,
            draft: (*edit.draft).clone(),
        },
    }]
}

/// "Annuler" of the editor: edit mode ends and the draft goes, with no question (a check
/// under way is cancelled: its popup never opens). The focus goes back to the drawer.
pub fn cancel(ui: &mut UiState) -> Vec<Effect> {
    let table = ui.active_table();
    let Some(edit) = ui.detail.as_mut().and_then(|detail| detail.edit.take()) else {
        return Vec::new();
    };
    let mut effects = Vec::new();
    if edit.checking.is_some() {
        effects.push(Effect::Send {
            table,
            command: Command::CancelProtectedAction,
        });
    }
    ui.focus = Region::Detail;
    effects.push(Effect::Focus(FocusTarget::Detail));
    effects
}

/// "Recharger" (after a conflict, a read the host no longer holds, a changed identity,
/// no answer): the YAML is read again and the editor starts again from it, the draft
/// replaced (the button says what it does). Nothing while a check is under way.
pub fn reload(ui: &mut UiState) -> Vec<Effect> {
    let Some(detail) = ui
        .detail
        .as_mut()
        .filter(|detail| detail.tab == DetailTab::Yaml)
    else {
        return Vec::new();
    };
    let key = detail.key.clone();
    match detail.edit.as_mut() {
        Some(edit) if edit.checking.is_none() => *edit = EditUi::default(),
        _ => return Vec::new(),
    }
    detail.yaml_requested = true;
    vec![Effect::ReloadYaml(key)]
}

/// The codes whose fix starts with a new read of the object: "Recharger" is offered.
pub fn offers_reload(code: Code) -> bool {
    matches!(
        code,
        Code::EditConflict | Code::EditNotRead | Code::EditIdentityChanged | Code::EditNoAnswer
    )
}

/// What [`reconcile`] leaves to its caller.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reconciled {
    /// The object whose edit was applied: its YAML is read again (the caller drops the
    /// text shown and asks).
    pub applied: Option<ObjectKey>,
    /// The editor went while its check was under way: the caller tells the host
    /// ([`Command::CancelProtectedAction`]), so no popup opens with no editor behind it.
    pub cancel: bool,
    /// The text field had the focus and went: the caller gives the focus back to the
    /// drawer (it would otherwise fall on the page, and the keys would do nothing).
    pub refocus: bool,
}

/// After any change of the UI state or of the host data: the editor of the open detail
/// starts from the YAML read once it is there, takes the answer of the host about its
/// object (a refusal shows over the text field, the draft kept), and ends its check at
/// the next answer of the host.
///
/// - **The text read went** (the full YAML of a Secret that changed while its values
///   were shown, or the end of the connection): a changed draft stays, with why over
///   the text field and "Recharger" (`edit.conflict` when the Secret changed,
///   `edit.not_read` otherwise); the next check is planned by the host against its new
///   read, which refuses a draft of an older version. An unchanged editor goes.
/// - **Edit mode ends without a question** when the app must drop the draft: the YAML
///   tab was left (a forced move), the read failed, or holds the metadata of a Secret
///   only (nothing to edit). A check under way is then cancelled ([`Reconciled::cancel`])
///   and a focused text field gives the focus back ([`Reconciled::refocus`]).
/// - **An answer no editor takes** (its editor went, or it is about another object)
///   shows as the banner of the protected actions
///   ([`ProtectedData::edit_not_shown`]): a refused or failed edit is never silent.
///
/// `values`: the values of the Secret shown, if any (their state tells a Secret that
/// changed from a connection that ended).
pub fn reconcile(
    ui: &mut UiState,
    data: &mut ProtectedData,
    yaml: Option<&YamlAnswer>,
    values: Option<&SecretValuesData>,
) -> Reconciled {
    let answer = data.edit_answer.take();
    let mut out = Reconciled::default();
    let Some(detail) = ui.detail.as_mut() else {
        data.edit_not_shown(answer);
        return out;
    };
    let key = detail.key.clone();
    let yaml_tab = detail.tab == DetailTab::Yaml;
    let Some(edit) = detail.edit.as_mut() else {
        data.edit_not_shown(answer);
        return out;
    };
    if edit.checking.is_some_and(|sent| sent != data.answers) {
        edit.checking = None;
    }
    let read = match yaml {
        Some(YamlAnswer::Ready {
            key: shown,
            text,
            metadata_only,
        }) if *shown == key => Some(Ok((text, *metadata_only))),
        Some(YamlAnswer::Failed { key: shown, .. }) if *shown == key => Some(Err(())),
        _ => None,
    };
    let keep = match (&edit.base, read) {
        (None, Some(Ok((text, false)))) => {
            edit.base = Some(Arc::new(text.clone()));
            let proposed = edit
                .proposal
                .take()
                .and_then(|proposal| proposal.write(text.as_str()));
            edit.draft = Arc::new(EditDraft::new(
                proposed.unwrap_or_else(|| text.as_str().to_string()),
            ));
            true
        }
        // A Secret the account may not read in full: its YAML holds the metadata only.
        (_, Some(Ok((_, true)))) | (_, Some(Err(()))) => false,
        // Read again: the next time the text goes, the editor says it again.
        (Some(_), Some(Ok((_, false)))) => {
            edit.stale = false;
            true
        }
        // The text read went: a changed draft stays and says why, once.
        (Some(_), None) if edit.changed() => {
            if !edit.stale {
                edit.stale = true;
                let secret_changed = values.is_some_and(|values| {
                    values.secret == key && values.state == ValuesState::Changed
                });
                edit.problem = Some(EditProblem {
                    code: if secret_changed {
                        Code::EditConflict
                    } else {
                        Code::EditNotRead
                    },
                    params: Params::new(),
                    causes: Vec::new(),
                });
            }
            true
        }
        (Some(_), None) => false,
        (None, _) => true,
    };
    let stays = keep && yaml_tab;
    match answer {
        Some(EditAnswer::Applied { object }) if object == key => out.applied = Some(key),
        Some(EditAnswer::Refused {
            object,
            code,
            params,
            causes,
        }) if object == key && stays => {
            edit.checking = None;
            edit.problem = Some(EditProblem {
                code,
                params,
                causes,
            });
        }
        other => data.edit_not_shown(other),
    }
    if (out.applied.is_some() || !stays)
        && let Some(edit) = detail.edit.take()
    {
        out.cancel = edit.checking.is_some();
        out.refocus = edit.focused;
    }
    out
}

/// A change from `before` to `next` that would leave a changed draft (another object, the
/// drawer closed, another tab) waits for the dialog "Abandonner les modifications ?":
/// `next` becomes `before` with the change held in its editor ([`Leave`]), and
/// `effects` are held with it. Returns whether the change was held. A change that keeps
/// the YAML tab of the object (typing, "Annuler", "Recharger", an answer) never is.
///
/// The palette, the shortcuts sheet and the menus (of a row, of the drawer, of the
/// sidebar foot…) of `before` stay closed: the change that is held closed them (a jump
/// of the palette, an item of the menu of another row), and "Continuer l'édition" goes
/// back to the plain editor, never to a menu that would take its keys.
pub fn hold_leave(before: &UiState, next: &mut UiState, effects: &mut Vec<Effect>) -> bool {
    let Some(detail) = before.detail.as_ref() else {
        return false;
    };
    if !changed(before) {
        return false;
    }
    let stays = next
        .detail
        .as_ref()
        .is_some_and(|after| after.key == detail.key && after.tab == detail.tab);
    if stays {
        return false;
    }
    let mut target = std::mem::replace(next, before.clone());
    if let Some(after) = target.detail.as_mut() {
        after.edit = None;
        if after.key == detail.key {
            after.release.change = None;
        }
    }
    // Its effects are held: the palette index follows the drawer anyway.
    let _ = crate::palette::close_quietly(next);
    next.shortcuts_open = false;
    next.row_menu = None;
    crate::row_menu::close_other_menus(next);
    let leave = Leave {
        next: target,
        effects: std::mem::take(effects),
    };
    if let Some(held) = held_mut(next) {
        *held = Some(Box::new(leave));
    }
    true
}

/// Where the editor on screen holds a change that would leave it: the one of the YAML tab, or
/// of the upgrade of a release.
fn held_mut(ui: &mut UiState) -> Option<&mut Option<Box<Leave>>> {
    if editor(ui).is_some() {
        return editor_mut(ui).map(|edit| &mut edit.leaving);
    }
    crate::release_changes::change_mut(ui).map(|change| &mut change.leaving)
}

/// The object of the editor whose dialog "Abandonner les modifications ?" is open.
pub fn leaving(ui: &UiState) -> Option<&ObjectKey> {
    let detail = ui.detail.as_ref()?;
    let held = editor(ui)
        .and_then(|edit| edit.leaving.as_ref())
        .or_else(|| crate::release_changes::change(ui)?.leaving.as_ref());
    held.map(|_| &detail.key)
}

/// "Continuer l'édition" or Escape in the dialog: the change held is dropped, the draft
/// stays and the text field gets the focus back.
pub fn keep_editing(ui: &mut UiState) -> Vec<Effect> {
    let held = held_mut(ui).and_then(Option::take);
    if held.is_none() {
        return Vec::new();
    }
    ui.focus = Region::Detail;
    vec![Effect::Focus(FocusTarget::Editor)]
}

/// "Abandonner" in the dialog: the editor goes (a check under way is cancelled), and the
/// change held is returned to run. `None` when no change is held.
pub fn discard(ui: &mut UiState) -> Option<(Leave, Vec<Effect>)> {
    let table = ui.active_table();
    let mut leave = held_mut(ui)?.take()?;
    leave.next.keep_host_facts(ui);
    let detail = ui.detail.as_mut()?;
    detail.release.change = None;
    let edit = detail.edit.take();
    let cancel = edit
        .and_then(|edit| edit.checking)
        .map(|_| Effect::Send {
            table,
            command: Command::CancelProtectedAction,
        })
        .into_iter()
        .collect();
    Some((*leave, cancel))
}

/// The context switch drops the editor: its draft belonged to the previous context (the
/// switch confirmation said so when the draft had changed).
pub fn drop_for_switch(ui: &mut UiState) {
    if let Some(detail) = ui.detail.as_mut() {
        detail.edit = None;
        detail.release.change = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;

    fn config_map() -> ObjectKey {
        ObjectKey::namespaced(Kind::ConfigMap, "web", "settings")
    }

    const TEXT: &str = "apiVersion: v1\nkind: ConfigMap\ndata:\n  mode: blue\n";

    fn ready(key: &ObjectKey, metadata_only: bool) -> YamlAnswer {
        YamlAnswer::Ready {
            key: key.clone(),
            text: YamlText::new(TEXT.to_string()),
            metadata_only,
        }
    }

    /// The YAML tab of [`config_map`] in edit mode, its YAML read.
    fn editing() -> UiState {
        let mut ui = UiState::default();
        let _ = start(&mut ui, TableId::Resources, config_map());
        let mut data = ProtectedData::default();
        assert_eq!(
            reconcile(&mut ui, &mut data, Some(&ready(&config_map(), false)), None),
            Reconciled::default()
        );
        ui
    }

    #[test]
    fn start_opens_the_yaml_tab_and_the_editor_starts_from_the_read() {
        let mut ui = UiState::default();
        let effects = start(&mut ui, TableId::Resources, config_map());
        assert!(effects.contains(&Effect::Send {
            table: TableId::Resources,
            command: Command::RequestYaml { key: config_map() },
        }));
        assert!(effects.contains(&Effect::Focus(FocusTarget::Detail)));
        assert_eq!(ui.focus, Region::Detail);
        let edit = editor(&ui).expect("the editor");
        assert_eq!(edit.base, None, "waits for the YAML");
        let mut ui = editing();
        let edit = editor(&ui).expect("the editor");
        assert_eq!(edit.draft.as_str(), TEXT);
        assert!(!changed(&ui));
        // ⌘E again: the text field gets the focus back, nothing is sent.
        assert_eq!(
            start(&mut ui, TableId::Resources, config_map()),
            vec![
                Effect::Focus(FocusTarget::Detail),
                Effect::Focus(FocusTarget::Editor)
            ]
        );
        // A Secret whose read was refused: nothing to edit.
        let mut ui = UiState::default();
        let _ = start(&mut ui, TableId::Resources, config_map());
        let _ = reconcile(
            &mut ui,
            &mut ProtectedData::default(),
            Some(&ready(&config_map(), true)),
            None,
        );
        assert!(editor(&ui).is_none());
    }

    #[test]
    fn check_sends_the_draft_once_and_nothing_when_unchanged() {
        let mut ui = editing();
        // Unchanged: said, nothing sent.
        assert!(check(&mut ui, 0).is_empty());
        assert_eq!(
            editor(&ui).and_then(|edit| edit.problem.as_ref().map(|problem| problem.code)),
            Some(Code::EditNoChange)
        );
        let draft = TEXT.replace("blue", "green");
        input(&mut ui, draft.clone());
        // The generation of the table under the drawer, as the read of the YAML.
        let table = ui.active_table();
        assert_eq!(
            check(&mut ui, 4),
            vec![Effect::Send {
                table,
                command: Command::ReviewEdit {
                    object: config_map(),
                    draft: EditDraft::new(draft.clone()),
                },
            }]
        );
        assert!(editor(&ui).is_some_and(|edit| edit.problem.is_none()));
        // Under way: no second send, the text field does not change.
        assert!(check(&mut ui, 4).is_empty());
        input(&mut ui, "other".to_string());
        assert_eq!(
            editor(&ui).map(|edit| edit.draft.as_str()),
            Some(draft.as_str())
        );
        // A refusal of the host: shown, the draft kept, the check over.
        let mut data = ProtectedData {
            answers: 5,
            edit_answer: Some(EditAnswer::Refused {
                object: config_map(),
                code: Code::EditInvalid,
                params: Params::new(),
                causes: Vec::new(),
            }),
            ..ProtectedData::default()
        };
        let yaml = ready(&config_map(), false);
        assert_eq!(
            reconcile(&mut ui, &mut data, Some(&yaml), None),
            Reconciled::default()
        );
        let edit = editor(&ui).expect("the editor");
        assert_eq!(edit.checking, None);
        assert_eq!(
            edit.problem.as_ref().map(|problem| problem.code),
            Some(Code::EditInvalid)
        );
        assert_eq!(edit.draft.as_str(), draft);
        // Applied: the editor goes, the YAML is read again.
        data.edit_answer = Some(EditAnswer::Applied {
            object: config_map(),
        });
        assert_eq!(
            reconcile(&mut ui, &mut data, Some(&yaml), None).applied,
            Some(config_map())
        );
        assert!(editor(&ui).is_none());
    }

    #[test]
    fn cancel_and_reload() {
        let mut ui = editing();
        input(&mut ui, "changed".to_string());
        let _ = check(&mut ui, 0);
        // "Annuler" during a check: the check is cancelled, the draft goes.
        let table = ui.active_table();
        assert_eq!(
            cancel(&mut ui),
            vec![
                Effect::Send {
                    table,
                    command: Command::CancelProtectedAction,
                },
                Effect::Focus(FocusTarget::Detail),
            ]
        );
        assert!(
            ui.detail
                .as_ref()
                .is_some_and(|detail| detail.edit.is_none())
        );
        // "Recharger": a new read, the editor waits for it.
        let mut ui = editing();
        input(&mut ui, "changed".to_string());
        assert_eq!(reload(&mut ui), vec![Effect::ReloadYaml(config_map())]);
        assert!(editor(&ui).is_some_and(|edit| edit.base.is_none()));
    }

    #[test]
    fn leaving_a_changed_draft_waits_for_the_dialog() {
        let before = editing();
        // Unchanged: nothing is held.
        let mut next = before.clone();
        let mut effects = crate::keys::close_detail(&mut next);
        assert!(!hold_leave(&before, &mut next, &mut effects));
        // Changed: closing the drawer, or another tab, waits.
        let mut before = before;
        input(&mut before, "changed".to_string());
        let mut next = before.clone();
        let mut effects = crate::keys::close_detail(&mut next);
        let closed = next.clone();
        let held = effects.clone();
        assert!(hold_leave(&before, &mut next, &mut effects));
        assert!(effects.is_empty(), "nothing runs");
        assert_eq!(leaving(&next), Some(&config_map()));
        assert!(changed(&next), "the draft stays");
        // Continue: the change goes, the editor keeps its focus.
        let mut kept = next.clone();
        assert_eq!(
            keep_editing(&mut kept),
            vec![Effect::Focus(FocusTarget::Editor)]
        );
        assert_eq!(leaving(&kept), None);
        assert!(changed(&kept));
        // Discard: the change runs as it was.
        let (leave, cancelled) = discard(&mut next).expect("a change held");
        assert!(cancelled.is_empty());
        assert_eq!(leave.next, closed);
        assert_eq!(leave.effects, held);
        assert!(
            next.detail
                .as_ref()
                .is_some_and(|detail| detail.edit.is_none())
        );
        // Another tab waits too; typing, "Annuler" and "Recharger" never do.
        let mut next = before.clone();
        let mut effects = crate::keys::select_tab(&mut next, TableId::Resources, DetailTab::Events);
        assert!(hold_leave(&before, &mut next, &mut effects));
        let mut next = before.clone();
        let mut effects = cancel(&mut next);
        assert!(!hold_leave(&before, &mut next, &mut effects));
    }

    /// A palette jump or a menu item of another row is held; "Continuer l'édition"
    /// goes back to the plain editor: the palette and the row menu it closed stay
    /// closed (they would take the keys of the editor).
    #[test]
    fn continuing_after_a_held_jump_goes_back_to_the_plain_editor() {
        use crate::palette::{Group, PaletteMode, PaletteRow, RowAction, open_palette, run_row};
        let other = ObjectKey::namespaced(Kind::ConfigMap, "web", "other");
        let mut before = editing();
        input(&mut before, "changed".to_string());
        // The palette: a jump to another object.
        let _ = open_palette(&mut before, PaletteMode::Search);
        before.palette.query = "other".to_string();
        assert!(before.palette.open);
        let row = PaletteRow {
            group: Group::Resources,
            action: RowAction::Open(other.clone()),
            object: Some(other.clone()),
            found: Some(0),
            list: None,
            disabled: None,
        };
        let mut next = before.clone();
        let mut effects = run_row(&mut next, &row, None);
        assert!(hold_leave(&before, &mut next, &mut effects));
        assert_eq!(leaving(&next), Some(&config_map()));
        assert!(!next.palette.open, "the jump closed the palette");
        assert!(next.palette.query.is_empty());
        assert_eq!(
            keep_editing(&mut next),
            vec![Effect::Focus(FocusTarget::Editor)]
        );
        assert!(!next.palette.open && next.row_menu.is_none());
        assert_eq!(next.focus, Region::Detail);
        assert!(changed(&next), "the draft stays");
        // The menu of another row: "Éditer" of that row.
        let mut before = editing();
        input(&mut before, "changed".to_string());
        before.row_menu = Some(crate::row_menu::RowMenu::new(
            other.clone(),
            TableId::Resources,
        ));
        let mut next = before.clone();
        let mut effects = crate::actions::click(
            &mut next,
            crate::actions::Surface::Row,
            &other,
            crate::actions::ObjectAction::Edit,
        );
        assert!(hold_leave(&before, &mut next, &mut effects));
        assert!(next.row_menu.is_none(), "the item closed the menu");
        assert_eq!(
            keep_editing(&mut next),
            vec![Effect::Focus(FocusTarget::Editor)]
        );
        assert!(next.row_menu.is_none() && !next.palette.open && !next.shortcuts_open);
        assert_eq!(next.focus, Region::Detail);
        assert!(changed(&next));
    }

    /// An answer of the host that no editor takes is never silent: the banner of a
    /// failed write (its causes, the command of a 403), a toast for a 404.
    #[test]
    fn an_answer_no_editor_takes_shows_as_a_banner() {
        use crate::protected::{ProtectedNotice, Toast};
        use kd_api::codes::param;
        use kd_api::edit::EditCause;
        let refused = |object: ObjectKey, code: Code, params: Params| EditAnswer::Refused {
            object,
            code,
            params,
            causes: vec![EditCause {
                field: Some("data.mode".to_string()),
                reason: Some("FieldValueInvalid".to_string()),
                message: None,
            }],
        };
        // The drawer went (the object deleted): a 409 after "Appliquer".
        let mut ui = UiState::default();
        let mut data = ProtectedData {
            edit_answer: Some(refused(config_map(), Code::EditConflict, Params::new())),
            ..ProtectedData::default()
        };
        assert_eq!(
            reconcile(&mut ui, &mut data, None, None),
            Reconciled::default()
        );
        let Some(ProtectedNotice::Banner(banner)) = &data.notice else {
            panic!("a banner: {:?}", data.notice);
        };
        assert_eq!(banner.code, Code::EditConflict);
        assert_eq!(banner.causes.len(), 1);
        assert_eq!(data.edit_answer, None);
        // The drawer stays, its editor went: a 403 carries its command.
        let mut ui = editing();
        let _ = cancel(&mut ui);
        let command = "kubectl auth can-i patch configmaps --namespace=web".to_string();
        let params = Params::from([(param::COMMAND.to_string(), command.clone())]);
        let mut data = ProtectedData {
            edit_answer: Some(refused(config_map(), Code::EditForbidden, params)),
            ..ProtectedData::default()
        };
        let _ = reconcile(&mut ui, &mut data, Some(&ready(&config_map(), false)), None);
        assert!(matches!(
            &data.notice,
            Some(ProtectedNotice::Banner(banner))
                if banner.code == Code::EditForbidden && banner.command == Some(command.clone())
        ));
        // A 404: the object is gone either way, a toast.
        let mut data = ProtectedData {
            edit_answer: Some(refused(config_map(), Code::EditNotFound, Params::new())),
            ..ProtectedData::default()
        };
        let _ = reconcile(&mut ui, &mut data, None, None);
        assert!(matches!(
            &data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Reason {
                    code: Code::EditNotFound,
                    ..
                },
                ..
            })
        ));
        // An answer about another object: the banner; the editor open keeps its state.
        let mut ui = editing();
        let other = ObjectKey::namespaced(Kind::ConfigMap, "web", "other");
        let mut data = ProtectedData {
            edit_answer: Some(refused(other, Code::EditInvalid, Params::new())),
            ..ProtectedData::default()
        };
        let yaml = ready(&config_map(), false);
        assert_eq!(
            reconcile(&mut ui, &mut data, Some(&yaml), None),
            Reconciled::default()
        );
        assert!(matches!(&data.notice, Some(ProtectedNotice::Banner(_))));
        assert!(editor(&ui).is_some_and(|edit| edit.problem.is_none()));
        // The read fails during a check, the text field focused: the editor goes, the
        // check is cancelled, the focus goes back to the drawer; a refusal that arrives
        // with it shows as the banner.
        let mut ui = editing();
        input(&mut ui, "changed".to_string());
        focused(&mut ui, true);
        let _ = check(&mut ui, 0);
        let failed = YamlAnswer::Failed {
            key: config_map(),
            code: Code::DetailTooLarge,
            params: Params::new(),
        };
        let mut data = ProtectedData::default();
        assert_eq!(
            reconcile(&mut ui, &mut data, Some(&failed), None),
            Reconciled {
                applied: None,
                cancel: true,
                refocus: true,
            }
        );
        assert!(editor(&ui).is_none());
        assert_eq!(data.notice, None, "nothing to say but the read");
    }

    /// The text read went (a Secret that changed while its values were shown, the end
    /// of the connection): a changed draft stays, with why and "Recharger"; an
    /// unchanged editor goes, its focus back to the drawer.
    #[test]
    fn a_changed_draft_stays_when_its_read_goes() {
        let draft = TEXT.replace("blue", "green");
        let mut ui = editing();
        input(&mut ui, draft.clone());
        let mut data = ProtectedData::default();
        assert_eq!(
            reconcile(&mut ui, &mut data, None, None),
            Reconciled::default()
        );
        let edit = editor(&ui).expect("the editor stays");
        assert_eq!(edit.draft.as_str(), draft);
        assert_eq!(
            edit.problem.as_ref().map(|problem| problem.code),
            Some(Code::EditNotRead)
        );
        assert!(offers_reload(Code::EditNotRead));
        // Said once: a check refused later keeps its own reason while the text is away.
        let _ = check(&mut ui, 0);
        data.answers = 1;
        data.edit_answer = Some(EditAnswer::Refused {
            object: config_map(),
            code: Code::EditIdentityChanged,
            params: Params::new(),
            causes: Vec::new(),
        });
        let _ = reconcile(&mut ui, &mut data, None, None);
        let _ = reconcile(&mut ui, &mut data, None, None);
        assert_eq!(
            editor(&ui).and_then(|edit| edit.problem.as_ref().map(|problem| problem.code)),
            Some(Code::EditIdentityChanged)
        );
        // Read again, then the Secret changed while its values were shown: a conflict.
        let _ = reconcile(&mut ui, &mut data, Some(&ready(&config_map(), false)), None);
        let changed_values = SecretValuesData {
            secret: config_map(),
            state: ValuesState::Changed,
        };
        let _ = reconcile(&mut ui, &mut data, None, Some(&changed_values));
        let edit = editor(&ui).expect("the editor stays");
        assert_eq!(
            edit.problem.as_ref().map(|problem| problem.code),
            Some(Code::EditConflict)
        );
        assert_eq!(edit.draft.as_str(), draft);
        // Unchanged: nothing to keep, the editor goes and gives the focus back.
        let mut ui = editing();
        focused(&mut ui, true);
        assert_eq!(
            reconcile(&mut ui, &mut ProtectedData::default(), None, None),
            Reconciled {
                applied: None,
                cancel: false,
                refocus: true,
            }
        );
        assert!(editor(&ui).is_none());
    }
}
