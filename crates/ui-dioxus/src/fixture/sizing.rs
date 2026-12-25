//! What the workloads of a small shop ask for and what they used over the 7 days before
//! 25/12/2026 at 14:06 UTC: a cluster that reserves too much, and five workloads that may run
//! short.

use kd_api::codes::param;
use kd_api::resources::ResourceId;
use kd_api::sizing::{
    ContainerSizing, SizedAmount, SizedKind, SizingFailure, SizingLine, SizingOpen, SizingProgress,
    SizingReason, SizingReport, SizingScaler, SizingUnread, SizingVerdict, WorkloadSizing,
    cpu_quantity, memory_quantity,
};
use kd_api::usage::Resource;
use kd_api::usage_history::PrometheusTarget;
use kd_api::{Code, Kind, ObjectKey, UnixMillis};

use crate::source::Fixture;
use crate::state::{Region, Screen, UiState};

/// 25/12/2026 14:06 UTC.
pub const SIZING_NOW: UnixMillis = super::access::ACCESS_NOW;

/// The whole 7 days.
const HOURS: u32 = 168;

/// When `checkout-api` was killed last: the day before at 22:14.
const KILLED_AT: UnixMillis = SIZING_NOW - (15 * 60 + 52) * 60_000;

/// The Prometheus of the context.
pub fn target() -> PrometheusTarget {
    PrometheusTarget {
        namespace: "monitoring".to_string(),
        service: "prometheus-operated".to_string(),
        port: "9090".to_string(),
        path: String::new(),
    }
}

/// The key of a workload.
pub fn key(kind: SizedKind, namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", kind.plural())),
        namespace,
        name,
    )
}

/// Used, asked for, limit, then the two proposed; 0 is nothing.
fn sized([used, request, limit, new_request, new_limit]: [u32; 5]) -> SizedAmount {
    let some = |value: u32| (value > 0).then_some(value);
    SizedAmount {
        used: some(used),
        request: some(request),
        limit: some(limit),
        new_request: some(new_request),
        new_limit: some(new_limit),
    }
}

/// A container seen for the whole 7 days ([`sized`] says what the numbers are).
pub fn container(
    name: &str,
    cpu: [u32; 5],
    memory: [u32; 5],
    reasons: &[SizingReason],
) -> ContainerSizing {
    ContainerSizing {
        name: name.to_string(),
        hours: HOURS,
        cpu: sized(cpu),
        memory: sized(memory),
        killed_at: reasons
            .contains(&SizingReason::OutOfMemory)
            .then_some(KILLED_AT),
        reasons: reasons.to_vec(),
    }
}

/// The amount of one Pod.
fn of_a_pod(containers: &[ContainerSizing], resource: Resource) -> SizedAmount {
    let all = || containers.iter().map(|container| container.of(resource));
    let sum = |values: Vec<Option<u32>>| {
        let known: Vec<u32> = values.into_iter().flatten().collect();
        (!known.is_empty()).then(|| known.iter().sum::<u32>())
    };
    let (request, after) = (
        sum(all().map(|amount| amount.request).collect()),
        sum(all().map(SizedAmount::request_after).collect()),
    );
    SizedAmount {
        used: sum(all().map(|amount| amount.used).collect()),
        request,
        limit: all().map(|amount| amount.limit).sum(),
        new_request: after.filter(|_| after != request),
        new_limit: None,
    }
}

/// A workload, `namespace/name`: to raise when a container has a reason, to lower when one
/// changes, else as it should be.
pub fn workload(
    kind: SizedKind,
    name: &str,
    pods: u32,
    containers: Vec<ContainerSizing>,
) -> WorkloadSizing {
    let (namespace, name) = name.split_once('/').expect("namespace/name");
    let verdict = if containers
        .iter()
        .any(|container| !container.reasons.is_empty())
    {
        SizingVerdict::Raise
    } else if containers.iter().any(ContainerSizing::changes) {
        SizingVerdict::Lower
    } else {
        SizingVerdict::Fine
    };
    let (cpu, memory) = (
        of_a_pod(&containers, Resource::Cpu),
        of_a_pod(&containers, Resource::Memory),
    );
    let spare = |amount: &SizedAmount| {
        let (now, after) = (amount.request, amount.request_after());
        u64::from(now.unwrap_or(0).saturating_sub(after.unwrap_or(0))) * u64::from(pods)
    };
    WorkloadSizing {
        key: key(kind, namespace, name),
        kind,
        pods,
        verdict,
        spare_cpu: spare(&cpu),
        spare_memory: spare(&memory),
        cpu,
        memory,
        containers,
        scalers: Vec::new(),
        vertical: None,
        loses_guaranteed: false,
    }
}

