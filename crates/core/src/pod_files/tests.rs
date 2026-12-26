use std::sync::Mutex;

use kd_api::pod_files::{FileKind, LeftOut, LinkTo};

use super::tar::build::{archive, file, folder, link};
use super::*;
use crate::exec_stream::fake::{FakeContainer, FakeProgram, FromApp};
use crate::live::TransportError;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

const PATH: &str = "/api/v1/namespaces/payments/pods/api-0/exec";

/// The names that go wrong as soon as one is pieced into a shell line.
const ODD_NAMES: [&str; 9] = [
    "a b  c",
    "it's \"quoted\"",
    "two\nlines",
    "-rf",
    "--help",
    "$(touch evil)`id`;exit",
    "*",
    "été\u{202e}",
    "100% & more?#",
];

fn place() -> Place {
    Place {
        namespace: String::from("payments"),
        pod: String::from("api-0"),
        container: String::from("app"),
    }
}

fn serving(response: FakeResponse) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(PATH), response);
    server
}

/// A program that writes `pieces`, one message each, then ends with `code`.
fn writing(pieces: &[&[u8]], code: i32) -> FakeApiServer {
    let pieces: Vec<Vec<u8>> = pieces.iter().map(|piece| piece.to_vec()).collect();
    serving(FakeResponse::exec(FakeProgram::new(
        move |mut container: FakeContainer| {
            let pieces = pieces.clone();
            async move {
                for piece in pieces {
                    container.write(&piece).await;
                }
                container.exit(code).await;
            }
        },
    )))
}

/// What the program was asked to be: its name and its arguments.
fn command_of(server: &FakeApiServer, request: usize) -> Vec<String> {
    let pairs = server.requests_to(PATH)[request].query_pairs();
    let words = pairs.into_iter().filter(|(key, _)| key == "command");
    words.map(|(_, word)| word).collect()
}

/// Nobody listens to the progress.
fn deaf() -> Told {
    Arc::new(|_| {})
}

fn is_empty(folder: &Path) -> bool {
    std::fs::read_dir(folder)
        .expect("the folder")
        .next()
        .is_none()
}

/// Copies `/srv/<name>` from `server` in a new folder.
async fn copy(
    server: &FakeApiServer,
    kind: CopyKind,
) -> (tempfile::TempDir, Result<CopyDone, FilesEnd>) {
    let into = tempfile::tempdir().expect("a folder");
    let place_there = into.path().to_path_buf();
    let done = download(server, &place(), "/srv/data", kind, place_there, deaf()).await;
    (into, done)
}

// ------------------------------------------------------------------ the list

const LISTED: &[u8] = b"S/41ed/4096/1700000000/0/0/root/root/./conf\n\
/81a4/812/1700000001/1000/1000/app/UNKNOWN/./two\nlines\n\
/a1ff/9/1700000002/0/0/root/root/./current\n\0N./current\0Tconf\n\0\
L/41ed/4096/1700000000/0/0/root/root/./conf\n\
/81a4/812/1700000001/1000/1000/app/UNKNOWN/./two\nlines\n\
/41ed/4096/1700000000/0/0/root/root/./current\n\0E011\0";

#[tokio::test]
async fn a_folder_is_read_whatever_the_messages_it_comes_in() {
    for length in [1, 7, 4_096] {
        let pieces: Vec<&[u8]> = LISTED.chunks(length).collect();
        let folder = list(&writing(&pieces, 0), &place(), "/srv")
            .await
            .expect("a folder");
        let names: Vec<&str> = folder.entries.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["conf", "current", "two\nlines"]);
        let current = FileKind::Link {
            target: String::from("conf"),
            to: LinkTo::Folder,
        };
        assert!(folder.entries[1].kind == current);
        assert_eq!(
            (folder.entries[2].size, folder.entries[2].mode),
            (812, 0o644)
        );
        // An owner without a name keeps its number.
        assert_eq!(folder.entries[2].group, "1000");
        assert!(folder.writable && folder.tar && !folder.more);
    }
}

