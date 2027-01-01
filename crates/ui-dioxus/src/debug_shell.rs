//! The debug shell in the UI, without drawing (rules T7 to T12 of `docs/behaviour.md`): what
//! the popup of a debug container asks and sends, what its tab says while the container starts,
//! why there is none, and what to try then.
//!
//! The popup is the one of an exec ([`crate::protected`]) with its own keys ([`key`]): a field
//! for the image, and two forms. When a debug container of the Pod runs already it opens a shell
//! there ([`Stage::Enter`]); "Add another one" turns it into the other form ([`add_another`]),
//! whose button starts its guard again, since it does something else now.
//!
//! [`crate::ui`] draws it.

use kd_api::Command;
use kd_api::debug_shell::{
    DEFAULT_IMAGE, DebugChoice, DebugContainer, DebugEnd, DebugFacts, DebugRead, DebugStep,
    START_MINUTES, is_image_name,
};
use kd_api::detail::{ContainerRole, ContainerStateView, ContainerView};
use kd_api::pod_shell::{ShellEnd, ShellState, ShellSummary};
use kd_api::protected::{ConfirmationRequest, ExecShellChoice};
use kd_catalog::debug_shell::keys as texts;
use kd_catalog::{Catalog, pod_shell::keys as shell_texts};

use crate::keys::{Effect, KeyInput, KeyName};
use crate::protected::{
    ConfirmButton, ConfirmPopup, ProtectedData, ProtectedKey, action_guarded, next_stop, take_press,
};
use crate::state::UiState;
use crate::text::display_safe;

/// What the user changed in the popup.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DebugAsk {
    /// The text of the field; `None` until it is typed in.
    pub image: Option<String>,
    /// "Add another one" was pressed.
    pub another: bool,
}

/// Which form the popup of a debug container has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The Pod is being read.
    Reading,
    /// It cannot take one: the popup says why, and can only be closed.
    Refused,
    /// One runs already: the button opens a shell in it.
    Enter,
    /// The button adds one, with the image of the field.
    Add,
}

/// What `request` says of the debug container the app adds. `None` for every other popup.
pub fn facts(request: &ConfirmationRequest) -> Option<&DebugFacts> {
    let exec = request.exec.as_ref().filter(|exec| exec.in_app())?;
    exec.debug.as_ref()
}

/// The form of the popup of `request`. `None` when it is not one of a debug container.
pub fn stage(request: &ConfirmationRequest, popup: &ConfirmPopup) -> Option<Stage> {
    Some(match &facts(request)?.pod {
        DebugRead::Waiting => Stage::Reading,
        DebugRead::Refused(_) => Stage::Refused,
        DebugRead::Ready(pod) if !pod.running.is_empty() && !popup.debug.another => Stage::Enter,
        DebugRead::Ready(_) => Stage::Add,
    })
}

/// What a new popup starts with: `retry`, the image that failed, when it is one of a debug
/// container.
pub(crate) fn first_ask(retry: Option<String>, data: &ProtectedData) -> DebugAsk {
    let debug = data.confirmation.as_deref().and_then(facts).is_some();
    DebugAsk {
        image: retry.filter(|_| debug),
        another: false,
    }
}

/// The image in the field: what was typed, else the last one that started, else the default.
pub fn image(ui: &UiState) -> &str {
    let typed = ui.protected.popup.debug.image.as_deref();
    typed.or(ui.debug_image.as_deref()).unwrap_or(DEFAULT_IMAGE)
}

/// What the button of the popup sends. `None` while it can send nothing: the Pod is being read
/// or refuses, or the field holds something else than an image.
pub fn choice(ui: &UiState, request: &ConfirmationRequest) -> Option<DebugChoice> {
    match stage(request, &ui.protected.popup)? {
        Stage::Reading | Stage::Refused => None,
        Stage::Enter => entered(request).map(|running| DebugChoice::Enter {
            container: running.name.clone(),
        }),
        // A pasted name often brings a space or the end of its line.
        Stage::Add => Some(image(ui).trim())
            .filter(|image| is_image_name(image))
            .map(|image| DebugChoice::Add {
                image: image.to_string(),
            }),
    }
}

/// Whether the action button of the popup on screen can take the focus: the field of a debug
/// container holds an image. Always for the other popups.
pub fn can_press(ui: &UiState, data: &ProtectedData) -> bool {
    data.confirmation
        .as_deref()
        .is_none_or(|request| facts(request).is_none() || choice(ui, request).is_some())
}

/// The debug container the popup proposes to enter: the last one added.
pub fn entered(request: &ConfirmationRequest) -> Option<&DebugContainer> {
    facts(request)?.ready()?.running.last()
}

