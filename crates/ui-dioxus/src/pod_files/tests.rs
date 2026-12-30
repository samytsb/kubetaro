use std::path::PathBuf;
use std::sync::Arc;

use kd_api::detail::{ContainerRole, ContainerStateView, DEFAULT_CONTAINER, DetailTab};
use kd_api::pod_files::{CopyState, FilesEnd};
use kd_api::pod_shell::ShellEnd;

use super::*;
use crate::fixture::{detail_pod, detail_ui, pod_detail};
use crate::keys::KeyInput;

fn entry(name: &str, kind: FileKind, size: u64) -> FileEntry {
    FileEntry {
        name: name.to_string(),
        exact: true,
        kind,
        size,
        modified: 0,
        owner: String::from("root"),
        group: String::from("root"),
        mode: 0o644,
    }
}

fn link(name: &str, to: LinkTo) -> FileEntry {
    let target = String::from("somewhere");
    entry(name, FileKind::Link { target, to }, 9)
}

fn folder() -> Folder {
    Folder {
        entries: vec![
            entry("conf", FileKind::Folder, 4_096),
            link("current", LinkTo::Folder),
            entry("app.log", FileKind::File, 812),
            link("latest.log", LinkTo::File { size: 90 }),
            link("old", LinkTo::Nothing),
            entry("run.sock", FileKind::Special, 0),
        ],
        more: false,
        writable: true,
        tar: true,
    }
}

fn read(path: &str, folder: Folder) -> FolderView {
    FolderView {
        pod: detail_pod(),
        container: String::from("app"),
        path: path.to_string(),
        state: FolderState::Read(Arc::new(folder)),
    }
}

/// The Files tab of the Pod of the fixtures, the folder `path` on screen.
pub(crate) fn reading(path: &str) -> UiState {
    let mut ui = detail_ui(detail_pod(), DetailTab::Files);
    let files = &mut ui.detail.as_mut().expect("a detail").files;
    files.container = Some(String::from("app"));
    files.path = path.to_string();
    files.open = true;
    files.take(Some(read(path, folder())));
    ui
}

fn files_of(ui: &UiState) -> &FilesUi {
    &ui.detail.as_ref().expect("a detail").files
}

fn named(name: KeyName) -> KeyInput {
    KeyInput {
        key: name,
        ..KeyInput::char("")
    }
}

fn press(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    key(ui, input)
}

/// What the tab asks of a host that nobody answers.
fn host_of(ui: &mut UiState) -> PodFiles {
    let host = PodFiles::default();
    let downloads = PathBuf::from("/Users/kd/Downloads");
    follow(&host, ui, Some(&pod_detail()), Some(&downloads));
    host
}

#[test]
fn a_folder_opens_and_its_parent_is_one_key_away() {
    let mut ui = reading("/srv/api");
    press(&mut ui, &named(KeyName::Enter));
    assert_eq!(files_of(&ui).path, "/srv/api/conf");
    // Back up: on the row one comes from.
    let mut ui = reading("/srv/api/current");
    press(&mut ui, &named(KeyName::Backspace));
    assert_eq!(files_of(&ui).path, "/srv/api");
    let files = &mut ui.detail.as_mut().expect("a detail").files;
    files.take(Some(read("/srv/api", folder())));
    assert_eq!(files.cursor, 1);
    // A link to a folder opens under its own name; nothing else opens.
    press(&mut ui, &named(KeyName::Enter));
    assert_eq!(files_of(&ui).path, "/srv/api/current");
    for index in 2..6 {
        let mut ui = reading("/srv/api");
        open_row(&mut ui, index);
        assert_eq!(files_of(&ui).path, "/srv/api", "{index}");
        assert_eq!(files_of(&ui).cursor, index);
    }
    // Nothing is above the root.
    let mut ui = reading("/");
    press(&mut ui, &named(KeyName::Backspace));
    assert_eq!(files_of(&ui).path, "/");
}

#[test]
fn the_row_of_the_keyboard_stays_in_the_folder_and_in_view() {
    let mut ui = reading("/srv");
    ui.detail.as_mut().expect("a detail").files.viewport_height = ROW * 3.0;
    let end = press(&mut ui, &named(KeyName::End));
    assert_eq!(files_of(&ui).cursor, 5);
    assert_eq!(end.effects, [Effect::ScrollFiles(ROW * 3.0)]);
    press(&mut ui, &KeyInput::char("j"));
    assert_eq!(files_of(&ui).cursor, 5);
    press(&mut ui, &KeyInput::char("k"));
    assert_eq!(files_of(&ui).cursor, 4);
    assert_eq!(files_of(&ui).scroll_top, ROW * 3.0);
    press(&mut ui, &named(KeyName::PageUp));
    assert_eq!(files_of(&ui).cursor, 2);
    let home = press(&mut ui, &named(KeyName::Home));
    assert_eq!(files_of(&ui).cursor, 0);
    assert_eq!(home.effects, [Effect::ScrollFiles(0.0)]);
}

