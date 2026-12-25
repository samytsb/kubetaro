//! The page of what changed on 25/12/2026 at 14:06 UTC: a new version of `checkout/api`
//! whose Pods crash, among the changes of a normal day, with two times the app was closed.

use kd_api::changes::{
    Change, ChangeFocus, ChangeGap, ChangeId, ChangeLine, ChangeList, ChangeQuery, ChangeWhat,
    FOCUS_AFTER_MS, FOCUS_BEFORE_MS, GapReason,
};
use kd_api::resources::{ResourceId, argo};
use kd_api::{Kind, ObjectKey, UnixMillis};

use crate::source::Fixture;
use crate::state::{Region, Screen, UiState};

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

/// 25/12/2026 14:06 UTC.
pub const CHANGES_NOW: UnixMillis = 1_798_207_560_000;

/// `hour`:`minute` of the day `days` before.
pub fn at(days: i64, hour: i64, minute: i64) -> UnixMillis {
    CHANGES_NOW - (14 * 60 + 6) * MINUTE - days * DAY + (hour * 60 + minute) * MINUTE
}

/// The key of an object of `kind`.
pub fn object(kind: &str, namespace: &str, name: &str) -> ObjectKey {
    let kind = match kind {
        "Deployment" => Kind::Resource(ResourceId::of("apps", "deployments")),
        "StatefulSet" => Kind::Resource(ResourceId::of("apps", "statefulsets")),
        "DaemonSet" => Kind::Resource(ResourceId::of("apps", "daemonsets")),
        "Application" => Kind::Resource(argo::applications()),
        "ExternalSecret" => Kind::ExternalSecret,
        "Secret" => Kind::Secret,
        "ConfigMap" => Kind::ConfigMap,
        _ => Kind::Owner,
    };
    ObjectKey::namespaced(kind, namespace, name)
}

fn change(
    record: u64,
    at: UnixMillis,
    kind: &str,
    namespace: &str,
    name: &str,
    what: ChangeWhat,
) -> Change {
    let end = matches!(
        what,
        ChangeWhat::Recovered { .. } | ChangeWhat::Ready { .. }
    );
    Change {
        id: ChangeId { record, end },
        at,
        exact: true,
        unseen: false,
        object: object(kind, namespace, name),
        kind: kind.to_string(),
        deploys_to: None,
        what,
    }
}

fn version(number: Option<u32>, repository: &str, tags: Option<(&str, &str)>) -> ChangeWhat {
    let image = |tag: &str| format!("registry.example.com/{repository}:{tag}");
    ChangeWhat::Version {
        number,
        image: tags.map(|(new, _)| image(new)),
        before: tags.map(|(_, old)| image(old)),
    }
}

fn failing(pods: u32, reason: &str) -> ChangeWhat {
    ChangeWhat::Failing {
        pods,
        reasons: vec![reason.to_string()],
        lasted: None,
    }
}

fn not_ready() -> ChangeWhat {
    ChangeWhat::NotReady {
        reason: Some("SecretSyncedError".to_string()),
        lasted: None,
    }
}

fn deleted(names: &[&str]) -> ChangeWhat {
    ChangeWhat::Deleted {
        count: u32::try_from(names.len()).unwrap_or(u32::MAX),
        names: names.iter().map(|name| (*name).to_string()).collect(),
    }
}

fn synced(revision: &str) -> ChangeWhat {
    ChangeWhat::Synced {
        revision: Some(revision.to_string()),
        automated: Some(true),
    }
}

fn closed(from: UnixMillis, to: UnixMillis) -> ChangeLine {
    ChangeLine::Gap(ChangeGap {
        from,
        to: Some(to),
        reason: GapReason::Closed,
    })
}

