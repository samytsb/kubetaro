//! The language of the UI and the language menu of the sidebar foot.
//!
//! The app opens in the language of `--lang`, else the one picked in the app (kd-shell
//! `preferences.toml`), else English (`main.rs`). The globe button of the sidebar foot
//! shows the code of the language ("EN") and opens a listbox of the five languages,
//! each under its own name (English, Français, Español, Deutsch, Português), the
//! current one checked. With the mouse: a click picks, a click outside closes. With the
//! keyboard: Enter, Space, ↓ or ↑ on the button open it; ↑ ↓ Home End move, Enter or
//! Space picks, Escape or Tab closes. The focus goes back to the button when it closes,
//! or to the filter field of the context picker while the picker is the main panel (no
//! context open yet: its keys work from that field).
//!
//! A pick changes [`UiState::language`]: the next render builds its catalog in that
//! language ([`crate::ui::App`]), so every text of the window changes at once, and the
//! choice is saved off the UI thread ([`Effect::SaveLanguage`]).
//!
//! Pure: the reducer is tested without a webview.

use kd_catalog::Locale;

use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, KeyOutcome};
use crate::state::UiState;

/// The languages of the menu, in order (English first).
pub const LANGUAGES: [Locale; 5] = Locale::ALL;

/// The language menu of the sidebar foot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LanguageMenu {
    /// The listbox is open.
    pub open: bool,
    /// The keyboard row, an index into [`LANGUAGES`].
    pub cursor: usize,
}

/// The row of `locale` in the menu.
pub fn position(locale: Locale) -> usize {
    LANGUAGES
        .iter()
        .position(|language| *language == locale)
        .unwrap_or(0)
}

/// The language of the menu row `index` (the last one past the end).
pub fn language_at(index: usize) -> Locale {
    LANGUAGES[index.min(LANGUAGES.len() - 1)]
}

/// The code of the language button: "EN", "FR", ...
pub fn button_code(locale: Locale) -> String {
    locale.code().to_ascii_uppercase()
}

/// Opens the menu with the keyboard row on the current language. The context picker
/// closes (one overlay at a time), but while it is pinned (no context open: it is the
/// main panel); the listbox takes the focus when it mounts.
pub fn open_menu(ui: &mut UiState) -> Vec<Effect> {
    if ui.picker.open && !ui.picker.pinned {
        ui.picker = crate::state::PickerState::default();
    }
    ui.row_menu = None;
    ui.language_menu = LanguageMenu {
        open: true,
        cursor: position(ui.language),
    };
    Vec::new()
}

/// Closes the menu; the focus goes back to its button, or to the filter field of the
/// context picker when the picker is still open (pinned: [`open_menu`] closes any
/// other), whose keys work from that field only.
pub fn close_menu(ui: &mut UiState) -> Vec<Effect> {
    ui.language_menu.open = false;
    let target = if ui.picker.open {
        FocusTarget::PickerSearch
    } else {
        FocusTarget::LanguageButton
    };
    vec![Effect::Focus(target)]
}

/// A click on the button: opens the menu, or closes it.
pub fn toggle_menu(ui: &mut UiState) -> Vec<Effect> {
    if ui.language_menu.open {
        close_menu(ui)
    } else {
        open_menu(ui)
    }
}

/// Picks `locale`: the menu closes; a new language shows at once and is saved.
pub fn choose(ui: &mut UiState, locale: Locale) -> Vec<Effect> {
    let mut effects = close_menu(ui);
    if ui.language != locale {
        ui.language = locale;
        effects.push(Effect::SaveLanguage(locale));
    }
    effects
}

/// Whether a key on the language button opens the menu: Enter, Space, ↓ or ↑.
pub fn opens_menu(input: &KeyInput) -> bool {
    [KeyName::Enter, KeyName::ArrowDown, KeyName::ArrowUp]
        .iter()
        .any(|key| input.is(key))
        || input.is_char(" ")
}

