//! The host side of how full the volumes are ([`kd_api::volume_usage`], M19 to M25): when the
//! Prometheus of the context is asked, and what the list and the detail of the claims are told.
//! Private: it uses kd-core.
//!
//! The live host owns one [`VolumeUsageHost`] on its engine thread. Nothing is asked until the UI
//! says that the claims show, with the Service the user picked:
//! - the first read waits [`SETTLE_MS`], so that walking from one object to another asks for where
//!   it stops only. What was read answers at once when it holds the namespaces asked for: the
//!   detail of a claim opened from the list sends nothing;
//! - it is read again every [`REFRESH_MS`] while the claims show;
//! - a read that failed is tried again after [`RETRY_MS`], one that would fail the same way after
//!   [`REFUSED_MS`], unless the user opens the setting meanwhile. The numbers read before stay
//!   until they are [`KEEP_MS`] old: then nothing is shown;
//! - one read at a time.

use std::sync::Arc;

use kd_api::time::DurationMillis;
use kd_api::usage_history::PrometheusTarget;
use kd_api::volume_usage::{ClaimVolume, VolumesState};
use kd_api::{Code, Command, Event, EventMessage, Generation, ObjectKey, Params, UnixMillis};
use kd_core::engine::Engine;
use kd_core::usage_history::{ClaimFacts, MountedClaims, Volumes, VolumesSeen};

use crate::detail::EventSink;
use crate::kinds::KindHost;

const MINUTE_MS: DurationMillis = 60_000;

/// How long the claims must show before they are asked for.
pub(crate) const SETTLE_MS: DurationMillis = 300;

/// The time between two reads.
pub(crate) const REFRESH_MS: DurationMillis = 5 * MINUTE_MS;

/// The time before a read that failed is tried again.
pub(crate) const RETRY_MS: DurationMillis = 2 * MINUTE_MS;

/// How long a Service that would answer the same is left alone.
pub(crate) const REFUSED_MS: DurationMillis = 10 * MINUTE_MS;

/// How long the numbers show without a newer reading.
pub(crate) const KEEP_MS: DurationMillis = 15 * MINUTE_MS;

