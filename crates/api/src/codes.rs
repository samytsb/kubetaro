//! The single registry of codes.
//!
//! Every banner, status bar entry, diagnostic report line, chain rule, chain reason,
//! chain edge and proposed fix is identified by a [`Code`]. A code has a stable dotted
//! string form (for example `"watch.metadata_unsupported"`), used in JSON, in catalog keys
//! ([`crate::catalog`]) and in the diagnostic report.
//!
//! Adding a code: add the variant with its `#[serde(rename)]`, add the same string in
//! [`Code::as_str`], add the variant to [`Code::ALL`], and add its catalog entries.
//! The tests of this module check that the three stay in sync.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Parameters of a code: names to values, rendered by the catalog.
///
/// A `BTreeMap` keeps the JSON output deterministic. Parameter names come from [`param`].
/// Values are names, numbers or timestamps written as strings; never a Secret value.
pub type Params = BTreeMap<String, String>;

/// Parameter names shared by codes and catalogs.
pub mod param {
    /// Kubernetes kind name.
    pub const KIND: &str = "kind";
    /// Namespace of an object.
    pub const NAMESPACE: &str = "namespace";
    /// Name of an object.
    pub const NAME: &str = "name";
    /// Name of a key inside a Secret or a ConfigMap.
    pub const KEY: &str = "key";
    /// Name of a container.
    pub const CONTAINER: &str = "container";
    /// Name of a store (SecretStore or ClusterSecretStore).
    pub const STORE: &str = "store";
    /// Kind of a store (SecretStore or ClusterSecretStore).
    pub const STORE_KIND: &str = "store_kind";
    /// API verb (list, watch, get).
    pub const VERB: &str = "verb";
    /// API resource (secrets, pods).
    pub const RESOURCE: &str = "resource";
    /// User name as seen by SelfSubjectReview.
    pub const USER: &str = "user";
    /// Service account, `namespace:name`.
    pub const SERVICE_ACCOUNT: &str = "service_account";
    /// Name of an exec plugin.
    pub const PLUGIN: &str = "plugin";
    /// Context name.
    pub const CONTEXT: &str = "context";
    /// A number of seconds.
    pub const SECONDS: &str = "seconds";
    /// A count.
    pub const COUNT: &str = "count";
    /// A total (for "n of total").
    pub const TOTAL: &str = "total";
    /// A timestamp, as [`crate::UnixMillis`] written in decimal.
    pub const AT: &str = "at";
    /// An API version (`v1`, `v1beta1`).
    pub const VERSION: &str = "version";
    /// Old schema version.
    pub const FROM_VERSION: &str = "from_version";
    /// New schema version.
    pub const TO_VERSION: &str = "to_version";
    /// A JSON path inside an object (decode errors).
    pub const JSON_PATH: &str = "json_path";
    /// A file path.
    pub const PATH: &str = "path";
    /// The number of a version of a Deployment (`deployment.kubernetes.io/revision`).
    pub const REVISION: &str = "revision";
    /// The name of a finalizer.
    pub const FINALIZER: &str = "finalizer";
    /// Name of an Argo CD Application.
    pub const APPLICATION: &str = "application";
    /// A process exit code.
    pub const EXIT_CODE: &str = "exit_code";
    /// The API server URL of a context (`https://host:port`), never with credentials.
    pub const SERVER: &str = "server";
    /// A command line to copy and run in a terminal (`aws sso login --profile dev`,
    /// `kubectl auth can-i list secrets --namespace=payments`); never holds a secret.
    pub const COMMAND: &str = "command";
    /// The terminal an exec was launched in, or tried (`Terminal`, `gnome-terminal`).
    pub const TERMINAL: &str = "terminal";
    /// The shell of an exec (`sh`, `bash`).
    pub const SHELL: &str = "shell";
    /// An HTTP status, as text (`"500"`), or the state of a Pod or of a container
    /// (`"OOMKilled"`).
    pub const STATUS: &str = "status";
    /// The Status column of a Pod (`"CrashLoopBackOff"`), beside a `status` that only names
    /// how its container ended.
    pub const STATE: &str = "state";
    /// Why a container ended (`"Error"`, `"OOMKilled"`).
    pub const REASON: &str = "reason";
    /// The `message` of a Kubernetes `Status` answer, made display-safe and cut at 300
    /// characters; never a body, never Secret data.
    pub const MESSAGE: &str = "message";
    /// A port number, as text (`"8080"`).
    pub const PORT: &str = "port";
    /// The signal that ended a process, as text (`"9"`).
    pub const SIGNAL: &str = "signal";
    /// A line number in a text, from 1 (`"12"`): where an edited YAML draft fails.
    pub const LINE: &str = "line";
    /// A column number in a line, from 1 (`"7"`).
    pub const COLUMN: &str = "column";
}

/// The family of a code, given by the prefix of its string form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeFamily {
    /// `auth.*`: credentials and exec plugins.
    Auth,
    /// `rbac.*`: permissions.
    Rbac,
    /// `watch.*`: data sources.
    Watch,
    /// `store.*`: local SQLite store.
    Store,
    /// `decode.*`: decoding of cluster objects.
    Decode,
    /// `exec.*`: exec into a container.
    Exec,
    /// `incomplete.*`: the chain could not conclude.
    Incomplete,
    /// `rule.*`: chain rules; each gives the sentence of a track and of its cause node.
    Rule,
    /// `reason.*`: the state of one chain node.
    Reason,
    /// `edge.*`: the label of one chain edge.
    Edge,
    /// `fix.*`: a fix proposed by the chain, rendered as copyable text.
    Fix,
    /// `detail.*`: the detail view and its YAML tab.
    Detail,
    /// `logs.*`: the logs of a Pod or of a workload.
    Logs,
    /// `protected.*`: the confirmation and the gates of exec and delete (and the
    /// gates of "Afficher les valeurs").
    Protected,
    /// `reveal.*`: the full read of a Secret ("Afficher les valeurs", the YAML tab).
    Reveal,
    /// `delete.*`: the answer to the delete of one object.
    Delete,
    /// `edit.*`: the edit of one object from its YAML tab (the draft, its dry run and
    /// its one PATCH).
    Edit,
    /// `scale.*`: the answer to the scale of one workload (its one PATCH of
    /// `spec.replicas`).
    Scale,
    /// `restart.*`: the answer to the restart of one workload (its one PATCH of the
    /// `restartedAt` annotation of its Pod template).
    Restart,
    /// `cordon.*`: the answer to the cordon or the uncordon of one Node (its one PATCH
    /// of `spec.unschedulable`).
    Cordon,
    /// `suspend.*`: the answer to the suspend or the resume of one CronJob (its one
    /// PATCH of `spec.suspend`).
    Suspend,
    /// `trigger.*`: the answer to the trigger of one CronJob (the read of the CronJob,
    /// then the one POST of its Job).
    Trigger,
    /// `read.*`: what is read once was refused or failed: a log, the YAML or the Events of an
    /// object, the versions of a workload, or the object a confirmed action reads before it
    /// changes it.
    Read,
    /// `write.*`: the answer to a refresh, a sync, a resync, a renewal or a rollback (one
    /// family for all of them: the parameters name the kind and the object).
    Write,
    /// `create.*`: the objects created from a text of manifests (the text, the dry runs,
    /// the `POST`s).
    Create,
    /// `group.*`: a group action that has no popup, and why it skips an object.
    Group,
    /// `port_forward.*`: a port-forward that cannot start or that ended.
    PortForward,
    /// `assistant.*`: the cluster assistant (settings, its server, its tools).
    Assistant,
    /// `usage_history.*`: the CPU and memory of the past, read from a Prometheus.
    UsageHistory,
    /// `access.*`: the roles and the bindings read for the page of the access rights.
    Access,
    /// `generic.*`: fallback codes.
    Generic,
}

