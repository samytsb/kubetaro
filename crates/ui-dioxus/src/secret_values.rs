//! The values of the Secret open in the detail ("Afficher les valeurs"), as plain data.
//!
//! The button of the key list (and "Afficher les valeurs" of the palette) sends ONE
//! [`Command::ShowSecretValues`] ([`show`]). There is no confirmation and no timer: the
//! host checks that the Secret is the one open in the detail and that it is connected,
//! then reads it with one `GET`. It answers [`Event::SecretValuesShown`] (every key of
//! `data`, sorted) or [`Event::SecretValuesFailed`] (a 403 carries the user and the
//! `kubectl auth can-i get secrets` command), and later [`Event::SecretValuesHidden`]
//! when the values must go. The UI folds them into
//! [`crate::source::HostData::secret_values`] with [`apply`].
//!
//! # Accept rules
//!
//! An answer may arrive late (after "Masquer", another object, another Secret asked
//! from the palette). [`apply`] compares it with its own state, never with the open
//! detail (it has no UI state):
//! - `SecretValuesShown` is taken only while it is [`ValuesState::Reading`] that same
//!   Secret; anything else drops the event, so its values are dropped and wiped;
//! - `SecretValuesFailed` and `SecretValuesHidden` apply only to that same Secret;
//! - `SecretValuesHidden { Asked }` never clears a `Reading` (it is the echo of a
//!   "Masquer" the UI already applied; a new read may be on its way).
//!
//! The state goes to `Reading` in one place, [`sent`], for every sender of the command
//! (the button, the palette).
//!
//! # Where the values live
//!
//! The values are [`kd_api::RevealedValue`]s: their `Debug` and JSON forms never hold
//! the text, and the text is wiped when the last clone goes. They stay here while the
//! Secret is open, on any tab of its detail; leaving it ([`forget_elsewhere`]),
//! "Masquer" ([`hide`]), a change or a delete of the Secret, the end of the connection
//! or an engine rebuild drops them. They are drawn as one text node each (never an
//! attribute, a list key or a script), never logged and never sent anywhere: the
//! assistant never receives them.

use kd_api::detail::DetailTab;
use kd_api::secret_values::{HideReason, SecretValue};
use kd_api::{Code, Command, Event, ObjectKey, Params};

use crate::clipboard::Copied;
use crate::state::UiState;

/// The id of the `kubectl auth can-i get secrets` command of a refused read ("Copier la
/// commande" copies its text).
pub const VALUES_COMMAND_ID: &str = "kd-values-command";

/// The id of the element that holds the value of row `index` ("Copier" outside macOS
/// copies its text, so a value never goes into a script).
pub fn value_element_id(index: usize) -> String {
    format!("kd-secret-value-{index}")
}

/// The values of one Secret: which Secret, and where its read stands.
#[derive(Debug, Clone, PartialEq)]
pub struct SecretValuesData {
    /// The Secret.
    pub secret: ObjectKey,
    /// Where it stands.
    pub state: ValuesState,
}

/// Where the read of the values of a Secret stands.
#[derive(Debug, Clone, PartialEq)]
pub enum ValuesState {
    /// The command was sent; the host reads the Secret.
    Reading,
    /// The values, sorted by key (their `Debug` form hides them).
    Shown {
        /// Every key of `data` and its value.
        values: Vec<SecretValue>,
    },
    /// The read failed.
    Failed {
        /// Why (`reveal.forbidden`, `protected.offline`, …).
        code: Code,
        /// Its parameters (never a value).
        params: Params,
    },
    /// The host hid the values: the Secret changed or was deleted.
    Changed,
}

/// A value was copied ("Copié · …" next to its row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyNote {
    /// The Secret.
    pub secret: ObjectKey,
    /// The key.
    pub key: String,
    /// The clipboard is cleared after 30 s (macOS); otherwise the note says to clear
    /// it by hand.
    pub clears: bool,
}

/// What the UI owns about the values: the "Copié" note.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SecretValuesUi {
    /// The last value copied, while its Secret shows its values.
    pub copied: Option<CopyNote>,
}

/// "Afficher les valeurs" of `secret`: one read of the Secret open in the detail.
pub fn show(secret: &ObjectKey) -> Command {
    Command::ShowSecretValues {
        secret: secret.clone(),
    }
}

/// "Masquer": the values go (the host forgets a read on its way too).
pub fn hide() -> Command {
    Command::HideSecretValues
}

