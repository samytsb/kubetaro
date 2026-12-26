//! The CPU and memory of the past, as the Prometheus of the cluster kept them (rules M6 to
//! M10 of `docs/behaviour.md`).
//!
//! metrics-server only knows the present ([`crate::usage`]). A cluster that runs a
//! Prometheus, or a server that answers like one, knows the past too: once the user picked
//! its Service for a context ([`PrometheusTarget`]), the charts of a Pod, a Node and a
//! workload go back one hour, 24 hours or 7 days.
//!
//! - The UI says what it shows with [`crate::Command::ShowUsageHistory`], with the Service
//!   the user picked, and [`crate::Command::HideUsageHistory`] when the charts are gone. The
//!   host asks nothing by itself: without a Service there is no command, and no request.
//! - The host answers with [`crate::Event::UsageHistoryUpdated`], at once and then again at
//!   a slow pace while the charts show.
//! - [`crate::Command::FindPrometheus`] lists the Services that look like a Prometheus
//!   ([`crate::Event::PrometheusFound`]).
//!
//! The numbers stay in memory. They are never stored nor sent to the assistant.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::overview::OverviewRange;
use crate::port_forward::is_port_number;
use crate::time::{DurationMillis, UnixMillis};
use crate::usage::Resource;

const MINUTE_MS: DurationMillis = 60_000;

/// The longest text [`PrometheusTarget::parse`] reads.
pub const MAX_TARGET_BYTES: usize = 512;

/// The time between two points of a curve: a minute, ten minutes or an hour.
pub fn step_ms(range: OverviewRange) -> DurationMillis {
    match range {
        OverviewRange::Hour => MINUTE_MS,
        OverviewRange::Day => 10 * MINUTE_MS,
        OverviewRange::Week => 60 * MINUTE_MS,
    }
}

/// The Service of a cluster that answers like a Prometheus. Written
/// `monitoring/prometheus-operated:9090`, with a path after it when the server has a prefix
/// (`monitoring/vmselect:8481/select/0/prometheus`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrometheusTarget {
    /// The namespace of the Service.
    pub namespace: String,
    /// The Service.
    pub service: String,
    /// Its port: a number or a name.
    pub port: String,
    /// The prefix of its paths, without a slash at its ends; empty for most.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
}

impl PrometheusTarget {
    /// Reads `namespace/service:port` or `namespace/service:port/path`. `None` when a part
    /// is missing or is not a name Kubernetes accepts: every part goes into a path of the
    /// API server.
    pub fn parse(text: &str) -> Option<PrometheusTarget> {
        let text = text.trim();
        if text.len() > MAX_TARGET_BYTES {
            return None;
        }
        let (namespace, rest) = text.split_once('/')?;
        let (address, path) = rest.split_once('/').unwrap_or((rest, ""));
        let (service, port) = address.split_once(':')?;
        let target = PrometheusTarget {
            namespace: namespace.to_string(),
            service: service.to_string(),
            port: port.to_string(),
            path: path.trim_matches('/').to_string(),
        };
        target.is_valid().then_some(target)
    }

    /// Whether every part can go into a path as it is.
    pub fn is_valid(&self) -> bool {
        // The name of a port has a letter.
        let port = if self.port.bytes().all(|byte| byte.is_ascii_digit()) {
            is_port_number(&self.port)
        } else {
            is_label(&self.port, 15)
        };
        port && is_label(&self.namespace, 63)
            && is_label(&self.service, 63)
            && (self.path.is_empty() || self.path.split('/').all(is_segment))
    }
}

impl fmt::Display for PrometheusTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}:{}", self.namespace, self.service, self.port)?;
        if !self.path.is_empty() {
            write!(f, "/{}", self.path)?;
        }
        Ok(())
    }
}

