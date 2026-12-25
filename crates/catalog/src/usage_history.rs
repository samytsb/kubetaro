//! Keys of the past of the CPU and memory (`kd_api::usage_history`, M6 to M10): the charts
//! of a detail with their periods, and the setting that picks the Prometheus of a context.

/// Catalog keys. [`ALL_KEYS`] lists them all.
pub mod keys {
    /// "Above the chart…": the tooltip of the arrow after a limit or a request that is too
    /// far over the curve to be drawn with it.
    pub const ABOVE: &str = "usage_history.above";
    /// "Sum of the containers…": the curve of a Node this Prometheus keeps no total for.
    pub const CONTAINERS_ONLY: &str = "usage_history.containers_only";
    /// "Prometheus kept nothing of this object over this period."
    pub const EMPTY: &str = "usage_history.empty";
    /// "Peak": the highest point of the curve, before its value and its time.
    pub const PEAK: &str = "usage_history.peak";
    /// "Asking Prometheus…"
    pub const READING: &str = "usage_history.reading";
    /// "Prometheus history…": the entry of the "⋯" menu and of the palette that opens the setting.
    pub const SETTING: &str = "usage_history.setting_open";
    /// "Kubetaro goes through the API server…": what the app asks the Prometheus, and when.
    pub const SETTING_ASKS: &str = "usage_history.setting_asks";
    /// "Found": before the Services that look like a Prometheus.
    pub const SETTING_FOUND: &str = "usage_history.setting_found";
    /// "Its namespace, its name and its port…": under the field of the Service.
    pub const SETTING_HINT: &str = "usage_history.setting_hint";
    /// "The charts of the CPU and memory go back…": under the title of the setting.
    pub const SETTING_INTRO: &str = "usage_history.setting_intro";
    /// "Write it like …": the text of the field is not a Service and its port.
    pub const SETTING_INVALID: &str = "usage_history.setting_invalid";
    /// "Open a context first…": the choice belongs to a context.
    pub const SETTING_NEEDS_CONTEXT: &str = "usage_history.setting_needs_context";
    /// "No Service of the cluster looks like a Prometheus."
    pub const SETTING_NONE: &str = "usage_history.setting_none";
    /// "Looking through the Services of the cluster…"
    pub const SETTING_SEARCHING: &str = "usage_history.setting_searching";
    /// "Service": the label of the field.
    pub const SETTING_SERVICE: &str = "usage_history.setting_service";
    /// "Prometheus history": the title of the setting.
    pub const SETTING_TITLE: &str = "usage_history.setting_title";
    /// "Turn off": the charts are again those of metrics-server alone.
    pub const SETTING_TURN_OFF: &str = "usage_history.setting_turn_off";
    /// "Use": keeps the Service for the context.
    pub const SETTING_USE: &str = "usage_history.setting_use";
    /// "Read from {service}…": the tooltip of the word that says where a curve comes from.
    pub const SOURCE_HINT: &str = "usage_history.source_hint";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::ABOVE,
    keys::CONTAINERS_ONLY,
    keys::EMPTY,
    keys::PEAK,
    keys::READING,
    keys::SETTING,
    keys::SETTING_ASKS,
    keys::SETTING_FOUND,
    keys::SETTING_HINT,
    keys::SETTING_INTRO,
    keys::SETTING_INVALID,
    keys::SETTING_NEEDS_CONTEXT,
    keys::SETTING_NONE,
    keys::SETTING_SEARCHING,
    keys::SETTING_SERVICE,
    keys::SETTING_TITLE,
    keys::SETTING_TURN_OFF,
    keys::SETTING_USE,
    keys::SOURCE_HINT,
];
