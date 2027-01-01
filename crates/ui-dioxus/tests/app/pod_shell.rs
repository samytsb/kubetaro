//! The panel of the shells, rendered headless with dioxus-ssr, then with real key events:
//! the tabs, the terminal, how each end is said, the popup that asks where to open, the two
//! questions that would close a shell; and the rule of the keyboard: a key typed in the
//! terminal goes to the program and never to the app ("Shells" of `docs/behaviour.md`).
//!
//! No program runs and no request is sent: the test writes what a program would. With
//! `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use std::any::Any;
use std::rc::Rc;

use dioxus::core::{ElementId, Event, Template, WriteMutations};
use dioxus::html::geometry::euclid::Size2D;
use dioxus::html::{
    Code as KeyCode, Location, PlatformEventData, SerializedClipboardData, SerializedFormData,
    SerializedHtmlEventConverter, SerializedKeyboardData, SerializedResizeData,
    set_event_converter,
};
use dioxus::prelude::*;

use kd_api::detail::DetailTab;
use kd_api::pod_shell::{ShellEnd, TerminalSize};
use kd_api::protected::ExecFacts;
use kd_api::{Command, Kind, ObjectKey};
use kd_catalog::{Catalog, Locale};
use kd_shell::pod_shell::{DrawnShell, PodShells};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::{detail_pod, detail_ui, pod_detail, screen_two};
use kd_ui_dioxus::keycaps::Keyboard;
use kd_ui_dioxus::keys::{KeyInput, KeyName};
use kd_ui_dioxus::protected::fixture::{exec_confirmation, live_fixture, popup_open};
use kd_ui_dioxus::protected::{
    ConfirmButton, ProtectedData, ProtectedKey, ProtectedModal, modal_key, press_action,
    press_terminal,
};
use kd_ui_dioxus::shell_panel::{ask_quit, leave, take_list, toggle_fold, toggle_tall};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// What a program shows: colours, an exact colour, wide characters, boxes.
const SCREEN: &str = "\x1b[1;32mapp@api-0\x1b[0m:\x1b[1;34m/srv\x1b[0m$ ls --color\r\n\
\x1b[1;34mbin\x1b[0m  \x1b[1;34mconf\x1b[0m  \x1b[32mstart.sh\x1b[0m  notes.txt  \x1b[31mcore.gz\x1b[0m  \x1b[36mlatest\x1b[0m\r\n\
\x1b[1;32mapp@api-0\x1b[0m:\x1b[1;34m/srv\x1b[0m$ ./start.sh --check\r\n\
\x1b[33mwarning\x1b[0m: the cache is 93% full\r\n\
\x1b[41;97m ERROR \x1b[0m cannot reach \x1b[4mredis:6379\x1b[0m\r\n\
\x1b[38;2;255;135;0mretrying\x1b[0m in 5 s \x1b[2m(3 of 5)\x1b[0m\r\n\
┌──────────┬───────┐\r\n│ 名前     │ état  │\r\n├──────────┼───────┤\r\n│ api-0    │ \x1b[7m ok \x1b[0m  │\r\n└──────────┴───────┘\r\n\
\x1b[1;32mapp@api-0\x1b[0m:\x1b[1;34m/srv\x1b[0m$ ";

fn pod(name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "checkout", name)
}

/// A page with two shells: the second one, `api-0 · app`, runs and is shown.
struct Stage {
    fixture: Fixture,
    ui: UiState,
    shells: PodShells,
    first: DrawnShell,
    shown: DrawnShell,
}

fn stage() -> Stage {
    let fixture = screen_two();
    let shells = fixture.shells.clone();
    let first = shells.draw(&pod("worker-7c5d9f6b8-q2x4z"), "worker", "bash");
    let shown = shells.draw(&pod("api-0"), "app", "sh");
    first.write("ready\r\n");
    shells.resize(TerminalSize::new(120, 15));
    shown.write(SCREEN);
    let mut ui = UiState::default();
    let _ = take_list(&mut ui, shells.list());
    Stage {
        fixture,
        ui,
        shells,
        first,
        shown,
    }
}

/// The same page once more: a page takes its fixture.
fn page(shells: &PodShells) -> Fixture {
    let mut fixture = screen_two();
    fixture.shells = shells.clone();
    fixture
}

fn context(fixture: Fixture, mut ui: UiState, locale: Locale, window: WindowSize) -> AppContext {
    ui.window = window;
    ui.language = locale;
    AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc().with_locale(locale),
        preferences: None,
        initial: ui,
        downloads: None,
    }
}

