//! The road of a scale-up of the object open in the detail, without drawing: what the host
//! said of it.
//!
//! The UI asks for nothing: opening the detail of an autoscaler, of a workload or of a Pod that
//! waits for room makes the host follow the road ([`kd_api::scaling`]) and send
//! [`Event::ScalingUpdated`], again each time it reads it again. [`apply`] keeps the last one.
//! The Why tab draws it.

use kd_api::scaling::{BlockGravity, Scaling, ScalingState};
use kd_api::{Event, ObjectKey};

/// What the host said of the road of a scale-up.
#[derive(Debug, Clone, PartialEq)]
pub struct ScalingData {
    /// The object it starts from.
    pub object: ObjectKey,
    /// Where the reading stands.
    pub state: ScalingState,
}

/// Keeps the road of `event` ([`Event::ScalingUpdated`]).
pub fn apply(data: &mut Option<ScalingData>, event: Event) {
    if let Event::ScalingUpdated { object, state } = event {
        *data = Some(ScalingData { object, state });
    }
}

/// What the host said of the road of `object`, if anything.
pub fn said<'d>(data: &'d Option<ScalingData>, object: &ObjectKey) -> Option<&'d ScalingState> {
    data.as_ref()
        .filter(|data| data.object == *object)
        .map(|data| &data.state)
}

/// The road of `object`, once read.
pub fn read_of<'d>(data: &'d Option<ScalingData>, object: &ObjectKey) -> Option<&'d Scaling> {
    match said(data, object)? {
        ScalingState::Read { scaling } => Some(scaling),
        _ => None,
    }
}

/// Where the road of `object` stands: being read until the host says more.
pub fn state_of<'d>(data: &'d Option<ScalingData>, object: &ObjectKey) -> &'d ScalingState {
    said(data, object).unwrap_or(&ScalingState::Reading)
}

/// Whether something broken certainly stops the scale-up of `object`: the red dot of its Why
/// tab. A limit that was asked for, a pause or a lead is no failure (rule A3).
pub fn fails(data: &Option<ScalingData>, object: &ObjectKey) -> bool {
    let cause = read_of(data, object).and_then(Scaling::cause);
    cause.is_some_and(|cause| cause.certain && cause.gravity == BlockGravity::Broken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::scaling as fixture;

    #[test]
    fn only_what_is_broken_and_proven_is_a_failure() {
        let mut data = None;
        let full = fixture::no_room();
        let object = full.start.clone();
        assert_eq!(state_of(&data, &object), &ScalingState::Reading);
        assert!(!fails(&data, &object));
        let mut show = |scaling: Scaling| {
            let object = scaling.start.clone();
            let state = fixture::read(scaling);
            let event = Event::ScalingUpdated { object, state };
            apply(&mut data, event);
            data.clone()
        };
        let data = show(full.clone());
        assert!(fails(&data, &object));
        assert!(read_of(&data, &fixture::at_maximum().start).is_none());
        let mut lead = full;
        lead.blocks[0].certain = false;
        assert!(!fails(&show(lead), &object));
        let limit = fixture::at_maximum();
        assert!(!fails(&show(limit.clone()), &limit.start));
        let fine = fixture::enough();
        assert!(!fails(&show(fine.clone()), &fine.start));
    }
}
