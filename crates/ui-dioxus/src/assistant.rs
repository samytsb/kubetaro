//! The cluster assistant panel: what it holds, and what its keys and buttons change.
//!
//! The assistant reads and proposes, it never acts ([`kd_api::assistant`]). This module
//! holds its state in two parts:
//!
//! - the conversation as the host tells it ([`AssistantView`], in
//!   [`crate::source::HostData`]): forgotten with the rest of the host data on a context
//!   switch;
//! - what the UI owns ([`AssistantUi`], in [`UiState`]): the panel open or not, the
//!   draft, the turn counter, the settings dialog; kept across switches.
//!
//! The panel is drawn by [`crate::ui::assistant`], its settings dialog by
//! [`crate::ui::assistant_settings`]. A proposal card only builds the request the "⋯"
//! menu and the palette build ([`crate::protected::delete_request`],
//! [`crate::port_forward::request`]): the host answers with its usual popup or dialog,
//! where the user confirms. Nothing here confirms anything.

use std::fmt;

use kd_api::assistant::{
    AssistantTurn, MAX_QUESTION_CHARS, Proposal, TestResult, ToolRead, ToolState, TurnEnd,
};
use kd_api::view::TableId;
use kd_api::{Command, Event, ObjectKey};
use kd_shell::assistant::{ApiKey, AssistantPrefs, check_base_url, check_model};

use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, is_window_chord};
use crate::state::UiState;

/// The pixels from the bottom of the conversation within which it follows the end (the
/// user did not scroll up to read).
pub const FOLLOW_END_THRESHOLD: f64 = 24.0;

/// A scroll offset past the end of any conversation: the list scrolls to its end.
pub const SCROLL_TO_END: f64 = 1.0e9;

/// The place of one message of the conversation: its key in the keyed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageKey {
    /// The question of a turn (`user-<turn>`).
    User(u32),
    /// The text of one round of a turn (`text-<turn>-<round>`).
    Text(u32, u8),
    /// One read (`tool-<turn>-<call>`).
    Tool(u32, u16),
    /// One proposal (`card-<turn>-<call>`).
    Card(u32, u16),
    /// How the turn ended, when it did not simply answer (`end-<turn>`).
    End(u32),
}

impl MessageKey {
    /// The turn of the message.
    pub fn turn(self) -> u32 {
        match self {
            MessageKey::User(turn)
            | MessageKey::Text(turn, _)
            | MessageKey::Tool(turn, _)
            | MessageKey::Card(turn, _)
            | MessageKey::End(turn) => turn,
        }
    }
}

impl fmt::Display for MessageKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MessageKey::User(turn) => write!(formatter, "user-{turn}"),
            MessageKey::Text(turn, round) => write!(formatter, "text-{turn}-{round}"),
            MessageKey::Tool(turn, call) => write!(formatter, "tool-{turn}-{call}"),
            MessageKey::Card(turn, call) => write!(formatter, "card-{turn}-{call}"),
            MessageKey::End(turn) => write!(formatter, "end-{turn}"),
        }
    }
}

/// What one message says.
#[derive(Debug, Clone, PartialEq)]
pub enum MessageBody {
    /// The question as sent; `hidden`: the values the host redacted in it before sending.
    User {
        /// The question.
        text: String,
        /// Values redacted before sending.
        hidden: u32,
    },
    /// Text of the answer, growing as it streams.
    Text {
        /// The text so far.
        text: String,
    },
    /// One read of the assistant.
    Tool {
        /// What it read.
        read: ToolRead,
        /// Running, done or failed.
        state: ToolState,
    },
    /// A proposal: a card whose button opens the usual dialog.
    Card(Proposal),
    /// Stopped, cut, too many steps or failed.
    End(TurnEnd),
}

/// One message of the conversation.
#[derive(Debug, Clone, PartialEq)]
pub struct AssistantMessage {
    /// Its key in the keyed list.
    pub key: MessageKey,
    /// What it says.
    pub body: MessageBody,
}

/// The conversation of the open context, as the host told it (part of
/// [`crate::source::HostData`]: reset with it on a context switch).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AssistantView {
    /// The first turn of the conversation shown: the events of older turns (a
    /// conversation cleared since) are ignored.
    pub first_turn: u32,
    /// The messages, in the order they came.
    pub messages: Vec<AssistantMessage>,
    /// The turn the host is working on.
    pub running: Option<AssistantTurn>,
    /// Stop was pressed and the host has not ended the turn yet.
    pub stopping: bool,
    /// The answer to the last test of the settings dialog.
    pub tested: Option<TestResult>,
}

