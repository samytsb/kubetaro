//! What the charts of the Overview share: what is pointed at, what is pinned, and the chart
//! shown as a table (O4 of `docs/behaviour.md`).
//!
//! One state for all of them, so that they never disagree: whoever draws reads
//! [`MarksUi::shown`] and nothing else. Pointing is temporary, a pin stays until it is
//! released. Nothing here sends anything to the cluster.

use std::sync::Arc;

use kd_api::UnixMillis;
use kd_api::fleet::{PodTrouble, Seat};
use kd_api::issues::IssueId;

use super::Stop;

/// What a chart points at. Every field `None`: nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mark {
    /// The start of a period of the lead chart.
    pub moment: Option<UnixMillis>,
    /// A status.
    pub trouble: Option<PodTrouble>,
    /// A namespace, by name: its index changes with the snapshots.
    pub namespace: Option<Arc<str>>,
    /// A Node, by its seat in the cabinets.
    pub seat: Option<Seat>,
    /// An issue.
    pub issue: Option<IssueId>,
}

impl Mark {
    /// Nothing is marked.
    pub fn is_empty(&self) -> bool {
        *self == Mark::default()
    }
}

/// What a pin did ([`MarksUi::pin`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pinned {
    /// It is pinned now.
    New,
    /// It was pinned already: a second click opens it. A moment has no list: nothing.
    Again,
}

/// What is marked, and the chart shown as a table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarksUi {
    /// What is pointed at now.
    pub point: Mark,
    /// What is pinned.
    pub pin: Mark,
    /// The chart shown as a table.
    pub table: Option<Stop>,
    /// The epoch the seats of `point` and `pin` belong to.
    pub epoch: u32,
}

impl MarksUi {
    /// What every chart shows as marked: field by field, what is pointed at, else what is
    /// pinned.
    pub fn shown(&self) -> Mark {
        let (point, pin) = (&self.point, &self.pin);
        Mark {
            moment: point.moment.or(pin.moment),
            trouble: point.trouble.or(pin.trouble),
            namespace: point.namespace.clone().or_else(|| pin.namespace.clone()),
            seat: point.seat.or(pin.seat),
            issue: point.issue.clone().or_else(|| pin.issue.clone()),
        }
    }

    /// Points at `mark`. Returns whether something changed: `false` asks for no render.
    pub fn point(&mut self, mark: Mark) -> bool {
        if self.point == mark {
            return false;
        }
        self.point = mark;
        true
    }

    /// Nothing is pointed at any more. Returns whether something changed.
    pub fn clear(&mut self) -> bool {
        self.point(Mark::default())
    }

    /// Pins `mark` in place of what was pinned.
    pub fn pin(&mut self, mark: Mark) -> Pinned {
        if self.pin == mark {
            return Pinned::Again;
        }
        self.pin = mark;
        Pinned::New
    }

    /// Gives back one step: the table, then the pin, then the point. Returns whether there
    /// was one to give back.
    pub fn release(&mut self) -> bool {
        if self.table.take().is_some() {
            return true;
        }
        if !self.pin.is_empty() {
            self.pin = Mark::default();
            return true;
        }
        self.clear()
    }

    /// The snapshot of the frame has this epoch: in another one the seats are new, so those
    /// of the old one are forgotten. Moments, statuses, namespaces and issues stay.
    pub fn follow(&mut self, epoch: u32) {
        if self.epoch == epoch {
            return;
        }
        self.epoch = epoch;
        self.point.seat = None;
        self.pin.seat = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn namespace(name: &str) -> Mark {
        Mark {
            namespace: Some(name.into()),
            ..Mark::default()
        }
    }

    #[test]
    fn the_point_is_shown_over_the_pin_field_by_field() {
        let mut marks = MarksUi::default();
        assert_eq!(marks.pin(namespace("checkout")), Pinned::New);
        let at_seat = Mark {
            seat: Some(3),
            ..Mark::default()
        };
        assert!(marks.point(at_seat.clone()));
        assert!(!marks.point(at_seat), "the same point asks for no render");
        let shown = marks.shown();
        assert_eq!(shown.namespace.as_deref(), Some("checkout"));
        assert_eq!(shown.seat, Some(3));
    }

    #[test]
    fn a_second_pin_says_so_and_escape_gives_back_one_step_at_a_time() {
        let mut marks = MarksUi {
            table: Some(Stop::Lead),
            ..MarksUi::default()
        };
        assert_eq!(marks.pin(namespace("api")), Pinned::New);
        assert_eq!(marks.pin(namespace("api")), Pinned::Again);
        marks.point(namespace("cron"));
        assert!(marks.release() && marks.table.is_none());
        assert!(marks.release() && marks.pin.is_empty());
        assert!(marks.release() && marks.point.is_empty());
        assert!(!marks.release());
    }

    #[test]
    fn a_new_epoch_drops_the_seats_and_nothing_else() {
        let mut marks = MarksUi {
            epoch: 4,
            ..MarksUi::default()
        };
        marks.pin(Mark {
            moment: Some(1_000),
            seat: Some(2),
            ..Mark::default()
        });
        marks.follow(4);
        assert_eq!(marks.pin.seat, Some(2));
        marks.follow(5);
        assert_eq!((marks.pin.moment, marks.pin.seat), (Some(1_000), None));
    }
}