#[tokio::test]
async fn a_path_is_an_argument_and_never_a_part_of_a_script() {
    for name in ODD_NAMES {
        let path = format!("/srv/{name}");
        let server = writing(&[LISTED], 0);
        list(&server, &place(), &path).await.expect("a folder");
        let most = MAX_LISTED.to_string();
        let expected = ["sh", "-c", scripts::LIST, "sh", &path, &most];
        assert_eq!(command_of(&server, 0), expected);
        let into = tempfile::tempdir().expect("a folder");
        for (kind, script) in [
            (CopyKind::File, scripts::READ_FILE),
            (CopyKind::Folder, scripts::READ_FOLDER),
        ] {
            let server = writing(&[], scripts::NOT_FOUND);
            let into = into.path().to_path_buf();
            let end = download(&server, &place(), &path, kind, into, deaf()).await;
            assert!(end == Err(FilesEnd::NotFound));
            assert_eq!(command_of(&server, 0), ["sh", "-c", script, "sh", &path]);
            // It reads: nothing goes to the container.
            let request = &server.requests_to(PATH)[0];
            assert_eq!(request.query_value("stdin"), None);
            assert_eq!(request.query_value("tty"), None);
            assert_eq!(request.query_value("container").as_deref(), Some("app"));
        }
    }
}

#[tokio::test]
async fn a_folder_that_cannot_be_read_says_which_way() {
    for (code, end) in [
        (44, FilesEnd::NotFound),
        (45, FilesEnd::NotAFolder),
        (46, FilesEnd::Denied),
        (47, FilesEnd::NoTool { name: "stat" }),
        (137, FilesEnd::Cluster(ShellEnd::Killed)),
    ] {
        let read = list(&writing(&[], code), &place(), "/srv").await;
        assert!(read == Err(end), "{code}: {read:?}");
    }
    // Cut, or not a listing at all.
    for written in [&LISTED[..40], b"hello\0", b""] {
        let read = list(&writing(&[written], 0), &place(), "/srv").await;
        assert!(read == Err(FilesEnd::Unreadable), "{read:?}");
    }
}