impl AssistantView {
    /// Folds one assistant event into the conversation; other events are ignored.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::AssistantStarted { turn, hidden } => {
                if self.stale(turn) {
                    return;
                }
                if let Some(MessageBody::User { hidden: held, .. }) =
                    self.body_mut(MessageKey::User(turn.0))
                {
                    *held = hidden;
                }
            }
            Event::AssistantText { turn, round, text } => {
                if self.stale(turn) {
                    return;
                }
                let key = MessageKey::Text(turn.0, round);
                match self.body_mut(key) {
                    Some(MessageBody::Text { text: held }) => held.push_str(&text),
                    _ => self.put(key, MessageBody::Text { text }),
                }
            }
            Event::AssistantTool {
                turn,
                call,
                read,
                state,
            } => {
                if !self.stale(turn) {
                    self.put(
                        MessageKey::Tool(turn.0, call.0),
                        MessageBody::Tool { read, state },
                    );
                }
            }
            Event::AssistantProposal {
                turn,
                call,
                proposal,
            } => {
                if !self.stale(turn) {
                    self.put(
                        MessageKey::Card(turn.0, call.0),
                        MessageBody::Card(proposal),
                    );
                }
            }
            Event::AssistantTurnEnded { turn, end } => {
                if self.stale(turn) {
                    return;
                }
                if self.running == Some(turn) {
                    self.running = None;
                    self.stopping = false;
                }
                if end != TurnEnd::Done {
                    self.put(MessageKey::End(turn.0), MessageBody::End(end));
                }
            }
            Event::AssistantTested { result } => self.tested = Some(result),
            _ => {}
        }
    }

    /// Whether `turn` belongs to a conversation cleared since.
    fn stale(&self, turn: AssistantTurn) -> bool {
        turn.0 < self.first_turn
    }

    /// The message of `key`, to change it.
    fn body_mut(&mut self, key: MessageKey) -> Option<&mut MessageBody> {
        self.messages
            .iter_mut()
            .find(|message| message.key == key)
            .map(|message| &mut message.body)
    }

    /// Replaces the message of `key`, or adds it at the end.
    fn put(&mut self, key: MessageKey, body: MessageBody) {
        match self.body_mut(key) {
            Some(held) => *held = body,
            None => self.messages.push(AssistantMessage { key, body }),
        }
    }

    /// The question of `turn`, if it is still shown.
    pub fn question_of(&self, turn: u32) -> Option<String> {
        self.messages
            .iter()
            .find_map(|message| match (&message.key, &message.body) {
                (MessageKey::User(held), MessageBody::User { text, .. }) if *held == turn => {
                    Some(text.clone())
                }
                _ => None,
            })
    }

    /// Whether `turn` is the one the host works on (a Running read of an ended turn
    /// was stopped: it shows static).
    pub fn is_running(&self, turn: u32) -> bool {
        self.running.is_some_and(|running| running.0 == turn)
    }
}

/// "Conversation effacée : le contexte est maintenant …": the conversation of the
/// previous context was dropped by a switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClearedNotice {
    /// The context opened.
    pub context: String,
}

/// What the UI owns about the assistant (part of [`UiState`]: kept across context
/// switches).
#[derive(Debug, Clone, PartialEq)]
pub struct AssistantUi {
    /// The panel is open.
    pub open: bool,
    /// The text of the composer, kept while the panel is closed.
    pub draft: String,
    /// The conversation was cleared by a context switch (shown until the next
    /// question).
    pub notice: Option<ClearedNotice>,
    /// The number of the next question (never reset for the life of the window).
    pub next_turn: u32,
    /// The settings dialog, while it is open.
    pub settings: Option<SettingsDraft>,
    /// The conversation follows its end (the user was within
    /// [`FOLLOW_END_THRESHOLD`] of the bottom).
    pub follow_end: bool,
    /// The composer has the DOM focus: its keys type, Enter sends, Escape closes.
    pub focused: bool,
    /// The code block copied last ("Copié dans le presse-papiers" next to its button),
    /// by its element id.
    pub copied: Option<String>,
}

impl Default for AssistantUi {
    fn default() -> Self {
        AssistantUi {
            open: false,
            draft: String::new(),
            notice: None,
            next_turn: 0,
            settings: None,
            follow_end: true,
            focused: false,
            copied: None,
        }
    }
}

/// Sends an assistant command. Its commands are never stale for the host; they carry
/// the generation of the Pods view as the protected commands do.
fn send(command: Command) -> Effect {
    Effect::Send {
        table: TableId::Pods,
        command,
    }
}

/// Opens the panel; the composer takes the focus.
pub fn open(ui: &mut UiState) -> Vec<Effect> {
    ui.assistant.open = true;
    ui.assistant.follow_end = true;
    vec![Effect::Focus(FocusTarget::Composer)]
}

/// Closes the panel (the draft stays); the focus goes back to its region.
pub fn close(ui: &mut UiState) -> Vec<Effect> {
    ui.assistant.open = false;
    ui.assistant.focused = false;
    ui.assistant.copied = None;
    vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
}

