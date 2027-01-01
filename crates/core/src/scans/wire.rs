//! What the reports look like on the wire, read down to what the app shows.
//!
//! A report has much more (the CVSS vectors, the descriptions, the `properties` of a policy):
//! none of it is kept. Every text goes through [`clean`], and what an engine says of an object
//! through [`RawMessage`], as the other messages of the cluster: it can quote a value.

use std::collections::{BTreeSet, HashMap};

use kd_api::UnixMillis;
use kd_api::scans::{
    Flaw, FlawCounts, FlawPlace, FlawSeverity, ImageFixes, ImageSystem, PackageUpdate, RuleOutcome,
    RuleSource, SCANS_MAX_ROWS, flaw_link,
};
use kd_api::text::display_safe;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::model::RawMessage;
use crate::model::time::parse_rfc3339_millis;

/// The longest name or title kept, in characters.
const MAX_TEXT: usize = 200;

/// The longest message of an engine kept, in characters.
const MAX_MESSAGE: usize = 600;

/// The versions kept of those that settle the flaws of a package.
const MAX_VERSIONS: usize = 4;

/// A text of a report on one line, safe to show, cut.
pub(crate) fn clean(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    cut(&display_safe(&line), MAX_TEXT)
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_string(),
    }
}

/// What an engine says: it can quote a value of the object.
pub(crate) fn message(text: &str) -> String {
    cut(RawMessage::sanitized(text).as_str().trim(), MAX_MESSAGE)
}

/// A `null` as if it was not there.
fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

fn time(text: Option<&str>) -> Option<UnixMillis> {
    parse_rfc3339_millis(text?).ok()
}

// ---------------------------------------------------------------- the columns

