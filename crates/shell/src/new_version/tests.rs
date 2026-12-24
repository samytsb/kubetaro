//! The check of a newer version over an in-process GitHub, with a clock the tests move: no
//! request leaves this process.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;

use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

use super::*;
use crate::live_runtime::version_io::{block_on, latest};
use crate::settings::Preferences;

const PATH: &str = "/samytsb/kubetaro/releases/latest";

/// 24 December 2026, 19:39:00 UTC.
const NOW: UnixMillis = 1_798_141_140_000;
const HOUR: UnixMillis = 60 * 60 * 1000;

/// GitHub, in this process.
struct FakeGitHub(FakeApiServer);

impl fmt::Debug for FakeGitHub {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("FakeGitHub")
    }
}

impl LatestRelease for FakeGitHub {
    fn latest(&self) -> Result<Version, CheckProblem> {
        block_on(latest(&self.0))
    }
}

/// The redirection of GitHub to `address`.
fn redirect(address: &str) -> FakeResponse {
    FakeResponse::status(302).header("location", address)
}

/// GitHub answers `response` to every request.
fn server(response: FakeResponse) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(PATH), response);
    server
}

/// GitHub while `tag` is the latest release.
fn released(tag: &str) -> FakeApiServer {
    server(redirect(&format!(
        "https://github.com/samytsb/kubetaro/releases/tag/{tag}"
    )))
}

fn version(text: &str) -> Version {
    Version::parse(text).expect("a version")
}

/// A launch of the app in version 0.4.0, on the preferences of `dir`.
fn launch(dir: &Path, server: &FakeApiServer) -> Checker {
    Checker {
        preferences: PreferencesWriter::new(dir.join("preferences.toml")),
        running: version("0.4.0"),
        source: Arc::new(FakeGitHub(server.clone())),
        tell: Box::new(|| {}),
    }
}

/// Changes the preferences and waits for the file.
fn save(checker: &Checker, change: impl FnOnce(&mut NewVersionPrefs)) {
    let writing = checker
        .preferences
        .update(|preferences| change(&mut preferences.new_version));
    if let Some(thread) = writing {
        thread.join().expect("the writer thread");
    }
}

/// A first launch where the switch is turned on.
fn turned_on(dir: &Path, server: &FakeApiServer) -> Checker {
    let checker = launch(dir, server);
    save(&checker, |prefs| prefs.on = true);
    checker
}

fn shown(checker: &Checker) -> Option<String> {
    checker
        .saved()
        .shown(checker.running)
        .map(|version| version.to_string())
}

fn sent(server: &FakeApiServer) -> usize {
    assert!(server.unmatched().is_empty(), "another address was asked");
    server.requests().len()
}

#[test]
fn a_version_is_three_numbers_and_nothing_else() {
    assert_eq!(Version::from_tag("v0.10.2"), Some(version("0.10.2")));
    assert!(version("0.10.0") > version("0.9.9"));
    assert!(version("1.0.0") > version("0.99.99"));
    assert!(version("0.4.1") > version("0.4.0"));
    assert_eq!(version("0.10.2").to_string(), "0.10.2");
    for tag in [
        "",
        "v",
        "0.5.0",
        "V0.5.0",
        "vv0.5.0",
        "v0.5",
        "v0.5.0.1",
        "v0.5.",
        "v.5.0",
        "v0.5.0-rc.1",
        "v0.5.0+build",
        "v0.05.0",
        "v-1.5.0",
        "v+1.5.0",
        "v0.5.0 ",
        "v0.5.x",
        "v0.5.\u{0665}",
        "v0.5.99999999999999999999",
        "nightly",
    ] {
        assert_eq!(Version::from_tag(tag), None, "{tag:?}");
    }
    assert!(
        Version::running().is_some(),
        "the version of the app is one"
    );
}

#[test]
fn the_page_is_built_from_the_numbers() {
    assert_eq!(
        version("0.5.0").page(),
        "https://github.com/samytsb/kubetaro/releases/tag/v0.5.0"
    );
}

/// The request says nothing of the user, nor which version asks.
#[test]
fn the_request_names_the_app_and_nothing_else() {
    let dir = tempfile::tempdir().expect("temp dir");
    let server = released("v0.5.0");
    turned_on(dir.path(), &server).look(NOW);
    assert_eq!(sent(&server), 1);
    let request = server.requests().remove(0);
    assert_eq!(request.method, http::Method::GET);
    assert_eq!(request.path, PATH);
    assert!(request.query_pairs().is_empty());
    assert!(!request.has_authorization());
    let headers: Vec<(&str, &[u8])> = request
        .headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_bytes()))
        .collect();
    assert_eq!(headers, [("user-agent", b"kubetaro".as_slice())]);
}

