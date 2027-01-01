//! `settings.toml`, the plugin approvals file and the app folders, on files under the cargo
//! test temp folder.

use std::path::{Path, PathBuf};

use kd_api::Code;
use kd_api::compare::CompareGroup;
use kd_catalog::{Catalog, Locale};
use kd_shell::AssistantPrefs;
use kd_shell::new_version::{NewVersionPrefs, Version};
use kd_shell::settings::{
    self, AppDirs, ExecShell, LightPref, Platform, PluginApprovals, Preferences, PreferencesWriter,
    Settings, SettingsError, SidebarPref, app_dirs_for,
};

/// Preferences with `language` and nothing else.
fn language_only(language: Locale) -> Preferences {
    Preferences {
        language,
        ..Preferences::default()
    }
}

/// The `[assistant]` table the tests keep next to the key they change: a witness that
/// the change never touches another key.
fn witness_assistant() -> AssistantPrefs {
    AssistantPrefs {
        base_url: Some("https://llm.example.internal/v1".to_string()),
        model: Some("deepseek-chat".to_string()),
        key_saved: true,
    }
}

/// A fresh folder for `name` under the cargo test temp folder.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("kd-shell-settings")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

#[test]
fn a_missing_file_gives_the_defaults_without_error() {
    let dir = scratch("missing");
    let (loaded, error) = settings::load(&dir.join("settings.toml"));
    assert_eq!(loaded, Settings::default());
    assert_eq!(loaded.namespace_cap, 50);
    assert_eq!(loaded.exec_shell, ExecShell::Sh);
    assert_eq!(error, None);
}

#[test]
fn a_hand_written_file_is_read() {
    let dir = scratch("valid");
    let path = dir.join("settings.toml");
    std::fs::write(
        &path,
        r#"
# Written by hand.
exec_shell = "bash"
terminal_command = "open -a iTerm {script}"
extra_path = ["/opt/homebrew/bin"]
namespace_cap = 120
extra_kubeconfigs = ["/kubeconfigs/team.yaml"]
language = "fr" # v0.2 key, ignored
"#,
    )
    .expect("write settings");
    let (loaded, error) = settings::load(&path);
    assert_eq!(error, None);
    assert_eq!(
        loaded,
        Settings {
            exec_shell: ExecShell::Bash,
            terminal_command: Some("open -a iTerm {script}".to_string()),
            extra_path: vec![PathBuf::from("/opt/homebrew/bin")],
            namespace_cap: 120,
            extra_kubeconfigs: vec![PathBuf::from("/kubeconfigs/team.yaml")],
        }
    );
}

#[test]
fn an_invalid_file_gives_the_defaults_and_the_error() {
    let dir = scratch("invalid");
    let path = dir.join("settings.toml");
    let catalog = Catalog::french_utc();
    for text in [
        "namespace_cap = \"many\"",
        "namespace_cap = -3",
        "exec_shell = \"fish\"",
        "terminal_command = \"xterm -e\"",
        "extra_path = [\"relative/bin\"]",
        "this is [not toml",
    ] {
        std::fs::write(&path, text).expect("write settings");
        let (loaded, error) = settings::load(&path);
        assert_eq!(loaded, Settings::default(), "{text}");
        let error = error.expect("an error");
        assert_eq!(error, SettingsError { path: path.clone() });
        assert_eq!(error.code(), Code::GenericSettingsInvalid);
        let sentence = catalog.message(error.code(), &error.params(), 0);
        assert!(sentence.contains(&path.display().to_string()), "{sentence}");
        // The error never quotes the file.
        assert!(!error.to_string().contains(text), "{error}");
    }
}

#[test]
fn a_folder_in_place_of_the_file_is_an_error() {
    let dir = scratch("folder");
    let path = dir.join("settings.toml");
    std::fs::create_dir_all(&path).expect("folder");
    let (loaded, error) = settings::load(&path);
    assert_eq!(loaded, Settings::default());
    assert!(error.is_some());
}

