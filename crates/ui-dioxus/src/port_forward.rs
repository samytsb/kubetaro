//! Port-forward in the UI, as plain data.
//!
//! A forward runs `kubectl port-forward --address=127.0.0.1` as a child process of the
//! host (kd-api `port_forward`). It changes nothing in the cluster, but it opens access
//! from this machine to something in the cluster: it is confirmed in a dialog that names
//! the context, the object and the ports, with a Start button.
//!
//! - [`request`] is the one entry point: the button of the action bar, `⇧F`, the palette
//!   row, "Rediriger…" of one declared port (with that remote port), "Relancer…" of an
//!   ended row and the card of the assistant send what it builds. It never starts
//!   anything: the host checks it, reads the object and answers with the dialog, or why
//!   it cannot run.
//! - [`running_on`]: the forward that runs to one port of an object (its port then shows
//!   the local URL and "Arrêter" in place of "Rediriger…").
//! - [`PortForwardData`] (in [`crate::source::HostData`]): the dialog the host sent and
//!   its verdict.
//! - [`PortForwardUi`] (in [`crate::state::UiState`]): the two port fields of the dialog,
//!   and on the page of the port-forwards the keyboard cursor and the unfolded row
//!   ([`page_key`]).
//! - [`start_command`] is the only builder of [`Command::ConfirmPortForward`]: the
//!   dialog's Start button calls it.
//!
//! The forwards themselves are rows of the host status (`status.forwards`, newest
//! first): the page of the port-forwards lists them (the "Port-forwards" entry of the
//! "Network" section of the sidebar, with the number running).

use kd_api::port_forward::{
    ForwardKind, ForwardRequest, ForwardState, PortForward, SavedForward, valid_local, valid_remote,
};
use kd_api::{Code, Command, Event, ObjectKey, Params};

use crate::keys::{KeyInput, KeyName, KeyOutcome};
use crate::saved_forwards::SavedUi;

/// The request of a forward of `object`, with the ports to propose: the host answers
/// with the dialog ([`Event::PortForwardConfirmation`]) or why it cannot run. Nothing
/// starts before the dialog's Start.
pub fn request(object: &ObjectKey, remote: Option<u16>, local: Option<u16>) -> Command {
    Command::RequestPortForward {
        object: object.clone(),
        remote_port: remote,
        local_port: local,
    }
}

/// Whether "Redirection de port…" is offered for `object`: a Pod, Service, Deployment
/// or StatefulSet. For any other kind the item is absent (not disabled).
pub fn offered(object: &ObjectKey) -> bool {
    ForwardKind::of(object.kind).is_some()
}

/// The most lines of kubectl output the unfolded row of a failed forward shows.
pub const OUTPUT_LINES: usize = 6;

// ------------------------------------------------------------------ what the host said

/// What the host said about the port-forward dialog.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PortForwardData {
    /// The dialog to show.
    pub dialog: Option<Box<ForwardRequest>>,
    /// Why the last Start was refused (the dialog stays open).
    pub verdict: Option<(Code, Params)>,
}

impl PortForwardData {
    /// Folds one event of the host. Returns the reason to show as a toast when a
    /// refusal closes the dialog (a stale request). Other events are ignored.
    pub fn apply(&mut self, event: Event) -> Option<(Code, Params)> {
        match event {
            Event::PortForwardConfirmation { request } => {
                self.dialog = Some(request);
                self.verdict = None;
                None
            }
            Event::PortForwardRejected {
                request,
                code,
                params,
            } => {
                if !self.is_current(request) {
                    return None;
                }
                if code == Code::ProtectedRequestStale {
                    self.close();
                    return Some((code, params));
                }
                self.verdict = Some((code, params));
                None
            }
            Event::PortForwardStarted { request, .. } => {
                if self.is_current(request) {
                    self.close();
                }
                None
            }
            _ => None,
        }
    }

    /// Whether the dialog on screen is the one of `request`.
    fn is_current(&self, request: u64) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|dialog| dialog.request == request)
    }

    /// Closes the dialog.
    pub fn close(&mut self) {
        self.dialog = None;
        self.verdict = None;
    }
}

// ------------------------------------------------------------------ what the UI owns

/// What the UI owns about the port-forwards.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PortForwardUi {
    /// The fields of the dialog on screen.
    pub fields: Option<ForwardFields>,
    /// The row of the page of the port-forwards that is unfolded (its URL, what
    /// failed, its buttons), by id.
    pub open: Option<u64>,
    /// The row of the page under the keyboard cursor, by id (`None`: the first one).
    pub cursor: Option<u64>,
    /// The ids of the rows of the page, in order (the host status, newest first).
    pub rows: Vec<u64>,
    /// Those used before, under the rows.
    pub saved: SavedUi,
}

impl PortForwardUi {
    /// Takes the rows of the page from the status of the host.
    pub fn follow(&mut self, forwards: &[PortForward], saved: &[SavedForward]) {
        self.rows = forwards.iter().map(|forward| forward.id).collect();
        self.saved.lines = crate::saved_forwards::shown(saved, forwards);
    }

