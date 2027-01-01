//! The panel of the shells, at the bottom of the main panel: one tab per shell the app has
//! open in a container ([`kd_shell::pod_shell`]), whatever the screen above it.
//!
//! What it knows is here, without anything drawn: the tabs, the one shown, folded or not,
//! enlarged or not, and who has the keyboard. The keys of a terminal are in [`typing`], the
//! part of it on screen in [`screen`]. [`crate::ui`] draws it.
//!
//! The keyboard belongs to the program while its terminal has the focus: no key of the app
//! acts, but two that no program can receive the same way. ⇧Esc gives the focus back to the
//! list, ⌘5 (Ctrl+5 outside macOS) goes to the next shell. From the rest of the window ⌘5
//! enters the terminal.
//!
//! No text of a terminal is ever in this state: it is copied at each change, compared and
//! printed by the tests.

use kd_api::pod_shell::{ShellEnd, ShellId, ShellState, ShellSummary};
use kd_catalog::{Catalog, pod_shell::keys as texts};

use crate::keys::{Effect, FocusTarget, KeyInput};
use crate::state::UiState;
use crate::text::display_safe;

pub mod screen;
pub mod typing;

/// The digit of the shortcut that enters the terminal, with ⌘ (Ctrl outside macOS).
pub const DIGIT: u8 = 5;

/// What the UI knows of the panel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShellPanelUi {
    /// The shells, in the order of their tabs, as the host last listed them.
    pub tabs: Vec<ShellSummary>,
    /// The one shown.
    pub active: Option<ShellId>,
    /// Only the line of the tabs is shown.
    pub folded: bool,
    /// The panel takes the place of the screen above it.
    pub tall: bool,
    /// The terminal has the keyboard: its keys are the ones of the program.
    pub focused: bool,
    /// "Quit?" is asked.
    pub quitting: Option<QuitAsked>,
    /// The last shell opened that this state has seen.
    newest: ShellId,
}

/// "Quit?" while a shell runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuitAsked {
    /// The terminal had the keyboard: it gets it back if the app stays.
    pub from_terminal: bool,
    /// "Quit" was clicked: the app waits for `helm` to stop, then goes.
    pub leaves: bool,
}

impl ShellPanelUi {
    /// The shell shown.
    pub fn shown(&self) -> Option<&ShellSummary> {
        let active = self.active?;
        self.tabs.iter().find(|tab| tab.id == active)
    }

    /// How many run.
    pub fn running(&self) -> usize {
        self.tabs.iter().filter(|tab| tab.runs()).count()
    }

    /// Whether the terminal is drawn.
    pub fn open(&self) -> bool {
        !self.folded && self.shown().is_some()
    }

    /// Whether the panel hides the screen above it.
    pub fn covers(&self) -> bool {
        self.tall && self.open()
    }

    /// What stays after a switch of context: every shell belonged to the one that was left.
    pub fn for_new_context(&self) -> ShellPanelUi {
        ShellPanelUi {
            newest: self.newest,
            ..ShellPanelUi::default()
        }
    }
}

/// Takes the shells the host has now. A new one is shown and takes the keyboard: the user
/// just asked for it.
pub fn take_list(ui: &mut UiState, tabs: Vec<ShellSummary>) -> Vec<Effect> {
    let mut effects = crate::debug_shell::remember(ui, &tabs);
    effects.extend(place_tabs(ui, tabs));
    effects
}

/// Puts `tabs` in the panel, and chooses the one shown.
fn place_tabs(ui: &mut UiState, tabs: Vec<ShellSummary>) -> Vec<Effect> {
    if ui.shells.tabs == tabs {
        return Vec::new();
    }
    let position = |tabs: &[ShellSummary], id| tabs.iter().position(|tab| tab.id == id);
    let before = ui
        .shells
        .active
        .and_then(|id| position(&ui.shells.tabs, id));
    let opened = tabs
        .iter()
        .map(|tab| tab.id)
        .max()
        .filter(|newest| *newest > ui.shells.newest);
    ui.shells.tabs = tabs;
    if let Some(id) = opened {
        ui.shells.newest = id;
        return show(ui, id);
    }
    if ui.shells.shown().is_some() {
        return Vec::new();
    }
    // The tab shown is gone: the one that took its place, or the last one.
    let next = before.map_or(0, |index| index.min(ui.shells.tabs.len().saturating_sub(1)));
    match ui.shells.tabs.get(next).map(|tab| tab.id) {
        Some(id) if ui.shells.focused => show(ui, id),
        Some(id) => {
            ui.shells.active = Some(id);
            Vec::new()
        }
        None => {
            let effects = if ui.shells.focused {
                leave(ui)
            } else {
                Vec::new()
            };
            ui.shells = ui.shells.for_new_context();
            effects
        }
    }
}

