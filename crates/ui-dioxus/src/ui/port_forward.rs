//! Port-forward on screen: the dialog of the host ("Redirection de port sur …") and the
//! page of the port-forwards ("Redirections de port"), whose rows unfold.
//!
//! The rules come from [`crate::port_forward`]; this module draws them and wires the
//! buttons. The dialog names the context, the object and the two ports, and says what
//! a forward does (this computer reaches the object on `127.0.0.1`; nothing changes in
//! the cluster). It has a Start button: a forward writes nothing.
//! Start is the only place that sends [`Command::ConfirmPortForward`].
//!
//! The page of the port-forwards (the "Port-forwards" entry of "Network") lists the
//! forwards of the host status, newest first: a row shows its local URL, its object and
//! remote port, and its state (Starting, Active, Failed, Stopped, in English). Its
//! button stops it while it runs, or removes it once it ended; a click on the row (or
//! Enter on the keyboard cursor) unfolds it (copy the URL, open it in the browser while
//! it is active, stop it, start it again, remove it, and for a failure what kubectl
//! said).

use std::rc::Rc;

use dioxus::prelude::*;
use kd_api::port_forward::{ForwardRequest, ForwardState, PortForward, local_url, valid_local};
use kd_api::view::TableId;
use kd_api::{Command, ObjectKey};
use kd_catalog::keys;

use super::{Handles, View, icons};
use crate::keys::{Effect, FocusTarget, KeyInput, KeyName};
use crate::port_forward::{
    ForwardFields, fields_for, local_typed, parse_port, ports_to_start, remote_typed,
    start_command, state_class,
};
use crate::source::{Frame, Source};
use crate::state::Region;
use crate::text::display_safe;

/// The id of the remote port field.
const REMOTE_ID: &str = "kd-pf-remote";

/// The id of the local port field.
const LOCAL_ID: &str = "kd-pf-local";

/// The id of the URL of the unfolded row `id` ("Copier l'URL" copies its text).
fn url_id(id: u64) -> String {
    format!("kd-pf-url-{id}")
}

// ------------------------------------------------------------------ wiring

/// Sends a port-forward command, tagged with the generation of the Pods view (as the
/// protected commands are).
fn send(source: &Source, frame: &Frame, command: Command) {
    // A stopped host shows in the sidebar foot.
    let _ = source.send(frame.generation_for(TableId::Pods), command);
}

/// The dialog to show: the host sent one, and no dialog of live mode or of a protected
/// action comes over it.
fn shown(view: &View) -> Option<Box<ForwardRequest>> {
    if crate::live::modal(&view.ui, &view.frame).is_some()
        || crate::protected::modal(&view.ui, &view.data.protected).is_some()
    {
        return None;
    }
    view.data.port_forward.dialog.clone()
}

/// The keys while the dialog is open; returns whether it was open (it then owns every
/// key: the window shortcuts are off). Escape cancels; Enter in a field does nothing,
/// and on a focused button it presses it (its default action).
pub fn on_modal_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let open = {
        let ui = view.state.peek();
        let data = view.host_data.peek();
        crate::live::modal(&ui, &view.frame).is_none()
            && crate::protected::modal(&ui, &data.protected).is_none()
            && data.port_forward.dialog.is_some()
    };
    if !open {
        return false;
    }
    if input.key == KeyName::Escape {
        event.prevent_default();
        cancel(view);
    }
    true
}

/// "Annuler" or Escape: the host forgets the request, the dialog closes and the focus
/// goes back to the region it was in.
pub fn cancel(view: &View) {
    if view.host_data.peek().port_forward.dialog.is_none() {
        return;
    }
    send(&view.app.source, &view.frame, Command::CancelPortForward);
    let mut data = view.host_data;
    data.with_mut(|data| data.port_forward.close());
    view.update(|ui| {
        ui.port_forward.fields = None;
        vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
    });
}

/// "Démarrer": sends the two ports; the dialog waits for the host's answer (it closes
/// once the forward started, or shows why it was refused).
fn start(view: &View) {
    let Some(request) = view.host_data.peek().port_forward.dialog.clone() else {
        return;
    };
    let Some(fields) = view.state.peek().port_forward.fields.clone() else {
        return;
    };
    let Some(command) = start_command(&request, &fields) else {
        return;
    };
    send(&view.app.source, &view.frame, command);
    let mut data = view.host_data;
    data.with_mut(|data| data.port_forward.verdict = None);
    view.update(|ui| {
        if let Some(fields) = ui.port_forward.fields.as_mut() {
            fields.sent = true;
        }
        Vec::new()
    });
}