#[test]
fn a_typed_path_is_cleaned_and_a_wrong_one_is_said() {
    let mut ui = reading("/srv/api");
    let opened = press(&mut ui, &KeyInput::char("/"));
    assert_eq!(opened.effects, [Effect::Focus(FocusTarget::FilesPath)]);
    assert_eq!(files_of(&ui).typed.as_deref(), Some("/srv/api"));
    // The letters type: none of them is a key of the tab.
    assert!(!press(&mut ui, &KeyInput::char("j")).handled);
    path_typed(&mut ui, String::from("../../etc/./nginx/"));
    press(&mut ui, &named(KeyName::Enter));
    assert_eq!(files_of(&ui).path, "/etc/nginx");
    assert_eq!(files_of(&ui).typed, None);

    let mut ui = reading("/srv/api");
    press(&mut ui, &KeyInput::char("/"));
    path_typed(&mut ui, format!("/{}", "x".repeat(5_000)));
    press(&mut ui, &named(KeyName::Enter));
    assert!(files_of(&ui).bad_path);
    assert_eq!(files_of(&ui).path, "/srv/api");
    // Escape closes the field, not the detail.
    assert!(press(&mut ui, &named(KeyName::Escape)).handled);
    assert_eq!(files_of(&ui).typed, None);
    assert!(!press(&mut ui, &named(KeyName::Escape)).handled);
}

#[test]
fn nothing_is_read_before_it_is_asked_for() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Files);
    assert!(!ui.detail.as_ref().is_some_and(on_screen));
    assert!(!press(&mut ui, &KeyInput::char("j")).handled);
    press(&mut ui, &named(KeyName::Enter));
    assert!(ui.detail.as_ref().is_some_and(on_screen));
    // The container that runs, from its root.
    let asked = host_of(&mut ui).folder().expect("a folder asked for");
    assert_eq!(
        (asked.path.as_str(), asked.container.as_str()),
        ("/", "envoy")
    );
    assert_eq!(asked.state, FolderState::Reading);
    assert_eq!(files_of(&ui).shown, Some(asked));
    // Left: what the container answered goes, the place stays.
    let mut ui = reading("/srv/api");
    let files = &mut ui.detail.as_mut().expect("a detail").files;
    files.leave();
    assert_eq!((files.path.as_str(), &files.shown), ("/srv/api", &None));
    assert!(!ui.detail.as_ref().is_some_and(on_screen));
}

/// The Pod of the fixtures with `containers`, each with its role and whether it runs. Its
/// logs open on `other`.
fn pod_of(containers: &[(&str, ContainerRole, bool)]) -> DetailView {
    let mut detail = pod_detail();
    let DetailSummary::Pod(pod) = &mut detail.summary else {
        panic!("not a Pod");
    };
    let model = pod.containers.remove(0);
    pod.containers = (containers.iter())
        .map(|(name, role, runs)| kd_api::detail::ContainerView {
            name: name.to_string(),
            role: *role,
            state: if *runs {
                ContainerStateView::Running
            } else {
                ContainerStateView::Waiting {
                    reason: Some(String::from("CrashLoopBackOff")),
                    message: None,
                }
            },
            ..model.clone()
        })
        .collect();
    pod.default_container = Some(String::from("other"));
    detail
}

#[test]
fn the_tab_starts_in_the_container_kubectl_picks_unless_it_does_not_run() {
    use ContainerRole::{Init, Regular, Sidecar};
    let failing = [("main", Regular, true), ("other", Regular, false)];
    let running = [("main", Regular, true), ("other", Regular, true)];
    let starting = [
        ("setup", Init, false),
        ("proxy", Sidecar, true),
        ("main", Regular, false),
        ("other", Regular, false),
    ];
    let first_fails = [
        ("proxy", Sidecar, true),
        ("main", Regular, false),
        ("other", Regular, true),
    ];
    let stopped = [("setup", Init, false), ("main", Regular, false)];
    for (containers, named, first) in [
        (&failing[..], None, "main"),
        (&failing[..], Some("other"), "main"),
        (&running[..], None, "main"),
        (&running[..], Some("other"), "other"),
        (&running[..], Some("gone"), "main"),
        (&starting[..], None, "proxy"),
        (&first_fails[..], None, "other"),
        (&stopped[..], None, "main"),
    ] {
        let mut detail = pod_of(containers);
        if let Some(named) = named {
            (detail.metadata.annotations).push((DEFAULT_CONTAINER.to_string(), named.to_string()));
        }
        assert_eq!(
            first_container(&detail).as_deref(),
            Some(first),
            "{containers:?} {named:?}"
        );
    }
}

