//! Upgrades and roll backs, with a `helm` that is a script of the test: what is asked of it,
//! what it gets, how it is stopped, what a change does and what is hidden. Every release is
//! invented; the real `helm` is never run.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
#[cfg(unix)]
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::read::GzDecoder;
use kd_api::edit::EditChangeKind;
use kd_api::helm_change::{ChangeGoal, ChangeReview, KeptChart};
#[cfg(unix)]
use secrecy::SecretString;
use serde_json::{Value, json};

use super::revision::{upgradable, values_text};
use super::*;

const WITNESS: &str = "kd-witness-upgrade";

/// Whole paths on this system, for the arguments only: nothing is there.
const CHART: &str = if cfg!(windows) {
    r"C:\private\chart.tgz"
} else {
    "/private/chart.tgz"
};
const CHART_FOLDER: &str = if cfg!(windows) {
    r"C:\work\-chart"
} else {
    "/work/-chart"
};

const HELM_3: HelmVersion = HelmVersion {
    major: 3,
    minor: 19,
};
const HELM_4: HelmVersion = HelmVersion { major: 4, minor: 1 };

fn place() -> Place {
    Place {
        context: "prod $(touch pwned)".to_string(),
        namespace: "shop".to_string(),
        release: "web".to_string(),
    }
}

fn args(call: &Call<'_>, version: HelmVersion) -> Vec<String> {
    let args = call.args(version).expect("arguments");
    args.into_iter()
        .map(|arg| arg.into_string().expect("text"))
        .collect()
}

// ---------------------------------------------------------------- what is asked

#[test]
fn the_versions_of_helm_are_told_apart() {
    assert_eq!(HelmVersion::of("v3.19.2\n"), Some(HELM_3));
    assert_eq!(HelmVersion::of("v4.1.0-rc.1+g0123abc"), Some(HELM_4));
    assert_eq!(HelmVersion::of("version.BuildInfo{}"), None);
    assert_eq!(HelmVersion::of(""), None);
    assert!(HELM_3.is_enough() && HELM_4.is_enough());
    for old in ["v2.17.0", "v3.12.3"] {
        assert!(
            !HelmVersion::of(old).expect("a version").is_enough(),
            "{old}"
        );
    }
}

#[test]
fn an_upgrade_is_what_was_simulated() {
    let (place, chart) = (place(), Path::new(CHART));
    let shared = [
        "upgrade",
        "web",
        CHART,
        "--kube-context=prod $(touch pwned)",
        "--namespace=shop",
        "--reset-values",
        "--values=-",
        "--output=json",
    ];
    for version in [HELM_3, HELM_4] {
        let dry = args(
            &Call::DryRun {
                place: &place,
                chart,
            },
            version,
        );
        assert_eq!(dry[..shared.len()], shared);
        assert_eq!(dry[shared.len()..], ["--dry-run=server"]);
        let plain = Call::Upgrade {
            place: &place,
            chart,
            revert: false,
        };
        assert_eq!(args(&plain, version), shared);
        let revert = Call::Upgrade {
            place: &place,
            chart,
            revert: true,
        };
        let flag = if version == HELM_3 {
            "--atomic"
        } else {
            "--rollback-on-failure"
        };
        assert_eq!(args(&revert, version)[shared.len()..], [flag]);
    }
    let back = Call::Rollback {
        place: &place,
        to: 12,
    };
    assert_eq!(
        args(&back, HELM_3),
        [
            "rollback",
            "web",
            "12",
            "--kube-context=prod $(touch pwned)",
            "--namespace=shop",
        ]
    );
}

