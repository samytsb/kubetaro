//! The source list (`--kubeconfig`, `KUBECONFIG`, home, extra files) and the merge of
//! several files like kubectl. Only fixture files and temp dirs: never a real
//! kubeconfig.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use kd_api::Code;
use kd_core::kubeconfig::{Kubeconfig, KubeconfigError, KubeconfigSources};
use kd_core::live::{BearerSource, HasCode};
use secrecy::ExposeSecret;

fn fixture(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/kubeconfig")
        .join(relative)
}

fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

fn join(list: &[&str]) -> OsString {
    std::env::join_paths(list).unwrap_or_default()
}

#[test]
fn flags_replace_the_env_list_and_the_home_file() {
    let env = join(&["/env/a", "/env/b"]);
    let sources = KubeconfigSources::resolve(
        &paths(&["/flag/one", "/flag/two"]),
        Some(env.as_os_str()),
        Some(Path::new("/home/test")),
        &paths(&["/extra/x"]),
    );
    assert_eq!(
        sources.files,
        paths(&["/flag/one", "/flag/two", "/extra/x"])
    );
}

#[test]
fn the_env_list_drops_empty_entries_and_duplicates() {
    let env = join(&["/env/a", "", "/env/b", "/env/a"]);
    let sources = KubeconfigSources::resolve(
        &[],
        Some(env.as_os_str()),
        Some(Path::new("/home/test")),
        &paths(&["/env/b", "/extra/x"]),
    );
    assert_eq!(sources.files, paths(&["/env/a", "/env/b", "/extra/x"]));
}

#[test]
fn an_empty_env_list_falls_back_to_the_home_file() {
    let empty = join(&["", ""]);
    for env in [None, Some(empty.as_os_str())] {
        let sources = KubeconfigSources::resolve(&[], env, Some(Path::new("/home/test")), &[]);
        assert_eq!(sources.files, paths(&["/home/test/.kube/config"]));
    }
    let nothing = KubeconfigSources::resolve(&[], None, None, &[]);
    assert!(nothing.files.is_empty());
}

#[test]
fn two_files_merge_like_kubectl() {
    let env = join(&[
        fixture("split/contexts.yaml").to_str().unwrap_or_default(),
        fixture("split/creds/users.yaml")
            .to_str()
            .unwrap_or_default(),
    ]);
    let sources = KubeconfigSources::resolve(&[], Some(env.as_os_str()), None, &[]);
    let config = Kubeconfig::load(&sources).expect("the split fixture loads");

    // current-context comes from the first file that sets it.
    assert_eq!(config.current_context(), Some("payments"));
    assert_eq!(config.files(), sources.files.as_slice());

    // Merge order, first file wins for a name defined twice.
    let names: Vec<&str> = config.contexts().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["payments", "staging", "only-in-users-file"]);
    let payments = &config.contexts()[0];
    assert_eq!(payments.user, "payments-admin");
    assert_eq!(payments.namespace.as_deref(), Some("payments"));
    assert_eq!(payments.defined_in, fixture("split/contexts.yaml"));
    // The cluster of the first file, not the shadowed one.
    assert_eq!(payments.server.as_deref(), Some("https://k8s.test:6443"));
    assert_eq!(payments.server_host().as_deref(), Some("k8s.test"));
    assert_eq!(
        config.contexts()[2].defined_in,
        fixture("split/creds/users.yaml")
    );
}

#[test]
fn missing_files_are_skipped_and_none_at_all_is_not_found() {
    let dir = tempfile::tempdir().expect("temp dir");
    let missing = dir.path().join("missing.yaml");
    let sources = KubeconfigSources::from_files(vec![missing.clone(), fixture("data.yaml")]);
    let config = Kubeconfig::load(&sources).expect("the second file loads");
    assert_eq!(config.files(), [fixture("data.yaml")]);

    let none = KubeconfigSources::from_files(vec![missing.clone()]);
    let error = Kubeconfig::load(&none).expect_err("nothing to read");
    assert_eq!(
        error,
        KubeconfigError::NotFound {
            tried: vec![missing]
        }
    );
    assert_eq!(error.code(), Code::AuthKubeconfigNotFound);
}

