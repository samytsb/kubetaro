//! The panel of the shells ([`crate::shell_panel`]), at the bottom of the main panel: the
//! line of the tabs, the terminal of the one shown, then, once it ended, why.
//!
//! The terminal ([`Screen`]) is a component of its own, with its own wake-ups: a program
//! that writes draws the terminal again, never the window. Its text comes from
//! [`kd_shell::pod_shell::PodShells`] at each drawing and is kept nowhere else.
//!
//! What the characters are typed in is a text field nobody sees, on the cursor, so that the
//! system opens what it composes with at the right place. A layer over the text takes the
//! mouse: the terminal has its own selection, since the text under it changes all the time.

use std::sync::Arc;
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use dioxus::html::geometry::WheelDelta;
use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use kd_api::Command;
use kd_api::pod_shell::{
    ShellId, ShellState, ShellSummary, TerminalLine, TerminalPoint, TerminalRun, TerminalSize,
    TerminalView,
};
use kd_api::protected::{ExecFacts, ProtectedAction};
use kd_catalog::keys as text;
use kd_catalog::pod_shell::keys;
use kd_shell::pod_shell::PodShells;
use kd_tokens::room::Light;
use tokio::sync::Notify;

use super::debug_shell::check_command;
use super::{View, icons};
use crate::debug_shell::{next, step_line};
use crate::keys::{KeyInput, KeyName, named};
use crate::shell_panel::screen::{
    PROBE_CELLS, ROW_PX, Scroll, Selection, fits, look, notch_pixels, point_at, scrolled,
    wheel_lines,
};
use crate::shell_panel::typing::{Field, Press, TerminalKey, press, wheel_bytes};
use crate::shell_panel::{self as panel, Mark, end_line, tab_name};
use crate::shortcuts::Stroke;
use crate::state::UiState;
use crate::text::{display_safe, middle_truncate};

/// The element the selected text is copied from, where the webview copies it.
const COPY_ELEMENT_ID: &str = "shell-selection";

/// The command that checks the right a debug shell lacks (the webview copies it).
const COMMAND_ID: &str = "shell-check-command";

/// The longest name of a Pod in a tab, in characters.
const TAB_NAME_CHARS: usize = 28;

/// The time between two drawings of a terminal: about 60 a second, however fast the program
/// writes.
const FRAME: Duration = Duration::from_millis(16);

/// The line of the popup that says why the shell opens in the terminal of the user, when
/// that is the only place.
pub fn popup_note(view: &View, facts: &ExecFacts) -> Element {
    if facts.in_app() {
        return rsx! {};
    }
    let line = view.catalog().text(if facts.program.is_none() {
        keys::TERMINAL_DEBUG
    } else {
        keys::TERMINAL_OFFLINE
    });
    rsx! {
        p { class: "note", "{line}" }
    }
}

/// Reads the list of the shells again, and does what follows a change of it.
fn read_list(view: &View) {
    let tabs = view.app.source.shells().list();
    view.update(|ui| panel::take_list(ui, tabs));
}

/// Closes the shell `id`, running or not: its cross says so.
fn close(view: &View, id: ShellId) {
    view.app.source.shells().close(id);
    read_list(view);
}

/// The panel (nothing without a shell).
pub fn render(view: &View) -> Element {
    let shells = &view.ui.shells;
    let Some(shown) = shells.shown() else {
        return rsx! {};
    };
    let label = view.catalog().text(keys::PANEL);
    let class = match (shells.open(), shells.tall) {
        (false, _) => "shells folded",
        (true, true) => "shells tall",
        (true, false) => "shells",
    };
    rsx! {
        section { class: class, "aria-label": "{label}",
            // The panel keeps the keys of its own buttons: Enter would open the selected row.
            onkeydown: move |event: KeyboardEvent| {
                let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
                let own = matches!(input.key, KeyName::Enter | KeyName::Tab) || input.is_char(" ");
                if own && !input.command && !input.alt {
                    event.stop_propagation();
                }
            },
            {head(view)}
            if shells.open() {
                {body(view, shown)}
            }
        }
    }
}

