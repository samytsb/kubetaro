//! The port-forwards used before in one context (rule L8 of `docs/behaviour.md`): what
//! enters the list, its order, its limits, its pins, and its file.
//!
//! The list only says what was used. Nothing here starts a forward: one of its lines
//! starts again through the request and the dialog of any other.
//!
//! One file per context ([`crate::live_runtime`], `layout.rs`), read when its host starts
//! and written at each change:
//!
//! ```toml
//! version = 1
//! context = "prod-eu-west"
//!
//! [[forwards]]
//! kind = "service"
//! namespace = "payments"
//! name = "api"
//! remote_port = 80
//! local_port = 8080
//! pinned = true
//! ```
//!
//! The lines are in order, the one used last first. Reading never fails: see
//! [`SavedForwards::open`]. The log names the file, never what it holds.

use std::path::{Path, PathBuf};

use kd_api::port_forward::{
    ForwardKind, MAX_PINNED_FORWARDS, MAX_RECENT_FORWARDS, PortForward, SavedForward, SavedTarget,
};
use kd_api::time::has_come;
use kd_api::view::is_namespace_name;
use kd_api::{Freshness, Kind, ObjectKey, UnixMillis};
use kd_core::model::State;
use kd_core::port_forward::{ForwardTarget, forward_args};
use serde::Serialize;

use super::LOOK_EVERY_MS;
use crate::settings::{read_small_file, write_private_file};

/// The version of the file this app writes. A file of a later one is never written over.
const VERSION: i64 = 1;

/// The most lines read from a file: it cannot hold more.
const MAX_LINES: usize = MAX_RECENT_FORWARDS + MAX_PINNED_FORWARDS;

/// The comment the file starts with.
const HEADER: &str = "\
# The port-forwards used before in one context, the last one first. Written by Kubetaro.
";

/// The port-forwards used before in the context of a host.
#[derive(Debug, Default)]
pub(crate) struct SavedForwards {
    context: String,
    /// Where they are kept; `None`: for the run only.
    file: Option<PathBuf>,
    /// The one used last first.
    lines: Vec<SavedForward>,
    /// When the watched Pods are looked at next.
    look_at: UnixMillis,
}

/// The file as written.
#[derive(Serialize)]
struct Written<'a> {
    version: i64,
    context: &'a str,
    forwards: Vec<WrittenLine<'a>>,
}

#[derive(Serialize)]
struct WrittenLine<'a> {
    kind: &'a str,
    namespace: &'a str,
    name: &'a str,
    remote_port: u16,
    local_port: u16,
    pinned: bool,
}

impl SavedForwards {
    /// The list of `context` kept in `file` (`None`: it holds for the run only).
    ///
    /// A file that is missing, cannot be read, is not one of this app or names another
    /// context gives an empty list, and the next change replaces it; a line that is not
    /// valid is skipped. A file of a later version gives the lines this one understands
    /// and is never written: the changes hold for the run.
    pub(crate) fn open(file: Option<PathBuf>, context: &str) -> Self {
        let mut saved = SavedForwards {
            context: context.to_string(),
            file,
            ..SavedForwards::default()
        };
        if let Some((lines, version)) = saved
            .file
            .as_deref()
            .and_then(|file| read_lines(file, context))
        {
            saved.lines = lines;
            if version > VERSION {
                saved.file = None;
            }
        }
        saved
    }

    /// The lines as shown: the pinned ones, then the others, the one used last first in
    /// both.
    pub(crate) fn rows(&self) -> Vec<SavedForward> {
        let mut rows = self.lines.clone();
        rows.sort_by_key(|line| !line.pinned);
        rows
    }

    /// `forward` listens for the first time: its line goes first, with its local port.
    pub(crate) fn used(&mut self, forward: &PortForward) {
        self.change(|lines| {
            let target = forward.target();
            let pinned = lines
                .iter()
                .any(|line| line.target == target && line.pinned);
            lines.retain(|line| line.target != target);
            lines.insert(
                0,
                SavedForward {
                    target,
                    kind: forward.kind,
                    local_port: forward.local_port,
                    pinned,
                    gone: false,
                },
            );
            let mut recent = 0;
            lines.retain(|line| {
                recent += usize::from(!line.pinned);
                line.pinned || recent <= MAX_RECENT_FORWARDS
            });
        });
    }