#[test]
fn an_extra_directory_stands_for_its_files_in_name_order() {
    let dir = tempfile::tempdir().expect("temp dir");
    let write = |name: &str, context: &str| {
        let text = format!("contexts:\n- name: {context}\n  context: {{cluster: c, user: u}}\n");
        std::fs::write(dir.path().join(name), text).expect("write");
    };
    write("b.yaml", "from-b");
    write("a.yaml", "from-a");
    write(".hidden.yaml", "hidden");
    std::fs::create_dir(dir.path().join("nested")).expect("nested dir");

    let sources =
        KubeconfigSources::from_files(vec![dir.path().to_path_buf(), dir.path().join("a.yaml")]);
    let config = Kubeconfig::load(&sources).expect("the directory loads");
    let names: Vec<&str> = config.contexts().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["from-a", "from-b"]);
    // a.yaml is read once although listed twice.
    assert_eq!(config.files().len(), 2);
    assert_eq!(config.current_context(), None);
}

#[test]
fn a_name_twice_in_one_file_is_invalid() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("dup.yaml");
    let text = "users:\n- name: u\n  user: {token: kd-witness-a}\n- name: u\n  user: {token: kd-witness-b}\n";
    std::fs::write(&file, text).expect("write");
    let error = Kubeconfig::load(&KubeconfigSources::from_files(vec![file.clone()]))
        .expect_err("duplicate");
    assert_eq!(
        error,
        KubeconfigError::Invalid {
            path: file,
            location: Some("users[1].name".to_string())
        }
    );
}

#[test]
fn malformed_files_give_a_location_and_never_the_text() {
    for (name, expected_location) in [
        ("malformed.yaml", None),
        ("wrong-type.yaml", Some("users[1].user.exec.args")),
    ] {
        let path = fixture(name);
        let error =
            Kubeconfig::load(&KubeconfigSources::from_files(vec![path.clone()])).expect_err(name);
        assert_eq!(error.code(), Code::AuthKubeconfigInvalid, "{name}");
        let KubeconfigError::Invalid { path: at, location } = &error else {
            panic!("{name}: {error:?}");
        };
        assert_eq!(at, &path);
        if let Some(expected) = expected_location {
            assert_eq!(location.as_deref(), Some(expected));
        }
        let shown = format!("{error} {error:?} {:?}", error.params());
        assert!(!shown.contains("kd-witness"), "{shown}");
    }
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_is_an_error_not_a_skip() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("locked.yaml");
    std::fs::write(&file, "contexts: []\n").expect("write");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&file).is_ok() {
        // Running as root: permissions are not enforced, nothing to test.
        return;
    }
    let error = Kubeconfig::load(&KubeconfigSources::from_files(vec![file.clone()]))
        .expect_err("unreadable");
    assert_eq!(error, KubeconfigError::Unreadable { path: file });
    assert_eq!(error.code(), Code::AuthKubeconfigInvalid);
}

#[test]
fn a_missing_flag_file_is_an_error_not_a_fallback_to_the_extra_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mistyped = dir.path().join("stagng.yaml");
    let sources = KubeconfigSources::resolve(
        std::slice::from_ref(&mistyped),
        None,
        Some(Path::new("/home/test")),
        &[fixture("data.yaml")],
    );
    assert_eq!(sources.required, std::slice::from_ref(&mistyped));
    let error = Kubeconfig::load(&sources).expect_err("the flag file is missing");
    assert_eq!(
        error,
        KubeconfigError::NotFound {
            tried: vec![mistyped]
        }
    );
    assert_eq!(error.code(), Code::AuthKubeconfigNotFound);

    // The same missing file in a KUBECONFIG list is skipped, like kubectl.
    let env = join(&[dir.path().join("stagng.yaml").to_str().unwrap_or_default()]);
    let sources =
        KubeconfigSources::resolve(&[], Some(env.as_os_str()), None, &[fixture("data.yaml")]);
    assert!(sources.required.is_empty());
    let config = Kubeconfig::load(&sources).expect("the extra file loads");
    assert_eq!(config.current_context(), Some("data"));
}

