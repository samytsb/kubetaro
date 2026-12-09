//! One kubeconfig context, fully resolved: the output of the `kubeconfig` module and the
//! input of everything else on the live path.

use std::path::PathBuf;

use super::auth_spec::AuthSpec;
use super::target::ClusterTarget;

/// A resolved kubeconfig context (every context is treated as production).
#[derive(Debug, Clone)]
pub struct ContextSpec {
    /// The context name, as shown in the title bar and the picker.
    pub context_name: String,
    /// The name of the kubeconfig cluster entry (also the input of the short cluster
    /// name typed to confirm a dangerous action).
    pub cluster_name: String,
    /// The name of the kubeconfig user entry (not secret; part of the partition key).
    pub user_name: String,
    /// The `namespace` of the context, if any (the first per-namespace watch of the
    /// RBAC fallback).
    pub namespace: Option<String>,
    /// Where to connect.
    pub target: ClusterTarget,
    /// How to authenticate.
    pub auth: AuthSpec,
    /// The kubeconfig file that defined the user entry: relative paths were resolved
    /// against its directory, and the exec approval is bound to it.
    pub user_file: PathBuf,
    /// The whole kubeconfig list that was merged, in order: passed to exec plugins as
    /// `KUBECONFIG`.
    pub kubeconfig_files: Vec<PathBuf>,
}
