//! End-to-end tests of the live host over an in-process fake cluster
//! (`FakeApiServer`): the fixture kubeconfig of `tests/fixtures/live/`, a fake exec
//! plugin written into a temp folder, the real auth layer, the real watches and the
//! real engine. No socket, no real kubeconfig, no real cluster.
//!
//! - S1: the objects of the generated dataset served through lists and watches give the
//!   explicit S1 rows and S1 chains (and their French sentences), after the plugin was
//!   approved; every request carries the plugin token, and Secrets are read per
//!   namespace in metadata form only.
//! - The story chains (multi-track, S4) and the ESO summary of a live session read as
//!   planned.
//! - A UI that never reads its events never blocks the live engine.
//! - A 410 during a watch relists the scope.
//! - A half-open watch makes its scope "possibly stale".
//! - A refused cluster-wide watch is tried again: once it lists, the per-namespace
//!   fallback stops and its limit goes; while it stays refused (its list or only its
//!   watch), nothing the user sees changes and the log gets one warning, across a
//!   wake-up too, which also leaves a refused fallback watch alone. A refused Warning
//!   Event watch is tried again the same way, without starting the ESO Event watch
//!   over; once it lists, the ESO Event watch lists again once. While it is refused,
//!   the Event fallback lists again after an ESO Event list,
//!   and a namespace that leaves the fallback plan loses its Warning Events.
//! - The store moves to the sub-partition of the confirmed identity: the next start
//!   shows the cache at once, and another identity hides it.
//! - A plugin that fails when the auth layer runs it again on a 401 shows its stderr, its
//!   re-login command and the context in every failed banner.
//! - "Annuler" and shutdown are read while the plugin of a "Réessayer" runs, and "Annuler"
//!   while the auth layer runs the plugin again on a 401.
//! - A shutdown never waits for the ESO discovery.
//! - A host that is not the app (`kd probe`) dates no opening for the picker.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering as AtomicOrdering;
use std::time::{Duration, Instant};

use kd_api::chain::{ChainDocument, ChainOutcome, TrackSeverity};
use kd_api::codes::param;
use kd_api::connection::{ConnectionEvent, ConnectionState, IdentityStatus};
use kd_api::{Code, Command, ConnectionCommand, Event, Freshness, Kind, ObjectKey, ViewCell};
use kd_catalog::Catalog;
use kd_core::decode_meta::METADATA_MEDIA_TYPE;
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::protected_tests::{CAPTURING, capture_turn, captured_logs};
use super::{Backend, start};
use crate::dataset::{Dataset, DatasetConfig};
use crate::host::{CommandSender, EventReceiver, HostError, HostPhase, HostStatus};
use crate::live::{LiveConfig, LiveHost, LiveTuning, PluginEnv};
use crate::settings::AppDirs;
use crate::{generation_of, stories};

/// The token the fake plugin prints.
const PLUGIN_TOKEN: &str = "kd-witness-exec-token";

/// The static token of `token-context` in the fixture.
const STATIC_TOKEN: &str = "kd-witness-static-token";

/// Values that must never reach the store files.
const WITNESSES: [&str; 4] = [
    PLUGIN_TOKEN,
    STATIC_TOKEN,
    "kd-witness-plugin-arg",
    "kd-witness-plugin-env",
];

/// The longest wait of a test step.
pub(super) const STEP: Duration = Duration::from_secs(30);

/// The SelfSubjectReview the host sends first.
const REVIEW_PATH: &str = "/apis/authentication.k8s.io/v1/selfsubjectreviews";

/// The fixture kubeconfig.
fn kubeconfig() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/live/kubeconfig.yaml")
}

/// The `ExecCredential` the fake plugin prints, with [`PLUGIN_TOKEN`].
pub(super) fn plugin_credential() -> String {
    format!(
        "{{\"apiVersion\":\"client.authentication.k8s.io/v1\",\"kind\":\"ExecCredential\",\"status\":{{\"token\":\"{PLUGIN_TOKEN}\"}}}}"
    )
}

/// A temp folder with the app folders and the fake exec plugin.
pub(super) struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp folder");
        std::fs::create_dir_all(dir.path().join("bin")).expect("bin folder");
        let fixture = Fixture { dir };
        fixture.set_plugin(&format!(
            "echo 'fetching a token for the test cluster' >&2\n\
             echo '{}'\n",
            plugin_credential()
        ));
        fixture
    }

    /// Writes `body` as the script of `kd-fake-plugin` (`/bin/sh`).
    pub(super) fn set_plugin(&self, body: &str) {
        let plugin = self.bin_dir().join("kd-fake-plugin");
        std::fs::write(&plugin, format!("#!/bin/sh\n{body}")).expect("plugin script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o755))
                .expect("plugin mode");
        }
    }

    /// The folder of the fake programs (the `PATH` of the configuration).
    pub(super) fn bin_dir(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    /// The root of the temp folder.
    pub(super) fn root(&self) -> &Path {
        self.dir.path()
    }

    fn dirs(&self) -> AppDirs {
        let root = self.dir.path();
        AppDirs {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
            logs: root.join("logs"),
        }
    }

    /// The configuration of the fixture kubeconfig, with `context`.
    pub(super) fn config(&self, context: Option<&str>) -> LiveConfig {
        let bin = self.dir.path().join("bin").display().to_string();
        let mut config = LiveConfig::new(
            self.dirs(),
            PluginEnv::Fixed(vec![("PATH".to_string(), bin)]),
        );
        config.kubeconfig_flags = vec![kubeconfig()];
        config.context = context.map(str::to_string);
        config.tuning = LiveTuning {
            streaming_lists: false,
            ..LiveTuning::default()
        };
        config
    }

    /// Every byte of every file under the cache and data folders.
    pub(super) fn stored_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut folders = vec![self.dir.path().join("cache"), self.dir.path().join("data")];
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if let Ok(content) = std::fs::read(&path) {
                    bytes.extend(content);
                }
            }
        }
        bytes
    }
}

/// A list body.
pub(super) fn list_body(kind: &str, api_version: &str, items: &[Value]) -> String {
    json!({
        "kind": kind,
        "apiVersion": api_version,
        "metadata": {"resourceVersion": "100", "continue": ""},
        "items": items,
    })
    .to_string()
}

/// A fake API server with identity, version and discovery answers.
pub(super) fn fake_server(user: &str, eso: bool) -> FakeApiServer {
    fake_server_with(user, eso, false)
}

