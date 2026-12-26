use std::collections::VecDeque;

use super::*;

const PLAIN: TerminalModes = TerminalModes {
    application_cursor: false,
    bracketed_paste: false,
    full_screen: false,
};

fn char_key(text: &str, modifiers: Modifiers) -> TerminalKey {
    TerminalKey::new(Key::Character(text.to_string()), modifiers)
}

fn sent(key: TerminalKey, modes: TerminalModes, mac: bool) -> String {
    match press_on(&key, modes, true, mac) {
        Press::Send(bytes) => String::from_utf8(bytes).expect("text"),
        other => panic!("{key:?}: {other:?}"),
    }
}

fn plain(key: Key) -> TerminalKey {
    TerminalKey::new(key, Modifiers::empty())
}

#[test]
fn the_keys_that_write_nothing_send_what_xterm_sends() {
    let application = TerminalModes {
        application_cursor: true,
        ..PLAIN
    };
    for (key, bytes) in [
        (Key::Enter, "\r"),
        (Key::Tab, "\t"),
        (Key::Escape, "\x1b"),
        (Key::Backspace, "\x7f"),
        (Key::ArrowUp, "\x1b[A"),
        (Key::ArrowDown, "\x1b[B"),
        (Key::ArrowRight, "\x1b[C"),
        (Key::ArrowLeft, "\x1b[D"),
        (Key::Home, "\x1b[H"),
        (Key::End, "\x1b[F"),
        (Key::Delete, "\x1b[3~"),
        (Key::PageUp, "\x1b[5~"),
        (Key::PageDown, "\x1b[6~"),
        (Key::F1, "\x1bOP"),
        (Key::F5, "\x1b[15~"),
        (Key::F12, "\x1b[24~"),
    ] {
        assert_eq!(sent(plain(key), PLAIN, true), bytes);
    }
    assert_eq!(sent(plain(Key::ArrowUp), application, true), "\x1bOA");
    let shift_tab = TerminalKey::new(Key::Tab, Modifiers::SHIFT);
    assert_eq!(sent(shift_tab, PLAIN, true), "\x1b[Z");
    let ctrl_right = TerminalKey::new(Key::ArrowRight, Modifiers::CONTROL);
    assert_eq!(sent(ctrl_right, application, true), "\x1b[1;5C");
    let alt_left = TerminalKey::new(Key::ArrowLeft, Modifiers::ALT);
    assert_eq!(sent(alt_left, PLAIN, true), "\x1bb");
    let alt_erase = TerminalKey::new(Key::Backspace, Modifiers::ALT);
    assert_eq!(sent(alt_erase, PLAIN, true), "\x1b\x7f");
}

#[test]
fn ctrl_and_a_letter_reach_the_program_on_every_system() {
    for mac in [true, false] {
        for (text, byte) in [
            ("c", "\x03"),
            ("d", "\x04"),
            ("z", "\x1a"),
            ("[", "\x1b"),
            ("\\", "\x1c"),
            (" ", "\0"),
            ("_", "\x1f"),
        ] {
            assert_eq!(sent(char_key(text, Modifiers::CONTROL), PLAIN, mac), byte);
        }
    }
}

#[test]
fn a_character_is_left_to_the_field() {
    for mac in [true, false] {
        assert_eq!(
            press_on(&char_key("a", Modifiers::empty()), PLAIN, true, mac),
            Press::Field
        );
        let dead = TerminalKey::new(Key::Dead, Modifiers::empty());
        assert_eq!(press_on(&dead, PLAIN, true, mac), Press::Field);
        // AltGr.
        let at = char_key("@", Modifiers::CONTROL | Modifiers::ALT);
        assert_eq!(press_on(&at, PLAIN, true, mac), Press::Field);
    }
    // Even Enter, while the system composes a character.
    let mut enter = plain(Key::Enter);
    enter.composing = true;
    assert_eq!(press_on(&enter, PLAIN, true, true), Press::Field);
    // Option writes characters on a Mac (`|` on a French one), and is Meta elsewhere.
    let pipe = char_key("|", Modifiers::ALT);
    assert_eq!(press_on(&pipe, PLAIN, true, true), Press::Field);
    assert_eq!(sent(char_key("b", Modifiers::ALT), PLAIN, false), "\x1bb");
}

