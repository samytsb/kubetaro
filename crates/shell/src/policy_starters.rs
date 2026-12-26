//! What [`crate::policy_models`] says of the models of `kd_core::compliance`.

use kd_api::compliance::PolicyFamily;
use kd_api::resources::KindList;
use kd_core::compliance::starters;

pub(crate) fn text(id: &str, family: PolicyFamily, kinds: &KindList) -> Option<&'static str> {
    let starter = starters(family).find(|starter| starter.id == id)?;
    match starter.rule {
        Some(rule) if starter.is_ready(kinds) => Some(rule),
        _ => Some(starter.yaml),
    }
}

pub(crate) fn is_ready(id: &str, family: PolicyFamily, kinds: &KindList) -> bool {
    starters(family)
        .find(|starter| starter.id == id)
        .is_none_or(|starter| starter.is_ready(kinds))
}