/// The workloads to raise and those to lower.
fn to_change() -> Vec<WorkloadSizing> {
    let mut workloads = vec![
        workload(
            SizedKind::Deployment,
            "checkout/checkout-api",
            6,
            vec![container(
                "api",
                [205, 500, 1000, 250, 0],
                [745, 512, 768, 1024, 1280],
                &[SizingReason::OutOfMemory, SizingReason::MemoryOverRequest],
            )],
        ),
        workload(
            SizedKind::StatefulSet,
            "cache/redis",
            3,
            vec![container(
                "redis",
                [62, 100, 0, 0, 0],
                [1890, 1024, 2048, 2560, 3072],
                &[
                    SizingReason::MemoryNearLimit,
                    SizingReason::MemoryOverRequest,
                ],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "checkout/order-events",
            3,
            vec![container(
                "consumer",
                [130, 250, 0, 150, 0],
                [520, 384, 1024, 640, 0],
                &[SizingReason::MemoryOverRequest],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "argocd/argocd-repo-server",
            2,
            vec![container(
                "repo-server",
                [340, 0, 0, 400, 0],
                [890, 0, 0, 1280, 0],
                &[SizingReason::NoMemoryRequest, SizingReason::NoCpuRequest],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "payments/invoice-pdf",
            2,
            vec![container(
                "render",
                [382, 200, 400, 400, 600],
                [455, 512, 1024, 0, 0],
                &[SizingReason::CpuNearLimit, SizingReason::CpuOverRequest],
            )],
        ),
        workload(
            SizedKind::StatefulSet,
            "search/search-indexer",
            5,
            vec![container(
                "indexer",
                [540, 2000, 0, 600, 0],
                [3350, 8192, 8192, 4096, 0],
                &[],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "shop/catalog-api",
            8,
            vec![
                container(
                    "api",
                    [165, 1000, 2000, 200, 0],
                    [610, 2048, 3072, 768, 0],
                    &[],
                ),
                container(
                    "istio-proxy",
                    [18, 100, 2000, 20, 0],
                    [74, 128, 1024, 96, 0],
                    &[],
                ),
            ],
        ),
        workload(
            SizedKind::DaemonSet,
            "monitoring/node-exporter",
            12,
            vec![
                container(
                    "node-exporter",
                    [14, 250, 0, 15, 0],
                    [31, 512, 512, 40, 0],
                    &[],
                ),
                container(
                    "kube-rbac-proxy",
                    [4, 100, 0, 10, 0],
                    [19, 128, 128, 32, 0],
                    &[],
                ),
            ],
        ),
        workload(
            SizedKind::Deployment,
            "web/storefront",
            12,
            vec![container(
                "web",
                [212, 800, 0, 400, 0],
                [402, 768, 1024, 512, 0],
                &[],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "data/kafka-connect",
            4,
            vec![container(
                "connect",
                [310, 1500, 3000, 400, 0],
                [2480, 4096, 6144, 3072, 0],
                &[],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "shop/recommendation",
            6,
            vec![container(
                "app",
                [95, 750, 1500, 100, 0],
                [560, 1536, 2048, 768, 0],
                &[],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "messaging/notifications",
            4,
            vec![container(
                "worker",
                [38, 500, 1000, 40, 0],
                [214, 1024, 1024, 320, 0],
                &[],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "media/image-resizer",
            3,
            vec![container(
                "resizer",
                [420, 1000, 1000, 500, 0],
                [790, 1024, 2048, 0, 0],
                &[],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "shop/cart",
            4,
            vec![container(
                "cart",
                [45, 300, 600, 50, 0],
                [168, 512, 768, 256, 0],
                &[],
            )],
        ),
        workload(
            SizedKind::Deployment,
            "monitoring/grafana",
            1,
            vec![
                container("grafana", [22, 500, 0, 25, 0], [186, 1024, 0, 256, 0], &[]),
                container("sc-dashboard", [3, 100, 0, 10, 0], [81, 128, 0, 0, 0], &[]),
            ],
        ),
        workload(
            SizedKind::Deployment,
            "external-secrets/external-secrets",
            2,
            vec![container(
                "external-secrets",
                [9, 200, 0, 10, 0],
                [96, 512, 0, 128, 0],
                &[],
            )],
        ),
    ];
    for workload in &mut workloads {
        if workload.key.name == "storefront" {
            workload.scalers = vec![SizingScaler {
                name: "storefront".to_string(),
                resource: Resource::Cpu,
                container: None,
                percent: 70,
                from: Some(560),
                after: Some(210),
            }];
        }
    }
    workloads
}

/// Those with nothing to change, those not seen long enough, those of an autoscaler.
fn folded() -> Vec<WorkloadSizing> {
    let steady = |name: &str| {
        workload(
            SizedKind::Deployment,
            name,
            2,
            vec![container(
                "app",
                [84, 100, 0, 0, 0],
                [190, 256, 512, 0, 0],
                &[],
            )],
        )
    };
    let mut workloads: Vec<WorkloadSizing> = [
        "argocd/argocd-server",
        "cache/redis-exporter",
        "checkout/checkout-web",
        "messaging/mailer",
        "payments/ledger",
        "shop/pricing",
        "web/assets",
    ]
    .into_iter()
    .map(steady)
    .collect();
    let mut recent = steady("shop/gift-cards");
    recent.verdict = SizingVerdict::Unseen;
    for container in &mut recent.containers {
        container.hours = 50;
    }
    let mut unseen = steady("web/canary");
    unseen.verdict = SizingVerdict::Unseen;
    unseen.cpu.used = None;
    unseen.memory.used = None;
    for container in &mut unseen.containers {
        container.hours = 0;
        container.cpu.used = None;
        container.memory.used = None;
    }
    let mut autoscaled = steady("search/search-api");
    autoscaled.verdict = SizingVerdict::Autoscaled;
    autoscaled.vertical = Some("search-api-vpa".to_string());
    workloads.extend([recent, unseen, autoscaled]);
    workloads
}

/// Everything was read at 14:06.
pub fn report() -> SizingReport {
    let mut workloads = to_change();
    workloads.extend(folded());
    SizingReport {
        target: target(),
        reading: None,
        read_at: Some(SIZING_NOW),
        failed: None,
        gaps: Vec::new(),
        unread: Vec::new(),
        offered_cpu: Some(192_000),
        offered_memory: Some(768 * 1_024),
        workloads,
        open: None,
    }
}

/// The YAML of `workload`, whose containers `added` are only in its Pods.
fn yaml(workload: &WorkloadSizing, added: &[&str]) -> Vec<SizingLine> {
    let line = |text: String, changed: bool| SizingLine { text, changed };
    let mut lines = vec![line("containers:".to_string(), false)];
    for container in &workload.containers {
        if !container.changes() || added.contains(&container.name.as_str()) {
            continue;
        }
        lines.push(line(format!("  - name: {}", container.name), false));
        lines.push(line("    resources:".to_string(), false));
        let (cpu, memory) = (&container.cpu, &container.memory);
        for (title, amounts) in [
            (
                "requests",
                [
                    ("cpu", cpu.request_after(), cpu.new_request.is_some()),
                    (
                        "memory",
                        memory.request_after(),
                        memory.new_request.is_some(),
                    ),
                ],
            ),
            (
                "limits",
                [
                    ("cpu", cpu.limit_after(), cpu.new_limit.is_some()),
                    ("memory", memory.limit_after(), memory.new_limit.is_some()),
                ],
            ),
        ] {
            if amounts.iter().all(|(_, amount, _)| amount.is_none()) {
                continue;
            }
            lines.push(line(format!("      {title}:"), false));
            for (name, amount, changed) in amounts {
                let Some(amount) = amount else { continue };
                let quantity = match name {
                    "cpu" => cpu_quantity(amount),
                    _ => memory_quantity(amount),
                };
                // As the YAML tab: a number is quoted.
                let quantity = match quantity.parse::<u32>() {
                    Ok(_) => format!("\"{quantity}\""),
                    Err(_) => quantity,
                };
                lines.push(line(format!("        {name}: {quantity}"), changed));
            }
        }
    }
    lines
}

/// [`report`] with the row of `name` unfolded and read.
pub fn opened(name: &str) -> SizingReport {
    let mut report = report();
    let workload = report
        .workloads
        .iter()
        .find(|workload| workload.key.name == name)
        .expect("a workload of the report");
    let added: &[&str] = if name == "catalog-api" {
        &["istio-proxy"]
    } else {
        &[]
    };
    report.open = Some(SizingOpen {
        key: workload.key.clone(),
        reading: false,
        yaml: if workload.changes() {
            yaml(workload, added)
        } else {
            Vec::new()
        },
        added: added.iter().map(ToString::to_string).collect(),
        argo_cd: ["catalog-api", "checkout-api", "storefront"].contains(&name),
        failed: None,
    });
    report
}

/// The first groups are read, the next ones are not yet.
pub fn reading_report() -> SizingReport {
    SizingReport {
        reading: Some(SizingProgress { done: 1, total: 4 }),
        ..report()
    }
}

/// The Prometheus was too slow, the VerticalPodAutoscalers are refused, two namespaces are
/// left.
pub fn incomplete_report() -> SizingReport {
    let service = target().to_string();
    SizingReport {
        failed: Some(SizingFailure {
            code: Code::UsageHistoryTimeout,
            params: [(param::NAME.to_string(), service)].into(),
        }),
        gaps: vec![SizingFailure {
            code: Code::AccessForbidden,
            params: [
                (
                    param::KIND.to_string(),
                    "VerticalPodAutoscalers".to_string(),
                ),
                (param::USER.to_string(), "kind-admin".to_string()),
                (
                    param::COMMAND.to_string(),
                    "kubectl auth can-i list verticalpodautoscalers.autoscaling.k8s.io \
                     --all-namespaces"
                        .to_string(),
                ),
            ]
            .into(),
        }],
        unread: ["batch", "legacy"]
            .iter()
            .map(|namespace| SizingUnread {
                namespace: (*namespace).to_string(),
                workloads: 21,
            })
            .collect(),
        ..report()
    }
}

/// The page with the focus, in a context whose Prometheus is known.
pub fn sizing_ui() -> UiState {
    UiState {
        screen: Screen::Sizing,
        sidebar_cursor: Screen::Sizing.into(),
        focus: Region::Table,
        prometheus: Some(target()),
        ..UiState::default()
    }
}

/// [`sizing_ui`] with the row of `name` unfolded.
pub fn opened_ui(name: &str) -> UiState {
    let mut ui = sizing_ui();
    let report = report();
    let workload = report
        .workloads
        .iter()
        .find(|workload| workload.key.name == name)
        .expect("a workload of the report");
    let namespace = workload.key.namespace.as_deref().unwrap_or_default();
    ui.sizing.selected = Some(format!("{}/{namespace}/{name}", workload.kind.as_str()));
    ui.sizing.unfolded = Some(workload.key.clone());
    ui
}

/// The host with `report`.
pub fn sizing_fixture(report: SizingReport) -> Fixture {
    let mut fixture = super::issues_view();
    fixture.now = SIZING_NOW;
    fixture.kinds = std::sync::Arc::new(super::access::kinds());
    fixture.data.sizing = Some(Box::new(report));
    fixture
}