    /// Where the keyboard cursor is, the rows first, then the lines of those used before:
    /// where it was put while that is listed, else the row it was on before, else the first.
    fn cursor_index(&self) -> Option<usize> {
        let line = self.saved.cursor.as_ref().and_then(|target| {
            let mut lines = self.saved.lines.iter();
            lines.position(|line| line.target == *target)
        });
        let row = || self.rows.iter().position(|id| Some(*id) == self.cursor);
        line.map(|at| at + self.rows.len())
            .or_else(row)
            .or_else(|| (self.count() > 0).then_some(0))
    }

    fn count(&self) -> usize {
        self.rows.len() + self.saved.lines.len()
    }

    /// The row under the keyboard cursor.
    pub fn cursor_row(&self) -> Option<u64> {
        self.rows.get(self.cursor_index()?).copied()
    }

    /// The line of those used before under the keyboard cursor.
    pub fn cursor_line(&self) -> Option<&SavedForward> {
        let at = self.cursor_index()?.checked_sub(self.rows.len())?;
        self.saved.lines.get(at)
    }
}

/// The keys of the page of the port-forwards while it has the focus: j/k (and the
/// arrows) move the cursor through the rows, then the lines of those used before. Enter
/// unfolds the row under it (its first button takes the focus) or folds it, and asks for
/// the dialog of a line. Every other key is the window's.
pub fn page_key(ui: &mut PortForwardUi, input: &KeyInput) -> KeyOutcome {
    let down = input.is_char("j") || input.is(&KeyName::ArrowDown);
    let up = input.is_char("k") || input.is(&KeyName::ArrowUp);
    if down || up {
        let Some(at) = ui.cursor_index() else {
            return KeyOutcome::handled(Vec::new());
        };
        let next = if down {
            (at + 1).min(ui.count().saturating_sub(1))
        } else {
            at.saturating_sub(1)
        };
        match ui.rows.get(next) {
            Some(id) => (ui.cursor, ui.saved.cursor) = (Some(*id), None),
            None => {
                let line = ui.saved.lines.get(next - ui.rows.len());
                ui.saved.cursor = line.map(|line| line.target.clone());
            }
        }
        return KeyOutcome::handled(Vec::new());
    }
    if input.is(&KeyName::Enter) {
        if let Some(line) = ui.cursor_line() {
            let command = crate::saved_forwards::start(line);
            return KeyOutcome::handled(vec![crate::saved_forwards::send(command)]);
        }
        if let Some(id) = ui.cursor_row() {
            ui.cursor = Some(id);
            ui.open = (ui.open != Some(id)).then_some(id);
        }
        return KeyOutcome::handled(Vec::new());
    }
    KeyOutcome::ignored()
}

/// The two port fields of the dialog, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardFields {
    /// The request they belong to (a new request starts them again).
    pub request: u64,
    /// The remote port, as typed.
    pub remote: String,
    /// The local port, as typed.
    pub local: String,
    /// The user typed in the local field: it no longer follows the remote one.
    pub local_edited: bool,
    /// Start was pressed: the dialog waits for the host's answer.
    pub sent: bool,
}

/// The initial fields of the dialog of `request`: the remote proposed, else the first
/// declared port, else empty; the local proposed, else the one that follows that remote
/// ([`local_for`]).
pub fn fields_for(request: &ForwardRequest) -> ForwardFields {
    let remote = request
        .remote_port
        .or_else(|| request.ports.first().map(|port| port.port));
    let local = request
        .local_port
        .or_else(|| local_for(request, remote))
        .filter(|port| valid_local(*port));
    ForwardFields {
        request: request.request,
        remote: remote.map(|port| port.to_string()).unwrap_or_default(),
        local: local.map(|port| port.to_string()).unwrap_or_default(),
        local_edited: request.local_port.is_some(),
        sent: false,
    }
}

/// The local port that follows `remote`: the local of that declared port, else the
/// remote itself when it is not privileged, else the free port the host found. `None`
/// when none of them is a valid local port.
pub fn local_for(request: &ForwardRequest, remote: Option<u16>) -> Option<u16> {
    let declared = remote.and_then(|remote| {
        request
            .ports
            .iter()
            .find(|port| port.port == remote)
            .map(|port| port.local)
    });
    declared
        .or(remote.filter(|port| valid_local(*port)))
        .or(Some(request.free_local))
        .filter(|port| valid_local(*port))
}

/// A port typed in a field: digits only, 1 to 65535.
pub fn parse_port(text: &str) -> Option<u16> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|port| *port > 0)
}

/// The remote field changed: the local one follows it until the user typed in it.
pub fn remote_typed(fields: &mut ForwardFields, request: &ForwardRequest, text: String) {
    if !fields.local_edited {
        fields.local = local_for(request, parse_port(&text))
            .map(|port| port.to_string())
            .unwrap_or_default();
    }
    fields.remote = text;
}

/// The local field changed: it stops following the remote one.
pub fn local_typed(fields: &mut ForwardFields, text: String) {
    fields.local = text;
    fields.local_edited = true;
}

