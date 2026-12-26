//! The rules to start from, written by us: nothing is downloaded. Each one only observes, so that
//! creating it refuses nothing; the page changes its mode afterwards.
//!
//! A rule of Gatekeeper is two objects, and the second one is of a kind the first one makes: the
//! model goes first, and the rule once the cluster serves its kind.

use kd_api::compliance::{GATEKEEPER_GROUP, PolicyFamily};
use kd_api::resources::KindList;

/// A rule to start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Starter {
    /// What it is about: the same in every family.
    pub id: &'static str,
    /// The family it is written in.
    pub family: PolicyFamily,
    /// The Kubernetes kind a model of Gatekeeper makes, for the model and for its rule.
    pub makes: Option<&'static str>,
    /// Its text.
    pub yaml: &'static str,
    /// The text of the rule of the kind it makes, for Gatekeeper.
    pub rule: Option<&'static str>,
}

/// What the rules are about.
pub const STARTERS: [&str; 5] = [
    "labels",
    "image_tag",
    "requests",
    "privileged",
    "registries",
];

macro_rules! starters {
    ($($id:literal: $file:literal, $kind:literal;)*) => {
        [$(
            Starter {
                id: $id,
                family: PolicyFamily::Kyverno,
                makes: None,
                yaml: include_str!(concat!("starters/kyverno/", $file, ".yaml")),
                rule: None,
            },
            Starter {
                id: $id,
                family: PolicyFamily::KyvernoOld,
                makes: None,
                yaml: include_str!(concat!("starters/kyverno-old/", $file, ".yaml")),
                rule: None,
            },
            Starter {
                id: $id,
                family: PolicyFamily::Gatekeeper,
                makes: Some($kind),
                yaml: include_str!(concat!("starters/gatekeeper/", $file, ".template.yaml")),
                rule: Some(include_str!(concat!("starters/gatekeeper/", $file, ".yaml"))),
            },
        )*]
    };
}

const ALL: [Starter; 15] = starters! {
    "labels": "labels", "RequiredLabels";
    "image_tag": "image-tag", "PinnedImageTags";
    "requests": "requests", "ContainerRequests";
    "privileged": "privileged", "NoPrivilegedContainers";
    "registries": "registries", "AllowedRegistries";
};

/// The rules to start from in `family`.
pub fn starters(family: PolicyFamily) -> impl Iterator<Item = &'static Starter> {
    ALL.iter().filter(move |starter| starter.family == family)
}

impl Starter {
    /// Whether the cluster serves the kind its model makes: the rule can be created.
    pub fn is_ready(&self, kinds: &KindList) -> bool {
        self.makes.is_none_or(|kind| {
            kinds
                .kinds
                .iter()
                .any(|own| own.group == GATEKEEPER_GROUP && own.name == kind)
        })
    }
}
