//! Six clusters on one page, 25/12/2026 at 14:06 UTC: `eks-paris` is open, the others are read
//! once beside it. Names and problems are made up.

use std::sync::Arc;

use kd_api::clusters::{ClusterGap, ClusterNodes, ClusterPart, ClusterReading, GapWhy};
use kd_api::connection::{ConnectionFailure, ConnectionState, PluginApprovalRequest};
use kd_api::issues::{Issue, IssueArea, IssueCounts, IssueList, IssueReason, IssueSeverity};
use kd_api::overview::{NodeCounts, OverviewRange, Reading};
use kd_api::resources::ResourceId;
use kd_api::{Code, Freshness, Kind, ObjectKey, Params, UnixMillis};
use kd_catalog::Catalog;
use kd_shell::clusters::{ClusterState, ClusterStates, ClusterStep};
use kd_shell::{AuthKind, ContextEntry};

use crate::clusters::{ClustersUi, Noted, World};
use crate::source::Fixture;
use crate::state::{Region, Screen, UiState};

/// 25/12/2026 14:06 UTC.
pub const NOW: UnixMillis = super::changes::CHANGES_NOW;

/// The open cluster.
pub const OPEN: &str = "eks-paris";

const MINUTE: i64 = 60_000;

/// The contexts of the page.
pub const CHOSEN: [&str; 6] = [
    OPEN,
    "eks-francfort",
    "eks-irlande",
    "gke-analytics",
    "aks-partage",
    "homelab",
];

/// The contexts of the kubeconfig, `eks-paris` open; none is when `open` is false.
pub fn contexts(open: bool) -> Vec<ContextEntry> {
    let exec = |plugin: &str| AuthKind::Exec {
        plugin: plugin.to_string(),
    };
    [
        (OPEN, "A2C9.gr7.eu-west-3.eks.example.com", exec("aws")),
        (
            "eks-francfort",
            "B71F.gr7.eu-central-1.eks.example.com",
            exec("aws"),
        ),
        (
            "eks-irlande",
            "C04D.gr7.eu-west-1.eks.example.com",
            exec("aws"),
        ),
        (
            "gke-analytics",
            "34.76.12.8",
            exec("gke-gcloud-auth-plugin"),
        ),
        (
            "aks-partage",
            "aks-partage-dns.hcp.westeurope.example.io",
            exec("kubelogin"),
        ),
        ("homelab", "192.168.1.40:6443", AuthKind::ClientCertificate),
        ("k3d-lab", "127.0.0.1:51208", AuthKind::ClientCertificate),
        (
            "rancher-edge-03",
            "rancher.example.internal",
            AuthKind::Oidc,
        ),
    ]
    .map(|(name, server, auth)| ContextEntry {
        name: name.to_string(),
        server: server.to_string(),
        auth,
        namespace: None,
        cached_at: None,
        current: open && name == OPEN,
        kubeconfig_current: open && name == OPEN,
        short_name: name.to_string(),
    })
    .to_vec()
}

/// A problem of `reason` on `name`, for `minutes`.
pub fn problem(reason: IssueReason, namespace: &str, name: &str, minutes: i64) -> Issue {
    let (kind, id) = match reason {
        IssueReason::NodeNotReady => ("Node", ResourceId::of("", "nodes")),
        IssueReason::ClaimPending => (
            "PersistentVolumeClaim",
            ResourceId::of("", "persistentvolumeclaims"),
        ),
        IssueReason::CertificateNotReady => (
            "Certificate",
            kd_api::resources::cert_manager::certificates(),
        ),
        _ => ("Deployment", ResourceId::of("apps", "deployments")),
    };
    let kind_id = match reason {
        IssueReason::SecretStoreDenied => Kind::SecretStore,
        _ => Kind::Resource(id),
    };
    let key = if namespace.is_empty() {
        ObjectKey::cluster(kind_id, name)
    } else {
        ObjectKey::namespaced(kind_id, namespace, name)
    };
    let severity = match reason {
        IssueReason::CertificateNotReady | IssueReason::ApplicationOutOfSync => {
            IssueSeverity::NeedsAttention
        }
        _ => IssueSeverity::Critical,
    };
    let kind = match reason {
        IssueReason::SecretStoreDenied => "SecretStore",
        _ => kind,
    };
    let mut issue = super::issue(kind, key, reason, severity, IssueArea::Workloads, 1, 0);
    issue.since = Some(NOW - minutes * MINUTE);
    if reason == IssueReason::SecretStoreDenied {
        issue.facts.provider = Some("aws".to_string());
    }
    if reason == IssueReason::NodeNotReady {
        issue.cause.state = Some("NotReady".to_string());
    }
    issue
}

