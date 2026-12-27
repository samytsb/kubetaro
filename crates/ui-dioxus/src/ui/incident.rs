//! "Incident report…": the dialog of [`crate::incident`], and the button that opens it
//! (Y1 to Y9 of `docs/behaviour.md`).
//!
//! The text on the left is the one that is copied and saved, to the letter: both read
//! [`crate::incident::write`]. On the right are its parts, each with a box, the length, and
//! what the user has to know before pasting it. Nothing is sent anywhere: the text leaves by
//! the clipboard, or as a file of the downloads folder.
//!
//! Keys: Escape leaves the field of the notes, then closes; the dialog keeps every other key,
//! and the window shortcuts are off.

use dioxus::prelude::*;
use kd_api::changes::ChangeFocus;
use kd_api::detail::{DetailStatus, DetailView};
use kd_api::issues::{Issue, ResolvedIssue};
use kd_api::view::TableId;
use kd_api::{Kind, ObjectKey};
use kd_catalog::incident::{Length, keys};
use kd_catalog::keys as ui_keys;

use super::{View, icons};
use crate::clipboard;
use crate::incident::{Around, IncidentUi, Page, Said, Shown, Subject};
use crate::issues::IssueTab;
use crate::keys::{Effect, FocusTarget, KeyInput, KeyName};
use crate::source::{Frame, HostData, Source};
use crate::state::{DownloadNotice, UiState};

/// The id of the text, which the webview copies from.
const TEXT_ELEMENT: &str = "incident-text";

/// The mark of a value that was hidden, as it is in the text.
const MARK: &str = "[REDACTED]";

/// The text between the marks, each with its place: a mark stands before every one but the
/// first.
fn pieces(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split(MARK).enumerate()
}

// ---------------------------------------------------------------- opening

/// Whether the object of `detail` fails, or its scale-up stops (rule Y1).
fn fails(view: &View, detail: &DetailView) -> bool {
    let failing = super::detail::why_failing(view, Some(detail))
        || crate::scaling::stops(&view.data.scaling, &detail.key);
    failing && !super::detail::leaving(view)
}

/// Whether something records since when the object of `detail` fails: nothing does for a
/// request (rule W3) nor for a scale-up that stops there.
fn recorded(view: &View, detail: &DetailView) -> bool {
    let kind = detail.key.kind;
    !super::detail::explained(view)
        && !kd_api::reach::has_reach(kind)
        && !kd_api::scaling::has_scaling(kind)
}

/// The failure of the object of `detail` that something recorded: the one "What changed just
/// before" opens on. An open problem the object is the cause of has its start, whatever its
/// "Why?" says.
fn recorded_failure(view: &View, detail: &DetailView) -> Option<ChangeFocus> {
    let recorded = fails(view, detail) && recorded(view, detail);
    crate::changes::failure_of_detail(detail, recorded, view.data.issues.as_deref())
}

/// The failure of the object of `detail`, `None` when it does not fail: the
/// [`recorded_failure`], else the object itself from now back.
fn failure_of(view: &View, detail: &DetailView) -> Option<ChangeFocus> {
    recorded_failure(view, detail).or_else(|| {
        fails(view, detail).then(|| ChangeFocus {
            object: detail.key.clone(),
            at: detail.computed_at,
        })
    })
}

