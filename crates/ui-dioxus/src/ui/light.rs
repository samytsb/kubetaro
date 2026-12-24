//! The mode button, the first thing in the pill of the top bar (O7 of
//! `docs/behaviour.md`): a sun in the light mode, a moon in the dark one. A click goes to the
//! other mode and keeps it. The automatic mode is chosen in the palette only: the button has
//! two states, and says what its click does.
//!
//! And the mode of the system, asked to the window and followed.

use dioxus::core::{Runtime, current_scope_id};
use dioxus::desktop::DesktopContext;
use dioxus::desktop::tao::event::{Event as WindowLoopEvent, WindowEvent};
use dioxus::desktop::tao::window::Theme;
use dioxus::prelude::*;
use kd_catalog::room::keys;
use kd_tokens::room::Light;

use super::View;
use super::icons::frame::FrameIcon;
use crate::keys::{Effect, KeyInput, KeyName};
use crate::state::UiState;

/// The icon of a mode.
pub fn icon(light: Light) -> FrameIcon {
    match light {
        Light::Day => FrameIcon::Sun,
        Light::Night => FrameIcon::Moon,
    }
}

/// The button.
pub fn button(view: &View) -> Element {
    let shown = view.ui.light.shown();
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

/// The other mode, kept and saved.
fn toggle(view: &View) {
    view.update(|ui| vec![Effect::SaveLight(Some(ui.light.toggle()))]);
}

/// The mode a window has.
fn of_theme(theme: Theme) -> Light {
    if theme == Theme::Dark {
        Light::Night
    } else {
        Light::Day
    }
}

/// The mode of the system, asked to the window; `None` without a window (a headless render).
pub fn of_window() -> Option<Light> {
    let desktop = try_consume_context::<DesktopContext>()?;
    Some(of_theme(desktop.window.theme()))
}

/// Tells `state` when the system goes from one mode to the other, for as long as the window
/// lives.
pub fn follow_system(mut state: Signal<UiState>) {
    let Some(desktop) = try_consume_context::<DesktopContext>() else {
        return;
    };
    let (runtime, scope) = (Runtime::current(), current_scope_id());
    // Kept for the whole life of the window.
    let _handler = desktop.create_wry_event_handler(move |event, _target| {
        let WindowLoopEvent::WindowEvent {
            event: WindowEvent::ThemeChanged(theme),
            ..
        } = event
        else {
            return;
        };
        let system = of_theme(*theme);
        runtime.in_scope(scope, || {
            if state.peek().light.system != system {
                state.write().light.system = system;
            }
        });
    });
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

    /// The page in `light`, and the text of the mode button in it.
    fn render(light: Light) -> (String, String) {
        let context = AppContext {
            source: Source::fixture(crate::fixture::screen_two()),
            catalog: Catalog::english_utc(),
            preferences: None,
            initial: UiState {
                light: LightUi {
                    system: light,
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
    fn the_button_shows_the_mode_and_says_what_its_click_does() {
        let (html, in_light) = render(Light::Day);
        assert!(html.contains("data-light=\"day\""));
        assert!(
            in_light.contains("title=\"Switch to dark mode\""),
            "{in_light}"
        );
        assert!(
            in_light.contains("aria-label=\"Switch to dark mode\""),
            "{in_light}"
        );
        let (html, in_dark) = render(Light::Night);
        assert!(html.contains("data-light=\"night\""));
        assert!(
            in_dark.contains("title=\"Switch to light mode\""),
            "{in_dark}"
        );
        let shape = |button: &str| button.split_once("<svg").map(|(_, svg)| svg.to_string());
        assert!(shape(&in_light).is_some());
        assert_ne!(shape(&in_light), shape(&in_dark), "a sun, then a moon");
    }
}
