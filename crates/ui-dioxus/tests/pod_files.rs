//! The Files tab of a Pod, rendered headless with dioxus-ssr: the bar, the folder, how each
//! failure is said, the copy that runs or ended, and the popup of a file to send (`F1` to
//! `F9` of `docs/behaviour.md`). Its keys are tested with its state
//! (`src/pod_files/tests.rs`).
//!
//! No command runs and no request is sent: the test writes what a container would answer.
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use std::path::PathBuf;
use std::sync::Arc;

use dioxus::prelude::*;

use kd_api::detail::{DetailPresence, DetailTab};
use kd_api::pod_files::{
    CopyDone, CopyKind, CopyState, FileCopy, FileEntry, FileKind, FilesEnd, Folder, FolderState,
    FolderView, LeftOut, LinkTo, SendProblem,
};
use kd_api::pod_shell::ShellEnd;
use kd_api::protected::ProtectedAction;
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::{detail_pod, detail_ui, pod_detail};
use kd_ui_dioxus::protected::fixture::{confirmation, live_fixture, popup_open};
use kd_ui_dioxus::shell_panel::ask_quit;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// The time of the fixtures (`fixture::NOW` is private): the files are older.
const DAY: i64 = 24 * 60 * 60 * 1_000;

const KIB: u64 = 1_024;
const MIB: u64 = 1_024 * KIB;
const GIB: u64 = 1_024 * MIB;

fn now() -> i64 {
    live_fixture(pod_detail()).now
}

fn entry(name: &str, kind: FileKind, size: u64, days: i64, mode: u32) -> FileEntry {
    FileEntry {
        name: name.to_string(),
        exact: true,
        kind,
        size,
        modified: now() - days * DAY - 3 * 60 * 60 * 1_000,
        owner: String::from("app"),
        group: String::from("app"),
        mode,
    }
}

fn link(name: &str, target: &str, to: LinkTo) -> FileEntry {
    let kind = FileKind::Link {
        target: target.to_string(),
        to,
    };
    entry(name, kind, 24, 9, 0o777)
}

/// A folder of an application, with what makes a listing hard: a link to nothing, a socket, a
/// name on two lines, one that looks like an option, one too long, one over the limit.
fn srv() -> Folder {
    let folder = |name, days| entry(name, FileKind::Folder, 4_096, days, 0o755);
    let file = |name, size, days, mode| entry(name, FileKind::File, size, days, mode);
    Folder {
        entries: vec![
            folder("cache", 0),
            folder("conf", 12),
            link("current", "releases/2.14.3", LinkTo::Folder),
            folder("data", 1),
            folder("releases", 9),
            file("-rf", 0, 40, 0o644),
            file("api.jar", 84 * MIB + 300 * KIB, 9, 0o644),
            file("application.yaml", 3 * KIB + 200, 12, 0o640),
            file("backup of friday.tar.gz", 6 * GIB, 3, 0o600),
            file("deux\nlignes.txt", 812, 21, 0o644),
            file(
                "heap-dump-api-7d9f8c6b5-x2x9z-2026-12-24T18-31-07.482913Z-out-of-memory-before-restart.hprof",
                512 * MIB,
                1,
                0o600,
            ),
            link(
                "latest.log",
                "/var/log/api/today.log",
                LinkTo::File { size: 41 * MIB },
            ),
            link("old", "/mnt/nfs/2024", LinkTo::Nothing),
            entry("run.sock", FileKind::Special, 0, 0, 0o755),
            file("start.sh", 1_180, 12, 0o755),
        ],
        more: false,
        writable: true,
        tar: true,
    }
}

fn at(path: &str, state: FolderState) -> FolderView {
    FolderView {
        pod: detail_pod(),
        container: String::from("envoy"),
        path: path.to_string(),
        state,
    }
}