#[test]
fn approvals_round_trip_through_their_file() {
    let dir = scratch("approvals");
    let path = dir.join("data").join("exec-approvals.toml");
    let (empty, error) = settings::load_approvals(&path);
    assert!(empty.is_empty() && error.is_none());

    let mut approvals = PluginApprovals::new();
    let first = "a".repeat(64);
    let second = format!("{}{}", "0123456789abcdef".repeat(3), "fedcba9876543210");
    assert!(approvals.insert(&first));
    assert!(approvals.insert(&second));
    settings::save_approvals(&path, &approvals).expect("save");
    let (loaded, error) = settings::load_approvals(&path);
    assert_eq!(error, None);
    assert_eq!(loaded, approvals);
    assert!(loaded.contains(&second));
    assert!(!dir.join("data").join("exec-approvals.toml.tmp").exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn an_invalid_approvals_file_approves_nothing() {
    let dir = scratch("approvals-invalid");
    let path = dir.join("exec-approvals.toml");
    for text in [
        "approved = [\"not-a-fingerprint\"]",
        "approved = \"aaaa\"",
        "approved = [",
    ] {
        std::fs::write(&path, text).expect("write approvals");
        let (loaded, error) = settings::load_approvals(&path);
        assert!(loaded.is_empty(), "{text}");
        assert_eq!(error, Some(SettingsError { path: path.clone() }));
    }
}

#[test]
fn preferences_round_trip_through_their_file() {
    let dir = scratch("preferences");
    let dirs = app_dirs_for(Platform::Linux, &dir, |_| None);
    let path = dirs.preferences_file();
    assert_eq!(path, dirs.config.join("preferences.toml"));
    assert_eq!(path.parent(), dirs.settings_file().parent());
    // No file yet: the defaults, English.
    assert_eq!(settings::load_preferences(&path), Preferences::default());
    assert_eq!(Preferences::default().language, Locale::En);

    for language in Locale::ALL {
        let preferences = language_only(language);
        settings::save_preferences(&path, &preferences).expect("save");
        assert_eq!(settings::load_preferences(&path), preferences, "{language}");
    }
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(text.contains("language = \"pt\"\n"), "{text}");
    assert!(!dirs.config.join("preferences.toml.tmp").exists());
    // The settings file is never written.
    assert!(!dirs.settings_file().exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // A region form written by hand is read too; unknown keys are ignored.
    std::fs::write(&path, "language = \"de-AT\"\ntheme = \"dark\"\n").expect("write");
    assert_eq!(settings::load_preferences(&path).language, Locale::De);
}

#[test]
fn a_malformed_preferences_file_gives_the_defaults() {
    let dir = scratch("preferences-malformed");
    let path = dir.join("preferences.toml");
    for text in [
        "language = [",
        "language = 3",
        "this is not toml",
        "language = \"fr\"\nlanguage = \"de\"",
        "",
    ] {
        std::fs::write(&path, text).expect("write preferences");
        assert_eq!(
            settings::load_preferences(&path),
            Preferences::default(),
            "{text}"
        );
    }
    // A folder in place of the file.
    let folder = dir.join("folder.toml");
    std::fs::create_dir_all(&folder).expect("folder");
    assert_eq!(settings::load_preferences(&folder), Preferences::default());
}

#[test]
fn an_unknown_language_gives_english() {
    let dir = scratch("preferences-unknown");
    let path = dir.join("preferences.toml");
    for language in ["it", "", "C", "klingon"] {
        std::fs::write(&path, format!("language = \"{language}\"\n")).expect("write");
        assert_eq!(
            settings::load_preferences(&path).language,
            Locale::En,
            "{language}"
        );
    }
}

#[test]
fn the_light_and_the_sidebar_are_read_merged_and_written() {
    let dir = scratch("preferences-frame");
    let path = dir.join("preferences.toml");
    let saved = |thread: Option<std::thread::JoinHandle<()>>| {
        thread.expect("a write").join().expect("the writer thread");
    };
    let mine = PreferencesWriter::new(path.clone());
    let theirs = PreferencesWriter::new(path.clone());
    // Two windows: each writes the key it changed, the other's stays.
    saved(mine.set_light(Some(LightPref::Night)));
    saved(theirs.set_sidebar(Some(SidebarPref::Folded)));
    let loaded = settings::load_preferences(&path);
    assert_eq!(
        (loaded.light, loaded.sidebar),
        (Some(LightPref::Night), Some(SidebarPref::Folded))
    );
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(text.contains("\nlight = \"night\"\n"), "{text}");
    assert!(text.contains("\nsidebar = \"folded\"\n"), "{text}");
    // The clock and the width again: the keys go away.
    saved(mine.set_light(None));
    let theirs = PreferencesWriter::new(path.clone());
    saved(theirs.set_sidebar(None));
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(!text.contains("\nlight ="), "{text}");
    assert!(!text.contains("\nsidebar ="), "{text}");

    // Each key is read alone.
    for (light, sidebar, expected) in [
        (
            "\"day\"",
            "\"open\"",
            (Some(LightPref::Day), Some(SidebarPref::Open)),
        ),
        ("\"night\"", "true", (Some(LightPref::Night), None)),
        ("\"noon\"", "\"open\"", (None, Some(SidebarPref::Open))),
        ("1170", "\"half\"", (None, None)),
    ] {
        let text = format!("language = \"fr\"\nlight = {light}\nsidebar = {sidebar}\n");
        std::fs::write(&path, &text).expect("write");
        let loaded = settings::load_preferences(&path);
        assert_eq!((loaded.light, loaded.sidebar), expected, "{text}");
        assert_eq!(loaded.language, Locale::Fr, "{text}");
    }
}

/// The notifications of the new problems are off until the user turns them on; the file
/// holds the switch only then, and a value that is not one never costs the other keys.
#[test]
fn the_notifications_are_off_until_they_are_turned_on() {
    let dir = scratch("preferences-notifications");
    let path = dir.join("preferences.toml");
    assert!(!settings::load_preferences(&path).notifications);

    std::fs::write(&path, "language = \"fr\"\n").expect("write");
    let writer = PreferencesWriter::new(path.clone());
    let turn = |on: bool| {
        writer
            .set_notifications(on)
            .expect("a write")
            .join()
            .expect("the writer thread");
        assert_eq!(writer.current().notifications, on);
        std::fs::read_to_string(&path).expect("read back")
    };
    let text = turn(true);
    assert!(text.contains("\nnotifications = true\n"), "{text}");
    let loaded = settings::load_preferences(&path);
    assert!(loaded.notifications);
    assert_eq!(loaded.language, Locale::Fr);
    let text = turn(false);
    assert!(!text.contains("\nnotifications ="), "{text}");
    assert!(!settings::load_preferences(&path).notifications);

    for (value, expected) in [
        ("true", true),
        ("false", false),
        ("\"yes\"", false),
        ("1", false),
    ] {
        let text = format!("language = \"fr\"\nnotifications = {value}\n");
        std::fs::write(&path, &text).expect("write");
        let loaded = settings::load_preferences(&path);
        assert_eq!(loaded.notifications, expected, "{text}");
        assert_eq!(loaded.language, Locale::Fr, "{text}");
    }
}

/// The image of the debug containers is the one a debug shell started with last; the file holds
/// it only when it is not the usual one, and a value that names no image is ignored.
#[test]
fn the_last_image_of_a_debug_container_is_kept() {
    let dir = scratch("preferences-debug-image");
    let path = dir.join("preferences.toml");
    let writer = PreferencesWriter::new(path.clone());
    assert_eq!(writer.current().debug_image(), "busybox:1.36");
    let keep = |image: &str| {
        if let Some(write) = writer.set_debug_image(image) {
            write.join().expect("the writer thread");
        }
        assert_eq!(writer.current().debug_image(), image);
        std::fs::read_to_string(&path).unwrap_or_default()
    };
    let text = keep("registry.example.com:5000/ops/netshoot:v0.13");
    assert!(
        text.contains("\ndebug_image = \"registry.example.com:5000/ops/netshoot:v0.13\"\n"),
        "{text}"
    );
    let loaded = settings::load_preferences(&path);
    assert_eq!(
        loaded.debug_image(),
        "registry.example.com:5000/ops/netshoot:v0.13"
    );
    let text = keep("busybox:1.36");
    assert!(!text.contains("\ndebug_image ="), "{text}");

    for value in ["\"busybox --privileged\"", "\"\"", "3"] {
        let text = format!("language = \"fr\"\ndebug_image = {value}\n");
        std::fs::write(&path, &text).expect("write");
        let loaded = settings::load_preferences(&path);
        assert_eq!(loaded.debug_image(), "busybox:1.36", "{text}");
        assert_eq!(loaded.language, Locale::Fr, "{text}");
    }
}

/// The groups hidden on the page "Compare" round-trip by name; the file has none while every
/// group shows, and a name the app does not know leaves the others.
#[test]
fn the_groups_hidden_in_a_comparison_are_kept() {
    let dir = scratch("preferences-compare");
    let path = dir.join("preferences.toml");
    let writer = PreferencesWriter::new(path.clone());
    let keep = |groups: &[CompareGroup]| {
        let groups = groups.iter().copied().collect();
        if let Some(write) = writer.set_compare_hidden(&groups) {
            write.join().expect("the writer thread");
        }
        assert_eq!(settings::load_preferences(&path).compare_hidden, groups);
        std::fs::read_to_string(&path).unwrap_or_default()
    };
    let text = keep(&[CompareGroup::Resources, CompareGroup::Replicas]);
    assert!(
        text.contains("\ncompare_hidden = [\"replicas\", \"resources\"]\n"),
        "{text}"
    );
    assert!(!keep(&[]).contains("\ncompare_hidden ="));

    let text = "language = \"fr\"\ncompare_hidden = [\"colour\", 3, \"volumes\"]\n";
    std::fs::write(&path, text).expect("write");
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.compare_hidden, [CompareGroup::Volumes].into());
    assert_eq!(loaded.language, Locale::Fr);
}

/// `clusters` holds the contexts of the page "All my clusters" in their order; a value that is
/// not a name is left alone.
#[test]
fn the_clusters_of_the_page_are_kept_in_their_order() {
    let dir = scratch("preferences-clusters");
    let path = dir.join("preferences.toml");
    let writer = PreferencesWriter::new(path.clone());
    let keep = |contexts: &[&str]| {
        let contexts: Vec<String> = contexts.iter().map(ToString::to_string).collect();
        if let Some(write) = writer.set_clusters(&contexts) {
            write.join().expect("the writer thread");
        }
        assert_eq!(settings::load_preferences(&path).clusters, contexts);
        std::fs::read_to_string(&path).unwrap_or_default()
    };
    let text = keep(&["prod \"eu\"", "a"]);
    assert!(text.contains("\nclusters = ["), "{text}");
    // Another window changes something else: the list stays.
    let other = PreferencesWriter::new(path.clone());
    let write = other.set_language(Locale::De).expect("a write");
    write.join().expect("the writer thread");
    assert_eq!(settings::load_preferences(&path).clusters.len(), 2);
    assert!(!keep(&[]).contains("\nclusters ="));

    let text = "language = \"fr\"\nclusters = [\"b\", 3, \"\", \"b\", \"a\"]\n";
    std::fs::write(&path, text).expect("write");
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.clusters, ["b", "a"]);
    assert_eq!(loaded.language, Locale::Fr);
}

/// `[new_version]` is absent until the switch is used, then reads back as written, value by
/// value, and two windows merge it the same way.
#[test]
fn the_new_versions_are_off_and_unwritten_until_they_are_turned_on() {
    let dir = scratch("preferences-new-version");
    let path = dir.join("preferences.toml");
    settings::save_preferences(&path, &language_only(Locale::Fr)).expect("save");
    let written = std::fs::read_to_string(&path).expect("read back");
    assert!(!written.contains("\n[new_version]\n"), "{written}");
    assert!(!settings::load_preferences(&path).new_version.on);

    let version = |text: &str| Version::parse(text).expect("a version");
    let first = PreferencesWriter::new(path.clone());
    let second = PreferencesWriter::new(path.clone());
    let change = |writer: &PreferencesWriter, change: fn(&mut NewVersionPrefs)| {
        writer
            .update(|preferences| change(&mut preferences.new_version))
            .expect("a write")
            .join()
            .expect("the writer thread");
    };
    change(&first, |prefs| {
        prefs.on = true;
        prefs.checked = Some(1_798_141_140_000);
        prefs.latest = Version::parse("0.5.0");
    });
    change(&second, |prefs| {
        prefs.dismissed = Version::parse("0.4.1");
    });
    let written = std::fs::read_to_string(&path).expect("read back");
    assert!(
        written.contains(
            "\n[new_version]\non = true\nchecked = \"2026-12-24T19:39:00Z\"\n\
             latest = \"0.5.0\"\ndismissed = \"0.4.1\"\n"
        ),
        "{written}"
    );
    let expected = NewVersionPrefs {
        on: true,
        checked: Some(1_798_141_140_000),
        latest: Some(version("0.5.0")),
        dismissed: Some(version("0.4.1")),
    };
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.new_version, expected);
    assert_eq!(loaded.language, Locale::Fr);

    // Turned off, the time of the last request stays: a day holds one at most.
    let third = PreferencesWriter::new(path.clone());
    change(&third, |prefs| prefs.on = false);
    let loaded = settings::load_preferences(&path).new_version;
    assert_eq!(
        loaded,
        NewVersionPrefs {
            on: false,
            ..expected
        }
    );

    // A value that is not one is ignored alone.
    for (text, expected) in [
        ("new_version = true\n", NewVersionPrefs::default()),
        (
            "[new_version]\non = \"yes\"\nchecked = 3\nlatest = \"v0.5.0\"\ndismissed = \"0.4.1\"\n",
            NewVersionPrefs {
                dismissed: Some(version("0.4.1")),
                ..NewVersionPrefs::default()
            },
        ),
        (
            "[new_version]\non = true\nchecked = \"yesterday\"\nlatest = 5\n",
            NewVersionPrefs {
                on: true,
                ..NewVersionPrefs::default()
            },
        ),
    ] {
        std::fs::write(&path, format!("language = \"fr\"\n{text}")).expect("write");
        let loaded = settings::load_preferences(&path);
        assert_eq!(loaded.new_version, expected, "{text}");
        assert_eq!(loaded.language, Locale::Fr, "{text}");
    }
}

