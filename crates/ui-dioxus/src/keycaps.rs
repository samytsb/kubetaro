//! How a key press is written on a keycap, for the keyboard of the system. No other file
//! writes the signs of an Apple keyboard.

use kd_catalog::{Catalog, keys};

use crate::shortcuts::Stroke;

/// The keyboard the caps are written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keyboard {
    /// An Apple one, which prints signs (`⌘ ⇧ N`). The default, so that a test reads the
    /// same caps on every system: the app asks for [`Keyboard::SYSTEM`].
    #[default]
    Mac,
    /// Any other one, which prints names, in the language of the app (`Ctrl Maj N`).
    Pc,
}

impl Keyboard {
    /// The one of this system.
    pub const SYSTEM: Keyboard = if cfg!(target_os = "macos") {
        Keyboard::Mac
    } else {
        Keyboard::Pc
    };
}

impl Stroke {
    /// The keycaps of this press on `keyboard`, in order: one for each key.
    pub fn caps(self, keyboard: Keyboard, catalog: &Catalog) -> Vec<String> {
        let key = |sign: &str, name: &'static str| match keyboard {
            Keyboard::Mac => sign.to_string(),
            Keyboard::Pc => catalog.text(name),
        };
        let command = || key("⌘", keys::KEY_CONTROL);
        let shift = || key("⇧", keys::KEY_SHIFT);
        let enter = || key("↵", keys::KEY_ENTER);
        let same = |cap: &str| cap.to_string();
        match self {
            // The space bar has no letter: its sign is the one keyboards print.
            Stroke::Char(" ") => vec![same("␣")],
            Stroke::Char(text) => vec![same(text)],
            Stroke::Shift(text) => vec![shift(), text.to_uppercase()],
            Stroke::Command(text) => vec![command(), text.to_uppercase()],
            Stroke::CommandShift(text) => vec![command(), shift(), text.to_uppercase()],
            Stroke::CommandDigit(digit) => vec![command(), digit.to_string()],
            Stroke::Enter => vec![enter()],
            Stroke::CommandEnter => vec![command(), enter()],
            Stroke::Tab => vec![match keyboard {
                Keyboard::Mac => same("⇥"),
                Keyboard::Pc => same("Tab"),
            }],
            Stroke::ShiftTab => match keyboard {
                Keyboard::Mac => vec![same("⇧⇥")],
                Keyboard::Pc => vec![shift(), same("Tab")],
            },
            Stroke::Up => vec![same("↑")],
            Stroke::Down => vec![same("↓")],
            Stroke::ShiftUp => vec![shift(), same("↑")],
            Stroke::ShiftDown => vec![shift(), same("↓")],
            Stroke::Left => vec![same("←")],
            Stroke::Right => vec![same("→")],
            Stroke::End => vec![same("End")],
            Stroke::Escape => vec![same("esc")],
            Stroke::ShiftEscape => vec![shift(), same("esc")],
            Stroke::Backspace => vec![key("⌫", keys::KEY_BACKSPACE)],
            Stroke::CommandBackspace => vec![command(), key("⌫", keys::KEY_DELETE)],
            Stroke::ShiftF10 => vec![shift(), same("F10")],
            Stroke::Menu => vec![same("≣")],
        }
    }

    /// This press in one cap, as a button shows it: `⌘K`, `Ctrl+K`. After a sign, a word or a
    /// digit stands apart: `⇧ esc`, `⌘ 5`.
    pub fn cap(self, keyboard: Keyboard, catalog: &Catalog) -> String {
        let caps = self.caps(keyboard, catalog);
        let apart = |last: &String| {
            last.chars().count() > 1 || last.chars().all(|digit| digit.is_ascii_digit())
        };
        caps.join(match keyboard {
            Keyboard::Pc => "+",
            Keyboard::Mac if caps.last().is_some_and(apart) => " ",
            Keyboard::Mac => "",
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use kd_catalog::Locale;

    use super::*;

    /// The signs only an Apple keyboard prints, and another arrow for Enter.
    const SIGNS: [char; 6] = ['⌘', '⇧', '⌫', '↵', '↩', '⇥'];

    /// The lines of the code of `file` that hold one of [`SIGNS`]: not the comments, and not
    /// the tests, which come last.
    fn signs_in(file: &Path, found: &mut Vec<String>) {
        let source = std::fs::read_to_string(file).expect("a source file");
        let code = source.split("#[cfg(test)]\nmod tests {").next();
        for (index, line) in code.unwrap_or_default().lines().enumerate() {
            let line = line.trim_start();
            let code = if line.starts_with("//") { "" } else { line };
            let code = code.split(" // ").next().unwrap_or_default();
            if code.contains(SIGNS) {
                found.push(format!("{}:{}: {code}", file.display(), index + 1));
            }
        }
    }

    fn walk(folder: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).expect("a folder of the sources") {
            let path = entry.expect("an entry").path();
            let name = path.file_name().and_then(|name| name.to_str());
            if path.is_dir() {
                walk(&path, found);
            } else if !matches!(name, Some("keycaps.rs" | "tests.rs")) {
                signs_in(&path, found);
            }
        }
    }

    #[test]
    fn each_keyboard_has_its_caps() {
        let cap = |stroke: Stroke, locale: Locale| {
            let catalog = Catalog::french_utc().with_locale(locale);
            [Keyboard::Mac, Keyboard::Pc].map(|keyboard| stroke.cap(keyboard, &catalog))
        };
        for (stroke, french, german) in [
            (Stroke::Command("k"), ["⌘K", "Ctrl+K"], "Strg+K"),
            (
                Stroke::CommandShift("n"),
                ["⌘⇧N", "Ctrl+Maj+N"],
                "Strg+Umschalt+N",
            ),
            (Stroke::Shift("f"), ["⇧F", "Maj+F"], "Umschalt+F"),
            (Stroke::CommandDigit(5), ["⌘ 5", "Ctrl+5"], "Strg+5"),
            (Stroke::CommandBackspace, ["⌘⌫", "Ctrl+Suppr"], "Strg+Entf"),
            (Stroke::Backspace, ["⌫", "Retour arrière"], "Rücktaste"),
            (Stroke::Enter, ["↵", "Entrée"], "Eingabe"),
            (Stroke::CommandEnter, ["⌘↵", "Ctrl+Entrée"], "Strg+Eingabe"),
            (Stroke::ShiftTab, ["⇧⇥", "Maj+Tab"], "Umschalt+Tab"),
            (Stroke::ShiftEscape, ["⇧ esc", "Maj+esc"], "Umschalt+esc"),
            // Printed the same way, or without a letter, on both.
            (Stroke::Escape, ["esc", "esc"], "esc"),
            (Stroke::End, ["End", "End"], "End"),
            (Stroke::Char("w"), ["w", "w"], "w"),
        ] {
            assert_eq!(cap(stroke, Locale::Fr), french, "{stroke:?}");
            let [mac, pc] = cap(stroke, Locale::De);
            assert_eq!((mac.as_str(), pc.as_str()), (french[0], german));
        }
        let caps = Stroke::CommandShift("n").caps(Keyboard::Pc, &Catalog::french_utc());
        assert_eq!(caps, ["Ctrl", "Maj", "N"], "a cap for each key");
    }

    /// A keycap written anywhere else says ⌘ on a keyboard that has no such key.
    #[test]
    fn the_signs_of_an_apple_keyboard_are_written_here_only() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut found = Vec::new();
        walk(&root.join("src"), &mut found);
        walk(&root.join("../catalog/locales"), &mut found);
        assert!(found.is_empty(), "{}", found.join("\n"));
    }
}
