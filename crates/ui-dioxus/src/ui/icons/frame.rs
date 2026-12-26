//! The icons of the frame (the sidebar and its rail, the top bar, the palette): Lucide, 24
//! grid, 1.75 stroke (`DESIGN.md`, Shapes). One icon, one meaning: an entry has its own, or
//! the one of its section ([`FrameIcon::of_section`]), and no two things share one.
//!
//! The shapes are Lucide icons (ISC License; some derived from Feather, MIT License), some
//! of them simplified: see `LICENSE-Lucide.txt` and NOTICE.

use dioxus::prelude::*;
use kd_api::Kind;
use kd_api::resources::{KindCategory, ResourceId, ResourceKind};

use crate::state::Screen;

/// An icon of the frame, by what it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameIcon {
    /// The Overview.
    Overview,
    /// The Issues screen.
    Issues,
    /// What changed: a clock that goes back.
    Changes,
    /// The access rights: a person, and what they may do.
    Rights,
    /// What the workloads ask for and use: a ruler.
    Sizing,
    /// What the scanners found: the frame of a scan, and its line.
    Scans,
    /// The rules of the cluster: a shield, and a check.
    Compliance,
    /// Who can talk to whom: one arrow each way.
    Talk,
    /// Nodes.
    Nodes,
    /// Namespaces.
    Namespaces,
    /// Events.
    Events,
    /// Pods.
    Pods,
    /// Deployments.
    Deployments,
    /// StatefulSets.
    StatefulSets,
    /// DaemonSets: one Pod in every cell.
    DaemonSets,
    /// Jobs.
    Jobs,
    /// CronJobs.
    CronJobs,
    /// ConfigMaps.
    ConfigMaps,
    /// Secrets.
    Secrets,
    /// Services.
    Services,
    /// Ingresses.
    Ingresses,
    /// The port-forwards.
    PortForwards,
    /// PersistentVolumeClaims.
    Claims,
    /// The kinds of External Secrets.
    ExternalSecrets,
    /// The kinds of Argo CD.
    Argo,
    /// The kinds of cert-manager.
    CertManager,
    /// "Cluster", and its kinds without an icon of their own.
    Cluster,
    /// "Workloads", as above.
    Workloads,
    /// "Config", as above.
    Config,
    /// "Network", as above.
    Network,
    /// "Storage", as above.
    Storage,
    /// "Helm": the releases.
    Helm,
    /// "Access control", as above.
    Access,
    /// "Custom resources", as above.
    Custom,
    /// The assistant.
    Assistant,
    /// The language of the app.
    Language,
    /// "⋯".
    More,
    /// The search row and the field of the palette.
    Search,
    /// What cannot change without a question ("Protected").
    Lock,
    /// Folds and unfolds the sidebar.
    Fold,
    /// The context switcher opens a list.
    Switch,
    /// A section or a group is open.
    Open,
    /// A section or a group is folded.
    Folded,
    /// Cancels what is under way.
    Cancel,
    /// Something the host says.
    Notice,
    /// A newer version of the app.
    NewVersion,
    /// The page before an upgrade of the cluster.
    Upgrade,
    /// The page "Compare": two panes side by side.
    Compare,
    /// The page "All my clusters": one row over another.
    Clusters,
    /// The light of the day.
    Sun,
    /// The light of the night.
    Moon,
}

/// Rounded rectangles and circles are written as paths: one kind of shape to draw.
const HEXAGON: &str = "M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z";

impl FrameIcon {
    /// The icon of the entry of `screen`, whose kind is `kind` (none for the pages that are
    /// not a list of a kind) in the section `category`.
    pub fn of_entry(
        screen: Screen,
        kind: Option<&ResourceKind>,
        category: KindCategory,
    ) -> FrameIcon {
        match screen {
            Screen::Overview => FrameIcon::Overview,
            Screen::Issues => FrameIcon::Issues,
            Screen::Changes => FrameIcon::Changes,
            Screen::Access => FrameIcon::Rights,
            Screen::Sizing => FrameIcon::Sizing,
            Screen::Scans => FrameIcon::Scans,
            Screen::Compliance => FrameIcon::Compliance,
            Screen::Talk => FrameIcon::Talk,
            Screen::Upgrade => FrameIcon::Upgrade,
            Screen::Compare => FrameIcon::Compare,
            Screen::Clusters => FrameIcon::Clusters,
            Screen::Pods => FrameIcon::Pods,
            Screen::ExternalSecrets => FrameIcon::ExternalSecrets,
            Screen::PortForwards => FrameIcon::PortForwards,
            Screen::Kind(id) => FrameIcon::of_kind(id).unwrap_or_else(|| {
                match kind.filter(|_| category == KindCategory::Custom) {
                    Some(kind) => FrameIcon::of_group(&kind.group),
                    None => FrameIcon::of_section(category),
                }
            }),
        }
    }