    /// Pins the line of `target`, or takes its pin off. One more than
    /// [`MAX_PINNED_FORWARDS`] is not pinned.
    pub(crate) fn pin(&mut self, target: &SavedTarget, pinned: bool) {
        self.change(|lines| {
            let full = lines.iter().filter(|line| line.pinned).count() >= MAX_PINNED_FORWARDS;
            if let Some(line) = lines.iter_mut().find(|line| line.target == *target)
                && !(pinned && full)
            {
                line.pinned = pinned;
            }
        });
    }

    /// Removes the line of `target`.
    pub(crate) fn forget(&mut self, target: &SavedTarget) {
        self.change(|lines| lines.retain(|line| line.target != *target));
    }

    /// `object` was looked for: it exists, or not.
    pub(crate) fn found(&mut self, object: &ObjectKey, exists: bool) {
        for line in &mut self.lines {
            if line.target.object == *object {
                line.gone = !exists;
            }
        }
    }

    /// Looks for the Pods of the list among the watched ones, at most once every
    /// [`LOOK_EVERY_MS`]. A list of Pods that is not live says nothing.
    pub(crate) fn look(&mut self, state: &State, now: UnixMillis) {
        if !has_come(self.look_at, now, LOOK_EVERY_MS) {
            return;
        }
        self.look_at = now + LOOK_EVERY_MS;
        for line in &mut self.lines {
            let object = &line.target.object;
            if line.kind == ForwardKind::Pod
                && state.freshness_for(Kind::Pod, object.namespace.as_deref()) == Freshness::Live
            {
                line.gone = !state.pods.contains_key(object);
            }
        }
    }

    /// Changes the lines, and writes the file when that changed something.
    fn change(&mut self, change: impl FnOnce(&mut Vec<SavedForward>)) {
        let before = self.lines.clone();
        change(&mut self.lines);
        if self.lines == before {
            return;
        }
        let Some(file) = &self.file else {
            return;
        };
        let written = toml::to_string(&self.written())
            .map_err(std::io::Error::other)
            .and_then(|text| write_private_file(file, &format!("{HEADER}{text}")));
        if let Err(error) = written {
            tracing::warn!(path = %file.display(), %error, "used port-forwards not written");
        }
    }

    fn written(&self) -> Written<'_> {
        Written {
            version: VERSION,
            context: &self.context,
            forwards: self
                .lines
                .iter()
                .map(|line| WrittenLine {
                    kind: line.kind.kubectl_type(),
                    namespace: line.target.object.namespace.as_deref().unwrap_or_default(),
                    name: &line.target.object.name,
                    remote_port: line.target.remote_port,
                    local_port: line.local_port,
                    pinned: line.pinned,
                })
                .collect(),
        }
    }
}

/// The lines of `context` in `file` and the version of the file; `None` when there is no
/// such file, or not one to read.
fn read_lines(file: &Path, context: &str) -> Option<(Vec<SavedForward>, i64)> {
    let ignored = |what: &'static str| {
        tracing::warn!(path = %file.display(), what, "used port-forwards ignored");
    };
    let text = read_small_file(file).ok().flatten()?;
    let Ok(table) = toml::from_str::<toml::Table>(&text) else {
        ignored("the file is not valid TOML");
        return None;
    };
    let version = table.get("version").and_then(toml::Value::as_integer);
    let Some(version) = version.filter(|version| *version >= 1) else {
        ignored("the file has no version");
        return None;
    };
    if table.get("context").and_then(toml::Value::as_str) != Some(context) {
        ignored("the file is not the one of this context");
        return None;
    }
    let entries = table.get("forwards").and_then(toml::Value::as_array);
    let mut lines: Vec<SavedForward> = Vec::new();
    for entry in entries.into_iter().flatten() {
        match read_line(entry, context) {
            Some(line)
                if lines.len() < MAX_LINES
                    && !lines.iter().any(|other| other.target == line.target) =>
            {
                lines.push(line);
            }
            _ => ignored("a line"),
        }
    }
    Some((lines, version))
}

