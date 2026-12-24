//! The newer versions of Kubetaro (`docs/behaviour.md`, N1): what the window knows of them,
//! and the thread of [`kd_shell::new_version`] behind it.
//!
//! The window never asks anything itself. It holds the switch and the version to show
//! ([`NewVersionUi`]); [`VersionNews`] is a root context of the desktop app only, so a page of
//! the tests has a switch when its state says so, and nothing behind it.

use std::sync::Arc;

use dioxus::prelude::try_consume_context;
use kd_shell::live::PluginEnv;
use kd_shell::new_version::{LatestRelease, Version, VersionWatch, github};
use kd_shell::settings::PreferencesWriter;
use tokio::sync::Notify;

use crate::keys::{Effect, FocusTarget};
use crate::state::UiState;

/// The switch and the notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NewVersionUi {
    /// The switch: on or off; `None` where nothing can be saved, and the "⋯" menu has no
    /// switch: without the time of the last request, nothing may be sent.
    pub on: Option<bool>,
    /// The newer version the foot shows.
    pub shown: Option<Version>,
}

/// The watch of the newer versions, and what wakes the window when it learns something.
#[derive(Debug, Clone)]
pub struct VersionNews {
    watch: VersionWatch,
    changed: Arc<Notify>,
}

impl VersionNews {
    /// The watch of this app, which asks GitHub through the proxy of `env`. Nothing runs yet.
    /// `None` without preferences.
    pub fn of_app(preferences: Option<&PreferencesWriter>, env: PluginEnv) -> Option<VersionNews> {
        Some(VersionNews::new(
            preferences?.clone(),
            Version::running()?,
            github(env),
        ))
    }

    /// The watch of an app of version `running` that asks `source`.
    pub fn new(
        preferences: PreferencesWriter,
        running: Version,
        source: Arc<dyn LatestRelease>,
    ) -> VersionNews {
        let changed = Arc::new(Notify::new());
        let tell = Arc::clone(&changed);
        let watch = VersionWatch::new(preferences, running, source, move || tell.notify_one());
        VersionNews { watch, changed }
    }

    /// What the window shows now.
    pub fn state(&self) -> NewVersionUi {
        NewVersionUi {
            on: Some(self.watch.is_on()),
            shown: self.watch.shown(),
        }
    }

    /// Waits until [`VersionNews::state`] may have changed.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    /// A context is open: the switch counts from now on.
    pub fn begin(&self) {
        self.watch.begin();
    }
}

/// The watch of the app that runs; `None` in a page of the tests.
pub fn news() -> Option<VersionNews> {
    try_consume_context::<Option<VersionNews>>().flatten()
}

/// Turns the switch of the "⋯" menu on or off; the menu stays open.
pub fn toggle(ui: &mut UiState) -> Vec<Effect> {
    let Some(on) = ui.new_version.on.as_mut() else {
        return Vec::new();
    };
    *on = !*on;
    let on = *on;
    if !on {
        ui.new_version.shown = None;
    }
    vec![Effect::TurnNewVersion(on)]
}

/// The cross of the notice: `version` never shows again. The focus goes to "⋯", since the
/// button that had it is gone.
pub fn dismiss(ui: &mut UiState, version: Version) -> Vec<Effect> {
    ui.new_version.shown = None;
    vec![
        Effect::DismissVersion(version),
        Effect::Focus(FocusTarget::MoreButton),
    ]
}

/// Saves the switch; turned on, the watch asks at once.
pub fn turn(on: bool) {
    if let Some(news) = news() {
        news.watch.turn(on);
    }
}

/// Saves that `version` is not to be shown again.
pub fn save_dismissed(version: Version) {
    if let Some(news) = news() {
        news.watch.dismiss(version);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).expect("a version")
    }

    #[test]
    fn the_switch_goes_from_off_to_on_and_back() {
        let mut ui = UiState {
            more_menu: true,
            ..UiState::default()
        };
        // No switch where nothing can be saved.
        assert!(toggle(&mut ui).is_empty());
        assert_eq!(ui.new_version, NewVersionUi::default());

        ui.new_version.on = Some(false);
        assert_eq!(toggle(&mut ui), [Effect::TurnNewVersion(true)]);
        assert_eq!(ui.new_version.on, Some(true));
        ui.new_version.shown = Some(version("0.5.0"));
        assert_eq!(toggle(&mut ui), [Effect::TurnNewVersion(false)]);
        assert_eq!(ui.new_version.on, Some(false));
        assert_eq!(ui.new_version.shown, None, "the notice goes with it");
        assert!(ui.more_menu, "the menu stays open to show it");
    }

    #[test]
    fn a_dismissed_notice_goes_at_once() {
        let mut ui = UiState {
            new_version: NewVersionUi {
                on: Some(true),
                shown: Some(version("0.5.0")),
            },
            ..UiState::default()
        };
        let effects = dismiss(&mut ui, version("0.5.0"));
        assert_eq!(ui.new_version.shown, None);
        assert_eq!(ui.new_version.on, Some(true));
        assert_eq!(effects[0], Effect::DismissVersion(version("0.5.0")));
    }

    /// Without preferences there is no time to keep, so nothing may be asked.
    #[test]
    fn there_is_no_watch_without_preferences() {
        assert!(VersionNews::of_app(None, PluginEnv::Fixed(Vec::new())).is_none());
    }
}
