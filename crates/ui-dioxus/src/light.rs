//! The mode of the app, light or dark, without drawing (O7 of `docs/behaviour.md`): the one of
//! the system, or the one the user chose.
//!
//! [`LightUi::shown`] is what every render reads. The window tells when the system changes
//! ([`LightUi::system`], written by `ui::light::follow_system`).

use kd_shell::settings::LightPref;
use kd_tokens::room::Light;

/// The mode of the window.
///
/// `Default` is the light mode with nothing chosen: what a static page shows, which has no
/// window to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightUi {
    /// The mode the user chose; `None`: the one of the system.
    pub chosen: Option<Light>,
    /// The mode of the system, as the window last said it.
    pub system: Light,
}

impl Default for LightUi {
    fn default() -> Self {
        LightUi {
            chosen: None,
            system: Light::Day,
        }
    }
}

impl LightUi {
    /// The mode shown: the chosen one, else the one of the system.
    pub fn shown(self) -> Light {
        self.chosen.unwrap_or(self.system)
    }

    /// The button: the other mode than the one shown, kept. Returns it, to save.
    pub fn toggle(&mut self) -> Light {
        let light = self.shown().other();
        self.chosen = Some(light);
        light
    }
}

/// The mode a preference names.
pub fn of_pref(pref: LightPref) -> Light {
    match pref {
        LightPref::Day => Light::Day,
        LightPref::Night => Light::Night,
    }
}

/// The preference that names a mode.
pub fn to_pref(light: Light) -> LightPref {
    match light {
        Light::Day => LightPref::Day,
        Light::Night => LightPref::Night,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_follows_the_system_until_one_is_chosen() {
        let mut light = LightUi::default();
        assert_eq!(light.shown(), Light::Day);
        light.system = Light::Night;
        assert_eq!(light.shown(), Light::Night);
        // The button keeps the other one: the system may change, it holds.
        assert_eq!(light.toggle(), Light::Day);
        light.system = Light::Day;
        light.system = Light::Night;
        assert_eq!(
            (light.shown(), light.chosen),
            (Light::Day, Some(Light::Day))
        );
        assert_eq!(light.toggle(), Light::Night);
        // Automatic gives it back.
        light.chosen = None;
        light.system = Light::Day;
        assert_eq!(light.shown(), Light::Day);
    }

    #[test]
    fn a_light_goes_to_the_preferences_and_back() {
        for light in Light::ALL {
            assert_eq!(of_pref(to_pref(light)), light);
        }
    }
}