/// The line of the tabs, then what the panel does.
fn head(view: &View) -> Element {
    let catalog = view.catalog();
    let shells = &view.ui.shells;
    let label = catalog.text(keys::PANEL);
    let tabs: Vec<Element> = shells
        .tabs
        .iter()
        .map(|tab| tab_element(view, tab))
        .collect();
    let (size_key, size_icon) = if shells.covers() {
        (keys::REDUCE, icons::collapse(15))
    } else {
        (keys::ENLARGE, icons::expand(15))
    };
    let size_label = catalog.text(size_key);
    let fold_label = catalog.text(if shells.folded {
        keys::UNFOLD
    } else {
        keys::FOLD
    });
    let (stroke, cap_label) = if shells.focused {
        (Stroke::ShiftEscape, catalog.text(keys::LEAVE))
    } else {
        (
            Stroke::CommandDigit(panel::DIGIT),
            catalog.text(keys::ENTER),
        )
    };
    let cap = view.cap(stroke);
    let chevron = if shells.folded {
        "sh-chev up"
    } else {
        "sh-chev"
    };
    let (cap_view, size_view, fold_view) = (view.clone(), view.clone(), view.clone());
    rsx! {
        div { class: "sh-head",
            div { class: "sh-tabs", role: "tablist", "aria-label": "{label}", {tabs.into_iter()} }
            div { class: "sh-tools",
                button {
                    class: "sh-cap",
                    r#type: "button",
                    title: "{cap_label}",
                    "aria-label": "{cap_label}",
                    // The terminal keeps the keyboard until the click says who has it.
                    onmousedown: move |event| event.prevent_default(),
                    onclick: move |_| {
                        cap_view
                            .update(|ui| {
                                if ui.shells.focused {
                                    panel::leave(ui)
                                } else {
                                    panel::enter(ui).unwrap_or_default()
                                }
                            });
                    },
                    span { class: "kbd", "{cap}" }
                }
                button {
                    class: "icon-btn",
                    r#type: "button",
                    title: "{size_label}",
                    "aria-label": "{size_label}",
                    onclick: move |_| size_view.update(panel::toggle_tall),
                    {size_icon}
                }
                button {
                    class: "icon-btn",
                    r#type: "button",
                    title: "{fold_label}",
                    "aria-label": "{fold_label}",
                    "aria-expanded": if shells.folded { "false" } else { "true" },
                    onclick: move |_| fold_view.update(panel::toggle_fold),
                    span { class: chevron, {icons::chevron(15)} }
                }
            }
        }
    }
}

/// The arrows on a tab: the one beside it is shown, and has the focus.
fn step(view: &View, forward: bool) {
    view.update(|ui| {
        panel::step_tab(ui, forward);
        Vec::new()
    });
    let active = view.state.peek().shells.active;
    let tab = active.and_then(|id| view.handles.shell_tabs.peek().get(&id).cloned());
    if let Some(tab) = tab {
        spawn(async move {
            let _ = tab.set_focus(true).await;
        });
    }
}

/// One tab: the state of the shell, the Pod, the container, a cross.
fn tab_element(view: &View, tab: &ShellSummary) -> Element {
    let catalog = view.catalog();
    let id = tab.id;
    let on = view.ui.shells.active == Some(id);
    let name = tab_name(tab);
    let pod = display_safe(&tab.pod.name).into_owned();
    let pod = middle_truncate(&pod, TAB_NAME_CHARS).into_owned();
    let container = panel::tab_container(tab);
    let runs = tab
        .debug
        .as_ref()
        .map_or(&tab.program, |debug| &debug.image);
    let runs = display_safe(runs);
    let place = match tab.pod.namespace.as_deref() {
        Some(namespace) => format!("{}/{name} · {runs}", display_safe(namespace)),
        None => name.clone(),
    };
    let close_label = catalog.text_with(keys::CLOSE, &[("shell", &name)]);
    let mark = Mark::of(&tab.state).class();
    let (show_view, step_view, close_view) = (view.clone(), view.clone(), view.clone());
    let mut handles = view.handles;
    rsx! {
        div { key: "{id}", class: if on { "sh-tab on" } else { "sh-tab" },
            button {
                class: "sh-pick",
                r#type: "button",
                role: "tab",
                "aria-selected": if on { "true" } else { "false" },
                // One Tab stop, then the arrows.
                tabindex: if on { "0" } else { "-1" },
                title: "{place}",
                onclick: move |_| show_view.update(|ui| panel::show(ui, id)),
                onkeydown: move |event: KeyboardEvent| {
                    let forward = match event.key() {
                        Key::ArrowRight => true,
                        Key::ArrowLeft => false,
                        _ => return,
                    };
                    event.prevent_default();
                    event.stop_propagation();
                    step(&step_view, forward);
                },
                onmounted: move |event| {
                    handles.shell_tabs.write().insert(id, event.data());
                },
                span { class: mark, "aria-hidden": "true" }
                span { class: "sh-pod", "{pod}" }
                span { class: "sh-box", "{container}" }
            }
            button {
                class: "sh-x",
                r#type: "button",
                title: "{close_label}",
                "aria-label": "{close_label}",
                onclick: move |_| close(&close_view, id),
                {icons::close(13)}
            }
        }
    }
}