#[tokio::test]
async fn the_refusals_of_the_cluster_are_told_apart() {
    let words = "pods \"api-0\" is forbidden: User \"sam\" cannot create resource \"pods/exec\"";
    let no_shell = FakeProgram::new(|mut container: FakeContainer| async move {
        let status = serde_json::json!({
            "metadata": {}, "status": "Failure", "reason": "InternalError", "code": 500,
            "message": "Internal error occurred: error executing command in container: failed \
                        to exec in container: OCI runtime exec failed: exec failed: unable to \
                        start container process: exec: \"sh\": executable file not found in \
                        $PATH: unknown",
        });
        container.end(&status.to_string()).await;
    });
    let cut = FakeProgram::new(|mut container: FakeContainer| async move {
        container.write(&LISTED[..40]).await;
    });
    let unreachable = TransportError::Unreachable {
        server: String::from("k8s.test"),
        reason: String::from("refused"),
    };
    for (response, end) in [
        (
            FakeResponse::kube_status(403, "Forbidden", words),
            ShellEnd::Forbidden {
                message: words.to_string(),
            },
        ),
        (
            FakeResponse::kube_status(404, "NotFound", "pods \"api-0\" not found"),
            ShellEnd::NotRunning,
        ),
        (FakeResponse::fail(unreachable), ShellEnd::Unreachable),
        (FakeResponse::exec(no_shell), ShellEnd::NoProgram),
        (FakeResponse::exec(cut), ShellEnd::ConnectionLost),
    ] {
        let server = serving(response);
        let end = FilesEnd::Cluster(end);
        let read = list(&server, &place(), "/srv").await;
        assert!(read.as_ref() == Err(&end), "{read:?} {end:?}");
        for kind in [CopyKind::File, CopyKind::Folder] {
            let (into, done) = copy(&server, kind).await;
            assert!(done.as_ref() == Err(&end), "{done:?} {end:?}");
            assert!(is_empty(into.path()));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_container_that_never_answers_does_not_keep_the_folder_waiting() {
    let silent = FakeProgram::new(|mut container: FakeContainer| async move {
        while container.next().await.is_some() {}
    });
    let started = tokio::time::Instant::now();
    let read = list(&serving(FakeResponse::exec(silent)), &place(), "/srv").await;
    assert!(read == Err(FilesEnd::Cluster(ShellEnd::Unreachable)));
    assert_eq!(started.elapsed(), LIST_DEADLINE);
}

/// A folder of links with long targets, or a program that writes without end.
#[tokio::test(start_paused = true)]
async fn a_list_too_long_is_left_at_once() {
    let piece = vec![b'x'; 32 * 1024];
    let pieces = vec![piece.as_slice(); 2 * MAX_LIST_BYTES / piece.len()];
    let started = tokio::time::Instant::now();
    let read = list(&writing(&pieces, 0), &place(), "/srv").await;
    assert!(read == Err(FilesEnd::Unreadable), "{read:?}");
    assert!(started.elapsed() < LIST_DEADLINE);
}

// ------------------------------------------------------------------ to this computer

#[tokio::test]
async fn a_file_is_copied_and_says_how_far_it_is() {
    let told: Arc<Mutex<Vec<Progress>>> = Arc::default();
    let heard = Arc::clone(&told);
    let into = tempfile::tempdir().expect("a folder");
    let done = download(
        &writing(&[b"8\nhe", b"llo", b"\0\xff\n"], 0),
        &place(),
        "/srv/-app log.bin",
        CopyKind::File,
        into.path().to_path_buf(),
        Arc::new(move |progress| heard.lock().expect("the progress").push(progress)),
    )
    .await
    .expect("a copy");
    let there = into.path().join("-app log.bin");
    assert_eq!((done.files, done.place.as_deref()), (1, Some(&*there)));
    assert_eq!(std::fs::read(there).expect("the file"), b"hello\0\xff\n");
    let told = told.lock().expect("the progress");
    let moved: Vec<u64> = told.iter().map(|progress| progress.moved).collect();
    assert_eq!(moved, [2, 5, 8]);
    assert!(told.iter().all(|progress| progress.total == Some(8)));
}

#[tokio::test]
async fn a_folder_is_copied_with_what_its_account_can_read() {
    let content = archive(&[
        folder("./"),
        file("./app.yaml", b"port: 80"),
        link("./current", "app.yaml"),
        link("./passwd", "/etc/passwd"),
    ]);
    let content = [b"12\n".to_vec(), content].concat();
    let pieces: Vec<&[u8]> = content.chunks(300).collect();
    let (into, done) = copy(&writing(&pieces, 0), CopyKind::Folder).await;
    let done = done.expect("a copy");
    // Windows keeps the links for administrators: none is made there.
    let links = if cfg!(unix) { 1 } else { 2 };
    assert_eq!((done.files, done.left_out.links), (1, links));
    let yaml = std::fs::read(into.path().join("data/app.yaml")).expect("the file");
    assert_eq!(yaml, b"port: 80");
    // `tar` ends with an error when it could not read everything, and the archive is whole.
    let (_into, done) = copy(&writing(&pieces, 2), CopyKind::Folder).await;
    let left_out = done.expect("a copy").left_out;
    assert_eq!(
        left_out,
        LeftOut {
            links,
            unread: true,
            ..LeftOut::default()
        }
    );
    // Without `tar`, a sentence and no folder.
    let (into, done) = copy(&writing(&[], 47), CopyKind::Folder).await;
    assert!(done == Err(FilesEnd::NoTool { name: "tar" }));
    assert!(is_empty(into.path()));
}

#[tokio::test]
async fn a_hostile_archive_leaves_nothing_here_nor_beside() {
    let above = tempfile::tempdir().expect("a folder");
    let into = above.path().join("downloads");
    std::fs::create_dir(&into).expect("the folder");
    let content = archive(&[file("./good", b"ok"), file("../../evil", b"mine")]);
    let content = [b"4\n".to_vec(), content].concat();
    let done = download(
        &writing(&[&content], 0),
        &place(),
        "/srv/data",
        CopyKind::Folder,
        into.clone(),
        deaf(),
    )
    .await;
    assert!(done == Err(FilesEnd::Hostile), "{done:?}");
    assert!(is_empty(&into));
    let beside = std::fs::read_dir(above.path()).expect("the folder above");
    assert_eq!(beside.count(), 1);
}

#[tokio::test]
async fn a_copy_that_does_not_end_well_is_not_kept() {
    let cut = FakeProgram::new(|mut container: FakeContainer| async move {
        container.write(b"8\nhel").await;
    });
    let failed = FakeProgram::new(|mut container: FakeContainer| async move {
        container.write(b"8\nhel").await;
        container
            .send(2, b"cat: read error: \x1b[31mI/O error\nmore")
            .await;
        container.exit(1).await;
    });
    let over = format!("{}\n", kd_api::pod_files::MAX_COPY_BYTES + 1);
    for (server, end) in [
        (
            serving(FakeResponse::exec(cut)),
            FilesEnd::Cluster(ShellEnd::ConnectionLost),
        ),
        (
            serving(FakeResponse::exec(failed)),
            FilesEnd::Program {
                message: String::from("cat: read error: [31mI/O error"),
            },
        ),
        // It says that all went well, and three bytes of eight came.
        (writing(&[b"8\nhel"], 0), FilesEnd::Incomplete),
        // Refused on its size, before its content.
        (writing(&[over.as_bytes(), b"x"], 0), FilesEnd::TooLarge),
    ] {
        let (into, done) = copy(&server, CopyKind::File).await;
        assert!(done.as_ref() == Err(&end), "{done:?} {end:?}");
        assert!(is_empty(into.path()));
    }
    // No such place on this computer.
    let gone = PathBuf::from("/nowhere/kubetaro");
    let server = writing(&[b"2\nok"], 0);
    let done = download(&server, &place(), "/a", CopyKind::File, gone, deaf()).await;
    assert!(matches!(done, Err(FilesEnd::Disk { .. })), "{done:?}");
}

#[tokio::test]
async fn a_copy_that_is_stopped_hangs_up_and_leaves_nothing() {
    let hung_up = Arc::new(tokio::sync::Notify::new());
    let heard = Arc::clone(&hung_up);
    let endless = FakeProgram::new(move |mut container: FakeContainer| {
        let hung_up = Arc::clone(&hung_up);
        async move {
            container.write(b"4000000\nthe start").await;
            while container.next().await.is_some() {}
            hung_up.notify_one();
        }
    });
    let into = tempfile::tempdir().expect("a folder");
    let there = into.path().to_path_buf();
    let (started, mut start) = mpsc::unbounded_channel();
    let told: Told = Arc::new(move |progress| {
        let _ = started.send(progress);
    });
    let written = Arc::downgrade(&told);
    let task = tokio::spawn(async move {
        let server = serving(FakeResponse::exec(endless));
        download(&server, &place(), "/srv/big", CopyKind::File, there, told).await
    });
    assert_eq!(start.recv().await.expect("its start").moved, 9);
    assert!(into.path().join("big.part").exists());
    task.abort();
    let gone = async {
        heard.notified().await;
        // The thread of the disk lets go of it last.
        while written.strong_count() > 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), gone)
        .await
        .expect("it stops");
    assert!(is_empty(into.path()));
}

// ------------------------------------------------------------------ to the container

/// A program that takes `size` bytes, ends with `code`, and keeps what it got.
fn taking(size: usize, code: i32) -> (FakeApiServer, Arc<Mutex<Vec<u8>>>) {
    let got: Arc<Mutex<Vec<u8>>> = Arc::default();
    let kept = Arc::clone(&got);
    let program = FakeProgram::new(move |mut container: FakeContainer| {
        let kept = Arc::clone(&kept);
        async move {
            while kept.lock().expect("the bytes").len() < size {
                match container.next().await {
                    Some(FromApp::Bytes(bytes)) => {
                        kept.lock().expect("the bytes").extend_from_slice(&bytes);
                    }
                    Some(FromApp::Resize(_)) => {}
                    None => return,
                }
            }
            container.exit(code).await;
        }
    });
    (serving(FakeResponse::exec(program)), got)
}

fn to_send(content: &[u8], path: &str, replaces: bool) -> (tempfile::TempDir, SendFacts) {
    let folder = tempfile::tempdir().expect("a folder");
    let source = folder.path().join("source");
    std::fs::write(&source, content).expect("the source");
    let facts = SendFacts {
        source,
        path: path.to_string(),
        size: content.len() as u64,
        replaces,
    };
    (folder, facts)
}

#[tokio::test]
async fn a_file_is_sent_whole_with_its_name_as_an_argument() {
    let content: Vec<u8> = (0..200_000_u32).map(|at| (at % 251) as u8).collect();
    let (server, got) = taking(content.len(), 0);
    let (_folder, facts) = to_send(&content, "/srv/it's -a\nname", false);
    let last: Arc<Mutex<Option<Progress>>> = Arc::default();
    let heard = Arc::clone(&last);
    let told: Told = Arc::new(move |progress| {
        *heard.lock().expect("the progress") = Some(progress);
    });
    let done = send(&server, &place(), &facts, told).await.expect("sent");
    assert_eq!((done.files, done.place), (1, None));
    assert!(*got.lock().expect("the bytes") == content);
    let progress = last.lock().expect("the progress").expect("it said so");
    assert_eq!((progress.moved, progress.total), (200_000, Some(200_000)));
    let command = command_of(&server, 0);
    assert_eq!(
        command[..9],
        [
            "sh",
            "-c",
            scripts::WRITE_FILE,
            "sh",
            "/srv",
            "it's -a\nname",
            "200000",
            "644",
            "new"
        ]
    );
    // The word of its unfinished name: only letters and digits, another one each time.
    let word = &command[9];
    assert!(word.len() == 12 && word.chars().all(|letter| letter.is_ascii_alphanumeric()));
    let (_folder, facts) = to_send(b"", "/top", true);
    send(&server, &place(), &facts, deaf()).await.expect("sent");
    let again = command_of(&server, 1);
    assert_eq!(again[4..9], ["/", "top", "0", "644", "replace"]);
    assert_ne!(&again[9], word);
    let request = &server.requests_to(PATH)[1];
    assert_eq!(request.query_value("stdin").as_deref(), Some("true"));
}

#[tokio::test]
async fn a_file_that_does_not_arrive_says_why() {
    for (code, end) in [
        (44, FilesEnd::NotFound),
        (46, FilesEnd::Denied),
        (48, FilesEnd::Taken),
        (49, FilesEnd::Incomplete),
    ] {
        // The script ends before it reads anything.
        let (server, _) = taking(0, code);
        let (_folder, facts) = to_send(b"hello", "/srv/a", false);
        let done = send(&server, &place(), &facts, deaf()).await;
        assert!(done.as_ref() == Err(&end), "{code}: {done:?}");
    }
    // The popup showed another file: nothing is asked.
    let (server, _) = taking(0, 0);
    let (_folder, mut facts) = to_send(b"hello", "/srv/a", false);
    facts.size = 4;
    let done = send(&server, &place(), &facts, deaf()).await;
    assert!(done == Err(FilesEnd::Incomplete));
    facts.source.set_file_name("gone");
    let done = send(&server, &place(), &facts, deaf()).await;
    assert!(matches!(done, Err(FilesEnd::Disk { .. })));
    assert!(server.requests().is_empty());
}

/// The scripts, run by the shells of this computer in a real folder.
#[cfg(unix)]
mod for_real {
    use std::io::Write;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::{Command, Stdio};

    use super::super::save::{Limits, Saver};
    use super::super::{listing, scripts};
    use super::*;

    /// The `stat` of macOS has other options than those of the containers (GNU, BusyBox):
    /// this one takes the same.
    const STAT: &str = r#"#!/bin/sh
follow=
if [ "$1" = -L ]; then follow=-L; shift; fi
case $2 in
  %s) as=%z;;
  %a) as=%Lp;;
  *) as='/%Xp/%z/%m/%u/%g/%Su/%Sg/%N';;