/// A file of an app of before, with an hour: its light holds, everything else too, and the
/// next save of anything writes the light in place of the hour.
#[test]
fn a_file_with_an_hour_gives_its_light_and_loses_the_hour_at_the_next_save() {
    let dir = scratch("preferences-hour");
    let path = dir.join("preferences.toml");
    let before = "# light_minutes: the fixed light of the room, in minutes of the day, 0 to 1439\n\
                  language = \"fr\"\n\
                  last_context = \"prod-eu-west\"\n\
                  light_minutes = 1170\n\
                  sidebar = \"open\"\n\n\
                  [namespaces]\n\
                  prod-eu-west = [\"payments\"]\n";
    std::fs::write(&path, before).expect("write");
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.light, Some(LightPref::Night));
    let writer = PreferencesWriter::new(path.clone());
    writer
        .set_sidebar(Some(SidebarPref::Folded))
        .expect("a write")
        .join()
        .expect("the writer thread");
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(!text.contains("light_minutes"), "{text}");
    assert!(text.contains("\nlight = \"night\"\n"), "{text}");
    let expected = Preferences {
        sidebar: Some(SidebarPref::Folded),
        ..loaded
    };
    assert_eq!(settings::load_preferences(&path), expected);
    // Back to the clock: neither key stays.
    writer
        .set_light(None)
        .expect("a write")
        .join()
        .expect("the writer thread");
    assert_eq!(settings::load_preferences(&path).light, None);
}

#[test]
fn preferences_that_cannot_be_written_are_an_error() {
    let dir = scratch("preferences-unwritable");
    // The folder of the file is a regular file: neither it nor the file can be created.
    let blocker = dir.join("config");
    std::fs::write(&blocker, "not a folder").expect("write blocker");
    let path = blocker.join("preferences.toml");
    let preferences = language_only(Locale::Fr);
    assert!(settings::save_preferences(&path, &preferences).is_err());
    // A folder in place of the file: the rename fails, nothing is left behind.
    let taken = dir.join("taken.toml");
    std::fs::create_dir_all(&taken).expect("folder");
    assert!(settings::save_preferences(&taken, &preferences).is_err());
    assert!(taken.is_dir());
    assert!(!dir.join("taken.toml.tmp").exists());
    assert_eq!(settings::load_preferences(&path), Preferences::default());
}

#[test]
fn the_writer_saves_off_the_thread_and_the_last_value_wins() {
    let dir = scratch("preferences-writer");
    let path = dir.join("config").join("preferences.toml");
    let writer = PreferencesWriter::new(path.clone());
    assert_eq!(writer.path(), path);
    let threads: Vec<_> = [Locale::De, Locale::Es, Locale::Pt]
        .into_iter()
        .filter_map(|language| writer.save(language_only(language)))
        .collect();
    assert_eq!(threads.len(), 3);
    for thread in threads {
        thread.join().expect("the writer thread");
    }
    assert_eq!(settings::load_preferences(&path).language, Locale::Pt);
    // A failed write is logged only: no panic, the file stays as it was.
    let blocked = dir.join("blocked");
    std::fs::write(&blocked, "a file").expect("write");
    let failing = PreferencesWriter::new(blocked.join("preferences.toml"));
    if let Some(thread) = failing.save(language_only(Locale::Fr)) {
        thread.join().expect("no panic");
    }
    assert_eq!(std::fs::read_to_string(&blocked).expect("read"), "a file");
}

/// Context names that try to break out of their TOML string or key.
const HOSTILE_NAMES: [&str; 14] = [
    "plain",
    "prod\" \nlanguage = \"de\"\n",
    "x\"]\n[assistant]\nbase_url = \"http://evil.example\"\n[",
    "x = 1\nlast_context = \"evil\"",
    "]]\n[[assistant]]",
    "line\nbreak\r\ncarriage",
    "tab\tand\\backslash\\\"",
    "'single' quotes and \"double\"",
    "# not a comment",
    "unicode-é-你好-🚀-\u{200b}",
    "control-\u{1}-\u{7f}-\u{0}",
    "arn:aws:eks:eu-west-1:123456789012:cluster/prod-eu",
    "a.b.c = d",
    "=",
];