/// A cluster of `version` and `nodes` read `minutes` ago with these problems and `more` to look
/// at that are not among the worst.
fn reading(
    minutes: i64,
    version: &str,
    nodes: Option<(u32, u32)>,
    worst: Vec<Issue>,
    critical: u32,
    attention: u32,
) -> ClusterReading {
    ClusterReading {
        at: NOW - minutes * MINUTE,
        version: Some(version.to_string()),
        nodes: nodes.map(|(total, not_ready)| ClusterNodes { total, not_ready }),
        critical,
        attention,
        worst,
        gaps: Vec::new(),
        blank: false,
    }
}

fn rest(reading: ClusterReading, user: Option<&str>) -> ClusterState {
    ClusterState {
        step: ClusterStep::Rest,
        reading: Some(reading),
        user: user.map(str::to_string),
    }
}

/// `eks-francfort`, one Node down.
pub fn francfort() -> ClusterReading {
    let worst = vec![
        problem(IssueReason::NodeNotReady, "", "ip-10-1-7-203", 18),
        problem(IssueReason::ImagePull, "orders", "orders-worker", 44),
        problem(IssueReason::ClaimPending, "ledger", "ledger-db", 180),
    ];
    reading(1, "v1.30.8", Some((9, 1)), worst, 4, 1)
}

/// `eks-irlande`, where nothing is wrong.
pub fn irlande() -> ClusterReading {
    reading(1, "v1.31.4", Some((6, 0)), Vec::new(), 0, 0)
}

fn states(own: Vec<(&str, ClusterState)>) -> ClusterStates {
    let own = own.into_iter();
    Arc::new(own.map(|(name, state)| (name.to_string(), state)).collect())
}

/// Every cluster was read, or tried.
pub fn read() -> ClusterStates {
    let crash =
        |namespace, name, minutes| problem(IssueReason::CrashLoopBackOff, namespace, name, minutes);
    let mut gke = reading(
        0,
        "v1.31.2",
        None,
        vec![crash("analytics", "spark-driver", 26)],
        1,
        0,
    );
    let gap = |part| ClusterGap {
        part,
        why: GapWhy::Forbidden,
        within: Vec::new(),
    };
    gke.gaps = vec![
        gap(ClusterPart::Nodes),
        gap(ClusterPart::PersistentVolumeClaims),
    ];
    let aks = vec![crash("ingress", "ingress-nginx", 120)];
    let mut homelab = rest(reading(45, "v1.29.2", Some((1, 0)), Vec::new(), 0, 0), None);
    homelab.step = ClusterStep::Failed {
        at: NOW,
        failure: ConnectionFailure::new(
            Code::WatchUnreachable,
            Params::from([
                ("context".to_string(), "homelab".to_string()),
                ("server".to_string(), "192.168.1.40:6443".to_string()),
            ]),
        ),
    };
    states(vec![
        ("eks-francfort", rest(francfort(), None)),
        ("eks-irlande", rest(irlande(), None)),
        ("gke-analytics", rest(gke, Some("jean@example.com"))),
        (
            "aks-partage",
            rest(reading(45, "v1.29.9", Some((4, 0)), aks, 2, 0), None),
        ),
        ("homelab", homelab),
    ])
}

/// The plugin of `gke-analytics`, which waits for an answer.
pub fn request() -> PluginApprovalRequest {
    PluginApprovalRequest {
        context: "gke-analytics".to_string(),
        plugin: "gke-gcloud-auth-plugin".to_string(),
        program: "/opt/homebrew/bin/gke-gcloud-auth-plugin".to_string(),
        kubeconfig_file: "/Users/jean/.kube/config".to_string(),
        fingerprint: "7c".repeat(32),
    }
}