/// What the terminal asks the rest of the window for.
#[derive(Clone, PartialEq, Eq)]
enum Ask {
    /// It took the keyboard, or lost it.
    Focused(bool),
    /// ⇧Esc.
    Leave,
    /// ⌘5.
    Next,
    /// Enter once the program ended.
    Close,
    /// The selected text goes to the clipboard.
    Copy(String),
}

/// The terminal of `shown`, and why it ended.
fn body(view: &View, shown: &ShellSummary) -> Element {
    let catalog = view.catalog();
    let id = shown.id;
    let name = tab_name(shown);
    let label = catalog.text_with(keys::TERMINAL, &[("shell", &name)]);
    let waiting = match shown.state {
        ShellState::Starting(step) => Some(step_line(catalog, shown, step)),
        ShellState::Connecting => {
            let container = panel::tab_container(shown);
            Some(catalog.text_with(keys::CONNECTING, &[("container", &container)]))
        }
        ShellState::Open | ShellState::Ended(_) => None,
    };
    let ask_view = view.clone();
    let ask = move |ask: Ask| match ask {
        Ask::Focused(focused) => {
            let mut state = ask_view.state;
            if state.peek().shells.focused != focused {
                state.with_mut(|ui| ui.shells.focused = focused);
            }
        }
        Ask::Leave => ask_view.update(panel::leave),
        Ask::Next => ask_view.update(|ui| panel::enter(ui).unwrap_or_default()),
        Ask::Close => close(&ask_view, id),
        Ask::Copy(text) => super::banner::copy_text(&ask_view, COPY_ELEMENT_ID, &text, |_| {}),
    };
    rsx! {
        div { class: "sh-body",
            // A terminal of its own for each shell: what is selected, how far it is
            // scrolled and what is half typed belong to it.
            Screen {
                key: "{id}",
                shells: view.app.source.shells(),
                id,
                runs: shown.runs(),
                light: view.ui.light.shown(),
                focused: view.ui.shells.focused,
                label,
                waiting,
                to_end: catalog.text(keys::TO_END),
                handle: view.handles.shell,
                state: view.state,
                ask,
            }
            {ending(view, shown)}
        }
    }
}