    /// The icon of an object of `kind` in the palette.
    pub fn of_object(kind: Kind, kinds: &kd_api::resources::KindList) -> FrameIcon {
        match kind {
            Kind::Pod => FrameIcon::Pods,
            Kind::Secret => FrameIcon::Secrets,
            Kind::ConfigMap => FrameIcon::ConfigMaps,
            Kind::ExternalSecret | Kind::SecretStore | Kind::ClusterSecretStore => {
                FrameIcon::ExternalSecrets
            }
            Kind::Resource(id) => match kinds.get(id) {
                Some(known) => FrameIcon::of_entry(Screen::Kind(id), Some(known), known.category),
                None => FrameIcon::of_kind(id).unwrap_or(FrameIcon::Custom),
            },
            _ => FrameIcon::Custom,
        }
    }

    /// The icon a built-in kind has of its own.
    fn of_kind(id: ResourceId) -> Option<FrameIcon> {
        let own = [
            ("", "nodes", FrameIcon::Nodes),
            ("", "namespaces", FrameIcon::Namespaces),
            ("", "events", FrameIcon::Events),
            ("apps", "deployments", FrameIcon::Deployments),
            ("apps", "statefulsets", FrameIcon::StatefulSets),
            ("apps", "daemonsets", FrameIcon::DaemonSets),
            ("batch", "jobs", FrameIcon::Jobs),
            ("batch", "cronjobs", FrameIcon::CronJobs),
            ("", "configmaps", FrameIcon::ConfigMaps),
            ("", "secrets", FrameIcon::Secrets),
            ("", "services", FrameIcon::Services),
            ("networking.k8s.io", "ingresses", FrameIcon::Ingresses),
            ("", "persistentvolumeclaims", FrameIcon::Claims),
        ];
        own.into_iter()
            .find(|(group, plural, _)| ResourceId::of(group, plural) == id)
            .map(|(_, _, icon)| icon)
    }

    /// The icon of an API group of custom resources.
    pub fn of_group(group: &str) -> FrameIcon {
        match group {
            "external-secrets.io" => FrameIcon::ExternalSecrets,
            "argoproj.io" => FrameIcon::Argo,
            "cert-manager.io" => FrameIcon::CertManager,
            _ => FrameIcon::Custom,
        }
    }

    /// The icon of a section.
    pub fn of_section(category: KindCategory) -> FrameIcon {
        match category {
            KindCategory::Cluster => FrameIcon::Cluster,
            KindCategory::Workloads => FrameIcon::Workloads,
            KindCategory::Config => FrameIcon::Config,
            KindCategory::Network => FrameIcon::Network,
            KindCategory::Storage => FrameIcon::Storage,
            KindCategory::Helm => FrameIcon::Helm,
            KindCategory::Access => FrameIcon::Access,
            KindCategory::Custom => FrameIcon::Custom,
        }
    }

