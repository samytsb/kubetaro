//! The `[prometheus]` table of `preferences.toml`: the Service that answers like a
//! Prometheus, for each context where the user picked one ([`kd_api::usage_history`]).
//!
//! `"prod-eu-west" = "monitoring/prometheus-operated:9090"`. A context without one has no
//! entry, and the app then asks no Prometheus. Each entry is read on its own: a context name
//! the file cannot keep, a text that is not a Service and its port, and every entry after
//! the [`MAX_CONTEXTS`]th are skipped.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::usage_history::PrometheusTarget;

use super::{MAX_SAVED_NAMESPACE_CONTEXTS, Preferences, PreferencesWriter, fits_the_file};

/// The most contexts the file keeps a Prometheus for.
const MAX_CONTEXTS: usize = MAX_SAVED_NAMESPACE_CONTEXTS;

/// The Service of each context.
pub(super) type Targets = BTreeMap<String, PrometheusTarget>;

/// Reads the table.
pub(super) fn read(value: Option<&toml::Value>, ignored: &impl Fn(&'static str)) -> Targets {
    let mut targets = Targets::new();
    let entries = match value {
        None => return targets,
        Some(toml::Value::Table(entries)) => entries,
        Some(_) => {
            ignored("prometheus is not a table");
            return targets;
        }
    };
    for (context, target) in entries {
        if context.is_empty() || !fits_the_file(context) {
            ignored("a prometheus entry of a context name the file cannot keep");
        } else if targets.len() >= MAX_CONTEXTS {
            ignored("a prometheus entry after the cap");
        } else if let Some(target) = target.as_str().and_then(PrometheusTarget::parse) {
            targets.insert(context.clone(), target);
        } else {
            ignored("a prometheus entry is not a Service and its port");
        }
    }
    targets
}

/// The table as written.
pub(super) fn written(targets: &Targets) -> BTreeMap<&str, String> {
    targets
        .iter()
        .filter(|(context, _)| !context.is_empty() && fits_the_file(context))
        .take(MAX_CONTEXTS)
        .map(|(context, target)| (context.as_str(), target.to_string()))
        .collect()
}

/// Context by context: those this writer changed since `base`, else the file's.
pub(super) fn merged(base: &Targets, mine: &Targets, theirs: &Targets) -> Targets {
    let mut merged = theirs.clone();
    let contexts: BTreeSet<&String> = base.keys().chain(mine.keys()).collect();
    for context in contexts {
        let picked = mine.get(context);
        if picked == base.get(context) {
            continue;
        }
        match picked {
            Some(target) => merged.insert(context.clone(), target.clone()),
            None => merged.remove(context),
        };
    }
    merged
}

impl PreferencesWriter {
    /// The Prometheus the user picked for `context`, if any.
    pub fn prometheus(&self, context: &str) -> Option<PrometheusTarget> {
        self.current().prometheus.get(context).cloned()
    }

    /// Records the Prometheus of `context` (`None`: no longer any) and writes it on a new
    /// thread. `None` when nothing changed, when `context` is empty, or when the file keeps
    /// the ones of too many other contexts already (the choice holds for the run).
    pub fn set_prometheus(
        &self,
        context: &str,
        target: Option<&PrometheusTarget>,
    ) -> Option<std::thread::JoinHandle<()>> {
        if context.is_empty() {
            return None;
        }
        self.update(|preferences: &mut Preferences| {
            let targets = &mut preferences.prometheus;
            match target {
                None => {
                    targets.remove(context);
                }
                Some(target) if targets.contains_key(context) || targets.len() < MAX_CONTEXTS => {
                    targets.insert(context.to_string(), target.clone());
                }
                Some(_) => {}
            }
        })
    }
}