esac
shift 3
code=0
for f do
  if [ -n "$follow" ] && [ ! -e "$f" ]; then code=1; continue; fi
  /usr/bin/stat $follow -f "$as" -- "$f" || code=1
done
exit $code
"#;

    /// A folder to work in, and the programs the scripts find.
    struct Container {
        home: tempfile::TempDir,
        tools: tempfile::TempDir,
    }

    impl Container {
        fn new() -> Container {
            let container = Container {
                home: tempfile::tempdir().expect("a folder"),
                tools: tempfile::tempdir().expect("a folder"),
            };
            if cfg!(target_os = "macos") {
                let stat = container.tools.path().join("stat");
                std::fs::write(&stat, STAT).expect("a program");
                std::fs::set_permissions(&stat, PermissionsExt::from_mode(0o755))
                    .expect("a program");
            }
            container
        }

        fn path(&self, name: &str) -> String {
            format!("{}/{name}", self.home.path().display())
        }

        /// Runs `script` in `shell`; returns its code and what it wrote.
        fn run(
            &self,
            shell: &str,
            script: &str,
            arguments: &[&str],
            input: &[u8],
        ) -> (i32, Vec<u8>) {
            let path = format!("{}:/usr/bin:/bin", self.tools.path().display());
            let words = scripts::command(script, arguments);
            let mut program = Command::new(shell)
                .args(&words[1..])
                .env("PATH", path)
                .current_dir("/")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("the shell");
            let mut stdin = program.stdin.take().expect("its input");
            // A script may end before it reads.
            let _ = stdin.write_all(input);
            drop(stdin);
            let output = program.wait_with_output().expect("its end");
            (output.status.code().unwrap_or(-1), output.stdout)
        }
    }

    /// The shells of this computer the scripts must work in.
    fn shells() -> impl Iterator<Item = &'static str> {
        let known = ["/bin/sh", "/bin/dash", "/bin/bash"];
        known.into_iter().filter(|shell| Path::new(shell).exists())
    }

    #[test]
    fn the_list_holds_every_name_as_it_is() {
        let container = Container::new();
        let folder = container.path("a 'folder'\n-x");
        std::fs::create_dir(&folder).expect("a folder");
        for name in ODD_NAMES {
            std::fs::write(format!("{folder}/{name}"), "four").expect("a file");
        }
        std::fs::write(format!("{folder}/.hidden"), "").expect("a file");
        std::fs::create_dir(format!("{folder}/..data")).expect("a folder");
        symlink("..data", format!("{folder}/to\nfolder")).expect("a link");
        symlink("-rf", format!("{folder}/to file")).expect("a link");
        symlink("no\nwhere", format!("{folder}/to nothing")).expect("a link");
        for shell in shells() {
            let (code, listing) = container.run(shell, scripts::LIST, &[&folder, "5000"], b"");
            assert_eq!(code, 0, "{shell}");
            let read = listing::read(&listing).expect("a listing");
            assert_eq!(read.entries.len(), ODD_NAMES.len() + 5, "{shell}");
            assert!(read.writable && read.tar && !read.more);
            let find = |name: &str| {
                let entry = read.entries.iter().find(|entry| entry.name == name);
                entry.unwrap_or_else(|| panic!("{shell}: {name:?} is not there"))
            };
            for name in ODD_NAMES {
                assert!(find(name).kind == FileKind::File && find(name).size == 4);
            }
            assert!(find("..data").kind == FileKind::Folder);
            for (name, target, to) in [
                ("to\nfolder", "..data", LinkTo::Folder),
                ("to file", "-rf", LinkTo::File { size: 4 }),
                ("to nothing", "no\nwhere", LinkTo::Nothing),
            ] {
                let target = target.to_string();
                assert!(find(name).kind == FileKind::Link { target, to }, "{shell}");
            }
            // A long folder is cut, and says so.
            let (_, listing) = container.run(shell, scripts::LIST, &[&folder, "3"], b"");
            let read = listing::read(&listing).expect("a listing");
            assert_eq!((read.entries.len(), read.more), (3, true));
        }
        assert!(!Path::new("/evil").exists());
    }

    #[test]
    fn a_list_longer_than_one_call_of_stat_is_whole() {
        let container = Container::new();
        for at in 0..250 {
            std::fs::write(container.path(&format!("file {at}")), "").expect("a file");
        }
        let home = container.path("");
        let (code, listing) = container.run("/bin/sh", scripts::LIST, &[&home, "5000"], b"");
        let read = listing::read(&listing).expect("a listing");
        assert_eq!((code, read.entries.len()), (0, 250));
        // An empty one is a list too.
        std::fs::create_dir(container.path("empty")).expect("a folder");
        let empty = container.path("empty");
        let (_, listing) = container.run("/bin/sh", scripts::LIST, &[&empty, "5000"], b"");
        assert!(
            listing::read(&listing)
                .expect("a listing")
                .entries
                .is_empty()
        );
    }

    #[test]
    fn a_path_that_is_not_what_was_asked_for_has_its_code() {
        let container = Container::new();
        let (file, folder) = (container.path("-file"), container.path("folder"));
        std::fs::write(&file, "x").expect("a file");
        std::fs::create_dir(&folder).expect("a folder");
        let gone = container.path("gone");
        for shell in shells() {
            for (script, path, code) in [
                (scripts::LIST, &gone, 44),
                (scripts::LIST, &file, 45),
                (scripts::READ_FILE, &gone, 44),
                (scripts::READ_FILE, &folder, 45),
                (scripts::READ_FOLDER, &gone, 44),
                (scripts::READ_FOLDER, &file, 45),
            ] {
                let (ended, written) = container.run(shell, script, &[path, "9"], b"");
                assert_eq!((ended, written.len()), (code, 0), "{shell} {path}");
            }
        }
    }

    #[test]
    fn a_file_and_a_folder_come_out_as_the_app_reads_them() {
        let container = Container::new();
        let folder = container.path("-it's a\nfolder");
        std::fs::create_dir_all(format!("{folder}/sub")).expect("a folder");
        // Longer than the names of an archive of 1979.
        let long = "x".repeat(180);
        for name in ["a b", "sub/two\nlines", &format!("sub/{long}")] {
            std::fs::write(format!("{folder}/{name}"), name).expect("a file");
        }
        symlink("sub/two\nlines", format!("{folder}/link")).expect("a link");
        for shell in shells() {
            let into = tempfile::tempdir().expect("a folder");
            let save = |script, path: &str, folder| {
                let (code, written) = container.run(shell, script, &[path], b"");
                assert_eq!(code, 0, "{shell}");
                let limits = Limits::default();
                let mut saver = Saver::new(into.path(), "copy", folder, limits).expect("a place");
                saver.write(&written).expect("what the app reads");
                let done = saver.finish(false).expect("whole");
                done.place.expect("a place")
            };
            let file = save(scripts::READ_FILE, &format!("{folder}/a b"), false);
            assert_eq!(std::fs::read(file).expect("the file"), b"a b");
            let copy = save(scripts::READ_FOLDER, &folder, true);
            for name in ["a b", "sub/two\nlines", &format!("sub/{long}")] {
                let content = std::fs::read_to_string(copy.join(name)).expect("the file");
                assert_eq!(content, name);
            }
            let through = std::fs::read_to_string(copy.join("link")).expect("the link");
            assert_eq!(through, "sub/two\nlines");
        }
    }

    #[test]
    fn a_file_takes_its_name_at_the_end_only() {
        let container = Container::new();
        let folder = container.path("-in 'to'\n");
        std::fs::create_dir(&folder).expect("a folder");
        let there = |name: &str| std::fs::read(format!("{folder}/{name}")).expect("the file");
        let mode = |name: &str| {
            let found = std::fs::metadata(format!("{folder}/{name}")).expect("the file");
            found.permissions().mode() & 0o7777
        };
        let count = || std::fs::read_dir(&folder).expect("the folder").count();
        for shell in shells() {
            for name in ODD_NAMES {
                let write = |size: &str, how: &str, input: &[u8]| {
                    let arguments = [&*folder, name, size, "644", how, "w0rd"];
                    container
                        .run(shell, scripts::WRITE_FILE, &arguments, input)
                        .0
                };
                // More than announced is not read: the input of an old cluster has no end.
                assert_eq!(write("4", "new", b"onetwo"), 0, "{shell} {name:?}");
                assert_eq!((there(name), mode(name)), (b"onet".to_vec(), 0o644));
                // The popup said that the name was free.
                assert_eq!(write("3", "new", b"new"), 48);
                // Cut on the way: the old file stays, and nothing beside it.
                assert_eq!(write("9", "replace", b"new"), 49);
                assert_eq!(there(name), b"onet");
                assert_eq!(count(), 1, "{shell} {name:?}");
                // Replaced, it keeps its rights.
                let kept = PermissionsExt::from_mode(0o600);
                std::fs::set_permissions(format!("{folder}/{name}"), kept).expect("its rights");
                assert_eq!(write("0", "replace", b""), 0);
                assert_eq!((there(name), mode(name)), (Vec::new(), 0o600));
                std::fs::remove_file(format!("{folder}/{name}")).expect("the file");
                // A folder is never replaced.
                std::fs::create_dir(format!("{folder}/{name}")).expect("a folder");
                assert_eq!(write("3", "replace", b"new"), 45);
                std::fs::remove_dir(format!("{folder}/{name}")).expect("the folder");
            }
        }
        assert!(!Path::new("/evil").exists());
    }
}
