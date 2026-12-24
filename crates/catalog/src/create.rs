//! The texts of the creation from a text of manifests: its editor, its popup, its toast and
//! its report. The messages of its codes are with the ones of the other codes
//! ([`crate::codes`]); the editor shares "Vérifier…" and the buttons of its question with
//! the YAML tab ([`crate::keys::EDIT_CHECK`]), the popup its progress and "Arrêter" with a
//! group ([`crate::group::keys`]).

/// The keys, each with its English text.
pub mod keys {
    /// "Create from YAML…": the entry of the palette and of the "⋯" menu.
    pub const ACTION: &str = "create.action";
    /// "Create from YAML": the title of the editor.
    pub const TITLE: &str = "create.title";
    /// "Manifests to create": what the text field is to a screen reader.
    pub const TEXT: &str = "create.text";
    /// "Paste one or several manifests, separated by ---": the empty text field.
    pub const PLACEHOLDER: &str = "create.placeholder";
    /// "Checked: {done} of {total}": the dry runs.
    pub const CHECKED: &str = "create.checked";
    /// "Line {line}": where a problem is.
    pub const LINE: &str = "create.line";
    /// "{count} problems, nothing was created" (counted).
    pub const REJECTED: &str = "create.rejected";

    /// "Create {kind} {name}": the title of the popup for one object.
    pub const ASK_ONE: &str = "create.ask_one";
    /// "Create {count} objects" (counted): the title for several.
    pub const ASK: &str = "create.ask";
    /// "Kind": the column of the kinds.
    pub const KIND: &str = "create.kind";
    /// "Create": the action button.
    pub const SUBMIT: &str = "create.submit";
    /// "They are created one by one, in this order. …".
    pub const IN_ORDER: &str = "create.in_order";
    /// "{count} objects name no namespace: they go to {namespace}" (counted).
    pub const DEFAULTED: &str = "create.defaulted";
    /// "{count} objects are not checked yet: …" (counted).
    pub const UNCHECKED: &str = "create.unchecked";

    /// "Created: {kind} {name}": the toast for one object.
    pub const DONE_ONE: &str = "create.done_one";
    /// "{count} objects created" (counted): the toast for several.
    pub const DONE: &str = "create.done";
    /// "The creation stopped before the end".
    pub const STOPPED: &str = "create.stopped";
    /// "Created: {objects}. Remove them from the text …".
    pub const CREATED: &str = "create.created";
    /// "Not sent: {objects}".
    pub const NOT_SENT: &str = "create.not_sent";

    /// "Discard this text?".
    pub const LEAVE_TITLE: &str = "create.leave_title";
    /// "The YAML to create will be lost: …": also in the question of a context switch.
    pub const LEAVE_BODY: &str = "create.leave_body";
}

/// Every key of these texts (the counted ones without `.one` and `.other`).
pub const ALL_KEYS: &[&str] = &[
    keys::ACTION,
    keys::TITLE,
    keys::TEXT,
    keys::PLACEHOLDER,
    keys::CHECKED,
    keys::LINE,
    keys::REJECTED,
    keys::ASK_ONE,
    keys::ASK,
    keys::KIND,
    keys::SUBMIT,
    keys::IN_ORDER,
    keys::DEFAULTED,
    keys::UNCHECKED,
    keys::DONE_ONE,
    keys::DONE,
    keys::STOPPED,
    keys::CREATED,
    keys::NOT_SENT,
    keys::LEAVE_TITLE,
    keys::LEAVE_BODY,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    #[test]
    fn every_key_has_a_text_in_every_locale() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            for key in ALL_KEYS {
                let text = if crate::strings::is_counted(key) {
                    catalog.text_count(key, 2, &[])
                } else {
                    catalog.text(key)
                };
                assert!(!text.is_empty() && text != *key, "{locale} {key}");
            }
        }
    }
}
