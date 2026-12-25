//! The chart of an upgrade, as one file in a folder of the app that only the user can enter.
//!
//! Whatever the chart comes from, it is copied there before the upgrade is simulated, and the
//! upgrade takes the same file: a tag that moved or a folder edited meanwhile changes nothing
//! of what was confirmed.
//!
//! **The chart of a release** can be made again from the Secret of its revision, since Helm
//! keeps its templates, its defaults, its schema and its files. It does not keep the charts it
//! depends on, and it even drops from its metadata the ones that the values turn off. So four
//! places are looked at ([`Kept::of`]): the metadata, the lock (`Chart.lock`), the
//! `requirements.yaml` of an old chart, and the paths of what was rendered. One name in any of
//! them, and the chart is not made. The values of the user are never in it.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::write::GzEncoder;
use kd_api::helm_change::KeptChart;
use kd_api::text::display_safe;
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::edit::parse_manifest;

/// The name of the chart made again, in its folder.
const REBUILT: &str = "chart.tgz";

/// The block of an archive.
const BLOCK: usize = 512;

/// The longest name a header holds.
const HEADER_NAME: usize = 100;

/// A folder only the user can enter, removed with what it holds when it is dropped.
#[derive(Debug)]
pub struct PrivateFolder(PathBuf);

impl PrivateFolder {
    /// A new folder in `parent`, which is made when it is not there.
    pub fn new(parent: &Path) -> std::io::Result<PrivateFolder> {
        make_folder(parent, true)?;
        let mut name = [0_u8; 8];
        getrandom::fill(&mut name).map_err(|_| std::io::ErrorKind::Other)?;
        let path = parent.join(format!("chart-{:016x}", u64::from_le_bytes(name)));
        make_folder(&path, false)?;
        Ok(PrivateFolder(path))
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes the chart made again from a release.
    pub fn write(&self, chart: &[u8]) -> std::io::Result<PathBuf> {
        let path = self.0.join(REBUILT);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path)?.write_all(chart)?;
        Ok(path)
    }

    /// Copies the archive `from`.
    pub fn copy(&self, from: &Path) -> std::io::Result<PathBuf> {
        let mut from = std::fs::File::open(from)?;
        let path = self.write(&[])?;
        let mut to = std::fs::OpenOptions::new().write(true).open(&path)?;
        std::io::copy(&mut from, &mut to)?;
        Ok(path)
    }

    /// The archive `helm` put in it.
    pub fn archive(&self) -> Option<PathBuf> {
        let mut found = std::fs::read_dir(&self.0)
            .ok()?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|end| end == "tgz"));
        let one = found.next()?;
        found.next().is_none().then_some(one)
    }
}

impl Drop for PrivateFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Removes what an app that was killed left in `parent`.
pub fn sweep(parent: &Path) {
    let _ = std::fs::remove_dir_all(parent);
}

fn make_folder(path: &Path, with_parents: bool) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(with_parents);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// The chart in the content of a release. Its texts are kept as they are written: a number
/// read and written again could change.
#[derive(Deserialize)]
pub(super) struct WireChart<'a> {
    #[serde(borrow)]
    pub(super) metadata: Option<&'a RawValue>,
    lock: Option<Dependencies>,
    #[serde(default)]
    templates: Option<Vec<WireFile>>,
    #[serde(borrow)]
    values: Option<&'a RawValue>,
    schema: Option<String>,
    #[serde(default)]
    files: Option<Vec<WireFile>>,
}

#[derive(Deserialize)]
struct WireFile {
    #[serde(default)]
    name: String,
    /// Base64.
    data: Option<String>,
}

#[derive(Default, Deserialize)]
struct Dependencies {
    #[serde(default)]
    dependencies: Option<Vec<Dependency>>,
}

#[derive(Deserialize)]
struct Dependency {
    #[serde(default)]
    name: String,
}

/// The chart a revision keeps.
pub(super) enum Kept {
    /// The `.tgz` made again from it.
    Whole(Vec<u8>),
    /// Why it cannot be made.
    Not(KeptChart),
}

impl Kept {
    /// The chart `chart` of a release whose objects and hooks were rendered from `sources`.
    pub(super) fn of<'s>(chart: &WireChart<'_>, sources: impl Iterator<Item = &'s str>) -> Kept {
        let Some(names) = chart.depends_on(sources) else {
            return Kept::Not(KeptChart::Unreadable);
        };
        if !names.is_empty() {
            return Kept::Not(KeptChart::Depends(names.into_iter().collect()));
        }
        chart
            .archive()
            .map_or(Kept::Not(KeptChart::Unreadable), Kept::Whole)
    }
}