/// "Afficher les valeurs" clicked: the command to send. `None` while the click guard of
/// the detail runs ([`UiState::detail_click_guarded`]): the click is the second half of
/// the double click that opened the detail, and would put every value on screen.
pub fn show_click(ui: &UiState, secret: &ObjectKey) -> Option<Command> {
    (!ui.detail_click_guarded()).then(|| show(secret))
}

/// "Masquer" clicked: the values and the "Copié" note go now (the host's echo
/// changes nothing more). Returns the command that tells the host ([`hide`]).
pub fn hide_click(data: &mut Option<SecretValuesData>, ui: &mut SecretValuesUi) -> Command {
    *data = None;
    ui.copied = None;
    hide()
}

/// The Secret whose values `command` asks for ([`Command::ShowSecretValues`]).
pub fn asked(command: &Command) -> Option<&ObjectKey> {
    match command {
        Command::ShowSecretValues { secret } => Some(secret),
        _ => None,
    }
}

/// [`show`] of `secret` was sent to the host: its values are [`ValuesState::Reading`].
/// The one place that sets it, for every sender (the button, the palette): an answer is
/// taken only while it is read ([`apply`]).
pub fn sent(data: &mut Option<SecretValuesData>, secret: &ObjectKey) {
    *data = Some(SecretValuesData {
        secret: secret.clone(),
        state: ValuesState::Reading,
    });
}

/// Folds one event of the host (see the accept rules of the module). Returns the
/// Secret whose full YAML must go too: it changed, or the connection ended
/// (`SecretValuesHidden { Changed | SessionEnded }`).
pub fn apply(data: &mut Option<SecretValuesData>, event: Event) -> Option<ObjectKey> {
    match event {
        Event::SecretValuesShown { secret, values, .. } => {
            if reading(data, &secret) {
                *data = Some(SecretValuesData {
                    secret,
                    state: ValuesState::Shown { values },
                });
            }
            None
        }
        Event::SecretValuesFailed {
            secret,
            code,
            params,
        } => {
            if reading(data, &secret) {
                *data = Some(SecretValuesData {
                    secret,
                    state: ValuesState::Failed { code, params },
                });
            }
            None
        }
        Event::SecretValuesHidden { secret, reason } => {
            let ours = data.as_ref().is_some_and(|values| values.secret == secret);
            if ours {
                match reason {
                    HideReason::Changed => {
                        *data = Some(SecretValuesData {
                            secret: secret.clone(),
                            state: ValuesState::Changed,
                        });
                    }
                    HideReason::Asked if reading(data, &secret) => {}
                    HideReason::Asked | HideReason::Navigation | HideReason::SessionEnded => {
                        *data = None;
                    }
                }
            }
            matches!(reason, HideReason::Changed | HideReason::SessionEnded).then_some(secret)
        }
        _ => None,
    }
}

/// Whether `data` is the read of `secret`, under way.
fn reading(data: &Option<SecretValuesData>, secret: &ObjectKey) -> bool {
    data.as_ref()
        .is_some_and(|values| &values.secret == secret && values.state == ValuesState::Reading)
}

/// Where the values of `secret` stand, if they are its own.
pub fn state_of<'a>(
    data: &'a Option<SecretValuesData>,
    secret: &ObjectKey,
) -> Option<&'a ValuesState> {
    data.as_ref()
        .filter(|values| &values.secret == secret)
        .map(|values| &values.state)
}

/// The value of row `index` of `secret`, if it is shown and its key is `key`.
pub fn shown_value<'a>(
    data: &'a Option<SecretValuesData>,
    secret: &ObjectKey,
    index: usize,
    key: &str,
) -> Option<&'a SecretValue> {
    match state_of(data, secret)? {
        ValuesState::Shown { values } => values.get(index).filter(|value| value.key == key),
        _ => None,
    }
}

/// Drops what belongs to a Secret the detail no longer shows (another object, no
/// detail): its values or its read, and a "Copié" note of values no longer shown. A
/// tab change inside the same Secret keeps them. Returns whether values were shown or
/// being read: the host must then be told ([`hide`]).
pub fn forget_elsewhere(ui: &mut UiState, data: &mut Option<SecretValuesData>) -> bool {
    let open = ui.detail.as_ref().map(|detail| &detail.key);
    let mut tell_host = false;
    if let Some(values) = data.as_ref()
        && Some(&values.secret) != open
    {
        tell_host = matches!(
            values.state,
            ValuesState::Reading | ValuesState::Shown { .. }
        );
        *data = None;
    }
    let note_kept = ui.secret_values.copied.as_ref().is_some_and(|note| {
        Some(&note.secret) == open
            && matches!(
                state_of(data, &note.secret),
                Some(ValuesState::Shown { .. })
            )
    });
    if !note_kept {
        ui.secret_values.copied = None;
    }
    tell_host
}