/// Changes the fields of the dialog of `request`.
fn edit_fields(
    view: &View,
    request: &ForwardRequest,
    change: impl FnOnce(&mut ForwardFields, &ForwardRequest),
) {
    let request = request.clone();
    view.update(move |ui| {
        let fields = ui
            .port_forward
            .fields
            .get_or_insert_with(|| fields_for(&request));
        if fields.request == request.request {
            change(fields, &request);
        }
        Vec::new()
    });
}

/// Sends `command` from the page, and folds the unfolded row (the focus goes back to
/// the page).
fn list_action(view: &View, command: Command) {
    send(&view.app.source, &view.frame, command);
    view.update(|ui| {
        if ui.port_forward.open.take().is_some() {
            return vec![Effect::Focus(FocusTarget::of_region(ui.focus))];
        }
        Vec::new()
    });
}

// ------------------------------------------------------------------ dialog

/// The port-forward dialog, when the host sent one.
pub fn dialog(view: &View) -> Element {
    let Some(request) = shown(view) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let fields = view
        .ui
        .port_forward
        .fields
        .clone()
        .filter(|fields| fields.request == request.request)
        .unwrap_or_else(|| fields_for(&request));
    let context = display_safe(&request.context).into_owned();
    let kind = request.kind.name();
    let name = display_safe(&request.object.name).into_owned();
    let namespace = request
        .object
        .namespace
        .as_deref()
        .map(|namespace| display_safe(namespace).into_owned());
    let identity = display_safe(&request.identity).into_owned();
    let title = catalog.text_with(keys::PORT_FORWARD_TITLE, &[("context", &context)]);
    let object_line = catalog.text_with(
        keys::PORT_FORWARD_OBJECT_LINE,
        &[("kind", kind), ("name", &name)],
    );
    let labels = [
        catalog.text(keys::CONFIRM_CONTEXT),
        catalog.text(keys::CONFIRM_NAMESPACE),
        catalog.text(keys::CONFIRM_OBJECT),
        catalog.text(keys::CONFIRM_IDENTITY),
    ];
    let remote_label = catalog.text(keys::PORT_FORWARD_REMOTE_PORT);
    let local_label = catalog.text(keys::PORT_FORWARD_LOCAL_PORT);
    let declared_label = catalog.text(keys::PORT_FORWARD_DECLARED);
    let no_declared = catalog.text(keys::PORT_FORWARD_NO_DECLARED);
    let local_hint = catalog.text(keys::PORT_FORWARD_LOCAL_HINT);
    let calm = catalog.text(keys::PORT_FORWARD_CALM);
    let cancel_label = catalog.text(keys::ACTION_CANCEL);
    let start_label = catalog.text(keys::PORT_FORWARD_START);
    let current_remote = parse_port(&fields.remote);
    let chips: Vec<(u16, String, bool)> = request
        .ports
        .iter()
        .map(|port| {
            let text = match &port.name {
                Some(name) => format!("{} · {}", port.port, display_safe(name)),
                None => port.port.to_string(),
            };
            (port.port, text, current_remote == Some(port.port))
        })
        .collect();
    // The reach line, with the URL of the local port typed, once it is valid.
    let reach: Option<Vec<(String, bool)>> = parse_port(&fields.local)
        .filter(|port| valid_local(*port))
        .map(|port| {
            let url = local_url(port);
            catalog
                .text_segments(
                    keys::PORT_FORWARD_REACH,
                    &[
                        ("kind", kind),
                        ("name", &name),
                        ("context", &context),
                        ("url", &url),
                    ],
                )
                .into_iter()
                .map(|segment| {
                    let mono = segment.mono && segment.text != kind;
                    (segment.text, mono)
                })
                .collect()
        });
    let verdict = view
        .data
        .port_forward
        .verdict
        .as_ref()
        .filter(|_| !fields.sent)
        .map(|(code, params)| super::protected::reason_text(view, *code, params));
    // Disabled while a port is missing or invalid. While it waits for the host it stays
    // focusable (aria-disabled): a disabled button would drop the focus to the page,
    // where no key reaches the window. `start_command` refuses a second send.
    let ready = ports_to_start(&request, &fields).is_some();
    let waiting = fields.sent.then_some("true");
    let remote_value = fields.remote.clone();
    let local_value = fields.local.clone();
    let remote_view = view.clone();
    let remote_request = request.clone();
    let local_view = view.clone();
    let local_request = request.clone();
    let cancel_view = view.clone();
    let start_view = view.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm port-forward on-slab",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            p { class: "dialog-action", "{object_line}" }
            dl { class: "recap",
                div { class: "recap-row",
                    dt { "{labels[0]}" }
                    dd { code { "{context}" } }
                }
                if let Some(namespace) = namespace {
                    div { class: "recap-row",
                        dt { "{labels[1]}" }
                        dd { code { "{namespace}" } }
                    }
                }
                div { class: "recap-row",
                    dt { "{labels[2]}" }
                    dd {
                        "{kind} "
                        code { "{name}" }
                    }
                }
                div { class: "recap-row",
                    dt { "{labels[3]}" }
                    dd { code { "{identity}" } }
                }
            }
            div { class: "pf-fields",
                div { class: "pf-field",
                    label { r#for: REMOTE_ID, "{remote_label}" }
                    input {
                        id: REMOTE_ID,
                        r#type: "text",
                        inputmode: "numeric",
                        maxlength: "5",
                        spellcheck: "false",
                        autocomplete: "off",
                        value: "{remote_value}",
                        onmounted: move |event| {
                            let element = event.data();
                            spawn(async move {
                                let _ = element.set_focus(true).await;
                            });
                        },
                        oninput: move |event| {
                            let text = event.value();
                            edit_fields(
                                &remote_view,
                                &remote_request,
                                move |fields, request| remote_typed(fields, request, text),
                            );
                        },
                    }
                    if chips.is_empty() {
                        span { class: "pf-help", "{no_declared}" }
                    } else {
                        span { class: "pf-help pf-declared",
                            span { "{declared_label}" }
                            for (port , text , current) in chips {
                                {chip(view, &request, port, text, current)}
                            }
                        }
                    }
                }
                div { class: "pf-field",
                    label { r#for: LOCAL_ID, "{local_label}" }
                    input {
                        id: LOCAL_ID,
                        r#type: "text",
                        inputmode: "numeric",
                        maxlength: "5",
                        spellcheck: "false",
                        autocomplete: "off",
                        value: "{local_value}",
                        oninput: move |event| {
                            let text = event.value();
                            edit_fields(
                                &local_view,
                                &local_request,
                                move |fields, _| local_typed(fields, text),
                            );
                        },
                    }
                    span { class: "pf-help", "{local_hint}" }
                }
            }
            div { class: "pf-info",
                if let Some(reach) = reach {
                    p { class: "pf-reach",
                        for (index , (text , mono)) in reach.into_iter().enumerate() {
                            if mono {
                                code { key: "{index}", "{text}" }
                            } else {
                                span { key: "{index}", "{text}" }
                            }
                        }
                    }
                }
                p { "{calm}" }
            }
            if let Some(verdict) = verdict {
                p { class: "verdict", role: "alert", "{verdict}" }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| cancel(&cancel_view),
                    "{cancel_label}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    disabled: !ready,
                    "aria-disabled": waiting,
                    onclick: move |_| start(&start_view),
                    "{start_label}"
                }
            }
        }
    }
}