/// A context name is a value of `last_context` only: whatever it holds, it round trips
/// whole, through `save_preferences` and through a writer, and never adds or changes
/// another key.
#[test]
fn hostile_context_names_round_trip_and_never_change_another_key() {
    let dir = scratch("preferences-hostile");
    let path = dir.join("preferences.toml");
    let start = Preferences {
        language: Locale::Fr,
        plugin_folders: vec![PathBuf::from("/Users/me/tools/bin")],
        assistant: witness_assistant(),
        ..Preferences::default()
    };
    let with_name = |name: &str| Preferences {
        last_context: Some(name.to_string()),
        ..start.clone()
    };
    let check = |text: &str, name: &str| {
        // The file holds exactly the keys written: a name never adds or changes one.
        let table: toml::Table = toml::from_str(text).expect("valid TOML");
        let mut keys: Vec<&str> = table.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["assistant", "language", "last_context", "plugin_folders"],
            "{text}"
        );
        assert_eq!(table["language"].as_str(), Some("fr"), "{text}");
        assert_eq!(table["last_context"].as_str(), Some(name), "{text}");
        assert_eq!(
            table["plugin_folders"].as_array().map(Vec::len),
            Some(1),
            "{text}"
        );
        let assistant = table["assistant"].as_table().expect("a table");
        assert_eq!(assistant.len(), 3, "{text}");
        assert_eq!(
            assistant["base_url"].as_str(),
            Some("https://llm.example.internal/v1"),
            "{text}"
        );
    };
    for name in HOSTILE_NAMES {
        let preferences = with_name(name);
        settings::save_preferences(&path, &preferences).expect("save");
        let text = std::fs::read_to_string(&path).expect("read back");
        assert_eq!(
            settings::load_preferences(&path),
            preferences,
            "{name:?}\n{text}"
        );
        check(&text, name);
    }
    // Through a writer, as a host records the context it opens: only `last_context`
    // changes, every other key stays.
    settings::save_preferences(&path, &start).expect("save");
    let writer = PreferencesWriter::new(path.clone());
    for name in HOSTILE_NAMES {
        writer
            .set_last_context(name)
            .expect("a write")
            .join()
            .expect("the writer thread");
        let text = std::fs::read_to_string(&path).expect("read back");
        assert_eq!(
            settings::load_preferences(&path),
            with_name(name),
            "{name:?}\n{text}"
        );
        check(&text, name);
    }
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(text.starts_with("# Preferences of Kubetaro"), "{text}");
}

/// The namespaces picked for every list, per context: they round trip through the file
/// (a hostile context name stays one key), a writer changes only the context it is
/// given and keeps what another window wrote for the others, every namespace removes
/// the entry, and an entry that is not a namespace name is skipped at load.
#[test]
fn namespaces_per_context_round_trip_and_merge_context_by_context() {
    use std::collections::{BTreeMap, BTreeSet};
    let dir = scratch("preferences-namespaces");
    let path = dir.join("preferences.toml");
    let picked = |names: &[&str]| -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    };
    let hostile = "ctx \"x\" = ]\n[language]";
    let preferences = Preferences {
        language: Locale::Fr,
        namespaces: BTreeMap::from([
            ("prod-eu-west".to_string(), picked(&["web", "payments"])),
            (hostile.to_string(), picked(&["a"])),
        ]),
        ..Preferences::default()
    };
    settings::save_preferences(&path, &preferences).expect("save");
    assert_eq!(settings::load_preferences(&path), preferences);
    let text = std::fs::read_to_string(&path).expect("read back");
    let table: toml::Table = toml::from_str(&text).expect("valid TOML");
    let mut keys: Vec<&str> = table.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["language", "namespaces"], "{text}");

    // Two windows: each writes the context it changed, the other's stays.
    let mine = PreferencesWriter::new(path.clone());
    assert_eq!(
        mine.namespaces("prod-eu-west"),
        picked(&["payments", "web"])
    );
    assert!(mine.namespaces("unknown").is_empty());
    let theirs = PreferencesWriter::new(path.clone());
    theirs
        .set_namespaces("dev", &picked(&["x"]))
        .expect("a write")
        .join()
        .expect("the writer thread");
    mine.set_namespaces("staging", &picked(&["api"]))
        .expect("a write")
        .join()
        .expect("the writer thread");
    assert!(
        mine.set_namespaces("staging", &picked(&["api"])).is_none(),
        "unchanged: nothing written"
    );
    // Every namespace again: the entry goes away.
    mine.set_namespaces("prod-eu-west", &BTreeSet::new())
        .expect("a write")
        .join()
        .expect("the writer thread");
    let loaded = settings::load_preferences(&path);
    let contexts: Vec<&str> = loaded.namespaces.keys().map(String::as_str).collect();
    assert_eq!(contexts, ["ctx \"x\" = ]\n[language]", "dev", "staging"]);
    assert_eq!(loaded.language, Locale::Fr, "another key stays");
    assert!(!dir.join("settings.toml").exists(), "never settings.toml");

    // A hand edit: what is not a namespace name is skipped, an empty list is no entry.
    std::fs::write(
        &path,
        "[namespaces]\nprod = [\"web\", \"Bad Name\", 3, \"-x\"]\nempty = []\nflat = \"web\"\n",
    )
    .expect("write");
    assert_eq!(
        settings::load_preferences(&path).namespaces,
        BTreeMap::from([("prod".to_string(), picked(&["web"]))])
    );
}

/// The Prometheus of each context: written as people write a Service, merged context by
/// context, gone with its entry. What is not a Service and its port is skipped at load.
#[test]
fn the_prometheus_of_a_context_round_trips_and_merges_context_by_context() {
    use kd_api::usage_history::PrometheusTarget;
    let dir = scratch("preferences-prometheus");
    let path = dir.join("preferences.toml");
    let target = |text: &str| PrometheusTarget::parse(text).expect("a Service and its port");
    let operated = target("monitoring/prometheus-operated:9090");
    let vm = target("vm/vmselect:8481/select/0/prometheus");
    let join = |write: Option<std::thread::JoinHandle<()>>| {
        write.expect("a write").join().expect("the writer thread");
    };

    let mine = PreferencesWriter::new(path.clone());
    let theirs = PreferencesWriter::new(path.clone());
    assert_eq!(
        mine.prometheus("prod"),
        None,
        "none until the user picks one"
    );
    join(mine.set_prometheus("prod", Some(&operated)));
    join(theirs.set_prometheus("a \"b\" = ]", Some(&vm)));
    assert!(mine.set_prometheus("prod", Some(&operated)).is_none());
    assert!(mine.set_prometheus("", Some(&operated)).is_none());
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(
        text.contains("prod = \"monitoring/prometheus-operated:9090\"\n"),
        "{text}"
    );
    let loaded = settings::load_preferences(&path).prometheus;
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded.get("prod"), Some(&operated));
    assert_eq!(loaded.get("a \"b\" = ]"), Some(&vm));
    assert!(!dir.join("settings.toml").exists(), "never settings.toml");

    join(mine.set_prometheus("prod", None));
    assert_eq!(mine.prometheus("prod"), None);
    let loaded = settings::load_preferences(&path).prometheus;
    assert_eq!(loaded.into_values().collect::<Vec<_>>(), [vm]);

    std::fs::write(
        &path,
        "language = \"fr\"\n[prometheus]\nprod = \"monitoring/p:9090\"\nurl = \"http://p:9090\"\n\
         climbs = \"a/b:1/../../secrets\"\nnumber = 3\n",
    )
    .expect("write");
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::Fr);
    assert_eq!(
        loaded.prometheus.into_iter().collect::<Vec<_>>(),
        [("prod".to_string(), target("monitoring/p:9090"))]
    );
}