/// Two clusters read, one that signs in, one that waits for it, one that is read.
pub fn under_way(step: ClusterStep) -> ClusterStates {
    let at = |step| ClusterState {
        step,
        ..ClusterState::default()
    };
    states(vec![
        ("eks-francfort", rest(francfort(), None)),
        ("eks-irlande", rest(irlande(), None)),
        ("gke-analytics", at(step)),
        ("aks-partage", at(ClusterStep::Waiting { sign_in: true })),
        ("homelab", at(ClusterStep::Reading)),
    ])
}

/// The plugin of `gke-analytics` opened a page of the browser.
pub fn login() -> ClusterStep {
    ClusterStep::Connecting(ConnectionState::Interactive {
        plugin: "gke-gcloud-auth-plugin".to_string(),
        url: Some("https://device.example.com/activate".to_string()),
        device_code: Some("WDJB-MJHT".to_string()),
        stderr_tail: Vec::new(),
    })
}

/// The page with the focus, on these clusters.
pub fn ui_of(chosen: &[&str], states: ClusterStates) -> UiState {
    UiState {
        screen: Screen::Clusters,
        focus: Region::Table,
        clusters: ClustersUi {
            chosen: chosen.iter().map(ToString::to_string).collect(),
            states,
            ..ClustersUi::default()
        },
        ..UiState::default()
    }
}

/// The page where every cluster was read, or tried.
pub fn clusters_ui() -> UiState {
    ui_of(&CHOSEN, read())
}

/// The problems of the open cluster.
fn open_issues() -> IssueList {
    IssueList {
        at: NOW,
        pods: Freshness::Live,
        counts: IssueCounts {
            critical: 2,
            needs_attention: 3,
            watching: 0,
            resolved: 0,
        },
        open: vec![
            problem(
                IssueReason::SecretStoreDenied,
                "checkout",
                "aws-sm-checkout",
                120,
            ),
            problem(
                IssueReason::CrashLoopBackOff,
                "checkout",
                "checkout-api",
                118,
            ),
            problem(
                IssueReason::CertificateNotReady,
                "payments",
                "payments-admin-tls",
                1_500,
            ),
            problem(IssueReason::CertificateNotReady, "web", "web-tls", 1_600),
            problem(IssueReason::CertificateNotReady, "web", "api-tls", 1_700),
        ],
        more_open: 0,
        watching: Vec::new(),
        more_watching: 0,
        resolved: Vec::new(),
        resolved_since: NOW - 60 * MINUTE,
        unreadable: Vec::new(),
        failed: Vec::new(),
        unanswered: Vec::new(),
    }
}

/// The host with `eks-paris` open; without a context when `open` is false.
pub fn fixture(open: bool) -> Fixture {
    let mut fixture = if open {
        super::issues_view()
    } else {
        super::no_context(contexts(false), super::issues_view().kubeconfig)
    };
    fixture.now = NOW;
    fixture.contexts = contexts(open);
    if open {
        fixture.status.connection.state = ConnectionState::Connected;
        fixture.status.connection.server_version = Some("v1.31.4".to_string());
        fixture.data.issues = Some(Box::new(open_issues()));
        super::overview_data(&mut fixture.data, NOW, OverviewRange::default());
        if let Some(summary) = fixture.data.overview_summary.as_mut() {
            summary.kinds.nodes = Reading::Ready {
                value: NodeCounts {
                    ready: 12,
                    ..NodeCounts::default()
                },
                at: NOW,
                truncated: false,
            };
        }
    }
    fixture
}

/// What the page of `ui` shows, for a key.
pub fn noted(ui: &ClustersUi) -> Noted {
    let contexts = contexts(true);
    let connection = ConnectionState::Connected;
    let world = World {
        contexts: &contexts,
        open: Some(crate::clusters::Open {
            context: OPEN,
            reading: None,
            user: None,
            connection: &connection,
        }),
        now: NOW,
    };
    Noted::of(&Catalog::french_utc(), &world, ui)
}
