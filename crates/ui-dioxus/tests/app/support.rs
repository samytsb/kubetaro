//! What the tests of several subjects share: the sizes of the window, the app drawn without a
//! window by dioxus-ssr, the readers of the HTML it gives, and what a key or a live host sent.

use std::time::{Duration, Instant};

use dioxus::prelude::*;
use kd_api::Command;
use kd_catalog::{Catalog, Locale};
use kd_shell::testkit::{InProcessLive, RecordedCall};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::keys::{Effect, KeyOutcome};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

/// The window of most pages.
pub const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

/// The smallest window of the app.
pub const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// What the app is launched with: `ui` over `source`, in `locale`.
pub fn launched(source: Source, ui: UiState, locale: Locale) -> AppContext {
    AppContext {
        source,
        catalog: Catalog::french_utc().with_locale(locale),
        preferences: None,
        initial: ui,
        downloads: None,
    }
}

/// The HTML of the app launched with `context`, drawn once.
pub fn draw_once(context: AppContext) -> String {
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

/// The app on `fixture` with `ui` as its start state, in French, drawn once.
pub fn render(fixture: Fixture, ui: UiState) -> String {
    draw_once(launched(Source::fixture(fixture), ui, Locale::Fr))
}

/// The page of `context`, drawn twice as the clock does each second: Dioxus refuses the second
/// drawing of a list where some elements have a key and others none. Written as `name` when
/// `KD_DIOXUS_DUMP_DIR` is set, for a look at it.
pub fn draw_page(name: &str, context: AppContext) -> String {
    let (catalog, window) = (context.catalog.clone(), context.initial.window);
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    dom.mark_all_dirty();
    dom.render_immediate_to_vec();
    assert_eq!(dioxus_ssr::render(&dom), html, "{name}, drawn again");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// [`draw_page`] on a fixture, in a window of this size. The keys of the texts of the page start
/// with `keys`: none is shown ([`no_key`]).
pub fn render_in(
    name: &str,
    keys: &str,
    fixture: Fixture,
    mut ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    ui.window = window;
    let html = draw_page(name, launched(Source::fixture(fixture), ui, locale));
    no_key(name, &html, keys);
    html
}

/// The page `name` that `draw` gives, in both lights; the day one is returned, its no-break
/// spaces as plain ones.
pub fn both_lights(name: &str, ui: &UiState, draw: impl Fn(&str, UiState) -> String) -> String {
    let mut night = ui.clone();
    night.light.system = Light::Night;
    draw(&format!("{name}-night"), night);
    draw(name, ui.clone()).replace(['\u{a0}', '\u{202f}'], " ")
}

/// The page `name` in French and in the window of most pages, in both lights ([`both_lights`]).
pub fn page(name: &str, fixture: Fixture, mut ui: UiState) -> String {
    ui.window = WINDOW;
    let source = Source::fixture(fixture);
    both_lights(name, &ui, |name, ui| {
        draw_page(name, launched(source.clone(), ui, Locale::Fr))
    })
}

/// Asserts that the page shows no text by its key, one that starts with `prefix` (`clusters.`).
/// The word can end a sentence; a key goes on with a small letter.
pub fn no_key(name: &str, html: &str, prefix: &str) {
    let key = html.match_indices(prefix).any(|(at, own)| {
        html[at + own.len()..].starts_with(|next: char| next.is_ascii_lowercase())
    });
    assert!(!key, "{name} shows the key of a text");
}

/// The text of `html` without its tags, one space between the pieces.
pub fn text(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for char in html.chars() {
        match char {
            '<' => {
                tag = true;
                out.push(' ');
            }
            '>' => tag = false,
            _ if !tag => out.push(char),
            _ => {}
        }
    }
    let out = out.replace("&#39;", "'").replace("&#38;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a screen reader has of `html`: its text, with nothing put between two pieces.
pub fn read(html: &str) -> String {
    let pieces = html.split('<');
    let pieces = pieces.map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text));
    let text = pieces.collect::<String>();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` as the renderer escapes it in a text node (askama: `< > & ' "`).
pub fn esc(text: &str) -> String {
    text.replace('&', "&#38;")
        .replace('<', "&#60;")
        .replace('>', "&#62;")
        .replace('\'', "&#39;")
        .replace('"', "&#34;")
}

/// Asserts that `parts` come in this order in `text`.
pub fn in_order(text: &str, parts: &[&str]) {
    let mut last = 0;
    for part in parts {
        let at = text[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part:?} missing or out of order in {}", &text[last..]));
        last += at + part.len();
    }
}

/// [`in_order`] in the HTML itself: a part can hold a tag, its `&` and its `'` are escaped here.
pub fn in_order_html(html: &str, parts: &[&str]) {
    let escaped = |part: &&str| part.replace('&', "&#38;").replace('\'', "&#39;");
    let parts: Vec<String> = parts.iter().map(escaped).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    in_order(html, &parts);
}

/// How many times `needle` is in `html`.
pub fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

/// The page itself, without the frame around it.
pub fn center(html: &str) -> &str {
    let start = html.find("<main").expect("the page");
    let end = html[start..].find("</main>").expect("its end");
    &html[start..start + end]
}

/// The chain and its sections, from its first class to the end of the page.
pub fn chain(html: &str) -> String {
    html[html.find("chain inline").expect("the chain")..].to_string()
}

/// The popup on screen: from its first class to the end of the page.
pub fn popup(html: &str) -> &str {
    &html[html.find("protected-confirm").expect("the popup")..]
}

/// The tag of the button whose text is `label`.
pub fn button<'a>(html: &'a str, label: &str) -> &'a str {
    button_tag(html, &format!("{}<", esc(label)))
}

/// The `<button …>` tag before the first place where the HTML holds `label`.
pub fn button_tag<'a>(html: &'a str, label: &str) -> &'a str {
    let at = html
        .find(label)
        .unwrap_or_else(|| panic!("no {label:?} in the page"));
    let start = html[..at].rfind("<button").expect("a button");
    &html[start..at]
}

/// The commands that a key press sends.
pub fn sent(outcome: &KeyOutcome) -> Vec<Command> {
    outcome
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command.clone()),
            _ => None,
        })
        .collect()
}

/// Waits until the fake cluster has had no new request for half a second, then returns
/// every request it had.
pub fn settle(live: &InProcessLive) -> Vec<RecordedCall> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut count = live.cluster.requests().len();
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < Duration::from_millis(500) {
        assert!(Instant::now() < deadline, "the requests never settle");
        std::thread::sleep(Duration::from_millis(20));
        let now = live.cluster.requests().len();
        if now != count {
            count = now;
            quiet_since = Instant::now();
        }
    }
    live.cluster.requests()
}
