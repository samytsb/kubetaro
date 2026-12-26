use super::super::tar::build::{archive, entry, file, folder, header, link, same_as};
use super::*;

fn limits(bytes: u64, entries: u64) -> Limits {
    Limits { bytes, entries }
}

/// Saves the archive of `entries` as the folder `data` of a new place.
fn save(entries: &[Vec<u8>]) -> (tempfile::TempDir, Result<CopyDone, FilesEnd>) {
    save_within(entries, Limits::default())
}

fn save_within(
    entries: &[Vec<u8>],
    limits: Limits,
) -> (tempfile::TempDir, Result<CopyDone, FilesEnd>) {
    let place = tempfile::tempdir().expect("a folder");
    let mut saver = Saver::new(place.path(), "data", true, limits).expect("a new folder");
    let bytes = [b"4\n".to_vec(), archive(entries)].concat();
    for piece in bytes.chunks(700) {
        if let Err(end) = saver.write(piece) {
            saver.discard();
            return (place, Err(end));
        }
    }
    let done = saver.finish(false);
    (place, done)
}

fn text(place: &tempfile::TempDir, path: &str) -> String {
    std::fs::read_to_string(place.path().join(path)).expect("a file of the copy")
}

/// Nothing at all is in `place`.
fn is_empty(place: &tempfile::TempDir) -> bool {
    let mut entries = std::fs::read_dir(place.path()).expect("the folder");
    entries.next().is_none()
}

#[test]
fn a_folder_is_saved_with_its_files_for_their_owner_only() {
    let odd = "./sub/a 'b'\n\"c\"";
    let (place, done) = save(&[
        folder("./"),
        file("./-rf", b"one"),
        file(odd, b"two"),
        // An old archive has no entry for the folder above.
        file("./deep/er/x", b"three"),
        entry(b"./pipe", b'6', b"", b""),
    ]);
    let done = done.expect("a copy");
    assert_eq!((done.files, done.left_out.special), (3, 1));
    assert_eq!(done.place, Some(place.path().join("data")));
    assert_eq!(text(&place, "data/-rf"), "one");
    // Windows holds neither the line end nor the quotes.
    let odd = disk_name("a 'b'\n\"c\"", cfg!(windows));
    assert_eq!(text(&place, &format!("data/sub/{odd}")), "two");
    assert_eq!(text(&place, "data/deep/er/x"), "three");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (path, mode) in [("data", 0o700), ("data/deep", 0o700), ("data/-rf", 0o600)] {
            let found = std::fs::metadata(place.path().join(path)).expect("it is there");
            assert_eq!(found.permissions().mode() & 0o7777, mode, "{path}");
        }
    }
}

#[test]
fn an_archive_that_leaves_its_folder_is_refused_whole() {
    let up = |name: &str| file(name, b"mine");
    for hostile in [
        up("../evil"),
        up("./a/../../evil"),
        up("/tmp/kubetaro-evil"),
        up("./.."),
        folder("../evil"),
        link("../evil", "x"),
        same_as("./x", "../../etc/passwd"),
        same_as("./x", "/etc/passwd"),
        // The folder itself, replaced by a link.
        link("./", "/etc"),
        link(".", "/etc"),
    ] {
        let (place, done) = save(&[file("./good", b"ok"), hostile]);
        assert!(done == Err(FilesEnd::Hostile), "{done:?}");
        assert!(is_empty(&place));
    }
    assert!(!Path::new("/tmp/kubetaro-evil").exists());
}

#[cfg(unix)]
#[test]
fn a_link_is_made_only_when_it_stays_in_the_copy() {
    let (place, done) = save(&[
        // What the kubelet lays for a mounted Secret.
        folder("./..2026"),
        file("./..2026/tls.crt", b"cert"),
        link("./..data", "..2026"),
        link("./tls.crt", "..data/tls.crt"),
        folder("./sub"),
        link("./sub/up", "../..data/tls.crt"),
        // Out of the copy, on the way or at the end, or to nothing.
        link("./passwd", "/etc/passwd"),
        link("./above", "../secret"),
        link("./round", "sub/../../data/..2026"),
        link("./gone", "missing"),
        link("./turn", "turn"),
        link("./through", "above/x"),
    ]);
    let done = done.expect("a copy");
    assert_eq!((done.files, done.left_out.links), (1, 6));
    assert_eq!(text(&place, "data/tls.crt"), "cert");
    assert_eq!(text(&place, "data/sub/up"), "cert");
    for left_out in ["passwd", "above", "round", "gone", "turn", "through"] {
        let path = place.path().join("data").join(left_out);
        assert!(path.symlink_metadata().is_err(), "{left_out}");
    }
}

