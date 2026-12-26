//! The rules to start from ("New rule…" of the page "Compliance", X18), written by us and part
//! of the app: nothing is downloaded. Each one only observes.

use kd_api::compliance::PolicyFamily;
use kd_api::resources::KindList;

/// The text of the model `id` in `family`. For Gatekeeper it is the model of the rule until the
/// cluster serves the kind it makes, then the rule itself. `None`: there is no such model.
pub fn text(id: &str, family: PolicyFamily, kinds: &KindList) -> Option<&'static str> {
    let starter = kd_core::compliance::starters(family).find(|starter| starter.id == id)?;
    match starter.rule {
        Some(rule) if starter.is_ready(kinds) => Some(rule),
        _ => Some(starter.yaml),
    }
}

/// Whether the rule of the model `id` can be created as it is: always for Kyverno; for
/// Gatekeeper, once the cluster serves the kind its model makes.
pub fn is_ready(id: &str, family: PolicyFamily, kinds: &KindList) -> bool {
    kd_core::compliance::starters(family)
        .find(|starter| starter.id == id)
        .is_none_or(|starter| starter.is_ready(kinds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;
    use kd_api::compliance::GATEKEEPER_GROUP;
    use kd_api::resources::{KindCategory, ResourceId, ResourceKind};

    #[test]
    fn a_rule_of_gatekeeper_waits_for_the_kind_its_model_makes() {
        let none = KindList::default();
        let model = text("labels", PolicyFamily::Gatekeeper, &none).expect("the model");
        assert!(model.contains("kind: ConstraintTemplate"));
        assert!(!is_ready("labels", PolicyFamily::Gatekeeper, &none));
        let mut served = KindList::default();
        let id = ResourceId::of(GATEKEEPER_GROUP, "requiredlabels");
        served.kinds.push(ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: "RequiredLabels".to_string(),
            group: GATEKEEPER_GROUP.to_string(),
            version: "v1beta1".to_string(),
            plural: "requiredlabels".to_string(),
            namespaced: false,
            can_list: true,
            can_watch: true,
            category: KindCategory::Custom,
            dedicated_page: false,
        });
        let rule = text("labels", PolicyFamily::Gatekeeper, &served).expect("the rule");
        assert!(rule.contains("kind: RequiredLabels") && !rule.contains("ConstraintTemplate"));
        assert!(is_ready("labels", PolicyFamily::Gatekeeper, &served));
    }

    #[test]
    fn a_rule_of_kyverno_is_one_object_that_observes() {
        let none = KindList::default();
        for (family, observes) in [
            (PolicyFamily::Kyverno, "[Audit]"),
            (PolicyFamily::KyvernoOld, "Audit"),
        ] {
            let rule = text("labels", family, &none).expect("a model");
            assert!(rule.contains(observes), "{rule}");
            assert!(is_ready("labels", family, &none));
        }
        assert!(text("", PolicyFamily::Kyverno, &none).is_none());
    }
}
