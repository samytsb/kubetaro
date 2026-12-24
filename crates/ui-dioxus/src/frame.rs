//! The frame of the window, without drawing: whether the sidebar is folded, and the width
//! it takes (O9 of `docs/behaviour.md`).
//!
//! The width of the main panel follows from it ([`kd_tokens::layout::main_panel_width`]):
//! every computation that needs one asks [`sidebar_width`], never a token.

use kd_api::UnixMillis;
use kd_api::resources::KindCategory;
use kd_shell::settings::SidebarPref;
use kd_tokens::room::size;

use crate::keys::{Effect, focus_region};
use crate::state::{Region, Screen, SidebarStop, UiState};

/// What the user chose for the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarFold {
    /// Nothing yet: folded under [`size::RAIL_BELOW`], open above.
    #[default]
    Auto,
    /// The rail, at every width.
    Folded,
    /// The words, at every width.
    Open,
}

impl SidebarFold {
    /// The choice saved in the preferences.
    pub fn of(saved: Option<SidebarPref>) -> SidebarFold {
        match saved {
            None => SidebarFold::Auto,
            Some(SidebarPref::Folded) => SidebarFold::Folded,
            Some(SidebarPref::Open) => SidebarFold::Open,
        }
    }

    /// What to save for this choice.
    pub fn saved(self) -> Option<SidebarPref> {
        match self {
            SidebarFold::Auto => None,
            SidebarFold::Folded => Some(SidebarPref::Folded),
            SidebarFold::Open => Some(SidebarPref::Open),
        }
    }
}

/// Whether the sidebar is folded now.
pub fn folded(ui: &UiState) -> bool {
    match ui.fold {
        SidebarFold::Auto => ui.window.width < f64::from(size::RAIL_BELOW),
        SidebarFold::Folded => true,
        SidebarFold::Open => false,
    }
}

/// The width of the sidebar now, in pixels.
pub fn sidebar_width(ui: &UiState) -> f32 {
    if folded(ui) {
        size::RAIL
    } else {
        size::SIDEBAR
    }
}

/// Folds the sidebar, or unfolds it (`b`, the first button of the top bar). The choice
/// holds at every width from now on, and is saved.
pub fn toggle(ui: &mut UiState) -> Vec<Effect> {
    ui.fold = if folded(ui) {
        SidebarFold::Open
    } else {
        SidebarFold::Folded
    };
    vec![Effect::SaveSidebar(ui.fold.saved())]
}

/// Unfolds the sidebar on the section `category`, open, the cursor on its title: what the
/// one icon of the custom resources does in the rail.
pub fn unfold_on(ui: &mut UiState, category: KindCategory) -> Vec<Effect> {
    let mut effects = if folded(ui) { toggle(ui) } else { Vec::new() };
    ui.kinds.folded.remove(&category);
    // The region puts its cursor on the screen shown: the section is said after.
    effects.extend(focus_region(ui, Region::Sidebar));
    ui.sidebar_cursor = SidebarStop::Section(category);
    effects
}

/// The past moment the Overview shows, pointed at or pinned (O5): the pill of the top bar
/// says it, and the counts of the sidebar follow it. `None`: now, and on every other screen.
pub fn moment(ui: &UiState) -> Option<UnixMillis> {
    (ui.screen == Screen::Overview)
        .then(|| ui.marks.shown().moment)
        .flatten()
}

/// Back to now ("Back to live" of the pill): the moment is let go, the rest of what is
/// marked stays.
pub fn back_to_live(ui: &mut UiState) -> Vec<Effect> {
    ui.marks.pin.moment = None;
    ui.marks.point.moment = None;
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::WindowSize;

    fn at(width: f64) -> UiState {
        UiState {
            window: WindowSize {
                width,
                height: 900.0,
            },
            ..UiState::default()
        }
    }

    #[test]
    fn the_width_of_the_window_decides_until_the_user_does() {
        let mut ui = at(1349.0);
        assert!(folded(&ui));
        assert_eq!(sidebar_width(&ui), 56.0);
        assert_eq!(sidebar_width(&at(1350.0)), 216.0);
        // The choice holds at every width, both ways, and is what is saved.
        assert_eq!(
            toggle(&mut ui),
            [Effect::SaveSidebar(Some(SidebarPref::Open))]
        );
        assert!(!folded(&ui));
        ui.window.width = 1100.0;
        assert!(!folded(&ui));
        assert_eq!(
            toggle(&mut ui),
            [Effect::SaveSidebar(Some(SidebarPref::Folded))]
        );
        ui.window.width = 1920.0;
        assert!(folded(&ui));
        for fold in [SidebarFold::Auto, SidebarFold::Folded, SidebarFold::Open] {
            assert_eq!(SidebarFold::of(fold.saved()), fold);
        }
    }

    /// The icon of the custom resources opens the sidebar on them, whatever was folded; the
    /// width chosen is saved only when it changes.
    #[test]
    fn the_custom_resources_unfold_the_sidebar() {
        let mut ui = at(1100.0);
        ui.kinds.folded.insert(KindCategory::Custom);
        let effects = unfold_on(&mut ui, KindCategory::Custom);
        assert_eq!(
            effects.first(),
            Some(&Effect::SaveSidebar(Some(SidebarPref::Open)))
        );
        assert!(!folded(&ui) && ui.kinds.folded.is_empty());
        assert_eq!(
            ui.sidebar_cursor,
            SidebarStop::Section(KindCategory::Custom)
        );
        assert_eq!(ui.focus, Region::Sidebar);
        let again = unfold_on(&mut ui, KindCategory::Custom);
        assert!(
            !again
                .iter()
                .any(|effect| matches!(effect, Effect::SaveSidebar(_)))
        );
    }

    /// The past is the Overview's: a list never shows it, and "Back to live" lets go of it.
    #[test]
    fn the_past_moment_belongs_to_the_overview() {
        let mut ui = at(1440.0);
        ui.screen = Screen::Overview;
        ui.marks.pin.moment = Some(5);
        assert_eq!(moment(&ui), Some(5));
        ui.screen = Screen::Pods;
        assert_eq!(moment(&ui), None);
        ui.screen = Screen::Overview;
        let _ = back_to_live(&mut ui);
        assert_eq!(moment(&ui), None);
    }
}
