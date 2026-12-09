//! The assistant panel (⌘J): a drawer over the right of the main panel, above the peek,
//! non-modal (the page stays usable on its left).
//!
//! From top to bottom: the header (the context, settings, new conversation, close), the
//! one sentence of where the data goes ([`crate::assistant`]: always shown while the
//! assistant is set up), the conversation (a keyed list: the questions, the reads, the
//! answer text, the proposal cards, the end notes), and the composer. Not set up, the
//! panel says what the assistant sends and offers "Configurer…" instead.
//!
//! A card's button only sends the request of the "⋯" menu: the delete and port-forward
//! dialogs of the host, with their own checks and confirmation, do the rest.

use dioxus::prelude::*;
use kd_api::assistant::{Proposal, ToolRead, ToolState, TurnEnd};
use kd_api::detail::DetailTab;
use kd_api::view::TableId;
use kd_api::{Code, Event, ObjectKey, Params};
use kd_catalog::keys;
use kd_shell::assistant::{AssistantPrefs, check_base_url, is_configured};

use super::{View, icons};
use crate::assistant::{
    AskPlace, AssistantMessage, ComposerKey, MessageBody, MessageKey, card_delete, card_forward,
};
use crate::assistant_text::{Block, Span, blocks};
use crate::keys::{Effect, FocusTarget, KeyInput, open_detail};
use crate::source::Frame;
use crate::state::UiState;
use crate::text::display_safe;

/// Whether `event` changes the conversation (the list may then follow its end).
pub fn is_conversation_event(event: &Event) -> bool {
    matches!(
        event,
        Event::AssistantStarted { .. }
            | Event::AssistantText { .. }
            | Event::AssistantTool { .. }
            | Event::AssistantProposal { .. }
            | Event::AssistantTurnEnded { .. }
    )
}

/// The settings of the assistant in the preferences (none without preferences: the
/// tests, a window with no `HOME`).
pub fn prefs(view: &View) -> AssistantPrefs {
    view.app
        .preferences
        .as_ref()
        .map(|writer| writer.current().assistant)
        .unwrap_or_default()
}

/// The object the user looks at: the open detail, else the peek.
fn focus_object(ui: &UiState, frame: &Frame) -> Option<ObjectKey> {
    if let Some(detail) = &ui.detail {
        return Some(detail.key.clone());
    }
    if !ui.peek_visible() {
        return None;
    }
    let table = ui.active_table();
    let published = match table {
        TableId::Pods => frame.pods.selected.as_ref(),
        TableId::ExternalSecrets => frame.external_secrets.selected.as_ref(),
        TableId::Resources => frame.kind_view.table.selected.as_ref(),
    };
    crate::peek::object(ui, table, published)
}

/// What a question sends besides its text, from the state now.
fn ask_place(view: &View) -> AskPlace {
    AskPlace {
        no_context: view.frame.no_context(),
        focus: focus_object(&view.state.peek(), &view.frame),
    }
}

/// `namespace/name`, or the name of a cluster-scoped object.
fn object_label(namespace: Option<&str>, name: &str) -> String {
    let name = display_safe(name);
    match namespace {
        Some(namespace) => format!("{}/{name}", display_safe(namespace)),
        None => name.into_owned(),
    }
}

/// Runs a change of both the UI state and the conversation, then its effects.
fn change(
    view: &View,
    change: impl FnOnce(&mut UiState, &mut crate::assistant::AssistantView) -> Vec<Effect>,
) {
    let mut data = view.host_data;
    view.update(|ui| {
        let mut effects = Vec::new();
        data.with_mut(|data| effects = change(ui, &mut data.assistant));
        effects
    });
}

/// The keys while the composer has the focus; returns whether they are its own (the
/// window then does nothing). A chord goes on to the window.
pub fn on_composer_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    if !view.state.peek().assistant.focused {
        return false;
    }
    // A key that composes a character (an input method) belongs to the field.
    if event.is_composing() {
        return true;
    }
    let place = ask_place(view);
    let mut outcome = ComposerKey::Field;
    change(view, |ui, conversation| {
        outcome = crate::assistant::composer_key(ui, conversation, input, &place);
        match &outcome {
            ComposerKey::Used(effects) => effects.clone(),
            ComposerKey::Field | ComposerKey::Window => Vec::new(),
        }
    });
    match outcome {
        ComposerKey::Used(_) => {
            event.prevent_default();
            event.stop_propagation();
            true
        }
        ComposerKey::Field => true,
        ComposerKey::Window => false,
    }
}

