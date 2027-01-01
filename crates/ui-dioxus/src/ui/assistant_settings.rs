//! The settings dialog of the assistant ("Réglages de l'assistant…"): the base URL of
//! the OpenAI-compatible server, the model, and the API key.
//!
//! The URL and the model go to the preferences; the key goes to the key store of the
//! source ([`crate::source::Source::key_store`]: the store of the system in the app, a
//! store in memory in the tests), on a thread of its own (`kd-ui-keychain`: the store
//! blocks), whose answer comes back through a oneshot channel awaited on the UI. When the
//! system cannot save the key, the dialog says so and offers to keep it in memory until
//! the app quits; nothing is kept without that press. The typed key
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
use kd_shell::assistant::{AssistantPrefs, KeyPlace, KeyStoreError};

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

/// The ids of what is said under each field.
const URL_HELP_ID: &str = "kd-as-url-help";
const MODEL_HELP_ID: &str = "kd-as-model-help";
const KEY_HELP_ID: &str = "kd-as-key-help";

/// Whether the dialog shows: it is open, and neither the context picker nor a dialog of live
/// mode, of a protected action or of a port-forward comes over it.
pub fn shown(view: &View) -> bool {
    view.ui.assistant.settings.is_some()
        && !view.ui.picker.open
        && crate::live::modal(&view.ui, &view.frame).is_none()
        && !super::protected::dialog_open(view)
}

/// Opens the dialog from what the preferences hold; its first empty field takes the
/// focus. The last verdict of a test is forgotten.
pub fn open(view: &View) {
    let draft = draft_of(view, &super::assistant::prefs(view));
    let mut data = view.host_data;
    data.with_mut(|data| data.assistant.tested = None);
    view.update(move |ui| {
        ui.more_menu = false;
        ui.assistant.settings = Some(draft);
        Vec::new()
    });
}

/// The dialog as `prefs` set it, with the key kept in memory for this run, if any.
fn draft_of(view: &View, prefs: &AssistantPrefs) -> SettingsDraft {
    SettingsDraft::from_prefs_and_run(prefs, view.app.source.key_store().kept_for_run())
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
            && !ui.picker.open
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
/// on the UI with its answer.
fn on_key_store(
    view: &View,
    work: impl FnOnce(&dyn ApiKeyStore) -> Result<(), KeyStoreError> + Send + 'static,
    done: impl FnOnce(&View, Result<(), KeyStoreError>) + 'static,
) {
    let store = view.app.source.key_store();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let started = std::thread::Builder::new()
        .name("kd-ui-keychain".to_string())
        .spawn(move || {
            // The dialog may be gone: nobody listens any more.
            let _ = sender.send(work(store.as_ref()));
        });
    if started.is_err() {
        done(view, Err(KeyStoreError::Denied));
        return;
    }
    let view = view.clone();
    spawn(async move {
        let answer = receiver.await.unwrap_or(Err(KeyStoreError::Denied));
        done(&view, answer);
    });
}

/// The key store refused, or there is none: the dialog says so under the key field,
/// nothing is saved.
fn key_store_failed(view: &View, error: KeyStoreError) {
    edit(view, move |draft| {
        draft.busy = false;
        draft.key_problem = Some(match error {
            KeyStoreError::Unavailable => KeyFieldProblem::NoStore,
            KeyStoreError::Refused { .. } | KeyStoreError::Denied => {
                KeyFieldProblem::KeychainFailed
            }
        });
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
            move |view, answer| match answer {
                Ok(()) => saved(view, prefs, then_test),
                Err(error) => key_store_failed(view, error),
            },
        ),
    }
}

/// "Garder jusqu'à la fermeture", offered when the system cannot save the key: the fields
/// are checked again, the key stays in the memory of the app, and the preferences do not
/// say that a new key is saved.
fn keep_for_run(view: &View) {
    let mut plan = None;
    let mut saved_before = false;
    edit(view, |draft| {
        if draft.busy {
            return;
        }
        saved_before = draft.key_saved;
        plan = check_settings(draft);
        draft.busy = plan.is_some();
    });
    let Some(SavePlan {
        prefs,
        key: Some(key),
    }) = plan
    else {
        return;
    };
    let prefs = AssistantPrefs {
        key_saved: saved_before,
        ..prefs
    };
    on_key_store(
        view,
        move |store| store.keep_for_run(&key),
        move |view, answer| match answer {
            Ok(()) => saved(view, prefs, false),
            Err(error) => key_store_failed(view, error),
        },
    );
}

/// The key is in its store or in memory (or was already): the preferences are written,
/// then the dialog closes, or asks the host for a test.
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
    let tested = SettingsDraft {
        testing: true,
        ..draft_of(view, &prefs)
    };
    view.update(move |ui| {
        let Some(draft) = ui.assistant.settings.as_mut() else {
            return Vec::new();
        };
        *draft = tested;
        vec![Effect::Send {
            table: TableId::Pods,
            command: Command::AssistantTest,
        }]
    });
}