/// Older versions wrote context labels in an `[environments]` table. Such a file still
/// loads (the table is ignored, every other key is kept), and the next write leaves the
/// table out.
#[test]
fn an_old_environments_table_is_ignored_and_dropped_at_the_next_write() {
    let dir = scratch("preferences-old-environments");
    let path = dir.join("preferences.toml");
    let old = "\
# Preferences of Kubetaro, written by the app (settings.toml is the file
# to edit by hand).
# [environments]: labels set by hand per context name, \"prod\", \"staging\",
# \"dev\", \"local\" or \"none\" (labels only: every context is production).
language = \"fr\"
last_context = \"prod-eu-west\"
kubeconfig_files = [\"/Users/me/work/kwok-lab.yaml\"]
plugin_folders = [\"/Users/me/tools/bin\"]

[environments]
staging-eu = \"prod\"
\"arn:aws:eks:eu-west-1:123456789012:cluster/payments\" = \"none\"

[assistant]
base_url = \"https://llm.example.internal/v1\"
model = \"deepseek-chat\"
key_saved = true
";
    std::fs::write(&path, old).expect("write preferences");
    let expected = Preferences {
        language: Locale::Fr,
        last_context: Some("prod-eu-west".to_string()),
        kubeconfig_files: vec![PathBuf::from("/Users/me/work/kwok-lab.yaml")],
        plugin_folders: vec![PathBuf::from("/Users/me/tools/bin")],
        assistant: witness_assistant(),
        ..Preferences::default()
    };
    assert_eq!(settings::load_preferences(&path), expected);
    // The next write (any change) leaves the table, and its header line, out.
    let writer = PreferencesWriter::new(path.clone());
    assert_eq!(writer.current(), expected);
    writer
        .set_language(Locale::De)
        .expect("a write")
        .join()
        .expect("the writer thread");
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(!text.contains("environments"), "{text}");
    assert!(!text.contains("staging-eu"), "{text}");
    let table: toml::Table = toml::from_str(&text).expect("valid TOML");
    let mut keys: Vec<&str> = table.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "assistant",
            "kubeconfig_files",
            "language",
            "last_context",
            "plugin_folders"
        ],
        "{text}"
    );
    assert_eq!(
        settings::load_preferences(&path),
        Preferences {
            language: Locale::De,
            ..expected
        }
    );
    // A value of another shape under that name is ignored the same way.
    std::fs::write(&path, "language = \"es\"\nenvironments = \"prod\"\n").expect("write");
    assert_eq!(settings::load_preferences(&path), language_only(Locale::Es));
}

#[test]
fn the_written_file_reads_as_documented() {
    let dir = scratch("preferences-format");
    let path = dir.join("preferences.toml");
    let preferences = Preferences {
        language: Locale::Fr,
        last_context: Some("prod-eu-west".to_string()),
        kubeconfig_files: vec![
            PathBuf::from("/Users/me/work/kwok-lab.yaml"),
            PathBuf::from("/Users/me/Downloads/old-staging.yaml"),
        ],
        plugin_folders: vec![PathBuf::from("/Users/me/tools/bin")],
        ..Preferences::default()
    };
    settings::save_preferences(&path, &preferences).expect("save");
    let text = std::fs::read_to_string(&path).expect("read back");
    assert_eq!(settings::load_preferences(&path), preferences);
    // The header says what each key holds (fixed text).
    assert!(
        text.contains(
            "# kubeconfig_files: files opened with \"Open a kubeconfig file…\", read after the\n# others at each launch (never their current-context).\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "# plugin_folders: folders added with \"Add folder…\" (a plugin not found), searched\n# for exec plugins after the PATH and extra_path (remove one here by hand).\n"
        ),
        "{text}"
    );
    let body: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .collect();
    assert_eq!(
        body,
        [
            "language = \"fr\"",
            "last_context = \"prod-eu-west\"",
            "kubeconfig_files = [\"/Users/me/work/kwok-lab.yaml\", \"/Users/me/Downloads/old-staging.yaml\"]",
            "plugin_folders = [\"/Users/me/tools/bin\"]",
        ],
        "{text}"
    );
    // No last context: only the language.
    settings::save_preferences(&path, &language_only(Locale::En)).expect("save");
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(!text.contains("last_context ="), "{text}");
    assert!(!text.contains("kubeconfig_files ="), "{text}");
    assert!(!text.contains("plugin_folders ="), "{text}");
    assert!(!text.lines().any(|line| line == "[assistant]"), "{text}");
}

/// Kubeconfig paths that try to break out of their TOML string or array.
fn hostile_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = [
        "/tmp/x\"\nlanguage = \"de\"\n.yaml",
        "/tmp/x\"]\n[assistant]\nbase_url = \"http://evil.example\"\n[.yaml",
        "/tmp/line\nbreak\r\n.yaml",
        "/tmp/tab\tand\\back\\\"slash.yaml",
        "/tmp/# not a comment",
        "/tmp/a.b.c = d",
        "/tmp/]]\n[[x]]",
        "/tmp/unicode-é-你好-🚀-\u{200b}-\u{202e}.yaml",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    // Exactly the longest path the file keeps.
    let mut longest = String::from("/tmp/");
    longest.push_str(&"p".repeat(settings::MAX_SAVED_PATH_BYTES - longest.len()));
    assert_eq!(longest.len(), settings::MAX_SAVED_PATH_BYTES);
    paths.push(PathBuf::from(longest));
    paths
}

#[test]
fn hostile_kubeconfig_paths_round_trip_and_never_change_another_key() {
    let dir = scratch("preferences-hostile-paths");
    let path = dir.join("preferences.toml");
    let check = |preferences: &Preferences| {
        settings::save_preferences(&path, preferences).expect("save");
        let text = std::fs::read_to_string(&path).expect("read back");
        assert_eq!(&settings::load_preferences(&path), preferences, "{text}");
        let table: toml::Table = toml::from_str(&text).expect("valid TOML");
        let mut keys: Vec<&str> = table.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["assistant", "kubeconfig_files", "language", "last_context"],
            "{text}"
        );
        assert_eq!(table["language"].as_str(), Some("fr"), "{text}");
        assert_eq!(
            table["last_context"].as_str(),
            Some("prod-eu-west"),
            "{text}"
        );
        let assistant = table["assistant"].as_table().expect("a table");
        assert_eq!(assistant.len(), 3, "{text}");
        assert_eq!(assistant["model"].as_str(), Some("deepseek-chat"), "{text}");
        let files = table["kubeconfig_files"].as_array().expect("an array");
        assert_eq!(files.len(), preferences.kubeconfig_files.len(), "{text}");
    };
    let base = || Preferences {
        language: Locale::Fr,
        last_context: Some("prod-eu-west".to_string()),
        assistant: witness_assistant(),
        ..Preferences::default()
    };
    for hostile in hostile_paths() {
        let mut preferences = base();
        preferences.kubeconfig_files = vec![
            PathBuf::from("/Users/me/work/kwok-lab.yaml"),
            hostile.clone(),
        ];
        check(&preferences);
        assert!(settings::can_remember(&hostile), "{hostile:?}");
    }
    // Every hostile path at once.
    let mut preferences = base();
    preferences.kubeconfig_files = hostile_paths();
    check(&preferences);
}

/// A path the file cannot keep (one byte too long, relative, empty, with a NUL byte,
/// not UTF-8) is never written: `save_preferences` leaves it out, the other paths and
/// keys stay.
#[test]
fn kubeconfig_paths_the_file_cannot_keep_are_never_written() {
    let dir = scratch("preferences-unkept-paths");
    let path = dir.join("preferences.toml");
    let mut too_long = String::from("/tmp/");
    too_long.push_str(&"p".repeat(settings::MAX_SAVED_PATH_BYTES + 1 - too_long.len()));
    let mut unkept = vec![
        PathBuf::from(too_long),
        PathBuf::from("relative/kubeconfig.yaml"),
        PathBuf::new(),
        // A command line cannot carry it (the relaunch's `--added-kubeconfig`).
        PathBuf::from("/tmp/a\0b.yaml"),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        unkept.push(PathBuf::from(std::ffi::OsStr::from_bytes(
            b"/tmp/not-utf8-\xff\xfe.yaml",
        )));
    }
    let kept = PathBuf::from("/Users/me/work/kwok-lab.yaml");
    for path_out in &unkept {
        assert!(!settings::can_remember(path_out), "{path_out:?}");
        let preferences = Preferences {
            language: Locale::De,
            kubeconfig_files: vec![path_out.clone(), kept.clone()],
            ..Preferences::default()
        };
        settings::save_preferences(&path, &preferences).expect("save");
        let loaded = settings::load_preferences(&path);
        assert_eq!(loaded.language, Locale::De);
        assert_eq!(loaded.kubeconfig_files, std::slice::from_ref(&kept));
    }
    // Alone: no key at all.
    let preferences = Preferences {
        kubeconfig_files: unkept.clone(),
        ..Preferences::default()
    };
    settings::save_preferences(&path, &preferences).expect("save");
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(!text.contains("kubeconfig_files ="), "{text}");
    // The writer refuses them: nothing to write.
    let writer = PreferencesWriter::new(dir.join("writer.toml"));
    for path_out in &unkept {
        assert!(writer.remember_kubeconfig_file(path_out).is_none());
    }
    assert!(writer.current().kubeconfig_files.is_empty());
    assert!(!dir.join("writer.toml").exists());
}

