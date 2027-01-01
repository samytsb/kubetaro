//! The integration tests of kd-shell, one module for each subject: the lock, the settings, the
//! logs, the app folders and the start of the app, on folders of their own.
//!
//! One program for all of them: each program links the crate again. To run one subject:
//!
//! ```text
//! cargo test --locked -p kd-shell --test shell settings::
//! ```
//!
//! What cannot share a process, or a run, has a program of its own:
//!
//! - `processes`: starts other programs, which hold our locks for an instant before they run;
//! - `early_startup`, `never_logged`, `panic_report`: a flag, a log and a panic hook that the
//!   process has once;
//! - `public_api`: reads the sources and links nothing;
//! - `testkit`: its feature, off by default;
//! - `kind_*`: a real cluster, skipped without `KD_IT_KIND=1`.

mod app_startup;
mod catalog_keys;
mod folder_migration;
mod lock;
mod log_files;
mod settings;
