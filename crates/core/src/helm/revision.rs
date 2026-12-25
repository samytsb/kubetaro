//! One revision of a release, whole: what an upgrade starts from, what a roll back puts back,
//! and what the simulation of an upgrade says. For the comparison ([`super::review`]) and the
//! editor only: it holds the values.

use kd_api::helm::ReleaseChart;
use kd_api::helm_change::{KeptChart, UpgradeBase};
use kd_api::secret_values::{RevealedEncoding, RevealedValue};
use kd_api::text::display_safe;
use kd_api::{Code, ObjectKey, Params};
use secrecy::SecretString;
use serde::Deserialize;
use serde_json::Value;
use zeroize::Zeroizing;

use super::chart::{Kept, WireChart};
use super::content::{read_packed, unpack};
use crate::edit::parse_manifest;
use crate::live::ApiTransport;
use crate::yaml::tab_text;

/// One revision. `Debug` prints its number only.
pub struct Revision {
    /// Its number.
    pub revision: u32,
    /// Its chart.
    pub chart: ReleaseChart,
    /// The values of the user.
    pub(super) values: Value,
    /// Its objects, in YAML.
    pub(super) manifest: Zeroizing<String>,
    /// What the chart runs around a change.
    pub(super) hooks: Vec<Hook>,
}

impl std::fmt::Debug for Revision {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Revision({})", self.revision)
    }
}

/// Something the chart runs.
#[derive(Deserialize)]
pub(super) struct Hook {
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) kind: String,
    /// `web/templates/migrate.yaml`
    #[serde(default)]
    path: String,
    /// `pre-upgrade`, `post-rollback`…
    #[serde(default)]
    pub(super) events: Vec<String>,
    #[serde(default)]
    pub(super) manifest: String,
}

/// The latest revision of a release, ready to be upgraded.
#[derive(Debug)]
pub struct Upgradable {
    /// The revision.
    pub revision: Revision,
    /// What the editor starts from.
    pub base: UpgradeBase,
    /// The `.tgz` of its chart, when it can be made again.
    pub chart: Option<ChartArchive>,
}

/// The `.tgz` of a chart. `Debug` prints its size only.
pub struct ChartArchive(pub(super) Vec<u8>);

impl ChartArchive {
    /// Its bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for ChartArchive {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "ChartArchive({} bytes)", self.0.len())
    }
}

/// Reads `revision` of `release` to compare it: one `GET` of one Secret.
pub async fn read_revision(
    transport: &dyn ApiTransport,
    release: &ObjectKey,
    revision: u32,
) -> Result<Revision, (Code, Params)> {
    read_packed(transport, release, revision, |packed, name, revision| {
        let (read, _) = WireRelease::of(&unpack(packed)?, name)?.revision()?;
        read.numbered(revision)
    })
    .await
}

/// Reads the latest `revision` of `release` to upgrade it: one `GET` of one Secret.
pub async fn read_upgradable(
    transport: &dyn ApiTransport,
    release: &ObjectKey,
    revision: u32,
) -> Result<Upgradable, (Code, Params)> {
    read_packed(transport, release, revision, |packed, name, revision| {
        let mut read = upgradable(&unpack(packed)?, name)?;
        read.revision = read.revision.numbered(revision)?;
        Ok(read)
    })
    .await
}

/// The revision `helm` says an upgrade of `name` would make, from its JSON.
pub fn simulated(output: &[u8], name: &str) -> Option<Revision> {
    Some(WireRelease::of(output, name).ok()?.revision().ok()?.0)
}

/// The number of the revision `helm` made, from its JSON.
pub fn made(output: &[u8], name: &str) -> Option<u32> {
    simulated(output, name).map(|revision| revision.revision)
}

pub(super) fn upgradable(bytes: &[u8], name: &str) -> Result<Upgradable, Code> {
    let (revision, kept) = WireRelease::of(bytes, name)?.revision()?;
    let (kept, chart) = match kept {
        Kept::Whole(chart) => (KeptChart::Whole, Some(ChartArchive(chart))),
        Kept::Not(why) => (why, None),
    };
    let base = UpgradeBase {
        chart: revision.chart.clone(),
        kept,
        values: RevealedValue::new(
            RevealedEncoding::Text,
            SecretString::from(values_text(&revision.values)),
        ),
    };
    Ok(Upgradable {
        revision,
        base,
        chart,
    })
}

