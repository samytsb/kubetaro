//! The road of a scale-up of the object open in the detail, without drawing: what the host
//! said of it.
//!
//! The UI asks for nothing: opening the detail of an autoscaler, of a workload or of a Pod that
//! waits for room makes the host follow the road ([`kd_api::scaling`]) and send
//! [`Event::ScalingUpdated`], again each time it reads it again. [`apply`] keeps the last one.
//! The Why tab draws it.

use kd_api::scaling::{Scaling, ScalingState};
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
