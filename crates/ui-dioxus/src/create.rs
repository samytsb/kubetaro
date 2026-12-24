//! "Créer depuis un YAML…": a text of manifests, checked by the host, then created after
//! its popup (kd-api `create`).
//!
//! - The editor ([`CreateUi`]) opens empty. "Vérifier…" sends the text; the field is read
//!   only until the host answers. What cannot be created is listed over the text, which
//!   stays as it is.
//! - When everything passes, the popup of the host lists the objects. It has the state, the
//!   guard and the keys of the popup of a group ([`crate::protected`]): "Annuler" goes back
//!   to the text, "Arrêter" takes its place while the objects are created.
//! - Everything created: the editor closes, with a toast. Otherwise the text is back, with
//!   what was created, what stopped the rest and what was not sent over it.
//!
//! The text may hold the values of a Secret. It lives here only: closing the editor drops
//! it, after a question when there is something to lose.

use std::sync::Arc;

use kd_api::create::{
    CreateConfirmation, CreateObject, CreateProblem, CreateProgress, CreateReport, CreateStep,
};
use kd_api::edit::EditDraft;
use kd_api::{Command, Event};

use crate::group::GroupStep;
use crate::keys::Effect;
use crate::protected::{GroupLeave, ProtectedData, ProtectedUi, Toast, action_guarded};
use crate::state::UiState;

/// The editor of the text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CreateUi {
    /// The text. Its `Debug` form shows its length only.
    pub draft: Arc<EditDraft>,
    /// "Abandonner ce texte ?" is on screen.
    pub leaving: bool,
    /// The host checks the text: [`CreateData::answers`] when it was asked.
    pub checking: Option<u64>,
}

impl CreateUi {
    /// Whether there is nothing to check, nor to lose.
    pub fn is_blank(&self) -> bool {
        self.draft.as_str().trim().is_empty()
    }
}

/// What the host said about the text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CreateData {
    /// Why the text cannot be created as it is.
    pub problems: Vec<CreateProblem>,
    /// The popup.
    pub confirmation: Option<Arc<CreateConfirmation>>,
    /// Where the check or the creation is.
    pub progress: Option<CreateProgress>,
    /// A creation that did not reach its end.
    pub report: Option<Arc<CreateReport>>,
    /// Everything was created: the editor closes (taken by [`reconcile`]).
    pub done: bool,
    /// How many checks the host answered.
    pub answers: u64,
}

impl CreateData {
    /// The number of the popup on screen.
    pub fn request(&self) -> Option<u64> {
        self.confirmation
            .as_ref()
            .map(|confirmation| confirmation.request)
    }

    /// Where the check is, once the host answered about one object.
    pub fn checked(&self) -> Option<CreateProgress> {
        self.progress
            .filter(|progress| progress.step == CreateStep::Check)
    }

    /// Where the creation is, once the host answered about one object.
    pub fn created(&self) -> Option<CreateProgress> {
        self.progress
            .filter(|progress| progress.step == CreateStep::Create)
    }

    /// Folds one event of the host; returns the toast it brings.
    pub fn apply(&mut self, event: Event) -> Option<Toast> {
        match event {
            Event::CreateRejected { problems } => {
                self.answers += 1;
                self.confirmation = None;
                self.progress = None;
                self.report = None;
                self.problems = problems;
            }
            Event::CreateConfirmationRequired { confirmation } => {
                *self = CreateData {
                    confirmation: Some(Arc::new(*confirmation)),
                    answers: self.answers + 1,
                    ..CreateData::default()
                };
            }
            Event::CreateProgressed { progress } => self.progress = Some(progress),
            Event::CreateFinished { report } => {
                self.confirmation = None;
                self.progress = None;
                self.problems = Vec::new();
                if report.is_complete() {
                    self.done = true;
                    return toast(&report.created);
                }
                self.report = Some(Arc::new(*report));
            }
            _ => {}
        }
        None
    }

    /// Forgets what the last check or the last creation said.
    pub fn forget(&mut self) {
        *self = CreateData {
            answers: self.answers,
            ..CreateData::default()
        };
    }
}