/// One line of the file, when kubectl could forward to it.
fn read_line(entry: &toml::Value, context: &str) -> Option<SavedForward> {
    let text = |key: &str| entry.get(key).and_then(toml::Value::as_str);
    let port = |key: &str| {
        let port = entry.get(key).and_then(toml::Value::as_integer)?;
        u16::try_from(port).ok()
    };
    let kind = [
        ForwardKind::Pod,
        ForwardKind::Service,
        ForwardKind::Deployment,
        ForwardKind::StatefulSet,
    ]
    .into_iter()
    .find(|kind| Some(kind.kubectl_type()) == text("kind"))?;
    let target = ForwardTarget {
        context: context.to_string(),
        namespace: text("namespace")
            .filter(|name| is_namespace_name(name))?
            .to_string(),
        kind,
        name: text("name")?.to_string(),
        local: port("local_port")?,
        remote: port("remote_port")?,
    };
    forward_args(&target).ok()?;
    Some(SavedForward {
        target: SavedTarget {
            object: ObjectKey::namespaced(kind.object_kind(), &target.namespace, &target.name),
            remote_port: target.remote,
        },
        kind,
        local_port: target.local,
        pinned: entry.get("pinned").and_then(toml::Value::as_bool) == Some(true),
        gone: false,
    })
}

#[cfg(test)]
mod tests {
    use kd_api::port_forward::ForwardState;

    use super::*;

    const CONTEXT: &str = "arn:aws:eks:eu-west-1:1234:cluster/prod";

    fn forward(name: &str, remote_port: u16, local_port: u16) -> PortForward {
        let kind = ForwardKind::Service;
        PortForward {
            id: 1,
            object: ObjectKey::namespaced(kind.object_kind(), "payments", name),
            kind,
            local_port,
            remote_port,
            state: ForwardState::Active,
        }
    }

    /// The lines as shown: the name, its local port, `*` once pinned.
    fn shown(saved: &SavedForwards) -> Vec<String> {
        saved
            .rows()
            .iter()
            .map(|line| {
                let pin = if line.pinned { "*" } else { "" };
                format!("{}:{}{pin}", line.target.object.name, line.local_port)
            })
            .collect()
    }

    fn names(range: std::ops::RangeInclusive<usize>) -> Vec<String> {
        range.rev().map(|n| format!("s{n}:8080")).collect()
    }

    #[test]
    fn the_one_used_last_is_first_and_each_target_has_one_line() {
        let mut saved = SavedForwards::open(None, CONTEXT);
        for name in ["api", "web", "db"] {
            saved.used(&forward(name, 80, 8080));
        }
        assert_eq!(shown(&saved), ["db:8080", "web:8080", "api:8080"]);
        // The same object and port again: the same line, with the local port of now.
        saved.used(&forward("api", 80, 9000));
        assert_eq!(shown(&saved), ["api:9000", "db:8080", "web:8080"]);
        // Another port of the same object is another line.
        saved.used(&forward("api", 443, 8443));
        assert_eq!(shown(&saved)[..2], ["api:8443", "api:9000"]);
    }