/// Every code the core can emit.
///
/// The serde form is the dotted string. An unknown string deserializes to
/// [`Code::Unknown`], so that a consumer reading a newer output falls back to a generic
/// message. The producer never emits `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Code {
    // ---- auth.* ----
    /// An exec plugin did not answer in time.
    #[serde(rename = "auth.plugin_timeout")]
    AuthPluginTimeout,
    /// An exec plugin binary was not found on the resolved PATH.
    #[serde(rename = "auth.plugin_not_found")]
    AuthPluginNotFound,
    /// An exec plugin failed (non-zero exit).
    #[serde(rename = "auth.plugin_failed")]
    AuthPluginFailed,
    /// An exec plugin needs a TTY.
    #[serde(rename = "auth.plugin_needs_tty")]
    AuthPluginNeedsTty,
    /// Credentials expired; the catalog gives the command to run again.
    #[serde(rename = "auth.credentials_expired")]
    AuthCredentialsExpired,
    /// `auth-provider: oidc` is not supported.
    #[serde(rename = "auth.oidc_unsupported")]
    AuthOidcUnsupported,
    /// The confirmed identity differs from the one of the cache.
    #[serde(rename = "auth.identity_changed")]
    AuthIdentityChanged,
    /// No kubeconfig file exists at any path of the list (`KUBECONFIG`, `--kubeconfig`,
    /// default path).
    #[serde(rename = "auth.kubeconfig_not_found")]
    AuthKubeconfigNotFound,
    /// A kubeconfig file (or a file it names, such as a CA file) cannot be read or parsed.
    /// The parameters give the path and a location, never the YAML text.
    #[serde(rename = "auth.kubeconfig_invalid")]
    AuthKubeconfigInvalid,
    /// A kubeconfig file opened in the app reads well but holds no context. The
    /// parameters give the path, never the YAML text.
    #[serde(rename = "auth.kubeconfig_no_contexts")]
    AuthKubeconfigNoContexts,
    /// A kubeconfig file opened in the app holds only contexts the list already has (the
    /// first file that defines a name wins): adding it would change nothing. The
    /// parameters give the path, never the YAML text.
    #[serde(rename = "auth.kubeconfig_no_new_contexts")]
    AuthKubeconfigNoNewContexts,
    /// "Open a kubeconfig file…" refused a new file: as many files as the app keeps are
    /// already opened in it (remembered from one launch to the next); one must be
    /// forgotten first. The parameters give the path, never the YAML text.
    #[serde(rename = "auth.kubeconfig_too_many_files")]
    AuthKubeconfigTooManyFiles,
    /// The kubeconfig has no context, or no current context and none was chosen.
    #[serde(rename = "auth.no_context")]
    AuthNoContext,
    /// The chosen context (or the cluster or user it names) is not in the kubeconfig.
    #[serde(rename = "auth.context_not_found")]
    AuthContextNotFound,
    /// The kubeconfig user asks for an unsupported method (an `auth-provider` other than
    /// oidc, basic auth).
    #[serde(rename = "auth.provider_unsupported")]
    AuthProviderUnsupported,
    /// A token file, client certificate or client key cannot be read or parsed.
    #[serde(rename = "auth.credentials_unreadable")]
    AuthCredentialsUnreadable,
    /// The API server answered 401 even with freshly obtained credentials.
    #[serde(rename = "auth.unauthorized")]
    AuthUnauthorized,
    /// The user cancelled a running exec plugin ("Annuler").
    #[serde(rename = "auth.plugin_cancelled")]
    AuthPluginCancelled,
    /// The exec plugin was never approved (or its command, arguments, environment or
    /// kubeconfig path changed since): it does not run.
    #[serde(rename = "auth.plugin_not_approved")]
    AuthPluginNotApproved,
    /// The exec plugin exited 0 but its output is not a valid `ExecCredential`.
    #[serde(rename = "auth.plugin_invalid_output")]
    AuthPluginInvalidOutput,
    /// "Ajouter un dossier…" (a plugin not found) refused the folder picked: it is not
    /// an absolute path of an existing folder that `preferences.toml` can keep (UTF-8,
    /// no NUL byte, not too long). The parameters give the path.
    #[serde(rename = "auth.plugin_folder_invalid")]
    AuthPluginFolderInvalid,
    /// "Ajouter un dossier…" refused a new folder: as many plugin folders as the app keeps
    /// are already added (remembered from one launch to the next); one must be removed
    /// from `preferences.toml` first. The parameters give the path.
    #[serde(rename = "auth.plugin_too_many_folders")]
    AuthPluginTooManyFolders,
    /// The TLS handshake with the API server failed (untrusted certificate, name
    /// mismatch, refused client certificate).
    #[serde(rename = "auth.tls_failed")]
    AuthTlsFailed,
    /// The context uses `insecure-skip-tls-verify`: the permanent badge.
    #[serde(rename = "auth.tls_verification_disabled")]
    AuthTlsVerificationDisabled,

    // ---- rbac.* ----
    /// A list, watch or get was refused (403).
    #[serde(rename = "rbac.forbidden")]
    RbacForbidden,
    /// SelfSubjectRulesReview answered `incomplete: true`.
    #[serde(rename = "rbac.rules_incomplete")]
    RbacRulesIncomplete,
    /// The namespace cap is reached ("50 namespaces of 83 (cap)").
    #[serde(rename = "rbac.namespace_cap")]
    RbacNamespaceCap,

    // ---- watch.* ----
    /// The server did not answer in the metadata-only media type.
    #[serde(rename = "watch.metadata_unsupported")]
    WatchMetadataUnsupported,
    /// The watch got `410 Gone` and is listing again.
    #[serde(rename = "watch.relist")]
    WatchRelist,
    /// The API server throttles the app (429).
    #[serde(rename = "watch.throttled")]
    WatchThrottled,
    /// A watch, or a list that the app asks again by itself, failed for another reason. What is
    /// read once says `read.failed`.
    #[serde(rename = "watch.error")]
    WatchError,
    /// A wall-clock jump or a system wake-up was detected.
    #[serde(rename = "watch.clock_jump")]
    WatchClockJump,
    /// ESO is not installed in the cluster.
    #[serde(rename = "watch.eso_absent")]
    WatchEsoAbsent,
    /// ESO is served in an unsupported version.
    #[serde(rename = "watch.eso_version_unsupported")]
    WatchEsoVersionUnsupported,
    /// The API server cannot be reached (name resolution, connection refused or reset,
    /// timeout).
    #[serde(rename = "watch.unreachable")]
    WatchUnreachable,
    /// The proxy (`proxy-url`, `HTTPS_PROXY`) refused or failed the connection.
    #[serde(rename = "watch.proxy_failed")]
    WatchProxyFailed,

    // ---- store.* ----
    /// The disk is full.
    #[serde(rename = "store.disk_full")]
    StoreDiskFull,
    /// The store file or folder is not writable.
    #[serde(rename = "store.permission_denied")]
    StorePermissionDenied,
    /// The single-instance lock is already taken.
    #[serde(rename = "store.locked")]
    StoreLocked,
    /// The database was corrupt; it was renamed and rebuilt.
    #[serde(rename = "store.corrupt_rebuilt")]
    StoreCorruptRebuilt,
    /// The database has a newer schema; the app runs in memory only.
    #[serde(rename = "store.schema_newer")]
    StoreSchemaNewer,
    /// Another SQLite or I/O error.
    #[serde(rename = "store.io")]
    StoreIo,
    /// A stored payload could not be read back.
    #[serde(rename = "store.payload_invalid")]
    StorePayloadInvalid,

    // ---- decode.* ----
    /// The input is not valid JSON.
    #[serde(rename = "decode.invalid_json")]
    DecodeInvalidJson,
    /// A required field is missing.
    #[serde(rename = "decode.missing_field")]
    DecodeMissingField,
    /// A field has an unexpected type or value.
    #[serde(rename = "decode.invalid_value")]
    DecodeInvalidValue,
    /// The object `apiVersion` is not supported.
    #[serde(rename = "decode.unsupported_version")]
    DecodeUnsupportedVersion,
    /// The object `kind` is not the expected one.
    #[serde(rename = "decode.unexpected_kind")]
    DecodeUnexpectedKind,
    /// A timestamp is not valid RFC 3339.
    #[serde(rename = "decode.invalid_timestamp")]
    DecodeInvalidTimestamp,
    /// A `metadata.uid` is not a valid UUID.
    #[serde(rename = "decode.invalid_uid")]
    DecodeInvalidUid,

    // ---- exec.* ----
    /// `kubectl` was not found on the resolved PATH.
    #[serde(rename = "exec.kubectl_not_found")]
    ExecKubectlNotFound,
    /// An argument contains NUL or a newline.
    #[serde(rename = "exec.invalid_argument")]
    ExecInvalidArgument,
    /// No terminal could be launched.
    #[serde(rename = "exec.terminal_not_found")]
    ExecTerminalNotFound,
    /// The temporary exec script could not be written.
    #[serde(rename = "exec.script_failed")]
    ExecScriptFailed,
    /// The terminal command started but failed (non-zero exit before the script ran).
    #[serde(rename = "exec.launch_failed")]
    ExecLaunchFailed,

    // ---- incomplete.* ----
    /// The chain crosses a kind with undecoded objects: it never says "no anomaly".
    #[serde(rename = "incomplete.decode")]
    IncompleteDecode,

    // ---- rule.* (chain rules, by priority order: see RULE_PRIORITY) ----
    /// Secret absent (asserted only with a live Secret watch of the namespace).
    #[serde(rename = "rule.secret_missing")]
    RuleSecretMissing,
    /// Key absent, mapped by `spec.data[].secretKey`, and the ExternalSecret is failing.
    #[serde(rename = "rule.key_missing_sync_failed")]
    RuleKeyMissingSyncFailed,
    /// Key absent and not mapped by the ExternalSecret (no `dataFrom`, no template).
    #[serde(rename = "rule.key_unmapped")]
    RuleKeyUnmapped,
    /// Key absent in any other case (`dataFrom`, template): cause undetermined.
    #[serde(rename = "rule.key_missing_undetermined")]
    RuleKeyMissingUndetermined,
    /// The Secret exists but ESO cannot sync it anymore; Pods run with old values (warning).
    #[serde(rename = "rule.secret_stale")]
    RuleSecretStale,
    /// ConfigMap absent.
    #[serde(rename = "rule.config_map_missing")]
    RuleConfigMapMissing,
    /// Key absent from a ConfigMap.
    #[serde(rename = "rule.config_map_key_missing")]
    RuleConfigMapKeyMissing,
    /// An imagePullSecret is involved (warning, or error with access denied).
    #[serde(rename = "rule.image_pull_secret")]
    RuleImagePullSecret,
    /// `creationPolicy: None`: the Secret is not managed by ESO.
    #[serde(rename = "rule.secret_unmanaged")]
    RuleSecretUnmanaged,
    /// The ExternalSecret is failing (no Pod is the starting point).
    #[serde(rename = "rule.external_secret_failing")]
    RuleExternalSecretFailing,
    /// The store of the ExternalSecret is not ready.
    #[serde(rename = "rule.store_not_ready")]
    RuleStoreNotReady,
    /// A link of the chain is forbidden (403); probable lead.
    #[serde(rename = "rule.link_forbidden")]
    RuleLinkForbidden,
    /// An entry of `spec.data[]` or `dataFrom[]` uses its own `sourceRef`: not tracked.
    #[serde(rename = "rule.store_per_entry_untracked")]
    RuleStorePerEntryUntracked,
    /// The cause is not tracked; the node shows the kubelet message.
    #[serde(rename = "rule.cause_untracked")]
    RuleCauseUntracked,
    /// No anomaly in the tracked objects.
    #[serde(rename = "rule.no_anomaly")]
    RuleNoAnomaly,

    // ---- reason.* (state of one chain node) ----
    /// The starting point of the chain.
    #[serde(rename = "reason.starting_point")]
    ReasonStartingPoint,
    /// The Pod is not Ready.
    #[serde(rename = "reason.pod_not_ready")]
    ReasonPodNotReady,
    /// The Pod fails, for a reason without a code of its own.
    #[serde(rename = "reason.pod_failing")]
    ReasonPodFailing,
    /// The Pod or its containers are fine.
    #[serde(rename = "reason.healthy")]
    ReasonHealthy,
    /// A container is in `CreateContainerConfigError`.
    #[serde(rename = "reason.create_container_config_error")]
    ReasonCreateContainerConfigError,
    /// A container is in `ContainerCreating` with a `FailedMount` event.
    #[serde(rename = "reason.failed_mount")]
    ReasonFailedMount,
    /// A container is in `ImagePullBackOff` or `ErrImagePull`.
    #[serde(rename = "reason.image_pull_back_off")]
    ReasonImagePullBackOff,
    /// The object does not exist.
    #[serde(rename = "reason.object_absent")]
    ReasonObjectAbsent,
    /// The object cannot be read (403).
    #[serde(rename = "reason.object_forbidden")]
    ReasonObjectForbidden,
    /// The object could not be decoded ("undecoded (vX)").
    #[serde(rename = "reason.object_undecoded")]
    ReasonObjectUndecoded,
    /// A key is absent from a Secret or a ConfigMap.
    #[serde(rename = "reason.key_absent")]
    ReasonKeyAbsent,
    /// The ExternalSecret has `Ready=False`.
    #[serde(rename = "reason.sync_failed")]
    ReasonSyncFailed,
    /// The ExternalSecret is synced.
    #[serde(rename = "reason.synced")]
    ReasonSynced,
    /// The ExternalSecret has no known `Ready` status yet (sync state unknown).
    #[serde(rename = "reason.sync_unknown")]
    ReasonSyncUnknown,
    /// The ExternalSecret is synced but late: its last success is older than twice its
    /// refresh interval.
    #[serde(rename = "reason.sync_late")]
    ReasonSyncLate,
    /// The store has `Ready=False`.
    #[serde(rename = "reason.store_not_ready")]
    ReasonStoreNotReady,
    /// The store is ready.
    #[serde(rename = "reason.store_ready")]
    ReasonStoreReady,
    /// The Secret is not managed by ESO (`creationPolicy: None`).
    #[serde(rename = "reason.not_managed_by_eso")]
    ReasonNotManagedByEso,

    // ---- edge.* ----
    /// "reads the key via secretKeyRef".
    #[serde(rename = "edge.secret_key_ref")]
    EdgeSecretKeyRef,
    /// "reads the key via configMapKeyRef".
    #[serde(rename = "edge.config_map_key_ref")]
    EdgeConfigMapKeyRef,
    /// "mounts as a volume" (secret, configMap or projected volume).
    #[serde(rename = "edge.volume")]
    EdgeVolume,
    /// "imports via envFrom".
    #[serde(rename = "edge.env_from")]
    EdgeEnvFrom,
    /// "pulls the image with" (imagePullSecrets).
    #[serde(rename = "edge.image_pull")]
    EdgeImagePull,
    /// "writes" (ExternalSecret to Secret).
    #[serde(rename = "edge.writes")]
    EdgeWrites,
    /// "reads from the store" (ExternalSecret to store).
    #[serde(rename = "edge.reads_from_store")]
    EdgeReadsFromStore,
    /// "belongs to" (Pod to its direct owner, or Secret to its owner ExternalSecret).
    #[serde(rename = "edge.owned_by")]
    EdgeOwnedBy,

    // ---- fix.* ----
    /// Add key `key` to `spec.data` of ExternalSecret `namespace`/`name`.
    #[serde(rename = "fix.add_key_to_spec_data")]
    FixAddKeyToSpecData,
    /// Create Secret `namespace`/`name`, or fix the reference.
    #[serde(rename = "fix.create_secret")]
    FixCreateSecret,
    /// Create ConfigMap `namespace`/`name`, or fix the reference.
    #[serde(rename = "fix.create_config_map")]
    FixCreateConfigMap,
    /// Add key `key` to ConfigMap `namespace`/`name`.
    #[serde(rename = "fix.add_key_to_config_map")]
    FixAddKeyToConfigMap,
    /// Inspect the store `store` and its provider credentials.
    #[serde(rename = "fix.inspect_store")]
    FixInspectStore,
    /// Inspect the remote key of the ExternalSecret in the provider.
    #[serde(rename = "fix.inspect_remote_key")]
    FixInspectRemoteKey,
    /// `kubectl auth can-i <verb> <resource> -n <namespace> --context <context>`.
    #[serde(rename = "fix.check_can_i")]
    FixCheckCanI,
    /// Mark the reference `optional: true` if the key is really optional.
    #[serde(rename = "fix.mark_optional")]
    FixMarkOptional,

    // ---- detail.* ----
    /// The object of a YAML or log request does not exist (404).
    #[serde(rename = "detail.not_found")]
    DetailNotFound,
    /// The YAML and the logs need the cluster, and the host is not connected (or runs a
    /// recording).
    #[serde(rename = "detail.offline")]
    DetailOffline,
    /// The object is larger than the YAML tab reads.
    #[serde(rename = "detail.too_large")]
    DetailTooLarge,

    // ---- logs.* ----
    /// `--previous` was asked but the container has no previous instance ("aucun
    /// conteneur précédent").
    #[serde(rename = "logs.no_previous_container")]
    LogsNoPreviousContainer,

    // ---- protected.* ----
    /// Exec and delete stay disabled while the identity is not confirmed.
    #[serde(rename = "protected.identity_unconfirmed")]
    ProtectedIdentityUnconfirmed,
    /// The action needs a connection to the cluster, and the host is not connected.
    #[serde(rename = "protected.offline")]
    ProtectedOffline,
    /// The confirmation answers a request that is no longer pending (cancelled,
    /// replaced, or of another context), or the context, the identity or the object
    /// changed since the popup showed it.
    #[serde(rename = "protected.request_stale")]
    ProtectedRequestStale,
    /// The action does not apply to this object (the values of a Secret that is not the
    /// one open in the detail, or whose name cannot go in a URL; an exec on another
    /// kind, an invalid container name).
    #[serde(rename = "protected.invalid_target")]
    ProtectedInvalidTarget,
    /// The app does not hold the uid of the object to scale, restart, cordon, suspend,
    /// trigger, refresh, sync, resync or renew yet (neither its open detail nor the row of
    /// its list): nothing was sent.
    #[serde(rename = "protected.uid_unknown")]
    ProtectedUidUnknown,
    /// `helm` already changes this release: one change at a time for each.
    #[serde(rename = "protected.release_busy")]
    ProtectedReleaseBusy,
    /// The object of the detail is gone from the cluster: nothing can be done to it.
    #[serde(rename = "protected.object_gone")]
    ProtectedObjectGone,

    // ---- reveal.*: the full read of a Secret ("Afficher les valeurs", the YAML tab) ----
    /// The Secret cannot be read in full (403); the parameters carry the `kubectl auth
    /// can-i get secrets` command and the user.
    #[serde(rename = "reveal.forbidden")]
    RevealForbidden,
    /// The Secret does not exist (404).
    #[serde(rename = "reveal.secret_absent")]
    RevealSecretAbsent,
    /// The Secret is larger than the full read accepts.
    #[serde(rename = "reveal.too_large")]
    RevealTooLarge,
    /// The answer is not the Secret asked for (media type, kind, name, namespace or a
    /// value that is not base64).
    #[serde(rename = "reveal.invalid_answer")]
    RevealInvalidAnswer,

    // ---- delete.* ----
    /// The delete was refused (403); the parameters carry the `kubectl auth can-i
    /// delete` command and the user.
    #[serde(rename = "delete.forbidden")]
    DeleteForbidden,
    /// The object is already gone (404): nothing was deleted.
    #[serde(rename = "delete.not_found")]
    DeleteNotFound,
    /// The object changed since it was shown (409: its uid is no longer the one shown):
    /// nothing was deleted.
    #[serde(rename = "delete.conflict")]
    DeleteConflict,
    /// The API server refused the delete with another status.
    #[serde(rename = "delete.failed")]
    DeleteFailed,
    /// No answer in time (or the connection dropped after the request left): the
    /// object may have been deleted.
    #[serde(rename = "delete.no_answer")]
    DeleteNoAnswer,
    /// The app does not hold the uid of the object yet: nothing was sent.
    #[serde(rename = "delete.uid_unknown")]
    DeleteUidUnknown,

    // ---- edit.* ----
    /// The draft is not one valid YAML mapping (`line` and `column` when known; never
    /// the parser's message, which can quote the draft): nothing was sent.
    #[serde(rename = "edit.invalid_yaml")]
    EditInvalidYaml,
    /// The draft changes `apiVersion`, `kind`, `metadata.name`, `metadata.namespace`,
    /// `metadata.uid` or `metadata.resourceVersion` (`json_path`): nothing was sent.
    #[serde(rename = "edit.identity_changed")]
    EditIdentityChanged,
    /// The draft changes a list (or a key) whose text the YAML tab shows cleaned
    /// (control or bidi characters removed): the patch would write the cleaned copy.
    /// Nothing was sent (`json_path`).
    #[serde(rename = "edit.lossy_list")]
    EditLossyList,
    /// The draft changes nothing: nothing was sent.
    #[serde(rename = "edit.no_change")]
    EditNoChange,
    /// The host holds no read of the object to compare the draft with (its YAML tab
    /// was not read, was read again, or showed its metadata only): nothing was sent.
    #[serde(rename = "edit.not_read")]
    EditNotRead,
    /// The edit was refused (403); the parameters carry the `kubectl auth can-i patch`
    /// command and the user.
    #[serde(rename = "edit.forbidden")]
    EditForbidden,
    /// The object is gone (404): nothing was changed.
    #[serde(rename = "edit.not_found")]
    EditNotFound,
    /// The object changed since it was read (409: its resourceVersion or uid is no
    /// longer the one read): nothing was changed; the draft stays. The editor of the UI
    /// says it too, with nothing sent, when the Secret it edits changed while its values
    /// were shown (its YAML read went).
    #[serde(rename = "edit.conflict")]
    EditConflict,
    /// The API server refused the change as invalid (400 or 422; the causes come with
    /// the event): nothing was changed.
    #[serde(rename = "edit.invalid")]
    EditInvalid,
    /// The API server refused the edit with another status.
    #[serde(rename = "edit.failed")]
    EditFailed,
    /// No answer in time (or the connection dropped after the PATCH left): the change
    /// may have been applied.
    #[serde(rename = "edit.no_answer")]
    EditNoAnswer,

    // ---- scale.* ----
    /// The scale was refused (403); the parameters carry the `kubectl auth can-i patch`
    /// command and the user.
    #[serde(rename = "scale.forbidden")]
    ScaleForbidden,
    /// The workload is gone (404): nothing was changed.
    #[serde(rename = "scale.not_found")]
    ScaleNotFound,
    /// The workload changed since it was shown (its uid is no longer the one shown: the
    /// API server refuses the uid as immutable, 422 on `metadata.uid`, or answers 409):
    /// nothing was changed.
    #[serde(rename = "scale.conflict")]
    ScaleConflict,
    /// The API server refused the replicas as invalid (400 or 422; the causes come with
    /// the event): nothing was changed.
    #[serde(rename = "scale.invalid")]
    ScaleInvalid,
    /// The API server refused the scale with another status.
    #[serde(rename = "scale.failed")]
    ScaleFailed,
    /// No answer in time (or the connection dropped after the PATCH left): the scale
    /// may have been applied.
    #[serde(rename = "scale.no_answer")]
    ScaleNoAnswer,

    // ---- restart.* ----
    /// The restart was refused (403); the parameters carry the `kubectl auth can-i
    /// patch` command and the user.
    #[serde(rename = "restart.forbidden")]
    RestartForbidden,
    /// The workload is gone (404): nothing was changed.
    #[serde(rename = "restart.not_found")]
    RestartNotFound,
    /// The workload changed since it was shown (its uid is no longer the one shown: the
    /// API server refuses the uid as immutable, 422 on `metadata.uid`, or answers 409):
    /// nothing was changed.
    #[serde(rename = "restart.conflict")]
    RestartConflict,
    /// The API server refused the change as invalid (400 or 422; the causes come with
    /// the event): nothing was changed.
    #[serde(rename = "restart.invalid")]
    RestartInvalid,
    /// The API server refused the restart with another status.
    #[serde(rename = "restart.failed")]
    RestartFailed,
    /// No answer in time (or the connection dropped after the PATCH left): the restart
    /// may have been applied.
    #[serde(rename = "restart.no_answer")]
    RestartNoAnswer,

    // ---- cordon.* ----
    /// The cordon or uncordon was refused (403); the parameters carry the `kubectl auth can-i patch`
    /// command and the user.
    #[serde(rename = "cordon.forbidden")]
    CordonForbidden,
    /// The Node is gone (404): nothing was changed.
    #[serde(rename = "cordon.not_found")]
    CordonNotFound,
    /// The Node changed since it was shown (its uid is no longer the one shown: the API
    /// server refuses the uid as immutable, 422 on `metadata.uid`, or answers 409):
    /// nothing was changed.
    #[serde(rename = "cordon.conflict")]
    CordonConflict,
    /// The API server refused the change as invalid (400 or 422; the causes come with
    /// the event): nothing was changed.
    #[serde(rename = "cordon.invalid")]
    CordonInvalid,
    /// The API server refused the cordon or uncordon with another status.
    #[serde(rename = "cordon.failed")]
    CordonFailed,
    /// No answer in time (or the connection dropped after the request left): the
    /// cordon or uncordon may have been applied.
    #[serde(rename = "cordon.no_answer")]
    CordonNoAnswer,

    // ---- suspend.* ----
    /// The suspend or resume was refused (403); the parameters carry the `kubectl auth can-i patch`
    /// command and the user.
    #[serde(rename = "suspend.forbidden")]
    SuspendForbidden,
    /// The CronJob is gone (404): nothing was changed.
    #[serde(rename = "suspend.not_found")]
    SuspendNotFound,
    /// The CronJob changed since it was shown (its uid is no longer the one shown: the
    /// API server refuses the uid as immutable, 422 on `metadata.uid`, or answers 409):
    /// nothing was changed.
    #[serde(rename = "suspend.conflict")]
    SuspendConflict,
    /// The API server refused the change as invalid (400 or 422; the causes come with
    /// the event): nothing was changed.
    #[serde(rename = "suspend.invalid")]
    SuspendInvalid,
    /// The API server refused the suspend or resume with another status.
    #[serde(rename = "suspend.failed")]
    SuspendFailed,
    /// No answer in time (or the connection dropped after the request left): the
    /// suspend or resume may have been applied.
    #[serde(rename = "suspend.no_answer")]
    SuspendNoAnswer,

    // ---- trigger.* ----
    /// The trigger was refused (403); the parameters carry the `kubectl auth can-i create`
    /// command and the user.
    #[serde(rename = "trigger.forbidden")]
    TriggerForbidden,
    /// The CronJob is gone (404): nothing was changed.
    #[serde(rename = "trigger.not_found")]
    TriggerNotFound,
    /// The CronJob changed since it was shown (its uid is no longer the one shown), or
    /// a Job of that name exists already (409): nothing was created.
    #[serde(rename = "trigger.conflict")]
    TriggerConflict,
    /// The API server refused the Job as invalid (400 or 422; the causes come with
    /// the event): nothing was changed.
    #[serde(rename = "trigger.invalid")]
    TriggerInvalid,
    /// The API server refused the trigger with another status.
    #[serde(rename = "trigger.failed")]
    TriggerFailed,
    /// No answer in time (or the connection dropped after the request left): the
    /// trigger may have been created.
    #[serde(rename = "trigger.no_answer")]
    TriggerNoAnswer,

    // ---- read.* ----
    /// The API server refused to give the object, or a list of them (403): nothing was
    /// changed. The parameters carry the `kubectl auth can-i` command and the user.
    #[serde(rename = "read.forbidden")]
    ReadForbidden,
    /// The API server answered the reading with another status, or with something that is
    /// not the object: nothing was changed, and nothing asks again by itself.
    #[serde(rename = "read.failed")]
    ReadFailed,

    // ---- write.* ----
    /// The change was refused (403); the parameters carry the `kubectl auth can-i`
    /// command and the user.
    #[serde(rename = "write.forbidden")]
    WriteForbidden,
    /// The object is gone (404): nothing was changed.
    #[serde(rename = "write.not_found")]
    WriteNotFound,
    /// The object changed since it was shown (its uid is no longer the one shown, a sync
    /// no longer deploys the revision shown, or somebody else wrote it in between: 409):
    /// nothing was changed.
    #[serde(rename = "write.conflict")]
    WriteConflict,
    /// The API server refused the change as invalid (400 or 422; the causes come with
    /// the event): nothing was changed.
    #[serde(rename = "write.invalid")]
    WriteInvalid,
    /// The API server refused the request with another status.
    #[serde(rename = "write.failed")]
    WriteFailed,
    /// No answer in time (or the connection dropped after the request left): the
    /// change may have been applied.
    #[serde(rename = "write.no_answer")]
    WriteNoAnswer,
    /// Argo CD already runs an operation on the Application (a sync, or a rollback):
    /// nothing was sent.
    #[serde(rename = "write.sync_running")]
    WriteSyncRunning,
    /// cert-manager is already issuing the Certificate: nothing was sent.
    #[serde(rename = "write.renew_running")]
    WriteRenewRunning,
    /// The rollout of the Deployment is paused, so it cannot be rolled back (as `kubectl
    /// rollout undo` refuses it): nothing was sent.
    #[serde(rename = "write.rollout_paused")]
    WriteRolloutPaused,
    /// The Deployment or the Application no longer keeps the version (`revision`), or the
    /// Deployment keeps no other than the current one: nothing was sent.
    #[serde(rename = "write.revision_gone")]
    WriteRevisionGone,
    /// The version (`revision`) is the one in place already: nothing was sent.
    #[serde(rename = "write.revision_current")]
    WriteRevisionCurrent,
    /// Argo CD syncs the Application by itself, so it cannot go back to a version (as `argocd
    /// app rollback` refuses it): nothing was sent.
    #[serde(rename = "write.auto_sync")]
    WriteAutoSync,
    /// The Application is being deleted, so it cannot go back to a version: nothing was sent.
    #[serde(rename = "write.being_deleted")]
    WriteBeingDeleted,
    /// Argo CD kept no source with the version (`revision`), as before its version 0.12:
    /// nothing was sent.
    #[serde(rename = "write.revision_no_source")]
    WriteRevisionNoSource,
    /// The object is not being deleted (any more): no finalizer of it is taken away, nothing
    /// was sent.
    #[serde(rename = "write.not_deleting")]
    WriteNotDeleting,
    /// The object does not have the finalizer (`finalizer`) any more: nothing was sent.
    #[serde(rename = "write.finalizer_gone")]
    WriteFinalizerGone,
    /// No version of the Rollout comes: there is nothing to promote or to abort, nothing was
    /// sent.
    #[serde(rename = "write.rollout_idle")]
    WriteRolloutIdle,
    /// The Rollout was aborted: its steps begin again with a retry, nothing was sent.
    #[serde(rename = "write.rollout_aborted")]
    WriteRolloutAborted,
    /// The Rollout was not aborted: there is nothing to retry, nothing was sent.
    #[serde(rename = "write.rollout_not_aborted")]
    WriteRolloutNotAborted,
    /// The Rollout has no step to go to and is in no pause: nothing was sent.
    #[serde(rename = "write.rollout_no_step")]
    WriteRolloutNoStep,
    /// The spec of the Rollout holds it (`spec.paused`): it cannot go to the end, nothing was
    /// sent.
    #[serde(rename = "write.rollout_held")]
    WriteRolloutHeld,
    /// The Rollout asks for no Pod: there is nothing to restart, nothing was sent.
    #[serde(rename = "write.rollout_no_pods")]
    WriteRolloutNoPods,
    /// The manifest of the Rollout holds its pause, and Argo CD (`application`) would put it
    /// back: nothing was sent.
    #[serde(rename = "write.rollout_undone")]
    WriteRolloutUndone,
    /// Kyverno does not apply this rule any more, and refuses every change of it.
    #[serde(rename = "write.policy_not_applied")]
    WritePolicyNotApplied,
    /// The rule has this mode already.
    #[serde(rename = "write.policy_mode_same")]
    WritePolicyModeSame,
    /// The mode of the rule is changed in its YAML only.
    #[serde(rename = "write.policy_mode_fixed")]
    WritePolicyModeFixed,
    /// Kyverno takes no exception (`--enablePolicyException`).
    #[serde(rename = "write.exceptions_off")]
    WriteExceptionsOff,
    /// Kyverno names no namespace for the exceptions of its first family
    /// (`--exceptionNamespace`).
    #[serde(rename = "write.exceptions_no_namespace")]
    WriteExceptionsNoNamespace,
    /// The exception exists already.
    #[serde(rename = "write.exception_exists")]
    WriteExceptionExists,
    /// The exception is not there any more.
    #[serde(rename = "write.exception_gone")]
    WriteExceptionGone,

    // ---- create.* ----
    /// The cluster serves no such kind (`kind`, `version` is the `apiVersion` written), or
    /// did not when the app connected: nothing was sent.
    #[serde(rename = "create.unknown_kind")]
    CreateUnknownKind,
    /// The kind is defined by a CustomResourceDefinition of the same text: it must exist first.
    /// Nothing was sent.
    #[serde(rename = "create.definition_first")]
    CreateDefinitionFirst,
    /// The text holds this object twice: nothing was sent.
    #[serde(rename = "create.duplicate")]
    CreateDuplicate,
    /// A document has no `apiVersion`, `kind` or name, or is not an object: nothing was sent.
    #[serde(rename = "create.not_an_object")]
    CreateNotAnObject,
    /// The text holds no manifest: nothing was sent.
    #[serde(rename = "create.empty")]
    CreateEmpty,
    /// The text holds more than `count` objects: nothing was sent.
    #[serde(rename = "create.too_many")]
    CreateTooMany,
    /// 403: the identity may not create this kind there.
    #[serde(rename = "create.forbidden")]
    CreateForbidden,
    /// 404: its namespace, or this version of its kind, does not exist.
    #[serde(rename = "create.not_found")]
    CreateNotFound,
    /// 409: an object of this kind and name exists already; it was not changed.
    #[serde(rename = "create.exists")]
    CreateExists,
    /// 400 or 422: the API server refuses the object, with its causes.
    #[serde(rename = "create.invalid")]
    CreateInvalid,
    /// Any other refusal (`status`).
    #[serde(rename = "create.failed")]
    CreateFailed,
    /// No answer came: the object may have been created.
    #[serde(rename = "create.no_answer")]
    CreateNoAnswer,

    // ---- group.* ----
    /// More objects are checked than one group action takes (`count` at most, `total`
    /// checked).
    #[serde(rename = "group.too_many")]
    GroupTooMany,
    /// A group action is still running.
    #[serde(rename = "group.running")]
    GroupRunning,
    /// Every object checked is skipped, or nothing is checked: nothing to send.
    #[serde(rename = "group.nothing_to_send")]
    GroupNothingToSend,
    /// Skipped by a cordon: the Node is cordoned already.
    #[serde(rename = "group.already_cordoned")]
    GroupAlreadyCordoned,
    /// Skipped by an uncordon: the Node is not cordoned.
    #[serde(rename = "group.already_uncordoned")]
    GroupAlreadyUncordoned,
    /// Skipped by a suspend: the CronJob is suspended already.
    #[serde(rename = "group.already_suspended")]
    GroupAlreadySuspended,
    /// Skipped by a resume: the CronJob is not suspended.
    #[serde(rename = "group.already_active")]
    GroupAlreadyActive,
    /// Skipped by a scale: the workload asks for this number of replicas already.
    #[serde(rename = "group.already_scaled")]
    GroupAlreadyScaled,

    // ---- port_forward.* ----
    /// kubectl is not on the resolved PATH (the path source as `path`).
    #[serde(rename = "port_forward.kubectl_not_found")]
    PortForwardKubectlNotFound,
    /// The most forwards run already (`count`).
    #[serde(rename = "port_forward.limit")]
    PortForwardLimit,
    /// The Service declares no TCP port.
    #[serde(rename = "port_forward.no_ports")]
    PortForwardNoPorts,
    /// The Service does not declare the remote port asked.
    #[serde(rename = "port_forward.port_not_declared")]
    PortForwardPortNotDeclared,
    /// A port is out of range (local: 1024 to 65535; remote: 1 to 65535).
    #[serde(rename = "port_forward.invalid_port")]
    PortForwardInvalidPort,
    /// The local port is taken (by another forward or another program).
    #[serde(rename = "port_forward.local_port_busy")]
    PortForwardLocalPortBusy,
    /// kubectl exited (`exit_code` or `signal`).
    #[serde(rename = "port_forward.exited")]
    PortForwardExited,
    /// kubectl lost the connection to the Pod.
    #[serde(rename = "port_forward.lost_connection")]
    PortForwardLostConnection,
    /// kubectl did not listen in time (`seconds`).
    #[serde(rename = "port_forward.start_timeout")]
    PortForwardStartTimeout,
    /// kubectl could not be started (`path`).
    #[serde(rename = "port_forward.spawn_failed")]
    PortForwardSpawnFailed,
    /// The Pod that answered is gone.
    #[serde(rename = "port_forward.pod_gone")]
    PortForwardPodGone,
    /// No Pod of the object is ready (`kind`, `name`), or the Pod does not run yet.
    #[serde(rename = "port_forward.pod_not_ready")]
    PortForwardPodNotReady,
    /// The object does not exist any more, or it is a Pod that ended (`kind`, `name`).
    #[serde(rename = "port_forward.target_gone")]
    PortForwardTargetGone,
    /// Nothing listens on the port in the Pod.
    #[serde(rename = "port_forward.refused")]
    PortForwardRefused,
    /// kubectl cannot reach the API server, or the API server the node of the Pod.
    #[serde(rename = "port_forward.unreachable")]
    PortForwardUnreachable,
    /// The credentials of kubectl were refused, or their plugin failed.
    #[serde(rename = "port_forward.sign_in")]
    PortForwardSignIn,
    /// The account has no right to forward a port here (403).
    #[serde(rename = "port_forward.forbidden")]
    PortForwardForbidden,
    /// A policy or a quota of the cluster refuses the forward (403).
    #[serde(rename = "port_forward.denied")]
    PortForwardDenied,
    /// The computer woke up: the forward runs again.
    #[serde(rename = "port_forward.woke_up")]
    PortForwardWokeUp,
    /// The identity, or the cluster or user of the context (`context`), is not the one
    /// "Démarrer" confirmed: no reconnection.
    #[serde(rename = "port_forward.changed")]
    PortForwardChanged,

    // ---- assistant.* ----
    /// The assistant is not set up (no base URL or no model).
    #[serde(rename = "assistant.not_configured")]
    AssistantNotConfigured,
    /// No API key is saved for the assistant.
    #[serde(rename = "assistant.no_key")]
    AssistantNoKey,
    /// The key store of the system (the Keychain, the Credential Manager, a keyring) gave
    /// no access to the API key (`status`: the number the Keychain answered).
    #[serde(rename = "assistant.keychain_failed")]
    AssistantKeychainFailed,
    /// The base URL in the preferences fails the check.
    #[serde(rename = "assistant.invalid_url")]
    AssistantInvalidUrl,
    /// The assistant server refused the API key (401).
    #[serde(rename = "assistant.unauthorized")]
    AssistantUnauthorized,
    /// The assistant server refused access (403, `message`).
    #[serde(rename = "assistant.forbidden")]
    AssistantForbidden,
    /// Nothing answers at the URL (404, `server`).
    #[serde(rename = "assistant.not_found")]
    AssistantNotFound,
    /// The server or the model refused the tools (`message`).
    #[serde(rename = "assistant.tools_refused")]
    AssistantToolsRefused,
    /// The assistant server rejected the request (`status`, `message`).
    #[serde(rename = "assistant.rejected")]
    AssistantRejected,
    /// The assistant server is limiting requests (429).
    #[serde(rename = "assistant.rate_limited")]
    AssistantRateLimited,
    /// The assistant server failed (`status`, `message`).
    #[serde(rename = "assistant.server_error")]
    AssistantServerError,
    /// The assistant server did not answer in time (`seconds`).
    #[serde(rename = "assistant.timeout")]
    AssistantTimeout,
    /// The assistant server cannot be reached (`server`).
    #[serde(rename = "assistant.unreachable")]
    AssistantUnreachable,
    /// The TLS connection to the assistant server failed (`server`).
    #[serde(rename = "assistant.tls_failed")]
    AssistantTlsFailed,
    /// The proxy refused the connection to the assistant server.
    #[serde(rename = "assistant.proxy_failed")]
    AssistantProxyFailed,
    /// The assistant server sent an answer the app cannot read.
    #[serde(rename = "assistant.bad_answer")]
    AssistantBadAnswer,
    /// A question is already running, or the context is still opening.
    #[serde(rename = "assistant.not_ready")]
    AssistantNotReady,
    /// Not connected: only the data the app holds could be read.
    #[serde(rename = "assistant.offline")]
    AssistantOffline,
    /// The object a tool asked for does not exist (`kind`, `name`).
    #[serde(rename = "assistant.absent")]
    AssistantAbsent,
    /// The assistant asked for a read the app refused.
    #[serde(rename = "assistant.invalid_call")]
    AssistantInvalidCall,

    // ---- usage_history.*: the CPU and memory of the past, read from a Prometheus ----
    /// The API server refuses the request to the Service (403); the parameters carry the
    /// `kubectl auth can-i` command and the user.
    #[serde(rename = "usage_history.forbidden")]
    UsageHistoryForbidden,
    /// The cluster has no such Service (404).
    #[serde(rename = "usage_history.not_found")]
    UsageHistoryNotFound,
    /// No Pod answers behind the Service, or not on this port (502, 503, 504).
    #[serde(rename = "usage_history.unreachable")]
    UsageHistoryUnreachable,
    /// No whole answer in time.
    #[serde(rename = "usage_history.timeout")]
    UsageHistoryTimeout,
    /// What answers behind the Service wants credentials of its own (401, 403), which the app
    /// does not have.
    #[serde(rename = "usage_history.refused")]
    UsageHistoryRefused,
    /// What answers behind the Service does not answer like a Prometheus.
    #[serde(rename = "usage_history.not_prometheus")]
    UsageHistoryNotPrometheus,
    /// The Prometheus could not compute the curves (`message` says why).
    #[serde(rename = "usage_history.query_failed")]
    UsageHistoryQueryFailed,
    /// The answer is larger than the app reads.
    #[serde(rename = "usage_history.too_large")]
    UsageHistoryTooLarge,
    /// The Prometheus holds several clusters: their numbers would be mixed up.
    #[serde(rename = "usage_history.several_clusters")]
    UsageHistorySeveralClusters,
    /// The Services of the cluster cannot be listed (403); the parameters carry the `kubectl
    /// auth can-i` command and the user.
    #[serde(rename = "usage_history.search_forbidden")]
    UsageHistorySearchForbidden,
    /// The Services of the cluster cannot be listed for another reason.
    #[serde(rename = "usage_history.search_failed")]
    UsageHistorySearchFailed,

    // ---- access.*: the roles and the bindings of the page of the access rights ----
    /// The account may not list this kind (403), named by `kind`; the parameters carry the
    /// `kubectl auth can-i` command and the user.
    #[serde(rename = "access.forbidden")]
    AccessForbidden,
    /// There are more objects of this kind than the app reads.
    #[serde(rename = "access.too_many")]
    AccessTooMany,
    /// This kind was not read to its end in time.
    #[serde(rename = "access.timeout")]
    AccessTimeout,
    /// This kind could not be read for another reason.
    #[serde(rename = "access.failed")]
    AccessFailed,

    // ---- generic.* ----
    /// The settings file cannot be read or parsed; defaults are used.
    #[serde(rename = "generic.settings_invalid")]
    GenericSettingsInvalid,
    /// The core panicked and was restarted; the path names `panic-<time>.txt`.
    #[serde(rename = "generic.engine_restarted")]
    GenericEngineRestarted,
    /// The core panicked too often (3 restarts in 10 minutes): the app stays offline.
    #[serde(rename = "generic.engine_offline")]
    GenericEngineOffline,
    /// The fallback for a code this build does not know (never emitted by the producer).
    #[serde(other, rename = "generic.unknown")]
    Unknown,
}

