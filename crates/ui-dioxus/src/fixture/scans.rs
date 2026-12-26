//! What Trivy Operator and Kyverno found in a small shop, read on 25/12/2026 at 14:06 UTC: ten
//! images with something to install, those with nothing to, those nobody scanned, and the rules
//! that are broken. Every name and every number is invented.

use kd_api::detail::DetailTab;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::scans::{
    BrokenRule, ContainerFinding, ContainerFlaws, ContainerScan, Flaw, FlawCounts, FlawPlace,
    FlawSeverity, ImageFixes, ImageScan, ImageSystem, PackageUpdate, RuleObject, RuleOutcome,
    RuleScan, RuleSource, ScanDoubt, ScanGap, ScanProgress, ScanRead, ScanRun, ScanTools,
    ScansReport, WorkloadScans, flaw_link,
};
use kd_api::upgrade::GapWhy;
use kd_api::{Kind, ObjectKey, UnixMillis};

use crate::source::Fixture;
use crate::state::{DetailUi, Region, Screen, UiState};

/// 25/12/2026 14:06 UTC.
pub const SCANS_NOW: UnixMillis = super::access::ACCESS_NOW;

const DAY: i64 = 24 * 60 * 60_000;

/// Both tools.
pub const BOTH: ScanTools = ScanTools {
    images: true,
    checks: true,
    policies: true,
};

/// Trivy Operator alone, its checks turned off.
pub const IMAGES_ONLY: ScanTools = ScanTools {
    images: true,
    checks: false,
    policies: false,
};

/// Kyverno alone.
pub const POLICIES_ONLY: ScanTools = ScanTools {
    images: false,
    checks: false,
    policies: true,
};

/// Critical, high, medium, low.
pub fn counts([critical, high, medium, low]: [u32; 4]) -> FlawCounts {
    FlawCounts {
        critical,
        high,
        medium,
        low,
        unknown: 0,
    }
}

/// A flaw: its identifier, its package, the version there and the ones without it.
fn flaw(
    severity: FlawSeverity,
    id: &str,
    [package, installed, fixed]: [&str; 3],
    title: &str,
) -> Flaw {
    let application = package.contains('/');
    Flaw {
        id: id.to_string(),
        package: package.to_string(),
        installed: installed.to_string(),
        fixed: (!fixed.is_empty()).then(|| fixed.to_string()),
        severity,
        title: title.to_string(),
        place: if application {
            FlawPlace::Application
        } else {
            FlawPlace::System
        },
        link: flaw_link(&format!(
            "https://avd.aquasec.com/nvd/{}",
            id.to_lowercase()
        ))
        .map(str::to_string),
        copies: 1,
    }
}

/// The flaws of `checkout-api` with a fix, the worst first.
fn checkout_flaws() -> Vec<Flaw> {
    use FlawSeverity::{Critical, High};
    vec![
        flaw(
            Critical,
            "CVE-2026-31789",
            ["openssl", "3.0.11-1", "3.0.14-1"],
            "openssl: heap overflow in PKCS#12 parsing",
        ),
        flaw(
            Critical,
            "CVE-2026-31790",
            ["openssl", "3.0.11-1", "3.0.14-1"],
            "openssl: use after free in the session cache",
        ),
        flaw(
            Critical,
            "CVE-2026-28755",
            ["libexpat1", "2.5.0-1", "2.5.0-1+deb12u1"],
            "libexpat: integer overflow in XML parsing",
        ),
        flaw(
            Critical,
            "CVE-2026-22869",
            ["golang.org/x/crypto", "v0.17.0", "v0.35.0"],
            "x/crypto/ssh: denial of service in the key exchange",
        ),
        flaw(
            High,
            "CVE-2026-44487",
            ["google.golang.org/grpc", "v1.58.2", "v1.58.3, v1.59.1"],
            "HTTP/2: too many streams reset",
        ),
        flaw(
            High,
            "CVE-2026-20183",
            ["perl-base", "5.36.0-7", "5.36.0-7+deb12u2"],
            "perl: buffer overflow in tr///",
        ),
        flaw(
            High,
            "CVE-2026-40217",
            ["libgnutls30", "3.7.9-2", "3.7.9-2+deb12u3"],
            "gnutls: timing side channel in the RSA key exchange",
        ),
        flaw(
            High,
            "CVE-2026-45288",
            ["golang.org/x/net", "v0.19.0", "v0.23.0"],
            "x/net/http2: unlimited CONTINUATION frames",
        ),
        flaw(
            High,
            "CVE-2026-47013",
            ["libpam0g", "1.5.2-6", "1.5.2-6+deb12u1"],
            "pam: a symlink followed in pam_namespace",
        ),
    ]
}