/// A declared port of the dialog ("80 · http"): a click makes it the remote port.
fn chip(view: &View, request: &ForwardRequest, port: u16, text: String, current: bool) -> Element {
    let click_view = view.clone();
    let click_request = request.clone();
    rsx! {
        button {
            key: "{port}",
            class: if current { "pf-chip current" } else { "pf-chip" },
            r#type: "button",
            "aria-pressed": if current { "true" } else { "false" },
            onclick: move |_| {
                edit_fields(
                    &click_view,
                    &click_request,
                    move |fields, request| remote_typed(fields, request, port.to_string()),
                );
            },
            "{text}"
        }
    }
}

// ------------------------------------------------------------------ page

/// One row of the page, as drawn.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    forward: PortForward,
    url: String,
    target: String,
    label: String,
    open: bool,
    cursor: bool,
}

/// The page of the port-forwards (the "Port-forwards" entry of "Network"): one row per
/// forward of the host, newest first, or a line saying there is none. A row shows its
/// state dot, its local URL, its object and remote port and its state word; its button
/// stops it while it runs, or removes it once it ended. A click on the row (or Enter on
/// the cursor) unfolds it: the URL (selectable, with "Copier l'URL"), the object and
/// its port, for a failure why and what kubectl said, then its actions.
pub fn page(view: &View) -> Element {
    let catalog = view.catalog();
    let forwards = &view.frame.status.forwards;
    let has_focus = view.ui.focus == Region::Table;
    // The row under the cursor ([`crate::port_forward::PortForwardUi::cursor_row`]),
    // from the forwards of this frame.
    let cursor = view
        .ui
        .port_forward
        .cursor
        .filter(|id| forwards.iter().any(|forward| forward.id == *id))
        .or_else(|| forwards.first().map(|forward| forward.id));
    let open = view.ui.port_forward.open;
    let rows: Vec<Row> = forwards
        .iter()
        .map(|forward| {
            let url = local_url(forward.local_port);
            let name = display_safe(&forward.object.name).into_owned();
            let kind = forward.kind.name();
            let port = forward.remote_port.to_string();
            let label = catalog.text_with(
                keys::PORT_FORWARD_ROW_LABEL,
                &[
                    ("state", forward.state.word()),
                    ("url", &url),
                    ("kind", kind),
                    ("name", &name),
                    ("port", &port),
                ],
            );
            Row {
                target: format!("{kind} {name} → {port}"),
                url,
                label,
                open: open == Some(forward.id),
                cursor: has_focus && cursor == Some(forward.id),
                forward: forward.clone(),
            }
        })
        .collect();
    let caption = catalog.text(keys::PORT_FORWARD_SECTION);
    let empty = catalog.text(keys::PORT_FORWARD_EMPTY);
    let mut handle = view.handles.table;
    // A screen change asked for the focus before the page was mounted.
    let focus_on_mount = has_focus && !view.ui.picker.open;
    let focus_view = view.clone();
    rsx! {
        main {
            class: "center pf-page",
            tabindex: "-1",
            "aria-label": "{caption}",
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                if focus_on_mount {
                    spawn(async move {
                        let _ = element.set_focus(true).await;
                    });
                }
            },
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        if ui.focus != Region::Table {
                            ui.focus = Region::Table;
                        }
                        Vec::new()
                    })
            },
            if rows.is_empty() {
                p { class: "pf-empty", "{empty}" }
            } else {
                div { class: "pf-list", role: "list", "aria-live": "polite",
                    for row in rows {
                        {forward_row(view, row)}
                    }
                }
            }
        }
    }
}

