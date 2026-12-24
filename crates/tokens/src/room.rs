//! Tokens of the frame and of the Overview (`DESIGN.md`, the front matter), and their CSS.
//!
//! Two families of surface, chosen by the place and not by a theme. **Air** is the window
//! (sidebar, top bar, headline) and takes the light, day or night ([`Light`]); **slab** is a
//! sheet of smoked glass (charts, dialogs, menus, palette) and is dark in both. The
//! family decides the ink: an element says which one it is with a class, `.on-air` or
//! `.on-slab`.
//!
//! Every custom property is `--r-` and the name of the front matter, without `-night`, so
//! none of them can be taken for a Triage one ([`crate::css_root`]). The two live side by
//! side while the screens are ported one by one: `.on-air` and `.on-slab` give the 44 old
//! names a new value, so a component written for Triage paints right inside them. When the
//! last screen is ported, the map and the old names go away together.
//!
//! A test reads `DESIGN.md` and compares: a value changes there and here, or nowhere.

use std::fmt::Write as _;

use crate::color::Rgba;
use crate::fonts::{CSS_MONA_SANS_STACK, CSS_SPLINE_SANS_MONO_STACK};

/// The light of the frame. The panels that hold data are dark in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Light {
    /// From 06:12.
    Day,
    /// From 18:18, through midnight.
    Night,
}

impl Light {
    /// The two lights.
    pub const ALL: [Light; 2] = [Light::Day, Light::Night];

    /// The light of a minute of the day (0 is midnight, 1439 is 23:59).
    pub fn at(minute: u16) -> Light {
        match minute {
            372..1098 => Light::Day,
            _ => Light::Night,
        }
    }

    /// The other one.
    pub fn other(self) -> Light {
        match self {
            Light::Day => Light::Night,
            Light::Night => Light::Day,
        }
    }

    /// The value of `data-light` on `.app`.
    pub fn code(self) -> &'static str {
        match self {
            Light::Day => "day",
            Light::Night => "night",
        }
    }

    /// `--r-air`: the ground of the window, of the sidebar and of the headline.
    pub fn air(self) -> Rgba {
        match self {
            Light::Day => Rgba::hex(0xE8EBEA),
            Light::Night => Rgba::hex(0x0F181D),
        }
    }

    /// `--r-slab`: the ground of charts, dialogs and menus.
    pub fn slab(self) -> Rgba {
        match self {
            Light::Day => Rgba::hex(0x0E1A1E),
            Light::Night => Rgba::hex(0x091115),
        }
    }
}

/// A colour and its custom property, `--r-<name>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoomColor {
    /// The name of the front matter, without `-night`.
    pub name: &'static str,
    /// Its value by day.
    pub day: Rgba,
    /// Its value by night. The same as `day` for a colour that has one value.
    pub night: Rgba,
}

/// A colour of the air: one value by day, one by night.
const fn air(name: &'static str, day: Rgba, night: Rgba) -> RoomColor {
    RoomColor { name, day, night }
}

/// A colour that has the same value in both lights.
const fn fixed(name: &'static str, value: Rgba) -> RoomColor {
    RoomColor {
        name,
        day: value,
        night: value,
    }
}

/// How many colours follow the light: the first ones of [`COLORS`].
const AIR_COLORS: usize = 16;