fn update(flaw: &Flaw, critical: u32, high: u32) -> PackageUpdate {
    PackageUpdate {
        package: flaw.package.clone(),
        installed: flaw.installed.clone(),
        fixed: flaw.fixed.iter().cloned().collect(),
        place: flaw.place,
        counts: counts([critical, high, 1, 0]),
        worst: flaw.clone(),
    }
}

/// The key of a workload.
pub fn key(kind: &str, namespace: &str, name: &str) -> ObjectKey {
    let (group, plural) = match kind {
        "CronJob" => ("batch", "cronjobs"),
        "StatefulSet" => ("apps", "statefulsets"),
        "DaemonSet" => ("apps", "daemonsets"),
        _ => ("apps", "deployments"),
    };
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of(group, plural)),
        namespace,
        name,
    )
}

fn run(kind: &str, namespace: &str, name: &str) -> ScanRun {
    ScanRun {
        kind: kind.to_string(),
        namespace: namespace.to_string(),
        name: name.to_string(),
        key: Some(key(kind, namespace, name)),
        containers: vec!["app".to_string()],
    }
}

/// An image whose whole report is read: its flaws, those with a fix, how old its report is.
fn image(name: &str, runs: &[&str], all: [u32; 4], fixable: [u32; 4], days: i64) -> ImageScan {
    let runs: Vec<ScanRun> = runs
        .iter()
        .map(|run| {
            let (namespace, name) = run.split_once('/').expect("namespace/name");
            self::run("Deployment", namespace, name)
        })
        .collect();
    let one = flaw(
        if fixable[0] > 0 {
            FlawSeverity::Critical
        } else {
            FlawSeverity::High
        },
        "CVE-2026-31789",
        ["openssl", "3.0.11-1", "3.0.14-1"],
        "openssl: heap overflow in PKCS#12 parsing",
    );
    let updates = if fixable.iter().sum::<u32>() > 0 {
        vec![update(&one, fixable[0], fixable[1])]
    } else {
        Vec::new()
    };
    ImageScan {
        image: name.to_string(),
        workloads: u32::try_from(runs.len()).expect("a few"),
        runs,
        counts: Some(counts(all)),
        scanned_at: Some(SCANS_NOW - days * DAY),
        doubt: (days > 7).then_some(ScanDoubt::Old),
        fixes: Some(ImageFixes {
            system: ImageSystem {
                name: "debian 12.5".to_string(),
                ended: false,
            },
            counts: counts(all),
            fixable: counts(fixable),
            updates,
            more: 0,
        }),
        unreadable: None,
    }
}

/// `image`, its whole report not read.
fn listed(name: &str, run: &str, all: [u32; 4], days: i64) -> ImageScan {
    ImageScan {
        fixes: None,
        ..image(name, &[run], all, [0; 4], days)
    }
}

/// The image of the first row, with its five packages.
pub const CHECKOUT: &str = "ghcr.io/shop/checkout-api:2.14.3";

fn checkout() -> ImageScan {
    let flaws = checkout_flaws();
    let mut own = image(
        CHECKOUT,
        &[
            "checkout/checkout-api",
            "checkout/checkout-worker",
            "staging/checkout-canary",
        ],
        [4, 17, 41, 77],
        [4, 15, 28, 35],
        2,
    );
    if let Some(fixes) = &mut own.fixes {
        fixes.updates = vec![
            update(&flaws[0], 2, 4),
            update(&flaws[2], 1, 2),
            update(&flaws[3], 1, 3),
            update(&flaws[5], 0, 3),
            update(&flaws[4], 0, 3),
        ];
        fixes.more = 11;
    }
    own
}

