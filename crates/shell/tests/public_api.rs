//! The public API of kd-shell exposes kd-api types and plain kd-shell structs only, never
//! a kd-core type: the UI sees no Kubernetes type.
//!
//! How it is checked: kd-core may only be named in private modules. Every public module
//! file (and `lib.rs`) must not mention `kd_core` at all, every module that does must be
//! declared without `pub`, and `lib.rs` re-exports nothing from a private module. A
//! public item can then only reach a kd-core type through a public module, which this
//! test reads.

use std::fs;
use std::path::{Path, PathBuf};

/// The modules declared in `lib.rs` with `pub mod`, and those without.
fn declared_modules(lib: &str) -> (Vec<String>, Vec<String>) {
    let mut public = Vec::new();
    let mut private = Vec::new();
    for line in lib.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix("pub mod ")
            .and_then(|rest| rest.strip_suffix(';'))
        {
            public.push(name.to_string());
        } else if let Some(name) = line
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
        {
            private.push(name.to_string());
        }
    }
    (public, private)
}

/// The source files of module `name` (`name.rs`, or every file of `name/`).
fn module_files(source: &Path, name: &str) -> Vec<PathBuf> {
    let file = source.join(format!("{name}.rs"));
    if file.exists() {
        return vec![file];
    }
    let mut files: Vec<PathBuf> = fs::read_dir(source.join(name))
        .expect("module folder")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect();
    files.sort();
    files
}

/// The text of a file without its comments (doc comments may name kd-core).
fn code_only(path: &Path) -> String {
    fs::read_to_string(path)
        .expect("source file")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn no_public_module_names_kd_core() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let lib = code_only(&source.join("lib.rs"));
    let (public, private) = declared_modules(&lib);
    assert!(!public.is_empty() && !private.is_empty());
    assert!(!lib.contains("kd_core"), "lib.rs names kd_core");
    for module in &public {
        for file in module_files(&source, module) {
            let code = code_only(&file);
            assert!(
                !code.contains("kd_core"),
                "public module {} names kd_core",
                file.display()
            );
        }
    }
    for line in lib
        .lines()
        .filter(|line| line.trim_start().starts_with("pub use"))
    {
        for module in &private {
            assert!(
                !line.contains(&format!("{module}::")),
                "lib.rs re-exports from private module {module}: {line}"
            );
        }
    }
    // Every file that names kd_core belongs to a private module.
    let mut kd_core_users = Vec::new();
    for module in &private {
        for file in module_files(&source, module) {
            if code_only(&file).contains("kd_core") {
                kd_core_users.push(module.clone());
            }
        }
    }
    kd_core_users.dedup();
    assert!(kd_core_users.contains(&"live_runtime".to_string()));
}

#[test]
fn public_modules_re_export_nothing_from_private_modules() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (public, private) = declared_modules(&code_only(&source.join("lib.rs")));
    for module in &public {
        for file in module_files(&source, module) {
            for line in code_only(&file).lines().map(str::trim) {
                if !line.starts_with("pub use") && !line.starts_with("pub type") {
                    continue;
                }
                for hidden in &private {
                    assert!(
                        !line.contains(&format!("{hidden}::")),
                        "{} exposes {hidden}: {line}",
                        file.display()
                    );
                }
            }
        }
    }
}