/// Why the shell ended, what the cluster said, and what to do then: the same popup as `s`,
/// which asks again. Nothing while it runs.
fn ending(view: &View, shown: &ShellSummary) -> Element {
    let catalog = view.catalog();
    let Some(line) = end_line(catalog, shown) else {
        return rsx! {};
    };
    let class = if line.failed {
        "sh-end failed"
    } else {
        "sh-end"
    };
    let close_label = catalog.text(text::ACTION_CLOSE);
    let debug = shown.debug.as_ref();
    let container = debug.map_or(&shown.container, |debug| &debug.target);
    let again = next(shown).map(|(shell, label)| {
        let action = ProtectedAction::Exec {
            pod: shown.pod.clone(),
            container: container.clone(),
            shell,
            language: view.ui.language.code().to_string(),
        };
        (catalog.text(label), action)
    });
    // The image the user asked for, to correct it or to try it again.
    let image = debug
        .filter(|debug| debug.ours)
        .map(|debug| debug.image.clone());
    let command = line
        .command
        .as_ref()
        .map(|command| check_command(view, COMMAND_ID, command));
    let id = shown.id;
    let (again_view, close_view) = (view.clone(), view.clone());
    rsx! {
        div { class: class, role: "status",
            div { class: "sh-why",
                p { "{line.text}" }
                {command}
                if let Some(detail) = line.detail {
                    p { class: "sh-said selectable", "{detail}" }
                }
            }
            if let Some((label, action)) = again {
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| {
                        let command = Command::RequestProtectedAction {
                            action: action.clone(),
                        };
                        let image = image.clone();
                        again_view
                            .update(move |ui| {
                                ui.protected.debug_retry = image;
                                Vec::new()
                            });
                        super::protected::send(&again_view.app.source, &again_view.frame, command);
                    },
                    "{label}"
                }
            }
            button {
                class: "btn small",
                r#type: "button",
                onclick: move |_| close(&close_view, id),
                "{close_label}"
                span { class: "kbd", "aria-hidden": "true", {view.cap(Stroke::Enter)} }
            }
        }
    }
}

/// Wakes the terminal when its shell wrote something: at once, then every [`FRAME`] at
/// most, the last change always seen. The thread ends when another terminal is drawn, or
/// with the host.
fn wake_on_output(shells: &PodShells) -> Arc<Notify> {
    let notify = Arc::new(Notify::new());
    let (sender, receiver) = sync_channel::<()>(1);
    shells.watch(move || {
        // Full: a drawing is due already.
        let _ = sender.try_send(());
    });
    let woken = Arc::clone(&notify);
    let spawned = std::thread::Builder::new()
        .name("kd-ui-shell".to_string())
        .spawn(move || {
            while receiver.recv().is_ok() {
                woken.notify_one();
                std::thread::sleep(FRAME);
            }
        });
    // Without this thread, the terminal is drawn again at the next key.
    drop(spawned);
    notify
}

/// What the terminal on screen keeps between two drawings.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Local {
    /// The first line shown; `None` follows the end.
    top: Option<u64>,
    /// What is selected.
    selection: Option<Selection>,
    /// The corner of the view in the window, while the button is held.
    held: Option<(f64, f64)>,
    /// The mouse selects: it left the place where the button went down.
    dragging: bool,
    /// The width of a cell, in pixels (0: not measured).
    cell: f64,
    /// The size of the view, in pixels.
    space: (f64, f64),
    /// What is left of the movement of the wheel.
    rest: f64,
}

