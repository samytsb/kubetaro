//! The in-process clusters behind [`crate::testkit`] (feature `testkit`). Private: this
//! is the part that uses kd-core (`FakeApiServer`, the kubeconfig reader and the exec
//! approval fingerprint), so that the public testkit module names kd-api and kd-shell
//! types only (test `public_api`).
//!
//! A [`Fixture`] is one temporary folder with the fixture kubeconfig, the fake exec
//! plugins and the app folders, and one [`FakeApiServer`] answering the requests of its
//! scenario. Hosts start with `live_runtime::start` and the in-process backend, so the
//! real auth layer, engine, store and watches run.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use kd_api::Kind;
use kd_api::connection::ConnectionState;
use kd_core::auth::{AuthOptions, MemoryApprovals, exec_approval};
use kd_core::decode_meta::{METADATA_MEDIA_TYPE, METADATA_OBJECT_MEDIA_TYPE};
use kd_core::exec_stream::fake::FakeProgram;
use kd_core::kubeconfig::{Kubeconfig, KubeconfigSources};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{HasCode, ResolvedEnv};
use serde_json::{Value, json};

use crate::dataset::{Dataset, DatasetConfig};
use crate::host::{HostError, HostPhase, Waker};
use crate::live::{LiveConfig, LiveHost, LiveTuning, PluginEnv};
use crate::live_runtime::{Backend, start};
use crate::settings::{AppDirs, load_approvals, save_approvals};
use crate::stories::S1_NAMESPACE;
use crate::testkit::{
    BARE_NAMESPACE, BARE_POD, DEVICE_CODE, DEVICE_URL, Scenario, TestkitError, secret_witness,
};

/// The token of the static-token contexts (a witness value: it must never reach a
/// stored file or a log).
const STATIC_TOKEN: &str = "kd-testkit-static-token";

/// The token `kd-fake-plugin` prints once approved.
const PLUGIN_TOKEN: &str = "kd-testkit-exec-token";

/// The identity of the healthy cluster.
const ADMIN_USER: &str = "kind-admin";

/// The longest wait of the hidden first session of a scenario.
const SEED_WAIT: Duration = Duration::from_secs(30);

/// How late the first identity check of [`Scenario::IdentityDifferent`] answers.
const IDENTITY_DELAY: Duration = Duration::from_millis(500);

/// The plugin timeout of [`Scenario::PluginTimeout`].
const SHORT_PLUGIN_TIMEOUT: Duration = Duration::from_secs(2);

/// The namespace cap of [`Scenario::NamespaceCap`].
const SMALL_NAMESPACE_CAP: u32 = 2;

/// The second namespace watched one by one in [`Scenario::RbacLimited`] (after the
/// namespace of the context).
const RBAC_EXTRA_NAMESPACE: &str = "web";

/// The context each scenario opens.
pub(crate) fn context_of(scenario: Scenario) -> &'static str {
    match scenario {
        Scenario::ApprovalPending => "kind-exec",
        Scenario::DeviceCode => "aks-device",
        Scenario::PluginTimeout => "gke-timeout",
        Scenario::ExpiredCredentials => "arn:aws:eks:eu-west-1:123456789012:cluster/payments",
        Scenario::Healthy
        | Scenario::IdentityDifferent
        | Scenario::RbacLimited
        | Scenario::NamespaceCap
        | Scenario::Throttled
        | Scenario::StoreNotice => "kind-s1",
    }
}