/// One forward of the page: its dot, URL, object and remote port, its state word when
/// it is not active, and the button that stops it (running) or removes it (ended);
/// unfolded, its panel under it.
fn forward_row(view: &View, row: Row) -> Element {
    let catalog = view.catalog();
    let id = row.forward.id;
    let state = state_class(&row.forward.state);
    let word = (row.forward.state != ForwardState::Active).then(|| row.forward.state.word());
    let running = row.forward.state.is_running();
    let (action_label, command) = if running {
        (
            catalog.text(keys::PORT_FORWARD_STOP),
            Command::StopPortForward { id },
        )
    } else {
        (
            catalog.text(keys::PORT_FORWARD_REMOVE),
            Command::RemovePortForward { id },
        )
    };
    let row_class = match (row.open, row.cursor) {
        (true, true) => "pf-row open cursor",
        (true, false) => "pf-row open",
        (false, true) => "pf-row cursor",
        (false, false) => "pf-row",
    };
    let panel = row.open.then(|| panel(view, &row));
    let toggle_view = view.clone();
    let action_view = view.clone();
    rsx! {
        div { key: "{id}", class: row_class, role: "listitem",
            div { class: "pf-line-row",
                button {
                    class: "pf-main",
                    r#type: "button",
                    "aria-label": "{row.label}",
                    "aria-expanded": if row.open { "true" } else { "false" },
                    onclick: move |_| {
                        toggle_view
                            .update(move |ui| {
                                ui.focus = Region::Table;
                                ui.port_forward.cursor = Some(id);
                                let open = ui.port_forward.open == Some(id);
                                ui.port_forward.open = (!open).then_some(id);
                                Vec::new()
                            })
                    },
                    span { class: "dot {state}" }
                    span { class: "pf-url", "{row.url}" }
                    span { class: "pf-target", "{row.target}" }
                    if let Some(word) = word {
                        span { class: "pf-state {state}", "{word}" }
                    }
                }
                button {
                    class: "icon-btn pf-act",
                    r#type: "button",
                    title: "{action_label}",
                    "aria-label": "{action_label}",
                    onclick: move |_| list_action(&action_view, command.clone()),
                    if running {
                        {icons::stop(14)}
                    } else {
                        {icons::close(14)}
                    }
                }
            }
            {panel}
        }
    }
}

