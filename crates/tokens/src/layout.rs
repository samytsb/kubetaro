//! Spacing, radii, borders and fixed sizes, in logical pixels (points on macOS).
//!
//! Spacing sits on a 4 px base. Fixed sizes come from the ESO layout and the design
//! mockups, rounded to the 4 px grid. The sidebar, the main bar and the lists have the sizes
//! of `DESIGN.md` ([`crate::room::size`]).
//!
//! The window: the sidebar on the air, full height; beside it the [`MAIN_BAR_HEIGHT`] main
//! bar, on the air too, and under it the slab, from edge to edge.

/// The spacing base: every spacing is a multiple of it.
pub const SPACE_UNIT: f32 = 4.0;

/// A spacing of `steps` base units: `space(3)` is 12 px.
pub const fn space(steps: u16) -> f32 {
    steps as f32 * SPACE_UNIT
}

/// 4 px: icon to label, legend mark to word.
pub const SPACE_1: f32 = space(1);
/// 8 px: between chips, inside a nav item.
pub const SPACE_2: f32 = space(2);
/// 12 px: card padding, gap between cards.
pub const SPACE_3: f32 = space(3);
/// 16 px: between sections of a panel.
pub const SPACE_4: f32 = space(4);
/// 20 px: center column and chain panel padding.
pub const SPACE_5: f32 = space(5);
/// 24 px: large separation.
pub const SPACE_6: f32 = space(6);
/// 32 px: empty-state margins.
pub const SPACE_8: f32 = space(8);

/// 2 px: legend marks, status strip cells.
pub const RADIUS_XS: f32 = 2.0;
/// 4 px: keycaps, tags.
pub const RADIUS_SM: f32 = 4.0;
/// 6 px: chips, nav items, small controls, mono boxes.
pub const RADIUS_MD: f32 = 6.0;
/// 8 px: buttons, fields, cards, chain node bodies.
pub const RADIUS_LG: f32 = 8.0;
/// 10 px: the main panel.
pub const RADIUS_PANEL: f32 = 10.0;
/// 12 px: dialogs, popovers, menus.
pub const RADIUS_XL: f32 = 12.0;
/// Fully rounded ends: pills, gauges, dots.
pub const RADIUS_PILL: f32 = 999.0;

/// Width of every border and separator.
pub const BORDER_WIDTH: f32 = 1.0;
/// Width of the focus ring.
pub const FOCUS_RING_WIDTH: f32 = 2.0;
/// Gap between the focused element and its ring.
pub const FOCUS_RING_OFFSET: f32 = 2.0;
/// Spread of the accent halo around a focused field or chain line.
pub const FOCUS_HALO_WIDTH: f32 = 3.0;

/// Height of a table row (Triage: 34 px).
pub const TABLE_ROW_HEIGHT: f32 = crate::room::size::ROW;
/// Height of a table header row.
pub const TABLE_HEADER_HEIGHT: f32 = crate::room::size::LIST_HEADER;
/// Horizontal padding of a table cell (`padding: 0 8px`).
pub const TABLE_CELL_PADDING_X: f32 = SPACE_2;

/// Height of the controls: chips, filter fields, the search row of the sidebar.
pub const CONTROL_HEIGHT: f32 = 28.0;
/// Height of a button (Triage: 28 px, the height of the controls).
pub const BUTTON_HEIGHT: f32 = 28.0;
/// Size of a square icon button (history band toggle, close buttons, "⋯").
pub const ICON_BUTTON_SIZE: f32 = 24.0;
/// Size of a keycap (`⌘K`, `/`): 18 px high.
pub const KEYCAP_SIZE: f32 = 18.0;

/// Width of the open sidebar. Folded, it takes [`crate::room::size::RAIL`]: whoever
/// computes a width asks the UI which one it is.
pub const SIDEBAR_WIDTH: f32 = crate::room::size::SIDEBAR;
/// Margin of the context picker, which has no bar over it, from the window edges.
pub const MAIN_INSET: f32 = SPACE_2;
/// Height of the main bar over the main panel (the title of the screen, live, Protected).
pub const MAIN_BAR_HEIGHT: f32 = crate::room::size::TOPBAR;
/// Padding of the pages inside the main panel (top, left, right).
pub const CONTENT_PADDING: f32 = SPACE_4;
/// Height of the filter row of a list (tokens, filter field, sort label).
pub const FILTER_BAR_HEIGHT: f32 = crate::room::size::LIST_BAR;
/// Vertical gap between the sections of a page (the dashboard cards).
pub const SECTION_GAP: f32 = SPACE_3;
/// Width of the assistant panel, over the right of the screen.
pub const ASSISTANT_WIDTH: f32 = 440.0;
/// Width of the issue pane of the Issues screen (Triage frame A1: 452 px), docked beside
/// its list ([`pane_docked`]) or over it.
pub const ISSUE_PANE_WIDTH: f32 = 452.0;
/// Height of one issue row of the Issues screen (Triage frame A1).
pub const ISSUE_ROW_HEIGHT: f32 = 44.0;
/// Height of a group header of the Issues screen ("Critical 2", foldable).
pub const GROUP_HEADER_HEIGHT: f32 = 34.0;
/// Width of the block of the context picker (Triage frame A7: 720 px, centred in the
/// main panel).
pub const CONTEXT_PICKER_WIDTH: f32 = 720.0;
/// Space above the block of the context picker, in the main panel (frame A7: 92 px).
pub const CONTEXT_PICKER_TOP: f32 = 92.0;
/// Height of one row of the context picker (frame A7: 54 px).
pub const CONTEXT_PICKER_ROW_HEIGHT: f32 = 54.0;
/// Width of the right column of the Overview tab of a detail (Related, Properties,
/// Labels; Triage frame A3: 330 px).
pub const DETAIL_SIDE_WIDTH: f32 = 330.0;
/// Height of one log line of the Logs tab (Triage frame A6: mono 12 px on a 22 px
/// line). The virtual window of the lines counts in this unit.
pub const LOG_LINE_HEIGHT: f32 = 22.0;

