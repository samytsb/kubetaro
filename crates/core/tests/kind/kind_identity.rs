//! Identity, permissions and exec auth against a real API server (the kind cluster
//! `kd-it`): SelfSubjectReview for the admin and for the restricted
//! ServiceAccount, SelfSubjectRulesReview, a real 403 on a cluster-wide watch, and the
//! fake exec plugin of `tests/kind/exec-plugin.sh` (approved: its token reaches the
//! server; not approved: it never runs).
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

use std::sync::Arc;
use std::time::Duration;

use crate::kind_support;
use crate::kind_support::{
    CONTEXT, KindCluster, NS_APP, NS_OTHER, events_until, exec_kubeconfig_with_marker, plugin_runs,
    restricted_kubeconfig, summary,
};
use kd_api::Code;
use kd_core::auth::{AuthOptions, MemoryApprovals, credential_source, exec_approval};
use kd_core::identity::{
    Allowance, IdentityCheck, Refusal, list_watch_hint, self_subject_review,
    self_subject_rules_review, server_version,
};
use kd_core::live::{ApiTransport, HasCode, ResolvedEnv, ResourceSpec, WatchEvent};
use kd_core::transport::{HyperTransport, TransportOptions};
use kd_core::watch::{ListPriority, ListScheduler, StreamingList, WatchConfig, watch};

/// The user name of the restricted ServiceAccount.
const SA_USER: &str = "system:serviceaccount:kd-it-app:kd-it-reader";

/// The confirmed identity of `transport`.
async fn identity_of(transport: &dyn ApiTransport) -> (String, Vec<String>) {
    match self_subject_review(transport).await {
        Ok(IdentityCheck::Confirmed(identity)) => (identity.username, identity.groups),
        other => panic!("SelfSubjectReview: {other:?}"),
    }
}