/// Every image, as the core orders them.
pub fn images() -> Vec<ImageScan> {
    let mut images = vec![
        checkout(),
        image(
            "quay.io/keycloak/keycloak:24.0.1",
            &["auth/keycloak"],
            [3, 22, 40, 12],
            [3, 22, 31, 4],
            2,
        ),
        image(
            "docker.io/library/postgres:15.4",
            &[
                "orders/orders-db",
                "billing/ledger-db",
                "auth/keycloak-db",
                "shop/reviews-db",
            ],
            [3, 11, 52, 60],
            [2, 4, 9, 2],
            9,
        ),
        image(
            "ghcr.io/shop/catalog:1.8.0",
            &["shop/catalog", "shop/catalog-worker"],
            [2, 31, 18, 4],
            [2, 26, 11, 1],
            2,
        ),
        image(
            "registry.k8s.io/ingress-nginx/controller:v1.9.4@sha256:5b161f051d017e55d358435f295f5e9a297e66158f136321d9b04520ec6c48a3",
            &["ingress-nginx/ingress-nginx-controller"],
            [2, 14, 9, 0],
            [2, 14, 9, 0],
            1,
        ),
        image(
            "grafana/grafana:10.2.2",
            &["monitoring/grafana"],
            [1, 19, 22, 5],
            [1, 19, 20, 5],
            2,
        ),
        image(
            "docker.io/bitnami/redis:7.2.3",
            &["cache/cache-redis", "shop/sessions"],
            [1, 6, 30, 41],
            [1, 3, 8, 0],
            2,
        ),
        listed(
            "docker.io/library/rabbitmq:3.12.4",
            "messaging/broker",
            [1, 5, 20, 33],
            3,
        ),
        image(
            "ghcr.io/shop/mailer:0.9.12",
            &["messaging/mailer"],
            [0, 12, 7, 2],
            [0, 12, 6, 0],
            3,
        ),
        listed(
            "quay.io/argoproj/argocd:v2.9.3",
            "argocd/argocd-server",
            [0, 9, 14, 3],
            2,
        ),
        image(
            "docker.io/library/memcached:1.6.22",
            &["cache/fragments"],
            [0, 3, 28, 50],
            [0, 0, 2, 0],
            2,
        ),
        image(
            "ghcr.io/shop/legacy-soap:4.1",
            &["billing/legacy-soap"],
            [2, 8, 64, 90],
            [0, 0, 0, 0],
            4,
        ),
        listed(
            "ghcr.io/shop/ledger:5.0.2",
            "billing/ledger",
            [0, 0, 6, 3],
            2,
        ),
        listed(
            "ghcr.io/shop/pricing:2.2.0",
            "shop/pricing",
            [0, 0, 2, 0],
            2,
        ),
        listed(
            "gcr.io/distroless/static:nonroot",
            "shop/flags",
            [0, 0, 0, 0],
            2,
        ),
    ];
    if let Some(fixes) = &mut images[11].fixes {
        fixes.system = ImageSystem {
            name: "debian 9.13".to_string(),
            ended: true,
        };
    }
    images.push(ImageScan {
        counts: None,
        scanned_at: None,
        ..listed(
            "ghcr.io/shop/debug-tools:latest",
            "shop/debug-tools",
            [0; 4],
            0,
        )
    });
    images.push(ImageScan {
        counts: None,
        doubt: Some(ScanDoubt::ImageChanged),
        ..listed("ghcr.io/shop/front:3.3.0", "web/front", [0; 4], 1)
    });
    images
}

const LIMITS_MESSAGE: &str = "validation error: CPU and memory limits are required. rule \
     validate-resources failed at path /spec/containers/0/resources/limits/";

/// A rule: how bad it is, how many objects break it, and the first of them.
fn rule(
    source: RuleSource,
    [policy, title]: [&str; 2],
    severity: FlawSeverity,
    total: u32,
    objects: &[[&str; 3]],
    message: &str,
) -> RuleScan {
    RuleScan {
        source,
        policy: policy.to_string(),
        title: title.to_string(),
        severity,
        outcome: RuleOutcome::Fail,
        total,
        objects: objects
            .iter()
            .map(|[kind, namespace, name]| RuleObject {
                kind: kind.to_string(),
                namespace: Some(namespace.to_string()),
                name: name.to_string(),
                key: Some(key(kind, namespace, name)),
                outcome: RuleOutcome::Fail,
                message: message.to_string(),
            })
            .collect(),
    }
}