/// ⌘J, the sidebar entry, the palette row: opens the panel, or closes it.
pub fn toggle(ui: &mut UiState) -> Vec<Effect> {
    if ui.assistant.open {
        close(ui)
    } else {
        open(ui)
    }
}

/// What a question needs to know of the window besides the state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AskPlace {
    /// No context is open (the first pick is not done): nothing can be asked.
    pub no_context: bool,
    /// The object the user looks at (the one of the open drawer), sent as the focus of
    /// the question.
    pub focus: Option<ObjectKey>,
}

/// Enter or "Envoyer": with a question typed, a context open and no turn running, the
/// question is numbered, shown, and sent. The draft clears and the list follows its
/// end. Otherwise nothing.
pub fn ask(ui: &mut UiState, view: &mut AssistantView, place: &AskPlace) -> Vec<Effect> {
    let question = ui.assistant.draft.trim();
    if question.is_empty() || place.no_context || view.running.is_some() {
        return Vec::new();
    }
    let text: String = question.chars().take(MAX_QUESTION_CHARS).collect();
    let turn = AssistantTurn(ui.assistant.next_turn);
    ui.assistant.next_turn = ui.assistant.next_turn.saturating_add(1);
    view.messages.push(AssistantMessage {
        key: MessageKey::User(turn.0),
        body: MessageBody::User {
            text: text.clone(),
            hidden: 0,
        },
    });
    view.running = Some(turn);
    view.stopping = false;
    ui.assistant.draft.clear();
    ui.assistant.notice = None;
    ui.assistant.follow_end = true;
    vec![
        send(Command::AssistantAsk {
            turn,
            text,
            focus: place.focus.clone(),
            language: ui.language.code().to_string(),
        }),
        Effect::FollowAssistant,
        Effect::Focus(FocusTarget::Composer),
    ]
}

/// "Arrêter": asks the host to stop the turn; "Arrêt en cours…" until it ends it.
pub fn stop(view: &mut AssistantView) -> Vec<Effect> {
    let Some(turn) = view.running else {
        return Vec::new();
    };
    if view.stopping {
        return Vec::new();
    }
    view.stopping = true;
    vec![
        send(Command::AssistantStop { turn }),
        Effect::Focus(FocusTarget::Composer),
    ]
}

/// "Nouvelle conversation": the messages go, the host drops its history (and stops a
/// running turn); the events of the old turns are ignored from now on.
pub fn new_conversation(ui: &mut UiState, view: &mut AssistantView) -> Vec<Effect> {
    view.first_turn = ui.assistant.next_turn;
    view.messages.clear();
    view.running = None;
    view.stopping = false;
    ui.assistant.notice = None;
    ui.assistant.follow_end = true;
    ui.assistant.copied = None;
    vec![
        send(Command::AssistantClear),
        Effect::Focus(FocusTarget::Composer),
    ]
}

/// "Réessayer" of a failed turn: its question goes back to the draft and is sent as a
/// new turn.
pub fn retry(
    ui: &mut UiState,
    view: &mut AssistantView,
    turn: u32,
    place: &AskPlace,
) -> Vec<Effect> {
    let Some(question) = view.question_of(turn) else {
        return Vec::new();
    };
    ui.assistant.draft = question;
    ask(ui, view, place)
}

/// "Supprimer…" of a delete card: exactly the request of the "⋯" menu. The host answers
/// with the confirmation popup, where only the user can press "Supprimer". The card
/// never confirms.
pub fn card_delete(ui: &UiState, object: &ObjectKey) -> Vec<Effect> {
    vec![Effect::Send {
        table: ui.active_table(),
        command: crate::protected::delete_request(object),
    }]
}

/// "Redirection de port…" of a port-forward card: exactly the request of the "⋯" menu,
/// with the ports proposed. The host answers with the usual dialog, where Start is
/// pressed.
pub fn card_forward(
    ui: &UiState,
    object: &ObjectKey,
    remote_port: u16,
    local_port: Option<u16>,
) -> Vec<Effect> {
    vec![Effect::Send {
        table: ui.active_table(),
        command: crate::port_forward::request(object, Some(remote_port), local_port),
    }]
}

/// What a key in the composer does.
#[derive(Debug, Clone, PartialEq)]
pub enum ComposerKey {
    /// The composer used the key (Enter sends, Escape closes): its default is
    /// prevented.
    Used(Vec<Effect>),
    /// The key edits the text (a letter, Shift+Enter, the arrows, Tab, ⌘A…): the
    /// webview does its default and the window does nothing.
    Field,
    /// A window chord (⌘K, ⌘J, ⌘O, ⌘1…): the window handles it.
    Window,
}