/// Each entry of `kubeconfig_files` is read on its own: a bad one is skipped, the others
/// and the other keys are kept; after 20, the rest is skipped.
#[test]
fn bad_kubeconfig_file_entries_are_ignored_one_by_one() {
    let dir = scratch("preferences-tolerant-paths");
    let path = dir.join("preferences.toml");
    let write = |text: &str| std::fs::write(&path, text).expect("write preferences");
    let others = "language = \"de\"\nlast_context = \"prod-eu\"\n";
    let tail = "[assistant]\nmodel = \"deepseek-chat\"\n";
    let load = |files: &str| {
        write(&format!("{others}kubeconfig_files = {files}\n{tail}"));
        let loaded = settings::load_preferences(&path);
        assert_eq!(loaded.language, Locale::De, "{files}");
        assert_eq!(loaded.last_context.as_deref(), Some("prod-eu"), "{files}");
        assert_eq!(
            loaded.assistant.model.as_deref(),
            Some("deepseek-chat"),
            "{files}"
        );
        loaded.kubeconfig_files
    };
    let a = PathBuf::from("/kube/a.yaml");
    let b = PathBuf::from("/kube/b.yaml");
    // Not an array.
    assert!(load("\"/kube/a.yaml\"").is_empty());
    assert!(load("{ a = \"/kube/a.yaml\" }").is_empty());
    // Entries that are not strings, relative, empty, too long, repeated.
    assert_eq!(
        load("[3, \"/kube/a.yaml\", true]"),
        std::slice::from_ref(&a)
    );
    assert_eq!(
        load("[[\"/kube/x\"], \"/kube/a.yaml\"]"),
        std::slice::from_ref(&a)
    );
    assert_eq!(
        load("[\"kube/rel.yaml\", \"/kube/a.yaml\"]"),
        std::slice::from_ref(&a)
    );
    assert_eq!(
        load("[\"\", \"/kube/a.yaml\", \"/kube/b.yaml\"]"),
        [a.clone(), b.clone()]
    );
    // A NUL byte (TOML's `\u0000`, a hand edit): skipped, never handed to a relaunch.
    assert_eq!(
        load("[\"/tmp/a\\u0000b.yaml\", \"/kube/b.yaml\"]"),
        std::slice::from_ref(&b)
    );
    let too_long = format!("/{}", "p".repeat(settings::MAX_SAVED_PATH_BYTES));
    assert_eq!(
        load(&format!("[\"{too_long}\", \"/kube/b.yaml\"]")),
        std::slice::from_ref(&b)
    );
    assert_eq!(
        load("[\"/kube/a.yaml\", \"/kube/b.yaml\", \"/kube/a.yaml\"]"),
        [a.clone(), b.clone()]
    );
    // 25 entries: the first 20 are kept.
    let many: Vec<String> = (0..25)
        .map(|index| format!("\"/kube/{index}.yaml\""))
        .collect();
    let loaded = load(&format!("[{}]", many.join(", ")));
    assert_eq!(loaded.len(), settings::MAX_REMEMBERED_KUBECONFIGS);
    assert_eq!(loaded.first(), Some(&PathBuf::from("/kube/0.yaml")));
    assert_eq!(loaded.last(), Some(&PathBuf::from("/kube/19.yaml")));
    // Whether a file exists is not checked here.
    assert!(!a.exists());
}

/// The writer remembers and forgets files off the thread, the last value wins; a path
/// listed already writes nothing; two writers (two windows) keep both changes.
#[test]
fn the_writer_remembers_and_forgets_kubeconfig_files() {
    let dir = scratch("preferences-kubeconfig-files");
    let path = dir.join("config").join("preferences.toml");
    let join = |thread: Option<std::thread::JoinHandle<()>>| {
        thread.expect("a write").join().expect("the writer thread");
    };
    let a = PathBuf::from("/kube/a.yaml");
    let b = PathBuf::from("/kube/b.yaml");
    let c = PathBuf::from("/kube/c.yaml");
    let writer = PreferencesWriter::new(path.clone());
    join(writer.set_language(Locale::Fr));
    let threads: Vec<_> = [&a, &b, &c]
        .into_iter()
        .filter_map(|file| writer.remember_kubeconfig_file(file))
        .collect();
    assert_eq!(threads.len(), 3);
    for thread in threads {
        thread.join().expect("the writer thread");
    }
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.kubeconfig_files, [a.clone(), b.clone(), c.clone()]);
    assert_eq!(loaded.language, Locale::Fr);
    // Remembering a file never ends the first launch.
    assert_eq!(loaded.last_context, None);
    // Already listed: nothing is written (bytes and time unchanged).
    let before = std::fs::read(&path).expect("read");
    let modified = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok();
    assert!(writer.remember_kubeconfig_file(&b).is_none());
    assert!(
        writer
            .forget_kubeconfig_file(Path::new("/kube/unknown.yaml"))
            .is_none()
    );
    assert_eq!(std::fs::read(&path).expect("read"), before);
    assert_eq!(
        std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok(),
        modified
    );
    join(writer.forget_kubeconfig_file(&b));
    assert_eq!(
        settings::load_preferences(&path).kubeconfig_files,
        [a.clone(), c.clone()]
    );
    // Opened again: at the end of the list.
    join(writer.remember_kubeconfig_file(&b));
    assert_eq!(
        settings::load_preferences(&path).kubeconfig_files,
        [a.clone(), c.clone(), b.clone()]
    );
    // Two windows: one remembers d, the other forgets a; both changes are kept.
    let d = PathBuf::from("/kube/d.yaml");
    let first = PreferencesWriter::new(path.clone());
    let second = PreferencesWriter::new(path.clone());
    join(first.remember_kubeconfig_file(&d));
    join(second.forget_kubeconfig_file(&a));
    assert_eq!(
        settings::load_preferences(&path).kubeconfig_files,
        [c.clone(), b.clone(), d.clone()]
    );
    // And the other way: the second remembers a again, the first forgets c.
    join(second.remember_kubeconfig_file(&a));
    join(first.forget_kubeconfig_file(&c));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.kubeconfig_files, [b.clone(), d.clone(), a.clone()]);
    assert_eq!(loaded.language, Locale::Fr);
    // A language change of a window that never touched the files keeps them.
    let third = PreferencesWriter::with_preferences(path.clone(), Preferences::default());
    join(third.set_language(Locale::Pt));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::Pt);
    assert_eq!(loaded.kubeconfig_files, [b, d, a]);
}

