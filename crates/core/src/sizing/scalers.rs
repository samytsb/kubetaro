//! The autoscalers that look at the requests of a workload: the HorizontalPodAutoscalers on a
//! percentage of them, and the VerticalPodAutoscalers. One LIST of each, in pages.

use std::collections::HashMap;
use std::time::Duration;

use http::{HeaderValue, StatusCode, header};
use kd_api::codes::param;
use kd_api::resources::{KindList, ResourceId};
use kd_api::sizing::{SizedKind, SizingFailure};
use kd_api::text::display_safe;
use kd_api::usage::Resource;
use kd_api::{Code, Params};
use serde::Deserialize;

use super::rule::Aims;
use crate::live::{ApiTransport, HasCode, TransportError, params_of};
use crate::overview::probe::percent_encode;

/// The objects of one page.
const PAGE_OBJECTS: usize = 500;

/// The most pages of a list.
const MAX_PAGES: usize = 20;

/// The most bytes of one page.
const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;

/// The longest wait for a whole list.
const LIST_DEADLINE: Duration = Duration::from_secs(30);

/// The versions the lists are asked in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalerVersions {
    /// Of the HorizontalPodAutoscalers.
    horizontal: String,
    /// Of the VerticalPodAutoscalers; `None`: the cluster has none.
    vertical: Option<String>,
}

impl ScalerVersions {
    /// What `kinds`, the kinds the cluster said it serves, has.
    pub fn served(kinds: &KindList) -> ScalerVersions {
        let version = |group: &str, plural: &str| {
            kinds
                .get(ResourceId::of(group, plural))
                .map(|kind| kind.version.clone())
        };
        ScalerVersions {
            // `v1` only has the CPU, in another shape.
            horizontal: version("autoscaling", "horizontalpodautoscalers")
                .filter(|version| version != "v1")
                .unwrap_or_else(|| "v2".to_string()),
            vertical: version("autoscaling.k8s.io", "verticalpodautoscalers"),
        }
    }
}

/// One metric of a HorizontalPodAutoscaler that is a percentage of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Aim {
    pub(super) name: String,
    pub(super) resource: Resource,
    pub(super) container: Option<String>,
    pub(super) percent: u32,
}

type Target = (String, SizedKind, String);

/// The autoscalers, by the workload they target.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Scalers {
    horizontal: HashMap<Target, Vec<Aim>>,
    vertical: HashMap<Target, String>,
    /// The lists that are not whole (`access.*`).
    pub gaps: Vec<SizingFailure>,
}

impl Scalers {
    /// The metrics that look at the requests of a workload.
    pub(super) fn aims_at(&self, namespace: &str, kind: SizedKind, name: &str) -> &[Aim] {
        self.horizontal
            .get(&(namespace.to_string(), kind, name.to_string()))
            .map_or(&[], Vec::as_slice)
    }

    /// The VerticalPodAutoscaler that looks after a workload.
    pub(super) fn vertical_of(
        &self,
        namespace: &str,
        kind: SizedKind,
        name: &str,
    ) -> Option<&String> {
        self.vertical
            .get(&(namespace.to_string(), kind, name.to_string()))
    }
}

/// The lowest percentage `aims` has for `container`: the first one reached adds the Pods.
pub(super) fn aims_of(aims: &[Aim], container: &str) -> Aims {
    let lowest = |resource: Resource| {
        aims.iter()
            .filter(|aim| aim.resource == resource)
            .filter(|aim| {
                aim.container
                    .as_deref()
                    .is_none_or(|named| named == container)
            })
            .map(|aim| aim.percent)
            .min()
    };
    Aims {
        cpu: lowest(Resource::Cpu),
        memory: lowest(Resource::Memory),
    }
}

#[derive(Debug, Deserialize)]
struct WirePage<T> {
    #[serde(default)]
    metadata: WireListMeta,
    #[serde(default = "Vec::new")]
    items: Vec<T>,
}