/// Chain rules ordered by priority, highest first.
///
/// The chain orders its tracks by severity first (errors before warnings, and what no rule
/// explains of the Pod itself as an error), then by this list, then by path: the main track is
/// the track of the first error rule of this list that fired, or of the first warning rule when
/// no error rule fired. The other tracks go under "Other leads (n)".
pub const RULE_PRIORITY: [Code; 15] = [
    Code::RuleSecretMissing,
    Code::RuleKeyMissingSyncFailed,
    Code::RuleKeyUnmapped,
    Code::RuleKeyMissingUndetermined,
    Code::RuleSecretStale,
    Code::RuleConfigMapMissing,
    Code::RuleConfigMapKeyMissing,
    Code::RuleImagePullSecret,
    Code::RuleStoreNotReady,
    Code::RuleExternalSecretFailing,
    Code::RuleLinkForbidden,
    Code::RuleSecretUnmanaged,
    Code::RuleStorePerEntryUntracked,
    Code::RuleCauseUntracked,
    Code::RuleNoAnomaly,
];

impl Code {
    /// Every code, in declaration order.
    pub const ALL: [Code; 278] = [
        Code::AuthPluginTimeout,
        Code::AuthPluginNotFound,
        Code::AuthPluginFailed,
        Code::AuthPluginNeedsTty,
        Code::AuthCredentialsExpired,
        Code::AuthOidcUnsupported,
        Code::AuthIdentityChanged,
        Code::AuthKubeconfigNotFound,
        Code::AuthKubeconfigInvalid,
        Code::AuthKubeconfigNoContexts,
        Code::AuthKubeconfigNoNewContexts,
        Code::AuthKubeconfigTooManyFiles,
        Code::AuthNoContext,
        Code::AuthContextNotFound,
        Code::AuthProviderUnsupported,
        Code::AuthCredentialsUnreadable,
        Code::AuthUnauthorized,
        Code::AuthPluginCancelled,
        Code::AuthPluginNotApproved,
        Code::AuthPluginInvalidOutput,
        Code::AuthPluginFolderInvalid,
        Code::AuthPluginTooManyFolders,
        Code::AuthTlsFailed,
        Code::AuthTlsVerificationDisabled,
        Code::RbacForbidden,
        Code::RbacRulesIncomplete,
        Code::RbacNamespaceCap,
        Code::WatchMetadataUnsupported,
        Code::WatchRelist,
        Code::WatchThrottled,
        Code::WatchError,
        Code::WatchClockJump,
        Code::WatchEsoAbsent,
        Code::WatchEsoVersionUnsupported,
        Code::WatchUnreachable,
        Code::WatchProxyFailed,
        Code::StoreDiskFull,
        Code::StorePermissionDenied,
        Code::StoreLocked,
        Code::StoreCorruptRebuilt,
        Code::StoreSchemaNewer,
        Code::StoreIo,
        Code::StorePayloadInvalid,
        Code::DecodeInvalidJson,
        Code::DecodeMissingField,
        Code::DecodeInvalidValue,
        Code::DecodeUnsupportedVersion,
        Code::DecodeUnexpectedKind,
        Code::DecodeInvalidTimestamp,
        Code::DecodeInvalidUid,
        Code::ExecKubectlNotFound,
        Code::ExecInvalidArgument,
        Code::ExecTerminalNotFound,
        Code::ExecScriptFailed,
        Code::ExecLaunchFailed,
        Code::IncompleteDecode,
        Code::RuleSecretMissing,
        Code::RuleKeyMissingSyncFailed,
        Code::RuleKeyUnmapped,
        Code::RuleKeyMissingUndetermined,
        Code::RuleSecretStale,
        Code::RuleConfigMapMissing,
        Code::RuleConfigMapKeyMissing,
        Code::RuleImagePullSecret,
        Code::RuleSecretUnmanaged,
        Code::RuleExternalSecretFailing,
        Code::RuleStoreNotReady,
        Code::RuleLinkForbidden,
        Code::RuleStorePerEntryUntracked,
        Code::RuleCauseUntracked,
        Code::RuleNoAnomaly,
        Code::ReasonStartingPoint,
        Code::ReasonPodNotReady,
        Code::ReasonPodFailing,
        Code::ReasonHealthy,
        Code::ReasonCreateContainerConfigError,
        Code::ReasonFailedMount,
        Code::ReasonImagePullBackOff,
        Code::ReasonObjectAbsent,
        Code::ReasonObjectForbidden,
        Code::ReasonObjectUndecoded,
        Code::ReasonKeyAbsent,
        Code::ReasonSyncFailed,
        Code::ReasonSynced,
        Code::ReasonSyncUnknown,
        Code::ReasonSyncLate,
        Code::ReasonStoreNotReady,
        Code::ReasonStoreReady,
        Code::ReasonNotManagedByEso,
        Code::EdgeSecretKeyRef,
        Code::EdgeConfigMapKeyRef,
        Code::EdgeVolume,
        Code::EdgeEnvFrom,
        Code::EdgeImagePull,
        Code::EdgeWrites,
        Code::EdgeReadsFromStore,
        Code::EdgeOwnedBy,
        Code::FixAddKeyToSpecData,
        Code::FixCreateSecret,
        Code::FixCreateConfigMap,
        Code::FixAddKeyToConfigMap,
        Code::FixInspectStore,
        Code::FixInspectRemoteKey,
        Code::FixCheckCanI,
        Code::FixMarkOptional,
        Code::DetailNotFound,
        Code::DetailOffline,
        Code::DetailTooLarge,
        Code::LogsNoPreviousContainer,
        Code::ProtectedIdentityUnconfirmed,
        Code::ProtectedOffline,
        Code::ProtectedRequestStale,
        Code::ProtectedInvalidTarget,
        Code::ProtectedUidUnknown,
        Code::ProtectedReleaseBusy,
        Code::ProtectedObjectGone,
        Code::RevealForbidden,
        Code::RevealSecretAbsent,
        Code::RevealTooLarge,
        Code::RevealInvalidAnswer,
        Code::DeleteForbidden,
        Code::DeleteNotFound,
        Code::DeleteConflict,
        Code::DeleteFailed,
        Code::DeleteNoAnswer,
        Code::DeleteUidUnknown,
        Code::EditInvalidYaml,
        Code::EditIdentityChanged,
        Code::EditLossyList,
        Code::EditNoChange,
        Code::EditNotRead,
        Code::EditForbidden,
        Code::EditNotFound,
        Code::EditConflict,
        Code::EditInvalid,
        Code::EditFailed,
        Code::EditNoAnswer,
        Code::ScaleForbidden,
        Code::ScaleNotFound,
        Code::ScaleConflict,
        Code::ScaleInvalid,
        Code::ScaleFailed,
        Code::ScaleNoAnswer,
        Code::RestartForbidden,
        Code::RestartNotFound,
        Code::RestartConflict,
        Code::RestartInvalid,
        Code::RestartFailed,
        Code::RestartNoAnswer,
        Code::CordonForbidden,
        Code::CordonNotFound,
        Code::CordonConflict,
        Code::CordonInvalid,
        Code::CordonFailed,
        Code::CordonNoAnswer,
        Code::SuspendForbidden,
        Code::SuspendNotFound,
        Code::SuspendConflict,
        Code::SuspendInvalid,
        Code::SuspendFailed,
        Code::SuspendNoAnswer,
        Code::TriggerForbidden,
        Code::TriggerNotFound,
        Code::TriggerConflict,
        Code::TriggerInvalid,
        Code::TriggerFailed,
        Code::TriggerNoAnswer,
        Code::ReadForbidden,
        Code::ReadFailed,
        Code::WriteForbidden,
        Code::WriteNotFound,
        Code::WriteConflict,
        Code::WriteInvalid,
        Code::WriteFailed,
        Code::WriteNoAnswer,
        Code::WriteSyncRunning,
        Code::WriteRenewRunning,
        Code::WriteRolloutPaused,
        Code::WriteRevisionGone,
        Code::WriteRevisionCurrent,
        Code::WriteAutoSync,
        Code::WriteBeingDeleted,
        Code::WriteRevisionNoSource,
        Code::WriteNotDeleting,
        Code::WriteFinalizerGone,
        Code::WriteRolloutIdle,
        Code::WriteRolloutAborted,
        Code::WriteRolloutNotAborted,
        Code::WriteRolloutNoStep,
        Code::WriteRolloutHeld,
        Code::WriteRolloutNoPods,
        Code::WriteRolloutUndone,
        Code::WritePolicyNotApplied,
        Code::WritePolicyModeSame,
        Code::WritePolicyModeFixed,
        Code::WriteExceptionsOff,
        Code::WriteExceptionsNoNamespace,
        Code::WriteExceptionExists,
        Code::WriteExceptionGone,
        Code::CreateUnknownKind,
        Code::CreateDefinitionFirst,
        Code::CreateDuplicate,
        Code::CreateNotAnObject,
        Code::CreateEmpty,
        Code::CreateTooMany,
        Code::CreateForbidden,
        Code::CreateNotFound,
        Code::CreateExists,
        Code::CreateInvalid,
        Code::CreateFailed,
        Code::CreateNoAnswer,
        Code::GroupTooMany,
        Code::GroupRunning,
        Code::GroupNothingToSend,
        Code::GroupAlreadyCordoned,
        Code::GroupAlreadyUncordoned,
        Code::GroupAlreadySuspended,
        Code::GroupAlreadyActive,
        Code::GroupAlreadyScaled,
        Code::PortForwardKubectlNotFound,
        Code::PortForwardLimit,
        Code::PortForwardNoPorts,
        Code::PortForwardPortNotDeclared,
        Code::PortForwardInvalidPort,
        Code::PortForwardLocalPortBusy,
        Code::PortForwardExited,
        Code::PortForwardLostConnection,
        Code::PortForwardStartTimeout,
        Code::PortForwardSpawnFailed,
        Code::PortForwardPodGone,
        Code::PortForwardPodNotReady,
        Code::PortForwardTargetGone,
        Code::PortForwardRefused,
        Code::PortForwardUnreachable,
        Code::PortForwardSignIn,
        Code::PortForwardForbidden,
        Code::PortForwardDenied,
        Code::PortForwardWokeUp,
        Code::PortForwardChanged,
        Code::AssistantNotConfigured,
        Code::AssistantNoKey,
        Code::AssistantKeychainFailed,
        Code::AssistantInvalidUrl,
        Code::AssistantUnauthorized,
        Code::AssistantForbidden,
        Code::AssistantNotFound,
        Code::AssistantToolsRefused,
        Code::AssistantRejected,
        Code::AssistantRateLimited,
        Code::AssistantServerError,
        Code::AssistantTimeout,
        Code::AssistantUnreachable,
        Code::AssistantTlsFailed,
        Code::AssistantProxyFailed,
        Code::AssistantBadAnswer,
        Code::AssistantNotReady,
        Code::AssistantOffline,
        Code::AssistantAbsent,
        Code::AssistantInvalidCall,
        Code::UsageHistoryForbidden,
        Code::UsageHistoryNotFound,
        Code::UsageHistoryUnreachable,
        Code::UsageHistoryTimeout,
        Code::UsageHistoryRefused,
        Code::UsageHistoryNotPrometheus,
        Code::UsageHistoryQueryFailed,
        Code::UsageHistoryTooLarge,
        Code::UsageHistorySeveralClusters,
        Code::UsageHistorySearchForbidden,
        Code::UsageHistorySearchFailed,
        Code::AccessForbidden,
        Code::AccessTooMany,
        Code::AccessTimeout,
        Code::AccessFailed,
        Code::GenericSettingsInvalid,
        Code::GenericEngineRestarted,
        Code::GenericEngineOffline,
        Code::Unknown,
    ];