/// Sends the draft ("Envoyer").
fn send_draft(view: &View) {
    let place = ask_place(view);
    change(view, |ui, conversation| {
        crate::assistant::ask(ui, conversation, &place)
    });
}

/// The panel (drawn while it is open).
pub fn panel(view: &View) -> Element {
    let catalog = view.catalog();
    let prefs = prefs(view);
    let configured = is_configured(&prefs);
    let no_context = view.frame.no_context();
    let label = catalog.text(keys::ASSISTANT_TITLE);
    let body = if no_context {
        let text = catalog.text(keys::ASSISTANT_NO_CONTEXT);
        rsx! {
            div { class: "as-list",
                div { class: "as-empty",
                    p { class: "as-note", "{text}" }
                }
            }
            {composer(view, true)}
        }
    } else if !configured {
        off_state(view)
    } else {
        conversation(view, &prefs)
    };
    let key_view = view.clone();
    rsx! {
        aside {
            class: "as-panel",
            "aria-label": "{label}",
            // A button of the panel has the focus: Enter and Space press it, Tab moves
            // on, and the window keys do not see them (Enter would open the selected
            // row). The composer's keys go on to the window handler, which knows them.
            onkeydown: move |event: KeyboardEvent| {
                let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
                if crate::assistant::panel_button_key(&key_view.state.peek(), &input) {
                    event.stop_propagation();
                }
            },
            {head(view)}
            {body}
        }
    }
}

/// The header: the icon, "Assistant · <context>", then settings, new conversation,
/// close and the `esc` keycap.
fn head(view: &View) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::ASSISTANT_TITLE);
    let context = view
        .frame
        .context_name()
        .map(|name| display_safe(name).into_owned());
    let settings_label = catalog.text(keys::ASSISTANT_SETTINGS_ACTION);
    let new_label = catalog.text(keys::ASSISTANT_NEW_CONVERSATION);
    let close_label = catalog.text(keys::ACTION_CLOSE);
    let empty = view.data.assistant.messages.is_empty();
    let settings_view = view.clone();
    let new_view = view.clone();
    let close_view = view.clone();
    let esc_view = view.clone();
    rsx! {
        div { class: "as-head",
            {icons::chat(16)}
            span { class: "as-title", "{title}" }
            if let Some(context) = context {
                span { class: "as-sep", "aria-hidden": "true", "·" }
                span { class: "as-ctx", title: "{context}", "{context}" }
            }
            span { class: "as-tools",
                button {
                    class: "icon-btn",
                    r#type: "button",
                    title: "{settings_label}",
                    "aria-label": "{settings_label}",
                    onclick: move |_| super::assistant_settings::open(&settings_view),
                    {icons::gear(16)}
                }
                button {
                    class: "icon-btn",
                    r#type: "button",
                    title: "{new_label}",
                    "aria-label": "{new_label}",
                    disabled: empty,
                    onclick: move |_| change(&new_view, crate::assistant::new_conversation),
                    {icons::new(16)}
                }
                button {
                    class: "icon-btn",
                    r#type: "button",
                    title: "{close_label}",
                    "aria-label": "{close_label}",
                    onclick: move |_| close_view.update(crate::assistant::close),
                    {icons::close(16)}
                }
                button {
                    class: "kbd esc",
                    r#type: "button",
                    title: "{close_label}",
                    "aria-label": "{close_label}",
                    onclick: move |_| esc_view.update(crate::assistant::close),
                    "esc"
                }
            }
        }
    }
}

/// Not set up: what the assistant would send, and "Configurer…"; no notice, no
/// composer.
fn off_state(view: &View) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::ASSISTANT_OFF_TITLE);
    let body = catalog.text(keys::ASSISTANT_OFF_BODY);
    let note = catalog.text(keys::ASSISTANT_READ_ONLY_NOTE);
    let set_up = catalog.text(keys::ASSISTANT_SET_UP);
    let open_view = view.clone();
    // With no composer, "Configurer…" takes the focus when the panel opens.
    let mut handle = view.handles.composer;
    rsx! {
        div { class: "as-list",
            div { class: "as-empty as-off",
                h3 { class: "as-empty-title", "{title}" }
                p { "{body}" }
                p { class: "as-note", "{note}" }
                div {
                    button {
                        class: "btn primary",
                        r#type: "button",
                        onmounted: move |event| handle.set(Some(event.data())),
                        onclick: move |_| super::assistant_settings::open(&open_view),
                        "{set_up}"
                    }
                }
            }
        }
    }
}

