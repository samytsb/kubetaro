//! "Rapport de diagnostic": the "⋯" menu of the sidebar foot opens a preview of
//! the report ([`kd_shell::diagnostic`]) over a scrim, with what it leaves out, the
//! text in mono, then "Fermer" and "Copier le rapport".
//!
//! The report is built once, when the preview opens: what the user reads is exactly
//! what is copied. It holds no Secret value and no name, so it goes to the clipboard as
//! plain text and is never cleared ([`crate::clipboard::copy_text`]); where the webview
//! copies, it copies the text of the preview itself, by its fixed id.
//!
//! Keys: Escape closes the preview; the dialog keeps every other key (its buttons take
//! Tab, Enter and Space, the text can be selected), and the window shortcuts are off.

use dioxus::prelude::*;
use kd_catalog::keys;

use super::{View, icons};
use crate::clipboard;
use crate::keys::{KeyInput, KeyName};
use crate::state::DiagnosticUi;

/// The id of the preview, which the webview copies from.
const REPORT_ELEMENT: &str = "diagnostic-report";

/// Opens the preview with a report of the host built now (the context picker closes).
pub fn open(view: &View) {
    let text = view
        .app
        .source
        .diagnostic_report(&crate::diagnostic::report_env());
    view.update(move |ui| {
        ui.picker.open = false;
        ui.picker.query.clear();
        ui.diagnostic = Some(DiagnosticUi {
            text,
            copied: false,
        });
        Vec::new()
    });
}

/// Closes the preview.
pub fn close(view: &View) {
    view.update(|ui| {
        ui.diagnostic = None;
        Vec::new()
    });
}

/// "Copier le rapport": the text of the preview, then "Copié dans le presse-papiers".
pub fn copy(view: &View) {
    let Some(report) = view.state.peek().diagnostic.clone() else {
        return;
    };
    let copied = if clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_element_text(REPORT_ELEMENT);
        true
    } else {
        clipboard::copy_text(&report.text)
    };
    if copied {
        view.update(|ui| {
            if let Some(open) = &mut ui.diagnostic {
                open.copied = true;
            }
            Vec::new()
        });
    }
}

/// The keys while the preview is open; returns whether it was open (it then owns every
/// key).
pub fn on_modal_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    {
        let ui = view.state.peek();
        // The context picker comes first (it hides the preview).
        if ui.diagnostic.is_none() || ui.picker.open {
            return false;
        }
    }
    if input.key == KeyName::Escape {
        event.prevent_default();
        close(view);
    }
    true
}

/// The preview, when open.
pub fn render(view: &View) -> Element {
    let Some(report) = &view.ui.diagnostic else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let title = catalog.text(keys::DIAGNOSTIC_TITLE);
    let note = catalog.text(keys::DIAGNOSTIC_NOTE);
    let copy_label = catalog.text(keys::DIAGNOSTIC_COPY);
    let close_label = catalog.text(keys::DIAGNOSTIC_CLOSE);
    let copied = report.copied.then(|| catalog.text(keys::TOAST_COPIED));
    let text = report.text.clone();
    let close_view = view.clone();
    let copy_view = view.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog diagnostic on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            p { class: "note", "{note}" }
            pre {
                id: REPORT_ELEMENT,
                class: "diagnostic-text selectable",
                tabindex: "0",
                "{text}"
            }
            div { class: "dialog-actions",
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| close(&close_view),
                    "{close_label}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    onmounted: move |event| {
                        let element = event.data();
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    onclick: move |_| copy(&copy_view),
                    {icons::copy(14)}
                    "{copy_label}"
                }
            }
        }
    }
}
