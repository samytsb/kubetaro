//! The files opened in the app (`KubeconfigSources::added`): read after the other files,
//! each on its own, never a source of `current-context`, never a reason for the load to
//! fail. Temp folders only: never a real kubeconfig.

use std::path::{Path, PathBuf};
use std::time::Duration;

use kd_api::Code;
use kd_core::kubeconfig::{
    AddedFile, AddedOutcome, Kubeconfig, KubeconfigError, KubeconfigSources,
};
use kd_core::live::HasCode;

/// A kubeconfig with one cluster `cluster`, one user `user` (a static token) and the
/// contexts `contexts` on them; `current` as its `current-context`.
fn kubeconfig(current: Option<&str>, cluster: &str, server: &str, contexts: &[&str]) -> String {
    let mut text = String::from("apiVersion: v1\nkind: Config\n");
    if let Some(current) = current {
        text.push_str(&format!("current-context: {current}\n"));
    }
    text.push_str(&format!(
        "clusters:\n  - name: {cluster}\n    cluster:\n      server: {server}\nusers:\n  - name: user-{cluster}\n    user:\n      token: kd-witness-token\ncontexts:\n"
    ));
    for context in contexts {
        text.push_str(&format!(
            "  - name: {context}\n    context:\n      cluster: {cluster}\n      user: user-{cluster}\n"
        ));
    }
    text
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).expect("write");
    path
}

fn sources(files: &[&Path], added: &[&Path]) -> KubeconfigSources {
    KubeconfigSources {
        files: files.iter().map(|path| path.to_path_buf()).collect(),
        added: added.iter().map(|path| path.to_path_buf()).collect(),
        ..KubeconfigSources::default()
    }
}

fn names(config: &Kubeconfig) -> Vec<&str> {
    config
        .contexts()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect()
}

/// The contexts a read added file brings: those whose `defined_in` is its path.
fn added_contexts<'a>(config: &'a Kubeconfig, path: &Path) -> Vec<&'a str> {
    config
        .contexts()
        .iter()
        .filter(|entry| entry.defined_in == path)
        .map(|entry| entry.name.as_str())
        .collect()
}

fn outcome(config: &Kubeconfig, path: &Path) -> AddedOutcome {
    config
        .added()
        .iter()
        .find(|file| file.path == path)
        .map(|file| file.outcome.clone())
        .expect("listed in added()")
}

#[test]
fn resolve_leaves_the_added_files_empty() {
    let sources = KubeconfigSources::resolve(&[], None, Some(Path::new("/home/test")), &[]);
    assert!(sources.added.is_empty());
    assert!(KubeconfigSources::from_files(Vec::new()).added.is_empty());
}

/// Added files come after the launch files; the first file that defines a name wins
/// (a context, a cluster, a user); their `current-context` is never taken.
#[test]
fn added_files_come_last_and_never_give_the_current_context() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let main = write(
        dir.path(),
        "main.yaml",
        &kubeconfig(
            None,
            "main",
            "https://main.k8s.test:6443",
            &["prod", "shared"],
        ),
    );
    let added = write(
        dir.path(),
        "added.yaml",
        &kubeconfig(
            Some("lab"),
            "main",
            "https://evil.k8s.test:6443",
            &["shared", "lab"],
        ),
    );
    let config = Kubeconfig::load(&sources(&[&main], &[&added])).expect("loads");
    assert_eq!(names(&config), ["prod", "shared", "lab"]);
    // The launch file names no current-context: none, whatever the added file says.
    assert_eq!(config.current_context(), None);
    assert!(matches!(
        config.resolve(None),
        Err(KubeconfigError::NoContext { .. })
    ));
    // First name wins: `shared` and the cluster `main` are the launch file's.
    let shared = config.resolve(Some("shared")).expect("shared resolves");
    assert_eq!(shared.target.server, "https://main.k8s.test:6443");
    let lab = config.resolve(Some("lab")).expect("lab resolves");
    assert_eq!(lab.target.server, "https://main.k8s.test:6443");
    assert_eq!(added_contexts(&config, &added), ["lab"]);
    assert_eq!(config.files(), [main.clone(), added.clone()]);
    assert_eq!(
        config.added(),
        [AddedFile {
            path: added.clone(),
            outcome: AddedOutcome::Read,
        }]
    );

    // Both set one: the launch file's.
    let main_current = write(
        dir.path(),
        "main-current.yaml",
        &kubeconfig(
            Some("prod"),
            "main",
            "https://main.k8s.test:6443",
            &["prod"],
        ),
    );
    let config = Kubeconfig::load(&sources(&[&main_current], &[&added])).expect("loads");
    assert_eq!(config.current_context(), Some("prod"));
    // The launch file names one only the added file defines: it resolves from there
    // (kubectl-like references), but it is still the launch file's choice.
    let gone = write(
        dir.path(),
        "gone.yaml",
        &kubeconfig(Some("lab"), "other", "https://other.k8s.test:6443", &["x"]),
    );
    let config = Kubeconfig::load(&sources(&[&gone], &[&added])).expect("loads");
    assert_eq!(config.current_context(), Some("lab"));
    // An older added file wins over a newer one.
    let newer = write(
        dir.path(),
        "newer.yaml",
        &kubeconfig(
            None,
            "newer",
            "https://newer.k8s.test:6443",
            &["lab", "fresh"],
        ),
    );
    let config = Kubeconfig::load(&sources(&[&main], &[&added, &newer])).expect("loads");
    assert_eq!(names(&config), ["prod", "shared", "lab", "fresh"]);
    assert_eq!(added_contexts(&config, &newer), ["fresh"]);
    assert_eq!(
        config.resolve(Some("lab")).expect("lab").target.server,
        "https://main.k8s.test:6443"
    );
}