/// Set up: the notice, the conversation (or the empty state) and the composer.
fn conversation(view: &View, prefs: &AssistantPrefs) -> Element {
    let messages = &view.data.assistant.messages;
    let items: Vec<Element> = messages
        .iter()
        .map(|message| message_item(view, message))
        .collect();
    let empty = messages.is_empty();
    let mut handle = view.handles.assistant_list;
    let handles = view.handles;
    let mount_view = view.clone();
    let scroll_view = view.clone();
    rsx! {
        {notice(view, prefs)}
        div {
            class: "as-list",
            onmounted: move |event| {
                handle.set(Some(event.data()));
                // The list is drawn again each time the panel opens: it starts at its
                // end while it follows it.
                if mount_view.state.peek().assistant.follow_end {
                    super::scroll_assistant_to_end(handles);
                }
            },
            onscroll: move |event| {
                let top = event.scroll_top();
                let viewport = f64::from(event.client_height());
                let height = f64::from(event.scroll_height());
                let follows = height - (top + viewport) <= crate::assistant::FOLLOW_END_THRESHOLD;
                if follows != scroll_view.state.peek().assistant.follow_end {
                    scroll_view
                        .update(move |ui| {
                            crate::assistant::scrolled(ui, top, viewport, height);
                            Vec::new()
                        });
                }
            },
            if empty {
                {empty_state(view)}
            } else {
                {items.into_iter()}
            }
        }
        {composer(view, false)}
    }
}

/// "Envoyé à <url> : vos questions et ce que l'assistant lit, jamais les valeurs des
/// Secrets." The URL in mono, never cut.
fn notice(view: &View, prefs: &AssistantPrefs) -> Element {
    let raw = prefs.base_url.clone().unwrap_or_default();
    let url = check_base_url(&raw).unwrap_or(raw);
    let url = display_safe(&url).into_owned();
    let parts: Vec<Element> = view
        .catalog()
        .text_segments(keys::ASSISTANT_DATA_NOTICE, &[("url", &url)])
        .into_iter()
        .enumerate()
        .map(|(index, segment)| {
            if segment.mono {
                rsx! {
                    code { key: "{index}", "{segment.text}" }
                }
            } else {
                rsx! {
                    span { key: "{index}", "{segment.text}" }
                }
            }
        })
        .collect();
    rsx! {
        div { class: "as-notice",
            {icons::arrow_out(14)}
            p { {parts.into_iter()} }
        }
    }
}

/// Set up and empty: the cleared notice, the title, the read-only note and three
/// questions that fill the draft (they send nothing).
fn empty_state(view: &View) -> Element {
    let catalog = view.catalog();
    let context = view
        .frame
        .context_name()
        .map(|name| display_safe(name).into_owned())
        .unwrap_or_default();
    let cleared = view.ui.assistant.notice.as_ref().map(|notice| {
        catalog.text_with(
            keys::ASSISTANT_CLEARED_ON_SWITCH,
            &[("context", &display_safe(&notice.context))],
        )
    });
    let title = catalog.text_with(keys::ASSISTANT_EMPTY_TITLE, &[("context", &context)]);
    let note = catalog.text(keys::ASSISTANT_READ_ONLY_NOTE);
    let first = match focus_object(&view.ui, &view.frame) {
        Some(object) => catalog.text_with(
            keys::ASSISTANT_SUGGEST_FOCUS,
            &[(
                "name",
                &object_label(object.namespace.as_deref(), &object.name),
            )],
        ),
        None => catalog.text(keys::ASSISTANT_SUGGEST_FAILING),
    };
    let chips: Vec<Element> = [
        first,
        catalog.text(keys::ASSISTANT_SUGGEST_ISSUES),
        catalog.text(keys::ASSISTANT_SUGGEST_EVENTS),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, text)| chip(view, index, text))
    .collect();
    rsx! {
        div { class: "as-empty",
            if let Some(cleared) = cleared {
                p { class: "as-cleared", role: "status", "{cleared}" }
            }
            h3 { class: "as-empty-title", "{title}" }
            p { class: "as-note", "{note}" }
            div { class: "as-chips", {chips.into_iter()} }
        }
    }
}

/// A suggested question: a click puts it in the composer, which takes the focus.
fn chip(view: &View, index: usize, text: String) -> Element {
    let click_view = view.clone();
    let draft = text.clone();
    rsx! {
        button {
            key: "{index}",
            class: "as-chip",
            r#type: "button",
            onclick: move |_| {
                let draft = draft.clone();
                click_view
                    .update(move |ui| {
                        ui.assistant.draft = draft;
                        vec![Effect::Focus(FocusTarget::Composer)]
                    });
            },
            "{text}"
        }
    }
}

