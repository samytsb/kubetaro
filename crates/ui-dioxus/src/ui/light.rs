//! The light button, the first thing in the pill of the top bar (O7 of
//! `docs/behaviour.md`): a sun by day, a moon by night. A click goes to the other light and
//! keeps it. The automatic light is chosen in the palette only: the button has two states,
//! and says what its click does.

use dioxus::prelude::*;
use kd_catalog::room::keys;
use kd_tokens::room::Light;

use super::View;
use super::icons::frame::FrameIcon;
use crate::keys::{Effect, KeyInput, KeyName};

/// The icon of a light.
pub fn icon(light: Light) -> FrameIcon {
    match light {
        Light::Day => FrameIcon::Sun,
        Light::Night => FrameIcon::Moon,
    }
}

/// The button.
pub fn button(view: &View) -> Element {
    let shown = view.ui.light.shown;
    let label = view.catalog().text(match shown {
        Light::Day => keys::LIGHT_TO_NIGHT,
        Light::Night => keys::LIGHT_TO_DAY,
    });
    let click_view = view.clone();
    let key_view = view.clone();
    rsx! {
        button {
            id: "light",
            r#type: "button",
            title: "{label}",
            "aria-label": "{label}",
            // A press on it must not start a window drag.
            onmousedown: move |event: MouseEvent| event.stop_propagation(),
            onclick: move |_| toggle(&click_view),
            onkeydown: move |event: KeyboardEvent| {
                let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
                // The button uses these keys itself: the window would open the selected row.
                let presses = input.key == KeyName::Enter || input.is_char(" ");
                if presses && !input.command && !input.alt {
                    event.prevent_default();
                    event.stop_propagation();
                    toggle(&key_view);
                }
            },
            {icon(shown).draw(16)}
        }
    }
}

/// The other light, kept and saved.
fn toggle(view: &View) {
    view.update(|ui| vec![Effect::SaveLight(Some(ui.light.toggle()))]);
}

#[cfg(test)]
mod tests {
    use dioxus::prelude::*;
    use kd_catalog::Catalog;
    use kd_tokens::room::Light;

    use crate::light::LightUi;
    use crate::source::Source;
    use crate::state::UiState;
    use crate::ui::{App, AppContext};

    /// The page in `light`, and the text of the light button in it.
    fn render(light: Light) -> (String, String) {
        let context = AppContext {
            source: Source::fixture(crate::fixture::screen_two()),
            catalog: Catalog::english_utc(),
            preferences: None,
            initial: UiState {
                light: LightUi {
                    shown: light,
                    ..LightUi::default()
                },
                ..UiState::default()
            },
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let button = html
            .split("<button id=\"light\"")
            .nth(1)
            .and_then(|rest| rest.split("</button>").next())
            .expect("the light button")
            .to_string();
        (html, button)
    }

    #[test]
    fn the_button_shows_the_light_and_says_what_its_click_does() {
        let (html, by_day) = render(Light::Day);
        assert!(html.contains("data-light=\"day\""));
        assert!(by_day.contains("title=\"Switch to night\""), "{by_day}");
        assert!(
            by_day.contains("aria-label=\"Switch to night\""),
            "{by_day}"
        );
        let (html, by_night) = render(Light::Night);
        assert!(html.contains("data-light=\"night\""));
        assert!(by_night.contains("title=\"Switch to day\""), "{by_night}");
        let shape = |button: &str| button.split_once("<svg").map(|(_, svg)| svg.to_string());
        assert!(shape(&by_day).is_some());
        assert_ne!(shape(&by_day), shape(&by_night), "a sun, then a moon");
    }
}