fn render_in(
    name: &str,
    fixture: Fixture,
    ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    let context = context(fixture, ui, locale, window);
    let catalog = context.catalog.clone();
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(
        !html.contains("pod_shell."),
        "{name} shows the key of a text"
    );
    dump_page_at(name, &html, &catalog, window);
    html
}

fn render(name: &str, fixture: Fixture, ui: UiState) -> String {
    render_in(name, fixture, ui, Locale::Fr, WINDOW)
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

#[test]
fn the_panel_is_under_the_list_with_a_tab_for_each_shell() {
    let Stage {
        fixture,
        ui,
        shells,
        first: _first,
        shown: _shown,
    } = stage();
    let html = render("shell", page(&shells), ui.clone());
    assert!(html.contains("class=\"shells\"") && html.contains("class=\"cols"));
    assert_eq!(count(&html, "class=\"sh-pick\""), 2);
    assert_eq!(count(&html, "sh-mark runs"), 2);
    assert!(html.contains("aria-label=\"Terminal de api-0 · app\""));
    assert!(html.contains("cannot reach"));
    // The keyboard is in the terminal: the way out is written.
    assert!(html.contains("sh-screen has-focus") && html.contains("⇧ esc"));

    let mut on_a_pc = ui.clone();
    on_a_pc.keyboard = Keyboard::Pc;
    let html = render("shell-pc", page(&shells), on_a_pc.clone());
    assert!(html.contains("Maj+esc") && !html.contains('⇧'));
    let _ = leave(&mut on_a_pc);
    let html = render("shell-pc-away", page(&shells), on_a_pc);
    assert!(html.contains("Ctrl+5") && !html.contains('⌘'));

    let mut night = ui.clone();
    night.light.system = Light::Night;
    render("shell-night", page(&shells), night);
    let mut away = ui.clone();
    let _ = leave(&mut away);
    let html = render_in("shell-small", page(&shells), away, Locale::De, SMALL);
    assert!(!html.contains("has-focus") && html.contains("⌘ 5"));

    let mut over = ui;
    over.show_screen(Screen::Overview);
    render("shell-overview", fixture, over);
    let html = render("shell-none", screen_two(), UiState::default());
    assert!(!html.contains("shells"), "nothing without a shell");
}

#[test]
fn folded_it_is_one_line_and_enlarged_it_takes_the_screen() {
    let Stage {
        fixture,
        ui,
        shells,
        first: _first,
        shown: _shown,
    } = stage();
    let mut folded = ui.clone();
    let _ = toggle_fold(&mut folded);
    let html = render("shell-folded", page(&shells), folded);
    assert!(html.contains("shells folded") && !html.contains("sh-screen"));
    assert_eq!(count(&html, "class=\"sh-pick\""), 2);

    let mut tall = ui;
    let _ = toggle_tall(&mut tall);
    let html = render("shell-tall", fixture, tall);
    assert!(html.contains("shells tall") && html.contains("cols covered"));
}

#[test]
fn a_shell_that_ended_says_why_and_offers_what_can_help() {
    let ends = [
        ("lost", ShellEnd::ConnectionLost, "Rouvrir…", true),
        (
            "refused",
            ShellEnd::Forbidden {
                message: String::from(
                    "pods \"api-0\" is forbidden: User \"dev\" cannot get resource \"pods/exec\"",
                ),
            },
            "Ouvrir dans mon terminal…",
            true,
        ),
        ("no-shell", ShellEnd::NoProgram, "Conteneur de debug…", true),
        ("done", ShellEnd::Exited { code: 0 }, "Rouvrir…", false),
    ];
    for (name, end, offer, failed) in ends {
        let mut stage = stage();
        stage.shown.end(end);
        let _ = take_list(&mut stage.ui, stage.shells.list());
        let html = render(&format!("shell-end-{name}"), stage.fixture, stage.ui);
        assert!(html.contains(offer), "{name}: {offer}");
        assert_eq!(html.contains("sh-end failed"), failed, "{name}");
        assert!(
            html.contains("cannot reach"),
            "{name}: its last screen stays"
        );
        assert!(!html.contains("sh-cursor"), "{name}: no cursor");
    }
}

fn data(facts: ExecFacts) -> ProtectedData {
    let mut request = exec_confirmation(1);
    request.exec = Some(facts);
    ProtectedData {
        confirmation: Some(Box::new(request)),
        ..ProtectedData::default()
    }
}

fn facts(connected: bool, kubectl: bool) -> ExecFacts {
    ExecFacts {
        program: Some(String::from("sh")),
        debug: None,
        connected,
        kubectl,
    }
}

#[test]
fn the_popup_opens_here_or_in_the_terminal_of_the_user() {
    let page = |name: &str, facts: ExecFacts| {
        let mut fixture = live_fixture(pod_detail());
        fixture.data.protected = data(facts);
        let ui = popup_open(detail_ui(detail_pod(), DetailTab::Overview), 1);
        render(name, fixture, ui)
    };
    let html = page("shell-popup", facts(true, true));
    assert!(html.contains("Ouvrir le shell") && html.contains("Dans mon terminal"));
    let html = page("shell-popup-no-kubectl", facts(true, false));
    assert!(!html.contains("Dans mon terminal"));
    let html = page("shell-popup-offline", facts(false, true));
    assert!(!html.contains("Dans mon terminal"));
    assert!(
        html.contains("s'ouvre dans votre terminal") || html.contains("ouvre dans votre terminal")
    );
}

#[test]
fn each_button_of_the_popup_sends_its_own_command_once() {
    let both = data(facts(true, true));
    let mut ui = popup_open(UiState::default(), 1);
    assert_eq!(
        press_action(&mut ui, &both),
        Some(Command::OpenShell { request: 1 })
    );
    assert_eq!(press_terminal(&mut ui, &both), None, "pressed once");

    let mut ui = popup_open(UiState::default(), 1);
    assert_eq!(
        press_terminal(&mut ui, &both),
        Some(Command::ConfirmProtectedAction { request: 1 })
    );
    // Only the terminal can: the action button opens it, there is no second one.
    let offline = data(facts(false, true));
    let mut ui = popup_open(UiState::default(), 1);
    assert_eq!(press_terminal(&mut ui, &offline), None);
    assert_eq!(
        press_action(&mut ui, &offline),
        Some(Command::ConfirmProtectedAction { request: 1 })
    );
}

#[test]
fn tab_goes_round_the_three_buttons() {
    let both = data(facts(true, true));
    let modal = ProtectedModal::Confirm(both.confirmation.expect("a popup"));
    let mut focus = Some(ConfirmButton::Cancel);
    let mut round = Vec::new();
    for _ in 0..3 {
        let ProtectedKey::Focus(next) = modal_key(&modal, focus, &KeyInput::plain(KeyName::Tab))
        else {
            panic!("Tab moves the focus");
        };
        round.push(next);
        focus = Some(next);
    }
    assert_eq!(
        round,
        [
            ConfirmButton::Terminal,
            ConfirmButton::Action,
            ConfirmButton::Cancel
        ]
    );
    assert_eq!(
        modal_key(
            &modal,
            Some(ConfirmButton::Terminal),
            &KeyInput::plain(KeyName::Enter)
        ),
        ProtectedKey::PressTerminal
    );
}

#[test]
fn leaving_the_context_or_the_app_names_the_shells_that_close() {
    let stage = stage();
    let mut switch = stage.ui.clone();
    switch.live.confirm_switch = Some(String::from("prod-eu"));
    let html = render("shell-switch", page(&stage.shells), switch);
    assert!(html.contains("2 shells tournent encore et seront fermés"));

    let mut quit = stage.ui.clone();
    assert!(!ask_quit(&mut quit, stage.shells.running()));
    let html = render("shell-quit", stage.fixture, quit);
    assert!(html.contains("role=\"alertdialog\"") && html.contains(">Rester<"));
    assert!(html.contains("api-0 · app"));
}

/// The listeners of the page: which element hears what.
#[derive(Default)]
struct Listeners(Vec<(&'static str, ElementId)>);

impl WriteMutations for Listeners {
    fn append_children(&mut self, _: ElementId, _: usize) {}
    fn assign_node_id(&mut self, _: &'static [u8], _: ElementId) {}
    fn create_placeholder(&mut self, _: ElementId) {}
    fn create_text_node(&mut self, _: &str, _: ElementId) {}
    fn load_template(&mut self, _: Template, _: usize, _: ElementId) {}
    fn replace_node_with(&mut self, _: ElementId, _: usize) {}
    fn replace_placeholder_with_nodes(&mut self, _: &'static [u8], _: usize) {}
    fn insert_nodes_after(&mut self, _: ElementId, _: usize) {}
    fn insert_nodes_before(&mut self, _: ElementId, _: usize) {}
    fn set_attribute(
        &mut self,
        _: &'static str,
        _: Option<&'static str>,
        _: &dioxus::core::AttributeValue,
        _: ElementId,
    ) {
    }
    fn set_node_text(&mut self, _: &str, _: ElementId) {}
    fn create_event_listener(&mut self, name: &'static str, id: ElementId) {
        self.0.push((name, id));
    }
    fn remove_event_listener(&mut self, _: &'static str, _: ElementId) {}
    fn remove_node(&mut self, _: ElementId) {}
    fn push_root(&mut self, _: ElementId) {}
}

/// A page whose terminal gets real events.
struct Page {
    dom: VirtualDom,
    listeners: Listeners,
    field: ElementId,
    /// The text of the field: it keeps what was typed.
    text: String,
}

impl Page {
    fn new(fixture: Fixture, ui: UiState) -> Page {
        set_event_converter(Box::new(SerializedHtmlEventConverter));
        let context = context(fixture, ui, Locale::Fr, WINDOW);
        let mut dom = VirtualDom::new(App).with_root_context(context);
        let mut listeners = Listeners::default();
        dom.rebuild(&mut listeners);
        let field = listeners
            .0
            .iter()
            .find(|(name, _)| *name == "compositionstart")
            .map(|(_, id)| *id)
            .expect("the field of the terminal");
        Page {
            dom,
            listeners,
            field,
            text: String::new(),
        }
    }

    fn event(&mut self, name: &str, data: impl Any) -> Event<dyn Any> {
        self.event_on(self.field, name, data)
    }

    fn event_on(&mut self, element: ElementId, name: &str, data: impl Any) -> Event<dyn Any> {
        let data: Rc<dyn Any> = Rc::new(PlatformEventData::new(Box::new(data)));
        let event = Event::new(data, true);
        self.dom
            .runtime()
            .handle_event(name, event.clone(), element);
        self.dom.process_events();
        self.dom.render_immediate_to_vec();
        event
    }

    /// Presses a key; whether the page would write it in the field.
    fn key(&mut self, key: Key, code: KeyCode, modifiers: Modifiers) -> bool {
        let data =
            SerializedKeyboardData::new(key, code, Location::Standard, false, modifiers, false);
        let event = self.event("keydown", data);
        assert!(!event.propagates(), "the window never hears it");
        event.default_action_enabled()
    }

    /// Types a character, as the webview does: the key, then the new text of the field.
    fn char(&mut self, text: &str) {
        let key = Key::Character(text.to_string());
        if self.key(key, KeyCode::Unidentified, Modifiers::empty()) {
            self.text.push_str(text);
            self.event(
                "input",
                SerializedFormData::new(self.text.clone(), Vec::new()),
            );
        }
    }

    fn html(&self) -> String {
        dioxus_ssr::render(&self.dom)
    }
}

/// `html` without the number of changes that the fields had, the terminal included: nobody sees it.
fn seen(html: &str) -> String {
    let (before, count) = html.split_once("data-count=\"").expect("the count");
    let (_, after) = count.split_once('"').expect("its end");
    format!("{before}{after}")
}

/// The letters that are shortcuts of the app, Escape, Tab, Enter: the program has them all,
/// and the page above does not move.
#[test]
fn a_key_typed_in_the_terminal_never_reaches_the_app() {
    let mut stage = stage();
    let mut page = Page::new(stage.fixture, stage.ui);
    let before = seen(&page.html());
    for text in ["s", "x", "g", "p", "/", "?", "b", "D"] {
        page.char(text);
    }
    page.key(Key::Escape, KeyCode::Escape, Modifiers::empty());
    page.key(Key::Tab, KeyCode::Tab, Modifiers::empty());
    page.key(Key::Enter, KeyCode::Enter, Modifiers::empty());
    page.key(Key::ArrowUp, KeyCode::ArrowUp, Modifiers::empty());
    page.key(
        Key::Character(String::from("c")),
        KeyCode::KeyC,
        Modifiers::CONTROL,
    );
    assert_eq!(
        String::from_utf8(stage.shown.typed()).expect("text"),
        "sxgp/?bD\x1b\t\r\x1b[A\x03"
    );
    assert!(
        stage.first.typed().is_empty(),
        "the other shell hears nothing"
    );
    let after = seen(&page.html()).replace("value=\"sxgp/?bD\"", "value=\"\"");
    assert_eq!(after, before, "nothing else moved");
}

/// The field is drawn with what was typed in it, and with the number of changes the program had
/// read (`assets/fx/typed.js`): another text would take the place of the letters.
#[test]
fn the_field_is_drawn_with_the_text_it_holds() {
    let stage = stage();
    let mut page = Page::new(stage.fixture, stage.ui);
    for (text, count) in [("l", 1), ("ls", 2)] {
        page.char(&text[text.len() - 1..]);
        let html = page.html();
        let field = &html[html.find("class=\"sh-field\"").expect("the field")..];
        let field = &field[..field.find('>').expect("its end")];
        assert!(field.contains(&format!("value=\"{text}\"")), "{field}");
        assert!(html.contains(&format!("data-count=\"{count}\"")));
    }
}

/// WebKitGTK gives no name to the key of Shift+Tab: its place says what it is.
#[test]
fn shift_tab_goes_back_in_the_program_on_every_system() {
    let mut stage = stage();
    let mut page = Page::new(stage.fixture, stage.ui);
    for key in [Key::Tab, Key::Unidentified] {
        assert!(!page.key(key, KeyCode::Tab, Modifiers::SHIFT));
    }
    assert_eq!(stage.shown.typed(), b"\x1b[Z\x1b[Z");
}

/// A picture in the clipboard: the paste writes nothing, and the key after it is a key.
#[test]
fn a_paste_of_nothing_leaves_the_next_key_alone() {
    let mut stage = stage();
    stage.shown.write("\x1b[?2004h");
    let mut page = Page::new(stage.fixture, stage.ui);
    page.event("paste", SerializedClipboardData {});
    page.char("d");
    assert_eq!(stage.shown.typed(), b"d");
}

/// ⇧Esc leaves, and it is the panel that says so.
#[test]
fn shift_escape_gives_the_keyboard_back() {
    let mut stage = stage();
    let mut page = Page::new(stage.fixture, stage.ui);
    assert!(page.html().contains("has-focus"));
    page.key(Key::Escape, KeyCode::Escape, Modifiers::SHIFT);
    let html = page.html();
    assert!(!html.contains("has-focus") && html.contains("⌘ 5"));
    assert!(stage.shown.typed().is_empty(), "the program is not told");
    assert_eq!(count(&html, "class=\"sh-pick\""), 2, "the shells stay open");
}

/// Once the program ended nothing is sent any more, and Enter closes the tab.
#[test]
fn enter_closes_a_shell_that_ended() {
    let mut stage = stage();
    stage.shown.end(ShellEnd::Exited { code: 0 });
    let _ = take_list(&mut stage.ui, stage.shells.list());
    let mut page = Page::new(stage.fixture, stage.ui);
    page.char("a");
    assert_eq!(stage.shells.list().len(), 2);
    page.key(Key::Enter, KeyCode::Enter, Modifiers::empty());
    let left = stage.shells.list();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, stage.first.id);
    assert!(stage.shown.typed().is_empty());
}

/// The webview hands the new size of an element to the elements around it too. The window
/// alone may take one for its own: with the size of the terminal it folded the sidebar, which
/// widened the terminal, which unfolded the sidebar, without end.
#[test]
fn the_size_of_the_terminal_is_never_the_size_of_the_window() {
    let sized = |width: f64, height: f64| {
        let size = Size2D::new(width, height);
        SerializedResizeData::new(size, size)
    };
    let folded = |page: &Page| page.html().contains("class=\"app rail");
    let new_page = || {
        let stage = stage();
        Page::new(stage.fixture, stage.ui)
    };
    let heard: Vec<ElementId> = new_page()
        .listeners
        .0
        .iter()
        .filter(|(name, _)| *name == "resize")
        .map(|(_, id)| *id)
        .collect();
    assert!(
        heard.len() >= 4,
        "the window, the list, the terminal: {heard:?}"
    );
    let mut windows = 0;
    for element in heard {
        let mut page = new_page();
        assert!(!folded(&page));
        let event = page.event_on(element, "resize", sized(1224.0, 300.0));
        if event.propagates() {
            windows += 1;
        } else {
            assert!(!folded(&page), "{element:?} is not the window");
        }
    }
    assert_eq!(windows, 1, "an element lets its size reach the window");
}