    #[test]
    fn past_the_limit_the_oldest_that_is_not_pinned_leaves() {
        let mut saved = SavedForwards::open(None, CONTEXT);
        saved.used(&forward("kept", 80, 8080));
        saved.pin(&forward("kept", 80, 0).target(), true);
        for n in 1..=MAX_RECENT_FORWARDS + 3 {
            saved.used(&forward(&format!("s{n}"), 80, 8080));
        }
        let mut wanted = vec!["kept:8080*".to_string()];
        wanted.extend(names(4..=MAX_RECENT_FORWARDS + 3));
        assert_eq!(shown(&saved), wanted);

        // Its pin off, it goes back to its date, past the limit, and nothing leaves
        // before another one enters.
        saved.pin(&forward("kept", 80, 0).target(), false);
        let mut wanted = names(4..=MAX_RECENT_FORWARDS + 3);
        wanted.push("kept:8080".to_string());
        assert_eq!(shown(&saved), wanted);
        saved.used(&forward("s99", 80, 8080));
        assert_eq!(shown(&saved).len(), MAX_RECENT_FORWARDS);
        assert_eq!(shown(&saved)[0], "s99:8080");
    }

    #[test]
    fn the_pinned_ones_are_first_and_keep_their_pin_when_used_again() {
        let mut saved = SavedForwards::open(None, CONTEXT);
        for name in ["api", "web", "db"] {
            saved.used(&forward(name, 80, 8080));
        }
        saved.pin(&forward("api", 80, 0).target(), true);
        saved.pin(&forward("web", 80, 0).target(), true);
        assert_eq!(shown(&saved), ["web:8080*", "api:8080*", "db:8080"]);
        saved.used(&forward("api", 80, 9000));
        assert_eq!(shown(&saved), ["api:9000*", "web:8080*", "db:8080"]);
        saved.pin(&forward("unknown", 80, 0).target(), true);
        assert_eq!(shown(&saved).len(), 3);

        for n in 1..=MAX_PINNED_FORWARDS {
            let forward = forward(&format!("s{n}"), 80, 8080);
            saved.used(&forward);
            saved.pin(&forward.target(), true);
        }
        let pinned = saved.rows().iter().filter(|line| line.pinned).count();
        assert_eq!(pinned, MAX_PINNED_FORWARDS, "one more is not pinned");
    }