#[test]
fn a_chart_is_asked_for_by_name_address_or_folder() {
    let folder = Path::new("/private/room");
    let pull = |from: &Remote, version: &str| {
        args(
            &Call::Pull {
                from,
                version,
                folder,
            },
            HELM_4,
        )
    };
    assert_eq!(
        pull(&Remote::Named("bitnami/redis".to_string()), "4.3.0"),
        [
            "pull",
            "bitnami/redis",
            "--version=4.3.0",
            "--destination=/private/room",
        ]
    );
    let repository = Remote::In {
        chart: "web".to_string(),
        url: "https://charts.example.com".to_string(),
    };
    assert_eq!(
        pull(&repository, ""),
        [
            "pull",
            "web",
            "--repo=https://charts.example.com",
            "--destination=/private/room",
        ]
    );
    let package = Call::Package {
        chart: Path::new(CHART_FOLDER),
        folder,
    };
    assert_eq!(
        args(&package, HELM_3),
        ["package", CHART_FOLDER, "--destination=/private/room"]
    );
    assert_eq!(
        args(&Call::Search { chart: "web" }, HELM_3),
        ["search", "repo", "web", "--versions", "--output=json"]
    );
}

#[test]
fn what_could_be_an_option_is_refused() {
    let chart = Path::new(CHART);
    let bad = ["", "-x", "--kubeconfig=/tmp/x", "a\nb", "a\0b"];
    for bad in bad {
        for at in 0..3 {
            let mut place = place();
            *[&mut place.context, &mut place.namespace, &mut place.release][at] = bad.to_string();
            let place = &place;
            for call in [
                Call::DryRun { place, chart },
                Call::Upgrade {
                    place,
                    chart,
                    revert: false,
                },
                Call::Rollback { place, to: 1 },
            ] {
                assert_eq!(call.args(HELM_3), Err(Refused), "{bad:?} {at}");
            }
        }
        assert_eq!(Call::Search { chart: bad }.args(HELM_3), Err(Refused));
        for from in [
            Remote::Named(bad.to_string()),
            Remote::In {
                chart: bad.to_string(),
                url: "https://charts.example.com".to_string(),
            },
            Remote::In {
                chart: "web".to_string(),
                url: bad.to_string(),
            },
        ] {
            let call = Call::Pull {
                from: &from,
                version: "",
                folder: chart,
            };
            assert_eq!(call.args(HELM_3), Err(Refused), "{from:?}");
        }
    }
    let version = Call::Pull {
        from: &Remote::Named("a/web".to_string()),
        version: "-1",
        folder: chart,
    };
    assert_eq!(version.args(HELM_3), Err(Refused));
    // A path that is not whole, and the revision `helm` reads as "the one before".
    let place = place();
    let relative = Call::DryRun {
        place: &place,
        chart: Path::new("-chart.tgz"),
    };
    assert_eq!(relative.args(HELM_3), Err(Refused));
    let zero = Call::Rollback {
        place: &place,
        to: 0,
    };
    assert_eq!(zero.args(HELM_3), Err(Refused));
}

// ---------------------------------------------------------------- how it runs

/// A `helm` that is `script`, in a folder of its own.
#[cfg(unix)]
struct Fake {
    room: tempfile::TempDir,
    helm: Helm,
}

#[cfg(unix)]
impl Fake {
    fn new(script: &str) -> Fake {
        use std::os::unix::fs::PermissionsExt;
        let room = tempfile::tempdir().expect("a folder");
        let program = room.path().join("helm");
        std::fs::write(
            &program,
            format!("#!/bin/sh\ncd '{}'\n{script}", room.path().display()),
        )
        .expect("the script");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))
            .expect("its rights");
        let env = crate::live::ResolvedEnv::from_pairs(
            [
                ("HELM_KUBECONTEXT", "elsewhere"),
                ("HELM_KUBETOKEN", "token"),
                ("HELM_NAMESPACE", "other"),
                ("HELM_DRIVER", "sql"),
                ("HELM_DEBUG", "1"),
                ("HELM_CACHE_HOME", "/cache"),
                ("PATH", "/nowhere"),
                ("KUBECONFIG", "/elsewhere"),
            ]
            .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        let helm = Helm::new(
            program,
            &env,
            Some("/usr/bin:/bin".into()),
            Some("/home/jane/config".into()),
        );
        Fake { room, helm }
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.room.path().join(name)).unwrap_or_default()
    }

    async fn until(&self, name: &str) {
        for _ in 0..500 {
            if self.room.path().join(name).exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no {name}");
    }
}

#[cfg(unix)]
const LONG: Duration = Duration::from_secs(20);