/// The time between two looks at the claims the Pods mount.
const MOUNTED_MS: DurationMillis = MINUTE_MS / 2;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VolumeUsageTask {
    /// Read the volumes of the claims of `namespaces`; answer a [`VolumeUsageInput`].
    Read {
        /// Number of the read.
        id: u64,
        /// The Service to ask.
        target: PrometheusTarget,
        /// The namespaces; empty: all of them.
        namespaces: Vec<String>,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the I/O side answered to the read `id`.
#[derive(Debug)]
pub(crate) struct VolumeUsageInput {
    /// Number of the read.
    pub(crate) id: u64,
    /// The volumes, or why they cannot be read.
    pub(crate) result: Result<Volumes, (Code, Params)>,
}

/// Whether [`VolumeUsageHost::handle`] takes `command`.
pub(crate) fn is_volume_usage_command(command: &Command) -> bool {
    matches!(command, Command::ShowVolumes { .. } | Command::HideVolumes)
}

/// What shows.
#[derive(Debug)]
struct Shown {
    target: PrometheusTarget,
    namespaces: Vec<String>,
    claim: Option<ClaimVolume>,
    state: VolumesState,
    /// When to read next.
    due: UnixMillis,
    /// The number of the read in flight.
    reading: Option<u64>,
}

/// What was read last.
#[derive(Debug)]
struct Kept {
    target: PrometheusTarget,
    volumes: Arc<Volumes>,
}

/// A Service left alone, until when, and why.
#[derive(Debug)]
struct Refused {
    target: PrometheusTarget,
    namespaces: Vec<String>,
    until: UnixMillis,
    code: Code,
    params: Params,
}

/// How full the volumes of the claims shown are.
#[derive(Debug, Default)]
pub(crate) struct VolumeUsageHost {
    last_id: u64,
    shown: Option<Shown>,
    kept: Option<Kept>,
    refused: Option<Refused>,
    mounted: Arc<MountedClaims>,
    /// When the Pods were last looked at.
    mounted_at: Option<UnixMillis>,
    /// The rows of the list must be filled again.
    fill: bool,
    /// The UI must be told.
    changed: bool,
}

crate::host::forgets!(VolumeUsageHost);

impl VolumeUsageHost {
    /// Nothing shows.
    pub(crate) fn new() -> Self {
        VolumeUsageHost::default()
    }

    /// Takes a command of the UI. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        stale: bool,
        now: UnixMillis,
    ) -> Option<VolumeUsageTask> {
        match command {
            Command::ShowVolumes {
                prometheus,
                namespaces,
                claim,
            } if !stale && prometheus.is_valid() => {
                self.show(prometheus, namespaces, claim.as_ref(), now)
            }
            Command::HideVolumes => self.leave(),
            _ => None,
        }
    }

    fn show(
        &mut self,
        target: &PrometheusTarget,
        namespaces: &[String],
        claim: Option<&ObjectKey>,
        now: UnixMillis,
    ) -> Option<VolumeUsageTask> {
        self.changed = true;
        let claim = claim.map(|key| ClaimVolume {
            key: key.clone(),
            volume: None,
        });
        if let Some(shown) = &mut self.shown
            && shown.target == *target
            && shown.namespaces == namespaces
        {
            shown.claim = claim;
            return None;
        }
        let cancel = self.leave();
        self.changed = true;
        if self
            .kept
            .as_ref()
            .is_some_and(|kept| kept.target != *target)
        {
            self.kept = None;
            self.fill = true;
        }
        let read = self
            .kept
            .as_ref()
            .map(|kept| &kept.volumes)
            .filter(|volumes| volumes.covers(namespaces) && !is_past(volumes.at, now, KEEP_MS));
        let refused = self.refused.as_ref().filter(|refused| {
            refused.target == *target && refused.namespaces == namespaces && refused.until > now
        });
        let (state, due) = match (read, refused) {
            (_, Some(refused)) => (
                VolumesState::Failed {
                    code: refused.code,
                    params: refused.params.clone(),
                },
                refused.until,
            ),
            (Some(volumes), None) => (state_of(volumes), volumes.at.saturating_add(REFRESH_MS)),
            (None, None) => (VolumesState::Reading, now.saturating_add(SETTLE_MS)),
        };
        self.shown = Some(Shown {
            target: target.clone(),
            namespaces: namespaces.to_vec(),
            claim,
            state,
            due,
            reading: None,
        });
        cancel
    }

    /// The claims do not show any more, or others do.
    fn leave(&mut self) -> Option<VolumeUsageTask> {
        self.changed = false;
        let shown = self.shown.take()?;
        shown.reading.map(|_| VolumeUsageTask::Cancel)
    }

    /// The user looks for a Prometheus: the one that refused is worth another try.
    pub(crate) fn setting_opened(&mut self, now: UnixMillis) {
        self.refused = None;
        if let Some(shown) = &mut self.shown
            && matches!(shown.state, VolumesState::Failed { .. })
        {
            shown.due = now;
        }
    }

    /// The session ended: what was in flight is over. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        if let Some(shown) = &mut self.shown
            && shown.reading.take().is_some()
        {
            shown.due = 0;
        }
    }

    /// Whether volumes are on screen, that a read would replace.
    pub(crate) fn holds(&self) -> bool {
        let shown = self.shown.as_ref();
        shown.is_some_and(|shown| matches!(shown.state, VolumesState::Read { .. }))
    }

    /// The read to start now, when one is due and the host is `connected`; and what the rows of
    /// the list are filled with, when it changed.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        connected: bool,
        engine: &Engine,
        kinds: &KindHost,
    ) -> (Option<VolumeUsageTask>, Option<VolumesSeen>) {
        if self
            .kept
            .as_ref()
            .is_some_and(|kept| is_past(kept.volumes.at, now, KEEP_MS))
        {
            self.kept = None;
            self.fill = true;
        }
        if self.shown.is_some() && self.kept.is_some() {
            self.look_at_the_pods(now, engine);
        }
        let seen = || VolumesSeen {
            volumes: self.kept.as_ref().map(|kept| kept.volumes.clone()),
            mounted: self.mounted.clone(),
        };
        let fill = std::mem::take(&mut self.fill).then(seen);
        if let Some(claim) = self.shown.as_mut().and_then(|shown| shown.claim.as_mut()) {
            let volume = seen().of(&claim.key, facts_of(&claim.key, kinds));
            self.changed |= claim.volume != volume;
            claim.volume = volume;
        }
        (self.read_due(now, connected), fill)
    }

    /// Looks again at the claims the Pods mount, from time to time.
    fn look_at_the_pods(&mut self, now: UnixMillis, engine: &Engine) {
        if self
            .mounted_at
            .is_some_and(|at| !is_past(at, now, MOUNTED_MS))
        {
            return;
        }
        self.mounted_at = Some(now);
        let mounted = MountedClaims::of(engine.state(), engine.namespaces_of_pods());
        if *self.mounted != mounted {
            self.mounted = Arc::new(mounted);
            self.fill = true;
        }
    }

    fn read_due(&mut self, now: UnixMillis, connected: bool) -> Option<VolumeUsageTask> {
        let shown = self.shown.as_mut().filter(|shown| {
            connected
                && shown.reading.is_none()
                // Further than any pace: the clock went back.
                && (now >= shown.due || shown.due > now + REFUSED_MS)
        })?;
        self.last_id += 1;
        shown.reading = Some(self.last_id);
        Some(VolumeUsageTask::Read {
            id: self.last_id,
            target: shown.target.clone(),
            namespaces: shown.namespaces.clone(),
        })
    }

    /// Takes what the I/O side answered; an answer nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: VolumeUsageInput, now: UnixMillis) {
        let Some(shown) = self
            .shown
            .as_mut()
            .filter(|shown| shown.reading == Some(input.id))
        else {
            return;
        };
        shown.reading = None;
        self.changed = true;
        match input.result {
            Ok(volumes) => {
                shown.due = now.saturating_add(REFRESH_MS);
                shown.state = state_of(&volumes);
                self.kept = Some(Kept {
                    target: shown.target.clone(),
                    volumes: Arc::new(volumes),
                });
                self.fill = true;
                self.mounted_at = None;
            }
            Err((code, params)) => {
                let wait = if is_lasting(code) {
                    self.refused = Some(Refused {
                        target: shown.target.clone(),
                        namespaces: shown.namespaces.clone(),
                        until: now.saturating_add(REFUSED_MS),
                        code,
                        params: params.clone(),
                    });
                    REFUSED_MS
                } else {
                    RETRY_MS
                };
                shown.due = now.saturating_add(wait);
                shown.state = VolumesState::Failed { code, params };
            }
        }
    }

    /// Tells `sink` where the reading stands when it changed, tagged with `generation`, if it has
    /// room. Returns whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let Some(shown) = self.shown.as_ref().filter(|_| self.changed) else {
            return false;
        };
        let message = EventMessage {
            generation,
            body: Event::VolumesUpdated {
                state: shown.state.clone(),
                claim: shown.claim.clone().map(Box::new),
            },
        };
        self.changed = sink.try_send(message).is_some();
        !self.changed
    }
}

