//! Two namespaces side by side, read on 25/12/2026 at 14:06 UTC: `shop` and `shop-staging` of
//! the cluster `eks-paris`, then `shop` of `eks-paris` and of `eks-francfort`.

use kd_api::compare::{
    CompareGap, CompareGroup, CompareReport, ComparedField, ComparedKind, ComparedLine,
    ComparedObject, ComparedPlace, ComparedRead, ComparedValue, Comparison, GapWhy, GroupTotal,
    LoneObject, OtherAccess, OtherCluster, SameObjects, Side,
};
use kd_api::connection::PluginApprovalRequest;
use kd_api::resources::CellValue;
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_catalog::Catalog;
use kd_shell::{AuthKind, ContextEntry};

use super::upgrade::object;
use crate::compare::{CompareUi, Shown, World};
use crate::source::Fixture;
use crate::state::{Region, Screen, UiState};

/// 25/12/2026 14:06 UTC.
pub const COMPARE_NOW: UnixMillis = super::changes::CHANGES_NOW;

/// The open cluster.
pub const OPEN: &str = "eks-paris";

/// The other one.
pub const OTHER: &str = "eks-francfort";

/// The contexts of the kubeconfig, `eks-paris` open.
pub fn contexts() -> Vec<ContextEntry> {
    let aws = || AuthKind::Exec {
        plugin: "aws".to_string(),
    };
    [
        (OPEN, "A2C9.gr7.eu-west-3.eks.example.com", aws()),
        (OTHER, "B7E1.gr7.eu-central-1.eks.example.com", aws()),
        ("kind-local", "127.0.0.1:6443", AuthKind::ClientCertificate),
        (
            "legacy-oidc",
            "legacy.example.internal:6443",
            AuthKind::Oidc,
        ),
    ]
    .map(|(name, server, auth)| ContextEntry {
        name: name.to_string(),
        server: server.to_string(),
        auth,
        namespace: (name == OPEN).then(|| "shop".to_string()),
        cached_at: None,
        current: name == OPEN,
        kubeconfig_current: name == OPEN,
        short_name: name.to_string(),
    })
    .to_vec()
}

/// The namespace `namespace`, of the open cluster or of `context`.
pub fn place(context: Option<&str>, namespace: &str) -> ComparedPlace {
    ComparedPlace {
        context: context.map(str::to_string),
        namespace: namespace.to_string(),
    }
}

/// The object `name` of `kind`.
pub fn key(kind: ComparedKind, namespace: &str, name: &str) -> ObjectKey {
    let plural = match kind {
        ComparedKind::Deployment => "deployments.apps",
        ComparedKind::StatefulSet => "statefulsets.apps",
        ComparedKind::DaemonSet => "daemonsets.apps",
        ComparedKind::CronJob => "cronjobs.batch",
        ComparedKind::Ingress => "ingresses.networking.k8s.io",
        ComparedKind::Service => "services",
        ComparedKind::ConfigMap => "configmaps",
        ComparedKind::Secret => "secrets",
        ComparedKind::ExternalSecret => "externalsecrets.external-secrets.io",
        ComparedKind::Release => return kd_api::helm::release_key(namespace, name),
    };
    object(plural, namespace, name)
}

/// A text.
pub fn text(text: &str) -> ComparedValue {
    ComparedValue::Text(text.to_string())
}

fn reference(kind: &str, name: &str, key: Option<&str>) -> ComparedValue {
    ComparedValue::Reference {
        kind: kind.to_string(),
        name: name.to_string(),
        key: key.map(str::to_string),
    }
}

/// A difference; an empty `name` or `container` is none.
pub fn line(
    field: ComparedField,
    name: &str,
    container: &str,
    left: ComparedValue,
    right: ComparedValue,
) -> ComparedLine {
    let some = |text: &str| (!text.is_empty()).then(|| text.to_string());
    ComparedLine {
        field,
        name: some(name),
        container: some(container),
        left,
        right,
    }
}