/// The command of the action button, with the rules of [`crate::protected::press_action`].
pub fn press(ui: &mut UiState, data: &ProtectedData) -> Option<Command> {
    let choice = choice(ui, data.confirmation.as_deref()?)?;
    let request = take_press(ui, data)?;
    Some(Command::OpenDebugShell { request, choice })
}

/// "Add another one": the same popup, for a new container. Nothing is sent.
pub fn add_another(ui: &mut UiState, data: &ProtectedData) {
    let Some(request) = data.confirmation.as_deref() else {
        return;
    };
    let popup = &ui.protected.popup;
    if stage(request, popup) != Some(Stage::Enter) || popup.sent || action_guarded(ui, data) {
        return;
    }
    let now = ui.clock.now();
    let popup = &mut ui.protected.popup;
    popup.debug.another = true;
    popup.opened_at = Some(now);
    popup.focus = Some(ConfirmButton::Cancel);
}

/// The key `input`, but Escape, in the popup at `stage`; `focus` is what has the focus.
///
/// Enter never confirms from the field: it goes to the button first.
pub fn key(stage: Stage, focus: Option<ConfirmButton>, input: &KeyInput) -> ProtectedKey {
    use ConfirmButton::{Action, Another, Cancel, Image};
    let stops: &[ConfirmButton] = match stage {
        Stage::Reading | Stage::Refused => &[Cancel],
        Stage::Enter => &[Cancel, Another, Action],
        Stage::Add => &[Image, Cancel, Action],
    };
    match (&input.key, focus) {
        (KeyName::Enter | KeyName::Tab, _) if input.repeat => ProtectedKey::Hold,
        (KeyName::Enter, Some(Cancel)) => ProtectedKey::Cancel,
        // A refusal has a command to copy: its button and its text are the webview's.
        (KeyName::Enter | KeyName::Tab, _) if stage == Stage::Refused => ProtectedKey::Pass,
        (KeyName::Char(text), _) if stage == Stage::Refused && input.command && text == "c" => {
            ProtectedKey::Pass
        }
        (KeyName::Enter, Some(Action)) => ProtectedKey::Press,
        (KeyName::Enter, Some(Another)) => ProtectedKey::PressAnother,
        (KeyName::Enter, Some(Image)) => ProtectedKey::Focus(Action),
        (KeyName::Tab, _) => {
            let lost = if input.shift { Action } else { Cancel };
            ProtectedKey::Focus(next_stop(stops, focus, input.shift).unwrap_or(lost))
        }
        (_, Some(Image)) if input.key != KeyName::Enter => ProtectedKey::Pass,
        (KeyName::Char(text), _) if text == " " && !input.repeat => ProtectedKey::Pass,
        _ => ProtectedKey::Hold,
    }
}

/// Takes the shells the host has now: the image of a debug container the app just opened a
/// shell in is the one proposed next.
pub fn remember(ui: &mut UiState, tabs: &[ShellSummary]) -> Vec<Effect> {
    let opened = tabs.iter().rev().find_map(|tab| {
        let before = ui.shells.tabs.iter().find(|before| before.id == tab.id);
        let was_open = before.is_some_and(|before| before.state == ShellState::Open);
        let debug = tab.debug.as_ref().filter(|debug| debug.ours)?;
        (tab.state == ShellState::Open && !was_open).then_some(&debug.image)
    });
    let Some(image) = opened.filter(|image| ui.debug_image.as_ref() != Some(*image)) else {
        return Vec::new();
    };
    ui.debug_image = Some(image.clone());
    vec![Effect::SaveDebugImage(image.clone())]
}

/// Whether a shell can be opened in `container`: a debug container that ended never runs again.
pub fn can_enter(container: &ContainerView) -> bool {
    container.role != ContainerRole::Ephemeral
        || !matches!(container.state, ContainerStateView::Terminated { .. })
}

/// The containers a debug one can be beside: those that keep running.
pub fn debuggable(containers: &[ContainerView]) -> Vec<String> {
    containers
        .iter()
        .filter(|container| {
            matches!(
                container.role,
                ContainerRole::Regular | ContainerRole::Sidecar
            )
        })
        .map(|container| container.name.clone())
        .collect()
}

/// What the terminal of `tab` says while its container starts.
pub fn step_line(catalog: &Catalog, tab: &ShellSummary, step: DebugStep) -> String {
    let image = tab.debug.as_ref().map(|debug| debug.image.as_str());
    match step {
        DebugStep::Adding => {
            catalog.text_with(texts::ADDING, &[("pod", &display_safe(&tab.pod.name))])
        }
        DebugStep::Starting => catalog.text_with(
            texts::STARTING,
            &[("image", &display_safe(image.unwrap_or_default()))],
        ),
    }
}

