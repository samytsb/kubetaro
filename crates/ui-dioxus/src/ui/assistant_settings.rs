//! The settings dialog of the assistant ("Réglages de l'assistant…"): the base URL of
//! the OpenAI-compatible server, the model, and the API key.
//!
//! The URL and the model go to the preferences; the key goes to the key store of the
//! source ([`crate::source::Source::key_store`]: the macOS Keychain in the app, a store
//! in memory in the tests), on a thread of its own (`kd-ui-keychain`: the store blocks),
//! whose answer comes back through a oneshot channel awaited on the UI. The typed key
//! lives in the dialog only ([`crate::assistant::SettingsDraft`]): the password field is
//! not bound to it (its text never goes back into the page), and it is dropped when the
//! dialog closes. "Enregistrer et tester" then asks the host for a tiny request with
//! tools ([`Command::AssistantTest`]) and shows its verdict.

use dioxus::prelude::*;
use kd_api::Command;
use kd_api::assistant::TestResult;
use kd_api::view::TableId;
use kd_catalog::keys;
use kd_shell::ApiKeyStore;
use kd_shell::assistant::{AssistantPrefs, KeyStoreError};

use super::View;
use crate::assistant::{KeyFieldProblem, SavePlan, SettingsDraft, SettingsField, check_settings};
use crate::keys::{Effect, FocusTarget, KeyInput, KeyName};
use crate::state::UiState;
use crate::text::display_safe;

/// The id of the base URL field.
const URL_ID: &str = "kd-as-url";

/// The id of the model field.
const MODEL_ID: &str = "kd-as-model";

/// The id of the key field.
const KEY_ID: &str = "kd-as-key";

/// Whether the dialog shows: it is open, and no dialog of live mode, of a protected
/// action or of a port-forward comes over it.
pub fn shown(view: &View) -> bool {
    view.ui.assistant.settings.is_some()
        && crate::live::modal(&view.ui, &view.frame).is_none()
        && !super::protected::dialog_open(view)
}

/// Opens the dialog from what the preferences hold; its first empty field takes the
/// focus. The last verdict of a test is forgotten.
pub fn open(view: &View) {
    let draft = SettingsDraft::from_prefs(&super::assistant::prefs(view));
    let mut data = view.host_data;
    data.with_mut(|data| data.assistant.tested = None);
    view.update(move |ui| {
        ui.more_menu = false;
        ui.assistant.settings = Some(draft);
        Vec::new()
    });
}

/// Closes the dialog (nothing more is saved); the focus goes to the composer while the
/// panel is open, else back to its region.
fn close_settings(ui: &mut UiState) -> Vec<Effect> {
    ui.assistant.settings = None;
    let target = if ui.assistant.open {
        FocusTarget::Composer
    } else {
        FocusTarget::of_region(ui.focus)
    };
    vec![Effect::Focus(target)]
}

/// The keys while the dialog shows; returns whether it shows (it then owns every key:
/// the window shortcuts are off). Escape cancels; the fields and buttons take the rest.
pub fn on_modal_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let open = {
        let ui = view.state.peek();
        let data = view.host_data.peek();
        ui.assistant.settings.is_some()
            && crate::live::modal(&ui, &view.frame).is_none()
            && crate::protected::modal(&ui, &data.protected).is_none()
            && data.port_forward.dialog.is_none()
    };
    if !open {
        return false;
    }
    if input.key == KeyName::Escape {
        event.prevent_default();
        view.update(close_settings);
    }
    true
}

/// Changes the dialog while it is open.
fn edit(view: &View, change: impl FnOnce(&mut SettingsDraft)) {
    view.update(move |ui| {
        if let Some(draft) = ui.assistant.settings.as_mut() {
            change(draft);
        }
        Vec::new()
    });
}