#[test]
fn a_key_held_down_repeats() {
    let mut held = char_key("j", Modifiers::empty());
    held.repeat = true;
    assert_eq!(sent(held, PLAIN, true), "j");
}

#[test]
fn a_few_keys_stay_with_the_terminal() {
    let shift = |key| TerminalKey::new(key, Modifiers::SHIFT);
    let act = |key: &TerminalKey, mac| press_on(key, PLAIN, true, mac);
    let mut five = char_key("(", Modifiers::META);
    five.digit = Some(5);
    assert_eq!(act(&five, true), Press::Next);
    let mut five = char_key("5", Modifiers::CONTROL);
    five.digit = Some(5);
    assert_eq!(act(&five, false), Press::Next);
    for mac in [true, false] {
        assert_eq!(act(&shift(Key::Escape), mac), Press::Leave);
        assert_eq!(
            act(&shift(Key::PageUp), mac),
            Press::Scroll(Scroll::Pages(-1))
        );
        assert_eq!(act(&shift(Key::End), mac), Press::Scroll(Scroll::End));
    }
    assert_eq!(act(&char_key("c", Modifiers::META), true), Press::Copy);
    assert_eq!(act(&char_key("a", Modifiers::META), true), Press::SelectAll);
    let ctrl_shift = Modifiers::CONTROL | Modifiers::SHIFT;
    assert_eq!(act(&char_key("C", ctrl_shift), false), Press::Copy);
    assert_eq!(act(&char_key("V", ctrl_shift), false), Press::System);
}

/// ⌘Q, ⌘V and ⌘W are for the system; what would move or change the text of the field is
/// for nobody.
#[test]
fn a_shortcut_of_the_system_goes_to_the_system() {
    for text in ["q", "v", "w", "h", "m"] {
        assert_eq!(
            press_on(&char_key(text, Modifiers::META), PLAIN, true, true),
            Press::System
        );
    }
    for key in [
        char_key("z", Modifiers::META),
        char_key("x", Modifiers::META),
        TerminalKey::new(Key::ArrowLeft, Modifiers::META),
        TerminalKey::new(Key::Backspace, Modifiers::META),
    ] {
        assert_eq!(press_on(&key, PLAIN, true, true), Press::Nothing);
    }
}

#[test]
fn nothing_is_typed_once_the_program_ended() {
    let act = |key: TerminalKey| press_on(&key, PLAIN, false, true);
    assert_eq!(act(char_key("a", Modifiers::empty())), Press::Nothing);
    assert_eq!(act(char_key("c", Modifiers::CONTROL)), Press::Nothing);
    assert_eq!(act(plain(Key::Enter)), Press::Close);
    assert_eq!(act(plain(Key::Escape)), Press::Leave);
    assert_eq!(act(char_key("c", Modifiers::META)), Press::Copy);
    assert_eq!(act(char_key("q", Modifiers::META)), Press::System);
}

fn typed(field: &mut Field, value: &str) -> String {
    String::from_utf8(field.changed(value, PLAIN)).expect("text")
}

#[test]
fn only_what_changed_in_the_field_is_sent() {
    let mut field = Field::default();
    assert_eq!(typed(&mut field, "l"), "l");
    assert_eq!(typed(&mut field, "ls"), "s");
    assert_eq!(typed(&mut field, "ls é"), " é");
    // The menu of the accents replaces the letter before the cursor.
    assert_eq!(typed(&mut field, "ls è"), "\x7fè");
    assert_eq!(typed(&mut field, "ls è"), "");
}

#[test]
fn a_dead_key_sends_one_character() {
    let mut field = Field::default();
    typed(&mut field, "t");
    field.compose();
    assert_eq!(typed(&mut field, "t^"), "");
    assert_eq!(typed(&mut field, "tê"), "");
    assert_eq!(field.composed(PLAIN), "ê".as_bytes());
    // Some systems say the same change once more.
    assert_eq!(typed(&mut field, "tê"), "");
    assert_eq!(typed(&mut field, "tête"), "te");
}