#[cfg(unix)]
fn said(end: &HelmEnd) -> String {
    match end {
        HelmEnd::Ended {
            said: Some(said), ..
        } => said.expose().to_string(),
        _ => String::new(),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn the_values_go_by_stdin_and_nowhere_else() {
    let fake = Fake::new("env > env\nprintf '%s\\n' \"$@\" > args\ncat > stdin\necho '{}'\n");
    let values = SecretString::from(format!("password: {WITNESS}\n"));
    let call = Call::Upgrade {
        place: &place(),
        chart: Path::new(CHART),
        revert: false,
    };
    let args = call.args(HELM_3).expect("arguments");
    let end = fake
        .helm
        .change(&args, Some(&values), &Stop::default())
        .await;
    let HelmEnd::Ended { ok, output, said } = &end else {
        panic!("an end: {end:?}");
    };
    assert!(ok);
    assert!(said.is_none());
    assert_eq!(output.as_ref().expect("an output").bytes(), b"{}\n");
    assert_eq!(fake.file("stdin"), format!("password: {WITNESS}\n"));
    assert!(!fake.file("args").contains(WITNESS));
    let env = fake.file("env");
    assert!(!env.contains(WITNESS));
    // The cluster, the account and the storage are the ones of the app.
    assert!(env.contains("KUBECONFIG=/home/jane/config"), "{env}");
    assert!(env.contains("HELM_CACHE_HOME=/cache"));
    for name in ["HELM_KUBE", "HELM_NAMESPACE", "HELM_DRIVER", "HELM_DEBUG"] {
        assert!(!env.contains(name), "{name}: {env}");
    }
    assert!(!format!("{:?}", fake.helm).contains("jane"));
}

#[cfg(unix)]
#[tokio::test]
async fn what_helm_says_starts_at_its_error_and_is_cleaned() {
    let fake = Fake::new(
        "echo 'level=WARN msg=old' >&2\n\
         printf 'Error: UPGRADE FAILED: \\033[31mno\\033[0m matches\\n' >&2\n\
         echo 'password=hunter2 is too short' >&2\nexit 1\n",
    );
    let end = fake.helm.read(&[], None, LONG).await;
    assert!(matches!(end, HelmEnd::Ended { ok: false, .. }), "{end:?}");
    let text = said(&end);
    assert!(
        text.starts_with("Error: UPGRADE FAILED: no matches\n"),
        "{text}"
    );
    assert!(!text.contains("hunter2"), "{text}");
    assert!(!format!("{end:?}").contains("UPGRADE"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_helm_that_does_not_start_or_end_is_told_apart() {
    let gone = Fake::new("");
    std::fs::remove_file(gone.room.path().join("helm")).expect("removed");
    assert!(matches!(
        gone.helm.read(&[], None, LONG).await,
        HelmEnd::NotStarted
    ));
    let slow = Fake::new("sleep 60 &\necho $! > child\nwait\n");
    let end = slow.helm.read(&[], None, Duration::from_millis(700)).await;
    assert!(matches!(end, HelmEnd::TimedOut), "{end:?}");
    // What it started ended with it.
    let child = slow.file("child").trim().parse().expect("a pid");
    let pid = rustix::process::Pid::from_raw(child).expect("a pid");
    let mut gone = false;
    for _ in 0..300 {
        gone = rustix::process::test_kill_process(pid).is_err();
        if gone {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(gone, "the child still runs");
}

#[cfg(unix)]
#[tokio::test]
async fn a_change_is_asked_to_stop_and_waited_for() {
    let fake = Fake::new(
        "trap 'sleep 0.2; echo written > release; echo Error: cancelled >&2; exit 1' TERM\n\
         : > started\nwhile :; do sleep 0.05; done\n",
    );
    let stop = Stop::default();
    let asks = async {
        fake.until("started").await;
        stop.ask();
    };
    let run = fake.helm.change(&[], None, &stop);
    let (end, ()) = tokio::time::timeout(LONG, async { tokio::join!(run, asks) })
        .await
        .expect("an end");
    assert_eq!(said(&end), "Error: cancelled");
    assert!(stop.is_asked());
    // Helm had the time to write what became of the release.
    assert_eq!(fake.file("release"), "written\n");
}

/// Killed in the middle, Helm would leave the release locked: a change nobody listens to any
/// more goes to its end.
#[cfg(unix)]
#[tokio::test]
async fn a_change_that_is_dropped_goes_on() {
    let fake = Fake::new(": > started\nsleep 0.3\n: > ended\n");
    {
        let stop = Stop::default();
        let run = fake.helm.change(&[], None, &stop);
        tokio::select! {
            end = run => panic!("too early: {end:?}"),
            () = fake.until("started") => {}
        }
    }
    fake.until("ended").await;
}

// ---------------------------------------------------------------- the chart

fn encoded(text: &str) -> String {
    STANDARD.encode(text)
}

fn release(change: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut release = json!({
        "name": "web",
        "version": 3,
        "chart": {
            "metadata": {"apiVersion": "v2", "name": "web", "version": "1.4.2", "appVersion": "2.0"},
            "lock": null,
            "templates": [
                {"name": "templates/deploy.yaml", "data": encoded("kind: Deployment\n")},
                {"name": format!("templates/{}.yaml", "long-".repeat(30)), "data": encoded("a: 1\n")},
            ],
            "values": {"replicas": 1, "ratio": 1.50},
            "schema": encoded("{\"type\":\"object\"}"),
            "files": [{"name": "README.md", "data": encoded("# Web\n")}],
        },
        "config": {"password": WITNESS},
        "manifest": "---\n# Source: web/templates/deploy.yaml\nkind: Deployment\n",
        "hooks": [],
    });
    change(&mut release);
    release.to_string().into_bytes()
}

/// The files of a `.tgz`.
fn files_of(archive: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut bytes = Vec::new();
    GzDecoder::new(archive)
        .read_to_end(&mut bytes)
        .expect("a gzip");
    assert_eq!(bytes.len() % 512, 0);
    let text = |field: &[u8]| {
        let end = field.iter().position(|byte| *byte == 0);
        String::from_utf8(field[..end.unwrap_or(field.len())].to_vec()).expect("text")
    };
    let (mut at, mut long, mut files) = (0, None, BTreeMap::new());
    while bytes[at] != 0 {
        let header = &bytes[at..at + 512];
        let size = usize::from_str_radix(&text(&header[124..136]), 8).expect("a size");
        let mut blank = header.to_vec();
        blank[148..156].fill(b' ');
        let sum: u32 = blank.iter().map(|byte| u32::from(*byte)).sum();
        assert_eq!(u32::from_str_radix(&text(&header[148..155]), 8), Ok(sum));
        let content = bytes[at + 512..at + 512 + size].to_vec();
        if header[156] == b'L' {
            long = Some(text(&content));
        } else {
            let name = long.take().unwrap_or_else(|| text(&header[..100]));
            assert_eq!(files.insert(name, content), None);
        }
        at += 512 + size.div_ceil(512) * 512;
    }
    files
}

#[test]
fn a_chart_is_made_again_from_its_release_without_the_values_of_the_user() {
    let read = upgradable(&release(|_| {}), "web").expect("a release");
    assert_eq!(read.base.kept, KeptChart::Whole);
    assert_eq!(read.base.values.expose(), format!("password: {WITNESS}\n"));
    let files = files_of(read.chart.as_ref().expect("a chart").bytes());
    let text = |name: &str| String::from_utf8(files[name].clone()).expect("text");
    let long = format!("chart/templates/{}.yaml", "long-".repeat(30));
    assert_eq!(
        files.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "chart/Chart.yaml",
            "chart/README.md",
            "chart/templates/deploy.yaml",
            &long,
            "chart/values.schema.json",
            "chart/values.yaml",
        ]
    );
    assert!(text("chart/Chart.yaml").contains("\"version\":\"1.4.2\""));
    assert_eq!(text("chart/templates/deploy.yaml"), "kind: Deployment\n");
    assert_eq!(text("chart/values.yaml"), "{\"ratio\":1.5,\"replicas\":1}");
    assert!(
        files
            .values()
            .all(|content| !String::from_utf8_lossy(content).contains(WITNESS))
    );
    assert!(!format!("{read:?}").contains(WITNESS));
}

/// Helm forgets the charts a chart depends on, and drops from its metadata the ones that the
/// values turn off: any trace of one is enough.
#[test]
fn a_chart_that_depends_on_others_is_not_made() {
    let depends = |change: fn(&mut Value)| {
        let read = upgradable(&release(change), "web").expect("a release");
        assert!(read.chart.is_none());
        read.base.kept
    };
    let redis = KeptChart::Depends(vec!["redis".to_string()]);
    assert_eq!(
        depends(|release| {
            release["chart"]["metadata"]["dependencies"] = json!([{"name": "redis"}]);
        }),
        redis
    );
    assert_eq!(
        depends(|release| {
            release["chart"]["lock"] = json!({"dependencies": [{"name": "redis"}]});
        }),
        redis
    );
    assert_eq!(
        depends(|release| {
            release["chart"]["files"] = json!([{
                "name": "requirements.yaml",
                "data": encoded("dependencies:\n  - name: redis\n    version: 1.0.0\n"),
            }]);
        }),
        redis
    );
    assert_eq!(
        depends(|release| {
            release["manifest"] =
                json!("---\n# Source: web/charts/redis/templates/a.yaml\nkind: Service\n");
        }),
        redis
    );
    assert_eq!(
        depends(|release| {
            release["hooks"] = json!([{"path": "web/charts/redis/templates/job.yaml"}]);
        }),
        redis
    );
    // What cannot be read, or would write elsewhere, is not made either.
    for name in ["../../x", "/x", "templates//x", "a\\b", "Chart.yaml"] {
        let read = upgradable(
            &release(|release| release["chart"]["files"][0]["name"] = json!(name)),
            "web",
        )
        .expect("a release");
        assert_eq!(read.base.kept, KeptChart::Unreadable, "{name}");
        assert!(read.chart.is_none());
    }
    assert!(upgradable(&release(|_| {}), "other").is_err());
}

#[test]
fn the_folder_of_a_chart_is_private_and_goes_with_it() {
    let room = tempfile::tempdir().expect("a folder");
    let parent = room.path().join("helm");
    let folder = PrivateFolder::new(&parent).expect("a private folder");
    let path = folder.path().to_path_buf();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [&parent, &path] {
            let mode = std::fs::metadata(path).expect("it").permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }
    assert_eq!(folder.archive(), None);
    let chart = folder.write(b"chart").expect("a file");
    assert_eq!(folder.archive(), Some(chart.clone()));
    // Never over a file that is there.
    assert!(folder.write(b"again").is_err());
    let copy = PrivateFolder::new(&parent).expect("another");
    let copied = copy.copy(&chart).expect("a copy");
    assert_eq!(std::fs::read(copied).expect("it"), b"chart");
    drop(folder);
    assert!(!path.exists());
    // What a killed app left goes at the next start.
    std::mem::forget(copy);
    sweep(&parent);
    assert!(!parent.exists());
}

// ---------------------------------------------------------------- the values

#[test]
fn the_values_read_again_are_the_same() {
    for values in [
        json!({"a": {"b": [1, "2", null, true, {"c": "yes"}]}, "text": "one\ntwo\n", "n": "0400"}),
        json!({"odd key: x": "- a", "empty": {}, "list": [], "tab": "a\tb"}),
        json!({"bell": "a\u{7}b", "bidi": "a\u{202e}b", "del": "\u{7f}", "é": "é"}),
    ] {
        let text = values_text(&values);
        assert_eq!(
            crate::edit::parse_manifest(&text).ok(),
            Some(values),
            "{text}"
        );
        assert!(!text.contains(['\u{202e}', '\u{7}', '\u{7f}']), "{text}");
    }
    assert_eq!(values_text(&json!({})), "");
    assert_eq!(values_text(&Value::Null), "");
}

#[test]
fn a_second_document_is_found() {
    for text in [
        "",
        "a: 1\n",
        "---\na: 1\n",
        "# x\n---\n# y\na: |\n  ---\n",
        "a: ---x\n",
        // The mark of an end, or of a document with nothing in it.
        "a: 1\n...\n",
        "a: 1\n---\n",
        "a: 1\r\n---\r\n# y\r\n\r\n",
        "\u{feff}# x\n---\na: 1\n",
    ] {
        assert_eq!(second_document(text), None, "{text:?}");
    }
    assert_eq!(second_document("a: 1\n---\nb: 2\n"), Some(2));
    assert_eq!(second_document("--- {a: 1}\n---\nb: 2\n"), Some(2));
    assert_eq!(second_document("a: 1\n...\nb: 2\n"), Some(2));
    assert_eq!(second_document("a: 1\n--- {b: 2}\n"), Some(2));
    assert_eq!(second_document("a: 1\n...\n---\n\nb: 2\n"), Some(3));
}

#[test]
fn only_the_versions_of_that_chart_are_kept() {
    let output = json!([
        {"name": "bitnami/web", "version": "4.3.0", "app_version": "2.1", "description": "x"},
        {"name": "bitnami/web-tools", "version": "9.0.0", "app_version": "", "description": "web"},
        {"name": "other/web", "version": "4.2.1", "app_version": ""},
        {"name": "other/web", "version": "4.2\u{202e}", "app_version": ""},
    ]);
    let found = chart_versions(output.to_string().as_bytes(), "web").expect("versions");
    let found: Vec<_> = found
        .iter()
        .map(|found| {
            (
                found.chart.as_str(),
                found.version.as_str(),
                found.app_version.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("bitnami/web", "4.3.0", Some("2.1")),
            ("other/web", "4.2.1", None),
        ]
    );
    assert_eq!(chart_versions(b"[]", "web"), Some(Vec::new()));
    assert_eq!(chart_versions(b"Error", "web"), None);
}

// ---------------------------------------------------------------- what changes

fn revision(number: u32, values: Value, manifest: &str, hooks: Value) -> Revision {
    let release = json!({
        "name": "web",
        "version": number,
        "chart": {"metadata": {"name": "web", "version": format!("1.{number}.0")}},
        "config": values,
        "manifest": manifest,
        "hooks": hooks,
    });
    simulated(release.to_string().as_bytes(), "web").expect("a revision")
}

fn deployment(image: &str, password: &str) -> String {
    format!(
        "---\n# Source: web/templates/deploy.yaml\napiVersion: apps/v1\nkind: Deployment\n\
         metadata:\n  name: web\n  namespace: shop\nspec:\n  template:\n    spec:\n      \
         containers:\n        - name: web\n          image: {image}\n          env:\n            \
         - name: DB\n              value: postgres://web:{password}@db\n"
    )
}

fn secret(password: &str) -> String {
    format!(
        "---\napiVersion: v1\nkind: Secret\nmetadata:\n  name: web-db\ndata:\n  password: {}\n",
        encoded(password)
    )
}

fn changes(review: &ChangeReview) -> Vec<(&str, EditChangeKind, usize)> {
    review
        .objects
        .iter()
        .map(|change| {
            (
                change.object.name.as_str(),
                change.kind,
                change.field_count(),
            )
        })
        .collect()
}

#[test]
fn a_review_says_what_moves_and_hides_the_secrets() {
    let old = format!("{WITNESS}-old");
    let new = format!("{WITNESS}-new");
    let gone = "---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: gone\n";
    let same = "---\napiVersion: v1\nkind: Service\nmetadata:\n  name: web\n";
    let added = "---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: added\n";
    let before = revision(
        3,
        json!({"image": "1.0", "db": {"password": old, "port": 5432}}),
        &[&deployment("web:1.0", &old), &secret(&old), gone, same].concat(),
        json!([]),
    );
    let after = revision(
        4,
        json!({"image": "2.0", "db": {"password": new, "port": 5432}, "extra": {"url": format!("x{new}")}}),
        // The order of a manifest says nothing, nor a namespace that is the one of the release.
        &[same, &secret(&new), added, &deployment("web:2.0", &new)].concat(),
        json!([
            {"name": "migrate", "kind": "Job", "events": ["pre-upgrade", "pre-install"]},
            {"name": "ping", "kind": "Pod", "events": ["test"]},
            {"name": "warm", "kind": "Job", "events": ["post-upgrade"]},
        ]),
    );
    let review = review(&before, &after, ChangeGoal::Upgrade, "shop");
    assert_eq!(
        changes(&review),
        [
            ("web-db", EditChangeKind::Changed, 1),
            ("added", EditChangeKind::Added, 0),
            ("web", EditChangeKind::Changed, 2),
            ("gone", EditChangeKind::Removed, 0),
        ]
    );
    assert_eq!(review.same_objects, 1);
    assert!(review.objects[0].fields[0].masked);
    let image = &review.objects[2].fields[1];
    assert_eq!(
        (image.before.as_deref(), image.after.as_deref()),
        (Some("web:1.0"), Some("web:2.0"))
    );
    // The password is in the environment and in the values too.
    assert!(review.objects[2].fields[0].masked);
    let values: Vec<_> = review
        .values
        .iter()
        .map(|change| (change.path.as_str(), change.masked))
        .collect();
    assert_eq!(
        values,
        [("db.password", true), ("image", false), ("extra", true)]
    );
    let shown: Vec<_> = review
        .objects
        .iter()
        .flat_map(|object| &object.fields)
        .chain(&review.values)
        .map(|change| format!("{change:?}"))
        .collect();
    assert!(!shown.concat().contains(WITNESS), "{shown:?}");
    let hooks: Vec<_> = review
        .hooks
        .iter()
        .map(|hook| (hook.name.as_str(), hook.before))
        .collect();
    assert_eq!(hooks, [("migrate", true), ("warm", false)]);
    assert!(!review.flux);
}

#[test]
fn a_secret_in_a_list_or_unreadable_hides_what_it_holds() {
    let list = |password: &str| {
        format!(
            "---\napiVersion: v1\nkind: List\nitems:\n  - apiVersion: v1\n    kind: Secret\n    \
             metadata:\n      name: web-db\n    stringData:\n      password: {password}\n"
        )
    };
    let values = |password: &str| json!({"password": password, "tag": password.len()});
    let before = revision(3, values("first-word"), &list("first-word"), json!([]));
    let after = revision(4, values("second-word"), &list("second-word"), json!([]));
    let shown = review(&before, &after, ChangeGoal::Upgrade, "shop");
    assert_eq!(changes(&shown), [("web-db", EditChangeKind::Changed, 1)]);
    assert!(shown.objects[0].fields[0].masked);
    assert_eq!(
        shown
            .values
            .iter()
            .map(|value| value.masked)
            .collect::<Vec<_>>(),
        [true, false]
    );
    // A Secret that is not YAML for the app: nothing can be told apart.
    let odd = "---\napiVersion: v1\nkind: Secret\nmetadata:\n  name: web-db\ndata: {a: [\n";
    let before = revision(3, json!({"a": 1}), odd, json!([]));
    let after = revision(4, json!({"a": 2}), &format!("{odd}x"), json!([]));
    let shown = review(&before, &after, ChangeGoal::Upgrade, "shop");
    assert_eq!(changes(&shown), [("web-db", EditChangeKind::Changed, 0)]);
    assert!(shown.values[0].masked);
}

#[test]
fn flux_is_told_by_its_label() {
    let manifest = "---\napiVersion: v1\nkind: Service\nmetadata:\n  name: web\n  labels:\n    \
                    helm.toolkit.fluxcd.io/name: web\n    helm.toolkit.fluxcd.io/namespace: x\n";
    let before = revision(3, json!({}), manifest, json!([]));
    let after = revision(
        1,
        Value::Null,
        manifest,
        json!([{"name": "undo", "kind": "Job", "events": ["pre-rollback"]}]),
    );
    let review = review(&before, &after, ChangeGoal::Rollback { to: 1 }, "shop");
    assert!(review.flux);
    assert!(review.objects.is_empty() && review.values.is_empty());
    assert_eq!(review.hooks.len(), 1);
    assert_eq!(review.chart_after.version, "1.1.0");
}
