//! Port-forward in the UI, as plain data.
//!
//! A forward runs `kubectl port-forward --address=127.0.0.1` as a child process of the
//! host (kd-api `port_forward`). It changes nothing in the cluster, but it opens access
//! from this machine to something in the cluster: it is confirmed in a dialog that names
//! the context, the object and the ports, with a Start button and no typed name.
//!
//! - [`request`] is the one entry point: the "⋯" item of the detail, `⇧F`, the palette
//!   row, "Relancer…" of an ended row (and later the assistant) send what it builds. It
//!   never starts anything: the host checks it, reads the object and answers with the
//!   dialog, or why it cannot run.
//! - [`PortForwardData`] (in [`crate::source::HostData`]): the dialog the host sent and
//!   its verdict.
//! - [`PortForwardUi`] (in [`crate::state::UiState`]): the two port fields of the dialog
//!   and the popover of a row of the sidebar list.
//! - [`start_command`] is the only builder of [`Command::ConfirmPortForward`]: the
//!   dialog's Start button calls it.
//!
//! The forwards themselves are rows of the host status (`status.forwards`, newest
//! first): the sidebar lists them while there is one.

use kd_api::port_forward::{
    ForwardKind, ForwardRequest, ForwardState, PortForward, valid_local, valid_remote,
};
use kd_api::{Code, Command, Event, ObjectKey, Params};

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

/// The most lines of kubectl output the popover of a failed forward shows.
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
    /// The row of the sidebar list whose popover is open.
    pub popover: Option<u64>,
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
/// starts them again, a verdict ends the wait), and the popover closes once its row is
/// gone, or when a dialog shows (this one, or `other_dialog`: one of live mode or of a
/// protected action, which may arrive while it is open).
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
    if let Some(id) = ui.popover
        && (other_dialog
            || data.dialog.is_some()
            || !forwards.iter().any(|forward| forward.id == id))
    {
        ui.popover = None;
    }
}

/// How many forwards run (starting or active).
pub fn running(forwards: &[PortForward]) -> usize {
    forwards
        .iter()
        .filter(|forward| forward.state.is_running())
        .count()
}

/// The class word of a state (`starting`, `active`, `failed`, `stopped`).
pub fn state_class(state: &ForwardState) -> &'static str {
    match state {
        ForwardState::Starting => "starting",
        ForwardState::Active => "active",
        ForwardState::Failed { .. } => "failed",
        ForwardState::Stopped => "stopped",
    }
}
