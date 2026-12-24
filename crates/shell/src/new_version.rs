//! The newer versions of Kubetaro (`docs/behaviour.md`, N1): off until the user turns the
//! switch of the "⋯" menu on, then one request a day at most.
//!
//! # The request
//!
//! `GET https://github.com/samytsb/kubetaro/releases/latest`, the public page, and not the
//! API: it answers with an empty redirection to the page of the latest release, so the tag
//! is in one header and no body is read, and the limit of the API (60 requests an hour for a
//! whole company behind one address) does not count. GitHub never names a draft or a
//! pre-release there. The redirection is not followed.
//!
//! The answer is not trusted: a version is three numbers ([`Version::from_tag`]), and the
//! page opened is built from them ([`Version::page`]), never the address that came.
//!
//! # Once a day
//!
//! The time of a request is saved in `preferences.toml` before it leaves, whatever comes
//! back: opening the app ten times, turning the switch off and on, or a GitHub that does not
//! answer never make a second one the same day. When that time cannot be saved, nothing is
//! sent. The version found is saved too, so that the next launches show it without asking.

use std::fmt;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use kd_api::UnixMillis;
use serde::Serialize;
use thiserror::Error;

use crate::live::PluginEnv;
use crate::settings::{PreferencesWriter, load_preferences};

/// The pages of the releases, on [`HOST`].
pub(crate) const RELEASES: &str = "/samytsb/kubetaro/releases";

/// Where they are.
pub(crate) const HOST: &str = "https://github.com";

/// The time between two requests: a day.
pub const DAY_MS: UnixMillis = 24 * 60 * 60 * 1000;

/// How often an app that stays open looks whether a day has passed. By the clock of the
/// system, since a timer stops while the machine sleeps.
const LOOK_EVERY: Duration = Duration::from_secs(30 * 60);

/// A version: three numbers, compared as numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

impl Version {
    /// `X.Y.Z`, as Cargo writes it: digits only, no leading zero, nothing before or after (a
    /// pre-release is not a version here).
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.').map(|part| {
            let digits = part.bytes().all(|byte| byte.is_ascii_digit());
            let written_once = part == "0" || !part.starts_with('0');
            (digits && written_once).then(|| part.parse::<u32>().ok())?
        });
        let version = Version {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
        };
        parts.next().is_none().then_some(version)
    }

    /// The version of the tag `vX.Y.Z`; `None` for any other tag.
    pub fn from_tag(tag: &str) -> Option<Version> {
        Version::parse(tag.strip_prefix('v')?)
    }

    /// The version of this app.
    pub fn running() -> Option<Version> {
        Version::parse(env!("CARGO_PKG_VERSION"))
    }

    /// The page of the release, built here from the three numbers.
    pub fn page(self) -> String {
        format!("{HOST}{RELEASES}/tag/v{self}")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// What `preferences.toml` keeps (`[new_version]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct NewVersionPrefs {
    /// The switch.
    pub on: bool,
    /// When the last request left, to the second.
    pub checked: Option<UnixMillis>,
    /// The latest version GitHub named.
    pub latest: Option<Version>,
    /// The version the user does not want to hear about any more.
    pub dismissed: Option<Version>,
}

/// `[new_version]` as written.
#[derive(Serialize)]
pub(crate) struct WrittenNewVersion {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    checked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dismissed: Option<String>,
}

impl NewVersionPrefs {
    /// The version to show in an app of version `running`: newer than it, and than the one
    /// the user dismissed.
    pub fn shown(&self, running: Version) -> Option<Version> {
        self.latest
            .filter(|latest| self.on && *latest > running && Some(*latest) > self.dismissed)
    }

    /// Whether a request may leave at `now`. A last time in the future (a clock set back)
    /// does not hold it for ever.
    fn due(&self, now: UnixMillis) -> bool {
        self.on
            && self
                .checked
                .is_none_or(|checked| now < checked || now - checked >= DAY_MS)
    }

