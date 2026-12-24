//! The port-forwards used before in the open context (rule L8 of `docs/behaviour.md`), as
//! plain data. The host keeps them from one run to the next (`status.saved_forwards`, in
//! the order shown); the page of the port-forwards lists them under its rows.
//!
//! None of them starts by itself, nor from here: [`start`] sends the request "Relancer…"
//! sends ([`crate::port_forward::request`]), and the host answers with the same dialog,
//! its two ports filled in.

use kd_api::port_forward::{MAX_PINNED_FORWARDS, PortForward, SavedForward, SavedTarget};
use kd_api::view::TableId;
use kd_api::{Code, Command, Params};

use crate::keys::{Effect, FocusTarget};
use crate::protected::{ActionKind, block_reason};
use crate::source::Frame;
use crate::state::{Region, UiState};

/// What the UI owns about them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedUi {
    /// The lines of the page, in order.
    pub lines: Vec<SavedForward>,
    /// The line the keyboard cursor of the page was put on (`None`: it is on a row above).
    pub cursor: Option<SavedTarget>,
}

/// The lines to show: those of `saved` without a row of `forwards` to the same port of the
/// same object.
pub fn shown(saved: &[SavedForward], forwards: &[PortForward]) -> Vec<SavedForward> {
    saved
        .iter()
        .filter(|line| {
            !forwards.iter().any(|forward| {
                forward.remote_port == line.target.remote_port
                    && forward.object == line.target.object
            })
        })
        .cloned()
        .collect()
}

/// Whether one more can be pinned: the pins of the lines a row above hides count too.
pub fn can_pin(saved: &[SavedForward]) -> bool {
    saved.iter().filter(|line| line.pinned).count() < MAX_PINNED_FORWARDS
}

/// What "Démarrer…" of a line sends: the request of its dialog, with its two ports.
pub fn start(line: &SavedForward) -> Command {
    crate::port_forward::request(
        &line.target.object,
        Some(line.target.remote_port),
        Some(line.local_port),
    )
}

/// Why "Démarrer…" is dimmed: the reason of any port-forward.
pub fn block(frame: &Frame) -> Option<(Code, Params)> {
    block_reason(frame, ActionKind::PortForward)
}

/// Whether the kinds of the cluster are still being read: the host would not know the
/// object yet.
pub fn kinds_awaited(frame: &Frame) -> bool {
    frame.kinds.discovered_at.is_none() && frame.kinds.failure.is_none()
}

/// A button of the line of `target` sends `command`: the cursor goes to that line, and the
/// focus to the page, since the button may go away or move.
pub fn act(ui: &mut UiState, target: &SavedTarget, command: Command) -> Vec<Effect> {
    ui.focus = Region::Table;
    ui.port_forward.open = None;
    ui.port_forward.saved.cursor = Some(target.clone());
    vec![send(command), Effect::Focus(FocusTarget::Table)]
}

/// `command` with the generation the other port-forward commands carry.
pub(crate) fn send(command: Command) -> Effect {
    Effect::Send {
        table: TableId::Pods,
        command,
    }
}

#[cfg(test)]
mod tests {
    use kd_api::ObjectKey;
    use kd_api::port_forward::{ForwardKind, ForwardState};

    use super::*;
    use crate::keys::{KeyInput, KeyName};
    use crate::port_forward::page_key;

    fn line(name: &str, remote_port: u16) -> SavedForward {
        let kind = ForwardKind::Service;
        SavedForward {
            target: SavedTarget {
                object: ObjectKey::namespaced(kind.object_kind(), "payments", name),
                remote_port,
            },
            kind,
            local_port: 8080,
            pinned: false,
            gone: false,
        }
    }

    fn forward(line: &SavedForward, state: ForwardState) -> PortForward {
        PortForward {
            id: 1,
            object: line.target.object.clone(),
            kind: line.kind,
            local_port: line.local_port,
            remote_port: line.target.remote_port,
            state,
        }
    }

    #[test]
    fn one_that_has_a_row_above_is_not_listed_twice() {
        let saved = [line("api", 80), line("api", 443), line("web", 80)];
        assert_eq!(shown(&saved, &[]), saved);
        for state in [ForwardState::Active, ForwardState::Stopped] {
            assert_eq!(shown(&saved, &[forward(&saved[0], state)]), saved[1..]);
        }
    }

    #[test]
    fn the_pins_have_a_limit() {
        let mut saved = vec![line("api", 80); MAX_PINNED_FORWARDS];
        assert!(can_pin(&saved));
        saved.iter_mut().for_each(|line| line.pinned = true);
        assert!(!can_pin(&saved));
        assert!(can_pin(&saved[1..]));
    }

    /// j and k go from the rows of the run into the lines under them and back; Enter on a
    /// line asks for its dialog, with its two ports, and starts nothing.
    #[test]
    fn the_cursor_goes_on_into_the_lines_and_enter_asks_for_the_dialog() {
        let mut ui = UiState::default();
        let page = &mut ui.port_forward;
        page.rows = vec![2, 1];
        page.saved.lines = vec![line("api", 80), line("web", 80)];
        let name = |page: &crate::port_forward::PortForwardUi| {
            page.cursor_line()
                .map(|line| line.target.object.name.clone())
        };
        let down = KeyInput::char("j");
        assert_eq!((page.cursor_row(), name(page)), (Some(2), None));
        let _ = page_key(page, &down);
        assert_eq!((page.cursor_row(), name(page)), (Some(1), None));
        let _ = page_key(page, &down);
        assert_eq!((page.cursor_row(), name(page)), (None, Some("api".into())));
        let _ = page_key(page, &down);
        let _ = page_key(page, &down);
        assert_eq!(name(page), Some("web".into()), "it stays on the last line");

        let outcome = page_key(page, &KeyInput::plain(KeyName::Enter));
        assert_eq!(outcome.effects, vec![send(start(&line("web", 80)))]);
        assert!(matches!(
            start(&line("web", 80)),
            Command::RequestPortForward {
                remote_port: Some(80),
                local_port: Some(8080),
                ..
            }
        ));
        assert_eq!(page.open, None);

        // Its line gone, the cursor is back on the row it came from.
        page.saved.lines.pop();
        assert_eq!((page.cursor_row(), name(page)), (Some(1), None));
        // With no row, it starts on the first line.
        page.rows.clear();
        assert_eq!(name(page), Some("api".into()));
        let _ = page_key(page, &KeyInput::char("k"));
        assert_eq!(name(page), Some("api".into()));
    }

    #[test]
    fn a_button_leaves_the_focus_on_the_page() {
        let mut ui = UiState {
            focus: Region::Sidebar,
            ..UiState::default()
        };
        let target = line("api", 80).target;
        let command = Command::ForgetSavedForward {
            target: target.clone(),
        };
        let effects = act(&mut ui, &target, command.clone());
        assert_eq!(
            effects,
            vec![send(command), Effect::Focus(FocusTarget::Table)]
        );
        assert_eq!(ui.focus, Region::Table);
        assert_eq!(ui.port_forward.saved.cursor, Some(target));
    }
}
