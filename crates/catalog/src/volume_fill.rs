//! Keys of how full the volumes of the claims are (`kd_api::volume_usage`, M19 to M25): the two
//! columns of their list, the first section of the detail of one, and what is said when nothing
//! was measured.
//!
//! A sentence of [`keys::WHEN`] is followed by the pace it is counted from
//! ([`keys::PACE`], [`keys::PACE_SINCE`]), after a comma. No sentence ends with a point: the
//! tooltips put several together.

/// Catalog keys. [`ALL_KEYS`] lists them all.
pub mod keys {
    /// "{count} days" (counted), after "in" or "≈".
    pub const DAYS: &str = "volume_fill.days";
    /// "Prometheus kept nothing of this volume over this period."
    pub const EMPTY: &str = "volume_fill.empty";
    /// "Full: nothing is left".
    pub const FULL: &str = "volume_fill.full";
    /// "No inode left: no file can be created".
    pub const FULL_INODES: &str = "volume_fill.full_inodes";
    /// "Full", in the place of the time left.
    pub const FULL_SHORT: &str = "volume_fill.full_short";
    /// "{count} hours" (counted).
    pub const HOURS: &str = "volume_fill.hours";
    /// "Inodes": the name of their line under the chart.
    pub const INODES: &str = "volume_fill.inodes";
    /// "{amount} inodes".
    pub const INODES_AMOUNT: &str = "volume_fill.inodes_amount";
    /// "It grows, and will not be full within a month".
    pub const LATER: &str = "volume_fill.later";
    /// "This Prometheus keeps no measure of the volumes…"
    pub const NO_MEASURE: &str = "volume_fill.no_measure";
    /// "Not measured: this claim has no volume yet".
    pub const NOT_BOUND: &str = "volume_fill.not_bound";
    /// "Not measured: the app does not read the Pods of this namespace…"
    pub const NOT_KNOWN: &str = "volume_fill.not_known";
    /// "Not measured: no running Pod mounts this volume".
    pub const NOT_MOUNTED: &str = "volume_fill.not_mounted";
    /// "{used} of {total} ({share})", after its name.
    pub const OF: &str = "volume_fill.of";
    /// "at the pace of the last 24 h".
    pub const PACE: &str = "volume_fill.pace";
    /// "at the pace seen since the clean-up at {time}".
    pub const PACE_SINCE: &str = "volume_fill.pace_since";
    /// "choose a Prometheus…": opens the setting.
    pub const PICK: &str = "volume_fill.pick";
    /// "Only a Prometheus knows how full this volume is:": before [`PICK`], in a detail.
    pub const PICK_DETAIL: &str = "volume_fill.pick_detail";
    /// "Not measured: it is a raw block device…"
    pub const RAW_BLOCK: &str = "volume_fill.raw_block";
    /// "Measures the whole disk, shared with other volumes".
    pub const SHARED_DISK: &str = "volume_fill.shared_disk";
    /// "Not measured: its storage does not give this number, or its Pod just started".
    pub const SILENT: &str = "volume_fill.silent";
    /// "Size": the line at the top of the chart.
    pub const SIZE: &str = "volume_fill.size";
    /// "Read from {service}…": the tooltip of the word that says where the curve comes from.
    pub const SOURCE_HINT: &str = "volume_fill.source_hint";
    /// "Space": the name of the line of the bytes, under the chart of a volume that runs out of
    /// inodes.
    pub const SPACE: &str = "volume_fill.space";
    /// "It does not grow".
    pub const STEADY: &str = "volume_fill.steady";
    /// "How full it is": the title of the section.
    pub const TITLE: &str = "volume_fill.title";
    /// "Not measured for long enough to give a date".
    pub const TOO_SOON: &str = "volume_fill.too_soon";
    /// "Cleaned up at {time}: too soon to give a date".
    pub const TOO_SOON_SINCE: &str = "volume_fill.too_soon_since";
    /// "It fills by leaps: no date would be right".
    pub const UNEVEN: &str = "volume_fill.uneven";
    /// "{used} used, on storage that gives no size".
    pub const USED_ALONE: &str = "volume_fill.used_alone";
    /// "{used} used of {total}, {left} left".
    pub const USED_OF: &str = "volume_fill.used_of";
    /// "Full in about {duration}".
    pub const WHEN: &str = "volume_fill.when";
    /// "Out of inodes in about {duration}".
    pub const WHEN_INODES: &str = "volume_fill.when_inodes";
    /// "How full the volumes are:": over the list that has no number, before [`PICK`],
    /// [`WORD_FAILED`] or [`WORD_NONE`].
    pub const WORD: &str = "volume_fill.word";
    /// "Prometheus cannot be read".
    pub const WORD_FAILED: &str = "volume_fill.word_failed";
    /// "not measured by this Prometheus".
    pub const WORD_NONE: &str = "volume_fill.word_none";
}

/// Every key of [`keys`] (counted keys without their suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::DAYS,
    keys::EMPTY,
    keys::FULL,
    keys::FULL_INODES,
    keys::FULL_SHORT,
    keys::HOURS,
    keys::INODES,
    keys::INODES_AMOUNT,
    keys::LATER,
    keys::NO_MEASURE,
    keys::NOT_BOUND,
    keys::NOT_KNOWN,
    keys::NOT_MOUNTED,
    keys::OF,
    keys::PACE,
    keys::PACE_SINCE,
    keys::PICK,
    keys::PICK_DETAIL,
    keys::RAW_BLOCK,
    keys::SHARED_DISK,
    keys::SILENT,
    keys::SIZE,
    keys::SOURCE_HINT,
    keys::SPACE,
    keys::STEADY,
    keys::TITLE,
    keys::TOO_SOON,
    keys::TOO_SOON_SINCE,
    keys::UNEVEN,
    keys::USED_ALONE,
    keys::USED_OF,
    keys::WHEN,
    keys::WHEN_INODES,
    keys::WORD,
    keys::WORD_FAILED,
    keys::WORD_NONE,
];