/// The fake exec plugins: file name and script. Each one only uses `/bin/sh`
/// built-ins and `sleep` (found on the `PATH` the host gives plugins).
fn plugin_scripts() -> [(&'static str, String); 4] {
    [
        (
            "kd-fake-plugin",
            format!(
                "#!/bin/sh\n\
                 echo 'fetching a token for the test cluster' >&2\n\
                 echo '{{\"apiVersion\":\"client.authentication.k8s.io/v1\",\"kind\":\"ExecCredential\",\"status\":{{\"token\":\"{PLUGIN_TOKEN}\"}}}}'\n"
            ),
        ),
        (
            "kubelogin",
            format!(
                "#!/bin/sh\n\
                 echo 'To sign in, use a web browser to open the page {DEVICE_URL} and enter the code {DEVICE_CODE} to authenticate.' >&2\n\
                 exec sleep 600\n"
            ),
        ),
        (
            "gke-gcloud-auth-plugin",
            String::from(
                "#!/bin/sh\n\
                 echo 'waiting for the metadata server' >&2\n\
                 exec sleep 600\n",
            ),
        ),
        (
            "aws",
            String::from(
                "#!/bin/sh\n\
                 echo 'Error when retrieving token from sso: Token has expired and refresh failed' >&2\n\
                 exit 255\n",
            ),
        ),
    ]
}

/// The fixture kubeconfig, `current` as its current context. Every server is only
/// reached in process.
fn kubeconfig_text(current: &str) -> String {
    format!(
        "# Written by kd_shell::testkit. The servers are never contacted: the host sends\n\
         # its requests to an in-process fake cluster.\n\
         apiVersion: v1\n\
         kind: Config\n\
         current-context: \"{current}\"\n\
         clusters:\n\
         \x20 - name: s1\n\
         \x20   cluster:\n\
         \x20     server: https://k8s.test:6443\n\
         \x20 - name: eks-payments\n\
         \x20   cluster:\n\
         \x20     server: https://payments.eks.test:443\n\
         \x20 - name: aks-shared\n\
         \x20   cluster:\n\
         \x20     server: https://aks-shared.test:443\n\
         \x20 - name: gke-batch\n\
         \x20   cluster:\n\
         \x20     server: https://gke-batch.test:443\n\
         contexts:\n\
         \x20 - name: kind-s1\n\
         \x20   context: {{cluster: s1, user: token-user, namespace: payments}}\n\
         \x20 - name: kind-exec\n\
         \x20   context: {{cluster: s1, user: exec-user, namespace: payments}}\n\
         \x20 - name: aks-device\n\
         \x20   context: {{cluster: aks-shared, user: device-user, namespace: payments}}\n\
         \x20 - name: gke-timeout\n\
         \x20   context: {{cluster: gke-batch, user: timeout-user}}\n\
         \x20 - name: \"arn:aws:eks:eu-west-1:123456789012:cluster/payments\"\n\
         \x20   context: {{cluster: eks-payments, user: aws-user, namespace: payments}}\n\
         \x20 - name: legacy-oidc\n\
         \x20   context: {{cluster: s1, user: oidc-user}}\n\
         users:\n\
         \x20 - name: token-user\n\
         \x20   user:\n\
         \x20     token: {STATIC_TOKEN}\n\
         \x20 - name: exec-user\n\
         \x20   user:\n\
         \x20     exec:\n\
         \x20       apiVersion: client.authentication.k8s.io/v1\n\
         \x20       command: kd-fake-plugin\n\
         \x20       interactiveMode: Never\n\
         \x20       installHint: \"kd-fake-plugin is written by kd_shell::testkit\"\n\
         \x20 - name: device-user\n\
         \x20   user:\n\
         \x20     exec:\n\
         \x20       apiVersion: client.authentication.k8s.io/v1\n\
         \x20       command: kubelogin\n\
         \x20       args: [get-token, --login, devicecode]\n\
         \x20       interactiveMode: IfAvailable\n\
         \x20 - name: timeout-user\n\
         \x20   user:\n\
         \x20     exec:\n\
         \x20       apiVersion: client.authentication.k8s.io/v1\n\
         \x20       command: gke-gcloud-auth-plugin\n\
         \x20       interactiveMode: Never\n\
         \x20 - name: aws-user\n\
         \x20   user:\n\
         \x20     exec:\n\
         \x20       apiVersion: client.authentication.k8s.io/v1\n\
         \x20       command: aws\n\
         \x20       args: [eks, get-token, --cluster-name, payments]\n\
         \x20       env:\n\
         \x20         - name: AWS_PROFILE\n\
         \x20           value: dev\n\
         \x20       interactiveMode: Never\n\
         \x20 - name: oidc-user\n\
         \x20   user:\n\
         \x20     auth-provider:\n\
         \x20       name: oidc\n\
         \x20       config: {{}}\n"
    )
}

/// One scenario: the temporary folder, the fake cluster and the host configuration.
pub(crate) struct Fixture {
    scenario: Scenario,
    /// Removed on drop.
    dir: tempfile::TempDir,
    kubeconfig: PathBuf,
    config: LiveConfig,
    server: FakeApiServer,
    expected_pods: usize,
}

impl fmt::Debug for Fixture {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Fixture")
            .field("scenario", &self.scenario)
            .field("dir", &self.dir.path())
            .finish()
    }
}

