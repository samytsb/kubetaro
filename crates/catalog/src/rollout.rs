//! The texts of the versions of a Deployment and of its rollback: the "Versions" section of
//! its detail, and the popup. [`crate::operate::texts`] picks the ones the popup shares
//! with the other requests.

/// The keys, each with its English text.
pub mod keys {
    /// "Roll back…": the button of a Deployment (the action bar, the menu of a row, the
    /// palette): to the version before.
    pub const ACTION: &str = "rollout.action";
    /// "Roll back to this version…": the button of one version.
    pub const TO_VERSION: &str = "rollout.to_version";
    /// "Roll back to version {revision}…": what that button is to a screen reader.
    pub const TO_REVISION: &str = "rollout.to_revision";

    /// "Roll back {kind} {name}": the title of the popup.
    pub const TITLE: &str = "rollout.title";
    /// "Roll back": its action button.
    pub const SUBMIT: &str = "rollout.submit";
    /// What a rollback does.
    pub const EFFECT: &str = "rollout.effect";
    /// "Rollback requested: {kind} {name}": the toast.
    pub const APPLIED: &str = "rollout.applied";
    /// "Reading the versions…": the section and the popup before the ReplicaSets are read.
    pub const READING: &str = "rollout.reading";

    /// "Versions": the title of the section.
    pub const VERSIONS: &str = "rollout.versions";
    /// "Version": the versions in the recap ("4 → 2").
    pub const VERSION: &str = "rollout.version";
    /// "Images": the ones of the version, in the recap.
    pub const IMAGES: &str = "rollout.images";
    /// "current": the version the Deployment runs.
    pub const CURRENT: &str = "rollout.current";
    /// "{ready}/{count} Pods" (counted): the Pods of a version.
    pub const PODS: &str = "rollout.pods";
    /// "no Pods".
    pub const NO_PODS: &str = "rollout.no_pods";
    /// "{count} changes" (counted): opens what a rollback to the version changes.
    pub const CHANGES: &str = "rollout.changes";
    /// "What a rollback to version {revision} changes": the title of those changes.
    pub const COMPARED: &str = "rollout.compared";
    /// "{count} older versions are not shown" (counted).
    pub const MORE: &str = "rollout.more";
    /// "No version is kept".
    pub const NONE: &str = "rollout.none";
    /// "The versions cannot be read".
    pub const FAILED: &str = "rollout.failed";
    /// "Its rollout is paused: …" (`{name}`): why no version can be put back.
    pub const PAUSED: &str = "rollout.paused";
    /// "Argo CD manages this Deployment (Application {application}): …".
    pub const ARGO: &str = "rollout.argo";
    /// The same, when the Application is not known.
    pub const ARGO_UNNAMED: &str = "rollout.argo_unnamed";
}

/// Every key of these texts (the counted ones without `.one` and `.other`).
pub const ALL_KEYS: &[&str] = &[
    keys::ACTION,
    keys::TO_VERSION,
    keys::TO_REVISION,
    keys::TITLE,
    keys::SUBMIT,
    keys::EFFECT,
    keys::APPLIED,
    keys::READING,
    keys::VERSIONS,
    keys::VERSION,
    keys::IMAGES,
    keys::CURRENT,
    keys::PODS,
    keys::NO_PODS,
    keys::CHANGES,
    keys::COMPARED,
    keys::MORE,
    keys::NONE,
    keys::FAILED,
    keys::PAUSED,
    keys::ARGO,
    keys::ARGO_UNNAMED,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    #[test]
    fn every_key_has_a_text_in_every_locale() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            for key in ALL_KEYS {
                let text = if crate::strings::is_counted(key) {
                    catalog.text_count(key, 2, &[])
                } else {
                    catalog.text(key)
                };
                assert!(!text.is_empty() && text != *key, "{locale} {key}");
            }
        }
    }
}
