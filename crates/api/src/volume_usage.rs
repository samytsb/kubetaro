//! How full the volumes of the PersistentVolumeClaims are, and in how long they will be
//! (rules M19 to M25 of `docs/behaviour.md`).
//!
//! The kubelet measures a volume on the Node where a Pod mounts it, and the Prometheus the
//! user picked for the context ([`PrometheusTarget`]) keeps those numbers. Nothing else is
//! asked: never the kubelet itself.
//!
//! - The UI says what it shows with [`crate::Command::ShowVolumes`] (the list of the claims, or
//!   the detail of one) and [`crate::Command::HideVolumes`] when it is gone. Without a Service
//!   there is no command, and no request.
//! - The host answers with [`crate::Event::VolumesUpdated`], and writes the numbers into the rows
//!   of the claims ([`crate::resources::GenericRow::volume`]).
//! - The curve of the detail comes with the history of the object
//!   ([`crate::usage_history::UsageHistory::volume`]).
//! - The volumes nearly full are problems ([`crate::issues::IssueReason::VolumeNearlyFull`]). The
//!   UI says which Service to ask with [`crate::Command::WatchVolumes`], whatever shows.
//!
//! The numbers stay in memory. They are never stored nor sent to the assistant.

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::key::ObjectKey;
use crate::time::UnixMillis;

/// From this share of its size on, in thousandths, a volume is nearly full (M19): the same as a
/// Pod near its limit (M2).
pub const NEARLY_FULL_PERMILLE: u32 = 900;

/// From this share on, in thousandths, a volume nearly full is a critical problem (I3).
pub const CRITICAL_PERMILLE: u32 = 970;

/// What fills a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeLimit {
    /// Its bytes.
    Bytes,
    /// Its inodes: the number of files it can hold.
    Inodes,
}

/// So much used, of so much.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Filled {
    /// Used.
    pub used: u64,
    /// What there is, the free part included.
    pub total: u64,
}

impl Filled {
    /// The share used, in thousandths: 1 000 at most.
    pub fn permille(&self) -> u32 {
        if self.total == 0 {
            return 0;
        }
        let share = u128::from(self.used) * 1_000 / u128::from(self.total);
        u32::try_from(share.min(1_000)).unwrap_or(1_000)
    }

    /// What is left.
    pub fn left(&self) -> u64 {
        self.total.saturating_sub(self.used)
    }
}

/// In how long a volume is full, at the pace of the last 24 hours (M22).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "forecast", rename_all = "snake_case")]
pub enum Forecast {
    /// Nothing is left.
    Full {
        /// Of what.
        limit: VolumeLimit,
    },
    /// Full in about so many hours.
    In {
        /// Hours, rounded; 0 for less than half of one.
        hours: u32,
        /// What is full first.
        limit: VolumeLimit,
        /// The clean-up the pace is counted since; `None`: the last 24 hours, or what was
        /// measured of them.
        since: Option<UnixMillis>,
    },
    /// It grows or moves by leaps: no date can be given.
    Uneven,
    /// It was not measured for long enough.
    TooSoon {
        /// The clean-up that made it start again.
        since: Option<UnixMillis>,
    },
    /// It grows, and is not full before a month.
    Later,
    /// It does not grow.
    Steady,
}

/// What the Node measured of a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VolumeMeter {
    /// The bytes used.
    pub used: u64,
    /// The bytes its Pods can write, used and free together. `None`: a file system without an
    /// end.
    pub size: Option<u64>,
    /// The inodes, when the file system counts them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inodes: Option<Filled>,
    /// In how long it is full. `None`: nothing to fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast: Option<Forecast>,
    /// The numbers are those of the disk behind, which other claims share (M21).
    #[serde(default)]
    pub shared_disk: bool,
}

impl VolumeMeter {
    /// Its bytes, when it has a size.
    pub fn bytes(&self) -> Option<Filled> {
        self.size.map(|total| Filled {
            used: self.used,
            total,
        })
    }

    /// The fuller of its bytes and its inodes, the bytes when they are as full.
    pub fn fullest(&self) -> Option<(VolumeLimit, Filled)> {
        let bytes = self.bytes().map(|filled| (VolumeLimit::Bytes, filled));
        let inodes = self.inodes.map(|filled| (VolumeLimit::Inodes, filled));
        match (bytes, inodes) {
            (Some(bytes), Some(inodes)) if inodes.1.permille() > bytes.1.permille() => Some(inodes),
            (bytes, inodes) => bytes.or(inodes),
        }
    }

    /// The share of the fuller one, in thousandths.
    pub fn permille(&self) -> Option<u32> {
        self.fullest().map(|(_, filled)| filled.permille())
    }

    /// Whether it is nearly full ([`NEARLY_FULL_PERMILLE`]).
    pub fn is_nearly_full(&self) -> bool {
        self.permille()
            .is_some_and(|share| share >= NEARLY_FULL_PERMILLE)
    }
}