/// One message of the conversation, keyed by its [`MessageKey`].
fn message_item(view: &View, message: &AssistantMessage) -> Element {
    let key = message.key.to_string();
    match &message.body {
        MessageBody::User { text, hidden } => {
            let text = display_safe(text).into_owned();
            let hidden = (*hidden > 0).then(|| {
                view.catalog().text_count(
                    keys::ASSISTANT_HIDDEN_BEFORE_SEND,
                    u64::from(*hidden),
                    &[],
                )
            });
            rsx! {
                div { key: "{key}", class: "as-user",
                    div { class: "as-bubble", "{text}" }
                    if let Some(hidden) = hidden {
                        span { class: "as-hidden", "{hidden}" }
                    }
                }
            }
        }
        MessageBody::Text { text } => {
            let parts: Vec<Element> = blocks(&display_safe(text))
                .into_iter()
                .enumerate()
                .map(|(index, block)| block_element(view, message.key, index, block))
                .collect();
            rsx! {
                div { key: "{key}", class: "as-text", {parts.into_iter()} }
            }
        }
        MessageBody::Tool { read, state } => tool_line(view, &key, message.key.turn(), read, state),
        MessageBody::Card(proposal) => card(view, &key, proposal),
        MessageBody::End(end) => end_note(view, &key, message.key.turn(), end),
    }
}

/// The element id of code block `index` of the message `key` ("Copier" copies its
/// text in the webview).
fn code_id(key: MessageKey, index: usize) -> String {
    format!("kd-as-code-{key}-{index}")
}

/// One block of an answer.
fn block_element(view: &View, key: MessageKey, index: usize, block: Block) -> Element {
    match block {
        Block::Paragraph(line) => rsx! {
            p { key: "{index}", {span_elements(line).into_iter()} }
        },
        Block::Heading(line) => rsx! {
            p { key: "{index}", class: "as-h", {span_elements(line).into_iter()} }
        },
        Block::Bullets(items) => rsx! {
            ul { key: "{index}", {item_elements(items).into_iter()} }
        },
        Block::Numbered(items) => rsx! {
            ol { key: "{index}", {item_elements(items).into_iter()} }
        },
        Block::Code(text) => code_block(view, key, index, text),
    }
}

/// The items of a list.
fn item_elements(items: Vec<Vec<Span>>) -> Vec<Element> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            rsx! {
                li { key: "{index}", {span_elements(line).into_iter()} }
            }
        })
        .collect()
}

/// The spans of a line.
fn span_elements(line: Vec<Span>) -> Vec<Element> {
    line.into_iter()
        .enumerate()
        .map(|(index, span)| match span {
            Span::Plain(text) => rsx! {
                span { key: "{index}", "{text}" }
            },
            Span::Bold(text) => rsx! {
                strong { key: "{index}", "{text}" }
            },
            Span::Code(text) => rsx! {
                code { key: "{index}", "{text}" }
            },
        })
        .collect()
}

/// A fenced block with its "Copier" button.
fn code_block(view: &View, key: MessageKey, index: usize, text: String) -> Element {
    let catalog = view.catalog();
    let id = code_id(key, index);
    let copy_label = catalog.text(keys::ACTION_COPY);
    let copied = (view.ui.assistant.copied.as_deref() == Some(id.as_str()))
        .then(|| catalog.text(keys::TOAST_COPIED));
    let copy_view = view.clone();
    let copy_id = id.clone();
    let copy_text = text.clone();
    rsx! {
        div { key: "{index}", class: "as-code",
            pre { id: "{id}", class: "selectable", "{text}" }
            div { class: "as-code-actions",
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| copy_code(&copy_view, &copy_id, &copy_text),
                    {icons::copy(14)}
                    "{copy_label}"
                }
            }
        }
    }
}

/// "Copier" of a code block, as the app copies text (macOS: the pasteboard from Rust;
/// elsewhere the webview copies the element by its id, the text never goes into a
/// script), then "Copié dans le presse-papiers".
fn copy_code(view: &View, id: &str, text: &str) {
    let copied = if crate::clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_element_text(id);
        true
    } else {
        crate::clipboard::copy_text(text)
    };
    if copied {
        let id = id.to_string();
        view.update(move |ui| {
            ui.assistant.copied = Some(id);
            Vec::new()
        });
    }
}

