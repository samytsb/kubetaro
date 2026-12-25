//! What a Prometheus answers to `query`: one number for each container, or why there is none.

use serde::Deserialize;

use crate::usage_history::reason;

/// One number.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Sample {
    pub(super) namespace: String,
    pub(super) owner: String,
    pub(super) container: String,
    pub(super) value: f64,
}

/// What one answer says.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Answer {
    /// The numbers. A container that is not there was not measured.
    Numbers(Vec<Sample>),
    /// They are the ones of several clusters.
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
    result: Vec<WireSample>,
}

#[derive(Debug, Deserialize)]
struct WireSample {
    #[serde(default)]
    metric: WireMetric,
    /// `[seconds, "value"]`.
    #[serde(default)]
    value: Option<(f64, String)>,
}

#[derive(Debug, Default, Deserialize)]
struct WireMetric {
    #[serde(default)]
    cluster: String,
    #[serde(default)]
    namespace: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    container: String,
}

/// Reads `body`.
pub(super) fn read(body: &[u8]) -> Answer {
    let Ok(answer) = serde_json::from_slice::<WireAnswer>(body) else {
        return Answer::Unknown;
    };
    match (answer.status.as_str(), answer.data) {
        ("success", Some(data)) if data.result_type == "vector" => numbers(data.result),
        ("error", _) => Answer::Error(reason(answer.error.as_deref().unwrap_or_default())),
        _ => Answer::Unknown,
    }
}

fn numbers(samples: Vec<WireSample>) -> Answer {
    let mut kept: Vec<Sample> = Vec::with_capacity(samples.len());
    let mut cluster: Option<String> = None;
    for WireSample { metric, value } in samples {
        // What is not a number (`NaN`, `+Inf`) was not measured.
        let Some(value) = value
            .and_then(|(_, text)| text.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
        else {
            continue;
        };
        if *cluster.get_or_insert_with(|| metric.cluster.clone()) != metric.cluster {
            return Answer::SeveralClusters;
        }
        // Nobody completed the name of its Pod: no workload of the page has it.
        if metric.owner.is_empty() {
            continue;
        }
        kept.push(Sample {
            namespace: metric.namespace,
            owner: metric.owner,
            container: metric.container,
            value,
        });
    }
    Answer::Numbers(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vector(result: &str) -> Vec<u8> {
        format!(r#"{{"status":"success","data":{{"resultType":"vector","result":{result}}}}}"#)
            .into_bytes()
    }

    #[test]
    fn a_number_comes_with_its_labels_and_what_is_not_one_is_left() {
        let body = vector(
            r#"[{"metric":{"namespace":"shop","owner":"r/web","container":"app"},"value":[1794681000,"0.165"]},
                {"metric":{"namespace":"shop","owner":"r/web","container":"nan"},"value":[1794681000,"NaN"]},
                {"metric":{"namespace":"shop","owner":"r/web","container":"none"}},
                {"metric":{"namespace":"kube-system","container":"etcd"},"value":[1794681000,"1"]}]"#,
        );
        assert_eq!(
            read(&body),
            Answer::Numbers(vec![Sample {
                namespace: "shop".to_string(),
                owner: "r/web".to_string(),
                container: "app".to_string(),
                value: 0.165,
            }])
        );
        assert_eq!(read(&vector("[]")), Answer::Numbers(Vec::new()));
    }

    #[test]
    fn two_clusters_are_never_put_together() {
        let two = r#"[{"metric":{"cluster":"a","namespace":"n","owner":"r/x"},"value":[1,"1"]},
                      {"metric":{"cluster":"b"},"value":[1,"1"]}]"#;
        assert_eq!(read(&vector(two)), Answer::SeveralClusters);
        let one = r#"[{"metric":{"cluster":"a","namespace":"n","owner":"r/x"},"value":[1,"1"]},
                      {"metric":{"cluster":"b"},"value":[1,"NaN"]}]"#;
        assert!(matches!(read(&vector(one)), Answer::Numbers(kept) if kept.len() == 1));
    }

    #[test]
    fn a_refusal_gives_its_reason_and_the_rest_is_no_prometheus() {
        let refused = r#"{"status":"error","errorType":"execution","error":"query processing would load too many samples"}"#;
        assert_eq!(
            read(refused.as_bytes()),
            Answer::Error("query processing would load too many samples".to_string())
        );
        for body in [
            "",
            "<html>Grafana</html>",
            r#"{"kind":"Status","status":"Failure","code":404}"#,
            r#"{"status":"success"}"#,
            r#"{"status":"success","data":{"resultType":"matrix","result":[]}}"#,
        ] {
            assert_eq!(read(body.as_bytes()), Answer::Unknown, "{body}");
        }
    }
}