/// A key while the composer has the focus. Enter sends (nothing while a turn runs),
/// Shift+Enter is a new line, Escape closes the panel and keeps the draft; the chords
/// of the window still work; every other key types.
pub fn composer_key(
    ui: &mut UiState,
    view: &mut AssistantView,
    input: &KeyInput,
    place: &AskPlace,
) -> ComposerKey {
    if is_window_chord(input) {
        return ComposerKey::Window;
    }
    match input.key {
        KeyName::Enter if !input.shift && !input.alt && !input.command => {
            ComposerKey::Used(ask(ui, view, place))
        }
        KeyName::Escape => ComposerKey::Used(close(ui)),
        _ => ComposerKey::Field,
    }
}

/// Whether a key pressed on a control of the panel other than the composer (a card
/// button, "Copier", "Arrêter", a header button…) is the webview's own: Enter and Space
/// press the button, Tab and ⇧Tab move the focus through the panel. The window keys must
/// not see it (Enter would open the detail of the selected row). Escape (which closes
/// the panel), the chords and every other key go on to the window.
pub fn panel_button_key(ui: &UiState, input: &KeyInput) -> bool {
    if !ui.assistant.open || ui.assistant.focused || input.command || input.alt {
        return false;
    }
    matches!(input.key, KeyName::Enter | KeyName::Tab) || input.is_char(" ")
}

/// The event that ends what an assistant command waits for when no host can receive it
/// (the offline window after too many restarts, a stopped engine): its turn ends failed,
/// or its test does, with `generic.engine_offline`. The UI never waits forever.
pub fn unanswered(command: &Command) -> Option<Event> {
    let code = kd_api::Code::GenericEngineOffline;
    match command {
        Command::AssistantAsk { turn, .. } | Command::AssistantStop { turn } => {
            Some(Event::AssistantTurnEnded {
                turn: *turn,
                end: TurnEnd::Failed {
                    code,
                    params: kd_api::Params::new(),
                },
            })
        }
        Command::AssistantTest => Some(Event::AssistantTested {
            result: TestResult::Failed {
                code,
                params: kd_api::Params::new(),
            },
        }),
        _ => None,
    }
}

/// A context switch: when the old context had a conversation, the panel says it was
/// cleared and names the new context; a notice already shown names the new context.
pub fn context_switched(ui: &mut UiState, had_conversation: bool, context: &str) {
    if had_conversation {
        ui.assistant.notice = Some(ClearedNotice {
            context: context.to_string(),
        });
    } else if let Some(notice) = ui.assistant.notice.as_mut() {
        notice.context = context.to_string();
    }
}

/// The scroll position of the conversation: it follows the end while the bottom is
/// within [`FOLLOW_END_THRESHOLD`].
pub fn scrolled(ui: &mut UiState, top: f64, viewport: f64, height: f64) {
    ui.assistant.follow_end = height - (top + viewport) <= FOLLOW_END_THRESHOLD;
}

// ------------------------------------------------------------------ settings

/// Why the key field is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFieldProblem {
    /// Not one line of visible characters (`assistant.settings.key_invalid`).
    Invalid,
    /// No key saved and none typed (`assistant.settings.key_needed`).
    Needed,
    /// The key store refused (`assistant.settings.keychain_failed`, or its wording for
    /// the store of the system).
    KeychainFailed,
    /// No key store answers on this system (`assistant.settings.no_store`).
    NoStore,
}

impl KeyFieldProblem {
    /// Whether the key was fine and its store was not: the dialog then offers to keep the
    /// key in memory until the app quits.
    pub fn is_of_the_store(self) -> bool {
        matches!(self, Self::KeychainFailed | Self::NoStore)
    }
}

/// The first field of the settings dialog that is empty (it takes the focus).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsField {
    /// The base URL.
    Url,
    /// The model.
    Model,
    /// The key (shown only when no key is saved, or after "Remplacer").
    Key,
}

/// The fields of the settings dialog while it is open. The typed key lives here only:
/// dropped when the dialog closes, never in a command, never logged; its `Debug` form is
/// `[REDACTED]`.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct SettingsDraft {
    /// The base URL typed.
    pub base_url: String,
    /// The model typed.
    pub model: String,
    /// The key typed (while the key field shows).
    pub key: String,
    /// A key is saved in the key store.
    pub key_saved: bool,
    /// A key is kept in memory until the app quits (it is the one in use).
    pub kept_for_run: bool,
    /// "Remplacer" was pressed: the key field shows over a saved key.
    pub replacing: bool,
    /// The base URL was refused at the last save.
    pub url_problem: bool,
    /// The model was refused at the last save.
    pub model_problem: bool,
    /// Why the key was refused at the last save.
    pub key_problem: Option<KeyFieldProblem>,
    /// The key store is working (saving or forgetting the key).
    pub busy: bool,
    /// "Enregistrer et tester" was pressed: the verdict of the host shows.
    pub testing: bool,
}