/// What a read says ("Lu : …").
fn tool_text(view: &View, read: &ToolRead) -> String {
    let catalog = view.catalog();
    let all = catalog.text(keys::ASSISTANT_TOOL_EVERY_NAMESPACE);
    let scope = |namespace: &Option<String>| match namespace {
        Some(namespace) => display_safe(namespace).into_owned(),
        None => all.clone(),
    };
    match read {
        ToolRead::List { kind, namespace } => catalog.text_with(
            keys::ASSISTANT_TOOL_LIST,
            &[("kind", &display_safe(kind)), ("scope", &scope(namespace))],
        ),
        ToolRead::Object {
            kind,
            namespace,
            name,
        } => catalog.text_with(
            keys::ASSISTANT_TOOL_OBJECT,
            &[
                ("kind", &display_safe(kind)),
                ("name", &object_label(namespace.as_deref(), name)),
            ],
        ),
        ToolRead::ObjectEvents {
            kind,
            namespace,
            name,
        } => catalog.text_with(
            keys::ASSISTANT_TOOL_OBJECT_EVENTS,
            &[
                ("kind", &display_safe(kind)),
                ("name", &object_label(namespace.as_deref(), name)),
            ],
        ),
        ToolRead::ScopeEvents { namespace } => catalog.text_with(
            keys::ASSISTANT_TOOL_SCOPE_EVENTS,
            &[("scope", &scope(namespace))],
        ),
        ToolRead::Logs {
            namespace,
            pod,
            container,
            lines,
            previous,
        } => catalog.text_with(
            if *previous {
                keys::ASSISTANT_TOOL_LOGS_PREVIOUS
            } else {
                keys::ASSISTANT_TOOL_LOGS
            },
            &[
                ("count", &catalog.count(u64::from(*lines))),
                ("name", &object_label(Some(namespace), pod)),
                ("container", &display_safe(container)),
            ],
        ),
        ToolRead::Why {
            kind,
            namespace,
            name,
        } => catalog.text_with(
            keys::ASSISTANT_TOOL_WHY,
            &[
                ("kind", &display_safe(kind)),
                ("name", &object_label(Some(namespace), name)),
            ],
        ),
        ToolRead::Issues => catalog.text(keys::ASSISTANT_TOOL_ISSUES),
    }
}

/// One read: a dot (pulsing while it runs), what was read, how many values were hidden,
/// or why it failed. A read still running when its turn ended was stopped: static.
fn tool_line(view: &View, key: &str, turn: u32, read: &ToolRead, state: &ToolState) -> Element {
    let catalog = view.catalog();
    let mut text = tool_text(view, read);
    let class = match state {
        ToolState::Running if view.data.assistant.is_running(turn) => "as-tool running",
        ToolState::Running | ToolState::Done { .. } => "as-tool",
        ToolState::Failed { .. } => "as-tool failed",
    };
    // The hidden count has its own span that never shrinks: a long read is cut before it.
    let mut extra = None;
    match state {
        ToolState::Done { hidden, .. } if *hidden > 0 => {
            let hidden = catalog.text_count(keys::ASSISTANT_HIDDEN, u64::from(*hidden), &[]);
            extra = Some(format!(" · {hidden}"));
        }
        ToolState::Failed { code, params } => {
            let message = catalog.message(*code, params, view.frame.now);
            text = format!("{text} · {}", display_safe(&message));
        }
        _ => {}
    }
    let title = format!("{text}{}", extra.as_deref().unwrap_or(""));
    rsx! {
        div { key: "{key}", class: "{class}", title: "{title}",
            span { class: "as-dot", "aria-hidden": "true" }
            span { class: "as-tool-text", "{text}" }
            if let Some(extra) = extra {
                span { class: "as-tool-extra", "{extra}" }
            }
        }
    }
}