impl WireChart<'_> {
    /// The charts this one depends on, from every place that can say it; `None` when one of
    /// them cannot be read.
    fn depends_on<'s>(&self, sources: impl Iterator<Item = &'s str>) -> Option<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        let mut add = |found: Dependencies| {
            for dependency in found.dependencies.into_iter().flatten() {
                names.insert(display_safe(&dependency.name).into_owned());
            }
        };
        if let Some(metadata) = self.metadata {
            add(serde_json::from_str(metadata.get()).ok()?);
        }
        for file in self.files.iter().flatten() {
            if file.name == "requirements.yaml" || file.name == "requirements.lock" {
                let text = String::from_utf8(file.bytes()?).ok()?;
                let read = match parse_manifest(&text) {
                    Ok(Value::Null) => continue,
                    Ok(value) => serde_json::from_value(value).ok()?,
                    Err(_) => return None,
                };
                add(read);
            }
        }
        for dependency in self
            .lock
            .iter()
            .flat_map(|lock| &lock.dependencies)
            .flatten()
        {
            names.insert(display_safe(&dependency.name).into_owned());
        }
        for source in sources {
            // `web/charts/redis/templates/service.yaml`
            if let Some((_, below)) = source.split_once("/charts/")
                && let Some(name) = below.split('/').next()
            {
                names.insert(display_safe(name).into_owned());
            }
        }
        Some(names)
    }

    /// The chart as `helm package` writes one; `None` when a part of it cannot be read or has
    /// a name that is not one of a chart.
    fn archive(&self) -> Option<Vec<u8>> {
        let mut archive = Archive::new();
        // JSON is YAML.
        archive.add("Chart.yaml", self.metadata?.get().as_bytes())?;
        if let Some(values) = self.values.filter(|values| values.get() != "null") {
            archive.add("values.yaml", values.get().as_bytes())?;
        }
        if let Some(schema) = self.schema.as_deref().filter(|schema| !schema.is_empty()) {
            archive.add("values.schema.json", &STANDARD.decode(schema).ok()?)?;
        }
        for template in self.templates.iter().flatten() {
            if !template.name.starts_with("templates/") {
                return None;
            }
            archive.add(&template.name, &template.bytes()?)?;
        }
        for file in self.files.iter().flatten() {
            archive.add(&file.name, &file.bytes()?)?;
        }
        archive.end()
    }
}

impl WireFile {
    fn bytes(&self) -> Option<Vec<u8>> {
        match &self.data {
            Some(data) => STANDARD.decode(data).ok(),
            None => Some(Vec::new()),
        }
    }
}

/// An archive of `tar`, compressed, in the form `helm` reads.
struct Archive {
    gzip: GzEncoder<Vec<u8>>,
    names: BTreeSet<String>,
}

impl Archive {
    fn new() -> Archive {
        Archive {
            gzip: GzEncoder::new(Vec::new(), Compression::fast()),
            names: BTreeSet::new(),
        }
    }

    /// Adds the file `name` of the chart; `None` when the name leads elsewhere or is there
    /// already.
    fn add(&mut self, name: &str, content: &[u8]) -> Option<()> {
        let inside = !name.contains(['\0', '\\'])
            && name
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..");
        if !inside || !self.names.insert(name.to_string()) {
            return None;
        }
        // Every file of the archive of a chart is in one folder.
        let name = format!("chart/{name}");
        if name.len() > HEADER_NAME {
            let mut long = name.clone().into_bytes();
            long.push(0);
            self.entry("././@LongLink", b'L', &long)?;
        }
        self.entry(&name, b'0', content)
    }

    fn entry(&mut self, name: &str, letter: u8, content: &[u8]) -> Option<()> {
        let mut header = [0_u8; BLOCK];
        let short = &name.as_bytes()[..name.len().min(HEADER_NAME)];
        header[..short.len()].copy_from_slice(short);
        let numbers = [
            (100, 7, 0o600),
            (108, 7, 0),
            (116, 7, 0),
            (124, 11, u64::try_from(content.len()).ok()?),
            (136, 11, 0),
        ];
        for (at, digits, number) in numbers {
            let text = format!("{number:0digits$o}");
            // A larger number does not fit its field.
            header
                .get_mut(at..at + text.len())
                .filter(|_| text.len() == digits)?
                .copy_from_slice(text.as_bytes());
        }
        header[156] = letter;
        header[257..265].copy_from_slice(b"ustar\x0000");
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        self.gzip.write_all(&header).ok()?;
        self.gzip.write_all(content).ok()?;
        let rest = (BLOCK - content.len() % BLOCK) % BLOCK;
        self.gzip.write_all(&[0; BLOCK][..rest]).ok()
    }

    fn end(mut self) -> Option<Vec<u8>> {
        self.gzip.write_all(&[0; 2 * BLOCK]).ok()?;
        self.gzip.finish().ok()
    }
}