impl Fixture {
    /// Writes the folder of `scenario`, builds its cluster and runs its hidden first
    /// session, if it has one.
    pub(crate) fn build(scenario: Scenario) -> Result<Fixture, TestkitError> {
        let dir = tempfile::Builder::new().prefix("kd-testkit-").tempdir()?;
        let root = dir.path().to_path_buf();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin)?;
        for (name, script) in plugin_scripts() {
            write_executable(&bin.join(name), &script)?;
        }
        let context = context_of(scenario);
        let kubeconfig = root.join("kubeconfig.yaml");
        std::fs::write(&kubeconfig, kubeconfig_text(context))?;
        let config = live_config(scenario, &root, &kubeconfig);
        if matches!(
            scenario,
            Scenario::DeviceCode | Scenario::PluginTimeout | Scenario::ExpiredCredentials
        ) {
            approve_plugin(&config)?;
        }

        let start_at = crate::clock::system_now();
        let dataset = Dataset::generate(&DatasetConfig::small(), start_at);
        // The Pods of the dataset and the one of the bare namespace.
        let expected_pods = Objects::of(&dataset).pods.len();
        let server = match scenario {
            Scenario::RbacLimited => rbac_cluster(&dataset),
            Scenario::IdentityDifferent => {
                // The first identity check answers late, so that the first frames show
                // the cache of alice as "identité non confirmée" before it is hidden.
                let server = s1_cluster(&dataset, "bob");
                server.on(
                    RouteMatch::post(REVIEW_PATH),
                    review_response("bob").delay(IDENTITY_DELAY),
                );
                server
            }
            Scenario::Throttled => {
                let server = s1_cluster(&dataset, ADMIN_USER);
                server.on(
                    RouteMatch::get("/api/v1/pods").query("limit", "500"),
                    FakeResponse::kube_status(
                        429,
                        "TooManyRequests",
                        "the server has received too many requests and has asked us to try again later",
                    )
                    .retry_after_seconds(1),
                );
                server
            }
            _ => s1_cluster(&dataset, ADMIN_USER),
        };
        let fixture = Fixture {
            scenario,
            dir,
            kubeconfig,
            config,
            server,
            expected_pods,
        };
        match scenario {
            Scenario::IdentityDifferent => {
                fixture.seed(&s1_cluster(&dataset, "alice"), expected_pods)?;
            }
            Scenario::StoreNotice => {
                fixture.seed(&s1_cluster(&dataset, ADMIN_USER), expected_pods)?;
                corrupt_stores(&fixture.config.dirs.cache.join("partitions"))?;
            }
            _ => {}
        }
        Ok(fixture)
    }

    /// Runs a first session on `server` until its lists are done, then stops it: its
    /// store is the cache of the next start.
    fn seed(&self, server: &FakeApiServer, expected_pods: usize) -> Result<(), TestkitError> {
        let host = start(
            self.config.clone(),
            None,
            Backend::InProcess(Arc::new(server.clone())),
        )?;
        let settled = host.wait_for(SEED_WAIT, |status| {
            status.connection.state == ConnectionState::Connected
                && status.phase == HostPhase::Live
                && status.connection.identity.is_confirmed()
                && status.object_count(Kind::Pod) == expected_pods
        });
        host.shutdown()?;
        if settled {
            Ok(())
        } else {
            Err(TestkitError::SeedTimeout {
                scenario: self.scenario,
                waited: SEED_WAIT,
            })
        }
    }

    /// Starts a host on the cluster, for `context` (the scenario's one by default).
    pub(crate) fn start(
        &self,
        context: Option<&str>,
        waker: Option<Waker>,
    ) -> Result<LiveHost, HostError> {
        let mut config = self.config.clone();
        if let Some(context) = context {
            config.context = Some(context.to_string());
        }
        start(
            config,
            waker,
            Backend::InProcess(Arc::new(self.server.clone())),
        )
    }

    pub(crate) fn scenario(&self) -> Scenario {
        self.scenario
    }

    pub(crate) fn kubeconfig(&self) -> &Path {
        &self.kubeconfig
    }

    pub(crate) fn dirs(&self) -> &AppDirs {
        &self.config.dirs
    }

    pub(crate) fn expected_pods(&self) -> usize {
        self.expected_pods
    }

    pub(crate) fn request_count(&self) -> usize {
        self.server.requests().len()
    }

    pub(crate) fn requests(&self) -> Vec<crate::testkit::RecordedCall> {
        self.server
            .requests()
            .iter()
            .map(|request| crate::testkit::RecordedCall {
                method: request.method.to_string(),
                path: request.path.clone(),
                watch: request.query_value("watch").is_some(),
            })
            .collect()
    }

    pub(crate) fn writes(&self) -> Vec<crate::testkit::RecordedWrite> {
        self.server
            .requests()
            .iter()
            // Every request but a read: the GETs, and the POSTs of the reviews that ask
            // who the user is or what they may do (they change nothing).
            .filter(|request| match request.method {
                http::Method::GET | http::Method::HEAD => false,
                http::Method::POST => !request.path.ends_with("reviews"),
                _ => true,
            })
            .map(|request| crate::testkit::RecordedWrite {
                method: request.method.to_string(),
                path: request.path.clone(),
                query: request.query.clone(),
                content_type: request
                    .headers
                    .get(http::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_string),
                body: String::from_utf8_lossy(&request.body).into_owned(),
            })
            .collect()
    }

    pub(crate) fn serve(&self, path: &str, media_type: Option<&str>, body: &str) {
        let answer = FakeResponse::json(200, body);
        let answer = match media_type {
            Some(media_type) => answer.content_type(media_type),
            None => answer,
        };
        self.server.always(RouteMatch::get(path), answer);
    }

    pub(crate) fn unmatched_requests(&self) -> Vec<String> {
        self.server
            .unmatched()
            .iter()
            .map(|request| format!("{} {}", request.method, request.path))
            .collect()
    }
}

