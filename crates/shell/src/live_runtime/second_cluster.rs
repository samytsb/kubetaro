//! A connection to a cluster that is not the open one, for one reading (S7 and S8 of
//! `docs/behaviour.md`).
//!
//! - It is made like the one of a session: the same kubeconfig files, the same environment and
//!   folders of the plugins, the same approvals file. **A plugin that was not approved never
//!   runs**: the user is asked, with the same request as the context picker.
//! - It leaves nothing behind: no store, no fingerprint, no last context. Whoever drops the
//!   [`ClusterSession`] closes it, and dropping the future of [`connect`] kills the plugin.

use std::sync::Arc;

use kd_api::Code;
use kd_api::codes::{CodeFamily, param};
use kd_api::compare::OtherAccess;
use kd_api::connection::{ConnectionFailure, ConnectionState, PluginApprovalRequest};
use kd_core::auth::{ApprovalStore, AuthOptions, credential_source, exec_approval};
use kd_core::identity::{IdentityCheck, self_subject_review};
use kd_core::live::{AuthProgress, CredentialSource, HasCode, ResolvedEnv};
use tokio::sync::mpsc::UnboundedReceiver;

use super::approvals::FileApprovals;
use super::compare_io::Tell;
use super::io::{
    auth_failure, failed_stderr_tail, identity_failure, is_network_code, transport_to,
};
use super::setup::{self, Target, failure_code};
use super::{Backend, ClusterSession};
use crate::compare::ComparePart;
use crate::live::LiveConfig;

/// What the connection needs, taken from the running session.
pub(super) struct SecondCluster {
    /// Where the kubeconfig files are, and the folders of the plugins.
    pub(super) config: LiveConfig,
    /// The environment of the plugins, and how its `PATH` was read.
    pub(super) env: (ResolvedEnv, Option<String>),
    /// The approvals of the plugins.
    pub(super) approvals: Arc<FileApprovals>,
    /// Where the requests go.
    pub(super) backend: Backend,
}

impl SecondCluster {
    /// `context`, from the kubeconfig as it is on disk now.
    pub(super) fn target(&self, context: &str) -> Result<Target, ConnectionFailure> {
        setup::resolve(&setup::load(&self.config)?, Some(context), None)
    }

    fn options(&self) -> AuthOptions {
        AuthOptions {
            env: self.env.0.clone(),
            extra_path: self.config.settings.extra_path.clone(),
            plugin_timeout: self.config.tuning.plugin_timeout,
            interactive_timeout: self.config.tuning.interactive_timeout,
            approvals: Arc::clone(&self.approvals) as Arc<dyn ApprovalStore>,
            path_source: self.env.1.clone(),
        }
    }
}

/// How `context` would be reached. It reads files only: nothing runs, nothing is contacted.
pub(super) fn look_up(
    second: &SecondCluster,
    context: &str,
) -> Result<OtherAccess, ConnectionFailure> {
    let target = second.target(context)?;
    let approval = exec_approval(&target.spec, &second.options())
        .map_err(|error| auth_failure(&target, &second.env.0, &error, Vec::new()))?;
    Ok(OtherAccess {
        server: target.spec.target.server_for_display(),
        approved: approval.as_ref().is_none_or(|own| own.approved),
        plugin: approval.map(|own| own.plugin),
    })
}

/// Connects to `context`. `answers` brings the fingerprints the user approved, `tell` says each
/// step.
pub(super) async fn connect(
    second: &SecondCluster,
    context: &str,
    answers: UnboundedReceiver<String>,
    tell: &Tell,
) -> Result<ClusterSession, ConnectionFailure> {
    let env = &second.env.0;
    let target = second.target(context)?;
    let options = second.options();
    approve(second, &target, &options, answers, tell).await?;
    let source = credential_source(&target.spec, options)
        .map_err(|error| auth_failure(&target, env, &error, Vec::new()))?;
    let exec = target.spec.auth.exec.as_ref();
    tell(ComparePart::Connecting(ConnectionState::Connecting {
        plugin: exec.map(|exec| exec.plugin_name()),
        stderr_tail: Vec::new(),
    }));
    obtain(&target, env, &*source, tell).await?;
    let transport = transport_to(&second.backend, &target, env, &source)?;
    let user = match self_subject_review(&*transport).await {
        Ok(IdentityCheck::Confirmed(identity)) => Some(identity.username),
        Ok(_) => None,
        Err(error) => {
            let code = error.code();
            // As for a session: a server that does not know the review is still read.
            if is_network_code(code) || code.family() == CodeFamily::Auth {
                return Err(identity_failure(&target, env, &*source, &error));
            }
            None
        }
    };
    Ok(ClusterSession {
        transport,
        context: target.name,
        user,
    })
}

/// Waits until the exec plugin of `target`, if it has one, is approved.
async fn approve(
    second: &SecondCluster,
    target: &Target,
    options: &AuthOptions,
    mut answers: UnboundedReceiver<String>,
    tell: &Tell,
) -> Result<(), ConnectionFailure> {
    let approval = exec_approval(&target.spec, options)
        .map_err(|error| auth_failure(target, &second.env.0, &error, Vec::new()))?;
    let Some(approval) = approval.filter(|own| !own.approved) else {
        return Ok(());
    };
    tell(ComparePart::Approval(PluginApprovalRequest {
        context: target.name.clone(),
        plugin: approval.plugin.clone(),
        program: approval.program.display().to_string(),
        kubeconfig_file: approval.kubeconfig_file.display().to_string(),
        fingerprint: approval.fingerprint.0.clone(),
    }));
    while let Some(fingerprint) = answers.recv().await {
        if fingerprint == approval.fingerprint.0 {
            if let Err(error) = second.approvals.approve(&approval.fingerprint) {
                tracing::warn!(error = %error.kind(), "approval not saved");
            }
            tracing::info!(plugin = %approval.plugin, "exec plugin approved");
            return Ok(());
        }
    }
    let mut failure = failure_code(Code::AuthPluginNotApproved);
    let plugin = (param::PLUGIN.to_string(), approval.plugin);
    failure.params.extend([plugin]);
    Err(failure)
}

/// Obtains the credentials, and says what the plugin prints meanwhile.
async fn obtain(
    target: &Target,
    env: &ResolvedEnv,
    source: &dyn CredentialSource,
    tell: &Tell,
) -> Result<(), ConnectionFailure> {
    let mut progress = source.progress();
    let current = source.current();
    tokio::pin!(current);
    let mut followed = true;
    let result = loop {
        tokio::select! {
            biased;
            result = &mut current => break result,
            changed = progress.changed(), if followed => {
                followed = changed.is_ok();
                let state = state_of(&progress.borrow_and_update());
                if let Some(state) = state {
                    tell(ComparePart::Connecting(state));
                }
            }
        }
    };
    result.map(drop).map_err(|error| {
        let stderr_tail = failed_stderr_tail(source, &error);
        auth_failure(target, env, &error, stderr_tail)
    })
}

/// What a running plugin says. Its failure comes with the result.
fn state_of(progress: &AuthProgress) -> Option<ConnectionState> {
    match progress.clone() {
        AuthProgress::Idle | AuthProgress::Failed { .. } => None,
        AuthProgress::Connecting {
            plugin,
            stderr_tail,
            ..
        } => Some(ConnectionState::Connecting {
            plugin,
            stderr_tail,
        }),
        AuthProgress::Interactive {
            plugin,
            url,
            device_code,
            stderr_tail,
        } => Some(ConnectionState::Interactive {
            plugin,
            url,
            device_code,
            stderr_tail,
        }),
    }
}