/// Every rule that is broken, as the core orders them.
pub fn rules() -> Vec<RuleScan> {
    use FlawSeverity::{High, Medium};
    let kyverno = || RuleSource::Policy("kyverno".to_string());
    let mut warned = rule(
        kyverno(),
        ["require-pod-probes", "Best Practices"],
        Medium,
        2,
        &[
            ["Deployment", "messaging", "mailer"],
            ["Deployment", "shop", "debug-tools"],
        ],
        "validation error: Liveness, readiness, or startup probes are required.",
    );
    warned.outcome = RuleOutcome::Warn;
    vec![
        rule(
            kyverno(),
            ["require-requests-limits", "Best Practices"],
            Medium,
            4,
            &[
                ["Deployment", "checkout", "checkout-api"],
                ["StatefulSet", "orders", "orders-db"],
                ["CronJob", "orders", "nightly-export"],
                ["Deployment", "web", "front"],
            ],
            LIMITS_MESSAGE,
        ),
        rule(
            kyverno(),
            ["disallow-capabilities-strict", "Pod Security Standards"],
            High,
            1,
            &[["DaemonSet", "kube-system", "cilium"]],
            "validation failure: Any capabilities added other than NET_BIND_SERVICE are disallowed.",
        ),
        rule(
            kyverno(),
            ["disallow-latest-tag", "Best Practices"],
            Medium,
            1,
            &[["Deployment", "shop", "debug-tools"]],
            "validation error: Using a mutable image tag e.g. 'latest' is not allowed.",
        ),
        warned,
        rule(
            RuleSource::Trivy,
            ["KSV-0014", "Root file system is not read-only"],
            High,
            24,
            &[
                ["Deployment", "checkout", "checkout-api"],
                ["Deployment", "shop", "catalog"],
                ["Deployment", "web", "front"],
            ],
            "Container 'app' should set 'securityContext.readOnlyRootFilesystem' to true",
        ),
        rule(
            RuleSource::Trivy,
            ["KSV-0001", "Can elevate its own privileges"],
            Medium,
            16,
            &[
                ["Deployment", "messaging", "mailer"],
                ["Deployment", "web", "front"],
            ],
            "Container 'app' should set 'securityContext.allowPrivilegeEscalation' to false",
        ),
    ]
}

/// Everything was read at 14:06: both tools, and what the page did not read by itself.
pub fn report() -> ScansReport {
    let images = images();
    let rules = rules();
    let serious = |image: &&ImageScan| image.counts.is_some_and(|counts| counts.serious() > 0);
    let of = |keep: &dyn Fn(&&ImageScan) -> bool| {
        u32::try_from(images.iter().filter(keep).count()).expect("a few")
    };
    ScansReport {
        tools: BOTH,
        read_at: Some(SCANS_NOW),
        images_total: of(&|_| true),
        images_read: ScanProgress {
            read: of(&|image| serious(image) && image.fixes.is_some()),
            total: of(&serious),
        },
        rules_read: ScanProgress {
            read: 180,
            total: 292,
        },
        images,
        rules,
        idle: 38,
        ..ScansReport::default()
    }
}

/// A refusal of the reports of Trivy, everywhere.
pub fn refused() -> ScanGap {
    ScanGap {
        read: ScanRead::Images,
        why: GapWhy::Forbidden,
        namespace: None,
        command: Some(
            "kubectl auth can-i list vulnerabilityreports.aquasecurity.github.io --all-namespaces"
                .to_string(),
        ),
        user: Some("dev".to_string()),
    }
}

/// The report before its first answer.
pub fn reading_report() -> ScansReport {
    ScansReport {
        tools: BOTH,
        reading: true,
        ..ScansReport::default()
    }
}

/// The kinds of the pages of a workload, and those of the reports of `tools`.
pub fn scan_kinds(tools: ScanTools) -> KindList {
    let mut kinds = super::upgrade::kinds();
    let model = kinds.kinds.first().expect("a kind").clone();
    let mut add = |group: &str, version: &str, plural: &str, name: &str| {
        let id = ResourceId::of(group, plural);
        kinds.kinds.push(ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: name.to_string(),
            group: group.to_string(),
            version: version.to_string(),
            plural: plural.to_string(),
            namespaced: true,
            category: KindCategory::Custom,
            ..model.clone()
        });
    };
    let trivy = "aquasecurity.github.io";
    if tools.images {
        add(
            trivy,
            "v1alpha1",
            "vulnerabilityreports",
            "VulnerabilityReport",
        );
    }
    if tools.checks {
        add(trivy, "v1alpha1", "configauditreports", "ConfigAuditReport");
    }
    if tools.policies {
        add(
            "wgpolicyk8s.io",
            "v1alpha2",
            "policyreports",
            "PolicyReport",
        );
    }
    kinds
}

/// The page with `report`, in a cluster that serves its tools.
pub fn scans_fixture(report: ScansReport) -> Fixture {
    let mut fixture = super::screen_two();
    fixture.now = SCANS_NOW;
    fixture.kinds = std::sync::Arc::new(scan_kinds(report.tools));
    fixture.data.scans = Some(Box::new(report));
    fixture
}