/// What the report is about: the problem highlighted on the page of the problems (`None`), or
/// the one `object` is part of, else its own failure. `None`: there is no problem to report.
pub fn subject(view: &View, object: Option<&ObjectKey>) -> Option<Subject> {
    let kind_name = |kind: Kind| super::kinds::kind_name(view, kind);
    let issues = view.data.issues.as_deref();
    let around = Around {
        catalog: view.catalog(),
        now: view.frame.now,
        context: view
            .frame
            .context_name()
            .and_then(|name| crate::live::context_named(&view.frame.contexts, name)),
        issues,
        kind_name: &kind_name,
    };
    let of_issue = |issue: &Issue, resolved: Option<&ResolvedIssue>| {
        let chain = super::why::issue_copy(view, issue, Option::is_some(&resolved));
        Subject::of_issue(&around, issue, resolved, chain)
    };
    let Some(key) = object else {
        let issue = crate::issues::shown(issues, &view.ui.issues)?;
        let resolved = issues
            .filter(|_| view.ui.issues.tab == IssueTab::Resolved)
            .and_then(|list| crate::issues::find_resolved(list, &issue.id));
        return Some(of_issue(issue, resolved));
    };
    let detail = view
        .data
        .detail
        .as_deref()
        .filter(|detail| detail.key == *key);
    let failure = detail.and_then(|detail| failure_of(view, detail));
    let issue = crate::incident::issue_about(issues, key).or_else(|| {
        let failure = failure.as_ref()?;
        crate::incident::issue_about(issues, &failure.object)
    });
    if let Some(issue) = issue {
        return Some(of_issue(issue, None));
    }
    let state = match &detail?.header.status {
        DetailStatus::Pod { status, .. } => Some(status.clone()),
        DetailStatus::ExternalSecret { state } => Some(view.catalog().eso_state(*state)),
        _ => None,
    };
    let chain = super::why::detail_copy(view);
    Some(Subject::of_object(&around, key, state, failure?, chain))
}

/// Opens the report of the problem highlighted, or of `object`; nothing when it has none.
pub fn open(view: &View, object: Option<&ObjectKey>) {
    let Some(subject) = subject(view, object) else {
        return;
    };
    let report = Box::new(IncidentUi::new(subject));
    view.update(move |ui| {
        ui.incident = Some(report);
        Vec::new()
    });
}

/// Closes it: the notes go with it.
pub fn close(view: &View) {
    view.update(|ui| {
        ui.incident = None;
        Vec::new()
    });
}

/// "What changed just before" (`before`) and "Incident report…", side by side.
pub fn links(view: &View, before: Element, object: Option<ObjectKey>) -> Element {
    let label = view.catalog().text(keys::ACTION);
    let click_view = view.clone();
    rsx! {
        div { class: "inc-links",
            {before}
            button {
                class: "full-why chg-before",
                r#type: "button",
                onclick: move |_| {
                    let object = object.clone();
                    click_view.update(move |_| vec![Effect::OpenIncident(object)])
                },
                {icons::file_text(14)}
                span { "{label}" }
            }
        }
    }
}

/// [`links`] on the Overview of the object of `detail`, when it fails.
pub fn detail_links(view: &View, detail: &DetailView) -> Option<Element> {
    failure_of(view, detail)?;
    let before = match recorded_failure(view, detail) {
        Some(failure) => super::changes::before_link(view, failure),
        None => rsx! {},
    };
    Some(links(view, before, Some(detail.key.clone())))
}

// ---------------------------------------------------------------- following

/// Asks the host once for what the open report needs, tells it when the dialog closes, and
/// gives the report each answer once ([`crate::incident::followed`]). Before the
/// subscriptions of the pages: the report takes the changes, then lets the question go.
pub fn follow(
    source: &Source,
    state: &mut Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    let sent = data.peek().incident_sent;
    let due = crate::incident::due(sent, frame.context_gen(), state.peek().incident.as_deref());
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if let Some((command, next)) = due
        && source
            .send(frame.generation_for(TableId::Pods), command)
            .is_ok()
    {
        // The changes held answer another question.
        let other = state.peek().incident.as_deref().is_some_and(|report| {
            !crate::incident::asks_around(&data.peek(), &report.subject.focus)
        });
        data.with_mut(|data| {
            data.incident_sent = next;
            if other {
                data.changes = None;
            }
            if next.is_none() {
                data.incident = None;
            }
        });
    }
    let news = crate::incident::followed(&state.peek(), &data.peek(), &frame.usage);
    if let Some(report) = news {
        state.with_mut(|ui| ui.incident = Some(Box::new(report)));
    }
}

// ---------------------------------------------------------------- the two buttons

/// "Copy the report": the text shown, to the letter.
fn copy(view: &View) {
    let Some(report) = view.state.peek().incident.clone() else {
        return;
    };
    let copied = if clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_element_text(TEXT_ELEMENT);
        true
    } else {
        let page = crate::incident::write(view.catalog(), &report);
        clipboard::copy_text(&page.written.text)
    };
    if copied {
        say(view, Said::Copied);
    }
}