/// Every colour of the front matter but the two grounds, `air` and `slab` ([`Light::air`],
/// [`Light::slab`]). The air comes first.
pub const COLORS: &[RoomColor] = &[
    air("ink", Rgba::hex(0x1B1920), Rgba::hex(0xEEF2F1)),
    air("ink-2", Rgba::hex(0x443F49), Rgba::hex(0xBCC7C9)),
    air("ink-3", Rgba::hex(0x575159), Rgba::hex(0xA5B2B5)),
    air("alarm", Rgba::hex(0x902200), Rgba::hex(0xFF9468)),
    air("on-alarm", Rgba::hex(0xFFFFFF), Rgba::hex(0x1D0B04)),
    air("watch", Rgba::hex(0x7A4D00), Rgba::hex(0xE9C067)),
    air("good", Rgba::hex(0x115440), Rgba::hex(0x7FD6B4)),
    air("solid", Rgba::hex(0x17222A), Rgba::hex(0xEEF4F0)),
    air("on-solid", Rgba::hex(0xF3F1EC), Rgba::hex(0x0B1A1F)),
    air("solid-hover", Rgba::hex(0x2D373D), Rgba::hex(0xD7DEDB)),
    air(
        "quiet",
        Rgba::hex_alpha(0xFFFDFA, 0.86),
        Rgba::hex_alpha(0x28343A, 0.9),
    ),
    air("quiet-hover", Rgba::hex(0xFFFDFA), Rgba::hex(0x3A4A52)),
    air(
        "line",
        Rgba::hex_alpha(0x1B1920, 0.14),
        Rgba::hex_alpha(0xD6E6EC, 0.15),
    ),
    air(
        "wash",
        Rgba::hex_alpha(0x1B1920, 0.07),
        Rgba::hex_alpha(0xD6E6EC, 0.08),
    ),
    // The faint light behind the picture of the header, mixed with the air.
    air("band-glow", Rgba::hex(0xFFFFFF), Rgba::hex(0x6F93A0)),
    air("sun", Rgba::hex(0xC5680E), Rgba::hex(0xEEF2F1)),
    // Slab: inks, lines, washes.
    fixed("slab-ink", Rgba::hex(0xEEF4F0)),
    fixed("slab-ink-2", Rgba::hex(0xBAC9C7)),
    fixed("slab-ink-3", Rgba::hex(0xA1B3B3)),
    fixed("slab-line", Rgba::hex_alpha(0xD6ECE8, 0.13)),
    fixed("slab-line-soft", Rgba::hex_alpha(0xD6ECE8, 0.06)),
    fixed("slab-ring", Rgba::hex_alpha(0xD6ECE8, 0.16)),
    fixed("slab-wash", Rgba::hex_alpha(0xD6ECE8, 0.09)),
    fixed("slab-wash-2", Rgba::hex_alpha(0xD6ECE8, 0.16)),
    fixed("slab-wash-3", Rgba::hex_alpha(0xD6ECE8, 0.24)),
    fixed("row-cursor", Rgba::hex_alpha(0xD6ECE8, 0.13)),
    fixed("row-cursor-ring", Rgba::hex_alpha(0xD6ECE8, 0.28)),
    fixed("hot", Rgba::hex(0xFF9468)),
    fixed("amber", Rgba::hex(0xE9C067)),
    fixed("focus", Rgba::hex(0x9FE0D2)),
    fixed("code-key", Rgba::hex(0x9FCFC6)),
    fixed("cause", Rgba::hex(0xC23A14)),
    fixed("danger", Rgba::hex(0xC8421C)),
    fixed("danger-hover", Rgba::hex(0xB0340F)),
    fixed("row-ember", Rgba::hex(0xFF6A34)),
    fixed("row-ember-halo", Rgba::hex_alpha(0xFF6028, 0.6)),
    fixed("well", Rgba::hex_alpha(0x000000, 0.22)),
    fixed("scrim", Rgba::hex_alpha(0x060C10, 0.34)),
    fixed("cast", Rgba::hex_alpha(0x040A0E, 0.55)),
    fixed("wire", Rgba::hex(0xFFFFFF)),
    // Marks of the charts. Never text.
    fixed("chart-crash", Rgba::hex(0xDC4F28)),
    fixed("chart-image", Rgba::hex(0xECD5B5)),
    fixed("chart-other", Rgba::hex(0x8497A1)),
    fixed("chart-pending", Rgba::hex(0xD9A21C)),
    fixed("chart-calm", Rgba::hex(0x65797D)),
    fixed("chart-measured", Rgba::hex(0xDBE6E3)),
    fixed("chart-fibre", Rgba::hex(0xFF7A3C)),
    fixed("chart-lit", Rgba::hex(0xFFDCC4)),
    fixed("chart-heat-1", Rgba::hex(0xA84A33)),
    fixed("chart-heat-2", Rgba::hex(0xC4522F)),
    fixed("chart-heat-3", Rgba::hex(0xE2602F)),
    fixed("chart-heat-4", Rgba::hex(0xFF9460)),
    fixed("chart-cell-1", Rgba::hex(0x4A2820)),
    fixed("chart-cell-2", Rgba::hex(0x672F22)),
    fixed("chart-cell-3", Rgba::hex(0x8A3A26)),
    fixed("chart-cell-4", Rgba::hex(0xAE4628)),
    fixed("chart-body", Rgba::hex(0x1D2A31)),
    fixed("chart-tip", Rgba::hex(0x1A2A30)),
    fixed("chart-grid", Rgba::hex_alpha(0xF3F1EA, 0.1)),
    fixed("chart-axis", Rgba::hex_alpha(0xF3F1EA, 0.34)),
    fixed("chart-hatch", Rgba::hex_alpha(0xF3F1EA, 0.19)),
];

/// Night values of the air that the slab uses in both lights: its name on the slab, then
/// the colour of [`COLORS`] it is the night value of. The selected tab, the main button
/// and "connected" of a dark panel stay the same when the sidebar turns to the day.
const SLAB_ALIASES: [(&str, &str); 4] = [
    ("slab-solid", "solid"),
    ("slab-on-solid", "on-solid"),
    ("slab-solid-hover", "solid-hover"),
    ("slab-good", "good"),
];

/// The height of a line of text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Line {
    /// A multiple of the font size.
    Ratio(f32),
    /// Pixels.
    Px(f32),
}