/// [`fake_server`], whose discovery also lists the Argo CD and cert-manager CRDs when
/// `crds`.
pub(super) fn fake_server_with(user: &str, eso: bool, crds: bool) -> FakeApiServer {
    let server = FakeApiServer::new();
    let review = json!({
        "kind": "SelfSubjectReview",
        "apiVersion": "authentication.k8s.io/v1",
        "status": {"userInfo": {"username": user, "groups": ["system:authenticated"]}},
    });
    server.always(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::json(201, &review.to_string()),
    );
    server.always(
        RouteMatch::get("/version"),
        FakeResponse::json(200, r#"{"major":"1","minor":"33","gitVersion":"v1.33.1"}"#),
    );
    let discovery = if eso {
        FakeResponse::json(
            200,
            r#"{"kind":"APIGroup","name":"external-secrets.io","versions":[{"groupVersion":"external-secrets.io/v1","version":"v1"}],"preferredVersion":{"groupVersion":"external-secrets.io/v1","version":"v1"}}"#,
        )
    } else {
        FakeResponse::kube_status(
            404,
            "NotFound",
            "the server could not find the requested resource",
        )
    };
    server.always(RouteMatch::get("/apis/external-secrets.io"), discovery);
    if eso {
        super::serve_eso_release(&server, Some("v0.16.2"));
    }
    super::kinds_io::serve_discovery_with(&server, eso, crds);
    super::kinds_io::serve_namespaces(&server, ["default", "payments", "web"]);
    super::overview_io::serve_overview_probes(&server);
    server
}

/// Serves `items` as the list of `path` (every time) and a watch that stays open.
pub(super) fn serve(
    server: &FakeApiServer,
    path: &str,
    kind: &str,
    api_version: &str,
    items: &[Value],
) {
    server.always(
        RouteMatch::get(path).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let body = list_body(kind, api_version, items);
    let mut response = FakeResponse::json(200, &body);
    if kind == "PartialObjectMetadataList" {
        response = response.content_type(METADATA_MEDIA_TYPE);
    }
    server.always(RouteMatch::get(path).query("limit", "500"), response);
}

/// Serves the two filtered Event lists.
pub(super) fn serve_events(server: &FakeApiServer, events: &[Value]) {
    server.always(
        RouteMatch::get("/api/v1/events").query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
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
}

/// The namespace of an object.
fn namespace_of(object: &Value) -> Option<String> {
    object["metadata"]["namespace"].as_str().map(str::to_string)
}

/// The S1 cluster: every object of the small dataset generated at `start`.
fn s1_cluster(dataset: &Dataset) -> FakeApiServer {
    s1_cluster_as(dataset, "kind-admin")
}

/// [`s1_cluster`] where SelfSubjectReview answers `user`.
fn s1_cluster_as(dataset: &Dataset, user: &str) -> FakeApiServer {
    s1_cluster_with(dataset, user, false)
}

/// [`s1_cluster_as`], with the Argo CD and cert-manager CRDs served when `crds`.
fn s1_cluster_with(dataset: &Dataset, user: &str, crds: bool) -> FakeApiServer {
    let server = fake_server_with(user, true, crds);
    let lists = dataset.small_lists();
    let objects = |kind: Kind| -> Vec<Value> {
        lists
            .iter()
            .find(|list| list.kind == kind)
            .map(|list| list.objects.clone())
            .unwrap_or_default()
    };
    let pods: Vec<Value> = (0..dataset.pod_count())
        .filter_map(|index| dataset.pod_json(index))
        .collect();
    serve(&server, "/api/v1/pods", "PodList", "v1", &pods);
    let eso = "/apis/external-secrets.io/v1";
    serve(
        &server,
        &format!("{eso}/externalsecrets"),
        "ExternalSecretList",
        "external-secrets.io/v1",
        &objects(Kind::ExternalSecret),
    );
    serve(
        &server,
        &format!("{eso}/secretstores"),
        "SecretStoreList",
        "external-secrets.io/v1",
        &objects(Kind::SecretStore),
    );
    serve(
        &server,
        &format!("{eso}/clustersecretstores"),
        "ClusterSecretStoreList",
        "external-secrets.io/v1",
        &objects(Kind::ClusterSecretStore),
    );
    serve_events(&server, &objects(Kind::Event));
    let mut namespaces: BTreeSet<String> = pods.iter().filter_map(namespace_of).collect();
    namespaces.insert(stories::S1_NAMESPACE.to_string());
    for namespace in namespaces {
        for (kind, plural) in [(Kind::Secret, "secrets"), (Kind::ConfigMap, "configmaps")] {
            let items: Vec<Value> = objects(kind)
                .into_iter()
                .filter(|object| namespace_of(object).as_deref() == Some(&namespace))
                .collect();
            serve(
                &server,
                &format!("/api/v1/namespaces/{namespace}/{plural}"),
                "PartialObjectMetadataList",
                "meta.k8s.io/v1",
                &items,
            );
        }
    }
    server
}

/// Starts a live host over `server`.
pub(super) fn start_live(config: LiveConfig, server: &FakeApiServer) -> LiveHost {
    start(config, None, Backend::InProcess(Arc::new(server.clone()))).expect("live host starts")
}

/// Approves the plugin the host asks for.
pub(super) fn approve_plugin(host: &LiveHost) {
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.status().connection
    );
    let request = host.connection().approval.expect("approval request");
    assert_eq!(request.plugin, "kd-fake-plugin");
    assert!(request.program.ends_with("bin/kd-fake-plugin"));
    assert!(matches!(
        host.connection().state,
        ConnectionState::AwaitingApproval { .. }
    ));
    host.answer(ConnectionCommand::ApprovePlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
}

/// Waits until the host is connected, every list is done, and `ready` holds.
pub(super) fn wait_live(host: &LiveHost, mut ready: impl FnMut(&HostStatus) -> bool) {
    let ok = host.wait_for(STEP, |status| {
        status.connection.state == ConnectionState::Connected
            && status.phase == HostPhase::Live
            && ready(status)
    });
    assert!(ok, "not live: {:?}", host.status());
}

/// The row of `key` in the Pods view.
fn pod_row(view: &ViewCell<kd_api::PodRow>, key: &ObjectKey) -> kd_api::PodRow {
    let snapshot = view.load();
    snapshot
        .window(0, snapshot.row_count())
        .find(|row| !row.deleted && &row.key == key)
        .cloned()
        .unwrap_or_else(|| panic!("no row for {key:?}"))
}

/// The ExternalSecret rows shown (not deleted).
fn external_secret_rows(
    view: &ViewCell<kd_api::ExternalSecretRow>,
) -> Vec<kd_api::ExternalSecretRow> {
    let snapshot = view.load();
    snapshot
        .window(0, snapshot.row_count())
        .filter(|row| !row.deleted)
        .cloned()
        .collect()
}

/// Asks for the chain of `start` and waits for it.
fn chain_of(
    pods: &ViewCell<kd_api::PodRow>,
    events: &EventReceiver,
    commands: &CommandSender,
    start: &ObjectKey,
) -> Box<ChainDocument> {
    events.drain();
    commands
        .send(
            generation_of(&pods.load()),
            Command::RequestChain {
                start: start.clone(),
            },
        )
        .expect("command sent");
    let deadline = Instant::now() + STEP;
    while Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(100))
            && let Event::ChainUpdated { chain } = message.body
            && &chain.start == start
        {
            return chain;
        }
    }
    panic!("no chain for {start:?}");
}

/// "Kind namespace/name" of each node of the main track, cause first.
fn main_track(chain: &ChainDocument) -> Vec<String> {
    chain.tracks[0]
        .nodes
        .iter()
        .map(|id| {
            let object = &chain.nodes[*id as usize].object;
            format!(
                "{} {}/{}",
                object.kind.as_str(),
                object.namespace.as_deref().unwrap_or("-"),
                object.name
            )
        })
        .collect()
}

/// Asserts that a rendered text is complete: no raw placeholder, no `?` marker.
fn assert_complete(text: &str) {
    assert!(!text.trim().is_empty(), "empty text");
    assert!(!text.contains('{'), "raw placeholder in {text}");
    assert!(!text.contains('?'), "missing parameter in {text}");
}

#[test]
fn s1_through_the_live_host_reads_secrets_per_namespace_and_gives_its_chains() {
    let fixture = Fixture::new();
    let start_at = crate::clock::system_now();
    let dataset = Dataset::generate(&DatasetConfig::small(), start_at);
    let server = s1_cluster(&dataset);
    let expected_secrets = dataset
        .small_lists()
        .iter()
        .find(|list| list.kind == Kind::Secret)
        .map_or(0, |list| list.objects.len());

    let host = start_live(fixture.config(None), &server);
    let contexts = host.contexts();
    assert_eq!(contexts.len(), 4);
    let current: Vec<&str> = contexts
        .iter()
        .filter(|context| context.current)
        .map(|context| context.name.as_str())
        .collect();
    assert_eq!(current, ["kind-s1"]);
    approve_plugin(&host);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == dataset.pod_count()
            && status.object_count(Kind::ExternalSecret) == 43
            && status.object_count(Kind::Secret) == expected_secrets
            && status.object_count(Kind::ConfigMap) >= 1
            && status.freshness(Kind::Event, None) == Some(&Freshness::Live)
    });
    let status = host.status();
    assert_eq!(
        status.connection.identity,
        IdentityStatus::Confirmed {
            user: "kind-admin".to_string(),
            groups: vec!["system:authenticated".to_string()],
        }
    );
    assert_eq!(status.connection.context.as_deref(), Some("kind-s1"));
    assert_eq!(status.connection.server_version.as_deref(), Some("v1.33.1"));
    assert!(
        status.freshness(Kind::Secret, Some(stories::S1_NAMESPACE)) == Some(&Freshness::Live),
        "{:?}",
        status.scopes
    );

    // Every request carried the token of the plugin, and nothing went unanswered.
    server.assert_all_authorized();
    assert!(
        server
            .requests()
            .iter()
            .all(|request| request.bearer_is(PLUGIN_TOKEN))
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    // Secrets are listed in metadata form only, and watched per namespace only: without
    // the generic Secrets page opened, the session never lists them cluster-wide, not
    // even for the overview.
    assert!(server.requests_to("/api/v1/secrets").is_empty());
    let secret_lists: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|request| request.path.ends_with("/secrets") || request.path.contains("/secrets/"))
        .collect();
    assert!(!secret_lists.is_empty());
    for request in &secret_lists {
        assert!(
            request.path.starts_with("/api/v1/namespaces/"),
            "{}",
            request.path
        );
        if request.query_value("watch").is_none() {
            assert_eq!(request.accept(), Some(METADATA_MEDIA_TYPE));
        }
        // A list or a watch of Secrets is metadata only; and this session never asks
        // for the values of a Secret (only "Afficher les valeurs" and the YAML tab of a
        // Secret send a plain `application/json` GET).
        if request.path.ends_with("/secrets") {
            assert!(
                request
                    .accept()
                    .is_some_and(|accept| accept.contains("as=PartialObjectMetadata")),
                "{} {:?}",
                request.path,
                request.accept()
            );
        }
        assert_ne!(
            request.accept(),
            Some("application/json"),
            "{}",
            request.path
        );
    }

    // The S1 rows, as planned: the Pod cannot start, every ExternalSecret is shown.
    let s1_pod = pod_row(&host.pods(), &stories::s1_pod());
    assert_eq!(s1_pod.status, "CreateContainerConfigError");
    assert_eq!(
        (s1_pod.ready.ready, s1_pod.ready.total, s1_pod.restarts),
        (0, 1, 0)
    );
    let external_secrets = external_secret_rows(&host.external_secrets());
    assert_eq!(external_secrets.len(), 43);
    let s1_external_secret = external_secrets
        .iter()
        .find(|row| row.key == stories::s1_external_secret())
        .expect("the S1 ExternalSecret row");
    assert_eq!(
        s1_external_secret.state,
        kd_api::rows::EsoSyncState::Failing
    );

    // The S1 ExternalSecret chain blames the denied store.
    let chain = chain_of(
        &host.pods(),
        &host.events(),
        &host.commands(),
        &stories::s1_external_secret(),
    );
    assert_eq!(chain.outcome, ChainOutcome::Anomaly);
    assert_eq!(chain.tracks[0].rule, Code::RuleStoreNotReady);
    assert_eq!(
        main_track(&chain),
        [
            "SecretStore payments/vault-backend",
            "ExternalSecret payments/db-credentials",
        ]
    );

    // The S1 Pod chain reads store, ExternalSecret, Secret, Pod.
    let pod_chain = chain_of(
        &host.pods(),
        &host.events(),
        &host.commands(),
        &stories::s1_pod(),
    );
    assert_eq!(pod_chain.outcome, ChainOutcome::Anomaly);
    assert_eq!(pod_chain.tracks[0].rule, Code::RuleKeyMissingSyncFailed);
    assert!(
        pod_chain
            .tracks
            .iter()
            .any(|track| track.rule == Code::RuleKeyMissingSyncFailed),
        "{pod_chain:?}"
    );
    assert_eq!(
        main_track(&pod_chain),
        [
            "SecretStore payments/vault-backend",
            "ExternalSecret payments/db-credentials",
            "Secret payments/db-credentials",
            "Pod payments/api-7d9f8c6b5-4xk2p",
        ]
    );
    let reasons: Vec<Code> = pod_chain.tracks[0]
        .nodes
        .iter()
        .map(|id| pod_chain.nodes[*id as usize].reason)
        .collect();
    assert_eq!(
        reasons,
        [
            Code::ReasonStoreNotReady,
            Code::ReasonSyncFailed,
            Code::ReasonKeyAbsent,
            Code::ReasonCreateContainerConfigError,
        ]
    );
    let pod = &pod_chain.nodes[*pod_chain.tracks[0].nodes.last().expect("start") as usize];
    assert_eq!(
        pod.raw_message.as_deref(),
        Some(stories::S1_KUBELET_MESSAGE)
    );
    assert!(pod_chain.label.all_live);
    // The first line of each raw box: the raw reason given by the cluster.
    let condition_reasons: Vec<Option<&str>> = pod_chain.tracks[0]
        .nodes
        .iter()
        .map(|id| pod_chain.nodes[*id as usize].condition_reason.as_deref())
        .collect();
    assert_eq!(
        condition_reasons,
        [
            Some("ValidationFailed"),
            Some("SecretSyncedError"),
            None,
            Some("CreateContainerConfigError"),
        ]
    );

    // Both S1 chains read as French text without a missing parameter.
    let catalog = Catalog::french_utc();
    let now = host.now();
    for chain in [&chain, &pod_chain] {
        let title = catalog.start_heading(&chain.start).joined();
        assert!(title.starts_with("Pourquoi "), "{title}");
        for node in &chain.nodes {
            assert_complete(&catalog.node_sentence(node, now));
            assert_complete(&catalog.node_label(node, now));
        }
        for edge in &chain.edges {
            assert_complete(&catalog.edge_label(edge));
        }
        for track in &chain.tracks {
            // The badge of a track is the label of its rule with the cause's parameters.
            let cause = &chain.nodes[track.nodes[0] as usize];
            assert_complete(&catalog.label(track.rule, &cause.params, now));
        }
        assert!(!chain.fixes.is_empty(), "S1 proposes fixes");
        for fix in &chain.fixes {
            assert_complete(&catalog.fix_text(fix, Some("kind-s1"), now));
        }
        assert_complete(&catalog.global_label(&chain.label, now));
    }
    let cause = &pod_chain.nodes[pod_chain.tracks[0].nodes[0] as usize];
    assert_eq!(
        catalog.node_sentence(cause, now),
        "Le store est en erreur\u{a0}: ESO ne peut plus lire le provider"
    );
    let sentences: Vec<String> = pod_chain
        .nodes
        .iter()
        .map(|node| catalog.node_sentence(node, now))
        .collect();
    let key_sentence = "La clé password est absente\u{a0}: \
                        la synchro de l'ExternalSecret qui l'écrit est en échec";
    assert!(
        sentences.iter().any(|sentence| sentence == key_sentence),
        "{sentences:?}"
    );

    host.shutdown().expect("live host stops");
    let stored = fixture.stored_bytes();
    assert!(!stored.is_empty(), "the store was written");
    for witness in WITNESSES {
        assert!(
            !stored
                .windows(witness.len())
                .any(|window| window == witness.as_bytes()),
            "{witness} reached a stored file"
        );
    }
}

/// The story chains of a live session over the S1 cluster read as planned, with the
/// French strings of their parity pass: the multi-track Pod (a key its ExternalSecret
/// does not map, and its pull Secret as another lead), the S4 Pod (ready, with a stale
/// Secret behind it); and the ESO summary counts the stores.
#[test]
fn the_story_chains_of_a_live_session_read_as_planned() {
    let fixture = Fixture::new();
    let start_at = crate::clock::system_now();
    let dataset = Dataset::generate(&DatasetConfig::small(), start_at);
    let server = s1_cluster(&dataset);
    let expected_secrets = dataset
        .small_lists()
        .iter()
        .find(|list| list.kind == Kind::Secret)
        .map_or(0, |list| list.objects.len());
    let host = start_live(fixture.config(None), &server);
    approve_plugin(&host);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == dataset.pod_count()
            && status.object_count(Kind::ExternalSecret) == 43
            && status.object_count(Kind::Secret) == expected_secrets
            && status.freshness(Kind::Secret, Some(stories::S1_NAMESPACE)) == Some(&Freshness::Live)
            && status.freshness(Kind::ConfigMap, Some(stories::S1_NAMESPACE))
                == Some(&Freshness::Live)
            && status.freshness(Kind::Event, None) == Some(&Freshness::Live)
    });

    // The ESO summary once every list is in: S1, the 40 ExternalSecrets of the bench and
    // the two stories; the S1 SecretStore (denied) and the bench ClusterSecretStore.
    let events = host.events();
    let deadline = Instant::now() + STEP;
    let mut last = None;
    while Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(100))
            && let Event::EsoSummaryUpdated { kpis, .. } = message.body
        {
            let settled = kpis.total == 43 && kpis.stores_total == 2;
            last = Some(kpis);
            if settled {
                break;
            }
        }
    }
    let kpis = last.expect("an ESO summary");
    assert_eq!(kpis.total, 43);
    assert_eq!((kpis.stores_total, kpis.stores_in_error), (2, 1));

    let catalog = Catalog::french_utc();
    let now = host.now();

    // Multi-track: the key the ExternalSecret does not map, then the pull Secret.
    let multi = chain_of(
        &host.pods(),
        &host.events(),
        &host.commands(),
        &stories::multi_track_pod(),
    );
    assert_eq!(multi.outcome, ChainOutcome::Anomaly);
    assert_eq!(multi.tracks.len(), 2, "{:#?}", multi.tracks);
    assert_eq!(multi.tracks[0].rule, Code::RuleKeyUnmapped);
    assert_eq!(multi.tracks[0].severity, TrackSeverity::Error);
    assert_eq!(
        main_track(&multi),
        [
            "ExternalSecret payments/gateway-credentials",
            "Secret payments/gateway-credentials",
            "Pod payments/checkout-5c7d9b8f4-h2x7m",
        ]
    );
    let other = &multi.tracks[1];
    assert_eq!(other.rule, Code::RuleImagePullSecret);
    assert_eq!(other.severity, TrackSeverity::Warning);
    let cause = &multi.nodes[other.nodes[0] as usize];
    assert_eq!(
        cause.object,
        ObjectKey::namespaced(Kind::Secret, "payments", stories::MULTI_PULL_SECRET)
    );
    // The ConfigMap is read and fine: a healthy node outside every track.
    let config_map = multi
        .nodes
        .iter()
        .find(|node| node.object.kind == Kind::ConfigMap)
        .expect("ConfigMap node");
    assert_eq!(config_map.object.name, stories::MULTI_CONFIG_MAP);
    assert_eq!(config_map.reason, Code::ReasonHealthy);
    assert!(
        multi
            .tracks
            .iter()
            .all(|track| !track.nodes.contains(&config_map.id))
    );
    // Two sibling Pods, both failing.
    assert_eq!(multi.groups.len(), 1);
    assert_eq!(multi.groups[0].members.len(), 2);
    let start = multi
        .nodes
        .iter()
        .find(|node| node.object == multi.start)
        .expect("start node");
    assert_eq!(
        start.raw_message.as_deref(),
        Some(stories::MULTI_KUBELET_MESSAGE)
    );
    assert_eq!(
        start.condition_reason.as_deref(),
        Some("CreateContainerConfigError")
    );
    // Its French strings: the title names the Pod in mono, "Autres pistes (1)" lists the
    // pull Secret warning with a complete sentence.
    let heading = catalog.chain_heading(&multi);
    assert_eq!(heading.mono, stories::MULTI_PODS[0]);
    assert_complete(&heading.before);
    assert_eq!(
        catalog.other_leads(multi.tracks.len() - 1),
        "Autres pistes (1)"
    );
    for track in &multi.tracks[1..] {
        assert_complete(&catalog.track_sentence(&multi, track, now));
    }
    let cause = &multi.nodes[multi.tracks[0].nodes[0] as usize];
    assert_eq!(catalog.open_button(Some(cause)), "Ouvrir l'ExternalSecret");
    for node in &multi.nodes {
        assert_complete(&catalog.raw_box_head(node, now));
    }
    assert!(
        catalog
            .raw_box_head(start, now)
            .starts_with("CreateContainerConfigError")
    );
    let group = &multi.groups[0];
    assert_eq!(catalog.group_hidden(group.members.len() - 1), "1 masqué");

    // S4: a warning on a ready Pod, the store as the cause.
    let s4 = chain_of(
        &host.pods(),
        &host.events(),
        &host.commands(),
        &stories::s4_pod(),
    );
    assert_eq!(s4.outcome, ChainOutcome::Anomaly);
    assert_eq!(s4.tracks.len(), 1, "{:#?}", s4.tracks);
    assert_eq!(s4.tracks[0].rule, Code::RuleSecretStale);
    assert_eq!(s4.tracks[0].severity, TrackSeverity::Warning);
    assert_eq!(
        main_track(&s4),
        [
            "SecretStore payments/vault-backend",
            "ExternalSecret payments/session-keys",
            "Secret payments/session-keys",
            "Pod payments/worker-6b8d5f7c9-m4p7z",
        ]
    );
    let start = s4
        .nodes
        .iter()
        .find(|node| node.object == s4.start)
        .expect("start node");
    assert_eq!(start.reason, Code::ReasonHealthy);
    assert_eq!(
        catalog.chain_heading(&s4).joined(),
        "Ce Pod est Ready, avec un avertissement"
    );
    let cause = &s4.nodes[s4.tracks[0].nodes[0] as usize];
    assert_eq!(catalog.open_button(Some(cause)), "Ouvrir le SecretStore");
    assert!(
        catalog
            .raw_box_head(cause, now)
            .starts_with("ValidationFailed · ")
    );
    host.shutdown().expect("live host stops");
}