/// The field on the page, with the rule of `assets/fx/typed.js`: a text drawn before the last
/// change of the field is left out.
#[derive(Default)]
struct Page {
    field: Field,
    text: String,
    changes: usize,
    /// What the program drew and the page does not show yet, with the changes it had read.
    drawn: VecDeque<(usize, String)>,
    said: String,
}

impl Page {
    /// The field gets `text`, and the program draws once it has read it.
    fn write(&mut self, text: &str) {
        self.text.push_str(text);
        self.changes += 1;
        self.said.push_str(&typed(&mut self.field, &self.text));
        self.draw();
    }

    fn draw(&mut self) {
        let value = self.field.value().to_string();
        self.drawn.push_back((self.changes, value));
    }

    /// Shows the drawings, but the last `late` ones.
    fn show(&mut self, late: usize) {
        while self.drawn.len() > late {
            if let Some((count, text)) = self.drawn.pop_front()
                && count >= self.changes
            {
                self.text = text;
            }
        }
    }
}

#[test]
fn every_key_reaches_the_program_however_late_the_page_draws() {
    for late in [0, 1, 3] {
        let mut page = Page::default();
        let mut wanted = String::new();
        for index in 0..500_usize {
            let key = char::from(b'a' + u8::try_from(index % 26).expect("a letter"));
            wanted.push(key);
            page.write(&key.to_string());
            // Somebody who types stops from time to time.
            page.show(if index % 40 == 39 { 0 } else { late });
        }
        assert_eq!(page.said, wanted, "{late} drawings late");
        assert!(page.text.chars().count() < FIELD_CHARS + 41);
    }
}

#[test]
fn a_long_text_pasted_twice_is_sent_twice() {
    let text = "kubectl get pods --namespace shop --selector app=api --output wide ";
    for late in [0, 3] {
        let mut page = Page::default();
        for _ in 0..3 {
            page.field.paste();
            page.write(text);
            page.show(late);
        }
        assert_eq!(page.said, text.repeat(3), "{late} drawings late");
    }
}

#[test]
fn a_character_being_composed_stays_in_the_field() {
    let mut page = Page::default();
    page.write("t");
    page.show(0);
    page.field.compose();
    page.write("^");
    // The program writes meanwhile, and the terminal is drawn again.
    page.draw();
    page.show(0);
    assert_eq!(page.text, "t^");
}

#[test]
fn a_paste_is_one_paste() {
    let bracketed = TerminalModes {
        bracketed_paste: true,
        ..PLAIN
    };
    let mut field = Field::default();
    typed(&mut field, "x");
    field.paste();
    assert_eq!(
        field.changed("xone\ntwo\x1b[201~rm", bracketed),
        b"\x1b[200~one\rtwo[201~rm\x1b[201~"
    );
    field.paste();
    assert_eq!(
        field.changed("xone\ntwo\x1b[201~rm\r\n", PLAIN),
        b"\r",
        "a program that did not ask is told nothing"
    );
    assert_eq!(
        field.changed("xone\ntwo\x1b[201~rm\r\ny", bracketed),
        b"y",
        "a key after a paste is a key"
    );
    // Nothing to paste: the field does not change, and the next key is a key too.
    field.paste();
    field.key();
    assert_eq!(field.changed("xone\ntwo\x1b[201~rm\r\nyd", bracketed), b"d");
}

#[test]
fn the_wheel_moves_a_program_that_has_the_whole_terminal() {
    assert_eq!(wheel_bytes(-2, PLAIN), b"\x1b[A\x1b[A");
    let application = TerminalModes {
        application_cursor: true,
        ..PLAIN
    };
    assert_eq!(wheel_bytes(1, application), b"\x1bOB");
    assert!(wheel_bytes(i64::MIN, PLAIN).len() <= 150);
}

#[test]
fn what_was_typed_never_shows_in_a_debug_output() {
    let mut field = Field::default();
    typed(&mut field, "hunter2");
    assert!(!format!("{field:?}").contains("hunter2"));
}