/// Minimum window width.
pub const WINDOW_MIN_WIDTH: f32 = 1100.0;
/// Minimum window height.
pub const WINDOW_MIN_HEIGHT: f32 = 700.0;
/// From this window width up, the issue pane is docked beside the issues; below, it lies
/// over them.
pub const PANE_DOCKED_MIN_WIDTH: f32 = 1280.0;

/// The width of the main panel in a window `window_width` wide, beside a sidebar of
/// `sidebar` pixels: it takes the rest, from edge to edge.
pub fn main_panel_width(window_width: f32, sidebar: f32) -> f32 {
    window_width - sidebar
}

/// The height of the pages of the main panel in a window `window_height` high: the
/// window minus the main bar, which lies on the air over the panel.
pub fn main_body_height(window_height: f32) -> f32 {
    window_height - MAIN_BAR_HEIGHT
}

/// Width of the window content size a launch opens with (1440 x 900; `--window` overrides it).
/// The UI state assumes it until the first resize event, so the SSR renders have it.
pub const DEFAULT_WINDOW_WIDTH: f32 = 1440.0;
/// Height of the window content size a launch opens with (1440 x 900; `--window` overrides it).
/// The UI state assumes it until the first resize event, so the SSR renders have it.
pub const DEFAULT_WINDOW_HEIGHT: f32 = 900.0;

/// True when the issue pane is docked beside the issues at this window width.
pub fn pane_docked(window_width: f32) -> bool {
    window_width >= PANE_DOCKED_MIN_WIDTH
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::size::RAIL;

    #[test]
    fn spacing_is_on_the_4px_grid() {
        for value in [
            SPACE_1,
            SPACE_2,
            SPACE_3,
            SPACE_4,
            SPACE_5,
            SPACE_6,
            SPACE_8,
            CONTROL_HEIGHT,
            BUTTON_HEIGHT,
            ICON_BUTTON_SIZE,
            SIDEBAR_WIDTH,
            MAIN_INSET,
            CONTENT_PADDING,
            SECTION_GAP,
            FILTER_BAR_HEIGHT,
            ASSISTANT_WIDTH,
            ISSUE_PANE_WIDTH,
            ISSUE_ROW_HEIGHT,
            CONTEXT_PICKER_WIDTH,
        ] {
            assert_eq!(value % SPACE_UNIT, 0.0, "{value} is off the 4 px grid");
        }
    }

    #[test]
    fn the_triage_frame() {
        // The sizes of the frame, and the values of the mockup off the 4 px grid.
        assert_eq!(SIDEBAR_WIDTH, 216.0);
        assert_eq!(MAIN_BAR_HEIGHT, 48.0);
        assert_eq!(TABLE_ROW_HEIGHT, 34.0);
        assert_eq!(RADIUS_PANEL, 10.0);
        assert_eq!(DETAIL_SIDE_WIDTH, 330.0);
        assert_eq!(LOG_LINE_HEIGHT, 22.0);
        assert_eq!(CONTEXT_PICKER_TOP, 92.0);
        assert_eq!(CONTEXT_PICKER_ROW_HEIGHT, 54.0);
        assert_eq!(main_panel_width(1440.0, SIDEBAR_WIDTH), 1224.0);
        assert_eq!(main_panel_width(1440.0, RAIL), 1384.0);
        assert_eq!(main_body_height(900.0), 852.0);
    }

    #[test]
    fn rows_are_34px_under_a_27px_header() {
        assert_eq!(TABLE_ROW_HEIGHT, 34.0);
        assert_eq!(TABLE_HEADER_HEIGHT, 27.0);
    }

    #[test]
    fn the_issue_pane_docks_from_1280_px() {
        assert!(pane_docked(1440.0));
        assert!(pane_docked(1280.0));
        assert!(!pane_docked(1279.0));
        assert!(!pane_docked(WINDOW_MIN_WIDTH));
    }
}