/// Why a volume has no number (M20).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unmeasured {
    /// The claim has no volume yet.
    Unbound,
    /// No Pod that runs mounts it.
    Unmounted,
    /// A raw block device: only its Pod knows what it holds.
    Block,
    /// A Pod mounts it: its driver gives no measure, or the Pod just started.
    Silent,
    /// The app does not hold the Pods, and cannot tell.
    Unknown,
}

/// What is known of the volume of a claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "volume", rename_all = "snake_case")]
pub enum VolumeUse {
    /// It was measured.
    Measured(VolumeMeter),
    /// It was not.
    Unmeasured {
        /// Why.
        why: Unmeasured,
    },
}

impl VolumeUse {
    /// Its numbers.
    pub fn meter(&self) -> Option<&VolumeMeter> {
        match self {
            VolumeUse::Measured(meter) => Some(meter),
            VolumeUse::Unmeasured { .. } => None,
        }
    }

    /// What the list sorts by to have what is full the soonest first: the hours left. Without a
    /// date, it comes after all the others.
    pub fn soonest(&self) -> u32 {
        match self.meter().and_then(|meter| meter.forecast) {
            Some(Forecast::Full { .. }) => 0,
            Some(Forecast::In { hours, .. }) => hours.saturating_add(1),
            _ => u32::MAX,
        }
    }

    /// What the list sorts by: the share, then the bytes. What was not measured, or has no end,
    /// is under all the others.
    pub fn sort_key(&self) -> Option<(Option<u32>, u64)> {
        self.meter().map(|meter| (meter.permille(), meter.used))
    }
}

/// Where the reading of the volumes stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum VolumesState {
    /// The Prometheus is being asked for the first time.
    Reading,
    /// It answered.
    Read {
        /// The time the numbers are of.
        at: UnixMillis,
        /// It keeps the measure of no volume at all. Only known when it was asked for every
        /// namespace.
        none_measured: bool,
    },
    /// It cannot be read. The rows keep the numbers read before for a while.
    Failed {
        /// Why (`usage_history.*`, or a connection code).
        code: Code,
        /// Its parameters: the Service, the `kubectl auth can-i` command of a 403.
        #[serde(default)]
        params: Params,
    },
}

/// The volume of the claim whose detail shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimVolume {
    /// The claim.
    pub key: ObjectKey,
    /// What is known of it; `None` until something is.
    pub volume: Option<VolumeUse>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meter(used: u64, size: Option<u64>, inodes: Option<Filled>) -> VolumeMeter {
        VolumeMeter {
            used,
            size,
            inodes,
            forecast: None,
            shared_disk: false,
        }
    }

    #[test]
    fn the_fuller_of_the_bytes_and_the_inodes_counts() {
        let files = |used| Some(Filled { used, total: 1_000 });
        let volume = meter(120, Some(1_000), files(950));
        assert_eq!(volume.permille(), Some(950));
        assert_eq!(
            volume.fullest().map(|(limit, _)| limit),
            Some(VolumeLimit::Inodes)
        );
        assert!(volume.is_nearly_full());
        let volume = meter(899, Some(1_000), files(899));
        assert_eq!(
            volume.fullest().map(|(limit, _)| limit),
            Some(VolumeLimit::Bytes)
        );
        assert!(!volume.is_nearly_full());
        // Without an end, only its files can run out.
        assert_eq!(meter(5, None, None).permille(), None);
        assert_eq!(meter(5, None, files(10)).permille(), Some(10));
    }

    #[test]
    fn a_share_never_goes_over_the_whole_nor_overflows() {
        let share = |used, total| Filled { used, total }.permille();
        assert_eq!(share(u64::MAX, u64::MAX), 1_000);
        assert_eq!(share(12, 10), 1_000);
        assert_eq!(share(1, 0), 0);
        assert_eq!(
            Filled {
                used: 12,
                total: 10
            }
            .left(),
            0
        );
    }

    #[test]
    fn what_was_not_measured_is_under_an_empty_volume() {
        let empty = VolumeUse::Measured(meter(0, Some(10), None));
        let endless = VolumeUse::Measured(meter(1 << 40, None, None));
        let silent = VolumeUse::Unmeasured {
            why: Unmeasured::Silent,
        };
        assert!(empty.sort_key() > endless.sort_key());
        assert!(endless.sort_key() > silent.sort_key());
    }

    #[test]
    fn the_soonest_full_comes_first_and_no_date_last() {
        let volume = |forecast| {
            VolumeUse::Measured(VolumeMeter {
                forecast,
                ..meter(1, Some(10), None)
            })
            .soonest()
        };
        let limit = VolumeLimit::Bytes;
        let at = |hours| {
            volume(Some(Forecast::In {
                hours,
                limit,
                since: None,
            }))
        };
        assert!(volume(Some(Forecast::Full { limit })) < at(0));
        assert!(at(0) < at(31) && at(31) < at(290));
        assert!(at(720) < volume(Some(Forecast::Steady)));
        assert_eq!(volume(None), volume(Some(Forecast::Uneven)));
    }
}