/// The keys while the menu is open. It keeps every key (nothing under it reacts), but
/// the command shortcuts of the system (Cmd+Q, Cmd+C, ...) go on.
pub fn menu_key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    let last = LANGUAGES.len() - 1;
    let cursor = ui.language_menu.cursor.min(last);
    if input.is(&KeyName::Enter) || input.is_char(" ") {
        return KeyOutcome::handled(choose(ui, language_at(cursor)));
    }
    if input.is(&KeyName::Escape) || input.key == KeyName::Tab {
        return KeyOutcome::handled(close_menu(ui));
    }
    let moved = if input.is(&KeyName::ArrowDown) {
        Some((cursor + 1).min(last))
    } else if input.is(&KeyName::ArrowUp) {
        Some(cursor.saturating_sub(1))
    } else if input.is(&KeyName::Home) || input.is(&KeyName::PageUp) {
        Some(0)
    } else if input.is(&KeyName::End) || input.is(&KeyName::PageDown) {
        Some(last)
    } else {
        None
    };
    if let Some(row) = moved {
        ui.language_menu.cursor = row;
        return KeyOutcome::handled(Vec::new());
    }
    if input.command && input.digit.is_none() {
        return KeyOutcome::ignored();
    }
    KeyOutcome::handled(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: KeyName) -> KeyInput {
        KeyInput::plain(name)
    }

    #[test]
    fn the_menu_opens_on_the_current_language_and_closes_the_picker() {
        let mut ui = UiState {
            language: Locale::De,
            ..UiState::default()
        };
        ui.picker.open = true;
        ui.picker.query = "prod".to_string();
        assert!(open_menu(&mut ui).is_empty());
        assert_eq!(
            ui.language_menu,
            LanguageMenu {
                open: true,
                cursor: 3
            }
        );
        assert!(!ui.picker.open);
        assert!(ui.picker.query.is_empty());
        assert_eq!(
            toggle_menu(&mut ui),
            vec![Effect::Focus(FocusTarget::LanguageButton)]
        );
        assert!(!ui.language_menu.open);
        assert_eq!(button_code(Locale::Pt), "PT");
        assert_eq!(language_at(99), Locale::Pt);
    }

    #[test]
    fn the_keyboard_moves_picks_and_closes() {
        let mut ui = UiState::default();
        assert_eq!(ui.language, Locale::En);
        open_menu(&mut ui);
        assert!(menu_key(&mut ui, &key(KeyName::ArrowUp)).handled);
        assert_eq!(ui.language_menu.cursor, 0, "stays on the first row");
        menu_key(&mut ui, &key(KeyName::ArrowDown));
        assert_eq!(ui.language_menu.cursor, 1);
        menu_key(&mut ui, &key(KeyName::End));
        assert_eq!(ui.language_menu.cursor, 4);
        menu_key(&mut ui, &key(KeyName::ArrowDown));
        assert_eq!(ui.language_menu.cursor, 4, "stays on the last row");
        menu_key(&mut ui, &key(KeyName::Home));
        menu_key(&mut ui, &key(KeyName::ArrowDown));
        // A letter does nothing, and nothing under the menu sees it.
        let letter = menu_key(&mut ui, &KeyInput::char("j"));
        assert!(letter.handled && letter.effects.is_empty());
        assert_eq!(ui.language_menu.cursor, 1);
        let picked = menu_key(&mut ui, &key(KeyName::Enter));
        assert!(picked.handled);
        assert_eq!(
            picked.effects,
            vec![
                Effect::Focus(FocusTarget::LanguageButton),
                Effect::SaveLanguage(Locale::Fr)
            ]
        );
        assert_eq!(ui.language, Locale::Fr);
        assert!(!ui.language_menu.open);

        // Escape closes without a change; Space picks; the current language is not
        // saved again.
        open_menu(&mut ui);
        assert_eq!(ui.language_menu.cursor, 1);
        menu_key(&mut ui, &key(KeyName::ArrowDown));
        let closed = menu_key(&mut ui, &key(KeyName::Escape));
        assert_eq!(
            closed.effects,
            vec![Effect::Focus(FocusTarget::LanguageButton)]
        );
        assert_eq!(ui.language, Locale::Fr);
        open_menu(&mut ui);
        let same = menu_key(&mut ui, &KeyInput::char(" "));
        assert_eq!(
            same.effects,
            vec![Effect::Focus(FocusTarget::LanguageButton)]
        );
        assert_eq!(ui.language, Locale::Fr);
        open_menu(&mut ui);
        assert!(menu_key(&mut ui, &key(KeyName::Tab)).handled);
        assert!(!ui.language_menu.open);
    }

    /// Over the pinned context picker (no context open yet), closing the menu gives the
    /// focus back to the picker's field, never to the button: on the button, Enter and
    /// the arrows would open the menu again instead of reaching the picker.
    #[test]
    fn over_the_pinned_picker_the_field_gets_the_focus_back() {
        let mut ui = UiState::default();
        ui.picker.open = true;
        ui.picker.pinned = true;
        ui.picker.highlighted = Some("prod-eu-west".to_string());
        open_menu(&mut ui);
        assert!(ui.language_menu.open && ui.picker.open && ui.picker.pinned);
        let picked = menu_key(&mut ui, &key(KeyName::ArrowDown));
        assert!(picked.handled);
        let picked = menu_key(&mut ui, &key(KeyName::Enter));
        assert_eq!(
            picked.effects,
            vec![
                Effect::Focus(FocusTarget::PickerSearch),
                Effect::SaveLanguage(Locale::Fr)
            ]
        );
        assert!(ui.picker.open && ui.picker.pinned);
        assert_eq!(ui.picker.highlighted.as_deref(), Some("prod-eu-west"));
        for closing in [key(KeyName::Escape), key(KeyName::Tab)] {
            open_menu(&mut ui);
            assert_eq!(
                menu_key(&mut ui, &closing).effects,
                vec![Effect::Focus(FocusTarget::PickerSearch)],
                "{closing:?}"
            );
        }
        // A click on the button (or outside the menu) closes it the same way.
        open_menu(&mut ui);
        assert_eq!(
            toggle_menu(&mut ui),
            vec![Effect::Focus(FocusTarget::PickerSearch)]
        );
        assert_eq!(
            choose(&mut ui, Locale::En),
            vec![
                Effect::Focus(FocusTarget::PickerSearch),
                Effect::SaveLanguage(Locale::En)
            ]
        );
    }

    #[test]
    fn system_shortcuts_go_on_and_the_button_keys_open() {
        let mut ui = UiState::default();
        open_menu(&mut ui);
        let quit = KeyInput {
            command: true,
            ..KeyInput::char("q")
        };
        assert!(!menu_key(&mut ui, &quit).handled);
        // Cmd+1 would move the focus under the menu: kept.
        assert!(menu_key(&mut ui, &KeyInput::command_digit(1)).handled);
        assert!(ui.language_menu.open);
        for opening in [
            key(KeyName::Enter),
            key(KeyName::ArrowDown),
            key(KeyName::ArrowUp),
            KeyInput::char(" "),
        ] {
            assert!(opens_menu(&opening), "{opening:?}");
        }
        assert!(!opens_menu(&key(KeyName::Escape)));
        assert!(!opens_menu(&KeyInput::char("a")));
    }

    #[test]
    fn a_click_picks_the_language() {
        let mut ui = UiState::default();
        open_menu(&mut ui);
        let effects = choose(&mut ui, Locale::Pt);
        assert_eq!(ui.language, Locale::Pt);
        assert!(effects.contains(&Effect::SaveLanguage(Locale::Pt)));
        assert_eq!(position(Locale::Pt), 4);
        assert_eq!(
            LANGUAGES.map(Locale::native_name),
            ["English", "Français", "Español", "Deutsch", "Português"]
        );
    }
}