/// Shows the shell `id` and gives it the keyboard.
pub fn show(ui: &mut UiState, id: ShellId) -> Vec<Effect> {
    if !ui.shells.tabs.iter().any(|tab| tab.id == id) {
        return Vec::new();
    }
    ui.shells.active = Some(id);
    ui.shells.folded = false;
    ui.shells.focused = true;
    vec![Effect::Focus(FocusTarget::Shell)]
}

/// ⌘5: the terminal takes the keyboard; the next one when it has it already. `None`
/// without a shell.
pub fn enter(ui: &mut UiState) -> Option<Vec<Effect>> {
    let tabs = &ui.shells.tabs;
    let shown = ui
        .shells
        .active
        .and_then(|id| tabs.iter().position(|tab| tab.id == id))
        .unwrap_or(0);
    let step = usize::from(ui.shells.focused);
    let next = tabs.get((shown + step) % tabs.len().max(1))?.id;
    Some(show(ui, next))
}

/// Whether `input` is the shortcut of [`enter`].
pub fn enters(input: &KeyInput) -> bool {
    input.command && !input.alt && !input.shift && input.digit == Some(DIGIT)
}

/// ⇧Esc: the keyboard goes back to the region it came from. An enlarged panel takes its
/// place again: that region would be hidden behind it.
pub fn leave(ui: &mut UiState) -> Vec<Effect> {
    ui.shells.focused = false;
    ui.shells.tall = false;
    vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
}

/// Where the keyboard goes once a popup is closed: to the terminal of a shell that opened under
/// it, else to the region it came from. The host lists a shell before it closes the popup that
/// asked for it, and a terminal under a popup is inert: the focus it was given then is lost.
pub fn under_popup(ui: &UiState) -> FocusTarget {
    if ui.shells.focused {
        FocusTarget::Shell
    } else {
        FocusTarget::of_region(ui.focus)
    }
}

/// "Fold" and "Unfold".
pub fn toggle_fold(ui: &mut UiState) -> Vec<Effect> {
    if ui.shells.folded {
        return match ui.shells.active {
            Some(id) => show(ui, id),
            None => Vec::new(),
        };
    }
    ui.shells.folded = true;
    if ui.shells.focused {
        leave(ui)
    } else {
        ui.shells.tall = false;
        Vec::new()
    }
}

/// "Enlarge" and "Reduce": the keyboard stays in the terminal, or goes there.
pub fn toggle_tall(ui: &mut UiState) -> Vec<Effect> {
    let tall = !ui.shells.tall;
    let Some(id) = ui.shells.active else {
        return Vec::new();
    };
    let effects = show(ui, id);
    ui.shells.tall = tall;
    effects
}

/// The arrows on the tabs: the shell beside the one shown, without giving it the keyboard.
pub fn step_tab(ui: &mut UiState, forward: bool) {
    let count = ui.shells.tabs.len();
    let shown = ui
        .shells
        .active
        .and_then(|id| ui.shells.tabs.iter().position(|tab| tab.id == id));
    let Some(shown) = shown else {
        return;
    };
    let next = if forward {
        (shown + 1) % count
    } else {
        (shown + count - 1) % count
    };
    ui.shells.active = ui.shells.tabs.get(next).map(|tab| tab.id);
}

/// Quitting, or closing the window: asks first when a shell runs. Returns whether the app
/// may go now.
pub fn ask_quit(ui: &mut UiState, running: usize) -> bool {
    if running == 0 {
        return true;
    }
    if ui.shells.quitting.is_none() {
        ui.shells.quitting = Some(QuitAsked {
            from_terminal: ui.shells.focused,
            leaves: false,
        });
        ui.shells.focused = false;
    }
    false
}

/// "Stay": nothing closes, and the keyboard goes back where it was.
pub fn stay(ui: &mut UiState) -> Vec<Effect> {
    let Some(asked) = ui.shells.quitting.take() else {
        return Vec::new();
    };
    match ui.shells.active {
        Some(id) if asked.from_terminal => show(ui, id),
        _ => vec![Effect::Focus(FocusTarget::of_region(ui.focus))],
    }
}

/// The name of a tab: the Pod and the container.
pub fn tab_name(tab: &ShellSummary) -> String {
    format!("{} · {}", display_safe(&tab.pod.name), tab_container(tab))
}

/// The container in the name of a tab. A debug container has a name nobody chose: the one it is
/// beside says more.
pub fn tab_container(tab: &ShellSummary) -> String {
    match &tab.debug {
        Some(debug) => format!("{} · debug", display_safe(&debug.target)),
        None => display_safe(&tab.container).into_owned(),
    }
}