#[test]
fn off_no_request_ever_leaves() {
    let dir = tempfile::tempdir().expect("temp dir");
    let server = released("v0.5.0");
    let checker = launch(dir.path(), &server);
    for day in 0..5 {
        checker.look(NOW + day * DAY_MS);
    }
    let watch = VersionWatch::new(
        PreferencesWriter::new(dir.path().join("preferences.toml")),
        version("0.4.0"),
        Arc::new(FakeGitHub(server.clone())),
        || {},
    );
    watch.begin();
    assert!(!watch.is_on());
    assert!(
        watch.wake.lock().expect("lock").is_none(),
        "no thread while the switch is off"
    );
    assert_eq!(sent(&server), 0);
    assert_eq!(checker.saved(), NewVersionPrefs::default());
}

#[test]
fn a_newer_version_shows_and_the_same_or_an_older_one_does_not() {
    for (tag, expected) in [
        ("v0.5.0", Some("0.5.0")),
        ("v0.4.1", Some("0.4.1")),
        ("v0.10.0", Some("0.10.0")),
        ("v0.4.0", None),
        ("v0.3.9", None),
    ] {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = released(tag);
        let checker = turned_on(dir.path(), &server);
        checker.look(NOW);
        assert_eq!(sent(&server), 1);
        assert_eq!(shown(&checker).as_deref(), expected, "{tag}");
    }
}

/// Ten launches the same day send one request, and each shows what the first one learned.
#[test]
fn one_request_a_day_whatever_the_number_of_launches() {
    let dir = tempfile::tempdir().expect("temp dir");
    let server = released("v0.5.0");
    turned_on(dir.path(), &server).look(NOW);
    for launched in 1..=10 {
        let checker = launch(dir.path(), &server);
        assert_eq!(shown(&checker).as_deref(), Some("0.5.0"));
        checker.look(NOW + launched * 2 * HOUR);
    }
    assert_eq!(sent(&server), 1);
    let checker = launch(dir.path(), &server);
    checker.look(NOW + DAY_MS - 1000);
    assert_eq!(sent(&server), 1);
    checker.look(NOW + DAY_MS);
    assert_eq!(sent(&server), 2);
    checker.look(NOW + DAY_MS + HOUR);
    assert_eq!(sent(&server), 2);
}

/// Neither does the switch: on, off and on again the same day is one request, and what it
/// learned comes back.
#[test]
fn turning_the_switch_again_sends_nothing_the_same_day() {
    let dir = tempfile::tempdir().expect("temp dir");
    let server = released("v0.5.0");
    let checker = turned_on(dir.path(), &server);
    checker.look(NOW);
    save(&checker, |prefs| prefs.on = false);
    assert_eq!(shown(&checker), None, "off, nothing shows");
    checker.look(NOW + 2 * DAY_MS);
    save(&checker, |prefs| prefs.on = true);
    assert_eq!(shown(&checker).as_deref(), Some("0.5.0"));
    checker.look(NOW + HOUR);
    assert_eq!(sent(&server), 1);
}

/// A clock that was a year ahead does not silence the check for a year.
#[test]
fn a_time_in_the_future_does_not_hold_the_check() {
    let dir = tempfile::tempdir().expect("temp dir");
    let server = released("v0.5.0");
    let checker = turned_on(dir.path(), &server);
    save(&checker, |prefs| prefs.checked = Some(NOW + 365 * DAY_MS));
    checker.look(NOW);
    checker.look(NOW + HOUR);
    assert_eq!(sent(&server), 1);
}

/// No answer, a refusal, a limit: nothing shows, what was known stays, and the next try is
/// the day after.
#[test]
fn a_failure_shows_nothing_and_waits_for_the_next_day() {
    let failures = [
        FakeResponse::status(403),
        FakeResponse::status(429).retry_after_seconds(60),
        FakeResponse::status(404),
        FakeResponse::status(500),
        FakeResponse::json(200, r#"{"tag_name":"v9.9.9"}"#),
        // A redirection to nowhere.
        FakeResponse::status(302),
        FakeResponse::fail(TransportError::Unreachable {
            server: HOST.to_string(),
            reason: "no route".to_string(),
        }),
        FakeResponse::fail(TransportError::Proxy {
            server: HOST.to_string(),
            reason: "refused".to_string(),
        }),
    ];
    for (index, failure) in failures.into_iter().enumerate() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = server(failure);
        let checker = turned_on(dir.path(), &server);
        checker.look(NOW);
        assert_eq!(shown(&checker), None, "failure {index}");
        assert_eq!(checker.saved().latest, None, "failure {index}");
        checker.look(NOW + HOUR);
        launch(dir.path(), &server).look(NOW + 23 * HOUR);
        assert_eq!(sent(&server), 1, "failure {index}");
        checker.look(NOW + DAY_MS);
        assert_eq!(sent(&server), 2, "failure {index}");
    }

    // What an earlier day said still holds.
    let dir = tempfile::tempdir().expect("temp dir");
    let github = FakeApiServer::new();
    github.on(
        RouteMatch::get(PATH),
        redirect("https://github.com/samytsb/kubetaro/releases/tag/v0.5.0"),
    );
    github.always(RouteMatch::get(PATH), FakeResponse::status(429));
    let checker = turned_on(dir.path(), &github);
    checker.look(NOW);
    checker.look(NOW + DAY_MS);
    assert_eq!(sent(&github), 2);
    assert_eq!(shown(&checker).as_deref(), Some("0.5.0"));
}

