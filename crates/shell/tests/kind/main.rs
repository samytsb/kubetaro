//! The live host and `kd` on a real API server, one module for each subject: the cluster `kd-it`
//! of `tests/kind/it.sh`. Without `KD_IT_KIND=1` every test says that it is skipped, and passes
//! (`kind_support`).
//!
//! They share one cluster, which `kind_pause` and `kind_restart` stop, so one subject runs at a
//! time:
//!
//! ```text
//! KD_IT_KIND=1 KD_IT_TOOLS=helm cargo test --locked -p kd-shell --test kind kind_helm::
//! KD_IT_KIND=1 cargo test --locked -p kd-shell --test kind -- --test-threads=1
//! ```
//!
//! `tests/kind/README.md` says what each subject needs in the cluster and what it covers.

mod kind_support;

mod kind_application_sets;
mod kind_argo;
mod kind_cert_manager;
mod kind_clusters;
mod kind_external_secrets;
mod kind_gatekeeper;
mod kind_helm;
mod kind_incident;
mod kind_keda;
mod kind_kyverno;
mod kind_live;
mod kind_metrics;
mod kind_pause;
mod kind_pods;
mod kind_probe;
mod kind_rbac;
mod kind_restart;
mod kind_rollouts;
mod kind_scaling;
mod kind_trivy;
mod kind_volumes;
mod kind_workloads;