fn state_of(volumes: &Volumes) -> VolumesState {
    VolumesState::Read {
        at: volumes.at,
        none_measured: volumes.knows_nothing(),
    }
}

/// Whether `at` is more than `time` ago. The clock may go back.
pub(crate) fn is_past(at: UnixMillis, now: UnixMillis, time: DurationMillis) -> bool {
    now < at.saturating_sub(time) || now >= at.saturating_add(time)
}

/// What the claim `key` says of its volume: from its object once the detail read it, else from
/// its row.
fn facts_of(key: &ObjectKey, kinds: &KindHost) -> ClaimFacts {
    if let Some(object) = kinds.detail_object(key) {
        return ClaimFacts::of_object(object);
    }
    kinds
        .held_rows()
        .find(|(_, row)| row.key == *key)
        .map_or(ClaimFacts::UNKNOWN, |(columns, row)| {
            ClaimFacts::of_row(row, columns)
        })
}

/// Whether asking again soon would give the same answer.
pub(crate) fn is_lasting(code: Code) -> bool {
    matches!(
        code,
        Code::UsageHistoryForbidden
            | Code::UsageHistoryNotFound
            | Code::UsageHistoryRefused
            | Code::UsageHistoryNotPrometheus
            | Code::UsageHistorySeveralClusters
            | Code::UsageHistoryTooLarge
    )
}

#[cfg(test)]
mod tests;