/// A UI that never reads its events (a tiny channel that nobody drains) never blocks the
/// live engine: it keeps loading and counts the overflows, the channel stays full,
/// commands still go through, the status keeps moving, the host stops at once, and a
/// kept sender then says the host stopped.
#[test]
fn a_ui_that_never_reads_events_does_not_block_the_live_engine() {
    let fixture = Fixture::new();
    let dataset = Dataset::generate(&DatasetConfig::small(), crate::clock::system_now());
    let server = s1_cluster(&dataset);
    let config = LiveConfig {
        event_capacity: 2,
        ..fixture.config(None)
    };
    let host = start_live(config, &server);
    approve_plugin(&host);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == dataset.pod_count()
            && status.object_count(Kind::ExternalSecret) == 43
    });
    let status = host.status();
    assert!(status.channel_overflows > 0, "{status:?}");
    assert_eq!(host.events().len(), 2, "the channel stays full");
    let commands = host.commands();
    let generation = generation_of(&host.pods().load());
    commands
        .send(
            generation,
            Command::RequestChain {
                start: stories::s1_pod(),
            },
        )
        .expect("commands still go through");
    let ticked = host.status().now;
    assert!(host.wait_for(STEP, |status| status.now > ticked + 100));
    let stopping = Instant::now();
    host.shutdown().expect("clean shutdown");
    let stopped_in = stopping.elapsed();
    assert!(stopped_in < Duration::from_secs(1), "{stopped_in:?}");
    let sent = commands.send(
        generation,
        Command::RequestChain {
            start: stories::s1_pod(),
        },
    );
    assert_eq!(sent, Err(HostError::Stopped));
}

/// A Pod of the small dataset, by index.
pub(super) fn dataset_pods(count: usize) -> Vec<Value> {
    let start_at = crate::clock::system_now();
    let dataset = Dataset::generate(&DatasetConfig::small(), start_at);
    (0..count)
        .filter_map(|index| dataset.pod_json(index))
        .collect()
}

/// A cluster without ESO: Pods only, empty Events.
pub(super) fn pods_cluster(user: &str, pods: &[Value]) -> FakeApiServer {
    let server = fake_server(user, false);
    serve(&server, "/api/v1/pods", "PodList", "v1", pods);
    serve_events(&server, &[]);
    server
}

/// The keys of the rows of the Pods view.
fn pod_names(host: &LiveHost) -> BTreeSet<String> {
    let snapshot = host.pods().load();
    snapshot
        .window(0, snapshot.row_count())
        .filter(|row| !row.deleted)
        .map(|row| row.key.name.clone())
        .collect()
}

/// The names of `pods`.
fn names(pods: &[Value]) -> BTreeSet<String> {
    pods.iter()
        .filter_map(|pod| pod["metadata"]["name"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn a_410_during_the_watch_relists_the_pods() {
    let fixture = Fixture::new();
    let pods = dataset_pods(8);
    let server = fake_server("dev", false);
    serve_events(&server, &[]);
    let path = "/api/v1/pods";
    // First list: Pods 0 to 4. The watch answers 410 Gone at once; the relist gives
    // Pods 2 to 7.
    server.on(
        RouteMatch::get(path).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "v1", &pods[..5])),
    );
    server.always(
        RouteMatch::get(path).query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "v1", &pods[2..])),
    );
    let gone = json!({
        "kind": "Status", "apiVersion": "v1", "status": "Failure",
        "reason": "Expired", "code": 410, "message": "too old resource version",
    });
    server.on(
        RouteMatch::get(path).query("watch", "true"),
        FakeResponse::watch()
            .event_after(Duration::from_millis(300), "ERROR", &gone.to_string())
            .then_hang(),
    );
    server.always(
        RouteMatch::get(path).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );

    let host = start_live(fixture.config(Some("token-context")), &server);
    let expected = names(&pods[2..]);
    let relisted = host.wait_for(STEP, |status| {
        status
            .errors
            .iter()
            .any(|error| error.code == Code::WatchRelist)
            && status.freshness(Kind::Pod, None) == Some(&Freshness::Live)
    });
    assert!(relisted, "{:?}", host.status());
    assert!(
        host.wait_for(STEP, |_| pod_names(&host) == expected),
        "{:?}",
        pod_names(&host)
    );
    let lists = server
        .requests_to(path)
        .iter()
        .filter(|request| request.query_value("limit").is_some())
        .count();
    assert_eq!(lists, 2, "one list, then one relist");
    assert!(
        server
            .requests()
            .iter()
            .all(|request| request.bearer_is(STATIC_TOKEN))
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

#[test]
fn a_half_open_watch_makes_its_scope_possibly_stale() {
    let fixture = Fixture::new();
    let pods = dataset_pods(3);
    // The watch connection opens and then never sends a byte (a half-open
    // connection); every resume does the same.
    let server = pods_cluster("dev", &pods);
    let mut config = fixture.config(Some("token-context"));
    config.tuning.watch_timeout_seconds = 1;
    config.tuning.deadline_margin = Duration::from_millis(500);
    let host = start_live(config, &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 3);
    let stale = host.wait_for(STEP, |status| {
        matches!(
            status.freshness(Kind::Pod, None),
            Some(Freshness::PossiblyStale { .. })
        )
    });
    assert!(stale, "{:?}", host.status().scopes);
    let status = host.status();
    assert!(
        status
            .errors
            .iter()
            .any(|error| error.code == Code::WatchUnreachable && error.kind == Some(Kind::Pod)),
        "{:?}",
        status.errors
    );
    // The cached rows stay shown.
    assert_eq!(pod_names(&host), names(&pods));
    host.shutdown().expect("host stops");
}

fn no_route() -> TransportError {
    TransportError::Unreachable {
        server: "127.0.0.1:6443".to_string(),
        reason: "connection refused".to_string(),
    }
}

fn unreachable() -> FakeResponse {
    FakeResponse::fail(no_route())
}

/// Neither a list nor a watch of `path` reaches the server.
fn cut(server: &FakeApiServer, path: &str) {
    for (name, value) in [("watch", "true"), ("limit", "500")] {
        server.always(RouteMatch::get(path).query(name, value), unreachable());
    }
}

/// The watches of `path` that open from now on last until the channel says `true`.
fn lasts_until(server: &FakeApiServer, path: &str, end: &watch::Receiver<bool>) {
    let opened = FakeResponse::watch().then_fail_on(end.clone(), no_route());
    server.always(RouteMatch::get(path).query("watch", "true"), opened);
}

#[test]
fn a_cluster_that_no_watch_reaches_is_offline_until_one_does() {
    let fixture = Fixture::new();
    let pods = dataset_pods(3);
    let server = pods_cluster("dev", &pods);
    let (end_pods, pods_end) = watch::channel(false);
    let (end_events, events_end) = watch::channel(false);
    lasts_until(&server, "/api/v1/pods", &pods_end);
    lasts_until(&server, "/api/v1/events", &events_end);
    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 3);
    cut(&server, "/api/v1/pods");
    end_pods.send_replace(true);
    let lost = |status: &HostStatus| {
        status
            .errors
            .iter()
            .filter(|error| error.kind == Some(Kind::Pod))
            .count()
            >= 3
    };
    assert!(host.wait_for(STEP, lost), "{:?}", host.status().errors);
    assert!(!host.connection().unreachable, "the Events are still read");

    for selector in ["involvedObject.kind=ExternalSecret", "type=Warning"] {
        server.always(
            RouteMatch::get("/api/v1/events")
                .query("limit", "500")
                .query("fieldSelector", selector),
            unreachable(),
        );
    }
    cut(&server, "/api/v1/events");
    end_events.send_replace(true);
    assert!(host.wait_for(STEP, |status| status.connection.unreachable));
    assert_eq!(host.connection().state, ConnectionState::Connected);
    assert_eq!(pod_names(&host), names(&pods), "the cache stays");

    serve(&server, "/api/v1/pods", "PodList", "v1", &pods);
    serve_events(&server, &[]);
    assert!(host.wait_for(STEP, |status| !status.connection.unreachable));
    host.shutdown().expect("host stops");
}

#[test]
fn a_cluster_that_did_not_say_its_kinds_is_asked_again() {
    let fixture = Fixture::new();
    let server = pods_cluster("dev", &[]);
    server.always(
        RouteMatch::get("/apis"),
        FakeResponse::kube_status(500, "InternalError", "not now"),
    );
    let host = start_live(fixture.config(Some("token-context")), &server);
    let kinds = host.kinds();
    wait_until("a discovery that failed", || kinds.load().failure.is_some());
    assert!(kinds.load().discovered_at.is_none());
    super::kinds_io::serve_discovery_with(&server, false, true);
    wait_until("the kinds", || kinds.load().discovered_at.is_some());
    let served = kinds.load();
    assert_eq!(served.failure, None);
    assert!(served.kinds.iter().any(|kind| kind.group == "argoproj.io"));
    host.shutdown().expect("host stops");
}

/// The discovery of External Secrets failed when the session started: the cluster is asked
/// again, and what it says takes the place of the failure.
#[test]
fn external_secrets_are_looked_for_again_after_a_failure() {
    use kd_api::issues::IssueSource;

    const ESO_PATH: &str = "/apis/external-secrets.io";
    let not_now = || FakeResponse::kube_status(500, "InternalError", "not now");

    // Not installed: nothing of it is missing any more.
    let fixture = Fixture::new();
    let server = pods_cluster("dev", &[]);
    server.on(RouteMatch::get(ESO_PATH), not_now());
    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| {
        status.freshness(Kind::Pod, None) == Some(&Freshness::Live)
    });
    let events = host.events();
    host.commands()
        .send(generation_of(&host.pods().load()), Command::SubscribeIssues)
        .expect("command sent");
    let failed = std::cell::Cell::new(false);
    let is_failed = || {
        while let Some(message) = events.try_recv() {
            if let Event::IssuesUpdated { issues } = message.body {
                failed.set(issues.failed.contains(&IssueSource::ExternalSecrets));
            }
        }
        failed.get()
    };
    wait_until("a source that failed", is_failed);
    wait_until("no such source", || !is_failed());
    let eso = |status: &HostStatus| {
        let scopes = status.scopes.iter();
        let mut kinds = scopes.map(|scope| scope.kind);
        kinds.any(|kind| matches!(kind, Kind::ExternalSecret | Kind::ClusterSecretStore))
    };
    assert!(host.wait_for(STEP, |status| !eso(status)));
    host.shutdown().expect("host stops");

    // Installed, in an older version than the one tried meanwhile.
    let fixture = Fixture::new();
    let server = pods_cluster("dev", &[]);
    server.on(RouteMatch::get(ESO_PATH), not_now());
    let group = r#"{"kind":"APIGroup","versions":[{"version":"v1beta1"}]}"#;
    server.always(RouteMatch::get(ESO_PATH), FakeResponse::json(200, group));
    let api_version = "external-secrets.io/v1beta1";
    let path = format!("/apis/{api_version}/externalsecrets");
    serve(&server, &path, "ExternalSecretList", api_version, &[]);
    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| {
        status.freshness(Kind::ExternalSecret, None) == Some(&Freshness::Live)
    });
    host.shutdown().expect("host stops");
}

#[test]
fn the_store_follows_the_confirmed_identity() {
    let fixture = Fixture::new();
    let pods = dataset_pods(4);

    // First session: alice's lists are stored in her sub-partition.
    let server = pods_cluster("alice", &pods);
    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 4);
    assert!(matches!(
        host.connection().identity,
        IdentityStatus::Confirmed { ref user, .. } if user == "alice"
    ));
    host.shutdown().expect("host stops");

    // Second session: the cache is shown before any connection, then confirmed.
    let server = pods_cluster("alice", &[]);
    server.on(
        RouteMatch::post("/apis/authentication.k8s.io/v1/selfsubjectreviews"),
        FakeResponse::json(
            201,
            r#"{"status":{"userInfo":{"username":"alice","groups":["system:authenticated"]}}}"#,
        )
        .delay(Duration::from_millis(500)),
    );
    let host = start_live(fixture.config(Some("token-context")), &server);
    assert_eq!(
        pod_names(&host),
        names(&pods),
        "the snapshot is the first frame"
    );
    assert_eq!(host.connection().identity, IdentityStatus::Unconfirmed);
    assert!(host.wait_for(STEP, |status| matches!(
        &status.connection.identity,
        IdentityStatus::Confirmed { user, .. } if user == "alice"
    )));
    // Her new lists are empty: the cache is emptied too.
    wait_live(&host, |status| status.object_count(Kind::Pod) == 0);
    host.shutdown().expect("host stops");

    // Third session: bob gets another sub-partition; alice's cache is hidden.
    let server = pods_cluster("bob", &pods[..1]);
    let host = start_live(fixture.config(Some("token-context")), &server);
    assert_eq!(
        pod_names(&host).len(),
        0,
        "alice's cache was emptied by her lists"
    );
    wait_live(&host, |status| {
        matches!(&status.connection.identity, IdentityStatus::Different { user, .. } if user == "bob")
            && status.object_count(Kind::Pod) == 1
    });
    assert!(
        host.wait_for(STEP, |_| pod_names(&host) == names(&pods[..1])),
        "{:?}",
        pod_names(&host)
    );
    host.shutdown().expect("host stops");
    let partitions = fixture.dir.path().join("cache/partitions");
    let stores = std::fs::read_dir(&partitions)
        .expect("partitions")
        .flatten()
        .flat_map(|partition| std::fs::read_dir(partition.path()).into_iter().flatten())
        .flatten()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "sqlite")
        })
        .count();
    assert_eq!(stores, 2, "one store per confirmed identity");
}