    /// The stable dotted string form of the code (same as its serde form).
    pub fn as_str(self) -> &'static str {
        match self {
            Code::AuthPluginTimeout => "auth.plugin_timeout",
            Code::AuthPluginNotFound => "auth.plugin_not_found",
            Code::AuthPluginFailed => "auth.plugin_failed",
            Code::AuthPluginNeedsTty => "auth.plugin_needs_tty",
            Code::AuthCredentialsExpired => "auth.credentials_expired",
            Code::AuthOidcUnsupported => "auth.oidc_unsupported",
            Code::AuthIdentityChanged => "auth.identity_changed",
            Code::AuthKubeconfigNotFound => "auth.kubeconfig_not_found",
            Code::AuthKubeconfigInvalid => "auth.kubeconfig_invalid",
            Code::AuthKubeconfigNoContexts => "auth.kubeconfig_no_contexts",
            Code::AuthKubeconfigNoNewContexts => "auth.kubeconfig_no_new_contexts",
            Code::AuthKubeconfigTooManyFiles => "auth.kubeconfig_too_many_files",
            Code::AuthNoContext => "auth.no_context",
            Code::AuthContextNotFound => "auth.context_not_found",
            Code::AuthProviderUnsupported => "auth.provider_unsupported",
            Code::AuthCredentialsUnreadable => "auth.credentials_unreadable",
            Code::AuthUnauthorized => "auth.unauthorized",
            Code::AuthPluginCancelled => "auth.plugin_cancelled",
            Code::AuthPluginNotApproved => "auth.plugin_not_approved",
            Code::AuthPluginInvalidOutput => "auth.plugin_invalid_output",
            Code::AuthPluginFolderInvalid => "auth.plugin_folder_invalid",
            Code::AuthPluginTooManyFolders => "auth.plugin_too_many_folders",
            Code::AuthTlsFailed => "auth.tls_failed",
            Code::AuthTlsVerificationDisabled => "auth.tls_verification_disabled",
            Code::RbacForbidden => "rbac.forbidden",
            Code::RbacRulesIncomplete => "rbac.rules_incomplete",
            Code::RbacNamespaceCap => "rbac.namespace_cap",
            Code::WatchMetadataUnsupported => "watch.metadata_unsupported",
            Code::WatchRelist => "watch.relist",
            Code::WatchThrottled => "watch.throttled",
            Code::WatchError => "watch.error",
            Code::WatchClockJump => "watch.clock_jump",
            Code::WatchEsoAbsent => "watch.eso_absent",
            Code::WatchEsoVersionUnsupported => "watch.eso_version_unsupported",
            Code::WatchUnreachable => "watch.unreachable",
            Code::WatchProxyFailed => "watch.proxy_failed",
            Code::StoreDiskFull => "store.disk_full",
            Code::StorePermissionDenied => "store.permission_denied",
            Code::StoreLocked => "store.locked",
            Code::StoreCorruptRebuilt => "store.corrupt_rebuilt",
            Code::StoreSchemaNewer => "store.schema_newer",
            Code::StoreIo => "store.io",
            Code::StorePayloadInvalid => "store.payload_invalid",
            Code::DecodeInvalidJson => "decode.invalid_json",
            Code::DecodeMissingField => "decode.missing_field",
            Code::DecodeInvalidValue => "decode.invalid_value",
            Code::DecodeUnsupportedVersion => "decode.unsupported_version",
            Code::DecodeUnexpectedKind => "decode.unexpected_kind",
            Code::DecodeInvalidTimestamp => "decode.invalid_timestamp",
            Code::DecodeInvalidUid => "decode.invalid_uid",
            Code::ExecKubectlNotFound => "exec.kubectl_not_found",
            Code::ExecInvalidArgument => "exec.invalid_argument",
            Code::ExecTerminalNotFound => "exec.terminal_not_found",
            Code::ExecScriptFailed => "exec.script_failed",
            Code::ExecLaunchFailed => "exec.launch_failed",
            Code::IncompleteDecode => "incomplete.decode",
            Code::RuleSecretMissing => "rule.secret_missing",
            Code::RuleKeyMissingSyncFailed => "rule.key_missing_sync_failed",
            Code::RuleKeyUnmapped => "rule.key_unmapped",
            Code::RuleKeyMissingUndetermined => "rule.key_missing_undetermined",
            Code::RuleSecretStale => "rule.secret_stale",
            Code::RuleConfigMapMissing => "rule.config_map_missing",
            Code::RuleConfigMapKeyMissing => "rule.config_map_key_missing",
            Code::RuleImagePullSecret => "rule.image_pull_secret",
            Code::RuleSecretUnmanaged => "rule.secret_unmanaged",
            Code::RuleExternalSecretFailing => "rule.external_secret_failing",
            Code::RuleStoreNotReady => "rule.store_not_ready",
            Code::RuleLinkForbidden => "rule.link_forbidden",
            Code::RuleStorePerEntryUntracked => "rule.store_per_entry_untracked",
            Code::RuleCauseUntracked => "rule.cause_untracked",
            Code::RuleNoAnomaly => "rule.no_anomaly",
            Code::ReasonStartingPoint => "reason.starting_point",
            Code::ReasonPodNotReady => "reason.pod_not_ready",
            Code::ReasonPodFailing => "reason.pod_failing",
            Code::ReasonHealthy => "reason.healthy",
            Code::ReasonCreateContainerConfigError => "reason.create_container_config_error",
            Code::ReasonFailedMount => "reason.failed_mount",
            Code::ReasonImagePullBackOff => "reason.image_pull_back_off",
            Code::ReasonObjectAbsent => "reason.object_absent",
            Code::ReasonObjectForbidden => "reason.object_forbidden",
            Code::ReasonObjectUndecoded => "reason.object_undecoded",
            Code::ReasonKeyAbsent => "reason.key_absent",
            Code::ReasonSyncFailed => "reason.sync_failed",
            Code::ReasonSynced => "reason.synced",
            Code::ReasonSyncUnknown => "reason.sync_unknown",
            Code::ReasonSyncLate => "reason.sync_late",
            Code::ReasonStoreNotReady => "reason.store_not_ready",
            Code::ReasonStoreReady => "reason.store_ready",
            Code::ReasonNotManagedByEso => "reason.not_managed_by_eso",
            Code::EdgeSecretKeyRef => "edge.secret_key_ref",
            Code::EdgeConfigMapKeyRef => "edge.config_map_key_ref",
            Code::EdgeVolume => "edge.volume",
            Code::EdgeEnvFrom => "edge.env_from",
            Code::EdgeImagePull => "edge.image_pull",
            Code::EdgeWrites => "edge.writes",
            Code::EdgeReadsFromStore => "edge.reads_from_store",
            Code::EdgeOwnedBy => "edge.owned_by",
            Code::FixAddKeyToSpecData => "fix.add_key_to_spec_data",
            Code::FixCreateSecret => "fix.create_secret",
            Code::FixCreateConfigMap => "fix.create_config_map",
            Code::FixAddKeyToConfigMap => "fix.add_key_to_config_map",
            Code::FixInspectStore => "fix.inspect_store",
            Code::FixInspectRemoteKey => "fix.inspect_remote_key",
            Code::FixCheckCanI => "fix.check_can_i",
            Code::FixMarkOptional => "fix.mark_optional",
            Code::DetailNotFound => "detail.not_found",
            Code::DetailOffline => "detail.offline",
            Code::DetailTooLarge => "detail.too_large",
            Code::LogsNoPreviousContainer => "logs.no_previous_container",
            Code::ProtectedIdentityUnconfirmed => "protected.identity_unconfirmed",
            Code::ProtectedOffline => "protected.offline",
            Code::ProtectedRequestStale => "protected.request_stale",
            Code::ProtectedInvalidTarget => "protected.invalid_target",
            Code::ProtectedUidUnknown => "protected.uid_unknown",
            Code::ProtectedReleaseBusy => "protected.release_busy",
            Code::ProtectedObjectGone => "protected.object_gone",
            Code::RevealForbidden => "reveal.forbidden",
            Code::RevealSecretAbsent => "reveal.secret_absent",
            Code::RevealTooLarge => "reveal.too_large",
            Code::RevealInvalidAnswer => "reveal.invalid_answer",
            Code::DeleteForbidden => "delete.forbidden",
            Code::DeleteNotFound => "delete.not_found",
            Code::DeleteConflict => "delete.conflict",
            Code::DeleteFailed => "delete.failed",
            Code::DeleteNoAnswer => "delete.no_answer",
            Code::DeleteUidUnknown => "delete.uid_unknown",
            Code::EditInvalidYaml => "edit.invalid_yaml",
            Code::EditIdentityChanged => "edit.identity_changed",
            Code::EditLossyList => "edit.lossy_list",
            Code::EditNoChange => "edit.no_change",
            Code::EditNotRead => "edit.not_read",
            Code::EditForbidden => "edit.forbidden",
            Code::EditNotFound => "edit.not_found",
            Code::EditConflict => "edit.conflict",
            Code::EditInvalid => "edit.invalid",
            Code::EditFailed => "edit.failed",
            Code::EditNoAnswer => "edit.no_answer",
            Code::ScaleForbidden => "scale.forbidden",
            Code::ScaleNotFound => "scale.not_found",
            Code::ScaleConflict => "scale.conflict",
            Code::ScaleInvalid => "scale.invalid",
            Code::ScaleFailed => "scale.failed",
            Code::ScaleNoAnswer => "scale.no_answer",
            Code::RestartForbidden => "restart.forbidden",
            Code::RestartNotFound => "restart.not_found",
            Code::RestartConflict => "restart.conflict",
            Code::RestartInvalid => "restart.invalid",
            Code::RestartFailed => "restart.failed",
            Code::RestartNoAnswer => "restart.no_answer",
            Code::CordonForbidden => "cordon.forbidden",
            Code::CordonNotFound => "cordon.not_found",
            Code::CordonConflict => "cordon.conflict",
            Code::CordonInvalid => "cordon.invalid",
            Code::CordonFailed => "cordon.failed",
            Code::CordonNoAnswer => "cordon.no_answer",
            Code::SuspendForbidden => "suspend.forbidden",
            Code::SuspendNotFound => "suspend.not_found",
            Code::SuspendConflict => "suspend.conflict",
            Code::SuspendInvalid => "suspend.invalid",
            Code::SuspendFailed => "suspend.failed",
            Code::SuspendNoAnswer => "suspend.no_answer",
            Code::TriggerForbidden => "trigger.forbidden",
            Code::TriggerNotFound => "trigger.not_found",
            Code::TriggerConflict => "trigger.conflict",
            Code::TriggerInvalid => "trigger.invalid",
            Code::TriggerFailed => "trigger.failed",
            Code::TriggerNoAnswer => "trigger.no_answer",
            Code::ReadForbidden => "read.forbidden",
            Code::ReadFailed => "read.failed",
            Code::WriteForbidden => "write.forbidden",
            Code::WriteNotFound => "write.not_found",
            Code::WriteConflict => "write.conflict",
            Code::WriteInvalid => "write.invalid",
            Code::WriteFailed => "write.failed",
            Code::WriteNoAnswer => "write.no_answer",
            Code::WriteSyncRunning => "write.sync_running",
            Code::WriteRenewRunning => "write.renew_running",
            Code::WriteRolloutPaused => "write.rollout_paused",
            Code::WriteRevisionGone => "write.revision_gone",
            Code::WriteRevisionCurrent => "write.revision_current",
            Code::WriteAutoSync => "write.auto_sync",
            Code::WriteBeingDeleted => "write.being_deleted",
            Code::WriteRevisionNoSource => "write.revision_no_source",
            Code::WriteNotDeleting => "write.not_deleting",
            Code::WriteFinalizerGone => "write.finalizer_gone",
            Code::WriteRolloutIdle => "write.rollout_idle",
            Code::WriteRolloutAborted => "write.rollout_aborted",
            Code::WriteRolloutNotAborted => "write.rollout_not_aborted",
            Code::WriteRolloutNoStep => "write.rollout_no_step",
            Code::WriteRolloutHeld => "write.rollout_held",
            Code::WriteRolloutNoPods => "write.rollout_no_pods",
            Code::WriteRolloutUndone => "write.rollout_undone",
            Code::WritePolicyNotApplied => "write.policy_not_applied",
            Code::WritePolicyModeSame => "write.policy_mode_same",
            Code::WritePolicyModeFixed => "write.policy_mode_fixed",
            Code::WriteExceptionsOff => "write.exceptions_off",
            Code::WriteExceptionsNoNamespace => "write.exceptions_no_namespace",
            Code::WriteExceptionExists => "write.exception_exists",
            Code::WriteExceptionGone => "write.exception_gone",
            Code::CreateUnknownKind => "create.unknown_kind",
            Code::CreateDefinitionFirst => "create.definition_first",
            Code::CreateDuplicate => "create.duplicate",
            Code::CreateNotAnObject => "create.not_an_object",
            Code::CreateEmpty => "create.empty",
            Code::CreateTooMany => "create.too_many",
            Code::CreateForbidden => "create.forbidden",
            Code::CreateNotFound => "create.not_found",
            Code::CreateExists => "create.exists",
            Code::CreateInvalid => "create.invalid",
            Code::CreateFailed => "create.failed",
            Code::CreateNoAnswer => "create.no_answer",
            Code::GroupTooMany => "group.too_many",
            Code::GroupRunning => "group.running",
            Code::GroupNothingToSend => "group.nothing_to_send",
            Code::GroupAlreadyCordoned => "group.already_cordoned",
            Code::GroupAlreadyUncordoned => "group.already_uncordoned",
            Code::GroupAlreadySuspended => "group.already_suspended",
            Code::GroupAlreadyActive => "group.already_active",
            Code::GroupAlreadyScaled => "group.already_scaled",
            Code::PortForwardKubectlNotFound => "port_forward.kubectl_not_found",
            Code::PortForwardLimit => "port_forward.limit",
            Code::PortForwardNoPorts => "port_forward.no_ports",
            Code::PortForwardPortNotDeclared => "port_forward.port_not_declared",
            Code::PortForwardInvalidPort => "port_forward.invalid_port",
            Code::PortForwardLocalPortBusy => "port_forward.local_port_busy",
            Code::PortForwardExited => "port_forward.exited",
            Code::PortForwardLostConnection => "port_forward.lost_connection",
            Code::PortForwardStartTimeout => "port_forward.start_timeout",
            Code::PortForwardSpawnFailed => "port_forward.spawn_failed",
            Code::PortForwardPodGone => "port_forward.pod_gone",
            Code::PortForwardPodNotReady => "port_forward.pod_not_ready",
            Code::PortForwardTargetGone => "port_forward.target_gone",
            Code::PortForwardRefused => "port_forward.refused",
            Code::PortForwardUnreachable => "port_forward.unreachable",
            Code::PortForwardSignIn => "port_forward.sign_in",
            Code::PortForwardForbidden => "port_forward.forbidden",
            Code::PortForwardDenied => "port_forward.denied",
            Code::PortForwardWokeUp => "port_forward.woke_up",
            Code::PortForwardChanged => "port_forward.changed",
            Code::AssistantNotConfigured => "assistant.not_configured",
            Code::AssistantNoKey => "assistant.no_key",
            Code::AssistantKeychainFailed => "assistant.keychain_failed",
            Code::AssistantInvalidUrl => "assistant.invalid_url",
            Code::AssistantUnauthorized => "assistant.unauthorized",
            Code::AssistantForbidden => "assistant.forbidden",
            Code::AssistantNotFound => "assistant.not_found",
            Code::AssistantToolsRefused => "assistant.tools_refused",
            Code::AssistantRejected => "assistant.rejected",
            Code::AssistantRateLimited => "assistant.rate_limited",
            Code::AssistantServerError => "assistant.server_error",
            Code::AssistantTimeout => "assistant.timeout",
            Code::AssistantUnreachable => "assistant.unreachable",
            Code::AssistantTlsFailed => "assistant.tls_failed",
            Code::AssistantProxyFailed => "assistant.proxy_failed",
            Code::AssistantBadAnswer => "assistant.bad_answer",
            Code::AssistantNotReady => "assistant.not_ready",
            Code::AssistantOffline => "assistant.offline",
            Code::AssistantAbsent => "assistant.absent",
            Code::AssistantInvalidCall => "assistant.invalid_call",
            Code::UsageHistoryForbidden => "usage_history.forbidden",
            Code::UsageHistoryNotFound => "usage_history.not_found",
            Code::UsageHistoryUnreachable => "usage_history.unreachable",
            Code::UsageHistoryTimeout => "usage_history.timeout",
            Code::UsageHistoryRefused => "usage_history.refused",
            Code::UsageHistoryNotPrometheus => "usage_history.not_prometheus",
            Code::UsageHistoryQueryFailed => "usage_history.query_failed",
            Code::UsageHistoryTooLarge => "usage_history.too_large",
            Code::UsageHistorySeveralClusters => "usage_history.several_clusters",
            Code::UsageHistorySearchForbidden => "usage_history.search_forbidden",
            Code::UsageHistorySearchFailed => "usage_history.search_failed",
            Code::AccessForbidden => "access.forbidden",
            Code::AccessTooMany => "access.too_many",
            Code::AccessTimeout => "access.timeout",
            Code::AccessFailed => "access.failed",
            Code::GenericSettingsInvalid => "generic.settings_invalid",
            Code::GenericEngineRestarted => "generic.engine_restarted",
            Code::GenericEngineOffline => "generic.engine_offline",
            Code::Unknown => "generic.unknown",
        }
    }

    /// Finds the code of a dotted string, or [`Code::Unknown`] when this build does not
    /// know it.
    pub fn from_wire(text: &str) -> Code {
        Code::ALL
            .iter()
            .copied()
            .find(|code| code.as_str() == text)
            .unwrap_or(Code::Unknown)
    }

    /// The family of the code, from the prefix of its string form.
    pub fn family(self) -> CodeFamily {
        let text = self.as_str();
        let prefix = text.split('.').next().unwrap_or_default();
        match prefix {
            "auth" => CodeFamily::Auth,
            "rbac" => CodeFamily::Rbac,
            "watch" => CodeFamily::Watch,
            "store" => CodeFamily::Store,
            "decode" => CodeFamily::Decode,
            "exec" => CodeFamily::Exec,
            "incomplete" => CodeFamily::Incomplete,
            "rule" => CodeFamily::Rule,
            "reason" => CodeFamily::Reason,
            "edge" => CodeFamily::Edge,
            "fix" => CodeFamily::Fix,
            "detail" => CodeFamily::Detail,
            "logs" => CodeFamily::Logs,
            "protected" => CodeFamily::Protected,
            "reveal" => CodeFamily::Reveal,
            "delete" => CodeFamily::Delete,
            "edit" => CodeFamily::Edit,
            "scale" => CodeFamily::Scale,
            "restart" => CodeFamily::Restart,
            "cordon" => CodeFamily::Cordon,
            "suspend" => CodeFamily::Suspend,
            "trigger" => CodeFamily::Trigger,
            "read" => CodeFamily::Read,
            "write" => CodeFamily::Write,
            "usage_history" => CodeFamily::UsageHistory,
            "access" => CodeFamily::Access,
            "create" => CodeFamily::Create,
            "group" => CodeFamily::Group,
            "port_forward" => CodeFamily::PortForward,
            "assistant" => CodeFamily::Assistant,
            _ => CodeFamily::Generic,
        }
    }

    /// Position of a rule in [`RULE_PRIORITY`] (0 is the highest priority), or `None`
    /// when the code is not a rule.
    pub fn rule_priority(self) -> Option<usize> {
        RULE_PRIORITY.iter().position(|rule| *rule == self)
    }
}

