//! The one request of [`crate::new_version`]: it asks GitHub which release is the latest.
//!
//! The transport is the one of the clusters (TLS verified with the roots of the system, the
//! proxy of the resolved environment), without credentials. The request says nothing of the
//! user: no version, no system, a `User-Agent` that is the name of the app alone. Of the
//! answer, only the status and the `Location` header are read.

use std::sync::Arc;
use std::time::Duration;

use http::{Request, header};
use kd_core::live::{ApiTransport, ClusterTarget, StaticCredentialSource};
use kd_core::transport::{HyperTransport, TransportOptions};

use super::io::read_plugin_env;
use crate::live::PluginEnv;
use crate::new_version::{CheckProblem, HOST, LatestRelease, RELEASES, Version};

/// The name of the app, and nothing else.
const USER_AGENT: &str = "kubetaro";

/// From the read of the environment to the answer.
const DEADLINE: Duration = Duration::from_secs(30);

/// GitHub, on the network.
#[derive(Debug)]
pub(crate) struct GitHub {
    env: PluginEnv,
}

impl GitHub {
    pub(crate) fn new(env: PluginEnv) -> GitHub {
        GitHub { env }
    }

    async fn ask(&self) -> Result<Version, CheckProblem> {
        let (env, _source) = read_plugin_env(&self.env).await;
        let options = TransportOptions {
            proxy_env: env.proxy_env(),
            ..TransportOptions::default()
        };
        let transport = HyperTransport::new(
            ClusterTarget::new(HOST),
            Arc::new(StaticCredentialSource::anonymous()),
            options,
        )
        .map_err(|error| CheckProblem::NoAnswer(error.to_string()))?;
        latest(&transport).await
    }
}

impl LatestRelease for GitHub {
    fn latest(&self) -> Result<Version, CheckProblem> {
        block_on(self.ask())
    }
}

/// Runs `asking` on a runtime of its own, at most [`DEADLINE`].
pub(crate) fn block_on(
    asking: impl Future<Output = Result<Version, CheckProblem>>,
) -> Result<Version, CheckProblem> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| CheckProblem::NoAnswer(error.to_string()))?;
    runtime
        .block_on(async { tokio::time::timeout(DEADLINE, asking).await })
        .unwrap_or_else(|_| Err(CheckProblem::NoAnswer(String::from("too long"))))
}

/// The version `transport` names: the tag at the end of the redirection of
/// `releases/latest`, which is not followed.
pub(crate) async fn latest(transport: &dyn ApiTransport) -> Result<Version, CheckProblem> {
    let request = Request::get(format!("{RELEASES}/latest"))
        .header(header::USER_AGENT, USER_AGENT)
        .body(Vec::new())
        .map_err(|error| CheckProblem::NoAnswer(error.to_string()))?;
    let response = transport
        .send(request)
        .await
        .map_err(|error| CheckProblem::NoAnswer(error.to_string()))?;
    if !response.status().is_redirection() {
        return Err(CheckProblem::Status(response.status().as_u16()));
    }
    response
        .headers()
        .get(header::LOCATION)
        .and_then(|location| location.to_str().ok())
        .and_then(|location| location.strip_prefix(HOST)?.strip_prefix(RELEASES))
        .and_then(|page| Version::from_tag(page.strip_prefix("/tag/")?))
        .ok_or(CheckProblem::NoVersion)
}