/// "Réessayer" in a running session runs the plugin again, for example after a login as
/// somebody else: the session of another user starts over, with a store of its own.
#[test]
fn new_credentials_of_another_user_start_a_session_of_their_own() {
    let fixture = Fixture::new();
    let pods = dataset_pods(4);
    let server = pods_cluster("bob", &pods[..1]);
    // alice signs in, then renews her credentials once.
    for _ in 0..2 {
        server.on(
            RouteMatch::post(REVIEW_PATH),
            FakeResponse::json(
                201,
                r#"{"status":{"userInfo":{"username":"alice","groups":["system:authenticated"]}}}"#,
            ),
        );
    }
    server.on(
        RouteMatch::get("/api/v1/pods").query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "v1", &pods)),
    );
    let host = start_live(fixture.config(None), &server);
    approve_plugin(&host);
    wait_live(&host, |status| {
        status.connection.identity.user() == Some("alice") && status.object_count(Kind::Pod) == 4
    });

    host.events().drain();
    host.answer(ConnectionCommand::Retry).expect("answer sent");
    let states = states_until(&host, |state| *state == ConnectionState::Connected);
    assert!(
        !states.contains(&ConnectionState::Starting),
        "her own session goes on: {states:?}"
    );

    host.answer(ConnectionCommand::Retry).expect("answer sent");
    wait_live(&host, |status| {
        matches!(
            &status.connection.identity,
            IdentityStatus::Different { user, .. } if user == "bob"
        ) && status.object_count(Kind::Pod) == 1
    });
    assert!(
        host.wait_for(STEP, |_| pod_names(&host) == names(&pods[..1])),
        "{:?}",
        pod_names(&host)
    );
    host.shutdown().expect("host stops");
}

#[test]
fn a_rejected_plugin_never_runs_and_contexts_are_read_without_network() {
    let fixture = Fixture::new();
    let server = pods_cluster("dev", &[]);
    let host = start_live(fixture.config(None), &server);
    assert!(host.wait_for(STEP, |status| status.connection.approval.is_some()));
    let request = host.connection().approval.expect("approval request");
    host.answer(ConnectionCommand::RejectPlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
    assert!(host.wait_for(STEP, |status| matches!(
        &status.connection.state,
        ConnectionState::Failed { failure } if failure.code == Code::AuthPluginNotApproved
    )));
    assert!(
        server.requests().is_empty(),
        "nothing was sent without credentials"
    );
    host.shutdown().expect("host stops");

    let list = crate::live::read_contexts(&fixture.config(None));
    assert_eq!(list.files, vec![kubeconfig()]);
    assert_eq!(list.current.as_deref(), Some("kind-s1"));
    let entry = |name: &str| {
        list.contexts
            .iter()
            .find(|context| context.name == name)
            .cloned()
            .expect("context")
    };
    assert_eq!(entry("kind-s1").server, "k8s.test:6443");
    assert_eq!(
        entry("kind-s1").auth,
        crate::AuthKind::Exec {
            plugin: "kd-fake-plugin".to_string()
        }
    );
    assert_eq!(
        entry("arn:aws:eks:eu-west-1:123456789012:cluster/payments").short_name,
        "payments"
    );
    assert_eq!(entry("legacy-oidc").auth, crate::AuthKind::Oidc);
    assert_eq!(entry("token-context").auth, crate::AuthKind::Token);
}

#[test]
fn a_kind_refused_in_every_fallback_namespace_is_unreadable() {
    // Found on the kind cluster: a kind refused cluster-wide and in every namespace of
    // its fallback plan was shown as "Vue limitée à 1 namespace (droits)", as if it
    // were read there. It is "non lisible".
    // Its Pod refusals would be counted by the tests of the refusal logs.
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve_events(&server, &[]);
    let refused = || {
        FakeResponse::kube_status(
            403,
            "Forbidden",
            "pods is forbidden: User \"dev\" cannot list resource \"pods\"",
        )
    };
    server.always(RouteMatch::get("/api/v1/pods"), refused());
    server.always(
        RouteMatch::get("/api/v1/namespaces/payments/pods"),
        refused(),
    );
    let mut config = fixture.config(Some("token-context"));
    config.fallback_namespaces = vec!["payments".to_string()];
    let host = start_live(config, &server);
    let unreadable = host.wait_for(STEP, |status| {
        status.connection.limits.iter().any(|limit| {
            limit.kind == Kind::Pod
                && matches!(
                    &limit.reason,
                    kd_api::connection::AccessLimitReason::Unreadable { can_i: Some(command), .. }
                        if command.contains("--namespace=payments")
                )
        })
    });
    assert!(unreadable, "{:?}", host.status().connection.limits);
    let pod_limits = host
        .status()
        .connection
        .limits
        .iter()
        .filter(|limit| limit.kind == Kind::Pod)
        .count();
    assert_eq!(
        pod_limits, 1,
        "the unreadable limit replaced the limited view"
    );
    host.shutdown().expect("host stops");
}

/// A Pod of `namespace` for the fallback tests.
fn fallback_pod(namespace: &str, name: &str, number: u64) -> Value {
    json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {"name": name, "namespace": namespace,
            "uid": format!("00000000-0000-4000-8000-{number:012x}")},
        "spec": {"containers": [{"name": "app", "image": "app:1"}]},
        "status": {"phase": "Running"},
    })
}

/// A 403 answer to a request about `resource` by `dev`.
fn refused(resource: &str) -> FakeResponse {
    FakeResponse::kube_status(
        403,
        "Forbidden",
        &format!("{resource} is forbidden: User \"dev\" cannot list resource \"{resource}\""),
    )
}

/// The number of LIST requests to `path`.
fn lists_to(server: &FakeApiServer, path: &str) -> usize {
    server
        .requests_to(path)
        .iter()
        .filter(|request| request.query_value("limit").is_some())
        .count()
}

/// The number of watch requests to `path`.
fn watches_to(server: &FakeApiServer, path: &str) -> usize {
    server
        .requests_to(path)
        .iter()
        .filter(|request| request.query_value("watch").is_some())
        .count()
}

/// The number of Event LIST requests with the field selector `selector`.
fn event_lists(server: &FakeApiServer, selector: &str) -> usize {
    server
        .requests_to("/api/v1/events")
        .iter()
        .filter(|request| {
            request.query_value("limit").is_some()
                && request.query_value("fieldSelector").as_deref() == Some(selector)
        })
        .count()
}

/// The limits of `kind` in `status`.
fn limits_of(status: &HostStatus, kind: Kind) -> Vec<kd_api::connection::AccessLimit> {
    status
        .connection
        .limits
        .iter()
        .filter(|limit| limit.kind == kind)
        .cloned()
        .collect()
}

/// The limits sent as events (`AccessLimited`) among `messages`.
fn limit_events(messages: Vec<kd_api::EventMessage>) -> Vec<kd_api::connection::AccessLimit> {
    messages
        .into_iter()
        .filter_map(|message| match message.body {
            Event::Connection {
                change: ConnectionEvent::AccessLimited { limit },
            } => Some(limit),
            _ => None,
        })
        .collect()
}

/// The recent errors of the cluster-wide scope of `kind`.
fn cluster_wide_errors(status: &HostStatus, kind: Kind) -> usize {
    status
        .errors
        .iter()
        .filter(|error| error.kind == Some(kind) && error.namespace.is_none())
        .count()
}

/// Waits until `done` holds, checking every 50 ms; panics with `what` after [`STEP`].
pub(super) fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + STEP;
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Starts keeping the log lines; returns where the lines of the caller start. Hold
/// [`capture_turn`] first.
fn start_capture() -> usize {
    let start = captured_logs()
        .lock()
        .map(|buffer| buffer.len())
        .unwrap_or_default();
    CAPTURING.store(true, AtomicOrdering::SeqCst);
    start
}

/// Stops keeping the log lines; returns the lines about `resource` logged since `start`.
fn stop_capture(start: usize, resource: &str) -> Vec<String> {
    CAPTURING.store(false, AtomicOrdering::SeqCst);
    let logged = captured_logs()
        .lock()
        .map(|buffer| buffer.get(start..).unwrap_or_default().to_vec())
        .unwrap_or_default();
    let field = format!("resource={resource} ");
    String::from_utf8_lossy(&logged)
        .lines()
        .filter(|line| line.contains(&field))
        .map(str::to_string)
        .collect()
}

/// The lines among `lines` at `level` that hold `message`.
fn count_lines(lines: &[String], level: &str, message: &str) -> usize {
    lines
        .iter()
        .filter(|line| line.contains(level) && line.contains(message))
        .count()
}