impl std::fmt::Display for Code {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn serde_form_matches_as_str_for_every_code() {
        for code in Code::ALL {
            let json = serde_json::to_string(&code).unwrap();
            assert_eq!(json, format!("\"{}\"", code.as_str()), "code {code:?}");
            let back: Code = serde_json::from_str(&json).unwrap();
            assert_eq!(back, code);
        }
    }

    #[test]
    fn string_forms_are_unique() {
        let mut seen = HashSet::new();
        for code in Code::ALL {
            assert!(seen.insert(code.as_str()), "duplicate {}", code.as_str());
        }
    }

    #[test]
    fn unknown_string_falls_back_to_unknown() {
        let code: Code = serde_json::from_str("\"rule.from_the_future\"").unwrap();
        assert_eq!(code, Code::Unknown);
        assert_eq!(Code::from_wire("rule.from_the_future"), Code::Unknown);
        assert_eq!(Code::from_wire("watch.relist"), Code::WatchRelist);
    }

    #[test]
    fn rule_priority_lists_rules_only_once() {
        let mut seen = HashSet::new();
        for rule in RULE_PRIORITY {
            assert_eq!(rule.family(), CodeFamily::Rule);
            assert!(seen.insert(rule));
        }
        let rule_count = Code::ALL
            .iter()
            .filter(|code| code.family() == CodeFamily::Rule)
            .count();
        assert_eq!(rule_count, RULE_PRIORITY.len());
    }