#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link() {
    let outside = tempfile::tempdir().expect("a folder");
    let target = outside.path().display().to_string();
    // The attack: a link to a folder outside, then a file "in" it, in both orders.
    for entries in [
        [link("./a", &target), file("./a/evil", b"mine")],
        [file("./a/evil", b"mine"), link("./a", &target)],
    ] {
        let (place, done) = save(&entries);
        assert_eq!(done.expect("a copy").left_out.links, 1);
        assert_eq!(text(&place, "data/a/evil"), "mine");
        let inside = place.path().join("data/a").symlink_metadata();
        assert!(inside.expect("the folder").is_dir());
        assert!(is_empty(&outside));
    }
}

#[cfg(unix)]
#[test]
fn a_disk_that_joins_two_names_leads_no_link_outside() {
    // `B` is a link that ends deep, and `b` a folder at the top. Where the two are one name,
    // `a` goes through the folder, and up out of the copy.
    let (place, done) = save(&[
        folder("./b"),
        folder("./deep/er"),
        file("./y", b"mine"),
        link("./B", "deep/er"),
        link("./a", "B/../../y"),
    ]);
    done.expect("a copy");
    let link = place.path().join("data/a");
    if let Ok(end) = link.canonicalize() {
        let root = place.path().canonicalize().expect("the place");
        assert!(end.starts_with(root.join("data")));
    } else {
        assert!(link.symlink_metadata().is_err());
    }
}

#[test]
fn another_name_of_a_file_holds_the_same_bytes() {
    let (place, done) = save(&[
        file("./a", b"one"),
        same_as("./sub/b", "./a"),
        same_as("./c", "./missing"),
    ]);
    let done = done.expect("a copy");
    assert_eq!((done.files, done.left_out.links), (2, 1));
    assert_eq!(text(&place, "data/sub/b"), "one");
}

#[test]
fn nothing_that_is_there_is_replaced() {
    // In the archive: the first one stays.
    let (place, done) = save(&[
        file("./a", b"first"),
        file("./a", b"second"),
        file("./a/b", b"under a file"),
        file(&format!("./{}", "x".repeat(300)), b"too long"),
    ]);
    let done = done.expect("a copy");
    assert_eq!((done.files, done.left_out.names), (1, 3));
    assert_eq!(text(&place, "data/a"), "first");

    // On the disk: the copy takes another name.
    for (name, folder, taken) in [
        ("app.log", false, "app-2.log"),
        (".env", false, ".env-2"),
        ("conf.d", true, "conf.d-2"),
    ] {
        let place = tempfile::tempdir().expect("a folder");
        for name in [name, &with_suffix(name, folder, 1)] {
            std::fs::write(place.path().join(name), "mine").expect("a file");
        }
        let mut saver =
            Saver::new(place.path(), name, folder, Limits::default()).expect("a free name");
        // Not whole yet: its name says so, and the one it will have is free.
        let part = place.path().join(format!("{name}.part"));
        assert!(part.exists() && !place.path().join(taken).exists());
        let content = if folder {
            archive(&[file("./a", b"new")])
        } else {
            b"new".to_vec()
        };
        saver
            .write(&[b"3\n".to_vec(), content].concat())
            .expect("the content");
        let done = saver.finish(false).expect("a copy");
        assert_eq!(done.place, Some(place.path().join(taken)));
        assert!(!part.exists());
        let new = if folder { "conf.d-2/a" } else { taken };
        assert_eq!(text(&place, new), "new");
        assert_eq!(text(&place, name), "mine");
    }
}