/// A role of the type scale, and its class, `.f-<name>`. The list is closed: a text takes
/// one of these.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Role {
    /// The name of the front matter.
    pub name: &'static str,
    /// Spline Sans Mono instead of Mona Sans.
    pub mono: bool,
    /// The size, in pixels, or in `em` when `em` is set.
    pub size: f32,
    /// The size is relative to the text around it.
    pub em: bool,
    /// The line height; `None` where the design gives none: the text then takes the one
    /// of the body.
    pub line: Option<Line>,
    /// The weight, on the `wght` axis.
    pub weight: u16,
    /// The width in percent, on the `wdth` axis. The mono font has only 100.
    pub stretch: u16,
    /// The letter spacing, in `em`.
    pub spacing_em: f32,
    /// Figures of one width, for what is read in columns or changes in place.
    pub tabular: bool,
}

impl Role {
    /// A role of the interface font.
    const fn ui(
        name: &'static str,
        size: f32,
        line: Option<Line>,
        weight: u16,
        stretch: u16,
        spacing_em: f32,
    ) -> Role {
        Role {
            name,
            mono: false,
            size,
            em: false,
            line,
            weight,
            stretch,
            spacing_em,
            tabular: false,
        }
    }

    /// A role of the mono font.
    const fn mono(name: &'static str, size: f32, line: Option<Line>, weight: u16) -> Role {
        let mut role = Role::ui(name, size, line, weight, 100, 0.0);
        role.mono = true;
        role
    }

    /// The same role with figures of one width.
    const fn tabular(mut self) -> Role {
        self.tabular = true;
        self
    }

    /// The same role with a size relative to the text around it.
    const fn relative(mut self) -> Role {
        self.em = true;
        self
    }
}

/// The type roles, in the order of the front matter.
pub const ROLES: &[Role] = &[
    Role::ui("headline", 30.0, Some(Line::Px(36.0)), 560, 102, -0.028),
    Role::ui("numeral", 58.0, Some(Line::Ratio(0.86)), 240, 92, -0.045),
    Role::ui("numeral-strip", 20.0, Some(Line::Px(20.0)), 300, 92, -0.02).tabular(),
    Role::ui("numeral-title", 22.0, None, 320, 100, -0.025),
    Role::ui("numeral-room", 18.0, None, 360, 92, -0.02).tabular(),
    Role::ui("object-name", 20.0, Some(Line::Px(30.0)), 590, 95, -0.02),
    Role::ui("empty-title", 18.0, None, 590, 95, -0.012),
    Role::ui("dialog-title", 17.0, None, 590, 95, -0.012),
    Role::ui("lede", 16.0, Some(Line::Ratio(1.4)), 500, 95, -0.01),
    Role::ui("page-title", 15.0, Some(Line::Ratio(1.2)), 630, 95, -0.01),
    Role::ui(
        "card-sentence",
        15.0,
        Some(Line::Ratio(1.28)),
        540,
        95,
        -0.008,
    ),
    Role::ui("sub", 14.0, Some(Line::Ratio(1.4)), 440, 95, 0.0),
    Role::ui("section", 13.5, None, 560, 95, -0.003),
    Role::ui("body", 13.0, Some(Line::Ratio(1.4)), 440, 95, 0.0),
    Role::ui("control", 13.0, None, 560, 95, 0.0),
    Role::ui("nav", 12.8, None, 440, 93, 0.0),
    Role::ui("cell", 12.5, None, 440, 89, 0.0).tabular(),
    Role::ui("cell-long", 12.5, None, 540, 78, 0.0),
    Role::ui("secondary", 12.5, None, 440, 91, 0.0),
    Role::ui("caption", 12.0, None, 440, 95, 0.0).tabular(),
    Role::ui("count", 12.0, None, 630, 93, 0.0).tabular(),
    Role::ui("group", 11.5, None, 560, 95, 0.0),
    Role::ui("micro", 11.5, None, 400, 92, 0.0).tabular(),
    Role::ui("tick", 11.0, None, 400, 100, 0.0).tabular(),
    Role::mono("mono", 12.0, Some(Line::Ratio(1.62)), 400),
    Role::mono("mono-inline", 0.93, None, 500).relative(),
];

/// Line height of a role that has none in the design: the one of `body`.
const BODY_LINE_RATIO: f32 = 1.4;