/// "Save as .md": the text shown, in a new file of the downloads folder that only its owner
/// reads. The toast of the downloads says where; a failure is said in the dialog.
fn save(view: &View) {
    let (Some(dir), Some(report)) = (
        view.app.downloads.clone(),
        view.state.peek().incident.clone(),
    ) else {
        return;
    };
    let catalog = view.catalog();
    let page = crate::incident::write(catalog, &report);
    let base = crate::incident::file_base(catalog, &report);
    match crate::logs::save_new_file(&dir, &base, "md", &page.written.text) {
        Ok(path) => view.update(move |ui| {
            ui.download = Some(DownloadNotice {
                result: Ok(path),
                at: super::logs_tab::wall_clock(),
            });
            Vec::new()
        }),
        Err(error) => say(view, Said::NotSaved(error.to_string())),
    }
}

fn say(view: &View, said: Said) {
    view.update(|ui| {
        if let Some(report) = &mut ui.incident {
            report.said = Some(said);
        }
        Vec::new()
    });
}

// ---------------------------------------------------------------- the keys

/// The keys while the dialog is open; returns whether it was (it then owns every key).
pub fn on_modal_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let typing = match (&view.state.peek().incident, view.state.peek().picker.open) {
        (Some(report), false) => report.typing,
        _ => return false,
    };
    if input.key == KeyName::Escape {
        event.prevent_default();
        if typing {
            view.update(|_| vec![Effect::Focus(FocusTarget::IncidentText)]);
        } else {
            close(view);
        }
    }
    true
}

// ---------------------------------------------------------------- the dialog

/// The dialog, when it is open.
pub fn dialog(view: &View) -> Element {
    let Some(report) = view.ui.incident.as_deref() else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let page = crate::incident::write(catalog, report);
    let title = catalog.text(keys::TITLE);
    let what = report.subject.title.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog incident on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            div { class: "inc-head",
                h2 { "{title}" }
                span { class: "what", title: "{what}", "{what}" }
            }
            div { class: "inc-cols",
                div { class: "inc-left",
                    {notes_field(view, report)}
                    {text(view, &page)}
                }
                div { class: "inc-side",
                    {length(view, report)}
                    {parts(view, &page)}
                    {before_pasting(view, &page)}
                }
            }
            {actions(view, report, &page)}
        }
    }
}

/// The field of the notes of the user, which stand at the top of the text.
fn notes_field(view: &View, report: &IncidentUi) -> Element {
    let label = view.catalog().text(keys::NOTES_LABEL);
    let hint = view.catalog().text(keys::NOTES);
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    let typing = |view: &View, typing: bool| {
        view.update(move |ui| {
            if let Some(report) = &mut ui.incident {
                report.typing = typing;
            }
            Vec::new()
        })
    };
    rsx! {
        textarea {
            class: "inc-notes",
            "aria-label": "{label}",
            placeholder: "{hint}",
            rows: "2",
            value: "{report.notes}",
            onfocus: move |_| typing(&focus_view, true),
            onblur: move |_| typing(&blur_view, false),
            oninput: move |event: FormEvent| {
                let notes = event.value();
                input_view
                    .update(move |ui| {
                        crate::incident::set_notes(ui, notes);
                        Vec::new()
                    })
            },
        }
    }
}

/// The text, its hidden values marked. It takes the focus: the arrows scroll it.
fn text(view: &View, page: &Page) -> Element {
    let label = view.catalog().text(keys::PREVIEW);
    let mut handle = view.handles.incident_text;
    rsx! {
        pre {
            id: TEXT_ELEMENT,
            class: "inc-text selectable",
            tabindex: "0",
            role: "region",
            "aria-label": "{label}",
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                spawn(async move {
                    let _ = element.set_focus(true).await;
                });
            },
            for (index , piece) in pieces(&page.written.text) {
                if index > 0 {
                    mark { key: "mark-{index}", "{MARK}" }
                }
                "{piece}"
            }
        }
    }
}