/// The terminal of one shell.
#[component]
fn Screen(
    shells: PodShells,
    id: ShellId,
    /// The program runs: the keys are its own.
    runs: bool,
    /// The mode: the exact colours are moved until they read on its ground.
    light: Light,
    /// The terminal has the keyboard.
    focused: bool,
    /// Its accessible name.
    label: String,
    /// "Connecting to…", before the program runs.
    waiting: Option<String>,
    /// "Back to the end".
    to_end: String,
    /// Where the field is remembered, to give it the focus.
    handle: Signal<Option<std::rc::Rc<MountedData>>>,
    /// The state of the window (read when the field comes on screen).
    state: Signal<UiState>,
    ask: EventHandler<Ask>,
) -> Element {
    let mut revision = use_signal(|| 0_u64);
    let mut local = use_signal(Local::default);
    let mut field = use_signal(Field::default);
    let watched = shells.clone();
    use_hook(move || {
        let notify = wake_on_output(&watched);
        spawn(async move {
            loop {
                notify.notified().await;
                revision += 1;
            }
        });
    });
    // Reading it subscribes this component to the output of the shell.
    let _ = revision();
    let now = local();
    let view = shells.view(id, now.top).unwrap_or_default();
    let modes = view.modes;
    let size = fits(now.space.0, now.space.1, now.cell).unwrap_or_default();

    let sized = shells.clone();
    let measure = move |change: &dyn Fn(&mut Local)| {
        let before = *local.peek();
        let mut next = before;
        change(&mut next);
        if next == before {
            return;
        }
        // The lines are cut elsewhere: what was selected is not there any more.
        next.selection = None;
        local.set(next);
        if let Some(size) = fits(next.space.0, next.space.1, next.cell) {
            sized.resize(size);
        }
    };
    let (mut measure_view, mut measure_cell) = (measure.clone(), measure);

    // Bytes typed: the terminal comes back to its end, and nothing is selected any more.
    let typed_in = shells.clone();
    let send = move |bytes: Vec<u8>| {
        if bytes.is_empty() {
            return;
        }
        typed_in.send(id, bytes);
        local.with_mut(|local| {
            local.top = None;
            local.selection = None;
        });
    };
    let (mut send_key, mut send_text, mut send_composed, mut send_wheel) =
        (send.clone(), send.clone(), send.clone(), send);

    let copied = now.selection.map(|selection| {
        let (from, to) = selection.ends();
        (from, to)
    });
    let copy_from = shells.clone();
    let copy = move || {
        let Some((from, to)) = copied else {
            return;
        };
        ask.call(Ask::Copy(copy_from.text(id, from, to)));
    };
    let copy_text = copied
        .filter(|_| crate::clipboard::COPIES_IN_WEBVIEW && !now.dragging)
        .map(|(from, to)| shells.text(id, from, to));

    let rows: Vec<Element> = view
        .lines
        .iter()
        .zip(view.first..)
        .map(|(line, number)| {
            let marked = now
                .selection
                .and_then(|selection| selection.span(number, size.cols));
            rsx! {
                Row { key: "{number}", line: Arc::clone(line), marked, light }
            }
        })
        .collect();
    let cursor = view.cursor.filter(|_| runs && waiting.is_none());
    let (at_row, at_cell) = cursor.map_or((0, 0), |cursor| (cursor.line - view.first, cursor.cell));
    let at_top = at_row as f64 * ROW_PX;
    let under = cursor
        .and_then(|cursor| char_at(&view, cursor))
        .unwrap_or(' ');
    let scrolled_up = now.top.is_some_and(|top| top < view.newest);
    let probe = "0".repeat(PROBE_CELLS);
    let value = field.read().value().to_string();

    let (scroll_view, wheel_view) = (view.clone(), view.clone());
    let (word_view, press_view, all_view) = (view.clone(), view.clone(), view.clone());
    let move_view = view.clone();
    let drag_shells = shells.clone();
    let focus_field = move || {
        if let Some(element) = handle.peek().clone() {
            spawn(async move {
                let _ = element.set_focus(true).await;
            });
        }
    };
    rsx! {
        div {
            class: if focused { "sh-screen has-focus" } else { "sh-screen" },
            div {
                class: "sh-view",
                onresize: move |event| {
                    // The window root hears it too otherwise, and takes the size of the
                    // terminal for its own: the sidebar folds and unfolds without end.
                    event.stop_propagation();
                    if let Ok(size) = event.get_content_box_size() {
                        measure_view(&|local: &mut Local| local.space = (size.width, size.height));
                    }
                },
                span {
                    class: "sh-probe",
                    "aria-hidden": "true",
                    onresize: move |event| {
                        event.stop_propagation();
                        if let Ok(size) = event.get_content_box_size() {
                            measure_cell(
                                &|local: &mut Local| local.cell = size.width / PROBE_CELLS as f64,
                            );
                        }
                    },
                    "{probe}"
                }
                {rows.into_iter()}
                if cursor.is_some() {
                    span { class: "sh-cursor", "aria-hidden": "true", left: "{at_cell}ch", top: "{at_top}px", "{under}" }
                }
                if let Some(waiting) = &waiting {
                    p { class: "sh-wait", role: "status", "{waiting}" }
                }
                textarea {
                    class: "sh-field",
                    "aria-label": "{label}",
                    rows: "1",
                    wrap: "off",
                    autocomplete: "off",
                    autocapitalize: "off",
                    "autocorrect": "off",
                    spellcheck: "false",
                    "writingsuggestions": "false",
                    left: "{at_cell}ch",
                    top: "{at_top}px",
                    value: "{value}",
                    onmounted: move |event| {
                        handle.set(Some(event.data()));
                        if state.peek().shells.focused {
                            focus_field();
                        }
                    },
                    onfocus: move |_| ask.call(Ask::Focused(true)),
                    onblur: move |_| ask.call(Ask::Focused(false)),
                    // No key leaves the terminal: the window has its own.
                    onkeydown: move |event: KeyboardEvent| {
                        event.stop_propagation();
                        field.with_mut(Field::key);
                        let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
                        let key = TerminalKey {
                            digit: input.digit,
                            repeat: event.is_auto_repeating(),
                            composing: event.is_composing(),
                            ..TerminalKey::new(named(&event.key(), event.code()), event.modifiers())
                        };
                        let act = press(&key, modes, runs);
                        if !matches!(act, Press::Field | Press::System) {
                            event.prevent_default();
                        }
                        match act {
                            Press::Send(bytes) => send_key(bytes),
                            Press::Field | Press::System | Press::Nothing => {}
                            Press::Scroll(by) => {
                                local.with_mut(|local| local.top = scrolled(&scroll_view, by));
                            }
                            Press::Copy => copy(),
                            Press::SelectAll => {
                                local.with_mut(|local| local.selection = Some(Selection::all(&all_view)));
                            }
                            Press::Leave => ask.call(Ask::Leave),
                            Press::Next => ask.call(Ask::Next),
                            Press::Close => ask.call(Ask::Close),
                        }
                    },
                    oncompositionstart: move |_| field.with_mut(Field::compose),
                    oncompositionend: move |_| {
                        let bytes = field.with_mut(|field| field.composed(modes));
                        send_composed(bytes);
                    },
                    onpaste: move |_| field.with_mut(Field::paste),
                    oninput: move |event| {
                        let bytes = field.with_mut(|field| field.changed(&event.value(), modes));
                        // The field of a shell that ended takes nothing.
                        if runs {
                            send_text(bytes);
                        }
                    },
                }
                // The mouse: over the text, so that a place is always read from its corner.
                div {
                    class: "sh-mouse",
                    onmousedown: move |event: MouseEvent| {
                        // The field keeps the focus.
                        event.prevent_default();
                        focus_field();
                        if event.trigger_button() != Some(MouseButton::Primary) {
                            return;
                        }
                        let (inside, window) = (event.element_coordinates(), event.client_coordinates());
                        let at = point_at(&press_view, size, now.cell, inside.x, inside.y);
                        local
                            .with_mut(|local| {
                                local.held = Some((window.x - inside.x, window.y - inside.y));
                                local.selection = event
                                    .modifiers()
                                    .contains(Modifiers::SHIFT)
                                    .then_some(local.selection)
                                    .flatten()
                                    .map(|selection| Selection { head: at, ..selection });
                                if local.selection.is_none() {
                                    local.selection = Some(Selection { anchor: at, head: at });
                                }
                            });
                    },
                    // The shield comes with the first move only: a double click must begin and
                    // end on this layer.
                    onmousemove: move |event: MouseEvent| {
                        if local.peek().held.is_none() {
                            return;
                        }
                        let inside = event.element_coordinates();
                        let at = point_at(&move_view, size, now.cell, inside.x, inside.y);
                        if local.peek().selection.is_some_and(|selection| selection.head != at) {
                            local.with_mut(|local| local.dragging = true);
                        }
                    },
                    onmouseup: move |_| release(local),
                    ondoubleclick: move |event: MouseEvent| {
                        let inside = event.element_coordinates();
                        let at = point_at(&word_view, size, now.cell, inside.x, inside.y);
                        local.with_mut(|local| local.selection = Selection::word(&word_view, at));
                    },
                    onwheel: move |event: WheelEvent| {
                        event.prevent_default();
                        let delta = match event.delta() {
                            WheelDelta::Pixels(delta) => delta.y,
                            WheelDelta::Lines(delta) => notch_pixels(delta.y / 3.0),
                            WheelDelta::Pages(delta) => delta.y * now.space.1,
                        };
                        let lines = local.with_mut(|local| wheel_lines(&mut local.rest, delta));
                        if lines == 0 {
                            return;
                        }
                        if modes.full_screen {
                            send_wheel(wheel_bytes(lines, modes));
                        } else {
                            local
                                .with_mut(|local| {
                                    local.top = scrolled(&wheel_view, Scroll::Lines(lines));
                                });
                        }
                    },
                }
            }
            if scrolled_up {
                button {
                    class: "sh-to-end",
                    r#type: "button",
                    onmousedown: move |event| event.prevent_default(),
                    onclick: move |_| local.with_mut(|local| local.top = None),
                    {icons::arrow_down(12)}
                    "{to_end}"
                }
            }
            if let Some(text) = copy_text {
                pre { id: COPY_ELEMENT_ID, class: "copy-source selectable", "aria-hidden": "true", "{text}" }
            }
            if let Some(corner) = now.held.filter(|_| now.dragging) {
                {drag_shield(local, drag_shells, id, size, corner)}
            }
        }
    }
}