/// Fixed sizes, in pixels: the rhythm, then the frame. Each is
/// `--r-size-<name>` too.
pub mod size {
    /// A hairline.
    pub const HAIR: f32 = 1.0;
    /// The smallest gap.
    pub const XS: f32 = 4.0;
    /// A gap inside a group.
    pub const SM: f32 = 8.0;
    /// A gap between groups.
    pub const MD: f32 = 14.0;
    /// The padding of a panel.
    pub const LG: f32 = 18.0;
    /// A wide gap.
    pub const XL: f32 = 24.0;
    /// The widest gap.
    pub const XXL: f32 = 28.0;
    /// Between two columns of charts.
    pub const COLUMN: f32 = 34.0;
    /// The sidebar with its words.
    pub const SIDEBAR: f32 = 216.0;
    /// The folded sidebar.
    pub const RAIL: f32 = 56.0;
    /// The strip of the traffic lights, over the sidebar.
    pub const TRAFFIC_STRIP: f32 = 44.0;
    /// The top bar.
    pub const TOPBAR: f32 = 48.0;
    /// The pill of the top bar.
    pub const TOP_PILL: f32 = 32.0;
    /// An entry of the sidebar.
    pub const NAV_ENTRY: f32 = 26.0;
    /// The search row of the sidebar.
    pub const SEARCH: f32 = 30.0;
    /// The summary above a list.
    pub const LIST_STRIP: f32 = 42.0;
    /// The filter bar of a list.
    pub const LIST_BAR: f32 = 44.0;
    /// The header of a table.
    pub const LIST_HEADER: f32 = 27.0;
    /// The track of the box that checks a row of a list.
    pub const LIST_CHECK: f32 = 32.0;
    /// The bar of the checked rows. It floats [`MD`] over the bottom of the list.
    pub const SELECTION_BAR: f32 = 44.0;
    /// A row of a table.
    pub const ROW: f32 = 34.0;
    /// A row of the issues.
    pub const ROW_ISSUE: f32 = 58.0;
    /// A row of a small table.
    pub const ROW_SMALL: f32 = 30.0;
    /// A field, a tab.
    pub const CONTROL: f32 = 28.0;
    /// A chip.
    pub const CHIP: f32 = 26.0;
    /// A button.
    pub const BUTTON: f32 = 34.0;
    /// A tag.
    pub const TAG: f32 = 22.0;
    /// A line of a menu.
    pub const MENU_ITEM: f32 = 32.0;
    /// The field of the palette.
    pub const PALETTE_FIELD: f32 = 52.0;
    /// A line of the palette.
    pub const PALETTE_LINE: f32 = 36.0;
    /// The palette.
    pub const PALETTE_WIDTH: f32 = 560.0;
    /// A short dialog.
    pub const DIALOG_WIDTH: f32 = 384.0;
    /// A dialog that sums up what it does.
    pub const DIALOG_WIDTH_RECAP: f32 = 460.0;
    /// The narrowest a detail gets.
    pub const PANE_MIN: f32 = 560.0;
    /// The header of the Overview, with its picture: the top bar, then the headline.
    pub const BAND: f32 = 230.0;
    /// The same in a small window.
    pub const BAND_SMALL: f32 = 188.0;
    /// From the left of the header, the width the picture leaves to the words. The script
    /// that draws it holds the same number.
    pub const FX_CLEAR: f32 = 600.0;
    /// The same in a small window.
    pub const FX_CLEAR_SMALL: f32 = 470.0;

    /// Under this width of the window the sidebar starts folded. Not a custom property:
    /// only Rust reads it.
    pub const RAIL_BELOW: f32 = 1350.0;
}

/// The custom properties of [`size`], by the name of the front matter.
const SIZES: &[(&str, f32)] = &[
    ("hair", size::HAIR),
    ("xs", size::XS),
    ("sm", size::SM),
    ("md", size::MD),
    ("lg", size::LG),
    ("xl", size::XL),
    ("2xl", size::XXL),
    ("column", size::COLUMN),
    ("sidebar", size::SIDEBAR),
    ("rail", size::RAIL),
    ("traffic-strip", size::TRAFFIC_STRIP),
    ("topbar", size::TOPBAR),
    ("top-pill", size::TOP_PILL),
    ("nav-entry", size::NAV_ENTRY),
    ("search", size::SEARCH),
    ("list-strip", size::LIST_STRIP),
    ("list-bar", size::LIST_BAR),
    ("list-header", size::LIST_HEADER),
    ("list-check", size::LIST_CHECK),
    ("selection-bar", size::SELECTION_BAR),
    ("row", size::ROW),
    ("row-issue", size::ROW_ISSUE),
    ("row-small", size::ROW_SMALL),
    ("control", size::CONTROL),
    ("chip", size::CHIP),
    ("button", size::BUTTON),
    ("tag", size::TAG),
    ("menu-item", size::MENU_ITEM),
    ("palette-field", size::PALETTE_FIELD),
    ("palette-line", size::PALETTE_LINE),
    ("palette-width", size::PALETTE_WIDTH),
    ("dialog-width", size::DIALOG_WIDTH),
    ("dialog-width-recap", size::DIALOG_WIDTH_RECAP),
    ("pane-min", size::PANE_MIN),
    ("band", size::BAND),
    ("band-small", size::BAND_SMALL),
    ("fx-clear", size::FX_CLEAR),
    ("fx-clear-small", size::FX_CLEAR_SMALL),
];