/// One page of a list, as the columns the API server makes of it.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct TableWire {
    kind: String,
    #[serde(deserialize_with = "or_default")]
    metadata: ListMeta,
    #[serde(deserialize_with = "or_default")]
    column_definitions: Vec<Column>,
    #[serde(deserialize_with = "or_default")]
    rows: Vec<Row>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ListMeta {
    #[serde(rename = "continue")]
    next: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Column {
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Row {
    #[serde(deserialize_with = "or_default")]
    cells: Vec<Value>,
    #[serde(deserialize_with = "or_default")]
    object: Object,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Object {
    metadata: Meta,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Meta {
    pub(super) name: String,
    pub(super) namespace: Option<String>,
    creation_timestamp: Option<String>,
    #[serde(deserialize_with = "or_default")]
    labels: HashMap<String, String>,
    #[serde(deserialize_with = "or_default")]
    annotations: Annotations,
    #[serde(deserialize_with = "or_default")]
    owner_references: Vec<OwnerWire>,
    #[serde(deserialize_with = "or_default")]
    managed_fields: Vec<Written>,
}

/// The only annotation read: a name too long for a label.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Annotations {
    #[serde(rename = "trivy-operator.resource.name")]
    name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct OwnerWire {
    kind: String,
    name: String,
    controller: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Written {
    time: Option<String>,
}

impl Meta {
    /// The kind and the name of the object the report belongs to.
    pub(super) fn owner(&self) -> Option<(String, String)> {
        let owners = &self.owner_references;
        let owner = owners
            .iter()
            .find(|owner| owner.controller == Some(true))
            .or(owners.first());
        if let Some(owner) = owner {
            return Some((owner.kind.clone(), owner.name.clone()));
        }
        let label = |name: &str| self.labels.get(name).cloned();
        let name = self
            .annotations
            .name
            .clone()
            .or_else(|| label("trivy-operator.resource.name"))?;
        Some((label("trivy-operator.resource.kind")?, name))
    }

    /// The container a report of Trivy is about.
    pub(super) fn container(&self) -> String {
        self.labels
            .get("trivy-operator.container.name")
            .cloned()
            .unwrap_or_default()
    }

    /// When the report was written last: a report is written again over the one before.
    pub(super) fn written_at(&self) -> Option<UnixMillis> {
        self.managed_fields
            .iter()
            .filter_map(|written| time(written.time.as_deref()))
            .chain(time(self.creation_timestamp.as_deref()))
            .max()
    }
}

/// One report of a list: its metadata, and its cells by the name of their column.
pub(super) struct Cells<'a> {
    pub(super) meta: Meta,
    columns: &'a [String],
    cells: Vec<Value>,
}

impl Cells<'_> {
    fn cell(&self, name: &str) -> Option<&Value> {
        let at = self
            .columns
            .iter()
            .position(|column| column.eq_ignore_ascii_case(name))?;
        self.cells.get(at)
    }

    /// The text of a column, empty when it has none.
    pub(super) fn text(&self, name: &str) -> String {
        self.cell(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// The name of what a report is about, empty when it does not say. The first column is
    /// never it: the API server puts the name of the report itself there, under the same title.
    pub(super) fn about(&self) -> String {
        let at = self
            .columns
            .iter()
            .rposition(|column| column.eq_ignore_ascii_case("Name"))
            .filter(|at| *at > 0);
        at.and_then(|at| self.cells.get(at))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// The number of a column. A cell without one is 0: the column is there.
    pub(super) fn count(&self, name: &str) -> u32 {
        self.cell(name)
            .and_then(Value::as_u64)
            .map_or(0, |count| u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// The counts by severity.
    pub(super) fn counts(&self) -> FlawCounts {
        FlawCounts {
            critical: self.count("Critical"),
            high: self.count("High"),
            medium: self.count("Medium"),
            low: self.count("Low"),
            unknown: self.count("Unknown"),
        }
    }
}

/// What `keep` makes of the rows of a page, and the token of the next one. `None`: not such a
/// table, or one without a column of `needs`. An empty page has none, and that is fine.
pub(super) fn read_table<T>(
    body: &[u8],
    needs: &[&str],
    keep: impl Fn(Cells<'_>) -> T,
) -> Option<(Vec<T>, Option<String>)> {
    let table: TableWire = serde_json::from_slice(body).ok()?;
    if table.kind != "Table" {
        return None;
    }
    let columns: Vec<String> = table
        .column_definitions
        .into_iter()
        .map(|column| column.name)
        .collect();
    let has = |name: &&str| columns.iter().any(|own| own.eq_ignore_ascii_case(name));
    if !table.rows.is_empty() && !needs.iter().all(has) {
        return None;
    }
    let kept = table
        .rows
        .into_iter()
        .map(|row| {
            keep(Cells {
                meta: row.object.metadata,
                columns: &columns,
                cells: row.cells,
            })
        })
        .collect();
    Some((kept, table.metadata.next.filter(|next| !next.is_empty())))
}

// ---------------------------------------------------------------- the flaws of an image

/// The whole report of an image.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImageReport {
    /// The repository, without its registry.
    pub repository: String,
    /// The tag, empty for an image by digest.
    pub tag: String,
    /// The system of the image.
    pub system: ImageSystem,
    /// When it was written.
    pub written_at: Option<UnixMillis>,
    /// Every flaw, those with a fix first, then the worst first.
    pub flaws: Vec<Flaw>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ImageWire {
    kind: String,
    #[serde(deserialize_with = "or_default")]
    metadata: Meta,
    #[serde(deserialize_with = "or_default")]
    report: ImageReportWire,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ImageReportWire {
    #[serde(deserialize_with = "or_default")]
    artifact: ArtifactWire,
    #[serde(deserialize_with = "or_default")]
    os: SystemWire,
    update_timestamp: Option<String>,
    #[serde(deserialize_with = "or_default")]
    vulnerabilities: Vec<FlawWire>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ArtifactWire {
    repository: Option<String>,
    tag: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SystemWire {
    family: Option<String>,
    name: Option<String>,
    eosl: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FlawWire {
    #[serde(rename = "vulnerabilityID")]
    id: Option<String>,
    resource: Option<String>,
    installed_version: Option<String>,
    fixed_version: Option<String>,
    severity: Option<String>,
    title: Option<String>,
    class: Option<String>,
    primary_link: Option<String>,
}

impl FlawWire {
    fn read(self) -> Flaw {
        let text = |text: Option<String>| clean(text.as_deref().unwrap_or_default());
        Flaw {
            id: text(self.id),
            package: text(self.resource),
            installed: text(self.installed_version),
            fixed: Some(text(self.fixed_version)).filter(|fixed| !fixed.is_empty()),
            severity: FlawSeverity::parse(self.severity.as_deref().unwrap_or_default()),
            title: text(self.title),
            place: match self.class.as_deref() {
                Some("os-pkgs") => FlawPlace::System,
                Some("lang-pkgs") => FlawPlace::Application,
                _ => FlawPlace::Unknown,
            },
            link: self
                .primary_link
                .as_deref()
                .and_then(flaw_link)
                .map(str::to_string),
            copies: 1,
        }
    }
}

impl ImageReport {
    /// Reads a whole `VulnerabilityReport`. `None`: it is not one.
    pub(super) fn read(body: &[u8]) -> Option<ImageReport> {
        let wire: ImageWire = serde_json::from_slice(body).ok()?;
        if wire.kind != "VulnerabilityReport" {
            return None;
        }
        let report = wire.report;
        let mut flaws: Vec<Flaw> = Vec::new();
        let mut seen: HashMap<(String, String, String), usize> = HashMap::new();
        for flaw in report.vulnerabilities.into_iter().map(FlawWire::read) {
            let same = (
                flaw.id.clone(),
                flaw.package.clone(),
                flaw.installed.clone(),
            );
            // The same library twice in the image is one line.
            match seen.get(&same).and_then(|at| flaws.get_mut(*at)) {
                Some(known) => known.copies = known.copies.saturating_add(1),
                None => {
                    seen.insert(same, flaws.len());
                    flaws.push(flaw);
                }
            }
        }
        flaws.sort_by(|a, b| order(a).cmp(&order(b)));
        let os = report.os;
        let name = [os.family, os.name]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty() && part != "none")
            .collect::<Vec<_>>()
            .join(" ");
        Some(ImageReport {
            repository: clean(&report.artifact.repository.unwrap_or_default()),
            tag: clean(&report.artifact.tag.unwrap_or_default()),
            system: ImageSystem {
                name: clean(&name),
                ended: os.eosl == Some(true),
            },
            written_at: time(report.update_timestamp.as_deref())
                .or_else(|| wire.metadata.written_at()),
            flaws,
        })
    }

    /// The flaws of each severity.
    pub fn counts(&self) -> FlawCounts {
        count(self.flaws.iter())
    }

    /// Those a fix exists for.
    pub fn fixable(&self) -> FlawCounts {
        count(self.flaws.iter().filter(|flaw| flaw.fixed.is_some()))
    }

    /// What a new version of the image would settle: the packages to update, the worst first.
    pub fn fixes(&self) -> ImageFixes {
        let mut updates: Vec<PackageUpdate> = Vec::new();
        let mut at: HashMap<(&str, &str), usize> = HashMap::new();
        // The flaws are the worst first: the first one of a package is its worst.
        for flaw in &self.flaws {
            let Some(fixed) = &flaw.fixed else { continue };
            let place = *at
                .entry((&flaw.package, &flaw.installed))
                .or_insert_with(|| {
                    updates.push(PackageUpdate {
                        package: flaw.package.clone(),
                        installed: flaw.installed.clone(),
                        fixed: Vec::new(),
                        place: flaw.place,
                        counts: FlawCounts::default(),
                        worst: flaw.clone(),
                    });
                    updates.len() - 1
                });
            let Some(update) = updates.get_mut(place) else {
                continue;
            };
            for version in versions(fixed) {
                if !update.fixed.iter().any(|known| known == version) {
                    update.fixed.push(version.to_string());
                }
            }
            add(&mut update.counts, flaw);
        }
        for update in &mut updates {
            update
                .fixed
                .sort_by(|a, b| version_parts(b).cmp(&version_parts(a)));
            update.fixed.truncate(MAX_VERSIONS);
        }
        updates.sort_by(|a, b| {
            (a.counts.rank(), &a.package, &a.installed).cmp(&(
                b.counts.rank(),
                &b.package,
                &b.installed,
            ))
        });
        let more = u32::try_from(updates.len().saturating_sub(SCANS_MAX_ROWS)).unwrap_or(u32::MAX);
        updates.truncate(SCANS_MAX_ROWS);
        ImageFixes {
            system: self.system.clone(),
            counts: self.counts(),
            fixable: self.fixable(),
            updates,
            more,
        }
    }
}

/// The versions of what Trivy writes: one for each branch that has a fix ("1.23.12, 1.24.6"). A
/// constraint (`~> 7.0.8, >= 7.0.8.7`) stays whole: a part of it alone settles nothing.
fn versions(fixed: &str) -> Vec<&str> {
    if fixed.contains(['<', '>', '=']) {
        return vec![fixed];
    }
    fixed
        .split(',')
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .collect()
}

/// Whether the text of a version says that it comes before the release: `-rc.`, `~deb`.
fn is_early(text: &str) -> bool {
    const WORDS: [&str; 8] = [
        "alpha", "beta", "dev", "m", "pre", "preview", "rc", "snapshot",
    ];
    let word = text.trim_matches(|c: char| !c.is_ascii_alphabetic());
    text.contains('~') || WORDS.iter().any(|early| word.eq_ignore_ascii_case(early))
}

/// What two versions are compared by, `r10` after `r9`: each number after the text before it, a
/// longer one first compared by its length. The end of a version is after what comes before its
/// release ([`is_early`]) and before anything else. A constraint is compared by its last version.
fn version_parts(version: &str) -> Vec<(bool, &str, usize, &str)> {
    let mut parts = Vec::new();
    let mut rest = version
        .rsplit(',')
        .next()
        .unwrap_or(version)
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    while !rest.is_empty() {
        let (text, after) = rest.split_at(
            rest.find(|c: char| c.is_ascii_digit())
                .unwrap_or(rest.len()),
        );
        let (number, next) = after.split_at(
            after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len()),
        );
        let number = number.trim_start_matches('0');
        parts.push((!is_early(text), text, number.len(), number));
        rest = next;
    }
    parts.push((true, "", 0, ""));
    parts
}

/// Those with a fix first, then the worst first, then by package.
fn order(flaw: &Flaw) -> (bool, FlawSeverity, &str, &str) {
    (flaw.fixed.is_none(), flaw.severity, &flaw.package, &flaw.id)
}

fn add(counts: &mut FlawCounts, flaw: &Flaw) {
    for _ in 0..flaw.copies {
        counts.add(flaw.severity);
    }
}

fn count<'a>(flaws: impl Iterator<Item = &'a Flaw>) -> FlawCounts {
    let mut counts = FlawCounts::default();
    for flaw in flaws {
        add(&mut counts, flaw);
    }
    counts
}

// ---------------------------------------------------------------- the rules

/// The object a result is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct About {
    /// `apps`, empty for the core group; `None` when the report does not say.
    pub group: Option<String>,
    /// Its kind.
    pub kind: String,
    /// Its namespace.
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
}

/// A rule that is broken, or that could not be checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleResult {
    /// Who wrote it.
    pub source: RuleSource,
    /// The policy, or the number of the check.
    pub policy: String,
    /// The rule of the policy, as whoever wrote it named it.
    pub rule: String,
    /// Its title, or its category.
    pub title: String,
    /// How bad it is to break it.
    pub severity: FlawSeverity,
    /// What came of it.
    pub outcome: RuleOutcome,
    /// What the engine says.
    pub message: String,
    /// The object.
    pub about: About,
}

/// An object a policy was not checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSkip {
    /// The engine.
    pub engine: String,
    /// The policy.
    pub policy: String,
    /// The object.
    pub about: About,
    /// The words that may be the name of an exception, `namespace/name` or only `name`: to find
    /// one that is known, never to show.
    pub names: Vec<String>,
}

/// The whole report about the rules of an object, or of several.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleReport {
    /// When it was written.
    pub written_at: Option<UnixMillis>,
    /// The rules that are broken. Those that are respected are not kept.
    pub results: Vec<RuleResult>,
    /// What was not checked because its engine left it out.
    pub skipped: Vec<RuleSkip>,
    /// The policies something was checked against, broken or not, with their engine. The checks
    /// of Trivy are not here: they are not the rules of anybody.
    pub checked: BTreeSet<(String, String)>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ReferenceWire {
    #[serde(rename = "apiVersion")]
    api_version: Option<String>,
    kind: Option<String>,
    namespace: Option<String>,
    name: Option<String>,
}

impl ReferenceWire {
    /// `None`: it names no object.
    fn read(self, namespace: Option<&str>) -> Option<About> {
        let name = self.name.filter(|name| !name.is_empty())?;
        let group = self
            .api_version
            .filter(|version| !version.is_empty())
            .map(|version| match version.split_once('/') {
                Some((group, _)) => group.to_string(),
                None => String::new(),
            });
        Some(About {
            group,
            kind: clean(&self.kind.unwrap_or_default()),
            namespace: self
                .namespace
                .filter(|namespace| !namespace.is_empty())
                .or_else(|| namespace.map(str::to_string)),
            name: clean(&name),
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PolicyWire {
    kind: String,
    #[serde(deserialize_with = "or_default")]
    metadata: Meta,
    source: Option<String>,
    scope: Option<ReferenceWire>,
    #[serde(deserialize_with = "or_default")]
    results: Vec<ResultWire>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ResultWire {
    source: Option<String>,
    policy: Option<String>,
    rule: Option<String>,
    message: Option<String>,
    category: Option<String>,
    severity: Option<String>,
    result: Option<String>,
    properties: Option<Value>,
    #[serde(deserialize_with = "or_default")]
    resources: Vec<ReferenceWire>,
}

/// The most words of a skipped result kept.
const MAX_NAMES: usize = 32;

impl ResultWire {
    /// What may name the exceptions that skipped it: Kyverno writes their names in a property,
    /// and `namespace/name` in its message.
    fn exceptions(&self) -> Vec<String> {
        let words = |text: &str| -> Vec<String> {
            text.split(|char: char| char == ',' || char.is_whitespace())
                .map(|word| clean(word.trim_matches(|char: char| !char.is_ascii_alphanumeric())))
                .filter(|word| !word.is_empty())
                .collect()
        };
        let own = self
            .properties
            .as_ref()
            .and_then(|properties| properties.get("exceptions")?.as_str());
        let said = self
            .message
            .as_deref()
            .filter(|message| message.contains("exception"));
        let mut names = words(own.unwrap_or_default());
        names.extend(
            words(said.unwrap_or_default())
                .into_iter()
                .filter(|word| word.contains('/')),
        );
        names.truncate(MAX_NAMES);
        names
    }
}

/// Kyverno writes a rule about Pods again for what makes them, under another name.
fn plain_rule(rule: &str) -> &str {
    rule.strip_prefix("autogen-cronjob-")
        .or_else(|| rule.strip_prefix("autogen-"))
        .unwrap_or(rule)
}

impl RuleReport {
    /// Reads a whole report of a policy engine. `None`: it is not one.
    pub(super) fn read_policies(body: &[u8]) -> Option<RuleReport> {
        const KINDS: [&str; 4] = [
            "PolicyReport",
            "ClusterPolicyReport",
            "Report",
            "ClusterReport",
        ];
        let wire: PolicyWire = serde_json::from_slice(body).ok()?;
        if !KINDS.contains(&wire.kind.as_str()) {
            return None;
        }
        let namespace = wire.metadata.namespace.as_deref();
        let whole = wire.scope.and_then(|scope| scope.read(namespace));
        let owner = wire.metadata.owner().map(|(kind, name)| About {
            group: None,
            kind,
            namespace: namespace.map(str::to_string),
            name,
        });
        let whole = whole.or(owner);
        let mut results = Vec::new();
        let mut checked = BTreeSet::new();
        let mut skipped: Vec<RuleSkip> = Vec::new();
        // What some rule of a policy was checked against.
        let mut looked: BTreeSet<(String, String, About)> = BTreeSet::new();
        for result in wire.results {
            let outcome = match result.result.as_deref() {
                Some("fail") => Some(RuleOutcome::Fail),
                Some("warn") => Some(RuleOutcome::Warn),
                Some("error") => Some(RuleOutcome::Error),
                Some("pass" | "skip") => None,
                _ => continue,
            };
            let skips = result.result.as_deref() == Some("skip");
            let names = if skips {
                result.exceptions()
            } else {
                Vec::new()
            };
            let engine = result
                .source
                .or_else(|| wire.source.clone())
                .unwrap_or_default();
            // The copies of the reports of Trivy, those of the secrets it found included.
            if engine.to_ascii_lowercase().starts_with("trivy") {
                continue;
            }
            let mut objects: Vec<About> = result
                .resources
                .into_iter()
                .filter_map(|reference| reference.read(namespace))
                .collect();
            if objects.is_empty() {
                objects.extend(whole.clone());
            }
            let text = |text: &Option<String>| clean(text.as_deref().unwrap_or_default());
            let (engine, policy) = (clean(&engine), text(&result.policy));
            if skips {
                skipped.extend(objects.into_iter().map(|about| RuleSkip {
                    engine: engine.clone(),
                    policy: policy.clone(),
                    about,
                    names: names.clone(),
                }));
                continue;
            }
            // What could not be checked was not.
            if outcome != Some(RuleOutcome::Error) {
                checked.insert((engine.clone(), policy.clone()));
            }
            looked.extend(
                objects
                    .iter()
                    .map(|about| (engine.clone(), policy.clone(), about.clone())),
            );
            let Some(outcome) = outcome else { continue };
            let one = RuleResult {
                source: RuleSource::Policy(engine),
                policy,
                rule: plain_rule(&text(&result.rule)).to_string(),
                title: text(&result.category),
                severity: FlawSeverity::parse(result.severity.as_deref().unwrap_or_default()),
                outcome,
                message: message(result.message.as_deref().unwrap_or_default()),
                about: About::default(),
            };
            results.extend(objects.into_iter().map(|about| RuleResult {
                about,
                ..one.clone()
            }));
        }
        // A rule can leave out what another rule of its policy checked.
        skipped.retain(|skip| {
            let own = (skip.engine.clone(), skip.policy.clone(), skip.about.clone());
            !skip.names.is_empty() || !looked.contains(&own)
        });
        Some(RuleReport {
            written_at: wire.metadata.written_at(),
            results,
            skipped,
            checked,
        })
    }

    /// Reads a whole `ConfigAuditReport`. `None`: it is not one.
    pub(super) fn read_checks(body: &[u8]) -> Option<RuleReport> {
        let wire: ChecksWire = serde_json::from_slice(body).ok()?;
        if wire.kind != "ConfigAuditReport" {
            return None;
        }
        let (kind, name) = wire.metadata.owner()?;
        let about = About {
            group: None,
            kind,
            namespace: wire.metadata.namespace.clone(),
            name,
        };
        let text = |text: &Option<String>| clean(text.as_deref().unwrap_or_default());
        let results = wire
            .report
            .checks
            .into_iter()
            .filter(|check| check.success == Some(false))
            .map(|check| RuleResult {
                source: RuleSource::Trivy,
                policy: text(&check.id),
                rule: String::new(),
                title: text(&check.title),
                severity: FlawSeverity::parse(check.severity.as_deref().unwrap_or_default()),
                outcome: RuleOutcome::Fail,
                message: message(&check.messages.join("\n")),
                about: about.clone(),
            })
            .collect();
        Some(RuleReport {
            written_at: time(wire.report.update_timestamp.as_deref())
                .or_else(|| wire.metadata.written_at()),
            results,
            skipped: Vec::new(),
            checked: BTreeSet::new(),
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ChecksWire {
    kind: String,
    #[serde(deserialize_with = "or_default")]
    metadata: Meta,
    #[serde(deserialize_with = "or_default")]
    report: ChecksReportWire,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ChecksReportWire {
    update_timestamp: Option<String>,
    #[serde(deserialize_with = "or_default")]
    checks: Vec<CheckWire>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CheckWire {
    #[serde(rename = "checkID")]
    id: Option<String>,
    title: Option<String>,
    severity: Option<String>,
    success: Option<bool>,
    #[serde(deserialize_with = "or_default")]
    messages: Vec<String>,
}