    /// Reads the table; `ignored` is told each value that is not what it should be.
    pub(crate) fn read(value: Option<&toml::Value>, ignored: &impl Fn(&'static str)) -> Self {
        let mut prefs = NewVersionPrefs::default();
        let table = match value {
            None => return prefs,
            Some(toml::Value::Table(table)) => table,
            Some(_) => {
                ignored("new_version is not a table");
                return prefs;
            }
        };
        match table.get("on") {
            None => {}
            Some(toml::Value::Boolean(on)) => prefs.on = *on,
            Some(_) => ignored("new_version.on is not a boolean"),
        }
        if let Some(value) = table.get("checked") {
            prefs.checked = value.as_str().and_then(millis_of);
            if prefs.checked.is_none() {
                ignored("new_version.checked is not a time");
            }
        }
        for (key, version, problem) in [
            (
                "latest",
                &mut prefs.latest,
                "new_version.latest is not a version",
            ),
            (
                "dismissed",
                &mut prefs.dismissed,
                "new_version.dismissed is not a version",
            ),
        ] {
            if let Some(value) = table.get(key) {
                *version = value.as_str().and_then(Version::parse);
                if version.is_none() {
                    ignored(problem);
                }
            }
        }
        prefs
    }

    /// The table to write; `None` when there is nothing to keep.
    pub(crate) fn written(&self) -> Option<WrittenNewVersion> {
        (*self != NewVersionPrefs::default()).then(|| WrittenNewVersion {
            on: self.on,
            checked: self.checked.and_then(time_text),
            latest: self.latest.map(|version| version.to_string()),
            dismissed: self.dismissed.map(|version| version.to_string()),
        })
    }

    /// `mine` where it changed since `base`, else `theirs`, value by value.
    pub(crate) fn merged(base: &Self, mine: &Self, theirs: &Self) -> Self {
        let pick = |mine_changed: bool| if mine_changed { mine } else { theirs };
        NewVersionPrefs {
            on: pick(mine.on != base.on).on,
            checked: pick(mine.checked != base.checked).checked,
            latest: pick(mine.latest != base.latest).latest,
            dismissed: pick(mine.dismissed != base.dismissed).dismissed,
        }
    }
}

/// The time `text` says (RFC 3339), to the second.
fn millis_of(text: &str) -> Option<UnixMillis> {
    let time: jiff::Timestamp = text.parse().ok()?;
    Some(time.as_second() * 1000)
}

/// `at` as the file writes it, to the second.
fn time_text(at: UnixMillis) -> Option<String> {
    let time = jiff::Timestamp::from_second(at.div_euclid(1000)).ok()?;
    Some(time.to_string())
}

/// Why the latest version is not known. Its text is for the log.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CheckProblem {
    /// No answer: no network, a proxy that refuses, a certificate that is not valid.
    #[error("no answer ({0})")]
    NoAnswer(String),
    /// Another status than a redirection (403 and 429: the limits of GitHub).
    #[error("GitHub answered {0}")]
    Status(u16),
    /// The answer names no version `vX.Y.Z` of this repository.
    #[error("the answer names no version")]
    NoVersion,
}

/// Who knows the latest version.
pub trait LatestRelease: Send + Sync + fmt::Debug + 'static {
    /// Asks once. Blocking: only the thread of [`VersionWatch`] calls it.
    fn latest(&self) -> Result<Version, CheckProblem>;
}

/// GitHub, through the proxy of the environment `env` resolves to, as the clusters are
/// reached. Nothing is read or sent before [`LatestRelease::latest`].
pub fn github(env: PluginEnv) -> Arc<dyn LatestRelease> {
    Arc::new(crate::live_runtime::version_io::GitHub::new(env))
}

/// The rule: when to ask, and what to keep of the answer.
struct Checker {
    preferences: PreferencesWriter,
    running: Version,
    source: Arc<dyn LatestRelease>,
    /// Told when what is to show may have changed.
    tell: Box<dyn Fn() + Send + Sync>,
}

impl Checker {
    fn saved(&self) -> NewVersionPrefs {
        self.preferences.current().new_version
    }