/// The corner radii, by the name of the front matter (`--r-radius-<name>`).
const RADII: &[(&str, f32)] = &[
    ("key", 4.0),
    ("tag", 6.0),
    ("row", 7.0),
    ("control", 8.0),
    ("button", 9.0),
    ("table", 10.0),
    ("panel", 12.0),
    ("dialog", 14.0),
    ("full", 9999.0),
];

/// Durations, in milliseconds. Each is `--r-t-<name>` too.
pub mod time {
    /// A surface leaves.
    pub const OUT: u16 = 90;
    /// A surface comes in.
    pub const IN: u16 = 340;
    /// What a surface waits for before it comes in, while the one it replaces leaves.
    pub const IN_WAIT: u16 = 160;
    /// A side panel slides.
    pub const SIDE: u16 = 340;
    /// The palette opens.
    pub const PALETTE: u16 = 220;
    /// A toast rises.
    pub const TOAST: u16 = 260;
    /// A tooltip shows.
    pub const TIP: u16 = 120;
    /// The scrim of a dialog darkens.
    pub const SCRIM: u16 = 200;
    /// The light changes, one way or the other. The picture of the header fades in the same
    /// time: its script holds the same number.
    pub const LIGHT: u16 = 260;
    /// The inks turn over, in the middle of a change of light: they are never seen grey
    /// on grey.
    pub const FLIP: u16 = 50;
    /// A plain fade, the only one that stays with reduced motion.
    pub const FADE: u16 = 160;
}

/// The custom properties of [`time`].
const TIMES: [(&str, u16); 11] = [
    ("out", time::OUT),
    ("in", time::IN),
    ("in-wait", time::IN_WAIT),
    ("side", time::SIDE),
    ("palette", time::PALETTE),
    ("toast", time::TOAST),
    ("tip", time::TIP),
    ("scrim", time::SCRIM),
    ("light", time::LIGHT),
    ("flip", time::FLIP),
    ("fade", time::FADE),
];

/// The easing curves (`--r-ease-<name>`): a surface that comes in, one that rises, one
/// that sinks.
const CURVES: [(&str, &str); 3] = [
    ("enter", "cubic-bezier(.22,.8,.24,1)"),
    ("rise", "cubic-bezier(.3,.7,.1,1)"),
    ("sink", "cubic-bezier(.45,0,.12,1)"),
];

/// A value of the map that is not one of our names.
const TRANSPARENT: &str = "transparent";

/// What the names of [`crate::Palette::tokens`] become on the new surfaces: the old names,
/// then the new one on slab and on air. Triage has one accent and the new surfaces none, so
/// `accent` becomes an ink there: no blue can show.
const OLD_NAMES: &[(&[&str], &str, &str)] = &[
    (&["win", "app", "pop"], "slab", "air"),
    (&["raised"], "slab", "quiet"),
    (&["text", "link", "accent"], "slab-ink", "ink"),
    (&["text-2"], "slab-ink-2", "ink-2"),
    (&["text-3"], "slab-ink-3", "ink-3"),
    (&["line"], "slab-line", "line"),
    (&["line-strong", "popover-ring"], "slab-ring", "line"),
    (&["line-3"], "slab-line-soft", "line"),
    (&["grid"], "chart-grid", "line"),
    (&["axis"], "chart-axis", "ink-3"),
    (&["hover-wash"], "slab-wash", "wash"),
    (&["selection-wash"], "row-cursor", "solid"),
    (&["focus-ring"], "focus", "ink"),
    (&["focus-halo"], TRANSPARENT, TRANSPARENT),
    // No chart lies on air: one quiet ink there.
    (&["s1"], "chart-measured", "ink-3"),
    (&["s2"], "chart-calm", "ink-3"),
    (&["s3"], "chart-image", "ink-3"),
    (&["s4"], "chart-other", "ink-3"),
    (&["s5"], "chart-pending", "ink-3"),
    (&["good", "good-text"], "slab-good", "good"),
    (&["warning"], "chart-pending", "watch"),
    (&["warning-text"], "amber", "watch"),
    (&["critical"], "chart-crash", "alarm"),
    (&["critical-text"], "hot", "alarm"),
    (&["critical-wash", "warning-wash"], "slab-wash-2", "wash"),
    (&["cell-none"], "chart-hatch", "wash"),
    (&["meter-track"], "slab-wash", "wash"),
    (&["btn-bg"], "slab-solid", "solid"),
    (&["btn-text"], "slab-on-solid", "on-solid"),
    (&["well"], "well", "wash"),
    (&["critical-tag-bg"], "danger", "alarm"),
    (&["critical-tag-text", "on-critical"], "wire", "on-alarm"),
    (&["scrim"], "scrim", "scrim"),
    (&["popover-shadow-color"], "cast", "cast"),
    (&["on-good", "on-warning"], "slab-on-solid", "air"),
];