/// The tab with `view` on screen.
fn showing(view: FolderView) -> (Fixture, UiState) {
    let fixture = live_fixture(pod_detail());
    let mut ui = detail_ui(detail_pod(), DetailTab::Files);
    let files = &mut ui.detail.as_mut().expect("a detail").files;
    files.container = Some(view.container.clone());
    files.path = view.path.clone();
    files.open = true;
    files.shown = Some(view.clone());
    fixture.files.draw_folder(view);
    (fixture, ui)
}

fn read(path: &str, folder: Folder) -> (Fixture, UiState) {
    showing(at(path, FolderState::Read(Arc::new(folder))))
}

fn copy(kind: CopyKind, path: &str, moved: u64, total: Option<u64>, state: CopyState) -> FileCopy {
    FileCopy {
        id: 1,
        pod: detail_pod(),
        container: String::from("envoy"),
        path: path.to_string(),
        kind,
        moved,
        total,
        state,
    }
}

fn context(fixture: Fixture, mut ui: UiState, locale: Locale, window: WindowSize) -> AppContext {
    ui.window = window;
    ui.language = locale;
    AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc().with_locale(locale),
        preferences: None,
        initial: ui,
        downloads: Some(PathBuf::from("/Users/kd/Downloads")),
    }
}

fn render_in(
    name: &str,
    fixture: Fixture,
    ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    let context = context(fixture, ui, locale, window);
    let catalog = context.catalog.clone();
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(
        !html.contains("pod_files."),
        "{name} shows the key of a text"
    );
    dump_page_at(name, &html, &catalog, window);
    html.replace(['\u{a0}', '\u{202f}'], " ")
        .replace("&#39;", "'")
}