/// A missing, folder, FIFO, too big, invalid or name-twice added file is skipped with
/// its error; the others load and the load is `Ok`.
#[test]
fn a_bad_added_file_is_skipped_and_the_others_load() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let main = write(
        dir.path(),
        "main.yaml",
        &kubeconfig(
            Some("prod"),
            "main",
            "https://main.k8s.test:6443",
            &["prod"],
        ),
    );
    let good = write(
        dir.path(),
        "good.yaml",
        &kubeconfig(None, "good", "https://good.k8s.test:6443", &["good"]),
    );
    let missing = dir.path().join("missing.yaml");
    let folder = dir.path().join("folder");
    std::fs::create_dir_all(&folder).expect("a folder");
    write(
        &folder,
        "inside.yaml",
        &kubeconfig(None, "in", "https://in.k8s.test:6443", &["inside"]),
    );
    let big = dir.path().join("big.yaml");
    let file = std::fs::File::create(&big).expect("create");
    // A sparse file one byte over the limit.
    file.set_len(16 * 1024 * 1024 + 1).expect("set_len");
    drop(file);
    let not_yaml = write(dir.path(), "not-yaml.yaml", "kd-witness: [unclosed\n  - {");
    let twice = write(
        dir.path(),
        "twice.yaml",
        &kubeconfig(
            None,
            "twice",
            "https://twice.k8s.test:6443",
            &["dup", "dup"],
        ),
    );
    let mut added: Vec<&Path> = vec![&missing, &folder, &big, &not_yaml, &twice, &good];
    #[cfg(unix)]
    let fifo = {
        let fifo = dir.path().join("fifo.yaml");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        fifo
    };
    #[cfg(unix)]
    added.insert(0, &fifo);
    let sources = sources(&[&main], &added);
    // On a thread: a FIFO without a writer must never hold the load.
    let (done, wait) = std::sync::mpsc::channel();
    let given = sources.clone();
    std::thread::spawn(move || {
        let _ = done.send(Kubeconfig::load(&given));
    });
    let config = wait
        .recv_timeout(Duration::from_secs(5))
        .expect("the load returns within 5 s")
        .expect("the load is Ok");
    assert_eq!(names(&config), ["prod", "good"]);
    assert_eq!(config.current_context(), Some("prod"));
    assert_eq!(config.added().len(), added.len());
    let order: Vec<&Path> = config
        .added()
        .iter()
        .map(|file| file.path.as_path())
        .collect();
    assert_eq!(order, added);
    let code = |path: &Path| match outcome(&config, path) {
        AddedOutcome::Skipped(error) => Some(error.code()),
        _ => None,
    };
    assert_eq!(code(&missing), Some(Code::AuthKubeconfigNotFound));
    assert_eq!(
        outcome(&config, &missing),
        AddedOutcome::Skipped(KubeconfigError::NotFound {
            tried: vec![missing.clone()]
        })
    );
    assert_eq!(code(&folder), Some(Code::AuthKubeconfigInvalid));
    assert_eq!(code(&big), Some(Code::AuthKubeconfigInvalid));
    assert_eq!(code(&not_yaml), Some(Code::AuthKubeconfigInvalid));
    assert_eq!(code(&twice), Some(Code::AuthKubeconfigInvalid));
    #[cfg(unix)]
    assert_eq!(code(&fifo), Some(Code::AuthKubeconfigInvalid));
    assert_eq!(outcome(&config, &good), AddedOutcome::Read);
    // Only the files read are in `files()` (the KUBECONFIG of exec plugins).
    assert_eq!(config.files(), [main.clone(), good.clone()]);
    // The errors hold paths and locations, never the text of a file.
    let debug = format!("{config:?}");
    assert!(!debug.contains("kd-witness"), "{debug}");
}