/// The shells that run, for a question that would close them: "api-0 · app, worker-2 · sh",
/// three at most, then how many more. `None` when none runs.
pub fn closing_note(catalog: &Catalog, panel: &ShellPanelUi) -> Option<String> {
    /// How many are named.
    const NAMED: usize = 3;
    let names: Vec<String> = panel
        .tabs
        .iter()
        .filter(|tab| tab.runs())
        .map(tab_name)
        .collect();
    if names.is_empty() {
        return None;
    }
    let mut list = names[..names.len().min(NAMED)].join(", ");
    if let Some(more) = names.len().checked_sub(NAMED).filter(|more| *more > 0) {
        list.push(' ');
        list.push_str(&catalog.text_with(texts::MORE, &[("count", &more.to_string())]));
    }
    Some(if names.len() == 1 {
        catalog.text_with(texts::CLOSES_ONE, &[("shell", &list)])
    } else {
        catalog.text_with(
            texts::CLOSES_MANY,
            &[("count", &names.len().to_string()), ("shells", &list)],
        )
    })
}

/// How the mark of a tab looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The connection is being made: a ring.
    Waiting,
    /// The program runs.
    Runs,
    /// It ended as it should.
    Over,
    /// It ended for a reason to read.
    Failed,
}

impl Mark {
    /// The mark of `state`.
    pub fn of(state: &ShellState) -> Mark {
        match state {
            ShellState::Starting(_) | ShellState::Connecting => Mark::Waiting,
            ShellState::Open => Mark::Runs,
            ShellState::Ended(ShellEnd::Exited { .. }) => Mark::Over,
            ShellState::Ended(_) => Mark::Failed,
        }
    }

    /// Its class.
    pub fn class(self) -> &'static str {
        match self {
            Mark::Waiting => "sh-mark waiting",
            Mark::Runs => "sh-mark runs",
            Mark::Over => "sh-mark over",
            Mark::Failed => "sh-mark failed",
        }
    }
}

/// What a shell that ended says, under its last screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndLine {
    /// One sentence.
    pub text: String,
    /// What the cluster answered, as it said it.
    pub detail: Option<String>,
    /// The command that checks the right the account lacks.
    pub command: Option<String>,
    /// Why it ended is something to read, not the end the user asked for.
    pub failed: bool,
}

/// The line of the end of `tab`; `None` while it runs.
pub fn end_line(catalog: &Catalog, tab: &ShellSummary) -> Option<EndLine> {
    let ShellState::Ended(end) = &tab.state else {
        return None;
    };
    let container = display_safe(&tab.container).into_owned();
    let program = display_safe(&tab.program).into_owned();
    let said = |message: &str| {
        let message = display_safe(message).into_owned();
        (!message.is_empty()).then_some(message)
    };
    let mut command = None;
    let (text, detail) = match end {
        ShellEnd::Exited { code: 0 } => (catalog.text(texts::END_EXITED), None),
        ShellEnd::Exited { code } => (
            catalog.text_with(texts::END_EXITED_CODE, &[("code", &code.to_string())]),
            None,
        ),
        ShellEnd::Killed => (
            catalog.text_with(texts::END_KILLED, &[("container", &container)]),
            None,
        ),
        ShellEnd::ConnectionLost if tab.debug.as_ref().is_some_and(|debug| debug.ours) => {
            (catalog.text(kd_catalog::debug_shell::keys::END_LOST), None)
        }
        ShellEnd::ConnectionLost => (catalog.text(texts::END_LOST), None),
        ShellEnd::NoProgram => (
            catalog.text_with(texts::END_NO_PROGRAM, &[("program", &program)]),
            None,
        ),
        ShellEnd::Forbidden { message } => (catalog.text(texts::END_FORBIDDEN), said(message)),
        ShellEnd::NotRunning => (
            catalog.text_with(texts::END_NOT_RUNNING, &[("container", &container)]),
            None,
        ),
        ShellEnd::Unreachable => (catalog.text(texts::END_UNREACHABLE), None),
        ShellEnd::Refused { message } => (catalog.text(texts::END_REFUSED), said(message)),
        ShellEnd::Failed { status, message } => {
            let text = match status {
                Some(status) => {
                    let status = status.to_string();
                    catalog.text_with(texts::END_FAILED_STATUS, &[("status", &status)])
                }
                None => catalog.text(texts::END_FAILED),
            };
            (text, said(message))
        }
        ShellEnd::Debug(end) => {
            let said = crate::debug_shell::end_said(catalog, end);
            command = said.command;
            (said.text, said.detail)
        }
    };
    Some(EndLine {
        text,
        detail,
        command,
        failed: Mark::of(&tab.state) == Mark::Failed,
    })
}

#[cfg(test)]
pub(crate) mod tests;