    /// The paths of the shape, on the 24 grid.
    fn paths(self) -> &'static [&'static str] {
        match self {
            FrameIcon::Overview => &["M12 14.5 16 9", "M3.3 19a10 10 0 1 1 17.4 0"],
            FrameIcon::Issues => &[
                "m21.7 18-8-14a2 2 0 0 0-3.5 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.7-3",
                "M12 9v4",
                "M12 17h.01",
            ],
            FrameIcon::Rights => &[
                "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2",
                "M5 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0",
                "m16 11 2 2 4-4",
            ],
            FrameIcon::Sizing => &[
                "M21.3 15.3a2.4 2.4 0 0 1 0 3.4l-2.6 2.6a2.4 2.4 0 0 1-3.4 0L2.7 8.7a2.41 2.41 0 0 1 0-3.4l2.6-2.6a2.41 2.41 0 0 1 3.4 0Z",
                "m14.5 12.5 2-2M11.5 9.5l2-2M8.5 6.5l2-2M17.5 15.5l2-2",
            ],
            FrameIcon::Scans => &[
                "M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2",
                "M7 12h10",
            ],
            FrameIcon::Compliance => &[
                "M20 13c0 5-3.5 7.5-7.7 8.9a1 1 0 0 1-.7 0C7.500 20.500 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.500-1.200 6.200-2.700a1.200 1.200 0 0 1 1.600 0C14.500 3.800 17 5 19 5a1 1 0 0 1 1 1z",
                "m9 12 2 2 4-4",
            ],
            FrameIcon::Talk => &["m16 3 4 4-4 4", "M20 7H4", "m8 21-4-4 4-4", "M4 17h16"],
            FrameIcon::Changes => &[
                "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8",
                "M3 3v5h5",
                "M12 7v5l4 2",
            ],
            FrameIcon::Nodes => &[
                "M4.5 3h15a2 2 0 0 1 2 2v3.5a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z",
                "M4.5 13.5h15a2 2 0 0 1 2 2V19a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2v-3.5a2 2 0 0 1 2-2z",
                "M6.5 6.75h.01M6.5 17.25h.01",
            ],
            FrameIcon::Namespaces => &[
                "m12 2.5 9.5 5-9.5 5-9.5-5z",
                "m2.5 12 9.5 5 9.5-5",
                "m2.5 16.5 9.5 5 9.5-5",
            ],
            FrameIcon::Events => &["M22 12h-4l-3 8.5L9 3.5 6 12H2"],
            FrameIcon::Pods => &[HEXAGON],
            FrameIcon::Deployments => &[HEXAGON, "m3.3 7 8.7 5 8.7-5", "M12 22V12"],
            FrameIcon::StatefulSets => &[
                "M3.5 5a8.5 3 0 1 0 17 0a8.5 3 0 1 0-17 0",
                "M3.5 5v14a8.5 3 0 0 0 17 0V5",
                "M3.5 12a8.5 3 0 0 0 17 0",
            ],
            FrameIcon::DaemonSets => &[
                "M4 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z",
                "M15 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z",
                "M15 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z",
                "M4 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z",
            ],
            FrameIcon::Jobs => &["m7 4 13 8-13 8z"],
            FrameIcon::CronJobs => &[
                "M5 4.5h14a2 2 0 0 1 2 2v13a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-13a2 2 0 0 1 2-2z",
                "M3 9.5h18M8 2.5v4M16 2.5v4",
            ],
            FrameIcon::ConfigMaps => &[
                "M15 2.5H6.5a2 2 0 0 0-2 2v15a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2V7Z",
                "M14.5 2.5v4a1.5 1.5 0 0 0 1.5 1.5h3.5",
                "M8.5 13h7M8.5 17h5",
            ],
            FrameIcon::Secrets => &[
                "M2.5 15.5a5 5 0 1 0 10 0a5 5 0 1 0-10 0",
                "m21 2-9.6 9.6",
                "m15.5 7.5 3 3L22 7l-3-3",
            ],
            FrameIcon::Services => &[
                "M3.5 5.5a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0",
                "M3.5 18.5a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0",
                "M15.5 7.5a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0",
                "M6 8v8",
                "M18 10c0 4-4 5-10 6.6",
            ],
            FrameIcon::Ingresses => &[
                "M2.5 12a9.5 9.5 0 1 0 19 0a9.5 9.5 0 1 0-19 0",
                "M12 2.5a14 14 0 0 0 0 19 14 14 0 0 0 0-19",
                "M2.5 12h19",
            ],
            FrameIcon::PortForwards => &[
                "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71",
                "M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71",
            ],
            FrameIcon::Claims => &[
                "M22 12h-6l-2 3h-4l-2-3H2",
                "M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z",
            ],
            FrameIcon::ExternalSecrets => &[
                "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z",
            ],
            FrameIcon::Argo => &[
                "M3 12a9 9 0 0 1 15.7-6L21 8",
                "M21 3v5h-5",
                "M21 12a9 9 0 0 1-15.7 6L3 16",
                "M8 16H3v5",
            ],
            FrameIcon::CertManager => &[
                "M6.5 8.5a5.5 5.5 0 1 0 11 0a5.5 5.5 0 1 0-11 0",
                "M15.2 13 16.8 22 12 19.3 7.2 22l1.6-9",
            ],
            FrameIcon::Cluster => &[
                "M4 12a8 8 0 1 0 16 0a8 8 0 1 0-16 0",
                "M9.5 12a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0",
                "M12 2v7.5M12 14.5V22M22 12h-7.5M9.5 12H2",
                "m19 5-5.23 5.23M19 19l-5.23-5.23M10.23 13.77 5 19M10.23 10.23 5 5",
            ],
            FrameIcon::Workloads => &[
                "M2.97 12.92A2 2 0 0 0 2 14.63v3.24a2 2 0 0 0 .97 1.71l3 1.8a2 2 0 0 0 2.06 0L12 19v-5.5l-5-3-4.03 2.42Z",
                "m7 16.5-4.74-2.85M7 16.5l5-3M7 16.5v5.17",
                "M12 13.5V19l3.97 2.38a2 2 0 0 0 2.06 0l3-1.8a2 2 0 0 0 .97-1.71v-3.24a2 2 0 0 0-.97-1.71L17 10.5l-5 3Z",
                "m17 16.5-5-3M17 16.5l4.74-2.85M17 16.5v5.17",
                "M7.97 4.42A2 2 0 0 0 7 6.13v4.37l5 3 5-3V6.13a2 2 0 0 0-.97-1.71l-3-1.8a2 2 0 0 0-2.06 0l-3 1.8Z",
                "M12 8 7.26 5.15M12 8l4.74-2.85M12 13.5V8",
            ],
            FrameIcon::Config => {
                &["M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1.5 14h5M9.5 8h5M17.5 16h5"]
            }
            FrameIcon::Network => &[
                "M17 16h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z",
                "M3 16h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z",
                "M10 2h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1z",
                "M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3M12 12V8",
            ],
            FrameIcon::Storage => &[
                "M2.21 11.58a2 2 0 0 0-.21.9V18a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-5.53a2 2 0 0 0-.21-.9L18.55 5.11A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z",
                "M21.95 12.01H2.05",
                "M6 16h.01M10 16h.01",
            ],
            // The wheel of a ship.
            FrameIcon::Helm => &[
                "M20 12a8 8 0 1 1-16 0a8 8 0 0 1 16 0z",
                "M14.5 12a2.5 2.5 0 1 1-5 0a2.5 2.5 0 0 1 5 0z",
                "M12 2v7.5",
                "M12 14.5V22",
                "M2 12h7.5",
                "M14.5 12H22",
                "m5 5 5.23 5.23",
                "m13.77 13.77 5.23 5.23",
                "m19 5-5.23 5.23",
                "M10.23 13.77 5 19",
            ],
            FrameIcon::Access => &[
                "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2",
                "M5 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0",
                "M16 3.13a4 4 0 0 1 0 7.74M22 21v-2a4 4 0 0 0-3-3.87",
            ],
            FrameIcon::Custom => &[
                "M15.39 4.39a1 1 0 0 0 1.68-.474 2.5 2.5 0 1 1 3.014 3.015 1 1 0 0 0-.474 1.68l1.683 1.682a2.414 2.414 0 0 1 0 3.414L19.61 15.39a1 1 0 0 1-1.68-.474 2.5 2.5 0 1 0-3.014 3.015 1 1 0 0 1 .474 1.68l-1.683 1.682a2.414 2.414 0 0 1-3.414 0L8.61 19.61a1 1 0 0 0-1.68.474 2.5 2.5 0 1 1-3.014-3.015 1 1 0 0 0 .474-1.68l-1.683-1.682a2.414 2.414 0 0 1 0-3.414L4.39 8.61a1 1 0 0 1 1.68.474 2.5 2.5 0 1 0 3.014-3.015 1 1 0 0 1-.474-1.68l1.683-1.682a2.414 2.414 0 0 1 3.414 0z",
            ],
            FrameIcon::Assistant => &["M13 2 4 14h7l-1 8 9-12h-7z"],
            FrameIcon::Language => &[
                "m5 8 6 6M4 14l6-6 2-3M2 5h12M7 2h1",
                "m22 22-5-10-5 10M14 18h6",
            ],
            FrameIcon::More => &[
                "M11 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0",
                "M18 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0",
                "M4 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0",
            ],
            FrameIcon::Search => &[
                "M3.5 11a7.5 7.5 0 1 0 15 0a7.5 7.5 0 1 0-15 0",
                "m20.5 20.5-4.2-4.2",
            ],
            FrameIcon::Lock => &[
                "M6 10.5h12a2 2 0 0 1 2 2V19a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-6.5a2 2 0 0 1 2-2z",
                "M7.5 10.5V7a4.5 4.5 0 0 1 9 0v3.5",
            ],
            FrameIcon::Fold => &[
                "M5 3.5h14a2.5 2.5 0 0 1 2.5 2.5v12a2.5 2.5 0 0 1-2.5 2.5H5A2.5 2.5 0 0 1 2.5 18V6A2.5 2.5 0 0 1 5 3.5z",
                "M9 3.5v17",
            ],
            FrameIcon::Switch => &["m7 15 5 5 5-5", "m7 9 5-5 5 5"],
            FrameIcon::Open => &["m6 9 6 6 6-6"],
            FrameIcon::Folded => &["m9 18 6-6-6-6"],
            FrameIcon::Cancel => &["M18 6 6 18", "m6 6 12 12"],
            FrameIcon::Notice => &[
                "M2.5 12a9.5 9.5 0 1 0 19 0a9.5 9.5 0 1 0-19 0",
                "M12 16v-4",
                "M12 8h.01",
            ],
            FrameIcon::NewVersion | FrameIcon::Upgrade => &[
                "M2.5 12a9.5 9.5 0 1 0 19 0a9.5 9.5 0 1 0-19 0",
                "m16 12-4-4-4 4",
                "M12 16V8",
            ],
            FrameIcon::Compare => &[
                "M5 4h3.5A1.5 1.5 0 0 1 10 5.5v13A1.5 1.5 0 0 1 8.5 20H5a1.5 1.5 0 0 1-1.5-1.5v-13A1.5 1.5 0 0 1 5 4z",
                "M15.5 4H19a1.5 1.5 0 0 1 1.5 1.5v13A1.5 1.5 0 0 1 19 20h-3.5a1.5 1.5 0 0 1-1.5-1.5v-13A1.5 1.5 0 0 1 15.5 4z",
            ],
            FrameIcon::Clusters => &["M4 4.5h16v5H4zM4 14.5h16v5H4z", "M7.5 7h.01M7.5 17h.01"],
            FrameIcon::Sun => &[
                "M8 12a4 4 0 1 0 8 0a4 4 0 1 0-8 0",
                "M12 2v2M12 20v2M2 12h2M20 12h2",
                "m4.93 4.93 1.41 1.41M17.66 17.66l1.41 1.41M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41",
            ],
            FrameIcon::Moon => &["M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9z"],
        }
    }

    /// The icon, `size` pixels wide, in the color of the text around it.
    pub fn draw(self, size: u32) -> Element {
        let paths = self.paths().iter().enumerate();
        rsx! {
            svg {
                class: "icon",
                width: "{size}",
                height: "{size}",
                view_box: "0 0 24 24",
                fill: "none",
                stroke: "currentColor",
                stroke_width: "1.75",
                stroke_linecap: "round",
                stroke_linejoin: "round",
                "aria-hidden": "true",
                for (index , path) in paths {
                    path { key: "{index}", d: "{path}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// One icon, one meaning: no two things of the sidebar share a shape, and a kind
    /// without an icon of its own takes the one of its section, or of its API group.
    #[test]
    fn an_icon_has_one_meaning() {
        use FrameIcon::*;
        let all = [
            Overview,
            Issues,
            Changes,
            Talk,
            Nodes,
            Namespaces,
            Events,
            Pods,
            Deployments,
            StatefulSets,
            DaemonSets,
            Jobs,
            CronJobs,
            ConfigMaps,
            Secrets,
            Services,
            Ingresses,
            PortForwards,
            Claims,
            ExternalSecrets,
            Argo,
            CertManager,
            Cluster,
            Workloads,
            Config,
            Network,
            Storage,
            Helm,
            Access,
            Custom,
            Assistant,
            Language,
            More,
            Search,
            Lock,
            Fold,
            Notice,
            NewVersion,
            Compare,
        ];
        let shapes: HashSet<&[&str]> = all.iter().map(|icon| icon.paths()).collect();
        assert_eq!(shapes.len(), all.len());

        let of = |group: &str, plural: &str, category: KindCategory| {
            let id = ResourceId::of(group, plural);
            let kind = ResourceKind {
                id,
                kind: Kind::Resource(id),
                name: plural.to_string(),
                group: group.to_string(),
                version: "v1".to_string(),
                plural: plural.to_string(),
                namespaced: true,
                can_list: true,
                can_watch: true,
                category,
                dedicated_page: false,
            };
            FrameIcon::of_entry(Screen::Kind(id), Some(&kind), category)
        };
        assert_eq!(of("", "nodes", KindCategory::Cluster), Nodes);
        assert_eq!(of("", "leases", KindCategory::Config), Config);
        assert_eq!(
            of("external-secrets.io", "secretstores", KindCategory::Custom),
            ExternalSecrets
        );
        assert_eq!(of("example.com", "widgets", KindCategory::Custom), Custom);
    }
}