#[test]
fn the_limits_hold_whatever_the_archive_says() {
    let (place, done) = save_within(&[file("./a", &[1; 4_000])], limits(3_000, 10));
    assert!(done == Err(FilesEnd::TooLarge));
    assert!(is_empty(&place));
    let many: Vec<Vec<u8>> = (0..5).map(|at| folder(&format!("./{at}"))).collect();
    let (place, done) = save_within(&many, limits(1 << 20, 4));
    assert!(done == Err(FilesEnd::TooMany));
    assert!(is_empty(&place));
    // A size that would never come.
    let (_place, done) = save(&[header(b"./a", b'0', b"", 0o77_777_777_777)]);
    assert!(done == Err(FilesEnd::TooLarge));
}

#[test]
fn a_file_is_whole_or_is_not_kept() {
    let copy = |written: &[u8]| {
        let place = tempfile::tempdir().expect("a folder");
        let mut saver =
            Saver::new(place.path(), "app.log", false, limits(100, 1)).expect("a new file");
        let done = match saver.write(written) {
            Ok(()) => saver.finish(false),
            Err(end) => {
                saver.discard();
                Err(end)
            }
        };
        (place, done)
    };
    let (place, done) = copy(b"5\nhe\nlo");
    assert_eq!(done.expect("a copy").files, 1);
    assert_eq!(text(&place, "app.log"), "he\nlo");
    // A log that grew while it was read.
    let (place, done) = copy(b"3\nhello");
    assert!(done.is_ok());
    assert_eq!(text(&place, "app.log"), "hello");
    for (written, end) in [
        (&b"9\nhello"[..], FilesEnd::Incomplete),
        (b"5", FilesEnd::Incomplete),
        (b"cat: no\n", FilesEnd::Unreadable),
        (b"101\n", FilesEnd::TooLarge),
        (&[b'7'; 100], FilesEnd::Unreadable),
    ] {
        let (place, done) = copy(written);
        assert!(done == Err(end), "{done:?}");
        assert!(is_empty(&place));
    }
}

#[test]
fn an_archive_cut_short_is_not_kept() {
    let place = tempfile::tempdir().expect("a folder");
    let mut saver = Saver::new(place.path(), "data", true, Limits::default()).expect("a folder");
    let bytes = [b"\n".to_vec(), archive(&[file("./a", b"one")])].concat();
    // `du` did not answer in time: the size is not known, and the copy goes on.
    saver.write(&bytes[..1_025]).expect("the first file");
    assert_eq!(saver.total(), None);
    assert!(saver.finish(false) == Err(FilesEnd::Incomplete));
    assert!(is_empty(&place));
}

/// The name is taken before the copy moves to it: it goes too when the copy cannot.
#[test]
fn a_copy_that_cannot_take_its_name_leaves_nothing_under_it() {
    for (folder, whole) in [
        (false, b"3\none".to_vec()),
        (
            true,
            [b"4\n".to_vec(), archive(&[file("./a", b"one")])].concat(),
        ),
    ] {
        let place = tempfile::tempdir().expect("a folder");
        let mut saver =
            Saver::new(place.path(), "data", folder, Limits::default()).expect("a new copy");
        saver.write(&whole).expect("the content");
        // What was written is gone: nothing can move to the name.
        remove(&saver.path, folder);
        let done = saver.finish(false);
        assert!(matches!(done, Err(FilesEnd::Disk { .. })), "{done:?}");
        assert!(is_empty(&place), "folder: {folder}");
    }
}

#[test]
fn a_name_is_changed_only_where_this_computer_would_read_it() {
    assert_eq!(disk_name("a:b\\..\\c", false), "a:b\\..\\c");
    for (name, on_windows) in [
        ("a:b", "a_b"),
        ("..\\evil", ".._evil"),
        ("CON", "_CON"),
        ("nul.txt", "_nul.txt"),
        ("COM1", "_COM1"),
        ("end.", "end_"),
        ("plain.log", "plain.log"),
    ] {
        assert_eq!(disk_name(name, true), on_windows);
    }
    assert_eq!(saved_name("a\nb\u{202e}gpj.exe"), "a_bgpj.exe");
    assert_eq!(saved_name("\u{202e}"), "copy");
    assert!(saved_name(&"é".repeat(300)).len() <= MAX_NAME_BYTES);
}