/// "Créé : Deployment api", "4 objets créés".
fn toast(created: &[CreateObject]) -> Option<Toast> {
    let first = created.first()?;
    Some(Toast::Created {
        kind: first.kind_name.clone(),
        name: shown_name(first),
        count: u32::try_from(created.len()).unwrap_or(u32::MAX),
    })
}

/// The name of an object, with "…" when the server ends it.
pub fn shown_name(object: &CreateObject) -> String {
    let end = if object.generated { "…" } else { "" };
    format!("{}{end}", object.name)
}

/// What is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateStage {
    /// The text.
    Editing,
    /// "Abandonner ce texte ?".
    Leaving,
    /// The popup, before or while the objects are created.
    Popup(GroupStep),
}

/// The step of the popup, while there is one.
pub fn step(ui: &ProtectedUi, data: &ProtectedData) -> Option<GroupStep> {
    let request = data.create.request()?;
    let sent = ui.popup.sent && ui.popup.request == Some(request);
    Some(if sent || data.create.created().is_some() {
        GroupStep::Sending
    } else {
        GroupStep::Asking
    })
}

/// What the editor shows, while it is open.
pub fn editor_stage(ui: &ProtectedUi) -> Option<CreateStage> {
    ui.create.as_ref().map(|create| {
        if create.leaving {
            CreateStage::Leaving
        } else {
            CreateStage::Editing
        }
    })
}

/// Whether a switch of context would lose something: a text, or objects not sent yet.
pub fn holds(ui: &ProtectedUi, data: &ProtectedData) -> bool {
    holds_text(ui) || step(ui, data) == Some(GroupStep::Sending)
}

/// Whether the editor holds a text.
pub fn holds_text(ui: &ProtectedUi) -> bool {
    ui.create.as_ref().is_some_and(|create| !create.is_blank())
}

/// "Créer depuis un YAML…": the editor opens, empty. Its field takes the focus as it comes
/// on screen.
pub fn open(ui: &mut UiState) -> Vec<Effect> {
    if ui.protected.create.is_none() {
        ui.protected.create = Some(CreateUi::default());
    }
    Vec::new()
}

/// The text changed. Not while the host checks it.
pub fn input(ui: &mut UiState, text: String) {
    if let Some(create) = ui.protected.create.as_mut()
        && create.checking.is_none()
    {
        create.draft = Arc::new(EditDraft::new(text));
    }
}

/// "Vérifier…": the command to send. `None` without a text, or while a check runs.
pub fn check(ui: &mut UiState, data: &mut CreateData) -> Option<Command> {
    let create = ui.protected.create.as_mut()?;
    if create.checking.is_some() || create.is_blank() {
        return None;
    }
    data.forget();
    create.checking = Some(data.answers);
    Some(Command::ReviewCreate {
        draft: EditDraft::clone(&create.draft),
    })
}

/// What "Annuler", or Escape, does in the editor.
#[derive(Debug, Clone, PartialEq)]
pub enum EditorLeave {
    /// The check is forgotten: this command. The text stays.
    StopCheck(Command),
    /// The question about the text opens, or closes.
    Stay,
    /// The editor closes.
    Close,
}

/// "Annuler" of the editor, or Escape: a check under way is forgotten first, then a text is
/// asked about. Escape on the question keeps the text.
pub fn leave_editor(ui: &mut UiState) -> EditorLeave {
    let Some(create) = ui.protected.create.as_mut() else {
        return EditorLeave::Stay;
    };
    if create.checking.take().is_some() {
        return EditorLeave::StopCheck(Command::CancelCreate);
    }
    if create.leaving || !create.is_blank() {
        create.leaving = !create.leaving;
        return EditorLeave::Stay;
    }
    ui.protected.create = None;
    EditorLeave::Close
}