#[test]
fn a_refused_cluster_wide_watch_is_tried_again_and_ends_the_fallback() {
    // A transient 403 (a restarting API server, a webhook authorizer): Pods are watched
    // in `payments` with "Vue limitée", ClusterSecretStores are "non lisible". The
    // refused watches are tried again; once they list, the per-namespace watch stops,
    // both limits go, and the cluster-wide scopes are live.
    use kd_api::connection::AccessLimitReason;

    // Its Pod refusal would be counted by the tests of the refusal logs.
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = fake_server("dev", true);
    serve_events(&server, &[]);
    let pods = [
        fallback_pod("payments", "api-0", 1),
        fallback_pod("web", "front-0", 2),
    ];
    server.on(
        RouteMatch::get("/api/v1/pods").query("limit", "500"),
        refused("pods"),
    );
    serve(&server, "/api/v1/pods", "PodList", "v1", &pods);
    serve(
        &server,
        "/api/v1/namespaces/payments/pods",
        "PodList",
        "v1",
        &pods[..1],
    );
    let eso = "/apis/external-secrets.io/v1";
    for (plural, list_kind) in [
        ("externalsecrets", "ExternalSecretList"),
        ("secretstores", "SecretStoreList"),
    ] {
        serve(
            &server,
            &format!("{eso}/{plural}"),
            list_kind,
            "external-secrets.io/v1",
            &[],
        );
    }
    let stores = format!("{eso}/clustersecretstores");
    server.on(
        RouteMatch::get(&stores).query("limit", "500"),
        refused("clustersecretstores"),
    );
    serve(
        &server,
        &stores,
        "ClusterSecretStoreList",
        "external-secrets.io/v1",
        &[],
    );
    let mut config = fixture.config(Some("token-context"));
    config.fallback_namespaces = vec!["payments".to_string()];
    // The refused watches are tried again 1.5 to 3 s later instead of 30 to 60 s.
    config.tuning.refusal_retry = Duration::from_secs(3);
    let host = start_live(config, &server);
    let events = host.events();

    let back = host.wait_for(STEP, |status| {
        status.connection.limits.is_empty()
            && status.freshness(Kind::Pod, None) == Some(&Freshness::Live)
            && status.freshness(Kind::ClusterSecretStore, None) == Some(&Freshness::Live)
            && status.freshness(Kind::Pod, Some("payments")).is_none()
            && status.object_count(Kind::Pod) == 2
    });
    assert!(back, "{:?}", host.status());
    // On the way: "Vue limitée" for Pods in `payments`, "non lisible" for
    // ClusterSecretStores (seen as events: that state lasts only until the retries).
    let sent = limit_events(events.drain());
    assert!(
        sent.iter().any(|limit| limit.kind == Kind::Pod
            && matches!(&limit.reason, AccessLimitReason::Rights { namespaces, .. }
                if namespaces == &["payments".to_string()])),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|limit| limit.kind == Kind::ClusterSecretStore
                && matches!(limit.reason, AccessLimitReason::Unreadable { .. })),
        "{sent:?}"
    );
    assert_eq!(pod_names(&host), names(&pods));
    assert_eq!(lists_to(&server, "/api/v1/pods"), 2, "refused, then listed");
    assert_eq!(lists_to(&server, &stores), 2, "refused, then listed");
    assert_eq!(
        lists_to(&server, "/api/v1/namespaces/payments/pods"),
        1,
        "the fallback watch listed once, then stopped"
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

#[test]
fn a_cluster_wide_watch_that_stays_refused_changes_nothing_the_user_sees() {
    // A user who is really refused: the cluster-wide watch is tried again at the slow
    // pace (here every 0.5 to 1 s), and nothing flickers: the limit is sent once, the
    // fallback watch never restarts, the refused scope keeps its first refusal, and the
    // log gets one warning, then debug lines.
    use kd_api::connection::AccessLimitReason;

    let _turn = capture_turn();
    let logged_from = start_capture();
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve_events(&server, &[]);
    server.always(RouteMatch::get("/api/v1/pods"), refused("pods"));
    serve(
        &server,
        "/api/v1/namespaces/payments/pods",
        "PodList",
        "v1",
        &[fallback_pod("payments", "api-0", 1)],
    );
    let mut config = fixture.config(Some("token-context"));
    config.fallback_namespaces = vec!["payments".to_string()];
    config.tuning.refusal_retry = Duration::from_secs(1);
    let host = start_live(config, &server);
    let events = host.events();
    wait_live(&host, |status| {
        !limits_of(status, Kind::Pod).is_empty()
            && status.freshness(Kind::Pod, Some("payments")) == Some(&Freshness::Live)
    });
    let before = host.status();
    let refused_at = before.freshness(Kind::Pod, None).cloned();
    assert!(
        matches!(refused_at, Some(Freshness::Forbidden { .. })),
        "{refused_at:?}"
    );

    // At least three more refusals of the cluster-wide watch.
    let cluster_lists = lists_to(&server, "/api/v1/pods");
    wait_until("the refused watch is not tried again", || {
        lists_to(&server, "/api/v1/pods") >= cluster_lists + 3
    });
    let after = host.status();
    let lines = stop_capture(logged_from, "pods");
    assert_eq!(limits_of(&after, Kind::Pod), limits_of(&before, Kind::Pod));
    assert!(matches!(
        limits_of(&after, Kind::Pod).as_slice(),
        [limit] if matches!(limit.reason, AccessLimitReason::Rights { .. })
    ));
    let sent = limit_events(events.drain());
    assert!(
        sent.iter().filter(|limit| limit.kind == Kind::Pod).count() <= 1,
        "the limit was sent again: {sent:?}"
    );
    assert_eq!(after.freshness(Kind::Pod, None).cloned(), refused_at);
    assert_eq!(
        after.freshness(Kind::Pod, Some("payments")),
        Some(&Freshness::Live)
    );
    assert_eq!(
        lists_to(&server, "/api/v1/namespaces/payments/pods"),
        1,
        "the fallback watch never restarted"
    );
    assert_eq!(
        cluster_wide_errors(&after, Kind::Pod),
        1,
        "only the first refusal is reported"
    );
    assert_eq!(
        count_lines(&lines, "WARN", "watch refused"),
        1,
        "one warning: {lines:#?}"
    );
    assert!(
        count_lines(&lines, "DEBUG", "watch refused again") >= 2,
        "the next refusals at debug: {lines:#?}"
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

#[test]
fn a_user_who_may_list_but_not_watch_keeps_one_limit_and_lists_once() {
    // A ClusterRole with `get` and `list` on Pods but no `watch`, on a server without
    // streaming lists: the cluster-wide list is allowed, its watch is refused. The
    // retries resume from that list (no full list every 30 to 60 s, here 0.5 to 1 s),
    // and nothing flickers: the limit is sent once and never withdrawn, the fallback
    // watch never restarts, and the log gets one warning.
    use kd_api::connection::AccessLimitReason;

    let _turn = capture_turn();
    let logged_from = start_capture();
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve_events(&server, &[]);
    let pods = [
        fallback_pod("payments", "api-0", 1),
        fallback_pod("web", "front-0", 2),
    ];
    server.always(
        RouteMatch::get("/api/v1/pods").query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "v1", &pods)),
    );
    server.always(
        RouteMatch::get("/api/v1/pods").query("watch", "true"),
        refused("pods"),
    );
    serve(
        &server,
        "/api/v1/namespaces/payments/pods",
        "PodList",
        "v1",
        &pods[..1],
    );
    let mut config = fixture.config(Some("token-context"));
    config.fallback_namespaces = vec!["payments".to_string()];
    config.tuning.refusal_retry = Duration::from_secs(1);
    let host = start_live(config, &server);
    let events = host.events();
    wait_live(&host, |status| {
        !limits_of(status, Kind::Pod).is_empty()
            && status.freshness(Kind::Pod, Some("payments")) == Some(&Freshness::Live)
    });
    let before = host.status();
    let refused_at = before.freshness(Kind::Pod, None).cloned();
    assert!(
        matches!(refused_at, Some(Freshness::Forbidden { .. })),
        "{refused_at:?}"
    );

    // At least three more refusals of the cluster-wide watch.
    let tried = watches_to(&server, "/api/v1/pods");
    wait_until("the refused watch is not tried again", || {
        watches_to(&server, "/api/v1/pods") >= tried + 3
    });
    let after = host.status();
    let lines = stop_capture(logged_from, "pods");
    assert_eq!(
        lists_to(&server, "/api/v1/pods"),
        1,
        "the retries resume from the list"
    );
    assert_eq!(
        lists_to(&server, "/api/v1/namespaces/payments/pods"),
        1,
        "the fallback watch never restarted"
    );
    assert!(matches!(
        limits_of(&after, Kind::Pod).as_slice(),
        [limit] if matches!(limit.reason, AccessLimitReason::Rights { .. })
    ));
    let sent = limit_events(events.drain());
    assert_eq!(
        sent.iter().filter(|limit| limit.kind == Kind::Pod).count(),
        1,
        "the limit was sent once, never withdrawn and sent again: {sent:?}"
    );
    assert_eq!(after.freshness(Kind::Pod, None).cloned(), refused_at);
    assert_eq!(
        cluster_wide_errors(&after, Kind::Pod),
        1,
        "only the first refusal is reported"
    );
    assert_eq!(
        count_lines(&lines, "WARN", "watch refused"),
        1,
        "one warning: {lines:#?}"
    );
    assert!(
        count_lines(&lines, "DEBUG", "watch refused again") >= 2,
        "the next refusals at debug: {lines:#?}"
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

/// Sends what the engine sends on a wake-up or a wall-clock jump: every watch restarts.
fn wake_up(host: &LiveHost) {
    host.threads
        .as_ref()
        .expect("the host runs")
        .io_commands
        .send(super::IoCommand::RestartWatches)
        .expect("the I/O side runs");
}

#[test]
fn a_wake_up_changes_nothing_for_a_user_who_may_list_but_not_watch() {
    // The user of the last test, who may also list ClusterSecretStores but not watch
    // them ("non lisible"). The system wakes up: every watch restarts, but the refused
    // cluster-wide watches keep being tried by their watchers. Nothing the user sees
    // changes: no new list of the refused kinds, no limit withdrawn and sent again, the
    // fallback watch restarts once (with the wake-up), and no new refusal is reported.
    let _turn = capture_turn();
    let logged_from = start_capture();
    let fixture = Fixture::new();
    let server = fake_server("dev", true);
    serve_events(&server, &[]);
    let pods = [
        fallback_pod("payments", "api-0", 1),
        fallback_pod("web", "front-0", 2),
    ];
    server.always(
        RouteMatch::get("/api/v1/pods").query("limit", "500"),
        FakeResponse::json(200, &list_body("PodList", "v1", &pods)),
    );
    server.always(
        RouteMatch::get("/api/v1/pods").query("watch", "true"),
        refused("pods"),
    );
    serve(
        &server,
        "/api/v1/namespaces/payments/pods",
        "PodList",
        "v1",
        &pods[..1],
    );
    let eso = "/apis/external-secrets.io/v1";
    for (plural, list_kind) in [
        ("externalsecrets", "ExternalSecretList"),
        ("secretstores", "SecretStoreList"),
    ] {
        serve(
            &server,
            &format!("{eso}/{plural}"),
            list_kind,
            "external-secrets.io/v1",
            &[],
        );
    }
    let stores = format!("{eso}/clustersecretstores");
    server.always(
        RouteMatch::get(&stores).query("limit", "500"),
        FakeResponse::json(
            200,
            &list_body("ClusterSecretStoreList", "external-secrets.io/v1", &[]),
        ),
    );
    server.always(
        RouteMatch::get(&stores).query("watch", "true"),
        refused("clustersecretstores"),
    );
    let mut config = fixture.config(Some("token-context"));
    config.fallback_namespaces = vec!["payments".to_string()];
    config.tuning.refusal_retry = Duration::from_secs(1);
    let host = start_live(config, &server);
    let events = host.events();
    wait_live(&host, |status| {
        !limits_of(status, Kind::Pod).is_empty()
            && !limits_of(status, Kind::ClusterSecretStore).is_empty()
            && status.freshness(Kind::Pod, Some("payments")) == Some(&Freshness::Live)
    });
    let refused_at = host.status().freshness(Kind::Pod, None).cloned();
    assert!(
        matches!(refused_at, Some(Freshness::Forbidden { .. })),
        "{refused_at:?}"
    );

    wake_up(&host);
    wait_until("the fallback watch does not restart", || {
        lists_to(&server, "/api/v1/namespaces/payments/pods") >= 2
    });
    // At least two more tries of the refused watch.
    let tried = watches_to(&server, "/api/v1/pods");
    wait_until("the refused watch is not tried again", || {
        watches_to(&server, "/api/v1/pods") >= tried + 2
    });
    let after = host.status();
    let lines = stop_capture(logged_from, "pods");
    let sent = limit_events(events.drain());
    for kind in [Kind::Pod, Kind::ClusterSecretStore] {
        assert_eq!(
            sent.iter().filter(|limit| limit.kind == kind).count(),
            1,
            "{kind:?}: the limit was sent once, never withdrawn and sent again: {sent:?}"
        );
        assert_eq!(limits_of(&after, kind).len(), 1, "{kind:?}: {after:?}");
    }
    assert_eq!(
        lists_to(&server, "/api/v1/namespaces/payments/pods"),
        2,
        "the fallback watch restarted once, with the wake-up"
    );
    assert_eq!(after.freshness(Kind::Pod, None).cloned(), refused_at);
    assert_eq!(
        cluster_wide_errors(&after, Kind::Pod),
        1,
        "only the first refusal is reported"
    );
    assert_eq!(
        count_lines(&lines, "WARN", "watch refused"),
        1,
        "one warning: {lines:#?}"
    );
    assert_eq!(
        lists_to(&server, "/api/v1/pods"),
        1,
        "the refused watch keeps resuming from its list"
    );
    assert_eq!(
        lists_to(&server, &stores),
        1,
        "the same for ClusterSecretStores"
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

#[test]
fn a_wake_up_leaves_a_refused_fallback_watch_alone() {
    // The user of the last test with real RBAC: no `watch` on Pods in any namespace, so
    // the watch of the fallback namespace `payments` is refused too, after its list, and
    // Pods are "non lisible". The system wakes up: the refused fallback watch keeps its
    // task, like the refused cluster-wide one. A new one would list, turn "non lisible"
    // into "Vue limitée", then be refused and send "non lisible" again.
    use kd_api::connection::AccessLimitReason;

    let _turn = capture_turn();
    let logged_from = start_capture();
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve_events(&server, &[]);
    let pods = [
        fallback_pod("payments", "api-0", 1),
        fallback_pod("web", "front-0", 2),
    ];
    let cluster_wide = "/api/v1/pods";
    let payments = "/api/v1/namespaces/payments/pods";
    for (path, items) in [(cluster_wide, &pods[..]), (payments, &pods[..1])] {
        server.always(
            RouteMatch::get(path).query("limit", "500"),
            FakeResponse::json(200, &list_body("PodList", "v1", items)),
        );
        server.always(
            RouteMatch::get(path).query("watch", "true"),
            refused("pods"),
        );
    }
    let mut config = fixture.config(Some("token-context"));
    config.fallback_namespaces = vec!["payments".to_string()];
    config.tuning.refusal_retry = Duration::from_secs(1);
    let host = start_live(config, &server);
    let events = host.events();
    let unreadable = |status: &HostStatus| {
        matches!(
            limits_of(status, Kind::Pod).as_slice(),
            [limit] if matches!(limit.reason, AccessLimitReason::Unreadable { .. })
        )
    };
    wait_live(&host, unreadable);
    let sent = limit_events(events.drain());
    assert_eq!(
        sent.iter().filter(|limit| limit.kind == Kind::Pod).count(),
        2,
        "\"Vue limitée\", then \"non lisible\": {sent:?}"
    );

    wake_up(&host);
    // At least two more tries of each refused watch.
    let tried = (
        watches_to(&server, cluster_wide),
        watches_to(&server, payments),
    );
    wait_until("the refused watches are not tried again", || {
        watches_to(&server, cluster_wide) >= tried.0 + 2
            && watches_to(&server, payments) >= tried.1 + 2
    });
    let after = host.status();
    let lines = stop_capture(logged_from, "pods");
    let sent = limit_events(events.drain());
    assert!(
        sent.iter().all(|limit| limit.kind != Kind::Pod),
        "the limit was withdrawn and sent again: {sent:?}"
    );
    assert!(unreadable(&after), "{:?}", after.connection.limits);
    assert_eq!(
        lists_to(&server, payments),
        1,
        "the refused fallback watch keeps resuming from its list"
    );
    assert_eq!(lists_to(&server, cluster_wide), 1);
    assert_eq!(
        count_lines(&lines, "WARN", "watch refused"),
        2,
        "one warning per refused watch: {lines:#?}"
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

#[test]
fn a_refused_warning_watch_lists_the_eso_events_again() {
    // Only the Warning Event watch meets the refusal (it reconnected first after a
    // restart). It is tried again at the slow pace (here 0.5 to 1 s), and the ESO Event
    // watch is left alone. Once the Warning watch lists, the ESO Event watch lists again
    // once (the refusal made the Event scope "forbidden"): its list ends the Event
    // fallback, and the Warning watch lists again after it.
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve(&server, "/api/v1/pods", "PodList", "v1", &[]);
    let warnings = RouteMatch::get("/api/v1/events")
        .query("limit", "500")
        .query("fieldSelector", "type=Warning");
    server.on(warnings, refused("events"));
    serve_events(&server, &[]);
    serve(
        &server,
        "/api/v1/namespaces/payments/events",
        "EventList",
        "v1",
        &[],
    );
    let mut config = fixture.config(Some("token-context"));
    config.fallback_namespaces = vec!["payments".to_string()];
    config.tuning.refusal_retry = Duration::from_secs(1);
    let host = start_live(config, &server);
    let events = host.events();

    let back = host.wait_for(STEP, |status| {
        event_lists(&server, "type=Warning") == 3
            && status.connection.limits.is_empty()
            && status.freshness(Kind::Event, None) == Some(&Freshness::Live)
            && status.freshness(Kind::Event, Some("payments")).is_none()
    });
    assert!(back, "{:?}", host.status());
    assert_eq!(
        event_lists(&server, "involvedObject.kind=ExternalSecret"),
        2,
        "listed again once, after the Warning watch listed"
    );
    assert_eq!(
        lists_to(&server, "/api/v1/namespaces/payments/events"),
        1,
        "the fallback watch listed once, then stopped"
    );
    let sent = limit_events(events.drain());
    assert_eq!(
        sent.iter()
            .filter(|limit| limit.kind == Kind::Event)
            .count(),
        1,
        "{sent:?}"
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

#[test]
fn a_warning_watch_that_stays_refused_never_restarts_the_eso_event_watch() {
    // An authorizer that reads field selectors (AuthorizeWithSelectors, a webhook)
    // allows the ESO Events and refuses the Warning Events. The refused Warning watch is
    // tried again at the slow pace (here every 0.5 to 1 s), never faster; the ESO Event
    // watch lists once, the Event limit is sent once, and the fallback watch never
    // restarts.
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve(&server, "/api/v1/pods", "PodList", "v1", &[]);
    serve_events(&server, &[]);
    let warnings = RouteMatch::get("/api/v1/events")
        .query("limit", "500")
        .query("fieldSelector", "type=Warning");
    server.always(warnings, refused("events"));
    serve(
        &server,
        "/api/v1/namespaces/payments/events",
        "EventList",
        "v1",
        &[],
    );
    let mut config = fixture.config(Some("token-context"));
    config.fallback_namespaces = vec!["payments".to_string()];
    config.tuning.refusal_retry = Duration::from_secs(1);
    let host = start_live(config, &server);
    let events = host.events();

    wait_until("the Warning watch is not tried", || {
        event_lists(&server, "type=Warning") >= 1
    });
    let first = Instant::now();
    wait_until("the refused Warning watch is not tried again", || {
        event_lists(&server, "type=Warning") >= 4
    });
    // Three retries of 0.5 to 1 s each: no burst.
    assert!(
        first.elapsed() >= Duration::from_millis(1_400),
        "{:?}",
        first.elapsed()
    );
    let status = host.status();
    assert_eq!(
        event_lists(&server, "involvedObject.kind=ExternalSecret"),
        1,
        "the ESO Event watch is never started over"
    );
    assert_eq!(
        lists_to(&server, "/api/v1/namespaces/payments/events"),
        1,
        "the fallback watch never restarted"
    );
    assert_eq!(limits_of(&status, Kind::Event).len(), 1, "{status:?}");
    let sent = limit_events(events.drain());
    assert_eq!(
        sent.iter()
            .filter(|limit| limit.kind == Kind::Event)
            .count(),
        1,
        "{sent:?}"
    );
    assert_eq!(
        cluster_wide_errors(&status, Kind::Event),
        1,
        "only the first refusal is reported"
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

#[test]
fn the_warning_events_of_the_fallback_outlive_a_relist_of_the_eso_events() {
    // An authorizer that reads field selectors allows the ESO Events and refuses the
    // Warning Events: the Warning Event of `payments` is read by the per-namespace
    // fallback. The ESO Event watch then lists again (its version is too old): its list
    // replaces the whole Event scope, so the fallback lists again after it and the
    // Warning Event stays. Later `payments` leaves the fallback plan (the selected Pod
    // moved to `web`): its Warning Event goes, as nothing reads it any more.
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve(
        &server,
        "/api/v1/pods",
        "PodList",
        "v1",
        &[
            fallback_pod("payments", "api-0", 1),
            fallback_pod("web", "front-0", 2),
        ],
    );
    serve_events(&server, &[]);
    // The ESO Event watch closes at once each time, and resumes after its backoff.
    let eso_watch = RouteMatch::get("/api/v1/events").query("watch", "true");
    server.always(eso_watch.clone(), FakeResponse::watch());
    let warnings = RouteMatch::get("/api/v1/events")
        .query("limit", "500")
        .query("fieldSelector", "type=Warning");
    server.always(warnings, refused("events"));
    let now = kd_core::model::time::format_rfc3339(crate::clock::system_now()).unwrap_or_default();
    let back_off = json!({
        "apiVersion": "v1", "kind": "Event",
        "metadata": {"name": "api-0.1", "namespace": "payments",
            "uid": "00000000-0000-4000-8000-000000000101", "creationTimestamp": now},
        "involvedObject": {"kind": "Pod", "namespace": "payments", "name": "api-0"},
        "type": "Warning", "reason": "BackOff", "message": "Back-off restarting",
        "count": 3, "firstTimestamp": now, "lastTimestamp": now,
    });
    for (namespace, events) in [("payments", vec![back_off]), ("web", Vec::new())] {
        let path = format!("/api/v1/namespaces/{namespace}/events");
        serve(&server, &path, "EventList", "v1", &events);
        for plural in ["secrets", "configmaps"] {
            serve(
                &server,
                &format!("/api/v1/namespaces/{namespace}/{plural}"),
                "PartialObjectMetadataList",
                "meta.k8s.io/v1",
                &[],
            );
        }
    }
    let mut config = fixture.config(Some("token-context"));
    config.tuning.refusal_retry = Duration::from_secs(1);
    let host = start_live(config, &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 2);
    let select = |namespace: &str, name: &str| {
        host.commands()
            .send(
                generation_of(&host.pods().load()),
                Command::Select {
                    table: kd_api::TableId::Pods,
                    key: Some(ObjectKey::namespaced(Kind::Pod, namespace, name)),
                },
            )
            .expect("command sent");
    };
    select("payments", "api-0");
    let read = host.wait_for(STEP, |status| {
        status.freshness(Kind::Event, Some("payments")) == Some(&Freshness::Live)
            && status.object_count(Kind::Event) == 1
    });
    assert!(read, "{:?}", host.status());
    assert_eq!(
        event_lists(&server, "involvedObject.kind=ExternalSecret"),
        1
    );

    // The next resume of the ESO Event watch is too old: it lists again.
    server.on(
        eso_watch.clone(),
        FakeResponse::kube_status(410, "Expired", "too old resource version"),
    );
    server.always(eso_watch, FakeResponse::watch().then_hang());
    let kept = host.wait_for(STEP, |status| {
        event_lists(&server, "involvedObject.kind=ExternalSecret") == 2
            && lists_to(&server, "/api/v1/namespaces/payments/events") == 2
            && status.freshness(Kind::Event, Some("payments")) == Some(&Freshness::Live)
            && status.object_count(Kind::Event) == 1
    });
    let status = host.status();
    assert!(
        kept,
        "ESO lists: {}, `payments` lists: {}, `payments` scope: {:?}, Events: {}",
        event_lists(&server, "involvedObject.kind=ExternalSecret"),
        lists_to(&server, "/api/v1/namespaces/payments/events"),
        status.freshness(Kind::Event, Some("payments")),
        status.object_count(Kind::Event)
    );

    select("web", "front-0");
    let moved = host.wait_for(STEP, |status| {
        status.freshness(Kind::Event, Some("web")) == Some(&Freshness::Live)
            && status.freshness(Kind::Event, Some("payments")).is_none()
    });
    assert!(moved, "{:?}", host.status().scopes);
    assert_eq!(
        host.status().object_count(Kind::Event),
        0,
        "the Warning Event of `payments` is no longer read: it is not shown as current"
    );
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    host.shutdown().expect("host stops");
}

/// The line of the namespace cap goes with the namespace that was too many; the one of the
/// rights of the same kind stays.
#[test]
fn the_cap_line_goes_once_every_namespace_fits_again() {
    // Its Pod refusals would be counted by the tests of the refusal logs.
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve_events(&server, &[]);
    server.always(RouteMatch::get("/api/v1/pods"), refused("pods"));
    serve(
        &server,
        "/api/v1/namespaces/payments/pods",
        "PodList",
        "v1",
        &[fallback_pod("payments", "api-0", 1)],
    );
    for plural in ["secrets", "configmaps"] {
        serve(
            &server,
            &format!("/api/v1/namespaces/payments/{plural}"),
            "PartialObjectMetadataList",
            "meta.k8s.io/v1",
            &[],
        );
    }
    let mut config = fixture.config(None);
    config.settings.namespace_cap = 1;
    let host = start_live(config, &server);
    approve_plugin(&host);
    let select = |key: Option<ObjectKey>| {
        host.commands()
            .send(
                generation_of(&host.pods().load()),
                Command::Select {
                    table: kd_api::TableId::Pods,
                    key,
                },
            )
            .expect("command sent");
    };
    // Whether a kind has a rights line, and a cap line.
    let lines = |status: &HostStatus, kind: Kind| {
        let limits = limits_of(status, kind);
        let cap = |limit: &kd_api::connection::AccessLimit| {
            matches!(
                limit.reason,
                kd_api::connection::AccessLimitReason::NamespaceCap { .. }
            )
        };
        (
            limits.iter().any(|limit| !cap(limit)),
            limits.iter().any(cap),
        )
    };
    wait_live(&host, |status| lines(status, Kind::Pod) == (true, false));

    // `payments`, the namespace of the context, then the one of the selected Pod.
    select(Some(ObjectKey::namespaced(Kind::Pod, "web", "front-0")));
    let capped = host.wait_for(STEP, |status| {
        lines(status, Kind::Pod) == (true, true) && lines(status, Kind::Secret) == (false, true)
    });
    assert!(capped, "{:?}", host.connection().limits);

    select(None);
    let fits = host.wait_for(STEP, |status| {
        lines(status, Kind::Pod) == (true, false) && lines(status, Kind::Secret) == (false, false)
    });
    assert!(fits, "{:?}", host.connection().limits);
    host.shutdown().expect("host stops");
}

/// The Secrets of a namespace that leaves the namespaces of interest (the selected Pod
/// moved) are forgotten by the engine with their watch: never counted or shown as
/// current, never "possibly stale".
#[test]
fn a_namespace_that_leaves_the_interest_is_forgotten_with_its_watch() {
    let fixture = Fixture::new();
    let server = fake_server("dev", false);
    serve_events(&server, &[]);
    let uid = |number: u64| format!("00000000-0000-4000-8000-{number:012x}");
    let pod = |namespace: &str, name: &str, number: u64| {
        json!({
            "apiVersion": "v1", "kind": "Pod",
            "metadata": {"name": name, "namespace": namespace, "uid": uid(number)},
            "spec": {"containers": [{"name": "app", "image": "app:1"}]},
            "status": {"phase": "Running"},
        })
    };
    serve(
        &server,
        "/api/v1/pods",
        "PodList",
        "v1",
        &[pod("payments", "api-0", 1), pod("web", "front-0", 2)],
    );
    let secret = |namespace: &str, name: &str, number: u64| {
        json!({
            "apiVersion": "meta.k8s.io/v1", "kind": "PartialObjectMetadata",
            "metadata": {"name": name, "namespace": namespace, "uid": uid(number)},
        })
    };
    let secrets = [
        (
            "payments",
            vec![secret("payments", "db", 3), secret("payments", "tls", 4)],
        ),
        ("web", vec![secret("web", "front", 5)]),
    ];
    for (namespace, items) in &secrets {
        for (plural, items) in [("secrets", items.clone()), ("configmaps", Vec::new())] {
            serve(
                &server,
                &format!("/api/v1/namespaces/{namespace}/{plural}"),
                "PartialObjectMetadataList",
                "meta.k8s.io/v1",
                &items,
            );
        }
    }
    let host = start_live(fixture.config(Some("token-context")), &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 2);
    let select = |namespace: &str, name: &str| {
        host.commands()
            .send(
                generation_of(&host.pods().load()),
                Command::Select {
                    table: kd_api::TableId::Pods,
                    key: Some(ObjectKey::namespaced(Kind::Pod, namespace, name)),
                },
            )
            .expect("command sent");
    };
    select("payments", "api-0");
    let watched = host.wait_for(STEP, |status| {
        status.freshness(Kind::Secret, Some("payments")) == Some(&Freshness::Live)
            && status.object_count(Kind::Secret) == 2
    });
    assert!(watched, "{:?}", host.status().scopes);
    select("web", "front-0");
    let moved = host.wait_for(STEP, |status| {
        status.freshness(Kind::Secret, Some("web")) == Some(&Freshness::Live)
            && status.freshness(Kind::Secret, Some("payments")).is_none()
            && status
                .freshness(Kind::ConfigMap, Some("payments"))
                .is_none()
            && status.object_count(Kind::Secret) == 1
    });
    assert!(moved, "{:?}", host.status().scopes);
    host.shutdown().expect("host stops");
}

/// The overview of a live session (user decision "compteurs dans le cache local"):
/// once subscribed, the summary counts the Pods the watches hold and the periodic
/// readings of the other kinds, the series has the buckets of the range, the
/// readings reach the store, and every reading request was answered.
#[test]
fn a_live_session_answers_the_overview() {
    use kd_api::OverviewRange;
    use kd_api::overview::{OverviewSeries, OverviewSummary};

    let fixture = Fixture::new();
    let start_at = crate::clock::system_now();
    let dataset = Dataset::generate(&DatasetConfig::small(), start_at);
    let server = s1_cluster(&dataset);
    let expected_secrets = dataset
        .small_lists()
        .iter()
        .find(|list| list.kind == Kind::Secret)
        .map_or(0, |list| list.objects.len());
    let mut config = fixture.config(None);
    config.tuning.overview_probe_every = Some(Duration::from_millis(20));
    let host = start_live(config, &server);
    approve_plugin(&host);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == dataset.pod_count()
            && status.object_count(Kind::ExternalSecret) == 43
            && status.object_count(Kind::Secret) == expected_secrets
            && status.freshness(Kind::Secret, Some(stories::S1_NAMESPACE)) == Some(&Freshness::Live)
    });

    let events = host.events();
    host.commands()
        .send(
            generation_of(&host.pods().load()),
            Command::SubscribeOverview {
                range: OverviewRange::Hour,
            },
        )
        .expect("command sent");
    let mut summary: Option<OverviewSummary> = None;
    let mut series: Option<OverviewSeries> = None;
    let complete = |summary: &Option<OverviewSummary>| {
        summary.as_ref().is_some_and(|summary| {
            summary.kinds.cluster_role_bindings.value().is_some()
                && summary.kinds.nodes.value().is_some()
        })
    };
    let deadline = Instant::now() + STEP;
    while Instant::now() < deadline && !(complete(&summary) && series.is_some()) {
        let Some(message) = events.recv_timeout(Duration::from_millis(100)) else {
            continue;
        };
        match message.body {
            Event::OverviewUpdated { summary: latest } => summary = Some(*latest),
            Event::OverviewSeriesUpdated { series: latest } => series = Some(*latest),
            _ => {}
        }
    }
    let summary = summary.expect("an overview summary");
    assert!(complete(&Some(summary.clone())), "{:?}", summary.kinds);
    let series = series.expect("an overview series");
    assert_eq!(series.range, OverviewRange::Hour);
    assert_eq!(series.buckets.len(), 60);

    // Pods and ExternalSecrets come from the watches.
    assert_eq!(summary.pods.freshness, Freshness::Live);
    assert_eq!(
        summary.pods.counts.total() as usize,
        dataset.pod_count(),
        "{:?}",
        summary.pods.counts
    );
    assert!(summary.pods.counts.failing() >= 3, "the S1 Pods fail");
    assert_eq!(summary.external_secrets.total, 43);
    assert!(
        summary
            .external_secrets
            .failing
            .iter()
            .any(|failing| failing.key == stories::s1_external_secret())
    );
    // The other kinds come from the readings of `serve_overview_probes`.
    let kinds = &summary.kinds;
    let nodes = kinds.nodes.value().expect("nodes");
    assert_eq!((nodes.ready, nodes.not_ready), (2, 1));
    let deployments = kinds.deployments.value().expect("deployments");
    assert_eq!((deployments.total, deployments.degraded), (2, 1));
    assert_eq!(deployments.top_namespaces[0].namespace, "payments");
    assert_eq!(deployments.top_namespaces[0].count, 2);
    let claims = kinds.persistent_volume_claims.value().expect("claims");
    assert_eq!((claims.bound, claims.pending), (1, 1));
    assert_eq!(claims.pending_claims[0].name, "scratch");
    assert_eq!(
        kinds.services.value().map(|services| services.total()),
        Some(3)
    );
    assert_eq!(
        kinds
            .endpoints
            .value()
            .map(|endpoints| (endpoints.ready, endpoints.total)),
        Some((2, 3))
    );
    for count in [
        &kinds.ingresses,
        &kinds.config_maps,
        &kinds.service_accounts,
        &kinds.roles,
        &kinds.role_bindings,
        &kinds.cluster_roles,
        &kinds.cluster_role_bindings,
    ] {
        assert_eq!(count.value(), Some(&4));
    }
    // The Secrets are the ones the engine watches per namespace: no reading lists them
    // cluster-wide, and the managed share has the same scope.
    let secrets = &summary.secrets;
    assert!(secrets.tracked(), "{secrets:?}");
    assert_eq!(secrets.total as usize, expected_secrets);
    assert!(
        secrets.managed >= 1 && secrets.managed <= secrets.total,
        "{secrets:?}"
    );
    assert!(server.requests_to("/api/v1/secrets").is_empty());
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    // Discovery lists neither Argo CD nor cert-manager: their readings are never asked.
    for probe in kd_core::overview::Probe::CRDS {
        assert!(
            server.requests_to(probe.collection()).is_empty(),
            "{probe:?}"
        );
    }
    assert!(matches!(
        kinds.applications,
        kd_api::overview::Reading::Pending
    ));
    assert!(matches!(
        kinds.certificates,
        kd_api::overview::Reading::Pending
    ));
    host.shutdown().expect("host stops");

    // The readings were written to the store of the partition at shutdown.
    let stored = fixture.stored_bytes();
    let needle = br#""cluster_role_bindings":{"state":"ready","value":4"#;
    assert!(
        stored.windows(needle.len()).any(|window| window == needle),
        "the readings are in the store"
    );
    for witness in WITNESSES {
        assert!(
            !stored
                .windows(witness.len())
                .any(|window| window == witness.as_bytes()),
            "{witness} reached the store"
        );
    }
}

/// Every name of the S1 dataset: namespaces and objects of every list, and the Pods.
fn dataset_names(dataset: &Dataset) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let pods = (0..dataset.pod_count()).filter_map(|index| dataset.pod_json(index));
    let listed = dataset
        .small_lists()
        .into_iter()
        .flat_map(|list| list.objects);
    for object in pods.chain(listed) {
        for field in ["name", "namespace"] {
            if let Some(name) = object["metadata"][field].as_str() {
                names.insert(name.to_string());
            }
        }
    }
    names
}

#[test]
fn the_diagnostic_report_holds_no_name_and_no_secret() {
    const USER: &str = "kd-witness-user@example.com";
    let fixture = Fixture::new();
    let start_at = crate::clock::system_now();
    let dataset = Dataset::generate(&DatasetConfig::small(), start_at);
    let server = s1_cluster_as(&dataset, USER);
    // A panic report of an earlier run, with a message and a path of the user.
    let location = fixture.root().join("crates/core/src/engine/mod.rs");
    crate::panic::write_panic_report(
        &fixture.dirs().logs,
        start_at - 60_000,
        &format!(
            "Kubetaro 0.0.1 panic report\nlocation: {}:120:9\nmessage: kind-s1 {USER}\n",
            location.display()
        ),
    )
    .expect("panic report written");

    let host = start_live(fixture.config(None), &server);
    approve_plugin(&host);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == dataset.pod_count()
            && status.freshness(Kind::Event, None) == Some(&Freshness::Live)
            && status.connection.server_version.is_some()
            && status.connection.eso_api.is_some()
            && status.connection.eso_release.is_some()
    });
    let env = crate::ReportEnv {
        ui: "Dioxus 0.7.10".to_string(),
        locale: Some("fr_FR".to_string()),
        keyboard: Some("com.apple.keylayout.French".to_string()),
        restarts: 0,
    };
    let report = host.diagnostic_report(&env);
    for expected in [
        "host: live\n",
        "context: ctx-",
        "state: connected\n",
        "identity: confirmed\n",
        "auth: exec, plugin plugin-",
        "server version: v1.33.1\n",
        "external secrets api: external-secrets.io/v1 served\n",
        "external secrets release: v0.16.2\n",
        "pseudonyms: stable for this installation\n",
        "\npods: ",
        "crates/core/src/engine/mod.rs:120:9\n",
    ] {
        assert!(
            report.contains(expected),
            "{expected:?} missing from\n{report}"
        );
    }
    // The pseudonyms are the same in the next report (same installation key).
    let context_line = |text: &str| {
        text.lines()
            .find(|line| line.starts_with("context: "))
            .map(str::to_string)
    };
    let again = host.diagnostic_report(&env);
    assert_eq!(context_line(&report), context_line(&again));
    host.shutdown().expect("live host stops");

    let mut forbidden: Vec<String> = WITNESSES
        .iter()
        .map(|witness| witness.to_string())
        .collect();
    forbidden.extend(
        [
            USER,
            "kd-witness",
            "example.com",
            "system:authenticated",
            "kind-s1",
            "k8s.test",
            "kd-fake-plugin",
            "plugin-user",
            stories::S1_NAMESPACE,
        ]
        .map(str::to_string),
    );
    forbidden.push(fixture.root().display().to_string());
    let words: BTreeSet<&str> = report
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@' | ':')))
        .filter(|word| !word.is_empty())
        .collect();
    for name in dataset_names(&dataset) {
        // Long names anywhere, short ones as whole words (`pods` is a kind).
        let found = if name.len() >= 8 {
            report.contains(&name)
        } else {
            words.contains(name.as_str())
        };
        assert!(!found, "the name {name} is in the report:\n{report}");
    }
    for text in forbidden {
        assert!(
            !report.contains(&text),
            "{text} is in the report:\n{report}"
        );
    }
}

/// The index of the command palette reads what the host already holds: once the
/// session settled, asking for it (and keeping it built while "the palette is open")
/// adds no request (only the host's own periodic reads go on), starts no watch and no
/// LIST (S1/ENG-24: never a cluster-wide Secret list), and the Secrets it holds are the
/// watched ones, by kind, namespace and name only.
#[test]
fn the_palette_index_reads_memory_only_and_holds_secrets_by_name() {
    let fixture = Fixture::new();
    let start_at = crate::clock::system_now();
    let dataset = Dataset::generate(&DatasetConfig::small(), start_at);
    let server = s1_cluster(&dataset);
    let host = start_live(fixture.config(None), &server);
    approve_plugin(&host);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == dataset.pod_count()
            && status.freshness(Kind::Secret, Some(stories::S1_NAMESPACE)) == Some(&Freshness::Live)
    });
    let palette = host.palette();
    assert_eq!(palette.builds(), 0, "never built before the UI asks");
    // The watches settle: no new request for 500 ms.
    let deadline = Instant::now() + STEP;
    let mut count = server.requests().len();
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < Duration::from_millis(500) {
        assert!(Instant::now() < deadline, "the requests never settle");
        std::thread::sleep(Duration::from_millis(20));
        let now = server.requests().len();
        if now != count {
            count = now;
            quiet_since = Instant::now();
        }
    }
    let before = server.requests();

    palette.set_wanted(true);
    let deadline = Instant::now() + STEP;
    while palette.builds() == 0 {
        assert!(Instant::now() < deadline, "the index is never built");
        std::thread::sleep(Duration::from_millis(5));
    }
    let index = palette.load();
    let of_kind = |kind: Kind| {
        index
            .entries
            .iter()
            .filter(|entry| entry.key.kind == kind)
            .count()
    };
    assert_eq!(of_kind(Kind::Pod), dataset.pod_count());
    assert_eq!(of_kind(Kind::ExternalSecret), 43);
    assert!(of_kind(Kind::SecretStore) > 0);
    assert_eq!(of_kind(Kind::Event), 0, "Events are not in the palette");
    let secrets: Vec<_> = index
        .entries
        .iter()
        .filter(|entry| entry.key.kind == Kind::Secret)
        .collect();
    assert!(!secrets.is_empty(), "the watched Secrets are listed");
    assert_eq!(
        secrets.len(),
        host.status().object_count(Kind::Secret),
        "every watched Secret, and only those"
    );
    for secret in secrets {
        assert!(secret.state.is_empty(), "{secret:?}");
        assert_eq!(
            secret.match_key,
            crate::palette::match_key(&secret.key.name)
        );
        assert!(secret.key.namespace.is_some(), "{secret:?}");
    }
    let failing = index
        .entries
        .iter()
        .find(|entry| entry.key == stories::s1_external_secret())
        .expect("the S1 ExternalSecret");
    assert_eq!(failing.severity, kd_api::rows::Severity::Failing);
    assert!(!failing.state.is_empty(), "its Ready reason");
    let keys: BTreeSet<&ObjectKey> = index.entries.iter().map(|entry| &entry.key).collect();
    assert_eq!(keys.len(), index.entries.len(), "one entry per key");
    // Kept up to date for a while, as while the palette stays open.
    std::thread::sleep(Duration::from_millis(600));
    palette.set_wanted(false);
    // No longer wanted: never built again. A tick that read the flag just before it
    // changed ends within a few milliseconds; then nothing is built for 600 ms.
    std::thread::sleep(Duration::from_millis(50));
    let builds = palette.builds();
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(palette.builds(), builds, "built while not wanted");

    // The host goes on with its own periodic reads (the overview probe lists a few
    // kinds, one every few seconds): the window may hold some of those, never another
    // request of a new kind, never a watch, never a Secret.
    let shape = |request: &kd_core::live::fake::RecordedRequest| {
        (request.path.clone(), request.query_value("watch").is_some())
    };
    let known: BTreeSet<(String, bool)> = before.iter().map(shape).collect();
    let after = server.requests();
    let new: Vec<(String, bool)> = after[before.len()..].iter().map(shape).collect();
    let probe = |(path, watch): &(String, bool)| {
        const PROBED: [&str; 12] = [
            "nodes",
            "deployments",
            "persistentvolumeclaims",
            "services",
            "endpoints",
            "ingresses",
            "configmaps",
            "serviceaccounts",
            "roles",
            "rolebindings",
            "clusterroles",
            "clusterrolebindings",
        ];
        !watch
            && PROBED
                .iter()
                .any(|plural| path.ends_with(&format!("/{plural}")))
    };
    for request in &new {
        assert!(
            known.contains(request) || probe(request),
            "the index asked {request:?}"
        );
        assert!(!request.0.contains("secrets"), "a Secret read: {request:?}");
    }
    assert!(server.requests_to("/api/v1/secrets").is_empty());
    host.shutdown().expect("live host stops");
}

/// The issue list of a live session (the Issues screen): once subscribed, the host sends
/// the S1 issues merged on the denied store, and the issues of the readings, the Argo CD
/// and cert-manager ones included (their CRDs are served); subscribing and the merge send
/// nothing new to the cluster: the window after the subscription holds only the
/// periodic reads of the host, never a watch, a new namespace or a Secret.
#[test]
fn a_live_session_lists_its_issues_from_what_it_holds() {
    use kd_api::issues::{IssueList, IssueReason, IssueSeverity};
    use kd_core::overview::Probe;

    let fixture = Fixture::new();
    let start_at = crate::clock::system_now();
    let dataset = Dataset::generate(&DatasetConfig::small(), start_at);
    let server = s1_cluster_with(&dataset, "kind-admin", true);
    let time = |at: i64| kd_core::model::time::format_rfc3339(at).unwrap_or_default();
    let day = 86_400_000;
    let columns = |names: &[&str]| -> Vec<Value> {
        names
            .iter()
            .map(|name| json!({"name": name, "type": "string", "format": "", "priority": 0}))
            .collect()
    };
    let applications = json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1",
    "metadata": {"resourceVersion": "7"},
    "columnDefinitions": columns(&["Name", "Sync Status", "Health Status"]),
    "rows": [
        {"cells": ["drift", "OutOfSync", "Healthy"], "object": {"kind": "PartialObjectMetadata",
            "apiVersion": "meta.k8s.io/v1", "metadata": {"name": "drift", "namespace": "argocd"}}},
        {"cells": ["fine", "Synced", "Healthy"], "object": {"kind": "PartialObjectMetadata",
            "apiVersion": "meta.k8s.io/v1", "metadata": {"name": "fine", "namespace": "argocd"}}},
    ]});
    let certificates = json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "8"},
        "columnDefinitions": columns(&["Name", "Ready", "Secret", "Issuer", "Status", "Age"]),
        "rows": [{"cells": ["web-tls", "True", "web-tls", "letsencrypt", "Certificate is up to date", "60d"],
            "object": {"kind": "Certificate", "apiVersion": "cert-manager.io/v1",
                "metadata": {"name": "web-tls", "namespace": "web"},
                "spec": {"secretName": "web-tls"},
                "status": {"notAfter": time(start_at + 5 * day),
                    "renewalTime": time(start_at - 25 * day)}}}]});
    server.always(
        RouteMatch::get(Probe::Applications.collection()).query("limit", "500"),
        FakeResponse::json(200, &applications.to_string()),
    );
    server.always(
        RouteMatch::get(Probe::Certificates.collection()).query("limit", "500"),
        FakeResponse::json(200, &certificates.to_string()),
    );
    let mut config = fixture.config(None);
    config.tuning.overview_probe_every = Some(Duration::from_millis(20));
    let host = start_live(config, &server);
    approve_plugin(&host);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == dataset.pod_count()
            && status.freshness(Kind::Secret, Some(stories::S1_NAMESPACE)) == Some(&Freshness::Live)
    });
    // Every reading is in, the CRD ones included, and the watches settled: no request
    // but the periodic reads for 500 ms.
    let probes: BTreeSet<&str> = Probe::ALL
        .into_iter()
        .chain(Probe::CRDS)
        .map(Probe::collection)
        .collect();
    let watches_and_lists = |server: &FakeApiServer| {
        server
            .requests()
            .iter()
            .filter(|request| !probes.contains(request.path.as_str()))
            .count()
    };
    let deadline = Instant::now() + STEP;
    let mut count = watches_and_lists(&server);
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < Duration::from_millis(500)
        || server
            .requests_to(Probe::Certificates.collection())
            .is_empty()
        || server
            .requests_to(Probe::Applications.collection())
            .is_empty()
    {
        assert!(Instant::now() < deadline, "the session never settles");
        std::thread::sleep(Duration::from_millis(20));
        let now = watches_and_lists(&server);
        if now != count {
            count = now;
            quiet_since = Instant::now();
        }
    }
    let before = server.requests();

    let events = host.events();
    host.commands()
        .send(generation_of(&host.pods().load()), Command::SubscribeIssues)
        .expect("command sent");
    let complete = |list: &IssueList| {
        let has = |reason| list.open.iter().any(|issue| issue.reason == reason);
        has(IssueReason::SecretStoreDenied)
            && has(IssueReason::ApplicationOutOfSync)
            && has(IssueReason::CertificateRenewalOverdue)
            && has(IssueReason::NodeNotReady)
            && list
                .open
                .iter()
                .find(|issue| issue.reason == IssueReason::SecretStoreDenied)
                .is_some_and(|issue| !issue.members.is_empty())
    };
    let mut list: Option<IssueList> = None;
    let deadline = Instant::now() + STEP;
    while Instant::now() < deadline && !list.as_ref().is_some_and(complete) {
        let Some(message) = events.recv_timeout(Duration::from_millis(100)) else {
            continue;
        };
        match message.body {
            Event::IssuesUpdated { issues } => list = Some(*issues),
            Event::ChainUpdated { .. }
            | Event::DetailUpdated { .. }
            | Event::YamlReady { .. }
            | Event::LogLines { .. } => {
                panic!("the Issues screen asked for a chain, a detail, a YAML or logs")
            }
            _ => {}
        }
    }
    let list = list.expect("an issue list");
    assert!(complete(&list), "{:#?}", list.open);
    let store = list
        .open
        .iter()
        .find(|issue| issue.reason == IssueReason::SecretStoreDenied)
        .expect("the S1 store");
    assert_eq!(
        store.cause.key,
        ObjectKey::namespaced(
            Kind::SecretStore,
            stories::S1_NAMESPACE,
            stories::S1_SECRET_STORE
        )
    );
    assert_eq!(store.severity, IssueSeverity::Critical);
    assert!(store.chain.is_some(), "the pane draws without asking");
    assert!(
        store.affected.sample.contains(&ObjectKey::namespaced(
            Kind::Pod,
            stories::S1_NAMESPACE,
            stories::S1_PODS[0]
        )),
        "{:?}",
        store.affected
    );
    // The S1 Deployment the readings call unavailable is the owner of the S1 Pods: it is
    // folded into them, then into the store.
    assert!(
        list.open
            .iter()
            .all(|issue| issue.reason != IssueReason::DeploymentUnavailable
                || issue.cause.key != stories::deployment(stories::S1_NAMESPACE, "api")),
        "{:#?}",
        list.open
    );
    let certificate = list
        .open
        .iter()
        .find(|issue| issue.reason == IssueReason::CertificateRenewalOverdue)
        .expect("the certificate");
    assert_eq!(certificate.severity, IssueSeverity::NeedsAttention);
    assert_eq!(certificate.facts.secret.as_deref(), Some("web-tls"));
    assert!(list.unreadable.is_empty(), "{:?}", list.unreadable);
    // Every issue is sorted and sized.
    assert!(list.open.windows(2).all(|pair| {
        kd_api::issues::issue_order(&pair[0], &pair[1]) != std::cmp::Ordering::Greater
    }));
    assert_eq!(
        list.counts.open() as usize,
        list.open.len() + list.more_open as usize
    );
    for issue in list.open.iter().chain(&list.watching) {
        assert!(issue.affected.count >= 1, "{issue:#?}");
        assert!(issue.affected.sample.len() <= kd_api::issues::ISSUE_MAX_SAMPLE);
        assert!(issue.since.is_some(), "{issue:#?}");
        assert!(!issue.id.as_str().is_empty());
    }

    // Nothing new was asked: the window after the subscription holds the periodic
    // reads of the host only, never a watch, a namespace, a GET or a Secret.
    let shape = |request: &kd_core::live::fake::RecordedRequest| {
        (request.path.clone(), request.query_value("watch").is_some())
    };
    let known: BTreeSet<(String, bool)> = before.iter().map(shape).collect();
    let after = server.requests();
    for request in after[before.len()..].iter() {
        let (path, watch) = shape(request);
        assert!(
            known.contains(&(path.clone(), watch)) || (!watch && probes.contains(path.as_str())),
            "the Issues screen asked {path} (watch {watch})"
        );
        assert!(!path.contains("secrets"), "a Secret read: {path}");
    }
    assert!(server.requests_to("/api/v1/secrets").is_empty());
    for request in server.requests_to(Probe::Certificates.collection()) {
        assert_eq!(
            request.query_value("includeObject").as_deref(),
            Some("Object")
        );
    }
    for request in server.requests_to(Probe::Applications.collection()) {
        assert_eq!(
            request.query_value("includeObject").as_deref(),
            Some("Metadata")
        );
    }
    host.shutdown().expect("live host stops");

    // The CRD readings reached the store of the partition, as the others.
    let stored = fixture.stored_bytes();
    let needle = br#""applications":{"state":"ready""#;
    assert!(
        stored.windows(needle.len()).any(|window| window == needle),
        "the Applications reading is not stored"
    );
}