/// Only a tag `vX.Y.Z` of this repository counts, wherever the answer points.
#[test]
fn an_answer_that_names_no_version_of_this_repository_is_ignored() {
    for address in [
        "",
        "https://github.com/samytsb/kubetaro/releases",
        "https://github.com/samytsb/kubetaro/releases/tag/",
        "https://github.com/samytsb/kubetaro/releases/tag/v0.5.0-rc.1",
        "https://github.com/samytsb/kubetaro/releases/tag/nightly",
        "https://github.com/samytsb/kubetaro/releases/tag/v0.5.0/../../evil",
        "https://github.com/samytsb/kubetaro/releases/tag/v0.5.0?next=https://evil.example",
        "https://github.com/samytsb/other/releases/tag/v0.5.0",
        "https://github.com.evil.example/samytsb/kubetaro/releases/tag/v0.5.0",
        "http://github.com/samytsb/kubetaro/releases/tag/v0.5.0",
        "https://evil.example/samytsb/kubetaro/releases/tag/v0.5.0",
        "/samytsb/kubetaro/releases/tag/v0.5.0",
        "file:///Applications/Calculator.app",
    ] {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = server(redirect(address));
        let checker = turned_on(dir.path(), &server);
        assert_eq!(checker.source.latest(), Err(CheckProblem::NoVersion));
        checker.look(NOW);
        assert_eq!(checker.saved().latest, None, "{address}");
        assert_eq!(shown(&checker), None, "{address}");
    }
}

#[test]
fn a_dismissed_version_never_comes_back_and_the_next_one_shows() {
    let dir = tempfile::tempdir().expect("temp dir");
    let server = released("v0.5.0");
    let checker = turned_on(dir.path(), &server);
    checker.look(NOW);
    save(&checker, |prefs| prefs.dismissed = Some(version("0.5.0")));
    assert_eq!(shown(&checker), None);
    let later = launch(dir.path(), &server);
    later.look(NOW + DAY_MS);
    assert_eq!(sent(&server), 2);
    assert_eq!(shown(&later), None);

    let next = released("v0.5.1");
    let checker = launch(dir.path(), &next);
    checker.look(NOW + 2 * DAY_MS);
    assert_eq!(shown(&checker).as_deref(), Some("0.5.1"));
}

/// Without a file to keep the time in, ten launches would send ten requests: none leaves.
#[test]
fn nothing_is_sent_when_the_time_cannot_be_saved() {
    let dir = tempfile::tempdir().expect("temp dir");
    let blocker = dir.path().join("config");
    std::fs::write(&blocker, "not a folder").expect("write blocker");
    let server = released("v0.5.0");
    let checker = Checker {
        preferences: PreferencesWriter::with_preferences(
            blocker.join("preferences.toml"),
            Preferences {
                new_version: NewVersionPrefs {
                    on: true,
                    ..NewVersionPrefs::default()
                },
                ..Preferences::default()
            },
        ),
        ..launch(dir.path(), &server)
    };
    checker.look(NOW);
    checker.look(NOW + HOUR);
    assert_eq!(sent(&server), 0);
}

/// The switch asks at once, on the thread of the watch; dismissing and turning it off are
/// told too.
#[test]
fn turning_the_switch_on_asks_at_once() {
    let dir = tempfile::tempdir().expect("temp dir");
    let server = released("v0.5.0");
    let (told, news) = channel();
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    let watch = VersionWatch::new(
        PreferencesWriter::new(dir.path().join("preferences.toml")),
        version("0.4.0"),
        Arc::new(FakeGitHub(server.clone())),
        move || {
            counted.fetch_add(1, Ordering::Relaxed);
            let _ = told.send(());
        },
    );
    watch.turn(true);
    while watch.shown().is_none() {
        news.recv_timeout(Duration::from_secs(20)).expect("news");
    }
    assert_eq!(watch.shown(), Some(version("0.5.0")));
    assert_eq!(sent(&server), 1);
    // A render calls it again and again.
    watch.begin();
    watch.begin();

    let before = count.load(Ordering::Relaxed);
    watch.dismiss(version("0.5.0"));
    assert_eq!(watch.shown(), None);
    watch.turn(false);
    assert!(!watch.is_on());
    assert_eq!(count.load(Ordering::Relaxed), before + 2);
    watch.turn(true);
    assert_eq!(sent(&server), 1, "one request a day");
}