impl fmt::Debug for SettingsDraft {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SettingsDraft")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("key", &"[REDACTED]")
            .field("key_saved", &self.key_saved)
            .field("kept_for_run", &self.kept_for_run)
            .field("replacing", &self.replacing)
            .field("url_problem", &self.url_problem)
            .field("model_problem", &self.model_problem)
            .field("key_problem", &self.key_problem)
            .field("busy", &self.busy)
            .field("testing", &self.testing)
            .finish()
    }
}

impl SettingsDraft {
    /// The dialog as the preferences set it (no key typed).
    pub fn from_prefs(prefs: &AssistantPrefs) -> SettingsDraft {
        SettingsDraft {
            base_url: prefs.base_url.clone().unwrap_or_default(),
            model: prefs.model.clone().unwrap_or_default(),
            key_saved: prefs.key_saved,
            ..SettingsDraft::default()
        }
    }

    /// The dialog as the preferences set it, with a key kept in memory for this run when
    /// `kept_for_run`.
    pub fn from_prefs_and_run(prefs: &AssistantPrefs, kept_for_run: bool) -> SettingsDraft {
        SettingsDraft {
            kept_for_run,
            ..SettingsDraft::from_prefs(prefs)
        }
    }

    /// Whether the assistant has a key: saved, or kept in memory for this run.
    pub fn has_key(&self) -> bool {
        self.key_saved || self.kept_for_run
    }

    /// Whether the key field shows: no key, or "Remplacer" pressed.
    pub fn key_field_shown(&self) -> bool {
        !self.has_key() || self.replacing
    }

    /// Whether the dialog offers to keep the typed key in memory: its store failed to
    /// save it.
    pub fn offers_memory(&self) -> bool {
        self.key_field_shown()
            && !self.key.trim().is_empty()
            && self
                .key_problem
                .is_some_and(KeyFieldProblem::is_of_the_store)
    }

    /// The first empty field, which takes the focus when the dialog opens.
    pub fn first_empty_field(&self) -> Option<SettingsField> {
        if self.base_url.trim().is_empty() {
            Some(SettingsField::Url)
        } else if self.model.trim().is_empty() {
            Some(SettingsField::Model)
        } else if self.key_field_shown() && self.key.trim().is_empty() {
            Some(SettingsField::Key)
        } else {
            None
        }
    }
}

/// What a valid save writes: the preferences, and a typed key to save first.
#[derive(Debug, Clone)]
pub struct SavePlan {
    /// The preferences to write once the key is saved (`key_saved: true`, unless the key
    /// in use is only kept in memory).
    pub prefs: AssistantPrefs,
    /// The key typed, to save in the key store first.
    pub key: Option<ApiKey>,
}

/// Checks the three fields for "Enregistrer": the problems show under their field, and
/// a valid dialog gives what to save. An empty key field over a saved key keeps it.
pub fn check_settings(draft: &mut SettingsDraft) -> Option<SavePlan> {
    let base_url = check_base_url(&draft.base_url).ok();
    let model = check_model(&draft.model).ok();
    draft.url_problem = base_url.is_none();
    draft.model_problem = model.is_none();
    let typed = draft.key_field_shown() && !draft.key.trim().is_empty();
    let key = if typed {
        match ApiKey::new(&draft.key) {
            Ok(key) => {
                draft.key_problem = None;
                Some(key)
            }
            Err(_) => {
                draft.key_problem = Some(KeyFieldProblem::Invalid);
                None
            }
        }
    } else {
        draft.key_problem = (!draft.has_key()).then_some(KeyFieldProblem::Needed);
        None
    };
    if draft.key_problem.is_some() {
        return None;
    }
    let (base_url, model) = (base_url?, model?);
    Some(SavePlan {
        prefs: AssistantPrefs {
            base_url: Some(base_url),
            model: Some(model),
            key_saved: draft.key_saved || key.is_some(),
        },
        key,
    })
}

#[cfg(test)]
mod tests {
    use kd_api::assistant::{ToolCallId, TurnEnd};
    use kd_api::{Code, Kind, Params};

    use super::*;
    use crate::state::Region;

    fn turn(number: u32) -> AssistantTurn {
        AssistantTurn(number)
    }

    fn pod() -> ObjectKey {
        ObjectKey::namespaced(Kind::Pod, "payments", "api-7d9f")
    }