/// A proposal card: what the assistant proposes and why, that nothing was done, and the
/// button that opens the usual dialog (plain buttons: the danger is in the dialog).
fn card(view: &View, key: &str, proposal: &Proposal) -> Element {
    let catalog = view.catalog();
    match proposal {
        Proposal::Delete {
            object,
            kind_name,
            reason,
        } => {
            let name = object_label(object.namespace.as_deref(), &object.name);
            let title = catalog.text_with(
                keys::ASSISTANT_CARD_DELETE_TITLE,
                &[("kind", &display_safe(kind_name)), ("name", &name)],
            );
            let reason = catalog.text_with(
                keys::ASSISTANT_CARD_REASON,
                &[("reason", &display_safe(reason))],
            );
            let note = catalog.text(keys::ASSISTANT_CARD_DELETE_NOTE);
            let open_label = catalog.text(keys::ACTION_OPEN);
            let delete_label = catalog.text(keys::DELETE_ACTION);
            let open_view = view.clone();
            let open_key = object.clone();
            let delete_view = view.clone();
            let delete_key = object.clone();
            rsx! {
                div { key: "{key}", class: "as-card delete",
                    p { class: "as-card-title", "{title}" }
                    p { class: "as-card-reason", "{reason}" }
                    p { class: "as-card-note", "{note}" }
                    div { class: "as-card-actions",
                        button {
                            class: "btn",
                            r#type: "button",
                            onclick: move |_| open_object(&open_view, open_key.clone()),
                            "{open_label}"
                        }
                        button {
                            class: "btn",
                            r#type: "button",
                            onclick: move |_| {
                                let object = delete_key.clone();
                                delete_view.update(move |ui| card_delete(ui, &object));
                            },
                            "{delete_label}"
                        }
                    }
                }
            }
        }
        Proposal::PortForward {
            object,
            kind_name,
            remote_port,
            local_port,
            reason,
        } => {
            let name = object_label(object.namespace.as_deref(), &object.name);
            let port = remote_port.to_string();
            let title = catalog.text_with(
                keys::ASSISTANT_CARD_FORWARD_TITLE,
                &[
                    ("kind", &display_safe(kind_name)),
                    ("name", &name),
                    ("port", &port),
                ],
            );
            let reason = catalog.text_with(
                keys::ASSISTANT_CARD_REASON,
                &[("reason", &display_safe(reason))],
            );
            let note = catalog.text(keys::ASSISTANT_CARD_FORWARD_NOTE);
            let forward_label = catalog.text(keys::PORT_FORWARD_ACTION);
            let forward_view = view.clone();
            let forward_key = object.clone();
            let (remote, local) = (*remote_port, *local_port);
            rsx! {
                div { key: "{key}", class: "as-card forward",
                    p { class: "as-card-title", "{title}" }
                    p { class: "as-card-reason", "{reason}" }
                    p { class: "as-card-note", "{note}" }
                    div { class: "as-card-actions",
                        button {
                            class: "btn",
                            r#type: "button",
                            onclick: move |_| {
                                let object = forward_key.clone();
                                forward_view
                                    .update(move |ui| card_forward(ui, &object, remote, local));
                            },
                            "{forward_label}"
                        }
                    }
                }
            }
        }
    }
}

/// "Ouvrir" of a card: the detail of the object, as the peek's "Ouvrir" opens it.
fn open_object(view: &View, object: ObjectKey) {
    view.update(move |ui| {
        let table = ui.active_table();
        open_detail(ui, table, object, DetailTab::Overview)
    });
}

/// The codes whose end note offers the settings dialog.
fn settings_code(code: Code) -> bool {
    matches!(
        code,
        Code::AssistantNotConfigured
            | Code::AssistantNoKey
            | Code::AssistantKeychainFailed
            | Code::AssistantInvalidUrl
            | Code::AssistantUnauthorized
            | Code::AssistantForbidden
            | Code::AssistantNotFound
            | Code::AssistantToolsRefused
    )
}

/// How a turn ended when it did not simply answer: stopped, cut, too many steps (quiet
/// lines), or failed (a critical box with Retry, and the settings for a settings code).
fn end_note(view: &View, key: &str, turn: u32, end: &TurnEnd) -> Element {
    let catalog = view.catalog();
    let quiet = match end {
        TurnEnd::Done => return rsx! {},
        TurnEnd::Stopped => Some(catalog.text(keys::ASSISTANT_END_STOPPED)),
        TurnEnd::Cut => Some(catalog.text(keys::ASSISTANT_END_CUT)),
        TurnEnd::TooManySteps { rounds } => Some(catalog.text_with(
            keys::ASSISTANT_END_TOO_MANY_STEPS,
            &[("count", &catalog.count(u64::from(*rounds)))],
        )),
        TurnEnd::Failed { .. } => None,
    };
    if let Some(text) = quiet {
        return rsx! {
            div { key: "{key}", class: "as-end", "{text}" }
        };
    }
    let TurnEnd::Failed { code, params } = end else {
        return rsx! {};
    };
    failed_note(view, key, turn, *code, params)
}

/// The note of a failed turn.
fn failed_note(view: &View, key: &str, turn: u32, code: Code, params: &Params) -> Element {
    let catalog = view.catalog();
    let message = display_safe(&catalog.message(code, params, view.frame.now)).into_owned();
    let action = catalog
        .action(code, params, view.frame.now)
        .map(|action| display_safe(&action).into_owned());
    let retry_label = catalog.text(keys::ACTION_RETRY);
    let settings_label = catalog.text(keys::ASSISTANT_SETTINGS_ACTION);
    let can_retry = view.data.assistant.running.is_none()
        && !view.frame.no_context()
        && view.data.assistant.question_of(turn).is_some();
    let settings = settings_code(code);
    let retry_view = view.clone();
    let settings_view = view.clone();
    rsx! {
        div { key: "{key}", class: "as-end failed", role: "alert",
            p { class: "as-end-message", "{message}" }
            if let Some(action) = action {
                p { class: "as-end-action", "{action}" }
            }
            div { class: "as-end-actions",
                button {
                    class: "btn small",
                    r#type: "button",
                    disabled: !can_retry,
                    onclick: move |_| {
                        let place = ask_place(&retry_view);
                        change(
                            &retry_view,
                            |ui, conversation| crate::assistant::retry(ui, conversation, turn, &place),
                        );
                    },
                    "{retry_label}"
                }
                if settings {
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| super::assistant_settings::open(&settings_view),
                        "{settings_label}"
                    }
                }
            }
        }
    }
}