/// Runs `work` on the key store on a thread of its own (the store blocks), then `done`
/// on the UI with whether it worked.
fn on_key_store(
    view: &View,
    work: impl FnOnce(&dyn ApiKeyStore) -> Result<(), KeyStoreError> + Send + 'static,
    done: impl FnOnce(&View, bool) + 'static,
) {
    let store = view.app.source.key_store();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let started = std::thread::Builder::new()
        .name("kd-ui-keychain".to_string())
        .spawn(move || {
            // The dialog may be gone: nobody listens any more.
            let _ = sender.send(work(store.as_ref()).is_ok());
        });
    if started.is_err() {
        done(view, false);
        return;
    }
    let view = view.clone();
    spawn(async move {
        let worked = receiver.await.unwrap_or(false);
        done(&view, worked);
    });
}

/// The key store refused: the dialog says so under the key field, nothing is saved.
fn key_store_failed(view: &View) {
    edit(view, |draft| {
        draft.busy = false;
        draft.key_problem = Some(KeyFieldProblem::KeychainFailed);
    });
}

/// "Enregistrer" (`then_test: false`: the dialog closes) or "Enregistrer et tester"
/// (it stays, and the host is asked for a test). The fields are checked first; a typed
/// key is saved in the key store before the preferences are written.
fn save(view: &View, then_test: bool) {
    let mut plan = None;
    edit(view, |draft| {
        if draft.busy {
            return;
        }
        plan = check_settings(draft);
        draft.busy = plan.is_some();
    });
    let Some(SavePlan { prefs, key }) = plan else {
        return;
    };
    match key {
        None => saved(view, prefs, then_test),
        Some(key) => on_key_store(
            view,
            move |store| store.save(&key),
            move |view, worked| {
                if worked {
                    saved(view, prefs, then_test);
                } else {
                    key_store_failed(view);
                }
            },
        ),
    }
}

/// The key is in the store (or was already): the preferences are written, then the
/// dialog closes, or asks the host for a test.
fn saved(view: &View, prefs: AssistantPrefs, then_test: bool) {
    if let Some(writer) = &view.app.preferences {
        // Written on a thread of its own; a failure is logged there.
        let _ = writer.set_assistant(prefs.clone());
    }
    if !then_test {
        view.update(|ui| {
            if ui.assistant.settings.is_none() {
                return Vec::new();
            }
            close_settings(ui)
        });
        return;
    }
    let mut data = view.host_data;
    data.with_mut(|data| data.assistant.tested = None);
    view.update(move |ui| {
        let Some(draft) = ui.assistant.settings.as_mut() else {
            return Vec::new();
        };
        *draft = SettingsDraft {
            testing: true,
            ..SettingsDraft::from_prefs(&prefs)
        };
        vec![Effect::Send {
            table: TableId::Pods,
            command: Command::AssistantTest,
        }]
    });
}

/// "Oublier": the key leaves the store, then the preferences say no key is saved (the
/// assistant is off until one is saved again).
fn forget(view: &View) {
    let mut start = false;
    edit(view, |draft| {
        start = !draft.busy;
        draft.busy = true;
    });
    if !start {
        return;
    }
    on_key_store(
        view,
        |store| store.forget(),
        |view, worked| {
            if !worked {
                key_store_failed(view);
                return;
            }
            if let Some(writer) = &view.app.preferences {
                let prefs = AssistantPrefs {
                    key_saved: false,
                    ..writer.current().assistant
                };
                let _ = writer.set_assistant(prefs);
            }
            edit(view, |draft| {
                draft.busy = false;
                draft.key_saved = false;
                draft.replacing = false;
                draft.key.clear();
                draft.key_problem = None;
                draft.testing = false;
            });
        },
    );
}

/// The verdict line of the last test.
fn verdict(view: &View, draft: &SettingsDraft) -> Option<(String, bool)> {
    if !draft.testing {
        return None;
    }
    let catalog = view.catalog();
    Some(match &view.data.assistant.tested {
        None => (catalog.text(keys::ASSISTANT_SETTINGS_TESTING), true),
        Some(TestResult::Ok) => (catalog.text(keys::ASSISTANT_SETTINGS_TEST_OK), true),
        Some(TestResult::Failed { code, params }) => (
            display_safe(&catalog.message(*code, params, view.frame.now)).into_owned(),
            false,
        ),
    })
}