    /// The commands of a list of effects.
    fn commands(effects: &[Effect]) -> Vec<Command> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send { command, .. } => Some(command.clone()),
                _ => None,
            })
            .collect()
    }

    /// B2: a card's button returns exactly the request the "⋯" menu sends, nothing
    /// else: no confirmation, no second command.
    #[test]
    fn a_card_sends_only_the_request() {
        // No code of the assistant confirms anything: the confirmation is the user's
        // press on the popup's action button (`crate::ui::protected`).
        let confirm = concat!("Confirm", "ProtectedAction");
        let confirm_forward = concat!("Confirm", "PortForward");
        let press = concat!("press", "_action");
        for (file, source) in [
            ("assistant.rs", include_str!("assistant.rs")),
            ("ui/assistant.rs", include_str!("ui/assistant.rs")),
            (
                "ui/assistant_settings.rs",
                include_str!("ui/assistant_settings.rs"),
            ),
            ("assistant_text.rs", include_str!("assistant_text.rs")),
        ] {
            assert!(!source.contains(confirm), "{file} confirms");
            assert!(!source.contains(confirm_forward), "{file} confirms");
            assert!(!source.contains(press), "{file} presses");
        }
        let ui = UiState::default();
        let table = ui.active_table();
        assert_eq!(
            card_delete(&ui, &pod()),
            vec![Effect::Send {
                table,
                command: Command::RequestProtectedAction {
                    action: kd_api::ProtectedAction::Delete { object: pod() },
                },
            }]
        );
        assert_eq!(
            card_forward(&ui, &pod(), 8080, None),
            vec![Effect::Send {
                table,
                command: Command::RequestPortForward {
                    object: pod(),
                    remote_port: Some(8080),
                    local_port: None,
                },
            }]
        );
    }

    /// B3: the keys of the composer. Enter sends the question once (turn 0) and clears
    /// the draft; Shift+Enter types; Enter while a turn runs sends nothing; Escape
    /// closes the panel and keeps the draft; ⌘J goes to the window, which toggles the
    /// panel; `j` in the composer moves no row.
    #[test]
    fn composer_keys() {
        let place = AskPlace {
            no_context: false,
            focus: Some(pod()),
        };
        let mut ui = UiState::default();
        let mut view = AssistantView::default();
        let _ = open(&mut ui);
        ui.assistant.focused = true;
        ui.assistant.draft = "Pourquoi ?".to_string();

        let shift_enter = KeyInput {
            shift: true,
            ..KeyInput::plain(KeyName::Enter)
        };
        assert_eq!(
            composer_key(&mut ui, &mut view, &shift_enter, &place),
            ComposerKey::Field
        );
        assert_eq!(ui.assistant.draft, "Pourquoi ?");

        let ComposerKey::Used(effects) =
            composer_key(&mut ui, &mut view, &KeyInput::plain(KeyName::Enter), &place)
        else {
            panic!("Enter is the composer's");
        };
        assert_eq!(
            commands(&effects),
            vec![Command::AssistantAsk {
                turn: turn(0),
                text: "Pourquoi ?".to_string(),
                focus: Some(pod()),
                language: ui.language.code().to_string(),
            }]
        );
        assert!(ui.assistant.draft.is_empty());
        assert_eq!(view.running, Some(turn(0)));
        assert_eq!(ui.assistant.next_turn, 1);

        // A turn runs: Enter sends nothing (and types no new line).
        ui.assistant.draft = "Et maintenant ?".to_string();
        assert_eq!(
            composer_key(&mut ui, &mut view, &KeyInput::plain(KeyName::Enter), &place),
            ComposerKey::Used(Vec::new())
        );
        assert_eq!(ui.assistant.draft, "Et maintenant ?");

        // `j` types: the window does not see it, no row moves.
        let rows_before = ui.pods.clone();
        assert_eq!(
            composer_key(&mut ui, &mut view, &KeyInput::char("j"), &place),
            ComposerKey::Field
        );
        assert_eq!(ui.pods, rows_before);

        // Escape closes the panel; the draft stays.
        ui.focus = Region::Table;
        let ComposerKey::Used(effects) = composer_key(
            &mut ui,
            &mut view,
            &KeyInput::plain(KeyName::Escape),
            &place,
        ) else {
            panic!("Escape is the composer's");
        };
        assert!(!ui.assistant.open && !ui.assistant.focused);
        assert_eq!(ui.assistant.draft, "Et maintenant ?");
        assert_eq!(effects, vec![Effect::Focus(FocusTarget::Table)]);

        // ⌘J is a window chord, and toggles the panel.
        let command_j = KeyInput {
            command: true,
            ..KeyInput::char("j")
        };
        assert_eq!(
            composer_key(&mut ui, &mut view, &command_j, &place),
            ComposerKey::Window
        );
        assert_eq!(toggle(&mut ui), vec![Effect::Focus(FocusTarget::Composer)]);
        assert!(ui.assistant.open);

        // A button of the panel has the focus (a card's "Supprimer…", "Arrêter"): Enter
        // and Space press it and Tab moves on, in the webview. The window never sees
        // them, so Enter opens no detail of the selected row and sends nothing; Escape
        // and the chords stay the window's.
        ui.assistant.focused = false;
        let shift_tab = KeyInput {
            shift: true,
            ..KeyInput::plain(KeyName::Tab)
        };
        for key in [
            KeyInput::plain(KeyName::Enter),
            KeyInput::char(" "),
            KeyInput::plain(KeyName::Tab),
            shift_tab,
        ] {
            assert!(panel_button_key(&ui, &key), "{key:?}");
        }
        assert!(!panel_button_key(&ui, &KeyInput::plain(KeyName::Escape)));
        assert!(!panel_button_key(&ui, &command_j));
        assert!(!panel_button_key(&ui, &KeyInput::char("j")));
        // In the composer, Enter is the composer's (it sends).
        ui.assistant.focused = true;
        assert!(!panel_button_key(&ui, &KeyInput::plain(KeyName::Enter)));
        ui.assistant.focused = false;

        let _ = toggle(&mut ui);
        assert!(!ui.assistant.open);
        assert!(!panel_button_key(&ui, &KeyInput::plain(KeyName::Enter)));
    }

    /// No host can answer (the offline window, a stopped engine): the question and the
    /// test end at once; a context switch names the new context in the notice.
    #[test]
    fn nothing_waits_without_a_host_and_the_notice_follows_the_context() {
        let mut ui = UiState::default();
        let mut view = AssistantView::default();
        ui.assistant.draft = "Pourquoi ?".to_string();
        let effects = ask(&mut ui, &mut view, &AskPlace::default());
        for command in commands(&effects) {
            if let Some(event) = unanswered(&command) {
                view.apply(event);
            }
        }
        assert_eq!(view.running, None);
        assert!(matches!(
            view.messages.last().map(|message| &message.body),
            Some(MessageBody::End(TurnEnd::Failed {
                code: kd_api::Code::GenericEngineOffline,
                ..
            }))
        ));
        let Some(tested) = unanswered(&Command::AssistantTest) else {
            panic!("the test waits for an answer");
        };
        view.apply(tested);
        assert!(matches!(view.tested, Some(TestResult::Failed { .. })));
        assert_eq!(unanswered(&Command::AssistantClear), None);

        context_switched(&mut ui, true, "staging");
        context_switched(&mut ui, false, "prod-eu");
        assert_eq!(
            ui.assistant.notice,
            Some(ClearedNotice {
                context: "prod-eu".to_string()
            })
        );
    }

    /// "Envoyer" and "Arrêter" go away with the state they were for, "Réessayer" is dimmed:
    /// the field has the keyboard after a click on one of them.
    #[test]
    fn the_field_has_the_keyboard_after_a_button_of_the_turn() {
        let mut ui = UiState::default();
        let mut view = AssistantView::default();
        let field = Effect::Focus(FocusTarget::Composer);
        ui.assistant.draft = "Pourquoi ?".to_string();
        assert!(ask(&mut ui, &mut view, &AskPlace::default()).contains(&field));
        assert!(stop(&mut view).contains(&field));
        view.apply(Event::AssistantTurnEnded {
            turn: turn(0),
            end: TurnEnd::Failed {
                code: Code::AssistantUnauthorized,
                params: Params::new(),
            },
        });
        assert!(retry(&mut ui, &mut view, 0, &AskPlace::default()).contains(&field));
    }

    /// The events of a turn build its messages in order: the text grows by round, a
    /// read is replaced in place, a turn that only answered adds no end note; the
    /// events of a cleared conversation are ignored.
    #[test]
    fn the_events_build_the_conversation() {
        let mut ui = UiState::default();
        let mut view = AssistantView::default();
        ui.assistant.draft = "Pourquoi ?".to_string();
        let _ = ask(&mut ui, &mut view, &AskPlace::default());
        let read = ToolRead::Issues;
        view.apply(Event::AssistantStarted {
            turn: turn(0),
            hidden: 1,
        });
        view.apply(Event::AssistantTool {
            turn: turn(0),
            call: ToolCallId(0),
            read: read.clone(),
            state: ToolState::Running,
        });
        view.apply(Event::AssistantText {
            turn: turn(0),
            round: 1,
            text: "Le Pod".to_string(),
        });
        view.apply(Event::AssistantText {
            turn: turn(0),
            round: 1,
            text: " redémarre.".to_string(),
        });
        view.apply(Event::AssistantTool {
            turn: turn(0),
            call: ToolCallId(0),
            read: read.clone(),
            state: ToolState::Done {
                chars: 10,
                hidden: 0,
            },
        });
        view.apply(Event::AssistantTurnEnded {
            turn: turn(0),
            end: TurnEnd::Done,
        });
        let keys: Vec<String> = view.messages.iter().map(|m| m.key.to_string()).collect();
        assert_eq!(keys, ["user-0", "tool-0-0", "text-0-1"]);
        assert_eq!(
            view.messages[0].body,
            MessageBody::User {
                text: "Pourquoi ?".to_string(),
                hidden: 1
            }
        );
        assert_eq!(
            view.messages[2].body,
            MessageBody::Text {
                text: "Le Pod redémarre.".to_string()
            }
        );
        assert_eq!(view.running, None);

        // A failed turn ends with its note; Retry sends its question again.
        ui.assistant.draft = "Encore ?".to_string();
        let _ = ask(&mut ui, &mut view, &AskPlace::default());
        let failed = TurnEnd::Failed {
            code: Code::AssistantUnauthorized,
            params: Params::new(),
        };
        view.apply(Event::AssistantTurnEnded {
            turn: turn(1),
            end: failed.clone(),
        });
        assert_eq!(
            view.messages.last().map(|m| m.key),
            Some(MessageKey::End(1))
        );
        let effects = retry(&mut ui, &mut view, 1, &AskPlace::default());
        assert!(matches!(
            commands(&effects).as_slice(),
            [Command::AssistantAsk { turn: AssistantTurn(2), text, .. }] if text == "Encore ?"
        ));

        // New conversation: everything goes, the late events of turn 2 are ignored.
        let effects = new_conversation(&mut ui, &mut view);
        assert_eq!(commands(&effects), vec![Command::AssistantClear]);
        view.apply(Event::AssistantTurnEnded {
            turn: turn(2),
            end: TurnEnd::Stopped,
        });
        assert!(view.messages.is_empty() && view.running.is_none());
    }

    /// The settings are checked before anything is saved; the typed key never shows
    /// in the `Debug` form of the dialog.
    #[test]
    fn the_settings_dialog_checks_its_fields_and_hides_the_key() {
        let mut draft = SettingsDraft::from_prefs(&AssistantPrefs::default());
        assert_eq!(draft.first_empty_field(), Some(SettingsField::Url));
        draft.base_url = "http://llm.example/v1".to_string();
        draft.model = "deepseek-chat".to_string();
        assert!(check_settings(&mut draft).is_none());
        assert!(draft.url_problem && !draft.model_problem);
        assert_eq!(draft.key_problem, Some(KeyFieldProblem::Needed));

        draft.base_url = "https://llm.example.internal/v1/".to_string();
        draft.key = "kd-witness-llm-key".to_string();
        let plan = check_settings(&mut draft).expect("valid");
        assert_eq!(
            plan.prefs,
            AssistantPrefs {
                base_url: Some("https://llm.example.internal/v1".to_string()),
                model: Some("deepseek-chat".to_string()),
                key_saved: true,
            }
        );
        assert!(plan.key.is_some());
        let shown = format!("{draft:?} {plan:?}");
        assert!(!shown.contains("kd-witness-llm-key"), "{shown}");
        assert!(shown.contains("[REDACTED]"));

        // A saved key, nothing typed: kept.
        let mut saved = SettingsDraft {
            key_saved: true,
            ..draft.clone()
        };
        saved.key.clear();
        let plan = check_settings(&mut saved).expect("valid");
        assert!(plan.key.is_none() && plan.prefs.key_saved);
        // A key with a space is refused.
        draft.key = "two words".to_string();
        assert!(check_settings(&mut draft).is_none());
        assert_eq!(draft.key_problem, Some(KeyFieldProblem::Invalid));
    }

    /// A key kept in memory counts as a key, but it is never said to be saved: the next
    /// launch must ask for it again.
    #[test]
    fn a_key_kept_in_memory_is_never_said_to_be_saved() {
        let prefs = AssistantPrefs {
            base_url: Some("https://llm.example.internal/v1".to_string()),
            model: Some("deepseek-chat".to_string()),
            key_saved: false,
        };
        let mut draft = SettingsDraft::from_prefs_and_run(&prefs, true);
        assert!(draft.has_key() && !draft.key_field_shown());
        assert_eq!(draft.first_empty_field(), None);
        let plan = check_settings(&mut draft).expect("valid");
        assert!(plan.key.is_none() && !plan.prefs.key_saved);
        // A key typed over it goes to the store of the system first.
        draft.replacing = true;
        draft.key = "kd-witness-llm-key".to_string();
        let plan = check_settings(&mut draft).expect("valid");
        assert!(plan.key.is_some() && plan.prefs.key_saved);
    }

    /// The memory is offered only when the store failed to save a typed key.
    #[test]
    fn the_memory_is_offered_only_when_the_store_failed() {
        let mut draft = SettingsDraft {
            key: "kd-witness-llm-key".to_string(),
            ..SettingsDraft::default()
        };
        for (problem, offered) in [
            (None, false),
            (Some(KeyFieldProblem::Invalid), false),
            (Some(KeyFieldProblem::Needed), false),
            (Some(KeyFieldProblem::KeychainFailed), true),
            (Some(KeyFieldProblem::NoStore), true),
        ] {
            draft.key_problem = problem;
            assert_eq!(draft.offers_memory(), offered, "{problem:?}");
        }
        // "Oublier" failed over a saved key: nothing was typed, nothing is offered.
        let saved = SettingsDraft {
            key_saved: true,
            key_problem: Some(KeyFieldProblem::KeychainFailed),
            ..SettingsDraft::default()
        };
        assert!(!saved.offers_memory());
    }
}