#[test]
fn nothing_is_asked_of_a_container_that_does_not_run() {
    let not_running = FolderState::Failed(FilesEnd::Cluster(ShellEnd::NotRunning));
    let pod = |runs: bool| pod_of(&[("app", ContainerRole::Regular, runs)]);
    let mut ui = detail_ui(detail_pod(), DetailTab::Files);
    ask(&mut ui);
    let host = PodFiles::default();
    let said = |ui: &UiState| files_of(ui).shown.as_ref().map(|view| view.state.clone());
    follow(&host, &mut ui, Some(&pod(false)), None);
    assert_eq!(host.folder(), None);
    assert_eq!(said(&ui), Some(not_running.clone()));
    read_again(&mut ui);
    follow(&host, &mut ui, Some(&pod(false)), None);
    assert_eq!(host.folder(), None);
    // It runs: the folder that was asked for is read.
    follow(&host, &mut ui, Some(&pod(true)), None);
    assert_eq!(said(&ui), Some(FolderState::Reading));
    assert_eq!(
        host.folder().map(|view| view.container),
        Some(String::from("app"))
    );

    // It stops: what was read stays until it is read again.
    let mut ui = reading("/srv");
    let shown = read("/srv", folder());
    host.draw_folder(shown.clone());
    follow(&host, &mut ui, Some(&pod(false)), None);
    assert_eq!(files_of(&ui).shown, Some(shown));
    read_again(&mut ui);
    follow(&host, &mut ui, Some(&pod(false)), None);
    assert_eq!((host.folder(), said(&ui)), (None, Some(not_running)));
}

#[test]
fn another_container_starts_at_its_root() {
    let mut ui = reading("/srv/api");
    show_container(&mut ui, String::from("envoy"));
    assert_eq!(files_of(&ui).path, "/");
    let asked = host_of(&mut ui).folder().expect("a folder asked for");
    assert_eq!(
        (asked.path.as_str(), asked.container.as_str()),
        ("/", "envoy")
    );
}

#[test]
fn a_folder_read_again_keeps_its_row() {
    let mut ui = reading("/srv");
    move_to(&mut ui.detail.as_mut().expect("a detail").files, 2);
    let files = &mut ui.detail.as_mut().expect("a detail").files;
    let reading = FolderView {
        state: FolderState::Reading,
        ..read("/srv", folder())
    };
    files.take(Some(reading));
    // A file came before it meanwhile.
    let mut later = folder();
    later.entries.insert(0, entry("aaa", FileKind::File, 1));
    files.take(Some(read("/srv", later)));
    assert_eq!(
        files.current().map(|entry| entry.name.as_str()),
        Some("app.log")
    );
    // Gone: the row in its place, never one past the end.
    files.cursor = 6;
    let mut fewer = folder();
    fewer.entries.truncate(2);
    files.take(Some(read("/srv", fewer)));
    assert_eq!(files.cursor, 1);
}

/// Another folder has its own first row, also when it holds the name one was on.
#[test]
fn another_folder_starts_at_its_first_row() {
    let mut more = folder();
    more.entries.insert(0, entry("aaa", FileKind::File, 1));
    let lands = |ui: &mut UiState, view: FolderView| {
        let files = &mut ui.detail.as_mut().expect("a detail").files;
        let reading = FolderView {
            state: FolderState::Reading,
            ..view.clone()
        };
        files.take(Some(reading));
        files.take(Some(view));
        files.cursor
    };
    let mut ui = reading("/");
    show_container(&mut ui, String::from("envoy"));
    let view = FolderView {
        container: String::from("envoy"),
        ..read("/", more.clone())
    };
    assert_eq!(lands(&mut ui, view), 0);
    let mut ui = reading("/srv");
    press(&mut ui, &named(KeyName::Enter));
    assert_eq!(lands(&mut ui, read("/srv/conf", more)), 0);
}

