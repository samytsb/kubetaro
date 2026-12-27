//! Status conditions shared by Pods and ESO objects.

use kd_api::UnixMillis;
use serde::{Deserialize, Serialize};

use super::interner::Sym;
use super::text::RawMessage;

/// The `status` of a condition. Unknown values are kept in `Other`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ConditionStatus {
    /// `True`.
    True,
    /// `False`.
    False,
    /// `Unknown`.
    #[default]
    Unknown,
    /// Any other value.
    #[serde(untagged)]
    Other(Sym),
}

/// One status condition (`type`, `status`, `reason`, `message`, `lastTransitionTime`).
///
/// Decoders set `message: None` for a `True` condition, which has nothing to explain, except on
/// a Pod for the types where `True` is the bad state ([`kd_api::detail::true_is_bad`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Condition {
    /// The condition `type` (`Ready`, `Initialized`, `ContainersReady`).
    pub condition_type: Sym,
    /// The condition `status`.
    pub status: ConditionStatus,
    /// The condition `reason`.
    pub reason: Option<Sym>,
    /// The condition `message`, sanitized; `None` for a good `True`.
    pub message: Option<RawMessage>,
    /// `lastTransitionTime`.
    pub last_transition_at: Option<UnixMillis>,
}

impl Condition {
    /// Whether this condition has type `condition_type` and status `True`.
    pub fn is_true(&self, condition_type: &str) -> bool {
        self.condition_type.as_str() == condition_type && self.status == ConditionStatus::True
    }
}

/// Finds the condition of a type in a list.
pub fn find_condition<'a>(
    conditions: &'a [Condition],
    condition_type: &str,
) -> Option<&'a Condition> {
    conditions
        .iter()
        .find(|condition| condition.condition_type.as_str() == condition_type)
}