#[derive(Debug, Default, Deserialize)]
struct WireListMeta {
    #[serde(rename = "continue", default)]
    next: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireMeta {
    namespace: String,
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireRef {
    kind: String,
    name: String,
}

#[derive(Debug, Deserialize)]
struct WireHorizontal {
    #[serde(default)]
    metadata: WireMeta,
    #[serde(default)]
    spec: WireHorizontalSpec,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireHorizontalSpec {
    scale_target_ref: WireRef,
    metrics: Vec<WireMetric>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireMetric {
    resource: Option<WireResource>,
    container_resource: Option<WireResource>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireResource {
    name: String,
    container: Option<String>,
    target: WireAim,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireAim {
    average_utilization: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct WireVertical {
    #[serde(default)]
    metadata: WireMeta,
    #[serde(default)]
    spec: WireVerticalSpec,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireVerticalSpec {
    target_ref: WireRef,
}

fn target(meta: &WireMeta, reference: &WireRef) -> Option<Target> {
    let kind = SizedKind::of(&reference.kind)?;
    Some((meta.namespace.clone(), kind, reference.name.clone()))
}

impl Scalers {
    fn add_horizontal(&mut self, page: Vec<WireHorizontal>) {
        for scaler in page {
            let Some(target) = target(&scaler.metadata, &scaler.spec.scale_target_ref) else {
                continue;
            };
            let name = display_safe(&scaler.metadata.name).into_owned();
            let aims = scaler.spec.metrics.into_iter().filter_map(|metric| {
                let measured = metric.resource.or(metric.container_resource)?;
                Some(Aim {
                    name: name.clone(),
                    resource: match measured.name.as_str() {
                        "cpu" => Resource::Cpu,
                        "memory" => Resource::Memory,
                        _ => return None,
                    },
                    container: measured.container,
                    percent: measured
                        .target
                        .average_utilization
                        .filter(|percent| *percent > 0)?,
                })
            });
            self.horizontal.entry(target).or_default().extend(aims);
        }
    }

    fn add_vertical(&mut self, page: Vec<WireVertical>) {
        for scaler in page {
            if let Some(target) = target(&scaler.metadata, &scaler.spec.target_ref) {
                let name = display_safe(&scaler.metadata.name).into_owned();
                self.vertical.entry(target).or_insert(name);
            }
        }
    }
}

/// Lists the autoscalers of the cluster. A list that is refused, or not read to its end, is a
/// gap; what was read of it counts.
pub async fn read_scalers(transport: &dyn ApiTransport, versions: &ScalerVersions) -> Scalers {
    let mut found = Scalers::default();
    let path = format!(
        "/apis/autoscaling/{}/horizontalpodautoscalers",
        versions.horizontal
    );
    let horizontal = pages(transport, &path, "HorizontalPodAutoscalers", |page| {
        found.add_horizontal(page);
    })
    .await;
    let vertical = match &versions.vertical {
        Some(version) => {
            let path = format!("/apis/autoscaling.k8s.io/{version}/verticalpodautoscalers");
            pages(transport, &path, "VerticalPodAutoscalers", |page| {
                found.add_vertical(page);
            })
            .await
        }
        None => Ok(()),
    };
    found.gaps = [horizontal, vertical]
        .into_iter()
        .filter_map(Result::err)
        .collect();
    found
}

/// Reads the list at `path`, a page after the other; `kind` is its plural as it is shown.
async fn pages<T: serde::de::DeserializeOwned>(
    transport: &dyn ApiTransport,
    path: &str,
    kind: &str,
    mut add: impl FnMut(Vec<T>),
) -> Result<(), SizingFailure> {
    let failed = |code: Code| SizingFailure {
        code,
        params: params_of([(param::KIND, Some(kind.to_string()))]),
    };
    let reading = async {
        let mut next = String::new();
        for _ in 0..MAX_PAGES {
            let body = page(
                transport,
                &format!("{path}?limit={PAGE_OBJECTS}{next}"),
                failed,
            )
            .await?;
            let page: WirePage<T> =
                serde_json::from_slice(&body).map_err(|_| failed(Code::AccessFailed))?;
            add(page.items);
            match page.metadata.next.filter(|token| !token.is_empty()) {
                Some(token) => next = format!("&continue={}", percent_encode(&token)),
                None => return Ok(()),
            }
        }
        Err(failed(Code::AccessTooMany))
    };
    match tokio::time::timeout(LIST_DEADLINE, reading).await {
        Ok(outcome) => outcome,
        Err(_) => Err(failed(Code::AccessTimeout)),
    }
}

async fn page(
    transport: &dyn ApiTransport,
    path: &str,
    failed: impl Fn(Code) -> SizingFailure,
) -> Result<bytes::Bytes, SizingFailure> {
    let below = |error: TransportError| match error {
        TransportError::Timeout { .. } => failed(Code::AccessTimeout),
        TransportError::BodyInterrupted
        | TransportError::BodyTooLarge { .. }
        | TransportError::Cancelled => failed(Code::AccessFailed),
        error => SizingFailure {
            code: error.code(),
            params: error.params(),
        },
    };
    let about = |code: Code| SizingFailure {
        code,
        params: Params::new(),
    };
    let request = http::Request::get(path)
        .header(header::ACCEPT, HeaderValue::from_static("application/json"))
        .body(Vec::new())
        .map_err(|_| failed(Code::AccessFailed))?;
    let response = transport.send(request).await.map_err(below)?;
    match response.status() {
        status if status.is_success() => {}
        StatusCode::FORBIDDEN => return Err(failed(Code::AccessForbidden)),
        StatusCode::UNAUTHORIZED => return Err(about(Code::AuthUnauthorized)),
        StatusCode::TOO_MANY_REQUESTS => return Err(about(Code::WatchThrottled)),
        _ => return Err(failed(Code::AccessFailed)),
    }
    response
        .into_body()
        .collect_limited(MAX_PAGE_BYTES)
        .await
        .map_err(below)
}
