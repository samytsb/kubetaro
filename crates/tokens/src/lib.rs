//! Design tokens of the Kubetaro UI: colors, type, layout, motion and fonts.
//!
//! - [`room`]: the colours of the app in its two modes, light and dark, and the type roles,
//!   sizes and durations of `DESIGN.md`, with their CSS ([`room::css_room`]).
//! - [`typography`]: the type scale, weights and line heights.
//! - [`layout`]: 4 px spacing, radii, fixed sizes and breakpoints.
//! - [`motion`]: the four movements and the reduce-motion rule.
//! - [`fonts`]: the font files and the shared fallback rule.
//! - [`css_root`]: the type scale, layout and motion as CSS custom properties.
//! - [`contrast_ratio`]: the WCAG contrast computation used by the tests.
//!
//! The UI injects [`css_root`] and [`room::css_room`] into its page and writes `var(--app)`; Rust code
//! that needs a value (a size in a layout computation) reads the constants directly.

pub mod color;
pub mod css;
pub mod fonts;
pub mod layout;
pub mod motion;
pub mod room;
pub mod typography;

pub use color::{MIN_GRAPHIC_CONTRAST, MIN_TEXT_CONTRAST, Rgba, contrast_ratio};
pub use css::{css_root, css_root_with_fonts};
pub use fonts::{FontFile, FontPlan, available_font_files, font_plan};
pub use motion::{Easing, Movement};
pub use typography::FontRole;
