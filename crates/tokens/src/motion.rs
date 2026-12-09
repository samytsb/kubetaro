//! The four movements of the design, all cut when the OS "reduce motion" setting is
//! on.
//!
//! 1. Chain reveal: each node starts 60 ms after the previous one and fades and
//!    slides in over 180 ms, ease-out, once per new conclusion.
//! 2. Panel opening (chain drawer, context picker, detail): 160 ms.
//! 3. Charts: no entry animation.
//! 4. Status change: a 600 ms wash on the row, only up to 20 changes per second.
//!
//! The UI never writes a duration literal: it uses these constants, or the CSS
//! custom properties of [`crate::css_root`], which zeroes them under
//! `prefers-reduced-motion: reduce` (the rule of [`duration`]).

use std::time::Duration;

/// Delay between two chain nodes appearing.
pub const CHAIN_STAGGER: Duration = Duration::from_millis(60);
/// Duration of one chain node's reveal.
pub const CHAIN_REVEAL: Duration = Duration::from_millis(180);
/// Duration of a panel opening or closing.
pub const PANEL_OPEN: Duration = Duration::from_millis(160);
/// Duration of the status-change wash.
pub const STATUS_WASH: Duration = Duration::from_millis(600);
/// Duration of a chart entry animation: none.
pub const CHART_ENTRY: Duration = Duration::ZERO;
/// Duration of a hover or press feedback (120 to 180 ms on color, opacity
/// and transform), so that the mouse feels smooth but never late.
pub const HOVER: Duration = Duration::from_millis(140);

/// Above this many row changes per second, no row is washed or highlighted.
pub const WASH_MAX_CHANGES_PER_SECOND: u32 = 20;

/// One of the movements of the design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Movement {
    /// Delay between two chain nodes.
    ChainStagger,
    /// Reveal of one chain node.
    ChainReveal,
    /// Panel opening or closing.
    PanelOpen,
    /// Status-change wash on a row.
    StatusWash,
    /// Chart entry (always zero).
    ChartEntry,
    /// Hover and press feedback of anything clickable, chart tooltips included.
    Hover,
}

impl Movement {
    /// Every movement.
    pub const ALL: [Movement; 6] = [
        Movement::ChainStagger,
        Movement::ChainReveal,
        Movement::PanelOpen,
        Movement::StatusWash,
        Movement::ChartEntry,
        Movement::Hover,
    ];

    /// The nominal duration, ignoring "reduce motion".
    pub fn nominal(self) -> Duration {
        match self {
            Movement::ChainStagger => CHAIN_STAGGER,
            Movement::ChainReveal => CHAIN_REVEAL,
            Movement::PanelOpen => PANEL_OPEN,
            Movement::StatusWash => STATUS_WASH,
            Movement::ChartEntry => CHART_ENTRY,
            Movement::Hover => HOVER,
        }
    }
}

/// The duration to use for a movement: zero when "reduce motion" is on.
pub fn duration(movement: Movement, reduce_motion: bool) -> Duration {
    if reduce_motion {
        Duration::ZERO
    } else {
        movement.nominal()
    }
}

/// True when status changes may be washed at this rate of changes per second.
pub fn status_wash_allowed(changes_per_second: u32, reduce_motion: bool) -> bool {
    !reduce_motion && changes_per_second <= WASH_MAX_CHANGES_PER_SECOND
}

/// An easing curve of the movements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Easing {
    /// Ease-out cubic: `1 - (1 - t)^3`.
    EaseOut,
    /// Constant speed.
    Linear,
}

impl Easing {
    /// The CSS timing function of the same curve.
    pub fn css(self) -> &'static str {
        match self {
            Easing::EaseOut => "cubic-bezier(0.33, 1, 0.68, 1)",
            Easing::Linear => "linear",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ds13_durations() {
        assert_eq!(CHAIN_STAGGER.as_millis(), 60);
        assert_eq!(CHAIN_REVEAL.as_millis(), 180);
        assert_eq!(PANEL_OPEN.as_millis(), 160);
        assert_eq!(STATUS_WASH.as_millis(), 600);
        assert_eq!(CHART_ENTRY, Duration::ZERO);
        assert_eq!(WASH_MAX_CHANGES_PER_SECOND, 20);
    }

    #[test]
    fn reduce_motion_cuts_every_movement() {
        for movement in Movement::ALL {
            assert_eq!(duration(movement, true), Duration::ZERO, "{movement:?}");
        }
        assert!(!status_wash_allowed(1, true));
    }

    #[test]
    fn wash_threshold() {
        assert!(status_wash_allowed(20, false));
        assert!(!status_wash_allowed(21, false));
    }
}