/// What the `aws` plugin prints when the SSO session expired.
const SSO_EXPIRED: &str =
    "Error when retrieving token from sso: Token has expired and refresh failed";

/// The connection states the UI receives, up to the first one for which `stop` holds.
fn states_until(
    host: &LiveHost,
    mut stop: impl FnMut(&ConnectionState) -> bool,
) -> Vec<ConnectionState> {
    let events = host.events();
    let deadline = Instant::now() + STEP;
    let mut states = Vec::new();
    while Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(50))
            && let Event::Connection {
                change: ConnectionEvent::StateChanged { state },
            } = message.body
        {
            let done = stop(&state);
            states.push(state);
            if done {
                return states;
            }
        }
    }
    panic!(
        "timed out after {states:?}; the connection is {:?}",
        host.connection()
    );
}

#[test]
fn a_plugin_that_fails_on_the_401_refresh_shows_its_stderr() {
    let fixture = Fixture::new();
    let runs = fixture.root().join("runs");
    // Run 1 gives a token; every later run says that the SSO session expired.
    fixture.set_plugin(&format!(
        "n=0; [ -f '{runs}' ] && read n < '{runs}'; n=$((n + 1)); echo $n > '{runs}'\n\
         if [ $n -eq 1 ]; then echo '{credential}'; exit 0; fi\n\
         echo '{SSO_EXPIRED}' >&2\n\
         exit 255\n",
        runs = runs.display(),
        credential = plugin_credential(),
    ));
    let server = pods_cluster("dev", &[]);
    // The review refuses the token of run 1: the auth layer runs the plugin again.
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::kube_status(401, "Unauthorized", "Unauthorized"),
    );
    let host = start_live(fixture.config(None), &server);
    approve_plugin(&host);
    let mut states = states_until(&host, |state| {
        matches!(state, ConnectionState::Failed { .. })
    });
    // "Réessayer": the next attempt starts after every banner of this one was sent (one
    // FIFO channel), so the states up to `Starting` hold all of them, whichever of the
    // progress follower and the attempt sent the last one.
    host.answer(ConnectionCommand::Retry).expect("answer sent");
    states.extend(states_until(&host, |state| {
        *state == ConnectionState::Starting
    }));
    let failures: Vec<_> = states
        .into_iter()
        .filter_map(|state| match state {
            ConnectionState::Failed { failure } => Some(failure),
            _ => None,
        })
        .collect();
    assert!(!failures.is_empty());
    for failure in &failures {
        assert_eq!(failure.code, Code::AuthCredentialsExpired);
        assert_eq!(
            failure.stderr_tail,
            vec![SSO_EXPIRED.to_string()],
            "the plugin stderr is kept"
        );
        assert_eq!(failure.relogin_command.as_deref(), Some("kd-fake-plugin"));
        assert!(
            !failure.login_in_terminal,
            "an unknown plugin has no login command"
        );
        assert_eq!(
            failure.params.get(param::CONTEXT).map(String::as_str),
            Some("kind-s1")
        );
    }
    assert_eq!(server.requests_to(REVIEW_PATH).len(), 1, "one 401, no more");
    host.shutdown().expect("host stops");
}