/// The page, with the focus and the rows of [`report`] for its keys.
pub fn scans_ui() -> UiState {
    let mut ui = UiState {
        screen: Screen::Scans,
        sidebar_cursor: Screen::Scans.into(),
        focus: Region::Table,
        ..UiState::default()
    };
    ui.scans.stops = stops(&report(), &ui);
    ui
}

/// The rows of `report` as `ui` shows them, for the keyboard.
pub fn stops(report: &ScansReport, ui: &UiState) -> Vec<crate::scans::Stop> {
    let catalog = kd_catalog::Catalog::french_utc();
    crate::scans::page(&catalog, report, &ui.scans, SCANS_NOW)
        .and_then(crate::scans::Shown::page)
        .map(|page| crate::scans::stops(&page))
        .unwrap_or_default()
}

/// What is known of `checkout-api`: its container, a sidecar nobody scanned, and the rules it
/// breaks.
pub fn workload_scans() -> WorkloadScans {
    let mut flaws = checkout_flaws();
    flaws[7].copies = 2;
    flaws.extend([
        flaw(
            FlawSeverity::Medium,
            "CVE-2026-10041",
            ["libxslt1.1", "1.1.35-1", "1.1.35-1+deb12u1"],
            "libxslt: type confusion in the key table",
        ),
        flaw(
            FlawSeverity::High,
            "CVE-2026-45853",
            ["zlib1g", "1:1.2.13.dfsg-1", ""],
            "zlib: integer overflow in zipOpenNewFileInZip4_6",
        ),
        flaw(
            FlawSeverity::High,
            "CVE-2026-31484",
            ["perl-base", "5.36.0-7", ""],
            "perl: CPAN.pm does not verify TLS certificates",
        ),
    ]);
    let broken = |source: RuleSource, names: [&str; 3], severity, message: &str| BrokenRule {
        source,
        policy: names[0].to_string(),
        rule: names[1].to_string(),
        title: names[2].to_string(),
        severity,
        outcome: RuleOutcome::Fail,
        message: message.to_string(),
    };
    WorkloadScans {
        tools: BOTH,
        read_at: Some(SCANS_NOW),
        containers: vec![
            ContainerScan {
                name: "api".to_string(),
                init: false,
                image: CHECKOUT.to_string(),
                finding: ContainerFinding::Read(Box::new(ContainerFlaws {
                    scanned_at: Some(SCANS_NOW - 2 * DAY),
                    doubt: None,
                    scanned: None,
                    system: ImageSystem {
                        name: "debian 12.5".to_string(),
                        ended: false,
                    },
                    counts: counts([4, 17, 41, 77]),
                    fixable: counts([4, 15, 28, 35]),
                    flaws,
                })),
            },
            ContainerScan {
                name: "envoy".to_string(),
                init: false,
                image: "envoyproxy/envoy:v1.29.1".to_string(),
                finding: ContainerFinding::Unscanned,
            },
        ],
        rules: vec![
            broken(
                RuleSource::Policy("kyverno".to_string()),
                [
                    "require-requests-limits",
                    "validate-resources",
                    "Best Practices",
                ],
                FlawSeverity::Medium,
                LIMITS_MESSAGE,
            ),
            broken(
                RuleSource::Trivy,
                ["KSV-0014", "", "Root file system is not read-only"],
                FlawSeverity::High,
                "Container 'api' should set 'securityContext.readOnlyRootFilesystem' to true",
            ),
        ],
        found: BOTH,
        ruled_at: Some(SCANS_NOW - 60 * 60_000),
        ..WorkloadScans::new(key("Deployment", "checkout", "checkout-api"))
    }
}

/// The detail of `checkout-api` on its tab, with `scans`.
pub fn tab_fixture(scans: Option<WorkloadScans>) -> Fixture {
    let tools = scans.as_ref().map_or(BOTH, |scans| scans.tools);
    let mut fixture = scans_fixture(ScansReport { tools, ..report() });
    fixture.data.workload_scans = scans.map(Box::new);
    fixture
}

/// The state of that detail, opened from the page.
pub fn tab_ui() -> UiState {
    let key = key("Deployment", "checkout", "checkout-api");
    UiState {
        screen: Screen::Kind(ResourceId::of("apps", "deployments")),
        focus: Region::Detail,
        detail: Some(DetailUi::new(key, DetailTab::Scans, Region::Table)),
        ..UiState::default()
    }
}