/// The object `name` of `shop` and the one of `right`.
fn differ(
    kind: ComparedKind,
    name: &str,
    right: &str,
    lines: Vec<ComparedLine>,
    same: usize,
) -> ComparedObject {
    ComparedObject {
        kind,
        left: key(kind, "shop", name),
        right: key(kind, right, name),
        lines,
        more: 0,
        same,
    }
}

fn lone(kind: ComparedKind, side: Side, right: &str, name: &str) -> LoneObject {
    let namespace = match side {
        Side::Left => "shop",
        Side::Right => right,
    };
    LoneObject {
        kind,
        side,
        key: key(kind, namespace, name),
        detail: (kind == ComparedKind::Secret).then(|| "Opaque".to_string()),
    }
}

fn same(kind: ComparedKind, names: &[&str]) -> SameObjects {
    SameObjects {
        kind,
        total: names.len(),
        names: names.iter().map(ToString::to_string).collect(),
    }
}

/// `shop` and the namespace `right`: nine objects that differ, four on one side, 23 the same.
pub fn answer(right: &str) -> Comparison {
    use ComparedField as F;
    use ComparedKind as K;
    let mut search = differ(
        K::Deployment,
        "search",
        right,
        vec![
            line(
                F::Image,
                "",
                "search",
                text("registry.example.com/shop/search:4.2.0"),
                text("registry.example.com/shop/search:4.3.1"),
            ),
            line(F::Replicas, "", "", text("2"), text("1")),
            line(F::CpuRequest, "", "search", text("500m"), text("200m")),
        ],
        44,
    );
    if right != "shop" {
        search.right = key(K::Deployment, right, "search-staging");
    }
    let differ = vec![
        differ(
            K::Deployment,
            "api",
            right,
            vec![
                line(
                    F::Image,
                    "",
                    "api",
                    text("registry.example.com/shop/api:1.8.2"),
                    text("registry.example.com/shop/api:1.9.0-rc.1"),
                ),
                line(
                    F::Replicas,
                    "",
                    "",
                    ComparedValue::Range { min: 3, max: 10 },
                    text("1"),
                ),
                line(F::CpuRequest, "", "api", text("250m"), text("100m")),
                line(F::MemoryRequest, "", "api", text("512Mi"), text("256Mi")),
                line(F::MemoryLimit, "", "api", text("1Gi"), text("512Mi")),
                line(
                    F::Variable,
                    "LOG_LEVEL",
                    "api",
                    ComparedValue::Hidden,
                    ComparedValue::Hidden,
                ),
                line(
                    F::Variable,
                    "DATABASE_PASSWORD",
                    "api",
                    reference("Secret", "shop-db", Some("password")),
                    reference("Secret", "shop-db-rw", Some("password")),
                ),
                line(
                    F::Variable,
                    "CHECKOUT_V2",
                    "api",
                    ComparedValue::Absent,
                    ComparedValue::Present,
                ),
                line(
                    F::Path,
                    "readinessProbe.periodSeconds",
                    "api",
                    text("10"),
                    text("30"),
                ),
            ],
            41,
        ),
        search,
        differ(
            K::Deployment,
            "worker",
            right,
            vec![
                line(F::Replicas, "", "", text("4"), text("1")),
                line(F::MemoryRequest, "", "worker", text("1Gi"), text("512Mi")),
            ],
            38,
        ),
        differ(
            K::StatefulSet,
            "postgres",
            right,
            vec![line(F::VolumeSize, "data", "", text("100Gi"), text("10Gi"))],
            52,
        ),
        differ(
            K::Ingress,
            "storefront",
            right,
            vec![line(
                F::Hosts,
                "",
                "",
                text("shop.example.com"),
                text("staging.shop.example.com"),
            )],
            6,
        ),
        differ(
            K::Service,
            "api",
            right,
            vec![line(
                F::Port,
                "http",
                "",
                text("80 → 8080"),
                text("80 → 8081"),
            )],
            5,
        ),
        differ(
            K::ConfigMap,
            "api-config",
            right,
            vec![
                line(
                    F::Key,
                    "features.yaml",
                    "",
                    ComparedValue::Hidden,
                    ComparedValue::Hidden,
                ),
                line(
                    F::Key,
                    "limits.yaml",
                    "",
                    ComparedValue::Present,
                    ComparedValue::Absent,
                ),
                line(
                    F::Label,
                    "app.kubernetes.io/part-of",
                    "",
                    text("shop"),
                    text("shop-next"),
                ),
            ],
            9,
        ),
        differ(
            K::ExternalSecret,
            "shop-db",
            right,
            vec![line(
                F::Store,
                "",
                "",
                reference("ClusterSecretStore", "aws-main", None),
                reference("ClusterSecretStore", "aws-sandbox", None),
            )],
            7,
        ),
        differ(
            K::Release,
            "redis",
            right,
            vec![line(F::Chart, "redis", "", text("19.1.0"), text("19.6.2"))],
            0,
        ),
    ];
    let lone = vec![
        lone(K::CronJob, Side::Left, right, "nightly-report"),
        lone(K::Deployment, Side::Right, right, "mailhog"),
        lone(K::Service, Side::Right, right, "mailhog"),
        lone(K::Secret, Side::Left, right, "stripe-live"),
    ];
    Comparison {
        differ_total: differ.len(),
        groups: groups(&differ),
        differ,
        lone_total: lone.len(),
        lone,
        same: vec![
            same(
                K::Deployment,
                &[
                    "cart",
                    "catalog",
                    "mailer",
                    "media",
                    "pricing",
                    "storefront",
                ],
            ),
            same(
                K::Service,
                &["cart", "catalog", "postgres", "redis", "storefront"],
            ),
            same(
                K::ConfigMap,
                &[
                    "cart-config",
                    "catalog-config",
                    "mailer-templates",
                    "media-config",
                    "nginx",
                    "pricing-rules",
                    "search-config",
                ],
            ),
            same(
                K::Secret,
                &[
                    "ghcr-pull",
                    "mailer-smtp",
                    "media-s3",
                    "search-key",
                    "shop-tls",
                ],
            ),
        ],
        ..Comparison::default()
    }
}