/// The button is up: a click alone selects nothing.
fn release(mut local: Signal<Local>) {
    local.with_mut(|local| {
        local.held = None;
        local.dragging = false;
        local.selection = local
            .selection
            .filter(|selection| selection.anchor != selection.head);
    });
}

/// While the mouse selects, the whole window follows it: it may leave the terminal. Over
/// or under it, the terminal scrolls.
fn drag_shield(
    mut local: Signal<Local>,
    shells: PodShells,
    id: ShellId,
    size: TerminalSize,
    corner: (f64, f64),
) -> Element {
    rsx! {
        div {
            class: "sh-shield",
            onmousemove: move |event: MouseEvent| {
                let at = event.client_coordinates();
                let (x, y) = (at.x - corner.0, at.y - corner.1);
                let now = *local.peek();
                let Some(mut view) = shells.view(id, now.top) else {
                    return;
                };
                let height = f64::from(size.rows) * ROW_PX;
                let past = if y < 0.0 { -1 } else { i64::from(y > height) };
                let top = if past == 0 { now.top } else { scrolled(&view, Scroll::Lines(past)) };
                if top != now.top {
                    view = shells.view(id, top).unwrap_or(view);
                }
                let head = point_at(&view, size, now.cell, x, y);
                local
                    .with_mut(|local| {
                        local.top = top;
                        if let Some(selection) = local.selection.as_mut() {
                            selection.head = head;
                        }
                    });
            },
            onmouseup: move |_| release(local),
            onmouseleave: move |_| release(local),
        }
    }
}