/// Whether `text` is a DNS label of at most `longest` letters, as Kubernetes names a
/// namespace, a Service or a port.
fn is_label(text: &str, longest: usize) -> bool {
    !text.is_empty()
        && text.len() <= longest
        && !text.starts_with('-')
        && !text.ends_with('-')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Whether `text` is one step of a path that needs no escape, and does not climb.
fn is_segment(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

/// What was used at one instant of the past. `None`: not measured then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryPoint {
    /// The end of the time the point stands for.
    pub at: UnixMillis,
    /// Thousandths of a core: the mean since the point before.
    pub cpu_milli: Option<u32>,
    /// MiB: the highest since the point before.
    pub memory_mib: Option<u32>,
}

impl HistoryPoint {
    /// The amount of `resource`.
    pub fn of(&self, resource: Resource) -> Option<u32> {
        match resource {
            Resource::Cpu => self.cpu_milli,
            Resource::Memory => self.memory_mib,
        }
    }
}

/// The past of one object over one period.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UsageHistory {
    /// The points where something was measured, the oldest first.
    pub points: Vec<HistoryPoint>,
    /// The time between two points: a longer one is a hole.
    pub step: DurationMillis,
    /// The curve of a Node adds up its containers: this Prometheus does not keep what the
    /// whole Node uses, the system included, which is what metrics-server measures.
    #[serde(default)]
    pub containers_only: bool,
    /// The bytes used on the volume of a PersistentVolumeClaim, the oldest first (M23): it has
    /// neither CPU nor memory, and the other objects have none of these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volume: Vec<VolumePoint>,
}

/// The bytes used on a volume at one instant of the past.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumePoint {
    /// The instant.
    pub at: UnixMillis,
    /// The bytes used.
    pub used: u64,
}

/// Where the past of the object shown stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HistoryState {
    /// The Prometheus is being asked for the first time.
    Reading,
    /// It answered. Without a point: it knows nothing of the object over this period.
    Read {
        /// The curves.
        history: UsageHistory,
    },
    /// It cannot be read.
    Failed {
        /// Why (`usage_history.*`, or a connection code).
        code: Code,
        /// Its parameters: the Service, the `kubectl auth can-i` command of a 403.
        #[serde(default)]
        params: Params,
    },
}

/// The Services that look like a Prometheus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PrometheusSearch {
    /// The Services are being listed.
    Searching,
    /// They were listed.
    Found {
        /// Those that look like a Prometheus, the most likely first.
        targets: Vec<PrometheusTarget>,
    },
    /// They cannot be listed.
    Failed {
        /// Why.
        code: Code,
        /// Its parameters.
        #[serde(default)]
        params: Params,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_is_written_as_people_write_it() {
        let target = PrometheusTarget::parse(" monitoring/prometheus-operated:9090 ")
            .expect("a Service and its port");
        assert_eq!(target.namespace, "monitoring");
        assert_eq!(target.service, "prometheus-operated");
        assert_eq!(target.port, "9090");
        assert_eq!(target.to_string(), "monitoring/prometheus-operated:9090");

        let prefixed = PrometheusTarget::parse("vm/vmselect:http/select/0/prometheus/")
            .expect("a prefix and the name of a port");
        assert_eq!(prefixed.path, "select/0/prometheus");
        assert_eq!(
            PrometheusTarget::parse(&prefixed.to_string()),
            Some(prefixed)
        );
    }

    #[test]
    fn what_could_leave_the_path_of_the_service_is_refused() {
        for text in [
            "",
            "prometheus",
            "monitoring/prometheus",
            "monitoring/prometheus:",
            "monitoring/prometheus:0",
            "monitoring/prometheus:+9090",
            "monitoring/prometheus:70000",
            "monitoring/:9090",
            "/prometheus:9090",
            "Monitoring/prometheus:9090",
            "monitoring/prometheus:9090/../../secrets",
            "monitoring/prometheus:9090/a//b",
            "monitoring/prometheus:9090/a?b=c",
            "monitoring/prometheus:9090/a%2fb",
            "monitoring/prom etheus:9090",
            "http://prometheus.example.com:9090",
            "monitoring/prometheus:9090:9091",
        ] {
            assert_eq!(PrometheusTarget::parse(text), None, "{text}");
        }
        let long = format!("monitoring/prometheus:9090/{}", "a".repeat(600));
        assert_eq!(PrometheusTarget::parse(&long), None);
    }
}
