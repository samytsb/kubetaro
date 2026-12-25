//! Quitting while a shell or a copy of files runs: the app asks first
//! ([`crate::shell_panel::ask_quit`]).
//!
//! Two ways out are asked about: the close button of the window (⌘W too), and ⌘Q, whose
//! menu item is ours ([`menu`]) because the one of the system stops the app at once. The
//! Quit of the Dock and the end of the session of the user cannot wait for an answer: the
//! shells close with the app, and what a copy had written is removed.

use std::cell::Cell;
use std::rc::Rc;

use dioxus::desktop::tao::event::{Event as WindowLoopEvent, WindowEvent};
use dioxus::desktop::{DesktopContext, WindowCloseBehaviour, use_muda_event_handler};
use dioxus::prelude::*;
use kd_catalog::pod_shell::keys;
use tokio::sync::Notify;

use super::View;
use crate::shell_panel::{ask_quit, closing_note, stay};
use crate::source::Source;
use crate::state::UiState;

/// The id of the Quit item of [`menu`].
const QUIT_ITEM: &str = "kubetaro-quit";

/// The menu of macOS: the one Dioxus makes, with our own Quit. To be made on the main
/// thread.
#[cfg(target_os = "macos")]
pub fn menu() -> Option<dioxus::desktop::muda::Menu> {
    use dioxus::desktop::muda::accelerator::{Accelerator, Code, Modifiers};
    use dioxus::desktop::muda::{Menu, MenuItem, PredefinedMenuItem as Item, Submenu};

    let quit = MenuItem::with_id(
        QUIT_ITEM,
        "Quit Kubetaro",
        true,
        Some(Accelerator::new(Some(Modifiers::SUPER), Code::KeyQ)),
    );
    let window = Submenu::with_items(
        "Window",
        true,
        &[
            &Item::fullscreen(None),
            &Item::separator(),
            &Item::hide(None),
            &Item::hide_others(None),
            &Item::show_all(None),
            &Item::maximize(None),
            &Item::minimize(None),
            &Item::close_window(None),
            &Item::separator(),
            &quit,
        ],
    )
    .ok()?;
    let edit = Submenu::with_items(
        "Edit",
        true,
        &[
            &Item::undo(None),
            &Item::redo(None),
            &Item::separator(),
            &Item::cut(None),
            &Item::copy(None),
            &Item::paste(None),
            &Item::separator(),
            &Item::select_all(None),
        ],
    )
    .ok()?;
    let menu = Menu::with_items(&[&window, &edit]).ok()?;
    window.set_as_windows_menu_for_nsapp();
    Some(menu)
}

/// Whether closing the window asks first: a shell or a copy runs.
pub fn asks(source: &Source) -> bool {
    running(source) > 0
}

/// How many shells and copies would stop with the app.
fn running(source: &Source) -> usize {
    source.shells().running() + usize::from(source.files().copies())
}

/// Watches what closes the window (desktop only: a headless render has no window, for its
/// whole life, so the hooks below are the same at each drawing).
pub fn use_quit(source: &Source, mut state: Signal<UiState>) {
    let Some(desktop) = try_consume_context::<DesktopContext>() else {
        return;
    };
    let question = use_hook(|| {
        let question = Rc::new(Notify::new());
        watch_close(&desktop, source.clone(), Rc::clone(&question));
        let (asked, source) = (Rc::clone(&question), source.clone());
        spawn(async move {
            loop {
                asked.notified().await;
                let running = running(&source);
                if state.with_mut(|ui| ask_quit(ui, running)) {
                    // The last one ended in between.
                    leave(&source);
                }
            }
        });
        question
    });
    let source = source.clone();
    use_muda_event_handler(move |event| {
        if event.id().0 != QUIT_ITEM {
            return;
        }
        if asks(&source) {
            question.notify_one();
        } else {
            leave(&source);
        }
    });
}

/// The close button. Dioxus does what the window was told to do on a close, right after this
/// handler: hide while the question is due, and the next event shows the window again.
fn watch_close(desktop: &DesktopContext, source: Source, question: Rc<Notify>) {
    let window = Rc::downgrade(desktop);
    let hidden = Cell::new(false);
    // Kept for the whole life of the window.
    let _handler = desktop.create_wry_event_handler(move |event, _target| {
        if matches!(event, WindowLoopEvent::LoopDestroyed) {
            source.files().stop_to_quit();
        }
        let Some(window) = window.upgrade() else {
            return;
        };
        if hidden.take() {
            window.set_visible(true);
        }
        let WindowLoopEvent::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        else {
            return;
        };
        if asks(&source) {
            window.set_close_behavior(WindowCloseBehaviour::WindowHides);
            hidden.set(true);
            question.notify_one();
        } else {
            window.set_close_behavior(WindowCloseBehaviour::WindowCloses);
        }
    });
}

/// Quits: the shells close, the copy stops, then what every way out cleans up, then the window.
fn leave(source: &Source) {
    source.shells().close_all();
    source.files().stop_to_quit();
    super::protected::clean_up();
    if let Some(desktop) = try_consume_context::<DesktopContext>() {
        desktop.set_close_behavior(WindowCloseBehaviour::WindowCloses);
        desktop.close();
    }
}

/// "Quitter Kubetaro ?": the shells that will close, the copy that will stop, "Rester" and
/// "Quitter".
pub fn dialog(view: &View) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::QUIT_TITLE);
    let note = closing_note(catalog, &view.ui.shells);
    let copy = crate::pod_files::closing_note(catalog, &view.app.source);
    let stay_label = catalog.text(keys::STAY);
    let quit_label = catalog.text(keys::QUIT);
    let stay_view = view.clone();
    let source = view.app.source.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog leave-edit on-slab",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            if let Some(note) = note {
                p { "{note}" }
            }
            if let Some(copy) = copy {
                p { "{copy}" }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| stay_view.update(stay),
                    "{stay_label}"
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
                    onclick: move |_| leave(&source),
                    "{quit_label}"
                }
            }
        }
    }
}