/// Gives the focus to a field as it mounts.
fn focus_on_mount(event: MountedEvent) {
    let element = event.data();
    spawn(async move {
        let _ = element.set_focus(true).await;
    });
}

/// The dialog, while it shows.
pub fn dialog(view: &View) -> Element {
    if !shown(view) {
        return rsx! {};
    }
    let Some(draft) = view.ui.assistant.settings.clone() else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let title = catalog.text(keys::ASSISTANT_SETTINGS_TITLE);
    let intro = catalog.text(keys::ASSISTANT_SETTINGS_INTRO);
    let url_label = catalog.text(keys::ASSISTANT_SETTINGS_URL);
    let url_help = catalog.text(if draft.url_problem {
        keys::ASSISTANT_SETTINGS_URL_INVALID
    } else {
        keys::ASSISTANT_SETTINGS_URL_HINT
    });
    let model_label = catalog.text(keys::ASSISTANT_SETTINGS_MODEL);
    let model_help = catalog.text(if draft.model_problem {
        keys::ASSISTANT_SETTINGS_MODEL_INVALID
    } else {
        keys::ASSISTANT_SETTINGS_MODEL_HINT
    });
    let key_label = catalog.text(keys::ASSISTANT_SETTINGS_KEY);
    let key_help = catalog.text(match draft.key_problem {
        None => keys::ASSISTANT_SETTINGS_KEY_WHERE,
        Some(KeyFieldProblem::Invalid) => keys::ASSISTANT_SETTINGS_KEY_INVALID,
        Some(KeyFieldProblem::Needed) => keys::ASSISTANT_SETTINGS_KEY_NEEDED,
        Some(KeyFieldProblem::KeychainFailed) => keys::ASSISTANT_SETTINGS_KEYCHAIN_FAILED,
    });
    let key_saved = catalog.text(keys::ASSISTANT_SETTINGS_KEY_SAVED);
    let replace_label = catalog.text(keys::ASSISTANT_SETTINGS_REPLACE);
    let forget_label = catalog.text(keys::ASSISTANT_SETTINGS_FORGET);
    let sent_title = catalog.text(keys::ASSISTANT_SETTINGS_SENT_TITLE);
    let sent_body = catalog.text(keys::ASSISTANT_SETTINGS_SENT_BODY);
    let save_label = catalog.text(keys::ASSISTANT_SETTINGS_SAVE);
    let save_test_label = catalog.text(keys::ASSISTANT_SETTINGS_SAVE_TEST);
    let cancel_label = catalog.text(keys::ACTION_CANCEL);
    let needs_context = catalog.text(keys::ASSISTANT_SETTINGS_TEST_NEEDS_CONTEXT);
    let no_context = view.frame.no_context();
    let verdict = verdict(view, &draft);
    let in_flight = draft.testing && view.data.assistant.tested.is_none();
    let first = draft.first_empty_field().unwrap_or(SettingsField::Url);
    let key_field = draft.key_field_shown();
    let url_value = draft.base_url.clone();
    let model_value = draft.model.clone();
    let url_view = view.clone();
    let model_view = view.clone();
    let key_view = view.clone();
    let replace_view = view.clone();
    let forget_view = view.clone();
    let test_view = view.clone();
    let cancel_view = view.clone();
    let save_view = view.clone();
    rsx! {
        div { class: "modal-scrim", "aria-hidden": "true" }
        div {
            class: "dialog protected-confirm assistant-settings on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            h2 { "{title}" }
            p { class: "note", "{intro}" }
            div { class: "as-fields",
                div { class: "as-field",
                    label { r#for: URL_ID, "{url_label}" }
                    div { class: "as-field-input",
                        input {
                            id: URL_ID,
                            r#type: "text",
                            spellcheck: "false",
                            autocomplete: "off",
                            value: "{url_value}",
                            onmounted: move |event| {
                                if first == SettingsField::Url {
                                    focus_on_mount(event);
                                }
                            },
                            oninput: move |event| {
                                let text = event.value();
                                edit(
                                    &url_view,
                                    move |draft| {
                                        draft.base_url = text;
                                        draft.url_problem = false;
                                    },
                                );
                            },
                        }
                        span { class: if draft.url_problem { "as-help bad" } else { "as-help" },
                            "{url_help}"
                        }
                    }
                }
                div { class: "as-field",
                    label { r#for: MODEL_ID, "{model_label}" }
                    div { class: "as-field-input",
                        input {
                            id: MODEL_ID,
                            r#type: "text",
                            spellcheck: "false",
                            autocomplete: "off",
                            value: "{model_value}",
                            onmounted: move |event| {
                                if first == SettingsField::Model {
                                    focus_on_mount(event);
                                }
                            },
                            oninput: move |event| {
                                let text = event.value();
                                edit(
                                    &model_view,
                                    move |draft| {
                                        draft.model = text;
                                        draft.model_problem = false;
                                    },
                                );
                            },
                        }
                        span { class: if draft.model_problem { "as-help bad" } else { "as-help" },
                            "{model_help}"
                        }
                    }
                }
                div { class: "as-field",
                    if key_field {
                        label { r#for: KEY_ID, "{key_label}" }
                    } else {
                        span { class: "as-label", "{key_label}" }
                    }
                    div { class: "as-field-input",
                        if key_field {
                            // Not bound to the draft: the typed key never goes back into
                            // the page.
                            input {
                                id: KEY_ID,
                                r#type: "password",
                                spellcheck: "false",
                                autocomplete: "off",
                                onmounted: move |event| {
                                    if first == SettingsField::Key {
                                        focus_on_mount(event);
                                    }
                                },
                                oninput: move |event| {
                                    let text = event.value();
                                    edit(
                                        &key_view,
                                        move |draft| {
                                            draft.key = text;
                                            draft.key_problem = None;
                                        },
                                    );
                                },
                            }
                        } else {
                            div { class: "as-key-saved",
                                span { class: "as-saved-dot", "aria-hidden": "true" }
                                span { class: "as-saved-text", "{key_saved}" }
                                button {
                                    class: "btn small",
                                    r#type: "button",
                                    disabled: draft.busy,
                                    onclick: move |_| {
                                        edit(
                                            &replace_view,
                                            |draft| {
                                                draft.replacing = true;
                                                draft.key.clear();
                                                draft.key_problem = None;
                                            },
                                        )
                                    },
                                    "{replace_label}"
                                }
                                button {
                                    class: "btn small",
                                    r#type: "button",
                                    disabled: draft.busy,
                                    onclick: move |_| forget(&forget_view),
                                    "{forget_label}"
                                }
                            }
                        }
                        span { class: if draft.key_problem.is_some() { "as-help bad" } else { "as-help" },
                            "{key_help}"
                        }
                    }
                }
            }
            div { class: "as-info",
                p { class: "as-info-title", "{sent_title}" }
                p { "{sent_body}" }
            }
            if let Some((text, good)) = verdict {
                p {
                    class: if good { "as-verdict good" } else { "as-verdict bad" },
                    role: "status",
                    "{text}"
                }
            }
            if no_context {
                p { class: "as-help", "{needs_context}" }
            }
            div { class: "dialog-actions",
                button {
                    class: "btn as-test",
                    r#type: "button",
                    disabled: no_context || draft.busy || in_flight,
                    onclick: move |_| save(&test_view, true),
                    "{save_test_label}"
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| cancel_view.update(close_settings),
                    "{cancel_label}"
                }
                button {
                    class: "btn primary",
                    r#type: "button",
                    disabled: draft.busy,
                    onclick: move |_| save(&save_view, false),
                    "{save_label}"
                }
            }
        }
    }
}