/// "Oublier": the key in use leaves its place, then the preferences say no key is saved
/// (the assistant is off until one is saved again). A key kept in memory goes alone: one
/// saved before it is still saved, and shows again.
fn forget(view: &View) {
    let mut start = false;
    let mut saved_stays = false;
    edit(view, |draft| {
        start = !draft.busy;
        draft.busy = true;
        saved_stays = draft.kept_for_run && draft.key_saved;
    });
    if !start {
        return;
    }
    on_key_store(
        view,
        |store| store.forget(),
        move |view, answer| {
            if let Err(error) = answer {
                key_store_failed(view, error);
                return;
            }
            if let Some(writer) = &view.app.preferences {
                let prefs = AssistantPrefs {
                    key_saved: saved_stays,
                    ..writer.current().assistant
                };
                let _ = writer.set_assistant(prefs);
            }
            edit(view, move |draft| {
                draft.busy = false;
                draft.key_saved = saved_stays;
                draft.kept_for_run = false;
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

/// The texts about the key that name its place on this system.
struct PlaceTexts {
    /// Beside the dot of a saved key.
    saved: &'static str,
    /// Under the key field: where the key goes.
    goes_to: &'static str,
    /// The place refused.
    refused: &'static str,
}

/// The texts of the place `place` keeps a key in.
fn place_texts(place: KeyPlace) -> PlaceTexts {
    match place {
        KeyPlace::Keychain => PlaceTexts {
            saved: keys::ASSISTANT_SETTINGS_KEY_SAVED,
            goes_to: keys::ASSISTANT_SETTINGS_KEY_WHERE,
            refused: keys::ASSISTANT_SETTINGS_KEYCHAIN_FAILED,
        },
        KeyPlace::CredentialManager => PlaceTexts {
            saved: keys::ASSISTANT_SETTINGS_KEY_SAVED_WINDOWS,
            goes_to: keys::ASSISTANT_SETTINGS_KEY_WHERE_WINDOWS,
            refused: keys::ASSISTANT_SETTINGS_STORE_FAILED_WINDOWS,
        },
        KeyPlace::Keyring => PlaceTexts {
            saved: keys::ASSISTANT_SETTINGS_KEY_SAVED_LINUX,
            goes_to: keys::ASSISTANT_SETTINGS_KEY_WHERE_LINUX,
            refused: keys::ASSISTANT_SETTINGS_STORE_FAILED_LINUX,
        },
        KeyPlace::Memory => PlaceTexts {
            saved: keys::ASSISTANT_SETTINGS_KEY_SAVED_MEMORY,
            goes_to: keys::ASSISTANT_SETTINGS_KEY_WHERE_MEMORY,
            refused: keys::ASSISTANT_SETTINGS_NO_STORE,
        },
    }
}

/// Gives the focus to a field as it mounts.
fn focus_on_mount(event: MountedEvent) {
    let element = event.data();
    spawn(async move {
        let _ = element.set_focus(true).await;
    });
}

/// Whether a field was refused, for a screen reader.
fn refused(problem: bool) -> &'static str {
    if problem { "true" } else { "false" }
}

/// What a field takes, or why it was refused: read with the field that has `id` as its
/// description. The id is on the words, not on the status: WebKitGTK reads nothing of an
/// element with a role.
fn help(id: &'static str, text: &str, problem: bool) -> Element {
    rsx! {
        span { class: if problem { "as-help bad" } else { "as-help" }, role: "status",
            span { id: id, "{text}" }
        }
    }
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
    // Where a saved key goes, and where the key in use is (the memory of this run, or
    // that same place).
    let place = view.app.source.key_store().place();
    let in_use = if draft.kept_for_run {
        KeyPlace::Memory
    } else {
        place
    };
    let key_help = catalog.text(match draft.key_problem {
        None if draft.key_field_shown() => place_texts(place).goes_to,
        None => place_texts(in_use).goes_to,
        Some(KeyFieldProblem::Invalid) => keys::ASSISTANT_SETTINGS_KEY_INVALID,
        Some(KeyFieldProblem::Needed) => keys::ASSISTANT_SETTINGS_KEY_NEEDED,
        Some(KeyFieldProblem::KeychainFailed) => place_texts(place).refused,
        Some(KeyFieldProblem::NoStore) => keys::ASSISTANT_SETTINGS_NO_STORE,
    });
    let key_saved = catalog.text(place_texts(in_use).saved);
    let offers_memory = draft.offers_memory();
    let memory_offer = catalog.text(keys::ASSISTANT_SETTINGS_MEMORY_OFFER);
    let memory_label = catalog.text(keys::ASSISTANT_SETTINGS_KEEP_IN_MEMORY);
    let memory_view = view.clone();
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
                            "aria-invalid": refused(draft.url_problem),
                            "aria-describedby": URL_HELP_ID,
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
                        {help(URL_HELP_ID, &url_help, draft.url_problem)}
                    }
                }
                div { class: "as-field",
                    label { r#for: MODEL_ID, "{model_label}" }
                    div { class: "as-field-input",
                        input {
                            id: MODEL_ID,
                            r#type: "text",
                            "aria-invalid": refused(draft.model_problem),
                            "aria-describedby": MODEL_HELP_ID,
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
                        {help(MODEL_HELP_ID, &model_help, draft.model_problem)}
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
                                "aria-invalid": refused(draft.key_problem.is_some()),
                                "aria-describedby": KEY_HELP_ID,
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
                                    "aria-disabled": if draft.busy { "true" },
                                    onclick: move |_| {
                                        edit(
                                            &replace_view,
                                            |draft| {
                                                if draft.busy {
                                                    return;
                                                }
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
                                    "aria-disabled": if draft.busy { "true" },
                                    onclick: move |_| forget(&forget_view),
                                    "{forget_label}"
                                }
                            }
                        }
                        {help(KEY_HELP_ID, &key_help, draft.key_problem.is_some())}
                        if offers_memory {
                            div { class: "as-key-memory",
                                span { class: "as-help", "{memory_offer}" }
                                button {
                                    class: "btn small",
                                    r#type: "button",
                                    "aria-disabled": if draft.busy { "true" },
                                    onclick: move |_| keep_for_run(&memory_view),
                                    "{memory_label}"
                                }
                            }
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
                    disabled: no_context,
                    // Dimmed while it runs, and it keeps the focus.
                    "aria-disabled": if draft.busy || in_flight { "true" },
                    onclick: move |_| {
                        if !in_flight {
                            save(&test_view, true);
                        }
                    },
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
                    "aria-disabled": if draft.busy { "true" },
                    onclick: move |_| save(&save_view, false),
                    "{save_label}"
                }
            }
        }
    }
}