fn render(name: &str, (fixture, ui): (Fixture, UiState)) -> String {
    render_in(name, fixture, ui, Locale::Fr, WINDOW)
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

#[test]
fn a_folder_shows_its_entries_and_what_each_allows() {
    let html = render("files", read("/srv/api", srv()));
    assert_eq!(count(&html, "role=\"row\""), 1 + srv().entries.len());
    for text in [
        "Fichiers de envoy",
        "84 Mi",
        "rwxr-xr-x",
        "→ releases/2.14.3",
        "15 éléments",
        // Said before any copy.
        "Une copie va dans Téléchargements, jusqu'à 5 Gi et 100 000 fichiers.",
        "Plus de 5 Gi : trop grand pour une copie.",
        "Ce lien ne mène nulle part.",
        "Envoyer un fichier…",
    ] {
        assert!(html.contains(text), "{text}");
    }
    // A name on two lines stays on one, and shows where it breaks.
    assert!(html.contains("deux\\nlignes.txt") || html.contains("deux\\nli"));
    let mut night = read("/srv/api", srv());
    night.1.light.system = Light::Night;
    render("files-night", night);
}

/// Without a Downloads folder no copy comes to this computer: the last line does not say where
/// one goes.
#[test]
fn the_last_line_announces_no_copy_without_a_downloads_folder() {
    let (fixture, ui) = read("/srv/api", srv());
    let mut context = context(fixture, ui, Locale::Fr, WINDOW);
    context.downloads = None;
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    let foot = html.split("class=\"limit\"").nth(1).expect("the last line");
    let foot = foot[..foot.find("</div>").expect("its end")].replace("&#39;", "'");
    assert!(
        foot.contains(">Pas de dossier Téléchargements où enregistrer<"),
        "{foot}"
    );
}

/// The Pod is gone with its files on screen: nothing goes to it nor comes from it, and each
/// button says why.
#[test]
fn the_files_of_a_pod_that_is_gone_are_not_copied() {
    const GONE: &str = "Cet objet n'existe plus";
    let (mut fixture, ui) = read("/srv/api", srv());
    let mut detail = pod_detail();
    detail.presence = DetailPresence::Deleted { at: now() - 60_000 };
    fixture.data.protected.note_detail(Some(&detail));
    fixture.data.detail = Some(Box::new(detail));
    let html = render("files-gone", (fixture, ui));
    let tag = |label: &str| {
        let at = html.find(&format!(">{label}<")).expect("the button");
        let start = html[..at].rfind("<button").expect("its tag");
        html[start..at].to_string()
    };
    for label in ["Télécharger le dossier", "Envoyer un fichier…"] {
        let tag = tag(label);
        assert!(tag.contains("disabled") && tag.contains(GONE), "{tag}");
    }
    assert!(!html.contains("title=\"Télécharger "), "no copy of a row");
    let foot = html.split("class=\"limit\"").nth(1).expect("the last line");
    assert!(foot.starts_with(&format!(">{GONE}<")), "{}", &foot[..80]);
}

#[test]
fn the_copy_that_runs_shows_how_far_it_is_and_can_be_stopped() {
    let running = copy(
        CopyKind::File,
        "/srv/api/heap.hprof",
        187 * MIB,
        Some(512 * MIB),
        CopyState::Running,
    );
    let (fixture, ui) = read("/srv/api", srv());
    fixture.files.draw_copy(running.clone());
    let html = render("files-copy", (fixture, ui));
    for text in [
        "Téléchargement de heap.hprof",
        "187 Mi sur 512 Mi",
        "aria-valuenow=\"37\"",
        "Arrêter",
        // Only one copy at a time.
        "Une copie est déjà en cours.",
    ] {
        assert!(html.contains(text), "{text}");
    }
    let (fixture, mut ui) = read("/srv/api", srv());
    fixture.files.draw_copy(running);
    ui.light.system = Light::Night;
    render("files-copy-night", (fixture, ui));

    // The size of a folder is what `du` counts: about.
    let (fixture, ui) = read("/srv/api", srv());
    fixture.files.draw_copy(copy(
        CopyKind::Folder,
        "/srv/api/conf",
        3 * MIB,
        Some(12 * MIB),
        CopyState::Running,
    ));
    let html = render("files-copy-folder", (fixture, ui));
    assert!(html.contains("3 Mi sur environ 12 Mi"));
}

#[test]
fn a_copy_that_ended_says_where_it_is_or_why_it_is_not() {
    let done = |files, left_out| {
        CopyState::Done(CopyDone {
            place: Some(PathBuf::from("/Users/kd/Downloads/conf")),
            files,
            left_out,
        })
    };
    let left_out = LeftOut {
        links: 3,
        special: 1,
        names: 0,
        unread: true,
    };
    for (name, kind, state, texts) in [
        (
            "files-done",
            CopyKind::Folder,
            done(128, left_out),
            vec![
                "128 fichiers de conf dans ",
                "Laissés de côté : 3 liens qui sortent du dossier, 1 appareil, socket ou tube, \
                 ce que le compte du conteneur ne peut pas lire.",
            ],
        ),
        (
            "files-hostile",
            CopyKind::Folder,
            CopyState::Failed(FilesEnd::Hostile),
            vec![
                "conf n'a pas été copié.",
                "un chemin qui sort du dossier choisi : rien n'a été gardé.",
            ],
        ),
        (
            "files-stopped",
            CopyKind::Folder,
            CopyState::Stopped,
            vec!["Copie de conf arrêtée : rien n'a été gardé."],
        ),
        (
            "files-sent",
            CopyKind::Send,
            CopyState::Done(CopyDone::default()),
            vec!["conf est écrit dans envoy."],
        ),
    ] {
        let (fixture, ui) = read("/srv/api", srv());
        fixture
            .files
            .draw_copy(copy(kind, "/srv/api/conf", 0, None, state));
        let html = render(name, (fixture, ui));
        for text in texts {
            assert!(html.contains(text), "{name}: {text}");
        }
        assert!(!html.contains("Arrêter"), "{name}");
    }
}

#[test]
fn a_folder_that_cannot_be_read_says_why_in_one_sentence() {
    let refused = String::from("pods \"api\" is forbidden: cannot create resource \"pods/exec\"");
    for (name, end, text) in [
        (
            "files-offline",
            FilesEnd::Offline,
            "L'app n'est pas connectée au cluster.",
        ),
        (
            "files-no-shell",
            FilesEnd::Cluster(ShellEnd::NoProgram),
            "Cette image n'a pas de shell : ses fichiers ne peuvent être ni lus ni copiés d'ici.",
        ),
        (
            "files-no-tool",
            FilesEnd::NoTool { name: "stat" },
            "Cette image n'a pas stat, dont l'app a besoin ici.",
        ),
        (
            "files-forbidden",
            FilesEnd::Cluster(ShellEnd::Forbidden { message: refused }),
            "Il lui faut get et create sur pods/exec.",
        ),
        (
            "files-not-running",
            FilesEnd::Cluster(ShellEnd::NotRunning),
            "envoy ne tourne pas en ce moment, ou son Pod n'existe plus.",
        ),
        (
            "files-lost",
            FilesEnd::Cluster(ShellEnd::ConnectionLost),
            "La connexion au conteneur est perdue.",
        ),
        (
            "files-failed",
            FilesEnd::Cluster(ShellEnd::Failed {
                status: Some(500),
                message: String::from("error dialing backend: No agent available"),
            }),
            "Le cluster n'a pas pu lancer la commande (HTTP 500).",
        ),
        ("files-not-found", FilesEnd::NotFound, "Rien à cet endroit"),
        (
            "files-denied",
            FilesEnd::Denied,
            "Le compte du conteneur n'en a pas le droit.",
        ),
    ] {
        let html = render(name, showing(at("/srv/api", FolderState::Failed(end))));
        assert!(html.contains(text), "{name}: {text}");
        assert!(html.contains("Réessayer"), "{name}");
        let said = html.contains("error dialing backend: No agent available");
        assert_eq!(said, name == "files-failed", "{name}");
        // Never an empty list.
        assert!(!html.contains("Ce dossier est vide."), "{name}");
        assert!(!html.contains("role=\"grid\""), "{name}");
    }
}

#[test]
fn a_tab_reached_with_the_arrows_asks_before_it_reads() {
    let fixture = live_fixture(pod_detail());
    let ui = detail_ui(detail_pod(), DetailTab::Files);
    let html = render("files-ask", (fixture, ui));
    assert!(html.contains("Lire les fichiers"));
    assert!(html.contains("Le journal d'audit du cluster peut noter le chemin."));
}

#[test]
fn a_folder_that_allows_less_says_so_on_its_buttons() {
    let folder = Folder {
        writable: false,
        tar: false,
        ..srv()
    };
    let html = render("files-limited", read("/srv/api", folder));
    assert!(html.contains("Le compte du conteneur ne peut pas écrire dans ce dossier."));
    assert!(html.contains("Cette image n'a pas tar : ses fichiers se copient un par un."));
    // The folders the kernel makes up have no end.
    let html = render("files-root", read("/", srv()));
    assert!(html.contains("Copié entier, ce dossier n'aurait pas de fin."));
}

#[test]
fn a_file_that_cannot_be_sent_says_why() {
    let (fixture, mut ui) = read("/srv/api", srv());
    ui.detail.as_mut().expect("a detail").files.problem = Some(SendProblem::FolderThere);
    let html = render("files-problem", (fixture, ui));
    assert!(html.contains("Un dossier du conteneur porte déjà ce nom."));
}

/// A copy goes on when its tab is left: the other screens say so, with the name of its Pod.
#[test]
fn a_copy_is_said_on_the_other_screens() {
    let running = |state| {
        copy(
            CopyKind::File,
            "/srv/api/heap.hprof",
            187 * MIB,
            Some(512 * MIB),
            state,
        )
    };
    let fixture = live_fixture(pod_detail());
    fixture.files.draw_copy(running(CopyState::Running));
    let ui = detail_ui(detail_pod(), DetailTab::Events);
    let html = render("files-toast", (fixture, ui));
    assert!(html.contains("toast copying"));
    assert!(html.contains("187 Mi sur 512 Mi") && html.contains("Arrêter"));
    assert!(html.contains(&format!(" · {}", detail_pod().name)));
    // Once it ended, the name of the Pod is in the sentence, before its stop.
    let pod = detail_pod().name;
    let failed = CopyState::Failed(FilesEnd::Denied);
    for (name, state, said) in [
        (
            "files-toast-sent",
            CopyState::Done(CopyDone::default()),
            format!("application.yaml est écrit dans envoy · {pod}."),
        ),
        (
            "files-toast-failed",
            failed,
            format!("application.yaml n'a pas été copié · {pod}. Le compte du conteneur"),
        ),
        (
            "files-toast-stopped",
            CopyState::Stopped,
            format!("Copie de application.yaml arrêtée : rien n'a été gardé · {pod}."),
        ),
    ] {
        let fixture = live_fixture(pod_detail());
        let path = "/srv/api/application.yaml";
        fixture
            .files
            .draw_copy(copy(CopyKind::Send, path, 0, None, state));
        let ui = detail_ui(detail_pod(), DetailTab::Events);
        let html = render(name, (fixture, ui));
        let toast = &html[html.find("toast copying").expect("the toast")..];
        let toast = toast.split("</p>").next().expect("its sentence");
        let text: String = toast
            .split('<')
            .map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text))
            .collect();
        assert!(text.contains(&said), "{name}: {text}");
    }
    // On the tab, once: in its place.
    let (fixture, ui) = read("/srv/api", srv());
    fixture.files.draw_copy(running(CopyState::Running));
    let html = render("files-toast-none", (fixture, ui));
    assert!(!html.contains("toast copying"));
    assert_eq!(count(&html, "role=\"progressbar\""), 1);
    // And before the app quits.
    let (fixture, mut ui) = read("/srv/api", srv());
    fixture.files.draw_copy(running(CopyState::Running));
    assert!(!ask_quit(&mut ui, 1));
    let html = render("files-quit", (fixture, ui));
    assert!(html.contains("Une copie de fichiers est en cours et sera arrêtée."));
}

