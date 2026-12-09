//! The display sanitizer for cluster text.
//!
//! Raw messages are already sanitized when they enter the core
//! ([`crate::model::RawMessage::sanitized`]). Other cluster strings (reasons, label
//! values, names read by a renderer) go through [`display_safe`] before they are shown,
//! so that no text from the cluster can move the cursor, clear a terminal or reorder a
//! line with bidi controls.

// The rule lives in kd-api, so that the core and the UI strip the same characters.
pub use kd_api::text::{display_safe, is_unsafe_for_display};

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    #[test]
    fn clean_text_is_borrowed() {
        let text = "secret \"db\" not found\n\tretrying";
        assert!(matches!(display_safe(text), Cow::Borrowed(_)));
    }

    #[test]
    fn strips_c0_and_c1_controls() {
        let text = "a\u{1b}[2Jb\u{7}c\rd\u{7f}e\u{9b}f\u{85}g";
        assert_eq!(display_safe(text), "a[2Jbcdefg");
    }

    #[test]
    fn strips_bidi_controls() {
        let text = "\u{202E}gpj.exe\u{202C} \u{2066}x\u{2069} \u{200E}y\u{200F}\u{61C}";
        assert_eq!(display_safe(text), "gpj.exe x y");
    }

    #[test]
    fn keeps_other_unicode() {
        let text = "échec · 失败 · ошибка 🙂";
        assert_eq!(display_safe(text), text);
    }
}