/// How many of `differ` have a difference of each group.
fn groups(differ: &[ComparedObject]) -> Vec<GroupTotal> {
    let has = |own: &ComparedObject, group| own.lines.iter().any(|own| own.field.group() == group);
    let totals = CompareGroup::ALL.into_iter().map(|group| GroupTotal {
        group,
        total: differ.iter().filter(|own| has(own, group)).count(),
    });
    totals.filter(|own| own.total > 0).collect()
}

/// `shop` and `shop-staging`, read.
pub fn report() -> CompareReport {
    CompareReport {
        left: "shop".to_string(),
        right: place(None, "shop-staging"),
        read_at: Some(COMPARE_NOW),
        answer: Some(answer("shop-staging")),
        ..CompareReport::default()
    }
}

/// The kinds of `read`, which the account may not list on the other cluster.
pub fn refused(kind: ComparedKind, resource: &str) -> CompareGap {
    CompareGap {
        side: Side::Right,
        read: ComparedRead::Kind(kind),
        why: GapWhy::Forbidden,
        command: Some(format!(
            "kubectl auth can-i list {resource} -n shop --context={OTHER}"
        )),
        user: Some("jean@example.com".to_string()),
        unchecked: false,
    }
}

/// `shop` of the two clusters, read, but for the Ingresses of the other one.
pub fn two_clusters() -> CompareReport {
    let mut answer = answer("shop");
    answer
        .differ
        .retain(|own| own.kind != ComparedKind::Ingress);
    answer.differ_total = answer.differ.len();
    answer.groups = groups(&answer.differ);
    answer.gaps = vec![refused(
        ComparedKind::Ingress,
        "ingresses.networking.k8s.io",
    )];
    CompareReport {
        answer: Some(answer),
        read_at: Some(COMPARE_NOW),
        ..other(OtherCluster::Closed)
    }
}