/// The names `css_root` writes as finished values, so that changing the ones they were made
/// from is not enough: both families set them again.
const OLD_COMPOSED: [(&str, &str); 3] = [
    ("ui", "var(--r-font)"),
    ("mono", "var(--r-mono)"),
    (
        "popover-shadow",
        "0 0 0 1px var(--r-slab-ring), 0 24px 60px -12px var(--r-cast)",
    ),
];

/// The CSS of the frame and of the Overview, appended after [`crate::css_root`]: the custom
/// properties on `.app`, what the light changes, the classes `.on-air` and `.on-slab`, and
/// one class for each type role.
///
/// `.app` carries `data-light` ([`Light::code`]), and nothing else changes with the light.
pub fn css_room() -> String {
    let mut css = String::new();
    push_registrations(&mut css);
    push_values(&mut css);
    push_lights(&mut css);
    push_transitions(&mut css);
    push_family(&mut css, "on-slab", |(_, slab, _)| slab);
    push_family(&mut css, "on-air", |(_, _, air)| air);
    for role in ROLES {
        push_role(&mut css, role);
    }
    push_reduced_motion(&mut css);
    css
}

/// The colours that follow the light.
fn air_colors() -> &'static [RoomColor] {
    &COLORS[..AIR_COLORS]
}

/// Registers what fades with the light as a colour. A custom property that is not
/// registered has no middle: it would jump at once.
fn push_registrations(css: &mut String) {
    let grounds = [("air", Light::Day.air()), ("slab", Light::Day.slab())];
    let inks = air_colors().iter().map(|color| (color.name, color.day));
    for (name, day) in grounds.into_iter().chain(inks) {
        let _ = writeln!(
            css,
            "@property --r-{name} {{ syntax: \"<color>\"; inherits: true; initial-value: {}; }}",
            day.to_css()
        );
    }
}

/// Everything that has one value.
fn push_values(css: &mut String) {
    css.push_str(".app {\n");
    for color in &COLORS[AIR_COLORS..] {
        push_var(css, color.name, &color.day.to_css());
    }
    for (name, source) in SLAB_ALIASES {
        if let Some(color) = COLORS.iter().find(|color| color.name == source) {
            push_var(css, name, &color.night.to_css());
        }
    }
    for (name, value) in SIZES {
        push_var(css, &format!("size-{name}"), &px(*value));
    }
    for (name, value) in RADII {
        push_var(css, &format!("radius-{name}"), &px(*value));
    }
    for (name, value) in TIMES {
        push_var(css, &format!("t-{name}"), &format!("{value}ms"));
    }
    for (name, value) in CURVES {
        push_var(css, &format!("ease-{name}"), value);
    }
    push_var(css, "font", CSS_MONA_SANS_STACK);
    push_var(css, "mono", CSS_SPLINE_SANS_MONO_STACK);
    css.push_str("}\n");
}

/// Each light: its two grounds, then the air.
fn push_lights(css: &mut String) {
    for light in Light::ALL {
        let _ = writeln!(css, ".app[data-light=\"{}\"] {{", light.code());
        push_var(css, "air", &light.air().to_css());
        push_var(css, "slab", &light.slab().to_css());
        for color in air_colors() {
            let value = match light {
                Light::Day => color.day,
                Light::Night => color.night,
            };
            push_var(css, color.name, &value.to_css());
        }
        css.push_str("}\n");
    }
}

/// The grounds fade over the whole change of light; the inks turn over in its middle.
fn push_transitions(css: &mut String) {
    let mut parts: Vec<String> = ["air", "slab"]
        .iter()
        .map(|name| format!("--r-{name} var(--r-t-light) ease"))
        .collect();
    parts.extend(air_colors().iter().map(|color| {
        format!(
            "--r-{} var(--r-t-flip) linear calc(var(--r-t-light) / 2)",
            color.name
        )
    }));
    let _ = writeln!(css, ".app {{\n  transition: {};\n}}", parts.join(",\n    "));
}

/// One family of surface: the old names, with the new values.
fn push_family(
    css: &mut String,
    class: &str,
    pick: impl Fn((&'static [&'static str], &'static str, &'static str)) -> &'static str,
) {
    let _ = writeln!(css, ".{class} {{");
    for entry in OLD_NAMES {
        let new = pick(*entry);
        for old in entry.0 {
            let _ = if new == TRANSPARENT {
                writeln!(css, "  --{old}: {TRANSPARENT};")
            } else {
                writeln!(css, "  --{old}: var(--r-{new});")
            };
        }
    }
    for (old, value) in OLD_COMPOSED {
        let _ = writeln!(css, "  --{old}: {value};");
    }
    css.push_str("}\n");
}

