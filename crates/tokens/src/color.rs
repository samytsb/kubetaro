//! Colors and the WCAG contrast computation.
//!
//! [`Rgba`] stores 8-bit sRGB channels and a floating alpha, exactly like CSS values
//! (`#0F0F11`, `rgba(255,255,255,.08)`), so that the CSS generated for the Dioxus UI is
//! byte-for-byte the source value.

/// An sRGB color with an alpha between 0.0 (transparent) and 1.0 (opaque).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    /// Red channel, 0 to 255.
    pub r: u8,
    /// Green channel, 0 to 255.
    pub g: u8,
    /// Blue channel, 0 to 255.
    pub b: u8,
    /// Opacity, 0.0 to 1.0.
    pub a: f32,
}

impl Rgba {
    /// An opaque color from a `0xRRGGBB` literal, e.g. `Rgba::hex(0x0F0F11)`.
    pub const fn hex(rgb: u32) -> Self {
        Self::hex_alpha(rgb, 1.0)
    }

    /// A translucent color from a `0xRRGGBB` literal and an alpha, e.g.
    /// `Rgba::hex_alpha(0xFFFFFF, 0.08)` for CSS `rgba(255,255,255,.08)`.
    pub const fn hex_alpha(rgb: u32, alpha: f32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xFF) as u8,
            g: ((rgb >> 8) & 0xFF) as u8,
            b: (rgb & 0xFF) as u8,
            a: alpha,
        }
    }

    /// True when the color has no transparency.
    pub fn is_opaque(self) -> bool {
        self.a >= 1.0
    }

    /// The CSS form: `#RRGGBB` when opaque, `rgba(r, g, b, a)` otherwise.
    pub fn to_css(self) -> String {
        if self.is_opaque() {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("rgba({}, {}, {}, {})", self.r, self.g, self.b, self.a)
        }
    }

    /// The opaque color seen when `self` is painted over an opaque `background`
    /// (source-over compositing in sRGB, like browsers do).
    pub fn over(self, background: Rgba) -> Rgba {
        let alpha = self.a.clamp(0.0, 1.0);
        let mix = |front: u8, back: u8| -> u8 {
            let value = f32::from(front) * alpha + f32::from(back) * (1.0 - alpha);
            value.round().clamp(0.0, 255.0) as u8
        };
        Rgba {
            r: mix(self.r, background.r),
            g: mix(self.g, background.g),
            b: mix(self.b, background.b),
            a: 1.0,
        }
    }

    /// WCAG 2.x relative luminance, from 0.0 (black) to 1.0 (white).
    /// The alpha is ignored: composite with [`Rgba::over`] first.
    pub fn relative_luminance(self) -> f64 {
        0.2126 * linear_channel(self.r)
            + 0.7152 * linear_channel(self.g)
            + 0.0722 * linear_channel(self.b)
    }
}

/// Converts one 8-bit sRGB channel to linear light (WCAG 2.x formula).
fn linear_channel(channel: u8) -> f64 {
    let value = f64::from(channel) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 2.x contrast ratio between a foreground and a background, from 1.0 to 21.0.
///
/// A translucent foreground is first composited over the background. The background
/// is treated as opaque: composite a translucent background over its own surface
/// with [`Rgba::over`] before calling this function.
pub fn contrast_ratio(foreground: Rgba, background: Rgba) -> f64 {
    let background = Rgba {
        a: 1.0,
        ..background
    };
    let foreground = foreground.over(background);
    let first = foreground.relative_luminance();
    let second = background.relative_luminance();
    let (lighter, darker) = if first >= second {
        (first, second)
    } else {
        (second, first)
    };
    (lighter + 0.05) / (darker + 0.05)
}

/// WCAG AA minimum for body text (1.4.3).
pub const MIN_TEXT_CONTRAST: f64 = 4.5;

/// WCAG AA minimum for graphical objects and focus indicators (1.4.11).
pub const MIN_GRAPHIC_CONTRAST: f64 = 3.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_splits_channels() {
        let color = Rgba::hex(0x0F1115);
        assert_eq!((color.r, color.g, color.b), (0x0F, 0x11, 0x15));
        assert!(color.is_opaque());
    }

    #[test]
    fn css_form_keeps_the_source_value() {
        assert_eq!(Rgba::hex(0x0a0a0b).to_css(), "#0A0A0B");
        assert_eq!(
            Rgba::hex_alpha(0xFFFFFF, 0.08).to_css(),
            "rgba(255, 255, 255, 0.08)"
        );
    }

    #[test]
    fn black_on_white_is_21() {
        let ratio = contrast_ratio(Rgba::hex(0x000000), Rgba::hex(0xFFFFFF));
        assert!((ratio - 21.0).abs() < 1e-9);
    }

    #[test]
    fn contrast_is_symmetric() {
        let a = Rgba::hex(0x7E7E88);
        let b = Rgba::hex(0x151518);
        assert!((contrast_ratio(a, b) - contrast_ratio(b, a)).abs() < 1e-12);
    }

    #[test]
    fn translucent_foreground_is_composited() {
        let half_white = Rgba::hex_alpha(0xFFFFFF, 0.5);
        let composited = half_white.over(Rgba::hex(0x000000));
        assert_eq!((composited.r, composited.g, composited.b), (128, 128, 128));
        let ratio = contrast_ratio(half_white, Rgba::hex(0x000000));
        assert!((ratio - contrast_ratio(composited, Rgba::hex(0x000000))).abs() < 1e-12);
    }

    #[test]
    fn plan_figure_light_warning_on_white() {
        // The warning color is about 1.83:1 on white.
        let ratio = contrast_ratio(Rgba::hex(0xFAB219), Rgba::hex(0xFFFFFF));
        assert!((ratio - 1.83).abs() < 0.01, "got {ratio}");
    }
}