/// The JSON of a release: what a change needs.
#[derive(Deserialize)]
struct WireRelease<'a> {
    #[serde(default)]
    name: String,
    version: Option<u64>,
    #[serde(borrow)]
    chart: Option<WireChart<'a>>,
    /// The values the user set.
    config: Option<Value>,
    manifest: Option<String>,
    hooks: Option<Vec<Hook>>,
}

/// What names a chart.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireChartMeta {
    name: Option<String>,
    version: Option<String>,
    app_version: Option<String>,
}

impl<'a> WireRelease<'a> {
    fn of(bytes: &'a [u8], name: &str) -> Result<WireRelease<'a>, Code> {
        serde_json::from_slice(bytes)
            .ok()
            .filter(|release: &WireRelease<'_>| release.name == name)
            .ok_or(Code::RevealInvalidAnswer)
    }

    /// The revision, and the chart it keeps.
    fn revision(self) -> Result<(Revision, Kept), Code> {
        let number = self.version.and_then(|version| u32::try_from(version).ok());
        let manifest = Zeroizing::new(self.manifest.unwrap_or_default());
        let hooks = self.hooks.unwrap_or_default();
        let (meta, kept) = match &self.chart {
            Some(chart) => {
                let sources = manifest
                    .lines()
                    .filter_map(|line| line.strip_prefix("# Source: "))
                    .chain(hooks.iter().map(|hook| hook.path.as_str()));
                (chart.meta().unwrap_or_default(), Kept::of(chart, sources))
            }
            None => (WireChartMeta::default(), Kept::Not(KeptChart::Unreadable)),
        };
        let safe = |text: Option<String>| display_safe(&text.unwrap_or_default()).into_owned();
        let revision = Revision {
            revision: number.ok_or(Code::RevealInvalidAnswer)?,
            chart: ReleaseChart {
                name: safe(meta.name),
                version: safe(meta.version),
                app_version: Some(safe(meta.app_version)).filter(|version| !version.is_empty()),
            },
            values: self.config.unwrap_or(Value::Null),
            manifest,
            hooks,
        };
        Ok((revision, kept))
    }
}

impl WireChart<'_> {
    fn meta(&self) -> Option<WireChartMeta> {
        serde_json::from_str(self.metadata?.get()).ok()
    }
}

impl Revision {
    fn numbered(self, revision: u32) -> Result<Revision, Code> {
        if self.revision == revision {
            Ok(self)
        } else {
            Err(Code::RevealInvalidAnswer)
        }
    }
}

/// The values of the user in YAML, for the editor: read again, this text gives the same
/// values. Empty when there is none.
pub(super) fn values_text(values: &Value) -> String {
    let Value::Object(map) = values else {
        return String::new();
    };
    if map.is_empty() {
        return String::new();
    }
    let text = tab_text(values).as_str().to_string();
    if parse_manifest(&text).is_ok_and(|read| read == *values) {
        return text;
    }
    // A text the screen would clean (a control character, a mark that reverses it): JSON,
    // which is YAML, with those characters written by their number.
    let json = Zeroizing::new(serde_json::to_string_pretty(values).unwrap_or_default());
    let mut text = String::with_capacity(json.len() + 1);
    for character in json.chars() {
        let mut one = [0; 4];
        let hidden = character != '\n' && {
            let written: &str = character.encode_utf8(&mut one);
            display_safe(written) != written
        };
        if !hidden {
            text.push(character);
        } else if u32::from(character) > 0xffff {
            text.push_str(&format!("\\U{:08x}", u32::from(character)));
        } else {
            text.push_str(&format!("\\u{:04x}", u32::from(character)));
        }
    }
    text.push('\n');
    text
}

/// The line where a second YAML document starts in `text`: Helm reads the first one and says
/// nothing of the others.
pub fn second_document(text: &str) -> Option<u32> {
    let mut started = false;
    for (index, line) in text.lines().enumerate() {
        let mark = ["---", "..."].into_iter().any(|mark| {
            line.strip_prefix(mark)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
        });
        if mark && started {
            return u32::try_from(index + 1).ok();
        }
        let content = line.trim_start();
        started |= !content.is_empty() && !content.starts_with(['#', '%']) && !mark;
        // `--- a: 1`: the first document starts on the line of its mark.
        started |= mark && line.starts_with("---") && {
            let rest = line[3..].trim();
            !rest.is_empty() && !rest.starts_with('#')
        };
    }
    None
}