/// The host configuration of `scenario`: the fixture kubeconfig only (no `HOME`, no
/// `KUBECONFIG`), the app folders and the plugin folder of `root`.
fn live_config(scenario: Scenario, root: &Path, kubeconfig: &Path) -> LiveConfig {
    let dirs = AppDirs {
        config: root.join("config"),
        data: root.join("data"),
        cache: root.join("cache"),
        logs: root.join("logs"),
    };
    let mut config = LiveConfig::new(dirs, PluginEnv::Fixed(plugin_env(root)));
    config.kubeconfig_flags = vec![kubeconfig.to_path_buf()];
    config.context = Some(context_of(scenario).to_string());
    // Exec never opens a window nor writes the clipboard in a UI test.
    config.exec = crate::terminal::ExecConfig {
        launcher: crate::terminal::LauncherHandle(std::sync::Arc::new(crate::terminal::NoTerminal)),
        script_dir: Some(root.join("exec")),
        platform: crate::settings::Platform::current(),
    };
    config.tuning = LiveTuning {
        // The fake cluster serves paginated lists only.
        streaming_lists: false,
        ..LiveTuning::default()
    };
    match scenario {
        Scenario::PluginTimeout => config.tuning.plugin_timeout = SHORT_PLUGIN_TIMEOUT,
        Scenario::NamespaceCap => config.settings.namespace_cap = SMALL_NAMESPACE_CAP,
        Scenario::RbacLimited => {
            config.fallback_namespaces = vec![RBAC_EXTRA_NAMESPACE.to_string()];
        }
        _ => {}
    }
    config
}

/// The environment of the fake plugins: their folder first, then the system folders
/// for `sleep`.
fn plugin_env(root: &Path) -> Vec<(String, String)> {
    let path = format!("{}:/usr/bin:/bin", root.join("bin").display());
    vec![("PATH".to_string(), path)]
}