/// The other cluster, chosen and at `other`: nothing was compared yet.
pub fn other(other: OtherCluster) -> CompareReport {
    CompareReport {
        left: "shop".to_string(),
        right: place(Some(OTHER), "shop"),
        other: Some(other),
        ..CompareReport::default()
    }
}

/// The other cluster, not read yet, its plugin approved or not. `None`: it was not looked up.
pub fn asked(approved: Option<bool>) -> CompareReport {
    let access = |approved| OtherAccess {
        server: "B7E1.gr7.eu-central-1.eks.example.com".to_string(),
        plugin: Some("aws".to_string()),
        approved,
    };
    CompareReport {
        access: approved.map(access),
        ..other(OtherCluster::Ask)
    }
}

/// The plugin of the other cluster, which waits for an answer.
pub fn approval() -> PluginApprovalRequest {
    PluginApprovalRequest {
        context: OTHER.to_string(),
        plugin: "aws".to_string(),
        program: "/opt/homebrew/bin/aws".to_string(),
        kubeconfig_file: "/Users/jean/.kube/config".to_string(),
        fingerprint: "5f".repeat(32),
    }
}

/// The page with the focus, `shop` on the left and `right` on the right.
pub fn ui_of(right: Option<ComparedPlace>) -> UiState {
    UiState {
        screen: Screen::Compare,
        sidebar_cursor: Screen::Compare.entry().into(),
        focus: Region::Table,
        compare: CompareUi {
            right,
            ..CompareUi::default()
        },
        ..UiState::default()
    }
}

/// The page of [`report`].
pub fn compare_ui() -> UiState {
    ui_of(Some(report().right))
}

/// The host with `report`. `None`: nothing was read yet.
pub fn compare_fixture(report: Option<CompareReport>) -> Fixture {
    let mut fixture = super::issues_view();
    fixture.now = COMPARE_NOW;
    fixture.contexts = contexts();
    let mut kinds = super::upgrade::kinds();
    let names = ["billing", "monitoring", "shop", "shop-staging"];
    kinds.namespaces = Some(names.iter().map(ToString::to_string).collect());
    fixture.kinds = std::sync::Arc::new(kinds);
    fixture.data.compare = report.map(Box::new);
    fixture
}

/// The list of the Namespaces, whose filter row opens the page.
pub fn namespaces() -> (Fixture, UiState) {
    let id = crate::overview::kinds::namespaces();
    let rows = ["billing", "monitoring", "shop", "shop-staging"]
        .map(|name| {
            let status = CellValue::Text("Active".to_string());
            let day = 24 * 60 * 60 * 1_000;
            (
                ObjectKey::cluster(Kind::Resource(id), name),
                vec![status],
                90 * day,
            )
        })
        .to_vec();
    let fixture = super::group::list(id, &["Status"], rows, 0);
    (fixture, super::group::list_ui(id))
}

/// The page of `report`, in French.
pub fn center(report: &CompareReport, ui: &CompareUi) -> crate::compare::Center {
    let contexts = contexts();
    let world = World {
        contexts: &contexts,
        left: &report.left,
        right: Some(&report.right),
        now: COMPARE_NOW,
    };
    crate::compare::center(&Catalog::french_utc(), &world, Some(report), ui)
}

/// What the keyboard moves through on the page of [`report`].
pub fn shown(ui: &CompareUi) -> Shown {
    let page = center(&report(), ui).page;
    Shown {
        answered: page.is_some(),
        stops: page.as_ref().map(crate::compare::stops).unwrap_or_default(),
        ..Shown::default()
    }
}
