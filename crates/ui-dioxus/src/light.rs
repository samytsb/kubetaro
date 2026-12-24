//! The light of the frame, without drawing (O7 of `docs/behaviour.md`): day or night, by
//! the clock of the computer or as the user chose.
//!
//! [`LightUi::shown`] is what every render reads. It moves with a gesture or a key
//! ([`LightUi::refresh`] is called where the state changes), never by itself: a window at
//! rest is not drawn again because the evening came.

use kd_shell::settings::LightPref;
use kd_tokens::room::Light;

/// The light of the window.
///
/// `Default` is day and stays there: a static page never depends on the clock. Only the
/// launch makes one that follows it ([`LightUi::started`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightUi {
    /// Without a chosen light, [`LightUi::shown`] follows the clock.
    pub follow: bool,
    /// The light the user chose; `None`: the clock.
    pub chosen: Option<Light>,
    /// The light shown now.
    pub shown: Light,
}

impl Default for LightUi {
    fn default() -> Self {
        LightUi {
            follow: false,
            chosen: None,
            shown: Light::Day,
        }
    }
}

impl LightUi {
    /// The light a window opens in, at `minute` of the day: the saved one, else the clock.
    pub fn started(chosen: Option<Light>, minute: u16) -> LightUi {
        let mut light = LightUi {
            follow: true,
            ..LightUi::default()
        };
        light.choose(chosen);
        light.refresh(minute);
        light
    }

    /// The light to show at `minute` of the day: the chosen one, else the clock when it is
    /// followed, else the same as before.
    pub fn refresh(&mut self, minute: u16) {
        if let Some(chosen) = self.chosen {
            self.shown = chosen;
        } else if self.follow {
            self.shown = Light::at(minute);
        }
    }

    /// Keeps a light, or gives it back to the clock (`None`): the [`LightUi::refresh`] that
    /// follows every change shows the one of the hour.
    pub fn choose(&mut self, chosen: Option<Light>) {
        self.chosen = chosen;
        self.shown = chosen.unwrap_or(self.shown);
    }

    /// The button: the other light than the one shown, kept. Returns it, to save.
    pub fn toggle(&mut self) -> Light {
        let light = self.shown.other();
        self.choose(Some(light));
        light
    }
}

/// The light a preference names.
pub fn of_pref(pref: LightPref) -> Light {
    match pref {
        LightPref::Day => Light::Day,
        LightPref::Night => Light::Night,
    }
}

/// The preference that names a light.
pub fn to_pref(light: Light) -> LightPref {
    match light {
        Light::Day => LightPref::Day,
        Light::Night => LightPref::Night,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: u16 = 720;
    const EVENING: u16 = 1200;

    #[test]
    fn a_static_page_stays_in_the_day_and_a_window_follows_the_clock() {
        let mut page = LightUi::default();
        page.refresh(EVENING);
        assert_eq!(page.shown, Light::Day);
        let mut window = LightUi::started(None, NOON);
        assert_eq!(window.shown, Light::Day);
        window.refresh(EVENING);
        assert_eq!((window.shown, window.chosen), (Light::Night, None));
        // A chosen light holds, whatever the clock says.
        let mut chosen = LightUi::started(Some(Light::Day), EVENING);
        assert_eq!(chosen.shown, Light::Day);
        chosen.refresh(EVENING);
        assert_eq!(chosen.shown, Light::Day);
    }

    #[test]
    fn the_button_keeps_the_other_light_and_automatic_gives_it_back_to_the_clock() {
        let mut light = LightUi::started(None, NOON);
        assert_eq!(light.toggle(), Light::Night);
        light.refresh(NOON);
        assert_eq!(
            (light.shown, light.chosen),
            (Light::Night, Some(Light::Night))
        );
        assert_eq!(light.toggle(), Light::Day);
        light.choose(None);
        light.refresh(EVENING);
        assert_eq!((light.shown, light.chosen), (Light::Night, None));
        light.refresh(NOON);
        assert_eq!(light.shown, Light::Day);
    }

    #[test]
    fn a_light_goes_to_the_preferences_and_back() {
        for light in Light::ALL {
            assert_eq!(of_pref(to_pref(light)), light);
        }
    }
}
