//! Quitting while a shell, a copy of files or a change of a Helm release runs: the app asks
//! first ([`crate::shell_panel::ask_quit`]).
//!
//! Two ways out are asked about: the close button of the window (⌘W too), and ⌘Q, whose
//! menu item is ours ([`menu`]) because the one of the system stops the app at once. The
//! Quit of the Dock and the end of the session of the user cannot wait for an answer: the
//! shells close with the app, and what a copy had written is removed. `helm` is asked to stop
//! and waited for on every way out: killed, it would leave its release locked.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dioxus::desktop::tao::event::{Event as WindowLoopEvent, WindowEvent};
use dioxus::desktop::{DesktopContext, WindowCloseBehaviour, use_muda_event_handler};
use dioxus::prelude::*;
use kd_catalog::pod_shell::keys;
use kd_shell::clusters::ClusterReadings;
use kd_shell::release_changes;
use tokio::sync::Notify;

use super::View;
use crate::shell_panel::{ask_quit, closing_note, stay};
use crate::source::Source;
use crate::state::UiState;

/// The id of the Quit item of [`menu`].
const QUIT_ITEM: &str = "kubetaro-quit";

/// How often the app looks whether `helm` stopped, while it quits.
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// The app waited for `helm` once: it does not wait again when its loop ends.
static WAITED: AtomicBool = AtomicBool::new(false);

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

/// Whether closing the window asks first: a shell, a copy or a change of a release runs.
pub fn asks(source: &Source) -> bool {
    running(source) > 0
}

/// How many shells, copies and changes of releases would stop with the app.
fn running(source: &Source) -> usize {
    source.shells().running()
        + usize::from(source.files().copies())
        + usize::from(release_changes::any_runs())
}

/// Watches what closes the window (desktop only: a headless render has no window, for its
/// whole life, so the hooks below are the same at each drawing).
pub fn use_quit(source: &Source, mut state: Signal<UiState>) {
    let Some(desktop) = try_consume_context::<DesktopContext>() else {
        return;
    };
    let question = use_hook(|| {
        let question = Rc::new(Notify::new());
        // The connections of the page "All my clusters" close too: no context reaches the
        // handler of the window.
        let readings = crate::clusters::news().map(|news| news.readings().clone());
        watch_close(&desktop, source.clone(), readings, Rc::clone(&question));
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
fn watch_close(
    desktop: &DesktopContext,
    source: Source,
    readings: Option<ClusterReadings>,
    question: Rc<Notify>,
) {
    let window = Rc::downgrade(desktop);
    let hidden = Cell::new(false);
    // Kept for the whole life of the window.
    let _handler = desktop.create_wry_event_handler(move |event, _target| {
        if matches!(event, WindowLoopEvent::LoopDestroyed) {
            if let Some(readings) = &readings {
                readings.close();
            }
            source.files().stop_to_quit();
            wait_for_helm();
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

/// Quits: the shells close, the copy stops, then `helm` once it was waited for, then what every
/// way out cleans up, then the window.
fn leave(source: &Source) {
    source.shells().close_all();
    source.files().stop_to_quit();
    if let Some(news) = crate::clusters::news() {
        news.readings().close();
    }
    if !release_changes::any_runs() {
        return close();
    }
    let (ends, told) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        wait_for_helm();
        let _ = ends.send(());
    });
    spawn(async move {
        let _ = told.await;
        close();
    });
}

/// Asks `helm` to stop, then waits for it, once. On its own thread from the dialog; on the
/// one of the window when the app stops without it (the Quit of the Dock, the end of the
/// session), which has nothing else to do.
fn wait_for_helm() {
    if WAITED.swap(true, Ordering::Relaxed) || !release_changes::any_runs() {
        return;
    }
    release_changes::stop_to_quit();
    let asked = Instant::now();
    while release_changes::any_runs() && asked.elapsed() < release_changes::QUIT_WAIT {
        std::thread::sleep(LOOK_EVERY);
    }
}

fn close() {
    super::protected::clean_up();
    if let Some(desktop) = try_consume_context::<DesktopContext>() {
        desktop.set_close_behavior(WindowCloseBehaviour::WindowCloses);
        desktop.close();
    }
}

/// "Quitter Kubetaro ?": the shells that will close, the copy and the change of a release that
/// will stop, "Rester" and "Quitter".
pub fn dialog(view: &View) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::QUIT_TITLE);
    let note = closing_note(catalog, &view.ui.shells);
    let copy = crate::pod_files::closing_note(catalog, &view.app.source);
    // The words of the page of a release, whatever its context.
    let helm = (release_changes::any_runs() || !view.frame.changing.is_empty())
        .then(|| catalog.text(kd_catalog::release_changes::keys::QUIT_NOTE));
    let leaves = view.ui.shells.quitting.is_some_and(|asked| asked.leaves);
    let stay_label = catalog.text(keys::STAY);
    let quit_label = catalog.text(keys::QUIT);
    let stay_view = view.clone();
    let quit_view = view.clone();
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
            if let Some(helm) = helm {
                p { "{helm}" }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn",
                    r#type: "button",
                    disabled: leaves,
                    onclick: move |_| stay_view.update(stay),
                    "{stay_label}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    disabled: leaves,
                    onmounted: move |event| {
                        let element = event.data();
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    onclick: move |_| {
                        quit_view
                            .update(|ui| {
                                if let Some(asked) = ui.shells.quitting.as_mut() {
                                    asked.leaves = true;
                                }
                                Vec::new()
                            });
                        leave(&source);
                    },
                    "{quit_label}"
                }
            }
        }
    }
}
