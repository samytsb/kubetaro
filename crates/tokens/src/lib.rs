//! Design tokens of the Kubetaro UI: colors, type, layout, motion and fonts.
//!
//! Two looks live side by side while the screens are ported one by one. The one of
//! `DESIGN.md` dresses the frame of the window and the Overview: it is all in [`room`].
//! Triage (`docs/design/triage/DESIGN.md`) dresses the panel of every other screen: it is
//! all the rest.
//!
//! - [`palette`]: the dark and light palettes ([`DARK`], [`LIGHT`], [`Theme`]).
//! - [`chart`]: chart and status mark colors and the text-label exemption list.
//! - [`typography`]: the type scale, weights and line heights.
//! - [`layout`]: 4 px spacing, radii, fixed sizes and breakpoints.
//! - [`motion`]: the four movements and the reduce-motion rule.
//! - [`fonts`]: the font files and the shared fallback rule.
//! - [`room`]: the frame and the Overview: their colours by day and by night, their type
//!   roles, sizes and durations, and their CSS ([`room::css_room`]).
//! - [`css_root`]: the same tokens as CSS custom properties, for the Dioxus UI.
//! - [`contrast_ratio`]: the WCAG contrast computation used by the tests.
//!
//! The UI injects [`css_root`] into its page and writes `var(--app)`; Rust code
//! that needs a value (a size in a layout computation) reads the constants directly.

pub mod chart;
pub mod color;
pub mod css;
pub mod fonts;
pub mod layout;
pub mod motion;
pub mod palette;
pub mod room;
pub mod typography;

pub use chart::{ChartColor, LABEL_REQUIRED, needs_text_label};
pub use color::{MIN_GRAPHIC_CONTRAST, MIN_TEXT_CONTRAST, Rgba, contrast_ratio};
pub use css::{css_root, css_root_with_fonts};
pub use fonts::{FontFile, FontPlan, available_font_files, font_plan};
pub use motion::{Easing, Movement};
pub use palette::{APP_THEME, ColorToken, DARK, LIGHT, Palette, Theme};
pub use typography::FontRole;
