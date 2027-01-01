//! kd-core on a real API server, one module for each subject: the cluster `kd-it` of
//! `tests/kind/it.sh`. Without `KD_IT_KIND=1` every test says that it is skipped, and passes
//! (`kind_support`).
//!
//! They share one cluster, so one subject runs at a time:
//!
//! ```text
//! KD_IT_KIND=1 cargo test --locked -p kd-core --test kind kind_watch::
//! KD_IT_KIND=1 cargo test --locked -p kd-core --test kind -- --test-threads=1
//! ```

#[path = "../common/mod.rs"]
mod common;
mod kind_support;

mod kind_eso;
mod kind_golden;
mod kind_identity;
mod kind_watch;
