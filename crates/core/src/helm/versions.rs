//! The versions of a chart that `helm search repo` finds in the repositories of the user.

use kd_api::helm_change::{ChartVersion, MAX_CHART_VERSIONS};
use kd_api::text::display_safe;
use serde::Deserialize;

#[derive(Deserialize)]
struct Found {
    name: String,
    version: String,
    #[serde(default)]
    app_version: String,
}

/// The versions of `chart` in `output`, the JSON of `helm search repo --versions`, in its
/// order, at most [`MAX_CHART_VERSIONS`]: `helm` also finds the charts whose description
/// speaks of it. `None` when it is not that JSON.
pub fn chart_versions(output: &[u8], chart: &str) -> Option<Vec<ChartVersion>> {
    let found: Vec<Found> = serde_json::from_slice(output).ok()?;
    // A name the screen would clean is not one of a chart: it could not go back to `helm`.
    let whole = |text: &str| !text.is_empty() && display_safe(text) == text;
    let versions = found
        .into_iter()
        .filter(|found| {
            found.name.rsplit('/').next() == Some(chart)
                && whole(&found.name)
                && whole(&found.version)
        })
        .take(MAX_CHART_VERSIONS)
        .map(|found| ChartVersion {
            chart: found.name,
            version: found.version,
            app_version: Some(display_safe(&found.app_version).into_owned())
                .filter(|version| !version.is_empty()),
        });
    Some(versions.collect())
}
