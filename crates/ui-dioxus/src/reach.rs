//! The way of a request to the Service, or from the Ingress, open in the detail, without
//! drawing: what the host said of it.
//!
//! The UI asks for nothing: opening the detail of a Service or of an Ingress makes the host
//! follow the way ([`kd_api::reach`]) and send [`Event::ReachUpdated`], again each time it
//! reads it again. [`apply`] keeps the last one. Before it comes the way is being read
//! ([`state_of`]). The Why tab draws it ([`crate::why_chain::reach_chain`]).

use kd_api::reach::ReachState;
use kd_api::{Event, ObjectKey};

/// What the host said of the way of a request.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachData {
    /// The Service or the Ingress it starts from.
    pub object: ObjectKey,
    /// Where the reading stands.
    pub state: ReachState,
}

/// Keeps the way of `event` ([`Event::ReachUpdated`]).
pub fn apply(data: &mut Option<ReachData>, event: Event) {
    if let Event::ReachUpdated { object, state } = event {
        *data = Some(ReachData { object, state });
    }
}

/// Where the way of `object` stands: being read until the host says more.
pub fn state_of<'d>(data: &'d Option<ReachData>, object: &ObjectKey) -> &'d ReachState {
    data.as_ref()
        .filter(|data| data.object == *object)
        .map_or(&ReachState::Reading, |data| &data.state)
}

/// Whether a request to or from `object` certainly meets a problem: the red dot of its Why
/// tab.
pub fn fails(data: &Option<ReachData>, object: &ObjectKey) -> bool {
    matches!(state_of(data, object), ReachState::Read { reach } if reach.fails())
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;
    use kd_api::reach::services;

    use super::*;

    #[test]
    fn the_way_of_another_object_is_never_shown() {
        let web = ObjectKey::namespaced(Kind::Resource(services()), "shop", "web");
        let api = ObjectKey::namespaced(Kind::Resource(services()), "shop", "api");
        let mut data = None;
        assert_eq!(state_of(&data, &web), &ReachState::Reading);
        apply(
            &mut data,
            Event::ReachUpdated {
                object: web.clone(),
                state: ReachState::Gone,
            },
        );
        assert_eq!(state_of(&data, &web), &ReachState::Gone);
        assert_eq!(state_of(&data, &api), &ReachState::Reading);
        assert!(!fails(&data, &web));
    }
}