/// The lines of a plugin that waits for the user, longer than a test step. The `PATH` of
/// plugins is the fixture folder only: `sleep` by its full path.
const WAITING_PLUGIN: &str = "echo 'waiting for the browser sign-in' >&2\nexec /bin/sleep 600\n";

/// Whether the plugin of [`WAITING_PLUGIN`] runs.
fn plugin_waits(status: &HostStatus) -> bool {
    matches!(
        &status.connection.state,
        ConnectionState::Connecting { stderr_tail, .. }
            if stderr_tail.iter().any(|line| line == "waiting for the browser sign-in")
    )
}

/// Whether "Annuler" stopped the plugin.
fn plugin_cancelled(status: &HostStatus) -> bool {
    matches!(
        &status.connection.state,
        ConnectionState::Failed { failure } if failure.code == Code::AuthPluginCancelled
    )
}

#[test]
fn a_plugin_that_runs_again_on_a_401_can_be_cancelled() {
    let fixture = Fixture::new();
    let ran = fixture.root().join("ran");
    // Run 1 gives a token, run 2 waits for the user.
    fixture.set_plugin(&format!(
        "if [ ! -f '{ran}' ]; then : > '{ran}'; echo '{credential}'; exit 0; fi\n{WAITING_PLUGIN}",
        ran = ran.display(),
        credential = plugin_credential(),
    ));
    let mut config = fixture.config(None);
    // Longer than a test step: only "Annuler" ends the run in time.
    config.tuning.plugin_timeout = Duration::from_secs(120);
    let server = pods_cluster("dev", &[]);
    // The review refuses the token of run 1: the auth layer runs the plugin again.
    server.on(
        RouteMatch::post(REVIEW_PATH),
        FakeResponse::kube_status(401, "Unauthorized", "Unauthorized"),
    );
    let host = start_live(config, &server);
    approve_plugin(&host);
    assert!(host.wait_for(STEP, plugin_waits), "{:?}", host.connection());
    host.answer(ConnectionCommand::Cancel).expect("answer sent");
    assert!(
        host.wait_for(STEP, plugin_cancelled),
        "{:?}",
        host.connection()
    );
    host.shutdown().expect("host stops");
}

