//! The road of a scale-up of the object open in the detail, without drawing: what the host
//! said of it.
//!
//! The UI asks for nothing: opening the detail of an autoscaler, of a workload or of a Pod that
//! waits for room makes the host follow the road ([`kd_api::scaling`]) and send
//! [`Event::ScalingUpdated`], again each time it reads it again. [`apply`] keeps the last one.
//! The Why tab draws it.

use kd_api::scaling::{BlockGravity, BlockKind, Scaling, ScalingBlock, ScalingState};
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

/// Whether something certainly stops the scale-up of `object`: it has an incident report (rule
/// Y1). A limit that was asked for, a pause or a lead does not count (rule A3).
pub fn stops(data: &Option<ScalingData>, object: &ObjectKey) -> bool {
    let cause = read_of(data, object).and_then(Scaling::cause);
    cause.is_some_and(|cause| cause.was_proven() && cause.gravity == BlockGravity::Broken)
}

/// Whether what stops it is a failure ([`is_failure`]): the red dot of its Why tab.
pub fn fails(data: &Option<ScalingData>, object: &ObjectKey) -> bool {
    read_of(data, object).is_some_and(|scaling| {
        let cause = scaling.cause();
        cause.is_some_and(|cause| is_failure(scaling, cause))
    })
}

/// Whether `block`, on the road `scaling`, is broken and proven, or was when it was read. Pods
/// that wait for room on the Nodes only need attention while others of their workload are ready,
/// as in "Problèmes" (rule A5).
pub fn is_failure(scaling: &Scaling, block: &ScalingBlock) -> bool {
    let has_none =
        (scaling.target.as_ref()).is_some_and(|target| target.wanted > 0 && target.ready == 0);
    block.was_proven()
        && block.gravity == BlockGravity::Broken
        && (has_none || !matches!(block.what, BlockKind::NoRoom { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::scaling as fixture;

    #[test]
    fn only_what_is_broken_and_proven_is_a_failure() {
        let mut data = None;
        let broken = fixture::keda_fails();
        let object = broken.start.clone();
        assert_eq!(state_of(&data, &object), &ScalingState::Reading);
        assert!(!fails(&data, &object));
        let mut show = |scaling: Scaling| {
            let object = scaling.start.clone();
            let state = fixture::read(scaling);
            let event = Event::ScalingUpdated { object, state };
            apply(&mut data, event);
            data.clone()
        };
        let data = show(broken.clone());
        assert!(fails(&data, &object));
        assert!(read_of(&data, &fixture::at_maximum().start).is_none());
        let mut lead = broken;
        lead.blocks[0].certain = false;
        assert!(!fails(&show(lead), &object));
        let limit = fixture::at_maximum();
        assert!(!fails(&show(limit.clone()), &limit.start));
        // No room on the Nodes stops the scale-up, and is no failure.
        let full = fixture::no_room();
        let data = show(full.clone());
        assert!(!fails(&data, &full.start) && stops(&data, &full.start));
        // The same while its Pods are only known by an old list.
        let mut old = full;
        old.blocks[0].certain = false;
        assert!(stops(&show(old.clone()), &old.start));
        let fine = fixture::enough();
        assert!(!fails(&show(fine.clone()), &fine.start));
    }
}
