//! The integration tests of the app, one module for each subject: pages rendered without a
//! window, keys pressed on them, and live hosts on a cluster held in the process. What several
//! of them use (the app drawn, the readers of its HTML) is in [`support`].
//!
//! One program for all of them: each program links the whole app again. To run one subject:
//!
//! ```text
//! cargo test --locked --test app palette::
//! ```

mod access;
mod application;
mod argo_rollout;
mod changes;
mod checks;
mod clusters;
mod compare;
mod compliance;
mod create;
mod debug_shell;
mod deletion;
mod detail;
mod detail_keys;
mod detail_live;
mod drawer_keys;
mod drawer_live;
mod edit;
mod group;
mod helm;
mod helm_change;
mod helm_live;
mod incident;
mod keyboard;
mod keycaps;
mod live;
mod logs_timing;
mod new_version;
mod node_cron;
mod notify;
mod operate;
mod overview;
mod palette;
mod palette_timing;
mod parity;
mod pod_files;
mod pod_shell;
mod protected;
mod protected_live;
mod reach;
mod rollout;
mod row_menu;
mod saved_forwards;
mod scaling;
mod scans;
mod secret_values;
mod sizing;
mod smoke;
mod support;
mod talk;
mod upgrade;
mod usage;
mod volume_usage;
mod why_keys;
mod write;