#[test]
fn a_shutdown_does_not_wait_for_the_eso_discovery() {
    const ESO_PATH: &str = "/apis/external-secrets.io";
    let fixture = Fixture::new();
    let server = pods_cluster("dev", &[]);
    // Too late for this test, not never: a host that waits for it fails the test.
    server.on(
        RouteMatch::get(ESO_PATH),
        FakeResponse::status(404).delay(STEP),
    );
    let host = start_live(fixture.config(Some("token-context")), &server);
    assert!(
        host.wait_for(STEP, |_| !server.requests_to(ESO_PATH).is_empty()),
        "{:?}",
        host.connection()
    );
    let started = Instant::now();
    host.shutdown().expect("host stops");
    assert!(
        started.elapsed() < STEP / 2,
        "the shutdown waited {:?}",
        started.elapsed()
    );
}

#[test]
fn a_host_that_is_not_the_app_dates_no_opening_for_the_picker() {
    let fixture = Fixture::new();
    let contexts = fixture.dirs().data.join("contexts");
    for (keep_last_opened, files) in [(false, 0), (true, 1)] {
        let mut config = fixture.config(Some("token-context"));
        config.keep_last_opened = keep_last_opened;
        let host = start_live(config, &pods_cluster("dev", &[]));
        wait_live(&host, |_| true);
        host.shutdown().expect("host stops");
        let dated = std::fs::read_dir(&contexts).map_or(0, Iterator::count);
        assert_eq!(dated, files, "keep_last_opened: {keep_last_opened}");
    }
}

#[test]
fn cancel_and_shutdown_are_read_while_a_retried_plugin_runs() {
    let fixture = Fixture::new();
    fixture.set_plugin(WAITING_PLUGIN);
    let mut config = fixture.config(None);
    // Longer than a test step: only "Annuler" or shutdown ends a run in time.
    config.tuning.plugin_timeout = Duration::from_secs(120);
    let server = pods_cluster("dev", &[]);
    let host = start_live(config, &server);
    approve_plugin(&host);
    assert!(host.wait_for(STEP, plugin_waits), "{:?}", host.connection());
    host.answer(ConnectionCommand::Cancel).expect("answer sent");
    assert!(
        host.wait_for(STEP, plugin_cancelled),
        "{:?}",
        host.connection()
    );
    // "Réessayer" runs the plugin again, and "Annuler" still stops it.
    host.answer(ConnectionCommand::Retry).expect("answer sent");
    assert!(host.wait_for(STEP, plugin_waits), "{:?}", host.connection());
    host.answer(ConnectionCommand::Cancel).expect("answer sent");
    assert!(
        host.wait_for(STEP, plugin_cancelled),
        "the cancel of a retried run is read: {:?}",
        host.connection()
    );
    // Quitting (or opening another context) never waits for a retried run.
    host.answer(ConnectionCommand::Retry).expect("answer sent");
    assert!(host.wait_for(STEP, plugin_waits), "{:?}", host.connection());
    let started = Instant::now();
    host.shutdown().expect("host stops");
    assert!(
        started.elapsed() < STEP,
        "the shutdown waited {:?}",
        started.elapsed()
    );
}
