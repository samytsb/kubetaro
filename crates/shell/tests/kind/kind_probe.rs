//! `kd probe --context kind-kd-it` against the real kind cluster `kd-it`:
//! the binary reads `KUBECONFIG` (the private kd-it file), watches for a few seconds
//! and prints sane counts per kind, the identity and the server version.
//!
//! The binary runs with a cleared environment: `KUBECONFIG`, a temp `HOME` and
//! `TMPDIR` (so no real home folder, no `~/.kube/config`, no app folder of the user),
//! `SHELL=/bin/sh` for the login-shell reader, and a minimal `PATH`.
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

use std::collections::BTreeMap;
use std::process::Command;

use crate::kind_support;
use crate::kind_support::{CONTEXT, NS_APP, admin_kubeconfig, check_kubeconfig, kubectl_count};

/// The rows of the KIND / OBJECTS / UNDECODED / FRESHNESS table of the report.
fn kind_rows(report: &str) -> BTreeMap<String, (usize, usize, String)> {
    let mut rows = BTreeMap::new();
    let mut in_table = false;
    for line in report.lines() {
        let columns: Vec<&str> = line.split_whitespace().collect();
        if columns.first() == Some(&"KIND") {
            in_table = true;
            continue;
        }
        if !in_table {
            continue;
        }
        match columns.as_slice() {
            [kind, objects, undecoded, freshness @ ..] => {
                let (Ok(objects), Ok(undecoded)) = (objects.parse(), undecoded.parse()) else {
                    break;
                };
                rows.insert(
                    (*kind).to_string(),
                    (objects, undecoded, freshness.join(" ")),
                );
            }
            _ => break,
        }
    }
    rows
}

#[test]
fn kd_probe_prints_sane_counts() {
    if !kind_support::enabled("kd_probe_prints_sane_counts") {
        return;
    }
    let kubeconfig = admin_kubeconfig();
    check_kubeconfig(&kubeconfig);
    let home = tempfile::tempdir().expect("temp home");
    let output = Command::new(env!("CARGO_BIN_EXE_kd"))
        .args(["probe", "--context", CONTEXT, "--seconds", "15"])
        .env_clear()
        .env("KUBECONFIG", &kubeconfig)
        .env("HOME", home.path())
        .env("TMPDIR", home.path())
        .env("SHELL", "/bin/sh")
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("kd runs");
    let report = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "kd probe failed:\n{report}\n{errors}"
    );
    eprintln!("{report}");
    assert!(
        report.contains(&format!("context     {CONTEXT}")),
        "{report}"
    );
    assert!(report.contains("connection  connected"), "{report}");
    assert!(report.contains("kubernetes-admin"), "{report}");
    assert!(report.contains("v1.37"), "{report}");
    let rows = kind_rows(&report);
    let expect = |kind: &str, objects: usize| {
        let row = rows
            .get(kind)
            .unwrap_or_else(|| panic!("no {kind} row: {report}"));
        assert_eq!(row.0, objects, "{kind}: {report}");
        assert_eq!(row.1, 0, "{kind}: nothing undecoded");
        assert!(row.2.contains("live"), "{kind}: {}", row.2);
    };
    expect("Pod", kubectl_count("pods", None));
    expect("ExternalSecret", 2);
    expect("SecretStore", 2);
    expect("ClusterSecretStore", 1);
    expect("Secret", kubectl_count("secrets", Some(NS_APP)));
    expect("ConfigMap", kubectl_count("configmaps", Some(NS_APP)));
    // The throwaway store is removed: nothing is left in the temp folders but logs.
    let left: Vec<String> = std::fs::read_dir(home.path())
        .expect("temp home")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("kd-probe-"))
        .collect();
    assert!(left.is_empty(), "throwaway store left behind: {left:?}");
}