/// The character at `at`, as the cursor draws it again.
fn char_at(view: &TerminalView, at: TerminalPoint) -> Option<char> {
    let index = usize::try_from(at.line.checked_sub(view.first)?).ok()?;
    let mut left = at.cell;
    for run in &view.lines.get(index)?.runs {
        if left >= run.cells {
            left -= run.cells;
        } else if run.placed {
            return run.text.chars().next();
        } else {
            return run.text.chars().nth(usize::from(left));
        }
    }
    None
}

/// One line. It is drawn again only when its text or what is selected in it changed.
#[component]
fn Row(line: Arc<TerminalLine>, marked: Option<(u16, u16)>, light: Light) -> Element {
    let runs: Vec<Element> = line
        .runs
        .iter()
        .enumerate()
        .map(|(index, run)| run_element(index, run, light))
        .collect();
    rsx! {
        div { class: "sh-row",
            if let Some((from, cells)) = marked {
                i { class: "sh-sel", left: "{from}ch", width: "{cells}ch" }
            }
            {runs.into_iter()}
        }
    }
}

/// A run of one style. One character per cell, or one character in a box of its cells.
fn run_element(index: usize, run: &TerminalRun, light: Light) -> Element {
    let look = look(run.style, light);
    let class = if run.placed {
        format!("pl {}", look.class)
    } else {
        look.class
    };
    let width = run.placed.then(|| format!("{}ch", run.cells));
    rsx! {
        span { key: "{index}", class: "{class}", width, color: look.text, background_color: look.back, "{run.text}" }
    }
}