/// The panel of an unfolded row: the state and the URL, the object and its port, for a
/// failure why and what kubectl said, then the actions. Its first button takes the
/// focus, Tab goes round its buttons; Escape or Enter on the row folds it.
fn panel(view: &View, row: &Row) -> Element {
    let catalog = view.catalog();
    let forward = &row.forward;
    let id = forward.id;
    let state = state_class(&forward.state);
    let word = forward.state.word();
    let element_id = url_id(id);
    let qualified = display_safe(&super::detail::qualified(&forward.object)).into_owned();
    let port = forward.remote_port.to_string();
    let target = catalog.text_with(
        keys::PORT_FORWARD_TARGET,
        &[
            ("kind", forward.kind.name()),
            ("name", &qualified),
            ("port", &port),
        ],
    );
    let (failure, output) = match &forward.state {
        ForwardState::Failed {
            code,
            params,
            stderr,
        } => {
            let lines: Vec<String> = stderr
                .iter()
                .take(crate::port_forward::OUTPUT_LINES)
                .map(|line| display_safe(line).into_owned())
                .collect();
            (
                Some(super::protected::reason_text(view, *code, params)),
                (!lines.is_empty()).then(|| lines.join("\n")),
            )
        }
        _ => (None, None),
    };
    let output_caption = catalog.text(keys::PORT_FORWARD_OUTPUT);
    let copy_label = catalog.text(keys::PORT_FORWARD_COPY_URL);
    let open_label = catalog.text(keys::PORT_FORWARD_OPEN);
    let stop_label = catalog.text(keys::PORT_FORWARD_STOP);
    let restart_label = catalog.text(keys::PORT_FORWARD_RESTART);
    let remove_label = catalog.text(keys::PORT_FORWARD_REMOVE);
    let copied = super::banner::copied_text(view, &element_id);
    let active = forward.state == ForwardState::Active;
    let running = forward.state.is_running();
    let url = row.url.clone();
    let object: ObjectKey = forward.object.clone();
    let (remote, local) = (forward.remote_port, forward.local_port);
    // The buttons in Tab order: "Copier l'URL", then two actions (one while starting).
    let count = panel_buttons(&forward.state);
    let handles = view.handles;
    let copy_view = view.clone();
    let stop_view = view.clone();
    let restart_view = view.clone();
    let remove_view = view.clone();
    rsx! {
        div { class: "pf-panel", role: "group", "aria-label": "{row.label}",
            p { class: "pf-panel-head",
                span { class: "pf-state {state}", "{word}" }
                code { id: "{element_id}", class: "selectable", "{url}" }
                button {
                    class: "icon-btn",
                    r#type: "button",
                    title: "{copy_label}",
                    "aria-label": "{copy_label}",
                    onmounted: move |event| {
                        let element = event.data();
                        remember_button(handles, 0, element.clone());
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    onkeydown: move |event| tab_in_row(handles, &event, 0, count),
                    onclick: move |_| super::banner::copy_command(&copy_view, &url_id(id)),
                    {icons::copy(14)}
                }
            }
            p { class: "pf-panel-target", "{target}" }
            if let Some(failure) = failure {
                p { class: "pf-failure", "{failure}" }
            }
            if let Some(output) = output {
                p { class: "pf-output-caption", "{output_caption}" }
                // A reversed column: it opens scrolled to the last line.
                pre { class: "pf-output",
                    span { "{output}" }
                }
            }
            div { class: "pf-panel-actions",
                if active {
                    a {
                        class: "btn small",
                        href: "{row.url}",
                        rel: "noreferrer",
                        onmounted: move |event| remember_button(handles, 1, event.data()),
                        onkeydown: move |event| tab_in_row(handles, &event, 1, count),
                        {icons::external(14)}
                        "{open_label}"
                    }
                }
                if running {
                    button {
                        class: "btn small",
                        r#type: "button",
                        onmounted: move |event| remember_button(handles, count - 1, event.data()),
                        onkeydown: move |event| tab_in_row(handles, &event, count - 1, count),
                        onclick: move |_| list_action(&stop_view, Command::StopPortForward { id }),
                        {icons::stop(14)}
                        "{stop_label}"
                    }
                } else {
                    button {
                        class: "btn small",
                        r#type: "button",
                        onmounted: move |event| remember_button(handles, 1, event.data()),
                        onkeydown: move |event| tab_in_row(handles, &event, 1, count),
                        onclick: move |_| {
                            list_action(
                                &restart_view,
                                crate::port_forward::request(&object, Some(remote), Some(local)),
                            )
                        },
                        {icons::forward(14)}
                        "{restart_label}"
                    }
                    button {
                        class: "btn small",
                        r#type: "button",
                        onmounted: move |event| remember_button(handles, 2, event.data()),
                        onkeydown: move |event| tab_in_row(handles, &event, 2, count),
                        onclick: move |_| list_action(&remove_view, Command::RemovePortForward { id }),
                        {icons::close(14)}
                        "{remove_label}"
                    }
                }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
            }
        }
    }
}

/// How many buttons the panel of a forward in `state` has: "Copier l'URL", then
/// "Ouvrir dans le navigateur" and "Arrêter" while active, "Arrêter" while starting,
/// "Relancer…" and "Retirer" once ended.
fn panel_buttons(state: &ForwardState) -> usize {
    match state {
        ForwardState::Starting => 2,
        ForwardState::Active | ForwardState::Failed { .. } | ForwardState::Stopped => 3,
    }
}

/// The button Tab moves to from button `index` of `count` (Shift+Tab: `back`), wrapping
/// at both ends.
fn cycle(index: usize, count: usize, back: bool) -> usize {
    let count = count.max(1);
    if back {
        (index + count - 1) % count
    } else {
        (index + 1) % count
    }
}

/// Remembers button `index` of the unfolded row.
fn remember_button(handles: Handles, index: usize, element: Rc<MountedData>) {
    let mut buttons = handles.forward_buttons;
    buttons.write().insert(index, element);
}

/// Gives the focus to button `index` of the unfolded row (best effort).
fn focus_button(handles: Handles, index: usize) {
    let element = handles.forward_buttons.peek().get(&index).cloned();
    if let Some(element) = element {
        spawn(async move {
            let _ = element.set_focus(true).await;
        });
    }
}

/// Tab on button `index` of the unfolded row: the focus goes to the next button
/// (Shift+Tab: the previous one), round the row; the key goes no further.
fn tab_in_row(handles: Handles, event: &KeyboardEvent, index: usize, count: usize) {
    let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
    if input.key != KeyName::Tab {
        return;
    }
    event.prevent_default();
    event.stop_propagation();
    focus_button(handles, cycle(index, count, input.shift));
}

/// The keys while a row is unfolded, the focus elsewhere than on its buttons (they take
/// Tab themselves); returns whether one was. Escape goes on to the reducer (which folds
/// it and gives the focus back to the region); Tab brings the focus back to its first
/// button (Shift+Tab: its last); every other key is held, so that neither a window
/// shortcut nor a key of the page acts. Enter and Space keep their default action on a
/// focused button.
pub fn row_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let open = view.state.peek().port_forward.open;
    let Some(id) = open else {
        return false;
    };
    if input.key == KeyName::Escape {
        return false;
    }
    if input.key == KeyName::Tab {
        event.prevent_default();
        let count = view
            .frame
            .status
            .forwards
            .iter()
            .find(|forward| forward.id == id)
            .map_or(1, |forward| panel_buttons(&forward.state));
        focus_button(view.handles, if input.shift { count - 1 } else { 0 });
    }
    true
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use dioxus::dioxus_core::ScopeId;
    use kd_api::port_forward::ForwardKind;
    use kd_api::resources::ResourceId;
    use kd_api::{Code, Kind, Params};
    use kd_catalog::Catalog;

    use super::*;
    use crate::fixture;
    use crate::state::UiState;
    use crate::ui::{AppContext, Handles, WashTracker};

    /// The forwards the harness draws; the test changes them between two renders.
    #[derive(Clone)]
    struct Rows(Rc<RefCell<Vec<PortForward>>>);

    /// Draws the page alone on the forwards in [`Rows`], with the UI state the test
    /// gives.
    #[component]
    fn Harness() -> Element {
        let app = use_context::<AppContext>();
        let rows = use_context::<Rows>();
        let state = use_signal(|| app.initial.clone());
        let handles = use_hook(Handles::new);
        let wash = use_hook(|| Rc::new(RefCell::new(WashTracker::default())));
        let data = app.source.initial_data();
        let host_data = use_signal(|| data.clone());
        let mut frame = app.source.frame();
        let mut status = (*frame.status).clone();
        status.forwards = rows.0.borrow().clone();
        frame.status = Arc::new(status);
        page(&View {
            frame,
            ui: state(),
            data,
            host_data,
            app,
            state,
            handles,
            wash,
        })
    }

    fn forward(id: u64, local_port: u16, state: ForwardState) -> PortForward {
        PortForward {
            id,
            object: ObjectKey::namespaced(
                Kind::Resource(ResourceId::of("", "services")),
                "payments",
                "api",
            ),
            kind: ForwardKind::Service,
            local_port,
            remote_port: 80,
            state,
        }
    }

    fn failed() -> ForwardState {
        ForwardState::Failed {
            code: Code::PortForwardLostConnection,
            params: Params::new(),
            stderr: vec!["error: lost connection to pod".to_string()],
        }
    }

    fn rerender(dom: &mut VirtualDom) -> String {
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        dioxus_ssr::render(dom)
    }

    /// Tab goes round the buttons of an unfolded row, both ways; a starting forward has
    /// two ("Copier l'URL", "Arrêter"), the others three.
    #[test]
    fn tab_goes_round_the_unfolded_row() {
        let active = panel_buttons(&ForwardState::Active);
        assert_eq!(active, 3);
        assert_eq!(panel_buttons(&ForwardState::Starting), 2);
        assert_eq!(panel_buttons(&failed()), 3);
        assert_eq!(cycle(0, active, false), 1);
        assert_eq!(cycle(2, active, false), 0, "past the last: the first");
        assert_eq!(cycle(0, active, true), 2, "before the first: the last");
        assert_eq!(cycle(1, 2, true), 0);
    }

    /// The page is diffed in place by id: one row added on top and one removed keep
    /// the keyed diff whole, and the rows show their full URLs in the new order; the
    /// row under the keyboard cursor carries it, the unfolded one shows its panel (the
    /// reason of a failure, what kubectl said, "Relancer…" and "Retirer"); with no
    /// forward the page says so.
    #[test]
    fn the_forwards_page_rerenders_by_id() {
        let mut initial = UiState {
            screen: crate::state::Screen::PortForwards,
            ..UiState::default()
        };
        initial.port_forward.cursor = Some(3);
        initial.port_forward.open = Some(2);
        let context = AppContext {
            source: crate::source::Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial,
            downloads: None,
        };
        let rows = Rows(Rc::new(RefCell::new(vec![
            forward(2, 9090, failed()),
            forward(1, 8080, ForwardState::Active),
        ])));
        let mut dom = VirtualDom::new(Harness)
            .with_root_context(context)
            .with_root_context(rows.clone());
        let _ = dom.rebuild_to_vec();
        let before = rerender(&mut dom);
        assert!(
            before.contains("http://127.0.0.1:9090") && before.contains("http://127.0.0.1:8080")
        );
        *rows.0.borrow_mut() = vec![
            forward(3, 5432, ForwardState::Starting),
            forward(2, 9090, failed()),
        ];
        let after = rerender(&mut dom);
        assert!(
            after.contains("aria-label=\"Redirections de port\""),
            "{after}"
        );
        let third = after.find("http://127.0.0.1:5432").expect("the new row");
        let second = after.find("http://127.0.0.1:9090").expect("the failed row");
        assert!(third < second, "newest first");
        assert!(
            !after.contains("http://127.0.0.1:8080"),
            "the removed row is gone"
        );
        assert!(after.contains("class=\"pf-row cursor\""), "{after}");
        assert_eq!(after.matches("class=\"pf-panel\"").count(), 1, "{after}");
        assert!(
            after.contains("error: lost connection to pod")
                && after.contains(">Relancer…<")
                && after.contains(">Retirer<"),
            "{after}"
        );

        *rows.0.borrow_mut() = Vec::new();
        let empty = rerender(&mut dom);
        assert!(empty.contains("class=\"pf-empty\""), "{empty}");
        assert!(!empty.contains("pf-row"), "{empty}");
    }
}