/// The composer: the field, the hint (or "En cours…" while a turn runs) and Send (or
/// Stop). `disabled`: no context is open.
fn composer(view: &View, disabled: bool) -> Element {
    let catalog = view.catalog();
    let placeholder = catalog.text(keys::ASSISTANT_PLACEHOLDER);
    let hint = catalog.text(keys::ASSISTANT_COMPOSER_HINT);
    let running = view.data.assistant.running.is_some();
    let working = catalog.text(if view.data.assistant.stopping {
        keys::ASSISTANT_STOPPING
    } else {
        keys::ASSISTANT_WORKING
    });
    let send_label = catalog.text(keys::ASSISTANT_SEND);
    let stop_label = catalog.text(keys::ASSISTANT_STOP);
    let draft = view.ui.assistant.draft.clone();
    let can_send = !disabled && !running && !draft.trim().is_empty();
    let max = kd_api::assistant::MAX_QUESTION_CHARS;
    let stopping = view.data.assistant.stopping;
    let mut handle = view.handles.composer;
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    let send_view = view.clone();
    let stop_view = view.clone();
    rsx! {
        div { class: "as-composer",
            textarea {
                class: "as-input",
                rows: "2",
                maxlength: "{max}",
                placeholder: "{placeholder}",
                "aria-label": "{placeholder}",
                spellcheck: "true",
                disabled: disabled,
                value: "{draft}",
                onmounted: move |event| handle.set(Some(event.data())),
                oninput: move |event| {
                    let text = event.value();
                    input_view
                        .update(move |ui| {
                            ui.assistant.draft = text;
                            Vec::new()
                        });
                },
                onfocus: move |_| {
                    focus_view
                        .update(|ui| {
                            ui.assistant.focused = true;
                            Vec::new()
                        })
                },
                onblur: move |_| {
                    blur_view
                        .update(|ui| {
                            ui.assistant.focused = false;
                            Vec::new()
                        })
                },
            }
            div { class: "as-foot",
                if running {
                    span { class: "as-working", role: "status",
                        span { class: "as-dot", "aria-hidden": "true" }
                        "{working}"
                    }
                    button {
                        class: "btn",
                        r#type: "button",
                        disabled: stopping,
                        onclick: move |_| change(&stop_view, |_, conversation| crate::assistant::stop(conversation)),
                        {icons::stop(14)}
                        "{stop_label}"
                    }
                } else {
                    span { class: "as-hint", "{hint}" }
                    button {
                        class: "btn primary",
                        r#type: "button",
                        disabled: !can_send,
                        onclick: move |_| send_draft(&send_view),
                        {icons::send(14)}
                        "{send_label}"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use dioxus::dioxus_core::ScopeId;
    use kd_api::Kind;
    use kd_api::assistant::{AssistantTurn, ToolCallId};
    use kd_catalog::Catalog;
    use kd_shell::settings::{Preferences, PreferencesWriter};

    use super::*;
    use crate::assistant::AssistantView;
    use crate::fixture;
    use crate::source::Source;
    use crate::ui::{AppContext, Handles, WashTracker};

    /// No-break space, as the French catalog writes it before `:`.
    const NBSP: char = '\u{a0}';

    /// The conversation the harness draws; the test changes it between two renders.
    #[derive(Clone)]
    struct Shown(Rc<RefCell<AssistantView>>);

    /// Draws the panel alone, open, on the conversation in [`Shown`].
    #[component]
    fn Harness() -> Element {
        let app = use_context::<AppContext>();
        let shown = use_context::<Shown>();
        let state = use_signal(|| {
            let mut ui = app.initial.clone();
            ui.assistant.open = true;
            ui
        });
        let handles = use_hook(Handles::new);
        let wash = use_hook(|| Rc::new(RefCell::new(WashTracker::default())));
        let mut data = app.source.initial_data();
        data.assistant = shown.0.borrow().clone();
        let host_data = use_signal(|| data.clone());
        panel(&View {
            frame: app.source.frame(),
            ui: state(),
            data,
            host_data,
            app,
            state,
            handles,
            wash,
        })
    }

    fn rerender(dom: &mut VirtualDom) -> String {
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        dioxus_ssr::render(dom)
    }

    fn message(key: MessageKey, body: MessageBody) -> AssistantMessage {
        AssistantMessage { key, body }
    }

    /// B1: the conversation is diffed in place by its keys while it grows, while a read
    /// is replaced, when a card arrives, and when a new conversation drops everything:
    /// no panic, and the French texts show in order.
    #[test]
    fn the_conversation_rerenders_by_key() {
        let dir = tempfile::tempdir().unwrap();
        let preferences = PreferencesWriter::with_preferences(
            dir.path().join("preferences.toml"),
            Preferences {
                assistant: AssistantPrefs {
                    base_url: Some("https://llm.example.internal/v1".to_string()),
                    model: Some("deepseek-chat".to_string()),
                    key_saved: true,
                },
                ..Preferences::default()
            },
        );
        let context = AppContext {
            source: Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: Some(preferences),
            initial: UiState::default(),
            downloads: None,
        };
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-7d9f");
        let read = ToolRead::Why {
            kind: "Pod".to_string(),
            namespace: "payments".to_string(),
            name: "api-7d9f".to_string(),
        };
        let shown = Shown(Rc::new(RefCell::new(AssistantView {
            first_turn: 1,
            messages: vec![
                message(
                    MessageKey::User(1),
                    MessageBody::User {
                        text: "Pourquoi api-7d9f échoue ?".to_string(),
                        hidden: 0,
                    },
                ),
                message(
                    MessageKey::Tool(1, 0),
                    MessageBody::Tool {
                        read: read.clone(),
                        state: ToolState::Running,
                    },
                ),
                message(
                    MessageKey::Text(1, 0),
                    MessageBody::Text {
                        text: "Le Pod".to_string(),
                    },
                ),
            ],
            running: Some(AssistantTurn(1)),
            ..AssistantView::default()
        })));
        let mut dom = VirtualDom::new(Harness)
            .with_root_context(context)
            .with_root_context(shown.clone());
        let _ = dom.rebuild_to_vec();
        let first = rerender(&mut dom);
        assert!(first.contains(&format!("Lu{NBSP}: ")), "{first}");
        assert!(first.contains("as-tool running"));
        assert!(first.contains("Posez une question…"));

        // The read is done (one value hidden), the text grows, a card arrives.
        shown.0.borrow_mut().apply(Event::AssistantTool {
            turn: AssistantTurn(1),
            call: ToolCallId(0),
            read,
            state: ToolState::Done {
                chars: 120,
                hidden: 1,
            },
        });
        shown.0.borrow_mut().apply(Event::AssistantText {
            turn: AssistantTurn(1),
            round: 0,
            text: " redémarre en boucle.".to_string(),
        });
        shown.0.borrow_mut().apply(Event::AssistantProposal {
            turn: AssistantTurn(1),
            call: ToolCallId(1),
            proposal: Proposal::Delete {
                object: pod.clone(),
                kind_name: "Pod".to_string(),
                reason: "Il est bloqué.".to_string(),
            },
        });
        let second = rerender(&mut dom);
        let read_at = second.find(&format!("Lu{NBSP}: ")).expect("the read");
        let hidden_at = second.find("1 valeur masquée").expect("the hidden count");
        let card_at = second
            .find(&format!("Proposé{NBSP}: supprimer Pod payments/api-7d9f"))
            .expect("the card");
        let composer_at = second.find("Posez une question…").expect("the composer");
        assert!(read_at < hidden_at && hidden_at < card_at && card_at < composer_at);
        assert!(second.contains("Le Pod redémarre en boucle."));
        assert!(!second.contains("as-tool running"));

        // New conversation, then a new question: the old messages go, in place.
        {
            let mut conversation = shown.0.borrow_mut();
            let mut ui = UiState::default();
            ui.assistant.next_turn = 2;
            let _ = crate::assistant::new_conversation(&mut ui, &mut conversation);
            conversation.messages.push(message(
                MessageKey::User(2),
                MessageBody::User {
                    text: "Et les événements ?".to_string(),
                    hidden: 0,
                },
            ));
        }
        let third = rerender(&mut dom);
        assert!(!third.contains("Proposé"));
        assert!(!third.contains("Le Pod"));
        assert!(third.contains("Et les événements ?"));
        assert!(third.contains("Posez une question…"));
    }
}