/// Why there is no debug container: one sentence, what the cluster said, and the command that
/// checks the right the account lacks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Said {
    /// The sentence.
    pub text: String,
    /// The words of the cluster or of the Node.
    pub detail: Option<String>,
    /// `kubectl auth can-i …`.
    pub command: Option<String>,
}

/// Says `end`.
pub fn end_said(catalog: &Catalog, end: &DebugEnd) -> Said {
    let with = |key: &str, name: &str, value: &str| {
        catalog.text_with(key, &[(name, &display_safe(value))])
    };
    let mut command = None;
    let (text, message) = match end {
        DebugEnd::Image { image, message } => {
            (with(texts::END_IMAGE, "image", image), message.as_str())
        }
        DebugEnd::NoShell { image } => (with(texts::END_NO_SHELL, "image", image), ""),
        DebugEnd::Forbidden {
            verb,
            resource,
            message,
            command: check,
        } => {
            command = check
                .as_deref()
                .map(|check| display_safe(check).into_owned());
            let named = [
                ("verb", &*display_safe(verb)),
                ("resource", &*display_safe(resource)),
            ];
            let text = catalog.text_with(texts::END_FORBIDDEN, &named);
            (text, message.as_str())
        }
        DebugEnd::Policy {
            message,
            restricted,
        } => {
            let key = if *restricted {
                texts::END_POLICY_RESTRICTED
            } else {
                texts::END_POLICY
            };
            (catalog.text(key), message.as_str())
        }
        DebugEnd::TooOld => (catalog.text(texts::END_TOO_OLD), ""),
        DebugEnd::StaticPod => (catalog.text(texts::END_STATIC_POD), ""),
        DebugEnd::PodEnded => (catalog.text(texts::END_POD_ENDED), ""),
        DebugEnd::PodGone => (catalog.text(texts::END_POD_GONE), ""),
        DebugEnd::CannotStart { message } => {
            (catalog.text(texts::END_CANNOT_START), message.as_str())
        }
        DebugEnd::Stopped { code } => (with(texts::END_STOPPED, "code", &code.to_string()), ""),
        DebugEnd::Timeout { message } => {
            let minutes = START_MINUTES.to_string();
            let text = with(texts::END_TIMEOUT, "minutes", &minutes);
            (text, message.as_str())
        }
        DebugEnd::NoAnswer => (catalog.text(texts::END_NO_ANSWER), ""),
        DebugEnd::Unreachable => (catalog.text(shell_texts::END_UNREACHABLE), ""),
        DebugEnd::Refused { message } => (catalog.text(texts::END_REFUSED), message.as_str()),
        DebugEnd::Failed { status, message } => {
            let text = match status {
                Some(status) => with(texts::END_FAILED_STATUS, "status", &status.to_string()),
                None => catalog.text(texts::END_FAILED),
            };
            (text, message.as_str())
        }
    };
    let detail = display_safe(message).into_owned();
    Said {
        text,
        detail: (!detail.is_empty()).then_some(detail),
        command,
    }
}

/// What to try once the shell of `tab` ended: the shell to ask for, and the key of the text of
/// the button. `None` when nothing can help.
pub fn next(tab: &ShellSummary) -> Option<(ExecShellChoice, &'static str)> {
    let ShellState::Ended(end) = &tab.state else {
        return None;
    };
    let same = match (&tab.debug, tab.program.as_str()) {
        (Some(debug), _) if debug.restricted => ExecShellChoice::DebugRestricted,
        (Some(_), _) => ExecShellChoice::KubectlDebug,
        (None, "sh") => ExecShellChoice::Sh,
        (None, "bash") => ExecShellChoice::Bash,
        (None, _) => ExecShellChoice::Settings,
    };
    match end {
        ShellEnd::NoProgram => Some((ExecShellChoice::KubectlDebug, texts::BESIDE)),
        // kubectl can do with less rights than the app; a debug container is the app's alone.
        ShellEnd::Forbidden { .. } if tab.debug.is_none() => Some((same, shell_texts::OTHER_WAY)),
        ShellEnd::Debug(end) => match end {
            DebugEnd::Image { .. } | DebugEnd::NoShell { .. } => Some((same, texts::CHANGE_IMAGE)),
            DebugEnd::Policy {
                restricted: false, ..
            } => Some((ExecShellChoice::DebugRestricted, texts::RESTRICTED)),
            DebugEnd::Policy { .. }
            | DebugEnd::TooOld
            | DebugEnd::StaticPod
            | DebugEnd::PodEnded
            | DebugEnd::PodGone => None,
            _ => Some((same, shell_texts::REOPEN)),
        },
        _ => Some((same, shell_texts::REOPEN)),
    }
}

#[cfg(test)]
mod tests;