/// "Short" and "Full".
fn length(view: &View, report: &IncidentUi) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::LENGTH);
    let choices =
        [(Length::Short, keys::SHORT), (Length::Full, keys::FULL)].map(|(length, key)| {
            let on = report.length == length;
            let name = catalog.text(key);
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{key}",
                    class: if on { "on" } else { "" },
                    r#type: "button",
                    "aria-pressed": if on { "true" } else { "false" },
                    onclick: move |_| {
                        click_view
                            .update(|ui| {
                                crate::incident::set_length(ui, length);
                                Vec::new()
                            })
                    },
                    "{name}"
                }
            }
        });
    rsx! {
        div { class: "segm", role: "group", "aria-label": "{label}", {choices.into_iter()} }
    }
}

/// The parts, each with its box and the line that says what it holds.
fn parts(view: &View, page: &Page) -> Element {
    let label = view.catalog().text(keys::PARTS);
    let rows = page.parts.iter().map(|part| part_row(view, part));
    rsx! {
        div { class: "inc-parts", role: "group", "aria-label": "{label}", {rows} }
    }
}

fn part_row(view: &View, part: &Shown) -> Element {
    let Shown {
        id,
        name,
        on,
        line,
        missing,
    } = part;
    let (id, on) = (*id, *on);
    let click_view = view.clone();
    rsx! {
        button {
            key: "{id}",
            class: "inc-part",
            r#type: "button",
            role: "checkbox",
            "aria-checked": if on { "true" } else { "false" },
            onclick: move |_| {
                click_view
                    .update(|ui| {
                        crate::incident::toggle(ui, id);
                        Vec::new()
                    })
            },
            span { class: if on { "box on" } else { "box" },
                if on {
                    {icons::check(12)}
                }
            }
            span { class: "n", "{name}" }
            span { class: if *missing { "s miss" } else { "s" }, "{line}" }
        }
    }
}

/// What to know before pasting it: how many values are hidden, that this is no guarantee, and
/// what the text holds.
fn before_pasting(view: &View, page: &Page) -> Element {
    let catalog = view.catalog();
    let hidden = page.written.hidden;
    let count = match hidden {
        0 => catalog.text(keys::HIDDEN_NONE),
        hidden => catalog.text_count(keys::HIDDEN, u64::from(hidden), &[]),
    };
    let no_guarantee = catalog.text(keys::NO_GUARANTEE);
    let holds = catalog.text(keys::HOLDS);
    rsx! {
        div { class: "inc-safe",
            p { class: if hidden > 0 { "hid" } else { "" }, role: "status", "{count}" }
            p { "{no_guarantee}" }
            p { "{holds}" }
        }
    }
}

/// How long the text is, or what the dialog just did, then the buttons.
fn actions(view: &View, report: &IncidentUi, page: &Page) -> Element {
    let catalog = view.catalog();
    let counted = |key: &str, count: usize| catalog.text_count(key, count as u64, &[]);
    let text = &page.written.text;
    let (class, line) = match &report.said {
        Some(Said::Copied) => ("size copied", catalog.text(ui_keys::TOAST_COPIED)),
        Some(Said::NotSaved(reason)) => {
            let reason = crate::text::display_safe(reason);
            let line = catalog.text_with(keys::SAVE_FAILED, &[("reason", &reason)]);
            ("size failed", line)
        }
        None => {
            let chars = counted(keys::CHARS, text.chars().count());
            let lines = counted(keys::LINES, text.lines().count());
            ("size", format!("{chars} · {lines}"))
        }
    };
    let close_label = catalog.text(ui_keys::DIAGNOSTIC_CLOSE);
    let save_label = catalog.text(keys::SAVE);
    let copy_label = catalog.text(ui_keys::DIAGNOSTIC_COPY);
    let close_view = view.clone();
    let save_view = view.clone();
    let copy_view = view.clone();
    rsx! {
        div { class: "dialog-actions",
            span { class: class, role: "status", "{line}" }
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| close(&close_view),
                "{close_label}"
            }
            // Without a downloads folder there is nowhere to write it.
            if view.app.downloads.is_some() {
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| save(&save_view),
                    {icons::download(14)}
                    "{save_label}"
                }
            }
            button {
                class: "btn primary",
                r#type: "button",
                onclick: move |_| copy(&copy_view),
                {icons::copy(14)}
                "{copy_label}"
            }
        }
    }
}
