//! The integration tests of kd-core, one module for each subject: the decoders, the store,
//! the chain, the tables, the kinds, the engine, and the live path on a fake API server.
//!
//! One program for all of them: each program links the crate again. To run one subject:
//!
//! ```text
//! cargo test --locked -p kd-core --test engine watch_resume::
//! ```
//!
//! What cannot share a process, or a run, has a program of its own:
//!
//! - `processes`: starts real programs and gives them a few hundred milliseconds;
//! - `decode_*_allocation`: count what the whole process allocates, one test in each;
//! - `windows`: what CI runs on Windows, where the tests above do not;
//! - `kind`: a real cluster, skipped without `KD_IT_KIND=1`.

#[path = "../common/mod.rs"]
mod common;

mod chain_support;
mod e2e_support;
mod engine_support;
mod kinds_support;
mod live_support;
mod table_support;
mod transport_support;
mod watch_support;

mod application;
mod argo_rollout;
mod chain_fixtures;
mod chain_properties;
mod chain_schema;
mod create;
mod decode_eso_fixtures;
mod decode_eso_leak;
mod decode_meta_events;
mod decode_meta_secrets;
mod decode_pod_decode;
mod decode_pod_robustness;
mod decode_pod_status;
mod delete;
mod deletion;
mod detail_live;
mod e2e_leak;
mod e2e_scenarios;
mod edit;
mod engine_changes;
mod engine_channel;
mod engine_clock;
mod engine_detail;
mod engine_issues;
mod engine_leak;
mod engine_replay;
mod engine_snapshot;
mod engine_usage;
mod identity_partition;
mod identity_rbac;
mod identity_review;
mod kinds_access;
mod kinds_cluster;
mod kinds_config;
mod kinds_network;
mod kinds_storage;
mod kinds_workloads;
mod kubeconfig_added;
mod kubeconfig_resolve;
mod kubeconfig_short_names;
mod kubeconfig_sources;
mod model_fixtures;
mod operate;
mod reach;
mod rollout;
mod scaling;
mod store_changes;
mod store_overview;
mod store_recovery;
mod store_replay;
mod store_snapshot;
mod store_volume;
mod table_eso_summary;
mod table_filter;
mod table_freeze;
mod table_live;
mod table_sort;
mod table_view;
mod transport_tls;
mod watch_initial_list;
mod watch_metadata;
mod watch_resume;
mod workload;