    /// Asks for the latest version when a request may leave at `now`.
    fn look(&self, now: UnixMillis) {
        if !self.saved().due(now) {
            return;
        }
        if !self.keep_time(now) {
            tracing::info!("no check for a new version: its date cannot be saved");
            return;
        }
        match self.source.latest() {
            Ok(latest) => {
                tracing::info!(%latest, running = %self.running, "latest version read");
                let writing = self
                    .preferences
                    .update(|preferences| preferences.new_version.latest = Some(latest));
                (self.tell)();
                // An app that quits now must not lose the one answer of the day.
                if let Some(thread) = writing {
                    let _ = thread.join();
                }
            }
            Err(problem) => {
                tracing::info!(%problem, "latest version not read, next try in a day");
            }
        }
    }

    /// Saves the time of the request that is about to leave; returns whether the file has it.
    fn keep_time(&self, now: UnixMillis) -> bool {
        let checked = Some(now.div_euclid(1000) * 1000);
        let writing = self
            .preferences
            .update(|preferences| preferences.new_version.checked = checked);
        writing.is_some_and(|thread| thread.join().is_ok())
            && load_preferences(self.preferences.path())
                .new_version
                .checked
                == checked
    }

    /// Looks now, then for as long as the watch lives: every [`LOOK_EVERY`] while the switch
    /// is on, only when woken while it is off.
    fn follow(&self, wake: &Receiver<()>) {
        loop {
            self.look(crate::clock::system_now());
            let woken = if self.saved().on {
                wake.recv_timeout(LOOK_EVERY)
            } else {
                wake.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            if woken == Err(RecvTimeoutError::Disconnected) {
                return;
            }
        }
    }
}

/// Follows the newer versions, on a thread of its own that exists only once the switch is
/// on. Clones share the same thread.
#[derive(Clone)]
pub struct VersionWatch {
    checker: Arc<Checker>,
    /// Wakes the thread; `None` until it runs.
    wake: Arc<Mutex<Option<Sender<()>>>>,
}

impl fmt::Debug for VersionWatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VersionWatch")
            .field("source", &self.checker.source)
            .finish_non_exhaustive()
    }
}

impl VersionWatch {
    /// The watch of an app of version `running`; nothing runs yet. `tell` is called when
    /// [`VersionWatch::shown`] may have changed, on any thread.
    pub fn new(
        preferences: PreferencesWriter,
        running: Version,
        source: Arc<dyn LatestRelease>,
        tell: impl Fn() + Send + Sync + 'static,
    ) -> VersionWatch {
        VersionWatch {
            checker: Arc::new(Checker {
                preferences,
                running,
                source,
                tell: Box::new(tell),
            }),
            wake: Arc::new(Mutex::new(None)),
        }
    }

    /// Whether the switch is on.
    pub fn is_on(&self) -> bool {
        self.checker.saved().on
    }

    /// The newer version to show, if any.
    pub fn shown(&self) -> Option<Version> {
        self.checker.saved().shown(self.checker.running)
    }

    /// A context is open: the switch counts from now on. Does nothing while it is off, nor
    /// the second time.
    pub fn begin(&self) {
        let mut wake = self.wake.lock().unwrap_or_else(PoisonError::into_inner);
        if wake.is_some() || !self.is_on() {
            return;
        }
        let (sender, receiver) = channel();
        let checker = Arc::clone(&self.checker);
        let spawned = std::thread::Builder::new()
            .name("kd-new-version".to_string())
            .spawn(move || checker.follow(&receiver));
        match spawned {
            Ok(_) => *wake = Some(sender),
            Err(error) => tracing::warn!(%error, "no thread to check for a new version"),
        }
    }

    /// Turns the switch on or off. On, it asks at once, unless it did in the last day: then
    /// what it knows shows again.
    pub fn turn(&self, on: bool) {
        // Written on a thread of its own; a failure is logged there.
        let _ = self
            .checker
            .preferences
            .update(|preferences| preferences.new_version.on = on);
        (self.checker.tell)();
        if !on {
            return;
        }
        let running = {
            let wake = self.wake.lock().unwrap_or_else(PoisonError::into_inner);
            wake.as_ref().map(|wake| wake.send(()))
        };
        if running.is_none() {
            self.begin();
        }
    }

    /// Never speaks of `version` again, nor of an older one.
    pub fn dismiss(&self, version: Version) {
        let _ = self
            .checker
            .preferences
            .update(|preferences| preferences.new_version.dismissed = Some(version));
        (self.checker.tell)();
    }
}

#[cfg(test)]
mod tests;