/// The class of a type role. It sets the whole face of the text, so that a role inside
/// another one keeps nothing of it.
fn push_role(css: &mut String, role: &Role) {
    let family = if role.mono { "mono" } else { "font" };
    let size = if role.em {
        format!("{}em", role.size)
    } else {
        px(role.size)
    };
    let line = match role.line {
        Some(Line::Ratio(ratio)) => ratio.to_string(),
        Some(Line::Px(pixels)) => px(pixels),
        None => BODY_LINE_RATIO.to_string(),
    };
    let spacing = if role.spacing_em == 0.0 {
        "normal".to_string()
    } else {
        format!("{}em", role.spacing_em)
    };
    let figures = if role.tabular {
        "tabular-nums"
    } else {
        "normal"
    };
    let _ = writeln!(
        css,
        ".f-{} {{ font-family: var(--r-{family}); font-size: {size}; line-height: {line}; \
         font-weight: {}; font-stretch: {}%; letter-spacing: {spacing}; \
         font-variant-numeric: {figures}; }}",
        role.name, role.weight, role.stretch
    );
}

/// Nothing moves when the OS asks for reduced motion: the light changes at once, and only
/// the plain fade keeps its time.
fn push_reduced_motion(css: &mut String) {
    css.push_str("@media (prefers-reduced-motion: reduce) {\n  .app {\n    transition: none;\n");
    for (name, _) in TIMES.iter().filter(|(name, _)| *name != "fade") {
        let _ = writeln!(css, "    --r-t-{name}: 0ms;");
    }
    css.push_str("  }\n}\n");
}

/// Appends `  --r-name: value;`.
fn push_var(css: &mut String, name: &str, value: &str) {
    let _ = writeln!(css, "  --r-{name}: {value};");
}