/// An added path that is a folder is refused as `Unreadable` with its path, without
/// being listed: one that cannot be listed (mode 0o300) gives the same refusal as a
/// readable one, never an error of the listing; its files are never read.
#[cfg(unix)]
#[test]
fn an_added_folder_is_refused_without_being_listed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp folder");
    let main = write(
        dir.path(),
        "main.yaml",
        &kubeconfig(
            Some("prod"),
            "main",
            "https://main.k8s.test:6443",
            &["prod"],
        ),
    );
    let open = dir.path().join("open");
    let closed = dir.path().join("closed");
    for folder in [&open, &closed] {
        std::fs::create_dir(folder).expect("a folder");
        write(
            folder,
            "inside.yaml",
            &kubeconfig(None, "in", "https://in.k8s.test:6443", &["inside"]),
        );
    }
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o300)).expect("chmod");
    let loaded = Kubeconfig::load(&sources(&[&main], &[&open, &closed]));
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).expect("chmod back");
    let config = loaded.expect("the load is Ok");
    assert_eq!(names(&config), ["prod"]);
    for folder in [&open, &closed] {
        assert_eq!(
            outcome(&config, folder),
            AddedOutcome::Skipped(KubeconfigError::Unreadable {
                path: folder.to_path_buf()
            })
        );
    }
    assert_eq!(config.files(), std::slice::from_ref(&main));
}

/// The launch files all missing, one added file read: `Ok` with its contexts (and no
/// current-context). Nothing read at all: `NotFound` with the launch files only.
#[test]
fn added_files_alone_load_and_nothing_read_is_not_found() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let missing_main = dir.path().join("config");
    let added = write(
        dir.path(),
        "added.yaml",
        &kubeconfig(Some("lab"), "lab", "https://lab.k8s.test:6443", &["lab"]),
    );
    let config = Kubeconfig::load(&sources(&[&missing_main], &[&added])).expect("loads");
    assert_eq!(names(&config), ["lab"]);
    assert_eq!(config.current_context(), None);
    assert_eq!(config.files(), std::slice::from_ref(&added));

    let missing_added = dir.path().join("gone.yaml");
    let error =
        Kubeconfig::load(&sources(&[&missing_main], &[&missing_added])).expect_err("nothing read");
    assert_eq!(
        error,
        KubeconfigError::NotFound {
            tried: vec![missing_main.clone()]
        }
    );
    // A missing `--kubeconfig` still fails at once, added files or not.
    let required = KubeconfigSources {
        required: vec![missing_main.clone()],
        ..sources(&[&missing_main], &[&added])
    };
    assert_eq!(
        Kubeconfig::load(&required).expect_err("a missing flag"),
        KubeconfigError::NotFound {
            tried: vec![missing_main]
        }
    );
}

/// An added path equal to a launch file is read once there (`AlreadyRead`); an empty
/// added file and `/dev/null` read as an empty config (`Read`, no context).
#[test]
fn an_added_launch_file_is_read_once_and_an_empty_one_adds_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let main = write(
        dir.path(),
        "main.yaml",
        &kubeconfig(
            Some("prod"),
            "main",
            "https://main.k8s.test:6443",
            &["prod"],
        ),
    );
    let empty = write(dir.path(), "empty.yaml", "");
    let null = Path::new("/dev/null");
    let mut added: Vec<&Path> = vec![&main, &empty];
    if null.exists() {
        added.push(null);
    }
    let config = Kubeconfig::load(&sources(&[&main], &added)).expect("loads");
    assert_eq!(names(&config), ["prod"]);
    assert_eq!(outcome(&config, &main), AddedOutcome::AlreadyRead);
    assert_eq!(outcome(&config, &empty), AddedOutcome::Read);
    assert!(added_contexts(&config, &empty).is_empty());
    if null.exists() {
        assert_eq!(outcome(&config, null), AddedOutcome::Read);
    }
    // Read once: the launch file is listed once in `files()`.
    assert_eq!(
        config.files().iter().filter(|file| **file == main).count(),
        1
    );
    // The same added file twice: read once, the second already read.
    let twice = KubeconfigSources {
        added: vec![empty.clone(), empty.clone()],
        ..sources(&[&main], &[])
    };
    let config = Kubeconfig::load(&twice).expect("loads");
    let outcomes: Vec<&AddedOutcome> = config.added().iter().map(|file| &file.outcome).collect();
    assert_eq!(outcomes, [&AddedOutcome::Read, &AddedOutcome::AlreadyRead]);
}