/// The last 24 hours.
pub fn change_list() -> ChangeList {
    let line = |change: Change| ChangeLine::Change(Box::new(change));
    let unseen = |change: Change| {
        ChangeLine::Change(Box::new(Change {
            unseen: true,
            ..change
        }))
    };
    let lines = vec![
        line(change(
            20,
            at(0, 14, 6),
            "ExternalSecret",
            "checkout",
            "db",
            not_ready(),
        )),
        line(change(
            19,
            at(0, 14, 4),
            "Deployment",
            "checkout",
            "api",
            failing(3, "CrashLoopBackOff"),
        )),
        line(change(
            18,
            at(0, 14, 2),
            "Deployment",
            "checkout",
            "api",
            version(Some(12), "checkout/api", Some(("2.4.0", "2.3.9"))),
        )),
        line(change(
            17,
            at(0, 14, 1),
            "Application",
            "argocd",
            "checkout",
            synced("3f2a91c0d4e5f60718293a4b5c6d7e8f90a1b2c3"),
        )),
        line(change(
            16,
            at(0, 13, 47),
            "StatefulSet",
            "cache",
            "redis",
            ChangeWhat::Recovered { after: 6 * MINUTE },
        )),
        line(change(
            16,
            at(0, 13, 41),
            "StatefulSet",
            "cache",
            "redis",
            failing(1, "OOMKilled"),
        )),
        ChangeLine::Change(Box::new(Change {
            exact: false,
            unseen: true,
            ..change(
                15,
                at(0, 13, 38),
                "ConfigMap",
                "search",
                "search-synonyms",
                deleted(&["search-synonyms"]),
            )
        })),
        closed(at(0, 12, 10), at(0, 13, 38)),
        unseen(change(
            14,
            at(0, 12, 52),
            "DaemonSet",
            "kube-system",
            "aws-node",
            version(None, "eks/amazon-k8s-cni", Some(("v1.19.2", "v1.19.0"))),
        )),
        line(change(
            13,
            at(0, 11, 58),
            "Secret",
            "payments",
            "payments-tls",
            ChangeWhat::Written { times: 1 },
        )),
        line(change(
            12,
            at(0, 11, 30),
            "Deployment",
            "payments",
            "legacy-cron",
            deleted(&["legacy-cron"]),
        )),
        line(change(
            11,
            at(0, 10, 15),
            "Deployment",
            "search",
            "search-api",
            version(None, "search/api", None),
        )),
        line(change(
            10,
            at(0, 9, 40),
            "ExternalSecret",
            "payments",
            "stripe-keys",
            ChangeWhat::Ready { after: 22 * MINUTE },
        )),
        line(change(
            10,
            at(0, 9, 18),
            "ExternalSecret",
            "payments",
            "stripe-keys",
            not_ready(),
        )),
        line(change(
            9,
            at(0, 9, 5),
            "Application",
            "argocd",
            "ingest",
            ChangeWhat::SyncFailed {
                revision: Some("b81c0d4e5f60718293a4b5c6d7e8f90a1b2c3d4e".to_string()),
                automated: Some(false),
            },
        )),
        closed(at(1, 19, 20), at(0, 8, 52)),
        line(change(
            8,
            at(1, 18, 44),
            "Deployment",
            "web",
            "storefront",
            version(
                Some(87),
                "web/storefront",
                Some(("2026.12.24-1", "2026.12.23-4")),
            ),
        )),
        line(change(
            7,
            at(1, 17, 31),
            "ConfigMap",
            "web",
            "storefront-env-7c9f",
            deleted(&[
                "storefront-env-7c9f",
                "storefront-env-81aa",
                "nginx-conf-55d2",
            ]),
        )),
        line(change(
            6,
            at(1, 16, 2),
            "Deployment",
            "batch",
            "batch-runner",
            ChangeWhat::Recovered { after: 41 * MINUTE },
        )),
        line(change(
            6,
            at(1, 15, 21),
            "Deployment",
            "batch",
            "batch-runner",
            failing(12, "ImagePullBackOff"),
        )),
    ];
    ChangeList {
        at: CHANGES_NOW,
        query: ChangeQuery::default(),
        from: CHANGES_NOW - DAY,
        to: CHANGES_NOW,
        lines,
        cut: false,
        followed_since: Some(at(1, 15, 10)),
        external_secrets_only_before: None,
        current: None,
    }
}

/// The failure of `checkout/api`.
pub fn api_failure() -> ChangeFocus {
    ChangeFocus {
        object: object("Deployment", "checkout", "api"),
        at: at(0, 14, 4),
    }
}

/// The page around [`api_failure`]: what is in its namespace, from 13:04 to 14:06.
pub fn around_list() -> ChangeList {
    let failure = api_failure();
    let (from, to) = (failure.at - FOCUS_BEFORE_MS, failure.at + FOCUS_AFTER_MS);
    let mut list = change_list();
    list.lines.retain(|line| match line {
        ChangeLine::Change(change) => {
            change.at >= from
                && (change.object.namespace == failure.object.namespace
                    || change.object.name == "checkout")
        }
        ChangeLine::Gap(_) => false,
    });
    ChangeList {
        query: ChangeQuery {
            focus: Some(failure),
            ..ChangeQuery::default()
        },
        from,
        to: to.min(CHANGES_NOW),
        followed_since: None,
        current: Some(ChangeId {
            record: 19,
            end: false,
        }),
        ..list
    }
}

/// The app with `list` on its page, the cluster of the Issues screen behind it.
pub fn changes_view(list: Option<ChangeList>) -> Fixture {
    let mut fixture = super::issues_view();
    fixture.now = CHANGES_NOW;
    fixture.data.changes = list.map(Box::new);
    fixture
}

/// The UI on that page, the focus in its list.
pub fn changes_ui() -> UiState {
    UiState {
        screen: Screen::Changes,
        sidebar_cursor: Screen::Changes.into(),
        focus: Region::Table,
        ..UiState::default()
    }
}