/// The popup of L8, with the facts of the file: they come from the handle of the files, never
/// from the action.
#[test]
fn the_popup_of_a_file_shows_where_it_goes_and_what_it_replaces() {
    let folder = tempfile::tempdir().expect("a folder");
    let source = folder.path().join("application.yaml");
    std::fs::write(&source, "server:\n  port: 8080\n").expect("a file");
    for (name, night) in [("files-send", false), ("files-send-night", true)] {
        let (mut fixture, mut ui) = read("/srv/api", srv());
        let file = fixture.files.prepare(&source).expect("it can be sent");
        let action = ProtectedAction::SendFile {
            pod: detail_pod(),
            container: String::from("envoy"),
            file,
        };
        fixture.data.protected.confirmation = Some(Box::new(confirmation(7, action)));
        if night {
            ui.light.system = Light::Night;
        }
        let html = render(name, (fixture, popup_open(ui, 7)));
        for text in [
            "Envoyer un fichier dans le conteneur envoy",
            "/srv/api/application.yaml",
            "21 o",
            "Un fichier porte ce nom : il sera remplacé, et l'ancien sera perdu.",
            "est perdu quand son Pod redémarre, sauf dans un volume.",
        ] {
            assert!(html.contains(text), "{text}");
        }
    }
}

/// The longest languages, in the smallest window: no control leaves its row.
#[test]
fn the_tab_is_drawn_in_every_language_and_in_a_small_window() {
    for locale in [Locale::En, Locale::Es, Locale::De, Locale::Pt, Locale::Fr] {
        let (fixture, ui) = read("/srv/api/releases/2.14.3/lib/plugins/enabled", srv());
        fixture.files.draw_copy(copy(
            CopyKind::Send,
            "/srv/api/application.yaml",
            0,
            Some(3_272),
            CopyState::Running,
        ));
        let name = format!("files-small-{}", locale.code());
        let html = render_in(&name, fixture, ui, locale, SMALL);
        // The first folder, then the last ones.
        assert!(html.contains("…"), "{name}");
    }
}
