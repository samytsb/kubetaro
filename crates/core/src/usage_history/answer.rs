//! What a Prometheus answers to `query_range`: a matrix of numbers written as text, or the
//! reason why there is none.

use std::collections::BTreeMap;

use kd_api::UnixMillis;
use kd_api::text::display_safe;
use kd_api::usage_history::{HistoryPoint, VolumePoint};
use serde::Deserialize;

/// The most characters of the reason a Prometheus gives.
const MAX_REASON_CHARS: usize = 200;

/// One curve: what was measured at each instant. An instant without a number is not there.
pub(super) type Curve = BTreeMap<UnixMillis, f64>;

/// What one answer says.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Answer {
    /// The curve, empty when this Prometheus knows nothing of the object.
    Curve {
        /// Its points.
        curve: Curve,
        /// The curve is the one of a whole Node.
        whole_node: bool,
    },
    /// There is one curve per cluster.
    SeveralClusters,
    /// The Prometheus says why it cannot answer.
    Error(String),
    /// It is not an answer of a Prometheus.
    Unknown,
}

#[derive(Debug, Deserialize)]
struct WireAnswer {
    status: String,
    #[serde(default)]
    data: Option<WireData>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireData {
    #[serde(rename = "resultType")]
    result_type: String,
    #[serde(default)]
    result: Vec<WireSeries>,
}

#[derive(Debug, Deserialize)]
struct WireSeries {
    #[serde(default)]
    metric: WireMetric,
    /// `[seconds, "value"]`.
    #[serde(default)]
    values: Vec<(f64, String)>,
}

#[derive(Debug, Default, Deserialize)]
struct WireMetric {
    #[serde(default)]
    cluster: String,
    #[serde(default)]
    id: String,
}

/// Reads `body`.
pub(super) fn read(body: &[u8]) -> Answer {
    let Ok(answer) = serde_json::from_slice::<WireAnswer>(body) else {
        return Answer::Unknown;
    };
    match (answer.status.as_str(), answer.data) {
        ("success", Some(data)) if data.result_type == "matrix" => curve_of(data.result),
        ("error", _) => Answer::Error(reason(answer.error.as_deref().unwrap_or_default())),
        _ => Answer::Unknown,
    }
}

/// The curve of the series that count: those of the whole Node when it is measured, else the
/// sums of the containers.
fn curve_of(series: Vec<WireSeries>) -> Answer {
    let measured: Vec<(WireMetric, Curve)> = series
        .into_iter()
        .map(|series| (series.metric, points(&series.values)))
        .filter(|(_, points)| !points.is_empty())
        .collect();
    let whole_node = measured.iter().any(|(metric, _)| metric.id == "/");
    let mut counted = measured
        .into_iter()
        .filter(|(metric, _)| (metric.id == "/") == whole_node);
    let Some((first, mut curve)) = counted.next() else {
        return Answer::Curve {
            curve: Curve::new(),
            whole_node: false,
        };
    };
    for (metric, points) in counted {
        if metric.cluster != first.cluster {
            return Answer::SeveralClusters;
        }
        curve.extend(points);
    }
    Answer::Curve { curve, whole_node }
}

/// The numbers of one series; what is not one (`NaN`, `+Inf`) is a hole.
pub(super) fn points(values: &[(f64, String)]) -> Curve {
    values
        .iter()
        .filter_map(|(seconds, value)| {
            let value: f64 = value.parse().ok()?;
            (seconds.is_finite() && value.is_finite() && value >= 0.0)
                .then_some(((seconds * 1_000.0).round() as UnixMillis, value))
        })
        .collect()
}

/// The reason a Prometheus gives, on one line, ready to be shown.
pub(crate) fn reason(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = display_safe(&line);
    match clean.char_indices().nth(MAX_REASON_CHARS) {
        Some((end, _)) => format!("{}…", &clean[..end]),
        None => clean.into_owned(),
    }
}

/// The points of the two curves, the oldest first.
pub(super) fn merge(cpu: &Curve, memory: &Curve) -> Vec<HistoryPoint> {
    let mut points: BTreeMap<UnixMillis, HistoryPoint> = BTreeMap::new();
    let empty = |at: UnixMillis| HistoryPoint {
        at,
        cpu_milli: None,
        memory_mib: None,
    };
    for (at, cores) in cpu {
        points.entry(*at).or_insert_with(|| empty(*at)).cpu_milli = Some(whole(cores * 1_000.0));
    }
    for (at, bytes) in memory {
        points.entry(*at).or_insert_with(|| empty(*at)).memory_mib =
            Some(whole(bytes / (1024.0 * 1024.0)));
    }
    points.into_values().collect()
}

/// The points of the bytes used on a volume, the oldest first.
pub(super) fn volume_points(used: &Curve) -> Vec<VolumePoint> {
    used.iter()
        .map(|(at, bytes)| VolumePoint {
            at: *at,
            used: whole_bytes(*bytes),
        })
        .collect()
}

/// The nearest whole number of bytes; `as` keeps a number too large at the largest one.
pub(super) fn whole_bytes(value: f64) -> u64 {
    value.round() as u64
}

/// The nearest whole number; a number too large for it is the largest one (`as` saturates).
fn whole(value: f64) -> u32 {
    value.round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(result: &str) -> Vec<u8> {
        format!(r#"{{"status":"success","data":{{"resultType":"matrix","result":{result}}}}}"#)
            .into_bytes()
    }

    #[test]
    fn the_numbers_are_read_and_what_is_not_one_is_a_hole() {
        let body = matrix(
            r#"[{"metric":{},"values":[[1794681000,"0.25"],[1794681060,"NaN"],[1794681120,"+Inf"],[1794681180.5,"1e-1"],[1794681240,"-1"],[1794681300,"x"]]}]"#,
        );
        let Answer::Curve { curve, whole_node } = read(&body) else {
            panic!("a curve");
        };
        assert!(!whole_node);
        assert_eq!(
            curve.into_iter().collect::<Vec<_>>(),
            [(1_794_681_000_000, 0.25), (1_794_681_180_500, 0.1)]
        );
    }

    #[test]
    fn nothing_known_is_an_empty_curve() {
        let nothing = Answer::Curve {
            curve: Curve::new(),
            whole_node: false,
        };
        assert_eq!(read(&matrix("[]")), nothing);
        // Only holes.
        assert_eq!(
            read(&matrix(r#"[{"metric":{"id":"/"},"values":[[1,"NaN"]]}]"#)),
            nothing
        );
    }

    #[test]
    fn the_whole_node_goes_before_its_containers() {
        let body = matrix(
            r#"[{"metric":{},"values":[[60,"1"]]},{"metric":{"id":"/"},"values":[[60,"2"],[120,"3"]]}]"#,
        );
        let Answer::Curve { curve, whole_node } = read(&body) else {
            panic!("a curve");
        };
        assert!(whole_node);
        assert_eq!(
            curve.into_iter().collect::<Vec<_>>(),
            [(60_000, 2.0), (120_000, 3.0)]
        );
    }

    #[test]
    fn two_clusters_are_never_added_up() {
        let two = r#"[{"metric":{"cluster":"a"},"values":[[60,"1"]]},{"metric":{"cluster":"b"},"values":[[60,"2"]]}]"#;
        assert_eq!(read(&matrix(two)), Answer::SeveralClusters);
        // One that says nothing of the object does not count.
        let one = r#"[{"metric":{"cluster":"a"},"values":[[60,"1"]]},{"metric":{"cluster":"b"},"values":[]}]"#;
        assert!(matches!(read(&matrix(one)), Answer::Curve { .. }));
    }

    #[test]
    fn a_refusal_gives_its_reason_on_one_line() {
        let long = "x".repeat(500);
        let body = serde_json::json!({
            "status": "error",
            "errorType": "execution",
            "error": format!("query\u{202e} processing\nwould load {long}"),
        });
        let Answer::Error(reason) = read(body.to_string().as_bytes()) else {
            panic!("a reason");
        };
        assert!(reason.starts_with("query processing would load xxx"));
        assert_eq!(reason.chars().count(), MAX_REASON_CHARS + 1);
    }

    #[test]
    fn anything_else_is_not_a_prometheus() {
        for body in [
            "",
            "<html>Grafana</html>",
            "[]",
            "{}",
            r#"{"kind":"Status","status":"Failure","code":404}"#,
            r#"{"status":"success"}"#,
            r#"{"status":"success","data":{"resultType":"vector","result":[]}}"#,
            r#"{"status":"success","data":{"resultType":"matrix","result":[{"values":[[1,2,3]]}]}}"#,
        ] {
            assert_eq!(read(body.as_bytes()), Answer::Unknown, "{body}");
        }
    }

    #[test]
    fn the_curves_share_their_instants() {
        let cpu = Curve::from([(0, 0.2504), (60_000, 1.5)]);
        let memory = Curve::from([(60_000, 3.0 * 1024.0 * 1024.0), (120_000, 1e30)]);
        let points = merge(&cpu, &memory);
        assert_eq!(
            points
                .iter()
                .map(|point| (point.at, point.cpu_milli, point.memory_mib))
                .collect::<Vec<_>>(),
            [
                (0, Some(250), None),
                (60_000, Some(1_500), Some(3)),
                (120_000, None, Some(u32::MAX)),
            ]
        );
    }
}