/// `12.5` to `12.5px`.
fn px(value: f32) -> String {
    format!("{value}px")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::DARK;

    /// The front matter of `DESIGN.md`, without its comments.
    fn front_matter() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../DESIGN.md");
        let text = std::fs::read_to_string(path).expect("DESIGN.md is at the root");
        let front = text
            .split("\n---\n")
            .next()
            .expect("DESIGN.md starts with its front matter");
        front
            .lines()
            .map(|line| line.split(" # ").next().unwrap_or_default().trim_end())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// What stands between `from` and `to` in the front matter.
    fn section(front: &str, from: &str, to: &str) -> String {
        let start = front.find(from).expect("the section is there") + from.len();
        let end = front[start..].find(to).expect("the section ends") + start;
        front[start..end].to_string()
    }

    /// A colour as the front matter writes it.
    fn source(value: Rgba) -> String {
        if value.is_opaque() {
            value.to_css().to_lowercase()
        } else {
            format!("rgb({} {} {} / {})", value.r, value.g, value.b, value.a)
        }
    }

    /// The part of `css` between the braces of the first rule of `selector`.
    fn block<'a>(css: &'a str, selector: &str) -> &'a str {
        let (_, rest) = css
            .split_once(&format!("\n{selector} {{\n"))
            .expect("the rule is written");
        rest.split_once("\n}").expect("the rule is closed").0
    }

    #[test]
    fn the_light_changes_at_its_two_borders() {
        for (before, from, light) in [(371, 372, Light::Day), (1097, 1098, Light::Night)] {
            assert_eq!(Light::at(from), light, "{from}");
            assert_eq!(Light::at(before), light.other(), "{before}");
        }
        assert_eq!(Light::at(0), Light::Night);
        assert_eq!(Light::at(1439), Light::Night);
    }

    #[test]
    fn the_colours_are_those_of_the_design() {
        let front = front_matter();
        let colors = section(&front, "colors: {", "typography:");
        let mut expected = 0;
        let mut check = |name: &str, value: Rgba| {
            let entry = format!(" {name}: \"{}\"", source(value));
            assert!(colors.contains(&entry), "DESIGN.md has not{entry}");
            expected += 1;
        };
        for (light, suffix) in [(Light::Day, ""), (Light::Night, "-night")] {
            check(&format!("air{suffix}"), light.air());
            check(&format!("slab{suffix}"), light.slab());
        }
        for color in COLORS {
            check(color.name, color.day);
            // The sun of the light button has no night value of its own: it is the ink.
            if color.day != color.night && color.name != "sun" {
                check(&format!("{}-night", color.name), color.night);
            }
        }
        assert_eq!(
            expected,
            colors.matches(": \"").count(),
            "a colour is missing"
        );
        let find = |name| {
            COLORS
                .iter()
                .find(|color| color.name == name)
                .expect("the colour is in the list")
        };
        assert_eq!(find("sun").night, find("ink").night);
        assert_eq!(air_colors().last(), Some(find("sun")));
        for (_, source) in SLAB_ALIASES {
            assert!(air_colors().contains(find(source)));
        }
    }

    #[test]
    fn the_roles_the_sizes_and_the_radii_are_those_of_the_design() {
        let front = front_matter();
        let typography = section(&front, "typography:\n", "rounded:");
        let expected: Vec<String> = ROLES
            .iter()
            .map(|role| {
                let family = if role.mono {
                    "Spline Sans Mono"
                } else {
                    "Mona Sans"
                };
                let unit = if role.em { "em" } else { "px" };
                let mut line = format!(
                    "  {}: {{ fontFamily: {family}, fontSize: {}{unit}",
                    role.name, role.size
                );
                match role.line {
                    Some(Line::Ratio(ratio)) => line.push_str(&format!(", lineHeight: {ratio}")),
                    Some(Line::Px(value)) => line.push_str(&format!(", lineHeight: {value}px")),
                    None => {}
                }
                line.push_str(&format!(", fontWeight: {}", role.weight));
                if !role.mono {
                    line.push_str(&format!(", fontStretch: {}%", role.stretch));
                }
                if role.spacing_em != 0.0 {
                    line.push_str(&format!(", letterSpacing: {}em", role.spacing_em));
                }
                if role.tabular {
                    line.push_str(", fontFeature: tnum");
                }
                line + " }"
            })
            .collect();
        let written: Vec<&str> = typography.lines().collect();
        assert_eq!(expected, written);

        let entries = |list: &[(&str, f32)]| {
            list.iter()
                .map(|(name, value)| format!("{name}: {value}px"))
                .collect::<Vec<_>>()
        };
        let read = |text: String| {
            text.split(',')
                .map(|entry| entry.trim().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(entries(RADII), read(section(&front, "rounded: {", "}")));
        assert_eq!(entries(SIZES), read(section(&front, "spacing: {", "}")));
    }

    #[test]
    fn both_families_give_every_old_name_a_value() {
        let css = css_room();
        for class in [".on-slab", ".on-air"] {
            let block = block(&css, class);
            for token in DARK.tokens() {
                let start = format!("  --{}: ", token.css_name);
                let lines = block.lines().filter(|line| line.starts_with(&start));
                assert_eq!(lines.count(), 1, "{class} {}", token.css_name);
            }
            for name in ["ui", "mono", "popover-shadow"] {
                assert!(block.contains(&format!("  --{name}: ")), "{class} {name}");
            }
            assert_eq!(block.lines().count(), 47, "{class}");
        }
    }

    #[test]
    fn every_name_used_is_a_name_written() {
        let css = css_room();
        for used in css.split("var(").skip(1) {
            let name = used.split(')').next().unwrap_or_default();
            assert!(
                css.contains(&format!("  {name}: ")),
                "{name} is used and never set"
            );
        }
    }

    #[test]
    fn the_light_fades_the_air_and_nothing_moves_when_asked() {
        let css = css_room();
        assert_eq!(css.matches("@property ").count(), 2 + AIR_COLORS);
        assert!(css.starts_with(
            "@property --r-air { syntax: \"<color>\"; inherits: true; initial-value: #E8EBEA; }\n"
        ));
        let night = block(&css, ".app[data-light=\"night\"]");
        assert!(night.starts_with("  --r-air: #0F181D;\n  --r-slab: #091115;\n"));
        assert!(night.contains("  --r-ink: #EEF2F1;"));
        assert!(css.contains("--r-t-light: 260ms;"));
        assert!(css.contains("--r-air var(--r-t-light) ease"));
        assert!(css.contains("--r-ink var(--r-t-flip) linear calc(var(--r-t-light) / 2)"));
        let (_, reduced) = css
            .split_once("@media (prefers-reduced-motion: reduce)")
            .expect("the reduced motion rule");
        assert!(reduced.contains("transition: none;"));
        assert_eq!(reduced.matches(": 0ms;").count(), TIMES.len() - 1);
        assert!(!reduced.contains("fade"));
    }

    #[test]
    fn a_role_class_sets_the_whole_face() {
        let css = css_room();
        assert!(css.contains(
            ".f-numeral-strip { font-family: var(--r-font); font-size: 20px; line-height: 20px; \
             font-weight: 300; font-stretch: 92%; letter-spacing: -0.02em; \
             font-variant-numeric: tabular-nums; }\n"
        ));
        assert!(css.contains(
            ".f-mono-inline { font-family: var(--r-mono); font-size: 0.93em; line-height: 1.4; \
             font-weight: 500; font-stretch: 100%; letter-spacing: normal; \
             font-variant-numeric: normal; }\n"
        ));
        assert_eq!(css.matches("\n.f-").count(), ROLES.len());
    }
}