/// Plugin folders ("Add folder…") whose paths try to break out of their TOML string or
/// array round trip whole, and never add or change another key.
#[test]
fn hostile_plugin_folders_round_trip_and_never_change_another_key() {
    let dir = scratch("preferences-hostile-folders");
    let path = dir.join("preferences.toml");
    let check = |preferences: &Preferences| {
        settings::save_preferences(&path, preferences).expect("save");
        let text = std::fs::read_to_string(&path).expect("read back");
        assert_eq!(&settings::load_preferences(&path), preferences, "{text}");
        let table: toml::Table = toml::from_str(&text).expect("valid TOML");
        let mut keys: Vec<&str> = table.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "assistant",
                "kubeconfig_files",
                "language",
                "last_context",
                "plugin_folders"
            ],
            "{text}"
        );
        assert_eq!(table["language"].as_str(), Some("fr"), "{text}");
        assert_eq!(
            table["last_context"].as_str(),
            Some("prod-eu-west"),
            "{text}"
        );
        let assistant = table["assistant"].as_table().expect("a table");
        assert_eq!(assistant.len(), 3, "{text}");
        assert_eq!(assistant["model"].as_str(), Some("deepseek-chat"), "{text}");
        let files = table["kubeconfig_files"].as_array().expect("an array");
        assert_eq!(files.len(), 1, "{text}");
        let folders = table["plugin_folders"].as_array().expect("an array");
        assert_eq!(folders.len(), preferences.plugin_folders.len(), "{text}");
    };
    let base = || Preferences {
        language: Locale::Fr,
        last_context: Some("prod-eu-west".to_string()),
        kubeconfig_files: vec![PathBuf::from("/Users/me/work/kwok-lab.yaml")],
        assistant: witness_assistant(),
        ..Preferences::default()
    };
    for hostile in hostile_paths() {
        let mut preferences = base();
        preferences.plugin_folders = vec![PathBuf::from("/opt/homebrew/bin"), hostile.clone()];
        check(&preferences);
    }
    // Every hostile path at once (the cap is the writer's: the file reads 20 at most).
    let mut preferences = base();
    preferences.plugin_folders = hostile_paths();
    assert!(preferences.plugin_folders.len() <= settings::MAX_PLUGIN_FOLDERS);
    check(&preferences);
}

/// A plugin folder the file cannot keep (one byte too long, relative, empty, with a NUL
/// byte, not UTF-8) is never written, and the writer refuses it.
#[test]
fn plugin_folders_the_file_cannot_keep_are_never_written() {
    let dir = scratch("preferences-unkept-folders");
    let path = dir.join("preferences.toml");
    let mut too_long = String::from("/tmp/");
    too_long.push_str(&"p".repeat(settings::MAX_SAVED_PATH_BYTES + 1 - too_long.len()));
    let mut unkept = vec![
        PathBuf::from(too_long),
        PathBuf::from("relative/bin"),
        PathBuf::new(),
        PathBuf::from("/tmp/a\0b"),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        unkept.push(PathBuf::from(std::ffi::OsStr::from_bytes(
            b"/tmp/not-utf8-\xff\xfe",
        )));
    }
    let kept = PathBuf::from("/Users/me/tools/bin");
    for folder in &unkept {
        let preferences = Preferences {
            language: Locale::De,
            plugin_folders: vec![folder.clone(), kept.clone()],
            ..Preferences::default()
        };
        settings::save_preferences(&path, &preferences).expect("save");
        let loaded = settings::load_preferences(&path);
        assert_eq!(loaded.language, Locale::De);
        assert_eq!(loaded.plugin_folders, std::slice::from_ref(&kept));
    }
    let preferences = Preferences {
        plugin_folders: unkept.clone(),
        ..Preferences::default()
    };
    settings::save_preferences(&path, &preferences).expect("save");
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(!text.contains("plugin_folders ="), "{text}");
    let writer = PreferencesWriter::new(dir.join("writer.toml"));
    for folder in &unkept {
        assert!(writer.remember_plugin_folder(folder).is_none());
    }
    assert!(writer.current().plugin_folders.is_empty());
    assert!(!dir.join("writer.toml").exists());
}

/// Each entry of `plugin_folders` is read on its own: a bad one is skipped, the others
/// and the other keys are kept; after 20, the rest is skipped. Whether a folder exists is
/// not checked here.
#[test]
fn bad_plugin_folder_entries_are_ignored_one_by_one() {
    let dir = scratch("preferences-tolerant-folders");
    let path = dir.join("preferences.toml");
    let write = |text: &str| std::fs::write(&path, text).expect("write preferences");
    let others = "language = \"de\"\nkubeconfig_files = [\"/kube/a.yaml\"]\n";
    let tail = "[assistant]\nmodel = \"deepseek-chat\"\n";
    let load = |folders: &str| {
        write(&format!("{others}plugin_folders = {folders}\n{tail}"));
        let loaded = settings::load_preferences(&path);
        assert_eq!(loaded.language, Locale::De, "{folders}");
        assert_eq!(
            loaded.kubeconfig_files,
            [PathBuf::from("/kube/a.yaml")],
            "{folders}"
        );
        assert_eq!(
            loaded.assistant.model.as_deref(),
            Some("deepseek-chat"),
            "{folders}"
        );
        loaded.plugin_folders
    };
    let a = PathBuf::from("/opt/a/bin");
    let b = PathBuf::from("/opt/b/bin");
    assert!(load("\"/opt/a/bin\"").is_empty());
    assert!(load("{ a = \"/opt/a/bin\" }").is_empty());
    assert_eq!(load("[3, \"/opt/a/bin\", true]"), std::slice::from_ref(&a));
    assert_eq!(
        load("[\"opt/rel\", \"/opt/a/bin\"]"),
        std::slice::from_ref(&a)
    );
    assert_eq!(
        load("[\"\", \"/opt/a/bin\", \"/opt/b/bin\"]"),
        [a.clone(), b.clone()]
    );
    assert_eq!(
        load("[\"/tmp/a\\u0000b\", \"/opt/b/bin\"]"),
        std::slice::from_ref(&b)
    );
    let too_long = format!("/{}", "p".repeat(settings::MAX_SAVED_PATH_BYTES));
    assert_eq!(
        load(&format!("[\"{too_long}\", \"/opt/b/bin\"]")),
        std::slice::from_ref(&b)
    );
    assert_eq!(
        load("[\"/opt/a/bin\", \"/opt/b/bin\", \"/opt/a/bin\"]"),
        [a.clone(), b.clone()]
    );
    let many: Vec<String> = (0..25).map(|index| format!("\"/opt/{index}\"")).collect();
    let loaded = load(&format!("[{}]", many.join(", ")));
    assert_eq!(loaded.len(), settings::MAX_PLUGIN_FOLDERS);
    assert_eq!(loaded.first(), Some(&PathBuf::from("/opt/0")));
    assert_eq!(loaded.last(), Some(&PathBuf::from("/opt/19")));
    assert!(!a.exists());
}

/// The writer remembers plugin folders off the thread, in their order; a folder listed
/// already writes nothing; two writers (two windows) keep both additions; a change of
/// another key keeps them.
#[test]
fn the_writer_remembers_plugin_folders() {
    let dir = scratch("preferences-plugin-folders");
    let path = dir.join("config").join("preferences.toml");
    let join = |thread: Option<std::thread::JoinHandle<()>>| {
        thread.expect("a write").join().expect("the writer thread");
    };
    let a = PathBuf::from("/opt/a/bin");
    let b = PathBuf::from("/opt/b/bin");
    let writer = PreferencesWriter::new(path.clone());
    join(writer.set_language(Locale::Fr));
    join(writer.remember_plugin_folder(&a));
    join(writer.remember_plugin_folder(&b));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.plugin_folders, [a.clone(), b.clone()]);
    assert_eq!(loaded.language, Locale::Fr);
    // Never ends the first launch, never touches the kubeconfig files.
    assert_eq!(loaded.last_context, None);
    assert!(loaded.kubeconfig_files.is_empty());
    // Listed already: nothing is written.
    let before = std::fs::read(&path).expect("read");
    assert!(writer.remember_plugin_folder(&a).is_none());
    assert_eq!(std::fs::read(&path).expect("read"), before);
    // Two windows: each adds its own folder; both stay, in the order written.
    let c = PathBuf::from("/opt/c/bin");
    let d = PathBuf::from("/opt/d/bin");
    let first = PreferencesWriter::new(path.clone());
    let second = PreferencesWriter::new(path.clone());
    join(first.remember_plugin_folder(&c));
    join(second.remember_plugin_folder(&d));
    assert_eq!(
        settings::load_preferences(&path).plugin_folders,
        [a.clone(), b.clone(), c.clone(), d.clone()]
    );
    // A language change of a window that never touched the folders keeps them, and so
    // does a kubeconfig file opened in another.
    let third = PreferencesWriter::with_preferences(path.clone(), Preferences::default());
    join(third.set_language(Locale::Pt));
    join(first.remember_kubeconfig_file(Path::new("/kube/x.yaml")));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::Pt);
    assert_eq!(loaded.plugin_folders, [a, b, c, d]);
    assert_eq!(loaded.kubeconfig_files, [PathBuf::from("/kube/x.yaml")]);
}