/// Options of an exec plugin: a minimal PATH (the plugin needs none) and `approvals`.
fn exec_options(approvals: Arc<MemoryApprovals>) -> AuthOptions {
    let mut options = AuthOptions::new(approvals);
    options.env = ResolvedEnv::from_pairs(vec![("PATH".to_string(), "/usr/bin:/bin".to_string())]);
    options.plugin_timeout = Duration::from_secs(10);
    options
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn self_subject_review_names_the_admin_and_the_service_account() {
    if !kind_support::enabled("self_subject_review_names_the_admin_and_the_service_account") {
        return;
    }
    let admin = KindCluster::admin().transport();
    let (user, groups) = identity_of(&*admin).await;
    assert_eq!(user, "kubernetes-admin");
    assert!(
        groups.contains(&"system:authenticated".to_string()),
        "{groups:?}"
    );
    let version = server_version(&*admin).await.expect("/version");
    assert!(version.git_version.starts_with("v1.37"), "{version:?}");

    let restricted = KindCluster::open(&restricted_kubeconfig());
    assert_eq!(restricted.spec.namespace.as_deref(), Some(NS_APP));
    let (user, groups) = identity_of(&*restricted.transport()).await;
    assert_eq!(user, SA_USER);
    for group in [
        "system:authenticated",
        "system:serviceaccounts",
        "system:serviceaccounts:kd-it-app",
    ] {
        assert!(groups.contains(&group.to_string()), "{groups:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rules_review_and_a_real_403_agree() {
    if !kind_support::enabled("the_rules_review_and_a_real_403_agree") {
        return;
    }
    let restricted = KindCluster::open(&restricted_kubeconfig());
    let transport = restricted.transport();
    let rules = self_subject_rules_review(&*transport, NS_APP)
        .await
        .expect("rules review");
    assert_eq!(
        list_watch_hint(&rules, &ResourceSpec::pods()),
        Allowance::Allowed
    );
    assert_eq!(
        list_watch_hint(&rules, &ResourceSpec::external_secrets("v1")),
        Allowance::Allowed
    );
    assert_eq!(
        list_watch_hint(&rules, &ResourceSpec::secrets_metadata()),
        Allowance::Denied
    );
    let other = self_subject_rules_review(&*transport, NS_OTHER)
        .await
        .expect("rules review");
    assert_eq!(
        list_watch_hint(&other, &ResourceSpec::pods()),
        Allowance::Denied
    );

    // The real refusals: cluster-wide Pods and Secrets of kd-it-app.
    for (spec, namespace) in [
        (ResourceSpec::pods(), None),
        (ResourceSpec::secrets_metadata(), Some(NS_APP.to_string())),
    ] {
        let mut stream = watch(
            Arc::clone(&transport),
            Arc::new(ListScheduler::new(6)),
            spec.clone(),
            namespace.clone(),
            WatchConfig {
                streaming_list: StreamingList::Auto,
                priority: ListPriority::Visible,
                ..WatchConfig::default()
            },
        );
        let events = events_until(&mut stream, Duration::from_secs(30), |event| {
            matches!(event, WatchEvent::Error(_) | WatchEvent::InitDone)
        })
        .await;
        match events.last() {
            Some(WatchEvent::Error(failure)) => {
                assert_eq!(failure.code, Code::RbacForbidden, "{failure:?}");
                assert_eq!(failure.http_status, Some(403));
                assert!(!failure.permanent);
            }
            _ => panic!("{} {namespace:?}: {}", spec.plural, summary(&events)),
        }
    }
    // The message of a refusal names the user and gives the can-i command.
    let identity = kd_core::identity::ConfirmedIdentity::new(SA_USER, Vec::new());
    let refusal = Refusal::list_watch(&ResourceSpec::pods(), None, Some(&identity));
    assert_eq!(refusal.code(), Code::RbacForbidden);
    let command = refusal.can_i().command_line(Some(CONTEXT)).expect("can-i");
    eprintln!("can-i command: {command}");
    assert!(
        command.starts_with("kubectl auth can-i list pods"),
        "{command}"
    );
    assert!(
        command.contains(&format!("--context={CONTEXT}")),
        "{command}"
    );
    // The command answers "no" for this user on the real server.
    assert_eq!(run_can_i(&command), "no", "{command}");
    let allowed = Refusal::list_watch(&ResourceSpec::pods(), Some(NS_APP), Some(&identity));
    let command = allowed.can_i().command_line(Some(CONTEXT)).expect("can-i");
    assert_eq!(run_can_i(&command), "yes", "{command}");
}

/// Runs a `kubectl auth can-i ...` command line with the restricted kubeconfig (the
/// command names the context; the kubeconfig is added in front) and returns its answer.
fn run_can_i(command: &str) -> String {
    let mut words = command.split_whitespace();
    assert_eq!(words.next(), Some("kubectl"));
    let output = std::process::Command::new("kubectl")
        .arg("--kubeconfig")
        .arg(restricted_kubeconfig())
        .args(words)
        .output()
        .expect("kubectl runs");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approved_exec_plugin_authenticates_against_the_real_server() {
    if !kind_support::enabled("an_approved_exec_plugin_authenticates_against_the_real_server") {
        return;
    }
    let dir = tempfile::tempdir().expect("temp folder");
    let marker = dir.path().join("runs");
    let cluster = KindCluster::open(&exec_kubeconfig_with_marker(dir.path(), &marker));
    let approvals = Arc::new(MemoryApprovals::default());
    let options = exec_options(Arc::clone(&approvals));
    let approval = exec_approval(&cluster.spec, &options)
        .expect("plugin found")
        .expect("an exec context");
    assert_eq!(approval.plugin, "exec-plugin.sh");
    assert!(!approval.approved);
    use kd_core::auth::ApprovalStore as _;
    approvals.approve(&approval.fingerprint).expect("approved");

    let source = credential_source(&cluster.spec, options).expect("source");
    let transport = HyperTransport::new(
        cluster.spec.target.clone(),
        source,
        TransportOptions::default(),
    )
    .expect("transport");
    let (user, _) = identity_of(&transport).await;
    assert_eq!(user, SA_USER);
    assert_eq!(
        plugin_runs(&marker),
        1,
        "the plugin ran once (its token is cached)"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unapproved_exec_plugin_never_runs() {
    if !kind_support::enabled("an_unapproved_exec_plugin_never_runs") {
        return;
    }
    let dir = tempfile::tempdir().expect("temp folder");
    let marker = dir.path().join("runs");
    let cluster = KindCluster::open(&exec_kubeconfig_with_marker(dir.path(), &marker));
    let options = exec_options(Arc::new(MemoryApprovals::default()));
    let source = credential_source(&cluster.spec, options).expect("source");
    let transport = HyperTransport::new(
        cluster.spec.target.clone(),
        source,
        TransportOptions::default(),
    )
    .expect("transport");
    let error = self_subject_review(&transport)
        .await
        .expect_err("an unapproved plugin gives no credentials");
    assert_eq!(error.code(), Code::AuthPluginNotApproved, "{error:?}");
    assert_eq!(plugin_runs(&marker), 0, "the plugin never ran");
}