/// The two ports Start would send: the remote is a port, and for a Service one it
/// declares; the local is not privileged. `None`: Start is disabled.
pub fn ports_to_start(request: &ForwardRequest, fields: &ForwardFields) -> Option<(u16, u16)> {
    let remote = parse_port(&fields.remote).filter(|port| valid_remote(*port))?;
    if request.kind.ports_must_be_declared()
        && !request.ports.iter().any(|port| port.port == remote)
    {
        return None;
    }
    let local = parse_port(&fields.local).filter(|port| valid_local(*port))?;
    Some((remote, local))
}

/// What Start sends: the only builder of [`Command::ConfirmPortForward`] in the app.
/// `None` while the fields do not parse, or while a Start waits for its answer.
pub fn start_command(request: &ForwardRequest, fields: &ForwardFields) -> Option<Command> {
    if fields.sent || fields.request != request.request {
        return None;
    }
    let (remote_port, local_port) = ports_to_start(request, fields)?;
    Some(Command::ConfirmPortForward {
        request: request.request,
        remote_port,
        local_port,
    })
}

/// Keeps the UI with what the host said: the fields follow the dialog (a new request
/// starts them again, a verdict ends the wait), the rows of the page follow the
/// forwards, and the unfolded row folds once it is gone, or when a dialog shows (this
/// one, or `other_dialog`: one of live mode or of a protected action, which may arrive
/// while it is open).
pub fn reconcile(
    ui: &mut PortForwardUi,
    data: &PortForwardData,
    forwards: &[PortForward],
    other_dialog: bool,
) {
    match &data.dialog {
        None => ui.fields = None,
        Some(dialog) => {
            let current = ui
                .fields
                .as_ref()
                .is_some_and(|fields| fields.request == dialog.request);
            if !current {
                ui.fields = Some(fields_for(dialog));
            } else if data.verdict.is_some()
                && let Some(fields) = ui.fields.as_mut()
            {
                fields.sent = false;
            }
        }
    }
    ui.rows = forwards.iter().map(|forward| forward.id).collect();
    if let Some(id) = ui.open
        && (other_dialog || data.dialog.is_some() || !ui.rows.contains(&id))
    {
        ui.open = None;
    }
}

/// The newest forward that runs (starting, active or reconnecting) to the remote `port` of
/// `object`.
pub fn running_on<'a>(
    forwards: &'a [PortForward],
    object: &ObjectKey,
    port: u16,
) -> Option<&'a PortForward> {
    forwards.iter().find(|forward| {
        forward.state.is_running() && forward.remote_port == port && forward.object == *object
    })
}

/// How many forwards run (starting, active or reconnecting).
pub fn running(forwards: &[PortForward]) -> usize {
    forwards
        .iter()
        .filter(|forward| forward.state.is_running())
        .count()
}

/// How many forwards are lost and run again by themselves (L8).
pub fn reconnecting(forwards: &[PortForward]) -> usize {
    forwards
        .iter()
        .filter(|forward| forward.state.is_reconnecting())
        .count()
}

/// The class word of a state (`starting`, `active`, `reconnecting`, `failed`, `stopped`).
pub fn state_class(state: &ForwardState) -> &'static str {
    match state {
        ForwardState::Starting => "starting",
        ForwardState::Active => "active",
        ForwardState::Reconnecting { .. } => "reconnecting",
        ForwardState::Failed { .. } => "failed",
        ForwardState::Stopped => "stopped",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: KeyName) -> KeyInput {
        KeyInput::plain(name)
    }

    /// On the page of the port-forwards, j/k move the cursor through the rows and stay
    /// at both ends; Enter unfolds the row under the cursor and folds it again; a row
    /// that is gone takes the cursor back to the first.
    #[test]
    fn the_page_cursor_walks_the_rows_and_enter_unfolds_one() {
        let mut ui = PortForwardUi {
            rows: vec![3, 2, 1],
            ..PortForwardUi::default()
        };
        assert_eq!(ui.cursor_row(), Some(3), "the first row before any move");
        assert!(page_key(&mut ui, &KeyInput::char("j")).handled);
        assert_eq!(ui.cursor_row(), Some(2));
        let _ = page_key(&mut ui, &key(KeyName::ArrowDown));
        let _ = page_key(&mut ui, &KeyInput::char("j"));
        assert_eq!(ui.cursor_row(), Some(1), "it stays on the last row");
        let _ = page_key(&mut ui, &KeyInput::char("k"));
        assert_eq!(ui.cursor_row(), Some(2));
        let _ = page_key(&mut ui, &key(KeyName::Enter));
        assert_eq!(ui.open, Some(2));
        let _ = page_key(&mut ui, &key(KeyName::Enter));
        assert_eq!(ui.open, None, "Enter again folds it");
        assert!(!page_key(&mut ui, &KeyInput::char("x")).handled);

        ui.open = Some(2);
        reconcile(&mut ui, &PortForwardData::default(), &[], false);
        assert!(ui.rows.is_empty() && ui.open.is_none());
        assert_eq!(ui.cursor_row(), None);
        assert!(page_key(&mut ui, &key(KeyName::Enter)).handled);
        assert_eq!(ui.open, None, "nothing to unfold");
    }
}