    #[test]
    fn families_follow_prefixes() {
        assert_eq!(Code::WatchMetadataUnsupported.family(), CodeFamily::Watch);
        assert_eq!(Code::IncompleteDecode.family(), CodeFamily::Incomplete);
        assert_eq!(Code::EdgeWrites.family(), CodeFamily::Edge);
        assert_eq!(Code::Unknown.family(), CodeFamily::Generic);
        assert_eq!(Code::DetailOffline.family(), CodeFamily::Detail);
        assert_eq!(Code::LogsNoPreviousContainer.family(), CodeFamily::Logs);
        assert_eq!(Code::ProtectedRequestStale.family(), CodeFamily::Protected);
        assert_eq!(Code::RevealSecretAbsent.family(), CodeFamily::Reveal);
        assert_eq!(Code::DeleteConflict.family(), CodeFamily::Delete);
        assert_eq!(Code::EditConflict.family(), CodeFamily::Edit);
        assert_eq!(Code::EditInvalidYaml.family(), CodeFamily::Edit);
        assert_eq!(Code::ScaleConflict.family(), CodeFamily::Scale);
        assert_eq!(Code::RestartNoAnswer.family(), CodeFamily::Restart);
        assert_eq!(Code::ProtectedUidUnknown.family(), CodeFamily::Protected);
        assert_eq!(Code::CreateExists.family(), CodeFamily::Create);
        assert_eq!(Code::GroupAlreadyScaled.family(), CodeFamily::Group);
        assert_eq!(
            Code::PortForwardLostConnection.family(),
            CodeFamily::PortForward
        );
        assert_eq!(Code::ExecLaunchFailed.family(), CodeFamily::Exec);
        assert_eq!(Code::AssistantNoKey.family(), CodeFamily::Assistant);
    }
}