    #[test]
    fn a_list_comes_back_from_its_file_and_a_removed_line_does_not() {
        let folder = tempfile::tempdir().expect("folder");
        let file = folder.path().join("contexts/tag.forwards.toml");
        let mut saved = SavedForwards::open(Some(file.clone()), CONTEXT);
        assert!(saved.rows().is_empty() && !file.exists(), "nothing written");
        for name in ["api", "web", "db"] {
            saved.used(&forward(name, 80, 8080));
        }
        saved.pin(&forward("web", 80, 0).target(), true);
        saved.pin(&forward("api", 80, 0).target(), true);
        saved.forget(&forward("api", 80, 0).target());
        let again = SavedForwards::open(Some(file.clone()), CONTEXT);
        assert_eq!(shown(&again), ["web:8080*", "db:8080"]);
        assert_eq!(again.rows(), saved.rows());

        // What is on disk, in full.
        let text = std::fs::read_to_string(&file).expect("file");
        let table: toml::Table = toml::from_str(&text).expect("TOML");
        let keys: Vec<&String> = table.keys().collect();
        assert_eq!(keys, ["context", "forwards", "version"]);
        let line = table["forwards"][0].as_table().expect("a line");
        let keys: Vec<&String> = line.keys().collect();
        assert_eq!(
            keys,
            [
                "kind",
                "local_port",
                "name",
                "namespace",
                "pinned",
                "remote_port"
            ]
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    /// Each context has its own file; one that names another context is not read.
    #[test]
    fn a_context_never_gets_the_list_of_another() {
        let folder = tempfile::tempdir().expect("folder");
        let file = folder.path().join("prod.forwards.toml");
        let mut prod = SavedForwards::open(Some(file.clone()), CONTEXT);
        prod.used(&forward("api", 80, 8080));
        let staging = folder.path().join("staging.forwards.toml");
        assert!(
            SavedForwards::open(Some(staging.clone()), "staging")
                .rows()
                .is_empty()
        );
        std::fs::copy(&file, &staging).expect("copy");
        assert!(
            SavedForwards::open(Some(staging), "staging")
                .rows()
                .is_empty()
        );
        assert_eq!(
            shown(&SavedForwards::open(Some(file), CONTEXT)),
            ["api:8080"]
        );
    }

    #[test]
    fn a_damaged_file_gives_what_it_can_and_is_replaced_by_the_next_change() {
        let folder = tempfile::tempdir().expect("folder");
        let file = folder.path().join("tag.forwards.toml");
        let line = |kind: &str, namespace: &str, name: &str, remote: &str, local: &str| {
            format!(
                "[[forwards]]\nkind = \"{kind}\"\nnamespace = \"{namespace}\"\n\
                 name = \"{name}\"\nremote_port = {remote}\nlocal_port = {local}\n"
            )
        };
        let good = line("service", "payments", "api", "80", "8080");
        let head = format!("version = 1\ncontext = \"{CONTEXT}\"\n");
        for text in [
            "",
            "\0\u{1}",
            "version = ",
            "forwards = 3",
            &good,
            &format!("version = \"1\"\ncontext = \"{CONTEXT}\"\n{good}"),
            &format!("version = 1\n{good}"),
            &format!("{head}forwards = \"none\""),
        ] {
            std::fs::write(&file, text).expect("write");
            let saved = SavedForwards::open(Some(file.clone()), CONTEXT);
            assert!(saved.rows().is_empty(), "{text}");
        }
        std::fs::write(&file, [0xff, 0xfe]).expect("write");
        assert!(
            SavedForwards::open(Some(file.clone()), CONTEXT)
                .rows()
                .is_empty()
        );

        // Only the lines that are not valid are skipped.
        let text = [
            head.as_str(),
            &line("job", "payments", "x", "80", "8080"),
            &line("service", "Pay ments", "x", "80", "8080"),
            &line("service", "payments", "--kubeconfig=x", "80", "8080"),
            &line("service", "payments", "a/b", "80", "8080"),
            &line("service", "payments", "x", "0", "8080"),
            &line("service", "payments", "x", "80", "80"),
            &line("service", "payments", "x", "80", "99999"),
            &line("service", "payments", "x", "\"80\"", "8080"),
            "[[forwards]]\nkind = \"service\"\n",
            &good,
            &line("service", "payments", "api", "80", "9000"),
        ]
        .concat();
        std::fs::write(&file, text).expect("write");
        let mut saved = SavedForwards::open(Some(file.clone()), CONTEXT);
        assert_eq!(shown(&saved), ["api:8080"]);
        saved.used(&forward("web", 80, 8081));
        let again = SavedForwards::open(Some(file), CONTEXT);
        assert_eq!(shown(&again), ["web:8081", "api:8080"]);
    }

    #[test]
    fn a_file_of_a_later_version_is_read_and_never_written() {
        let folder = tempfile::tempdir().expect("folder");
        let file = folder.path().join("tag.forwards.toml");
        let text = format!(
            "version = 2\ncontext = \"{CONTEXT}\"\nnew = true\n[[forwards]]\nkind = \"service\"\n\
             namespace = \"payments\"\nname = \"api\"\nremote_port = 80\nlocal_port = 8080\n\
             color = \"red\"\n"
        );
        std::fs::write(&file, &text).expect("write");
        let mut saved = SavedForwards::open(Some(file.clone()), CONTEXT);
        assert_eq!(shown(&saved), ["api:8080"]);
        saved.used(&forward("web", 80, 8081));
        assert_eq!(shown(&saved), ["web:8081", "api:8080"], "for the run");
        assert_eq!(std::fs::read_to_string(&file).expect("file"), text);
    }

    #[test]
    fn a_file_that_cannot_be_written_keeps_the_list_for_the_run() {
        let folder = tempfile::tempdir().expect("folder");
        let blocker = folder.path().join("contexts");
        std::fs::write(&blocker, "a file, not a folder").expect("write");
        let mut saved = SavedForwards::open(Some(blocker.join("tag.forwards.toml")), CONTEXT);
        saved.used(&forward("api", 80, 8080));
        assert_eq!(shown(&saved), ["api:8080"]);
    }
}