/// What "Copier" of the value of `key` says, from what the clipboard did: on the
/// clipboard and cleared after 30 s (macOS), or copied inside the webview and not
/// cleared by itself; nothing when the clipboard refused it. Pure: the tests go through
/// it, never through the real clipboard.
pub fn copy_note(secret: &ObjectKey, key: &str, copied: Copied) -> Option<CopyNote> {
    let clears = match copied {
        Copied::ClearedLater => true,
        Copied::Unsupported => false,
        Copied::Failed => return None,
    };
    Some(CopyNote {
        secret: secret.clone(),
        key: key.to_string(),
        clears,
    })
}

/// After the full YAML of `dropped` went (the Secret changed, or the connection ended):
/// the YAML tab of that Secret, if it is still open and waits for its text, asks again
/// (one `RequestYaml`). The marker is taken either way.
pub fn yaml_again(ui: &UiState, dropped: &mut Option<ObjectKey>) -> Option<Command> {
    let key = dropped.take()?;
    let detail = ui.detail.as_ref()?;
    (detail.key == key && detail.tab == DetailTab::Yaml && detail.yaml_requested)
        .then_some(Command::RequestYaml { key })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protected::fixture::secret_value;
    use kd_api::Kind;
    use kd_api::secret_values::RevealedEncoding;

    const WITNESS: &str = "kd-witness-unit";

    fn secret(name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::Secret, "payments", name)
    }

    fn shown(name: &str) -> Event {
        Event::SecretValuesShown {
            secret: secret(name),
            resource_version: Some("1".to_string()),
            values: vec![secret_value("password", RevealedEncoding::Text, WITNESS)],
        }
    }

    fn hidden(name: &str, reason: HideReason) -> Event {
        Event::SecretValuesHidden {
            secret: secret(name),
            reason,
        }
    }

    #[test]
    fn only_the_read_under_way_takes_its_answer() {
        let mut data = None;
        assert_eq!(apply(&mut data, shown("db")), None);
        assert_eq!(data, None, "nobody asked");
        sent(&mut data, &secret("db"));
        assert_eq!(state_of(&data, &secret("db")), Some(&ValuesState::Reading));
        apply(&mut data, shown("other"));
        assert_eq!(state_of(&data, &secret("db")), Some(&ValuesState::Reading));
        apply(&mut data, shown("db"));
        assert!(matches!(
            state_of(&data, &secret("db")),
            Some(ValuesState::Shown { values }) if values.len() == 1
        ));
        assert!(!format!("{data:?}").contains(WITNESS));
        // Already shown: a second answer changes nothing.
        let before = data.clone();
        apply(&mut data, shown("db"));
        assert_eq!(data, before);
    }

    #[test]
    fn a_hide_applies_to_its_own_secret_only() {
        let mut data = None;
        sent(&mut data, &secret("b"));
        assert_eq!(apply(&mut data, hidden("a", HideReason::Navigation)), None);
        assert_eq!(state_of(&data, &secret("b")), Some(&ValuesState::Reading));
        apply(&mut data, hidden("b", HideReason::Asked));
        assert_eq!(state_of(&data, &secret("b")), Some(&ValuesState::Reading));
        apply(&mut data, shown("b"));
        assert_eq!(
            apply(&mut data, hidden("b", HideReason::Changed)),
            Some(secret("b"))
        );
        assert_eq!(state_of(&data, &secret("b")), Some(&ValuesState::Changed));
        assert_eq!(
            apply(&mut data, hidden("b", HideReason::SessionEnded)),
            Some(secret("b"))
        );
        assert_eq!(data, None);
    }

    #[test]
    fn the_yaml_tab_asks_again_only_while_it_waits() {
        let key = secret("db");
        let mut ui = UiState::default();
        let mut dropped = Some(key.clone());
        assert_eq!(yaml_again(&ui, &mut dropped), None);
        assert_eq!(dropped, None, "taken either way");
        let mut detail =
            crate::state::DetailUi::new(key.clone(), DetailTab::Yaml, crate::state::Region::Table);
        detail.yaml_requested = true;
        ui.detail = Some(detail);
        let mut dropped = Some(key.clone());
        assert_eq!(
            yaml_again(&ui, &mut dropped),
            Some(Command::RequestYaml { key: key.clone() })
        );
        let mut dropped = Some(secret("other"));
        assert_eq!(yaml_again(&ui, &mut dropped), None);
    }
}