#[test]
fn a_copy_is_asked_for_by_name_and_only_when_it_can_be() {
    let full = folder();
    let kind = |index: usize| copy_kind("/srv", &full, &full.entries[index]);
    assert_eq!(kind(0), Ok(CopyKind::Folder));
    assert_eq!(kind(1), Ok(CopyKind::Folder));
    assert_eq!(kind(2), Ok(CopyKind::File));
    assert_eq!(kind(3), Ok(CopyKind::File));
    assert_eq!(kind(4), Err(NoCopy::Nowhere));
    assert_eq!(kind(5), Err(NoCopy::Special));
    let huge = entry("huge", FileKind::File, MAX_COPY_BYTES + 1);
    assert_eq!(copy_kind("/srv", &full, &huge), Err(NoCopy::TooLarge));
    let unsaid = FileEntry {
        exact: false,
        ..entry("a\u{fffd}", FileKind::File, 1)
    };
    assert_eq!(copy_kind("/srv", &full, &unsaid), Err(NoCopy::Name));
    let bare = Folder {
        tar: false,
        ..folder()
    };
    assert_eq!(folder_copy("/srv", &bare), Err(NoCopy::NoTar));
    for path in ["/", "/proc", "/proc/1", "/sys", "/dev"] {
        assert_eq!(folder_copy(path, &full), Err(NoCopy::Kernel), "{path}");
    }

    // ⌘S: the row of the keyboard, asked of the host once the folder is there.
    let mut ui = reading("/srv");
    move_to(&mut ui.detail.as_mut().expect("a detail").files, 2);
    get_current(&mut ui);
    let host = PodFiles::default();
    host.draw_folder(read("/srv", folder()));
    let downloads = PathBuf::from("/Users/kd/Downloads");
    follow(&host, &mut ui, Some(&pod_detail()), Some(&downloads));
    let copy = host.copy().expect("a copy");
    assert_eq!(
        (copy.path.as_str(), copy.kind),
        ("/srv/app.log", CopyKind::File)
    );
    assert_eq!(copy.state, CopyState::Running);
    assert!(files_of(&ui).get.is_none());
    // A socket: nothing is asked.
    get_row(&mut ui, 5);
    assert!(files_of(&ui).get.is_none());
    // The Pod is gone: neither the row nor the folder.
    ui.detail.as_mut().expect("a detail").gone = true;
    get_current(&mut ui);
    get_folder(&mut ui);
    assert!(files_of(&ui).get.is_none());
    ui.detail.as_mut().expect("a detail").gone = false;
    // The folder on screen.
    host.stop();
    get_folder(&mut ui);
    follow(&host, &mut ui, Some(&pod_detail()), Some(&downloads));
    let copy = host.copy().expect("a copy");
    assert_eq!((copy.path.as_str(), copy.kind), ("/srv", CopyKind::Folder));
}

#[test]
fn a_folder_that_failed_can_be_read_again() {
    let mut ui = reading("/srv");
    let host = PodFiles::default();
    let failed = FolderView {
        state: FolderState::Failed(FilesEnd::Denied),
        ..read("/srv", folder())
    };
    host.draw_folder(failed.clone());
    follow(&host, &mut ui, None, None);
    // Not asked again by itself.
    assert_eq!(host.folder(), Some(failed));
    let pressed = press(&mut ui, &KeyInput::char("r"));
    assert_eq!(pressed, KeyOutcome::handled(vec![Effect::ReadFolder]));
    read_again(&mut ui);
    follow(&host, &mut ui, None, None);
    assert_eq!(
        host.folder().map(|view| view.state),
        Some(FolderState::Reading)
    );
}

#[test]
fn a_name_is_shown_on_one_line_with_nothing_hidden() {
    for (name, shown) in [
        ("app.log", "app.log"),
        ("-rf", "-rf"),
        ("été 'a' \"b\"", "été 'a' \"b\""),
        ("a\nb\tc", "a\\nb\\tc"),
        ("a\u{1b}[31mb", "a\\u{1b}[31mb"),
        ("cod\u{202e}exe.txt", "cod\\u{202e}exe.txt"),
    ] {
        assert_eq!(shown_name(name), shown);
    }
    assert_eq!(cut_before_end("heap-dump.hprof"), ("heap-du", "mp.hprof"));
    assert_eq!(cut_before_end("été"), ("été", ""));
    assert_eq!(cut_before_end("ééééééééé"), ("é", "éééééééé"));
    assert_eq!(crumbs("/"), []);
    let two = [("srv", "/srv"), ("api", "/srv/api")];
    assert_eq!(
        crumbs("/srv/api"),
        two.map(|(name, path)| (name.to_string(), path.to_string()))
    );
}

/// What ends in a report or in a log says neither a path nor a name.
#[test]
fn the_state_says_no_name_when_it_is_written() {
    let mut ui = reading("/run/hidden-place/db");
    type_path(&mut ui);
    get_row(&mut ui, 2);
    let written = format!("{ui:?}");
    for hidden in ["hidden-place", "app.log", "latest"] {
        assert!(!written.contains(hidden), "{hidden}: {written}");
    }
}