/// "Arrêter" may still leave out an object: one is sent at a time.
pub fn can_stop(ui: &ProtectedUi, data: &ProtectedData) -> bool {
    let Some(confirmation) = &data.create.confirmation else {
        return false;
    };
    let done = data.create.created().map_or(0, |progress| progress.done);
    step(ui, data) == Some(GroupStep::Sending)
        && !ui.popup.stop_sent
        && (done as usize).saturating_add(1) < confirmation.objects.len()
}

/// The safe button of the popup, or Escape (`escape`), as the one of a group
/// ([`crate::protected::leave_group`]).
pub fn leave_popup(ui: &mut UiState, data: &ProtectedData, escape: bool) -> GroupLeave {
    match step(&ui.protected, data) {
        Some(GroupStep::Asking) => GroupLeave::Cancel(Command::CancelCreate),
        Some(GroupStep::Sending)
            if can_stop(&ui.protected, data) && (escape || !action_guarded(ui, data)) =>
        {
            ui.protected.popup.stop_sent = true;
            GroupLeave::Stop(Command::CancelCreate)
        }
        _ => GroupLeave::Stay,
    }
}

/// Keeps the editor with the answers of the host: an answered check gives the text back,
/// a complete creation closes the editor. A popup that nobody waits for any more (its check
/// was cancelled as it came) never shows: returns the command that forgets it.
pub fn reconcile(ui: &mut ProtectedUi, data: &mut ProtectedData) -> Option<Command> {
    if std::mem::take(&mut data.create.done) {
        ui.create = None;
    }
    let new = data.create.request().is_some() && data.create.request() != ui.popup.request;
    let waiting = ui
        .create
        .as_ref()
        .is_some_and(|create| create.checking.is_some());
    if let Some(create) = ui.create.as_mut()
        && create
            .checking
            .is_some_and(|sent| sent != data.create.answers)
    {
        create.checking = None;
    }
    if new && !waiting {
        data.create.forget();
        return Some(Command::CancelCreate);
    }
    if ui.create.is_none() && data.create.confirmation.is_none() {
        data.create.forget();
    }
    None
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use kd_api::{Code, Params};

    use super::*;
    use crate::keys::{KeyInput, KeyName};
    use crate::protected::{
        ConfirmButton, ProtectedKey, ProtectedModal, ProtectedNotice, modal, modal_key,
        press_action, reconcile_popup,
    };
    use crate::state::{CLICK_GUARD, Clock};

    const TEXT: &str = "kind: ConfigMap";

    fn object(name: &str) -> CreateObject {
        CreateObject {
            kind_name: "ConfigMap".to_string(),
            api_version: "v1".to_string(),
            namespace: Some("shop".to_string()),
            name: name.to_string(),
            generated: false,
            line: 1,
            unchecked: false,
        }
    }

    fn asks(request: u64, names: &[&str]) -> Event {
        Event::CreateConfirmationRequired {
            confirmation: Box::new(CreateConfirmation {
                request,
                context: "prod".to_string(),
                identity: "oncall".to_string(),
                objects: names.iter().map(|name| object(name)).collect(),
                defaulted: None,
            }),
        }
    }

    fn progressed(step: CreateStep, done: u32, total: u32) -> Event {
        Event::CreateProgressed {
            progress: CreateProgress { step, done, total },
        }
    }

    fn finished(created: &[&str], not_sent: &[&str]) -> Event {
        Event::CreateFinished {
            report: Box::new(CreateReport {
                request: 7,
                created: created.iter().map(|name| object(name)).collect(),
                stopped: None,
                not_sent: not_sent.iter().map(|name| object(name)).collect(),
            }),
        }
    }

    /// The editor with [`TEXT`], its check sent.
    fn checking() -> (UiState, ProtectedData) {
        let (mut ui, mut data) = (UiState::default(), ProtectedData::default());
        open(&mut ui);
        input(&mut ui, TEXT.to_string());
        let command = check(&mut ui, &mut data.create).expect("a check");
        let draft = EditDraft::new(TEXT.to_string());
        assert_eq!(command, Command::ReviewCreate { draft });
        (ui, data)
    }

    /// One event of the host, then the wake-up that follows it.
    fn hears(ui: &mut UiState, data: &mut ProtectedData, event: Event) -> Option<Command> {
        data.apply_create(event);
        let command = reconcile(&mut ui.protected, data);
        reconcile_popup(&mut ui.protected, data, Instant::now());
        command
    }

    /// The guard of the popup is over.
    fn after_guard(ui: &mut UiState) {
        ui.clock = Clock::Fixed(Instant::now() + CLICK_GUARD);
    }

    fn stage(ui: &UiState, data: &ProtectedData) -> Option<CreateStage> {
        match modal(ui, data) {
            Some(ProtectedModal::Create(stage)) => Some(stage),
            Some(other) => panic!("{other:?}"),
            None => None,
        }
    }

    #[test]
    fn a_text_is_checked_once_and_stays_as_it_is_meanwhile() {
        let (mut ui, mut data) = (UiState::default(), ProtectedData::default());
        assert_eq!(stage(&ui, &data), None);
        open(&mut ui);
        assert_eq!(check(&mut ui, &mut data.create), None, "nothing to check");
        input(&mut ui, " \n".to_string());
        assert_eq!(check(&mut ui, &mut data.create), None, "nothing but blanks");

        let (mut ui, mut data) = checking();
        assert_eq!(check(&mut ui, &mut data.create), None, "sent once");
        input(&mut ui, "typed later".to_string());
        let create = ui.protected.create.clone().expect("the editor");
        assert_eq!(create.draft.as_str(), TEXT);
        assert!(!format!("{ui:?}").contains(TEXT), "never in a log");

        // Refused: the text is back, with why.
        let problem = CreateProblem {
            object: Some(object("one")),
            line: Some(1),
            code: Code::CreateExists,
            params: Params::new(),
            causes: Vec::new(),
        };
        let rejected = Event::CreateRejected {
            problems: vec![problem.clone()],
        };
        assert_eq!(hears(&mut ui, &mut data, rejected), None);
        assert_eq!(stage(&ui, &data), Some(CreateStage::Editing));
        assert_eq!(data.create.problems, [problem]);
        input(&mut ui, "typed again".to_string());
        assert!(check(&mut ui, &mut data.create).is_some());
        assert!(data.create.problems.is_empty());
    }

    #[test]
    fn the_popup_creates_once_then_the_editor_closes_with_a_toast() {
        let (mut ui, mut data) = checking();
        assert_eq!(hears(&mut ui, &mut data, asks(7, &["one", "two"])), None);
        let asking = CreateStage::Popup(GroupStep::Asking);
        assert_eq!(stage(&ui, &data), Some(asking));
        assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Cancel));

        // Enter held from "Vérifier…" confirms nothing, and a click has to wait.
        let mut enter = KeyInput::plain(KeyName::Enter);
        enter.repeat = true;
        let open = ProtectedModal::Create(asking);
        let action = Some(ConfirmButton::Action);
        assert_eq!(modal_key(&open, action, &enter), ProtectedKey::Hold);
        assert_eq!(press_action(&mut ui, &data), None);
        after_guard(&mut ui);
        let confirm = Command::ConfirmCreate { request: 7 };
        assert_eq!(press_action(&mut ui, &data), Some(confirm));
        assert_eq!(press_action(&mut ui, &data), None, "sent once");
        reconcile_popup(&mut ui.protected, &data, Instant::now());
        let sending = Some(CreateStage::Popup(GroupStep::Sending));
        assert_eq!(stage(&ui, &data), sending);

        hears(&mut ui, &mut data, progressed(CreateStep::Create, 1, 2));
        assert_eq!(stage(&ui, &data), sending);
        assert_eq!(
            hears(&mut ui, &mut data, finished(&["one", "two"], &[])),
            None
        );
        assert_eq!(stage(&ui, &data), None);
        let toast = Toast::Created {
            kind: "ConfigMap".to_string(),
            name: "one".to_string(),
            count: 2,
        };
        assert!(matches!(
            &data.notice,
            Some(ProtectedNotice::Toast { toast: shown, .. }) if *shown == toast
        ));
    }

    #[test]
    fn a_stop_leaves_the_text_with_what_was_created() {
        let (mut ui, mut data) = checking();
        hears(&mut ui, &mut data, asks(7, &["one", "two", "three"]));
        after_guard(&mut ui);
        press_action(&mut ui, &data).expect("the creation");
        reconcile_popup(&mut ui.protected, &data, Instant::now());
        hears(&mut ui, &mut data, progressed(CreateStep::Create, 1, 3));
        // Escape stops at once; a second one sends nothing.
        let stop = GroupLeave::Stop(Command::CancelCreate);
        assert_eq!(leave_popup(&mut ui, &data, true), stop);
        assert_eq!(leave_popup(&mut ui, &data, true), GroupLeave::Stay);
        hears(&mut ui, &mut data, finished(&["one", "two"], &["three"]));
        assert_eq!(stage(&ui, &data), Some(CreateStage::Editing));
        let report = data.create.report.clone().expect("the report");
        assert_eq!((report.created.len(), report.not_sent.len()), (2, 1));
        assert!(data.notice.is_none(), "no toast says it is done");
        assert!(holds(&ui.protected, &data), "the text is still there");
    }

    #[test]
    fn nothing_is_left_to_stop_once_the_last_object_is_sent() {
        let (mut ui, mut data) = checking();
        hears(&mut ui, &mut data, asks(7, &["one", "two"]));
        after_guard(&mut ui);
        press_action(&mut ui, &data).expect("the creation");
        reconcile_popup(&mut ui.protected, &data, Instant::now());
        assert!(can_stop(&ui.protected, &data));
        hears(&mut ui, &mut data, progressed(CreateStep::Create, 1, 2));
        assert!(!can_stop(&ui.protected, &data));
        assert_eq!(leave_popup(&mut ui, &data, true), GroupLeave::Stay);
    }

    #[test]
    fn leaving_stops_the_check_then_asks_about_the_text_then_closes() {
        let (mut ui, mut data) = checking();
        let stopped = EditorLeave::StopCheck(Command::CancelCreate);
        assert_eq!(leave_editor(&mut ui), stopped);
        assert_eq!(stage(&ui, &data), Some(CreateStage::Editing));
        // The popup of that check was on its way: it never opens.
        let forgotten = hears(&mut ui, &mut data, asks(7, &["one"]));
        assert_eq!(forgotten, Some(Command::CancelCreate));
        assert_eq!(stage(&ui, &data), Some(CreateStage::Editing));

        assert_eq!(leave_editor(&mut ui), EditorLeave::Stay);
        assert_eq!(stage(&ui, &data), Some(CreateStage::Leaving));
        // Escape on the question keeps the text.
        let escape = KeyInput::plain(KeyName::Escape);
        let leaving = ProtectedModal::Create(CreateStage::Leaving);
        assert_eq!(modal_key(&leaving, None, &escape), ProtectedKey::Cancel);
        assert_eq!(leave_editor(&mut ui), EditorLeave::Stay);
        assert_eq!(stage(&ui, &data), Some(CreateStage::Editing));

        input(&mut ui, String::new());
        assert!(!holds(&ui.protected, &data));
        assert_eq!(leave_editor(&mut ui), EditorLeave::Close);
        assert_eq!(stage(&ui, &data), None);
    }

    #[test]
    fn the_field_types_every_key_but_escape() {
        let editing = ProtectedModal::Create(CreateStage::Editing);
        for key in [
            KeyName::Enter,
            KeyName::Tab,
            KeyName::ArrowDown,
            KeyName::Char("s".to_string()),
            KeyName::Char("?".to_string()),
        ] {
            let input = KeyInput::plain(key);
            assert_eq!(modal_key(&editing, None, &input), ProtectedKey::Pass);
        }
        let escape = KeyInput::plain(KeyName::Escape);
        assert_eq!(modal_key(&editing, None, &escape), ProtectedKey::Cancel);
    }
}
