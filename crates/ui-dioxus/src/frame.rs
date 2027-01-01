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

/// The fade at the bottom of the list of the sidebar (`.side-nav` of `frame.css`): an entry in
/// it is not drawn in full.
const NAV_FADE: f32 = kd_tokens::layout::SPACE_3;

/// The height of the title of a section (`.nav-title` of `frame.css`).
const NAV_TITLE: f64 = 27.0;

/// The scroll offset of the list of the sidebar that shows the stop its cursor just got to, or
/// `None` to leave the list where it is (O9). `entry` and `list` are (top, bottom) in client
/// pixels, `scroll_top` the offset now.
///
/// With the keyboard `walking` in the list, the stop comes into view in full, at the nearest
/// edge. Otherwise the cursor followed a click, or a jump from elsewhere: a stop that shows
/// already, even in part, does not move, and only one out of sight is brought in.
///
/// On the way up, the first entry brings the title over it back: a list that stopped between
/// the two would hide the first icon of the rail, which has no title.
pub fn nav_scroll_top(
    entry: (f64, f64),
    list: (f64, f64),
    scroll_top: f64,
    walking: bool,
) -> Option<f64> {
    let clear = (list.0, list.1 - f64::from(NAV_FADE));
    let shows = entry.1 > list.0 && entry.0 < list.1;
    if shows && !walking {
        return None;
    }
    let top = crate::chain::nearest_scroll_top(entry, clear, scroll_top)?;
    Some(if top < scroll_top && top <= NAV_TITLE {
        0.0
    } else {
        top
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::WindowSize;

    /// The list of the sidebar, from 100 to 600, scrolled by 200.
    fn nav(entry: (f64, f64), walking: bool) -> Option<f64> {
        nav_scroll_top(entry, (100.0, 600.0), 200.0, walking)
    }

    #[test]
    fn a_click_never_scrolls_the_sidebar() {
        // In the middle, cut at the top, cut at the bottom, in the fade: what was clicked
        // stays under the pointer.
        for entry in [
            (300.0, 326.0),
            (90.0, 116.0),
            (590.0, 616.0),
            (570.0, 596.0),
        ] {
            assert_eq!(nav(entry, false), None, "{entry:?}");
        }
    }

    #[test]
    fn a_jump_to_an_entry_out_of_sight_brings_it_to_the_nearest_edge() {
        assert_eq!(nav((40.0, 66.0), false), Some(140.0));
        assert_eq!(nav((700.0, 726.0), false), Some(338.0));
    }

    #[test]
    fn the_first_entry_comes_back_with_the_title_over_it() {
        // The list from 100 to 600, at its bottom; the first entry is 27 px under its top.
        let back = |walking| nav_scroll_top((-838.0, -812.0), (100.0, 600.0), 965.0, walking);
        assert_eq!(back(false), Some(0.0));
        assert_eq!(back(true), Some(0.0));
        // On the way down, the last entry of a list that is hardly longer than its place
        // still comes into view.
        let down = nav_scroll_top((580.0, 606.0), (100.0, 600.0), 0.0, true);
        assert_eq!(down, Some(18.0));
    }

    #[test]
    fn the_keyboard_scrolls_only_what_is_not_shown_in_full() {
        assert_eq!(nav((300.0, 326.0), true), None);
        assert_eq!(nav((90.0, 116.0), true), Some(190.0));
        // Above the fade.
        assert_eq!(nav((570.0, 596.0), true), Some(208.0));
    }

    /// Dioxus 0.7.10 hands `scrollIntoView` the names `vertical` and `horizontal`, which it
    /// does not read: whatever the options say, the element goes to the top of its list.
    #[test]
    fn nothing_scrolls_through_the_options_dioxus_misnames() {
        let mut folders = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src"
        ))];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("a folder of the sources") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let source = std::fs::read_to_string(&path).unwrap_or_default();
                    for call in [
                        concat!(".scroll_", "to("),
                        concat!("scroll_to_", "with_options"),
                    ] {
                        assert!(!source.contains(call), "{}: {call}", path.display());
                    }
                }
            }
        }
    }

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