#[test]
fn a_bad_file_in_an_extra_directory_is_skipped_and_reported() {
    let dir = tempfile::tempdir().expect("temp dir");
    let extra = dir.path().join("extra");
    std::fs::create_dir(&extra).expect("extra dir");
    std::fs::write(
        extra.join("good.yaml"),
        "contexts:\n- name: from-extra\n  context: {cluster: c, user: u}\n",
    )
    .expect("write");
    // A stray file: plain text, then a broken YAML file holding a witness.
    std::fs::write(
        extra.join("NOTES.txt"),
        "remember to rotate kd-witness keys\n",
    )
    .expect("write");
    std::fs::write(extra.join("broken.yaml"), "users: [kd-witness\n").expect("write");

    let sources =
        KubeconfigSources::resolve(&[], None, None, &[fixture("data.yaml"), extra.clone()]);
    let config = Kubeconfig::load(&sources).expect("the good files load");
    let names: Vec<&str> = config.contexts().iter().map(|c| c.name.as_str()).collect();
    assert!(
        names.contains(&"data") && names.contains(&"from-extra"),
        "{names:?}"
    );
    assert_eq!(config.current_context(), Some("data"));
    assert_eq!(
        config.files(),
        [fixture("data.yaml"), extra.join("good.yaml")]
    );

    let skipped: Vec<&Path> = config
        .skipped()
        .iter()
        .map(|error| match error {
            KubeconfigError::Invalid { path, .. } | KubeconfigError::Unreadable { path } => {
                path.as_path()
            }
            other => panic!("unexpected skip reason {other:?}"),
        })
        .collect();
    assert_eq!(
        skipped,
        [extra.join("NOTES.txt"), extra.join("broken.yaml")]
    );
    for error in config.skipped() {
        assert_eq!(error.code(), Code::AuthKubeconfigInvalid);
    }
    let shown = format!("{config:?}");
    assert!(!shown.contains("kd-witness"), "{shown}");

    // The same broken file named directly still fails hard.
    let error = Kubeconfig::load(&KubeconfigSources::from_files(vec![
        extra.join("broken.yaml"),
    ]))
    .expect_err("an explicit broken file");
    assert_eq!(error.code(), Code::AuthKubeconfigInvalid);
}

#[test]
fn files_kubectl_accepts_load_too() {
    // A key written twice keeps its last value.
    let config = Kubeconfig::load(&KubeconfigSources::from_files(vec![fixture(
        "lenient/duplicate-key.yaml",
    )]))
    .expect("a duplicate key loads");
    assert_eq!(config.current_context(), Some("duplicate-key"));
    let spec = config.resolve(None).expect("the context resolves");
    assert_eq!(spec.target.server, "https://k8s.test:6443");
    let Some(BearerSource::Inline(token)) = &spec.auth.bearer else {
        panic!("expected the inline token");
    };
    assert_eq!(token.expose_secret(), "kd-witness-last-token");

    // A trailing `---` is ignored.
    let config = Kubeconfig::load(&KubeconfigSources::from_files(vec![fixture(
        "lenient/trailing-document.yaml",
    )]))
    .expect("a trailing document marker loads");
    assert_eq!(config.current_context(), Some("trailing-document"));
    assert!(config.resolve(None).is_ok());

    // A file holding only `---` is an empty config, merged with the next file.
    let config = Kubeconfig::load(&KubeconfigSources::from_files(vec![
        fixture("lenient/only-marker.yaml"),
        fixture("data.yaml"),
    ]))
    .expect("an empty document loads");
    assert_eq!(config.files().len(), 2);
    assert_eq!(config.current_context(), Some("data"));
}