/// Writes a script with mode 0755.
fn write_executable(path: &Path, script: &str) -> std::io::Result<()> {
    std::fs::write(path, script)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Records the approval of the exec plugin of the context of `config`, as if the user
/// had approved it in an earlier session.
fn approve_plugin(config: &LiveConfig) -> Result<(), TestkitError> {
    let sources = KubeconfigSources::resolve(&config.kubeconfig_flags, None, None, &[]);
    let kubeconfig = Kubeconfig::load(&sources)
        .map_err(|error| TestkitError::Kubeconfig { code: error.code() })?;
    let spec = kubeconfig
        .resolve(config.context.as_deref())
        .map_err(|error| TestkitError::Kubeconfig { code: error.code() })?;
    let mut options = AuthOptions::new(Arc::new(MemoryApprovals::default()));
    if let PluginEnv::Fixed(variables) = &config.env {
        options.env = ResolvedEnv::from_pairs(variables.clone());
    }
    let approval = exec_approval(&spec, &options)
        .map_err(|error| TestkitError::Kubeconfig { code: error.code() })?;
    let Some(approval) = approval else {
        return Ok(());
    };
    let file = config.dirs.approvals_file();
    let (mut approvals, _) = load_approvals(&file);
    approvals.insert(&approval.fingerprint.0);
    save_approvals(&file, &approvals)?;
    Ok(())
}

/// Overwrites every store file under `partitions` with bytes that are not SQLite, and
/// removes their WAL files: the next start finds them corrupt.
fn corrupt_stores(partitions: &Path) -> std::io::Result<()> {
    let mut folders = vec![partitions.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "sqlite")
            {
                std::fs::write(&path, "kd-testkit: this is not a SQLite file\n".repeat(64))?;
                for suffix in ["-wal", "-shm"] {
                    let mut sidecar = path.clone().into_os_string();
                    sidecar.push(suffix);
                    let _ = std::fs::remove_file(PathBuf::from(sidecar));
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- fake clusters

/// A list body.
fn list_body(kind: &str, api_version: &str, items: &[Value]) -> String {
    json!({
        "kind": kind,
        "apiVersion": api_version,
        "metadata": {"resourceVersion": "100", "continue": ""},
        "items": items,
    })
    .to_string()
}

/// The SelfSubjectReview path.
const REVIEW_PATH: &str = "/apis/authentication.k8s.io/v1/selfsubjectreviews";

/// The SelfSubjectReview answer for `user`.
fn review_response(user: &str) -> FakeResponse {
    let review = json!({
        "kind": "SelfSubjectReview",
        "apiVersion": "authentication.k8s.io/v1",
        "status": {"userInfo": {"username": user, "groups": ["system:authenticated"]}},
    });
    FakeResponse::json(201, &review.to_string())
}

/// A fake server with the identity of `user`, the version and the ESO discovery.
fn base_server(user: &str) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.always(RouteMatch::post(REVIEW_PATH), review_response(user));
    server.always(
        RouteMatch::get("/version"),
        FakeResponse::json(200, r#"{"major":"1","minor":"33","gitVersion":"v1.33.1"}"#),
    );
    server.always(
        RouteMatch::get("/apis/external-secrets.io"),
        FakeResponse::json(
            200,
            r#"{"kind":"APIGroup","name":"external-secrets.io","versions":[{"groupVersion":"external-secrets.io/v1","version":"v1"}],"preferredVersion":{"groupVersion":"external-secrets.io/v1","version":"v1"}}"#,
        ),
    );
    crate::live_runtime::serve_eso_release(&server, Some("v0.16.2"));
    crate::live_runtime::serve_discovery(&server, true);
    crate::live_runtime::serve_overview_probes(&server);
    server
}

/// Serves `items` as the list of `path` (every time) and a watch that stays open.
fn serve(server: &FakeApiServer, path: &str, kind: &str, api_version: &str, items: &[Value]) {
    server.always(
        RouteMatch::get(path).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let mut response = FakeResponse::json(200, &list_body(kind, api_version, items));
    if kind == "PartialObjectMetadataList" {
        response = response.content_type(METADATA_MEDIA_TYPE);
    }
    server.always(RouteMatch::get(path).query("limit", "500"), response);
}

/// The objects of the dataset, by kind.
struct Objects {
    pods: Vec<Value>,
    lists: Vec<crate::dataset::ListObjects>,
}

impl Objects {
    fn of(dataset: &Dataset) -> Objects {
        let mut pods: Vec<Value> = (0..dataset.pod_count())
            .filter_map(|index| dataset.pod_json(index))
            .collect();
        pods.push(bare_pod());
        Objects {
            pods,
            lists: dataset.small_lists(),
        }
    }

    fn of_kind(&self, kind: Kind) -> Vec<Value> {
        if kind == Kind::Pod {
            return self.pods.clone();
        }
        self.lists
            .iter()
            .find(|list| list.kind == kind)
            .map(|list| list.objects.clone())
            .unwrap_or_default()
    }

    /// The objects of `kind` in `namespace`.
    fn in_namespace(&self, kind: Kind, namespace: &str) -> Vec<Value> {
        self.of_kind(kind)
            .into_iter()
            .filter(|object| namespace_of(object).as_deref() == Some(namespace))
            .collect()
    }

    /// Every namespace of the dataset, S1's first.
    fn namespaces(&self) -> BTreeSet<String> {
        let mut namespaces: BTreeSet<String> = self.pods.iter().filter_map(namespace_of).collect();
        for list in &self.lists {
            namespaces.extend(list.objects.iter().filter_map(namespace_of));
        }
        namespaces.insert(S1_NAMESPACE.to_string());
        namespaces
    }
}

/// The one Pod of [`BARE_NAMESPACE`]: running, owned by nothing, in a namespace with no
/// ExternalSecret (its Secrets are not watched until something makes it interesting).
fn bare_pod() -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": BARE_POD,
            "namespace": BARE_NAMESPACE,
            "uid": "00000000-0000-4000-8000-0000000b0001",
            "creationTimestamp": "2026-01-01T00:00:00Z",
        },
        "spec": {"containers": [{"name": "app", "image": "app:1"}]},
        "status": {"phase": "Running"},
    })
}

/// The namespace of an object.
fn namespace_of(object: &Value) -> Option<String> {
    object["metadata"]["namespace"].as_str().map(str::to_string)
}

/// The ESO API path.
const ESO: &str = "/apis/external-secrets.io/v1";

/// The ESO kinds served per namespace: kind, plural, list kind.
const NAMESPACED_ESO: [(Kind, &str, &str); 2] = [
    (
        Kind::ExternalSecret,
        "externalsecrets",
        "ExternalSecretList",
    ),
    (Kind::SecretStore, "secretstores", "SecretStoreList"),
];

/// Serves the Secret and ConfigMap metadata of every namespace.
fn serve_metadata(server: &FakeApiServer, objects: &Objects) {
    for namespace in objects.namespaces() {
        for (kind, plural) in [(Kind::Secret, "secrets"), (Kind::ConfigMap, "configmaps")] {
            serve(
                server,
                &format!("/api/v1/namespaces/{namespace}/{plural}"),
                "PartialObjectMetadataList",
                "meta.k8s.io/v1",
                &objects.in_namespace(kind, &namespace),
            );
        }
    }
}

/// The GET of each Secret by name: in full with `Accept: application/json` ("Afficher les
/// valeurs", its YAML tab: [`full_secret`]), else in metadata form (the metadata GETs).
/// The route with `accept` goes first: routes match in order. Its `PATCH` (the dry run
/// and the edit of the YAML tab) answers 200 with the object as it was: the fake
/// cluster stores nothing.
fn serve_secret_objects(server: &FakeApiServer, objects: &Objects) {
    for partial in objects.of_kind(Kind::Secret) {
        let (Some(namespace), Some(name)) = (
            namespace_of(&partial),
            partial["metadata"]["name"].as_str().map(str::to_string),
        ) else {
            continue;
        };
        let path = format!("/api/v1/namespaces/{namespace}/secrets/{name}");
        let full = full_secret(&partial).to_string();
        server.always(
            RouteMatch::get(&path).accept("application/json"),
            FakeResponse::json(200, &full),
        );
        server.always(
            RouteMatch::new(http::Method::PATCH, &path),
            FakeResponse::json(200, &full),
        );
        let mut object = partial.clone();
        object["kind"] = json!("PartialObjectMetadata");
        object["apiVersion"] = json!("meta.k8s.io/v1");
        server.always(
            RouteMatch::get(&path),
            FakeResponse::json(200, &object.to_string()).content_type(METADATA_OBJECT_MEDIA_TYPE),
        );
    }
}

/// The full form of the metadata Secret `partial`: its metadata, a resource version, a
/// `last-applied-configuration` witness, and one value per key of `f:data` in its
/// `managedFields` ([`secret_witness`], base64).
fn full_secret(partial: &Value) -> Value {
    use base64::Engine as _;
    let mut metadata = partial["metadata"].clone();
    let name = metadata["name"].as_str().unwrap_or_default().to_string();
    metadata["resourceVersion"] = json!("1");
    metadata["annotations"]["kubectl.kubernetes.io/last-applied-configuration"] =
        json!(format!("kd-witness-last-applied-{name}"));
    let mut data = serde_json::Map::new();
    for field in metadata["managedFields"].as_array().into_iter().flatten() {
        for key in field["fieldsV1"]["f:data"]
            .as_object()
            .into_iter()
            .flat_map(|keys| keys.keys())
            .filter_map(|key| key.strip_prefix("f:"))
        {
            let value = base64::engine::general_purpose::STANDARD
                .encode(secret_witness(&name, key).as_bytes());
            data.insert(key.to_string(), json!(value));
        }
    }
    json!({
        "apiVersion": "v1",
        "kind": "Secret",
        "metadata": metadata,
        "type": "Opaque",
        "data": data,
    })
}

/// The S1 cluster with full rights for `user`: every object of the dataset.
fn s1_cluster(dataset: &Dataset, user: &str) -> FakeApiServer {
    let server = base_server(user);
    serve_shell(&server, None);
    let objects = Objects::of(dataset);
    serve(&server, "/api/v1/pods", "PodList", "v1", &objects.pods);
    for (kind, plural, list_kind) in NAMESPACED_ESO {
        serve(
            &server,
            &format!("{ESO}/{plural}"),
            list_kind,
            "external-secrets.io/v1",
            &objects.of_kind(kind),
        );
    }
    serve(
        &server,
        &format!("{ESO}/clustersecretstores"),
        "ClusterSecretStoreList",
        "external-secrets.io/v1",
        &objects.of_kind(Kind::ClusterSecretStore),
    );
    // The two filtered Event watches.
    server.always(
        RouteMatch::get("/api/v1/events").query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let events = objects.of_kind(Kind::Event);
    let of_external_secrets: Vec<Value> = events
        .iter()
        .filter(|event| event["involvedObject"]["kind"] == "ExternalSecret")
        .cloned()
        .collect();
    let warnings: Vec<Value> = events
        .iter()
        .filter(|event| event["type"] == "Warning")
        .cloned()
        .collect();
    for (selector, items) in [
        ("involvedObject.kind=ExternalSecret", of_external_secrets),
        ("type=Warning", warnings),
    ] {
        server.always(
            RouteMatch::get("/api/v1/events")
                .query("limit", "500")
                .query("fieldSelector", selector),
            FakeResponse::json(200, &list_body("EventList", "v1", &items)),
        );
    }
    // Those of one object, as its detail reads them; most have none.
    let mut of_objects: BTreeMap<(&str, &str), Vec<Value>> = BTreeMap::new();
    for event in &events {
        let involved = &event["involvedObject"];
        if let (Some(namespace), Some(uid)) =
            (involved["namespace"].as_str(), involved["uid"].as_str())
        {
            (of_objects.entry((namespace, uid)).or_default()).push(event.clone());
        }
    }
    for ((namespace, uid), items) in of_objects {
        server.always(
            RouteMatch::get(&format!("/api/v1/namespaces/{namespace}/events"))
                .query("fieldSelector", &format!("involvedObject.uid={uid}")),
            FakeResponse::json(200, &list_body("EventList", "v1", &items)),
        );
    }
    for namespace in objects.namespaces() {
        server.always(
            RouteMatch::get(&format!("/api/v1/namespaces/{namespace}/events"))
                .query("limit", "500"),
            FakeResponse::json(200, &list_body("EventList", "v1", &[])),
        );
    }
    serve_metadata(&server, &objects);
    serve_secret_objects(&server, &objects);
    crate::live_runtime::serve_namespaces(&server, objects.namespaces());
    server
}

/// The ExternalSecrets of `namespace` as the generic browser lists them (a `Table`
/// with the metadata of each object, `includeObject=Metadata`), so that a test can open
/// their generic table (custom resources) in a namespace the engine does not watch.
/// The watch of that table is the hanging watch of [`serve`].
fn serve_eso_table(server: &FakeApiServer, namespace: &str, items: &[Value]) {
    let path = format!("{ESO}/namespaces/{namespace}/externalsecrets");
    // Registered first: a watch carries `includeObject` too, and routes match in order.
    server.always(
        RouteMatch::get(&path).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let rows: Vec<Value> = items
        .iter()
        .map(|object| {
            let metadata = &object["metadata"];
            json!({
                "cells": [metadata["name"], "SecretSynced", "True"],
                "object": {
                    "kind": "PartialObjectMetadata",
                    "apiVersion": "meta.k8s.io/v1",
                    "metadata": {
                        "name": metadata["name"],
                        "namespace": metadata["namespace"],
                        "uid": metadata["uid"],
                        "resourceVersion": "100",
                        "creationTimestamp": metadata["creationTimestamp"],
                    },
                },
            })
        })
        .collect();
    let table = json!({
        "kind": "Table",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "100"},
        "columnDefinitions": [
            {"name": "Name", "type": "string", "format": "name", "priority": 0},
            {"name": "Status", "type": "string", "priority": 0},
            {"name": "Ready", "type": "string", "priority": 0},
        ],
        "rows": rows,
    });
    server.always(
        RouteMatch::get(&path).query("includeObject", "Metadata"),
        FakeResponse::json(200, &table.to_string()),
    );
}

/// A 403 `Status` for a cluster-wide list or watch of `resource` by `user`.
fn forbidden(resource: &str, user: &str) -> FakeResponse {
    FakeResponse::kube_status(
        403,
        "Forbidden",
        &format!(
            "{resource} is forbidden: User \"{user}\" cannot list resource \"{resource}\" at the cluster scope"
        ),
    )
}

/// A 403 `Status` for the GET of `resource` `name` in `namespace` by `user`.
fn forbidden_get(resource: &str, name: &str, namespace: &str, user: &str) -> FakeResponse {
    FakeResponse::kube_status(
        403,
        "Forbidden",
        &format!(
            "{resource} \"{name}\" is forbidden: User \"{user}\" cannot get resource \"{resource}\" in API group \"\" in the namespace \"{namespace}\""
        ),
    )
}

/// The exec of the S1 Pod: a small shell, or a refusal for `refused`.
fn serve_shell(server: &FakeApiServer, refused: Option<&str>) {
    let pod = crate::stories::s1_pod();
    let (namespace, name) = (pod.namespace.unwrap_or_default(), pod.name);
    let answer = match refused {
        Some(user) => forbidden_get("pods/exec", &name, &namespace, user),
        None => FakeResponse::exec(FakeProgram::shell()),
    };
    let path = format!("/api/v1/namespaces/{namespace}/pods/{name}/exec");
    server.always(RouteMatch::get(&path), answer);
}

/// The S1 cluster for the limited user `dev`: no cluster-wide list or watch at all,
/// every namespaced kind readable namespace by namespace; no Secret can be read by
/// name (its full GET and its metadata GET both answer 403, as a real `get` refusal).
fn rbac_cluster(dataset: &Dataset) -> FakeApiServer {
    let user = "dev";
    let server = base_server(user);
    serve_shell(&server, Some(user));
    let objects = Objects::of(dataset);
    for (path, resource) in [
        ("/api/v1/pods".to_string(), "pods"),
        (format!("{ESO}/externalsecrets"), "externalsecrets"),
        (format!("{ESO}/secretstores"), "secretstores"),
        (format!("{ESO}/clustersecretstores"), "clustersecretstores"),
        ("/api/v1/events".to_string(), "events"),
    ] {
        server.always(RouteMatch::get(&path), forbidden(resource, user));
    }
    // The Namespaces cannot be listed either: the namespace token offers those seen.
    server.always(
        RouteMatch::get("/api/v1/namespaces").query("includeObject", "Metadata"),
        forbidden("namespaces", user),
    );
    for namespace in objects.namespaces() {
        serve(
            &server,
            &format!("/api/v1/namespaces/{namespace}/pods"),
            "PodList",
            "v1",
            &objects.in_namespace(Kind::Pod, &namespace),
        );
        serve_eso_table(
            &server,
            &namespace,
            &objects.in_namespace(Kind::ExternalSecret, &namespace),
        );
        for (kind, plural, list_kind) in NAMESPACED_ESO {
            serve(
                &server,
                &format!("{ESO}/namespaces/{namespace}/{plural}"),
                list_kind,
                "external-secrets.io/v1",
                &objects.in_namespace(kind, &namespace),
            );
        }
        // Per-namespace Event watches are the Warning ones.
        let warnings: Vec<Value> = objects
            .in_namespace(Kind::Event, &namespace)
            .into_iter()
            .filter(|event| event["type"] == "Warning")
            .collect();
        serve(
            &server,
            &format!("/api/v1/namespaces/{namespace}/events"),
            "EventList",
            "v1",
            &warnings,
        );
    }
    serve_metadata(&server, &objects);
    for partial in objects.of_kind(Kind::Secret) {
        let (Some(namespace), Some(name)) = (
            namespace_of(&partial),
            partial["metadata"]["name"].as_str().map(str::to_string),
        ) else {
            continue;
        };
        server.always(
            RouteMatch::get(&format!("/api/v1/namespaces/{namespace}/secrets/{name}")),
            forbidden_get("secrets", &name, &namespace, user),
        );
    }
    server
}