#[test]
fn bad_preference_values_are_ignored_one_by_one() {
    let dir = scratch("preferences-tolerant");
    let path = dir.join("preferences.toml");
    let write = |text: &str| std::fs::write(&path, text).expect("write preferences");

    write(
        "language = \"de\"\nlast_context = 3\n[assistant]\nbase_url = 7\n\
         model = \"deepseek-chat\"\nkey_saved = \"yes\"\n",
    );
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::De);
    assert_eq!(loaded.last_context, None);
    assert_eq!(
        loaded.assistant,
        AssistantPrefs {
            model: Some("deepseek-chat".to_string()),
            ..AssistantPrefs::default()
        }
    );

    write("language = \"klingon\"\nlast_context = \"prod-eu\"\nassistant = \"prod\"\n");
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::En);
    assert_eq!(loaded.last_context.as_deref(), Some("prod-eu"));
    assert!(loaded.assistant.is_empty());

    write("last_context = \"\"\n[unknown.nested]\nx = \"prod\"\n");
    assert_eq!(settings::load_preferences(&path), Preferences::default());

    // Not TOML at all: every default.
    write("last_context = \"a\nb\"");
    assert_eq!(settings::load_preferences(&path), Preferences::default());
}

#[test]
fn a_change_of_one_preference_keeps_the_others() {
    let dir = scratch("preferences-partial");
    let path = dir.join("config").join("preferences.toml");
    let mut start = language_only(Locale::Es);
    start.last_context = Some("prod-eu-west".to_string());
    start.plugin_folders = vec![PathBuf::from("/opt/lab/bin")];
    settings::save_preferences(&path, &start).expect("save");

    // The writer starts from the file.
    let writer = PreferencesWriter::new(path.clone());
    assert_eq!(writer.current(), start);
    let join = |thread: Option<std::thread::JoinHandle<()>>| {
        thread.expect("a write").join().expect("the writer thread");
    };
    join(writer.set_language(Locale::De));
    join(writer.set_last_context("staging-eu"));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded, writer.current());
    assert_eq!(loaded.language, Locale::De);
    assert_eq!(loaded.last_context.as_deref(), Some("staging-eu"));
    assert_eq!(loaded.plugin_folders, start.plugin_folders);

    // Nothing changes: nothing is written.
    assert!(writer.set_language(Locale::De).is_none());
    assert!(writer.set_last_context("staging-eu").is_none());
    assert!(writer.set_last_context("").is_none());

    // Clones share the value: a language change from the UI keeps the last context a
    // host recorded through its own clone.
    let host_side = writer.clone();
    join(host_side.set_last_context("kind-lab"));
    join(writer.set_language(Locale::Pt));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::Pt);
    assert_eq!(loaded.last_context.as_deref(), Some("kind-lab"));
    // `with_preferences` reads nothing.
    let given = PreferencesWriter::with_preferences(dir.join("other.toml"), start.clone());
    assert_eq!(given.current(), start);
    assert!(!dir.join("other.toml").exists());
}

/// Two windows, two writers on one file (a second window next to the first one): a
/// change in one never writes back an old value of a key the other changed since.
#[test]
fn two_writers_keep_each_other_s_changes() {
    let dir = scratch("preferences-two-writers");
    let path = dir.join("config").join("preferences.toml");
    let join = |thread: Option<std::thread::JoinHandle<()>>| {
        thread.expect("a write").join().expect("the writer thread");
    };
    settings::save_preferences(&path, &language_only(Locale::Fr)).expect("save");
    // The second window reads the file first, the first one then records its context.
    let second = PreferencesWriter::new(path.clone());
    let first = PreferencesWriter::new(path.clone());
    join(first.set_last_context("prod-eu-west"));
    // The second window changes the language only.
    join(second.set_language(Locale::De));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::De);
    assert_eq!(loaded.last_context.as_deref(), Some("prod-eu-west"));
    // And back: the first window keeps the language of the second when it records
    // another context.
    join(first.set_last_context("staging-eu"));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::De);
    assert_eq!(loaded.last_context.as_deref(), Some("staging-eu"));
    // A file that cannot be read is replaced by the writer's own value.
    std::fs::write(&path, "not toml = [").expect("write");
    join(first.set_language(Locale::Es));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::Es);
    assert_eq!(loaded.last_context.as_deref(), Some("staging-eu"));
}

/// A context name too long for the file (a kubeconfig may hold 16 MiB) holds for the
/// run only: the file keeps every other preference, and the `last_context` it holds,
/// so the first launch stays over. With none saved yet, the next launch is still the
/// first one (the picker).
#[test]
fn a_very_long_context_name_never_costs_the_other_preferences() {
    let dir = scratch("preferences-long-name");
    let path = dir.join("config").join("preferences.toml");
    let writer = PreferencesWriter::new(path.clone());
    let join = |thread: Option<std::thread::JoinHandle<()>>| {
        thread.expect("a write").join().expect("the writer thread");
    };
    let long = "p".repeat(1024 * 1024 + 1);
    // Nothing saved yet: the long name is left out, the first launch is not over.
    join(writer.set_language(Locale::Fr));
    join(writer.set_last_context(&long));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::Fr);
    assert_eq!(loaded.last_context, None);

    join(writer.set_last_context("kind-lab"));
    join(writer.set_last_context(&long));
    // In memory for this run.
    assert_eq!(
        writer.current().last_context.as_deref(),
        Some(long.as_str())
    );
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::Fr);
    // The marker of the first launch stays.
    assert_eq!(loaded.last_context.as_deref(), Some("kind-lab"));
    // Another key changed later keeps it too.
    join(writer.set_language(Locale::De));
    let loaded = settings::load_preferences(&path);
    assert_eq!(loaded.language, Locale::De);
    assert_eq!(loaded.last_context.as_deref(), Some("kind-lab"));
    // A second writer (another window) with the long name keeps it as well.
    let other = PreferencesWriter::new(path.clone());
    join(other.set_last_context(&long));
    assert_eq!(
        settings::load_preferences(&path).last_context.as_deref(),
        Some("kind-lab")
    );
    let limit = "q".repeat(settings::MAX_SAVED_NAME_BYTES);
    join(writer.set_last_context(&limit));
    assert_eq!(
        settings::load_preferences(&path).last_context.as_deref(),
        Some(limit.as_str())
    );
}

#[test]
fn folders_are_created_private_with_a_cache_tag() {
    let home = scratch("home");
    let dirs: AppDirs = app_dirs_for(Platform::Linux, &home, |_| None);
    dirs.create_all().expect("create folders");
    for folder in [&dirs.config, &dirs.data, &dirs.cache, &dirs.logs] {
        assert!(folder.is_dir(), "{}", folder.display());
        assert!(folder.starts_with(&home));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(folder)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "{}", folder.display());
        }
    }
    let tag = std::fs::read_to_string(dirs.cache.join("CACHEDIR.TAG")).expect("cache tag");
    assert!(tag.starts_with("Signature: 8a477f597d28d172789f06886806bc55"));
    // A second call keeps everything.
    dirs.create_all().expect("create folders again");
    assert_eq!(dirs.approvals_file(), dirs.data.join("exec-approvals.toml"));
    assert_eq!(dirs.install_key_file(), dirs.data.join("install.key"));
}
