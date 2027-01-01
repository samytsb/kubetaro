//! The text of every [`Code`] in each locale, and the parameters each code carries.
//!
//! Each code has:
//! - a **message**: the main sentence (the "what failed" line of a notice, the sentence
//!   of a chain rule or node state, the copyable text of a fix, the label of an edge);
//! - an optional **action** line (notices);
//! - an optional short **label** (chain badges and edges); without one, the message is
//!   the label.
//!
//! Each of them is a list of templates, the most precise first (see [`crate::template`]),
//! stored in the locale files ([`crate::tables`]) as `code.<code>.message`, `.action` and
//! `.label` (an absent entry is an empty list). A code whose message counts a noun has
//! singular entries `code.<code>.one.*`; `rbac.forbidden` refused at the cluster scope
//! has `code.rbac.forbidden.cluster_scope.*`.
//!
//! [`code_params`] lists the parameters each code carries, as kd-core emits them. It is
//! the contract of the templates, the same in every language, so it stays in Rust: the
//! tests check that the templates of every locale only use these names, and that the
//! last template of each list only uses the required ones.

use kd_api::Code;
use kd_api::codes::param;

use crate::{Locale, tables};

/// The text entries of one code in one locale, borrowed from its locale file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeText {
    /// Main sentence templates, most precise first. Never empty in a valid locale file
    /// (`tests/locales.rs`); [`crate::Catalog::message`] shows the key when it is.
    pub message: &'static [String],
    /// Action line templates, most precise first; empty when the code has no action.
    pub action: &'static [String],
    /// Short label templates (badges, edges), most precise first; empty means "use the
    /// message".
    pub label: &'static [String],
}

/// The parameters a code carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamSpec {
    /// Always present.
    pub required: &'static [&'static str],
    /// Present in some cases only (a container name, the namespace of a namespaced
    /// store, a path).
    pub optional: &'static [&'static str],
}

impl ParamSpec {
    /// Whether `name` is a parameter of this code, required or optional.
    pub fn allows(&self, name: &str) -> bool {
        self.required.contains(&name) || self.optional.contains(&name)
    }
}

/// The key prefix of the special text of `rbac.forbidden` for a cluster-scoped kind
/// ([`rbac_forbidden_cluster_scope`]).
pub const CLUSTER_SCOPE_PREFIX: &str = "code.rbac.forbidden.cluster_scope";

/// The key prefix of the entries of a code: `code.<code>` (`code.auth.plugin_timeout`).
pub fn code_key_prefix(code: Code) -> String {
    format!("code.{}", code.as_str())
}

/// The key prefix of the singular entries of a code: `code.<code>.one`.
pub fn singular_key_prefix(code: Code) -> String {
    format!("code.{}.one", code.as_str())
}

/// The three entries `<prefix>.message`, `.action` and `.label` of `locale` (each
/// falling back to English, an absent one empty).
fn entries(locale: Locale, prefix: &str) -> CodeText {
    let part = |name: &str| tables::templates(locale, &format!("{prefix}.{name}")).unwrap_or(&[]);
    CodeText {
        message: part("message"),
        action: part("action"),
        label: part("label"),
    }
}

/// The text of a code in `locale`: its `code.<code>.message`, `.action` and `.label`
/// entries.
pub fn code_text(locale: Locale, code: Code) -> CodeText {
    entries(locale, &code_key_prefix(code))
}

/// `rbac.forbidden` for a kind that has no namespace at all (ClusterSecretStore): the
/// refusal is "at the cluster scope", as kubectl says, not "in every namespace".
/// Chosen by [`code_text_for`] when the `kind` parameter names a cluster-scoped kind and
/// no `namespace` is given. Its entries are `code.rbac.forbidden.cluster_scope.*`.
pub fn rbac_forbidden_cluster_scope(locale: Locale) -> CodeText {
    entries(locale, CLUSTER_SCOPE_PREFIX)
}

/// The singular text of a code whose message counts something with `{count}`
/// (`code.<code>.one.*`), used by [`code_text_for`] when `count` takes the singular in
/// `locale` ([`Locale::plural_form`], as [`crate::Catalog::text_count`]). `None` for a
/// code without counted noun.
pub fn singular_code_text(locale: Locale, code: Code) -> Option<CodeText> {
    let text = entries(locale, &singular_key_prefix(code));
    (!text.message.is_empty()).then_some(text)
}

/// The text of `code` in `locale` for these parameters: [`code_text`], except
/// [`rbac_forbidden_cluster_scope`] for a refused cluster-scoped kind and
/// [`singular_code_text`] when `count` takes the singular. [`crate::Catalog::message`],
/// [`crate::Catalog::action`] and [`crate::Catalog::label`] render through it.
pub fn code_text_for(locale: Locale, code: Code, params: &kd_api::Params) -> CodeText {
    if code == Code::RbacForbidden && is_cluster_scope_refusal(params) {
        return rbac_forbidden_cluster_scope(locale);
    }
    let count_is_one = params
        .get(param::COUNT)
        .and_then(|count| count.parse::<u64>().ok())
        .is_some_and(|count| locale.plural_form(count) == crate::PluralForm::One);
    if count_is_one && let Some(text) = singular_code_text(locale, code) {
        return text;
    }
    code_text(locale, code)
}

/// Whether the parameters of a refusal name a cluster-scoped kind, without namespace.
fn is_cluster_scope_refusal(params: &kd_api::Params) -> bool {
    if params.contains_key(param::NAMESPACE) {
        return false;
    }
    let Some(kind) = params.get(param::KIND) else {
        return false;
    };
    kd_api::Kind::ALL
        .iter()
        .find(|candidate| candidate.as_str() == kind)
        .is_some_and(|kind| !kind.is_namespaced())
}

/// The parameters each code carries, as kd-core and kd-shell emit them (and as later
/// versions will emit the codes that nothing produces yet).
pub fn code_params(code: Code) -> ParamSpec {
    use param::*;
    let (required, optional): (&'static [&'static str], &'static [&'static str]) = match code {
        Code::AuthPluginTimeout => (&[], &[PLUGIN, SECONDS, COMMAND]),
        Code::AuthPluginNotFound => (&[], &[PLUGIN, PATH]),
        Code::AuthPluginFailed => (&[], &[PLUGIN, EXIT_CODE]),
        Code::AuthPluginNeedsTty => (&[], &[PLUGIN, COMMAND]),
        // `command` is the re-login command of the plugin, added by the live host.
        Code::AuthCredentialsExpired => (&[], &[CONTEXT, PLUGIN, COMMAND]),
        Code::AuthOidcUnsupported => (&[], &[CONTEXT]),
        Code::AuthIdentityChanged => (&[], &[USER, CONTEXT]),
        Code::AuthKubeconfigNotFound
        | Code::AuthKubeconfigNoContexts
        | Code::AuthKubeconfigNoNewContexts
        | Code::AuthKubeconfigTooManyFiles
        | Code::AuthNoContext => (&[], &[PATH]),
        Code::AuthKubeconfigInvalid => (&[], &[PATH, JSON_PATH]),
        Code::AuthContextNotFound => (&[], &[CONTEXT]),
        Code::AuthProviderUnsupported => (&[], &[NAME, CONTEXT]),
        Code::AuthCredentialsUnreadable => (&[], &[PATH]),
        Code::AuthUnauthorized => (&[], &[CONTEXT, USER]),
        Code::AuthPluginCancelled | Code::AuthPluginNotApproved | Code::AuthPluginInvalidOutput => {
            (&[], &[PLUGIN])
        }
        // The folder picked with "Ajouter un dossier…".
        Code::AuthPluginFolderInvalid | Code::AuthPluginTooManyFolders => (&[], &[PATH]),
        Code::AuthTlsFailed => (&[], &[SERVER]),
        Code::AuthTlsVerificationDisabled => (&[], &[CONTEXT]),
        // Watch failures carry the scope (`kind`, `namespace` of a per-namespace watch);
        // an RBAC review adds the verb, the resource and the user, a refused read of logs
        // the command that checks it.
        Code::RbacForbidden => (&[KIND], &[NAMESPACE, VERB, RESOURCE, USER, COMMAND]),
        Code::RbacRulesIncomplete => (&[], &[NAMESPACE]),
        Code::RbacNamespaceCap => (&[], &[COUNT, TOTAL]),
        Code::WatchMetadataUnsupported | Code::WatchRelist | Code::WatchError => {
            (&[KIND], &[NAMESPACE])
        }
        Code::WatchThrottled | Code::WatchClockJump => (&[], &[KIND, NAMESPACE]),
        Code::WatchEsoAbsent => (&[], &[CONTEXT]),
        Code::WatchEsoVersionUnsupported => (&[], &[VERSION]),
        Code::WatchUnreachable => (&[], &[SERVER, KIND, NAMESPACE]),
        Code::WatchProxyFailed => (&[], &[SERVER]),
        // Store notices: `path` when opening failed, `at` when a write failed, both for a
        // rebuilt corrupt file, the two versions for a newer schema.
        Code::StoreDiskFull
        | Code::StorePermissionDenied
        | Code::StoreLocked
        | Code::StoreCorruptRebuilt
        | Code::StoreIo
        | Code::StorePayloadInvalid => (&[], &[PATH, AT]),
        Code::StoreSchemaNewer => (&[], &[FROM_VERSION, TO_VERSION, PATH, AT]),
        Code::DecodeInvalidJson
        | Code::DecodeMissingField
        | Code::DecodeInvalidValue
        | Code::DecodeInvalidTimestamp
        | Code::DecodeInvalidUid => (&[], &[JSON_PATH, KIND]),
        Code::DecodeUnsupportedVersion => (&[], &[VERSION, KIND, JSON_PATH]),
        Code::DecodeUnexpectedKind => (&[], &[KIND, JSON_PATH]),
        // `command` is the quoted command line to copy (no secret: names and paths).
        Code::ExecKubectlNotFound | Code::ExecTerminalNotFound => (&[], &[PATH, COMMAND]),
        Code::ExecInvalidArgument => (&[], &[]),
        Code::ExecScriptFailed => (&[], &[PATH]),
        Code::ExecLaunchFailed => (&[], &[TERMINAL, EXIT_CODE]),
        Code::IncompleteDecode => (&[], &[COUNT, KIND]),
        // Chain node parameters: the key and the container of the reference.
        Code::RuleKeyMissingSyncFailed
        | Code::RuleKeyUnmapped
        | Code::RuleKeyMissingUndetermined
        | Code::RuleConfigMapKeyMissing
        | Code::ReasonKeyAbsent => (&[], &[KEY, CONTAINER]),
        Code::RuleSecretMissing
        | Code::RuleSecretStale
        | Code::RuleConfigMapMissing
        | Code::RuleImagePullSecret
        | Code::RuleSecretUnmanaged => (&[], &[CONTAINER, KEY]),
        // `status` only when there is no message to read.
        Code::RuleCauseUntracked => (&[], &[CONTAINER, KEY, STATUS, STATE, REASON, EXIT_CODE]),
        // `state` when it says more than the code; how `container` ended when it is known.
        Code::ReasonPodNotReady | Code::ReasonImagePullBackOff => (&[], &[CONTAINER, KEY, STATE]),
        Code::ReasonPodFailing => (&[], &[CONTAINER, KEY, STATE, REASON, EXIT_CODE]),
        Code::RuleExternalSecretFailing
        | Code::RuleStoreNotReady
        | Code::RuleStorePerEntryUntracked
        | Code::RuleNoAnomaly => (&[], &[KEY]),
        Code::RuleLinkForbidden => (&[], &[VERB, RESOURCE]),
        Code::ReasonStartingPoint
        | Code::ReasonHealthy
        | Code::ReasonCreateContainerConfigError
        | Code::ReasonFailedMount
        | Code::ReasonObjectAbsent
        | Code::ReasonObjectForbidden
        | Code::ReasonSyncFailed
        | Code::ReasonSynced
        | Code::ReasonSyncUnknown
        | Code::ReasonSyncLate
        | Code::ReasonStoreNotReady
        | Code::ReasonStoreReady
        | Code::ReasonNotManagedByEso => (&[], &[CONTAINER, KEY]),
        // `version` comes from `ChainNode::undecoded_version` (added by the UI).
        Code::ReasonObjectUndecoded => (&[], &[VERSION]),
        // Edge parameters come from `ChainEdge::key` and `ChainEdge::container`.
        Code::EdgeSecretKeyRef
        | Code::EdgeConfigMapKeyRef
        | Code::EdgeVolume
        | Code::EdgeEnvFrom
        | Code::EdgeImagePull
        | Code::EdgeWrites
        | Code::EdgeReadsFromStore
        | Code::EdgeOwnedBy => (&[], &[KEY, CONTAINER]),
        Code::FixAddKeyToSpecData => (&[NAMESPACE, NAME, KEY], &[]),
        Code::FixCreateSecret | Code::FixCreateConfigMap => (&[NAME], &[NAMESPACE]),
        Code::FixAddKeyToConfigMap => (&[NAME, KEY], &[NAMESPACE]),
        Code::FixInspectStore => (&[STORE, STORE_KIND], &[NAMESPACE]),
        Code::FixInspectRemoteKey => (&[NAME], &[NAMESPACE, KEY]),
        // `context` is added by the UI, which knows the active context.
        // `command` is the whole quoted command line (`--namespace=`, `--all-namespaces`
        // for a cluster-wide refusal, `--context=`), when the core built it.
        Code::FixCheckCanI => (&[VERB, RESOURCE], &[NAMESPACE, CONTEXT, COMMAND]),
        Code::FixMarkOptional => (&[NAME, KEY], &[NAMESPACE, CONTAINER]),
        Code::DetailNotFound => (&[], &[KIND, NAMESPACE, NAME]),
        Code::DetailOffline | Code::DetailTooLarge => (&[], &[]),
        Code::LogsNoPreviousContainer => (&[], &[CONTAINER]),
        Code::ProtectedRequestStale | Code::ProtectedReleaseBusy | Code::ProtectedObjectGone => {
            (&[], &[])
        }
        Code::ProtectedIdentityUnconfirmed => (&[], &[USER]),
        Code::ProtectedOffline => (&[], &[CONTEXT]),
        // A delete refused before its dialog names the namespace of the object too.
        Code::ProtectedInvalidTarget | Code::ProtectedUidUnknown => (&[], &[KIND, NAMESPACE, NAME]),
        // The full read of a Secret ("Afficher les valeurs", the YAML tab). `command` is
        // `kubectl auth can-i get secrets --namespace=… --context=…`.
        Code::RevealForbidden => (&[], &[NAMESPACE, NAME, USER, COMMAND]),
        Code::RevealSecretAbsent | Code::RevealTooLarge | Code::RevealInvalidAnswer => {
            (&[], &[NAMESPACE, NAME])
        }
        // `kind` is the real kind name; `command` is `kubectl auth can-i delete
        // <plural[.group]> --namespace=… --context=…`; `message` the server's
        // `Status.message`, display-safe and cut at 300 characters.
        Code::DeleteForbidden => (&[], &[KIND, NAMESPACE, NAME, USER, COMMAND, MESSAGE]),
        Code::DeleteNotFound | Code::DeleteNoAnswer | Code::DeleteUidUnknown => {
            (&[], &[KIND, NAMESPACE, NAME])
        }
        Code::DeleteConflict => (&[], &[KIND, NAMESPACE, NAME, MESSAGE]),
        Code::DeleteFailed => (&[], &[KIND, NAMESPACE, NAME, STATUS, MESSAGE]),
        // The edit of one object. The draft is never a parameter: a YAML error gives
        // its `line` and `column` only, a refused field its `json_path`. `command` is
        // `kubectl auth can-i patch <plural[.group]> --namespace=… --context=…`;
        // `message` the server's `Status.message` (never for a Secret).
        Code::EditInvalidYaml => (&[], &[LINE, COLUMN, KIND, NAMESPACE, NAME]),
        Code::EditIdentityChanged | Code::EditLossyList => {
            (&[], &[JSON_PATH, KIND, NAMESPACE, NAME])
        }
        Code::EditNoChange | Code::EditNotRead | Code::EditNotFound | Code::EditNoAnswer => {
            (&[], &[KIND, NAMESPACE, NAME])
        }
        Code::EditForbidden => (&[], &[KIND, NAMESPACE, NAME, USER, COMMAND, MESSAGE]),
        Code::EditConflict | Code::EditInvalid => (&[], &[KIND, NAMESPACE, NAME, MESSAGE]),
        Code::EditFailed => (&[], &[KIND, NAMESPACE, NAME, STATUS, MESSAGE]),
        // The scale or the restart of one workload, the cordon of a Node (no
        // namespace), the suspend or the trigger of a CronJob. `command` is `kubectl
        // auth can-i patch <plural.group> --namespace=… --context=…` (a trigger: `create
        // jobs.batch`; a `read.*`: `get` or `list`; a `write.*`: `patch` or `update`);
        // `message` the server's `Status.message`, display-safe and cut at 300 characters.
        Code::ScaleForbidden
        | Code::RestartForbidden
        | Code::CordonForbidden
        | Code::SuspendForbidden
        | Code::TriggerForbidden
        | Code::ReadForbidden
        | Code::WriteForbidden => (&[], &[KIND, NAMESPACE, NAME, USER, COMMAND, MESSAGE]),
        Code::ScaleNotFound
        | Code::ScaleNoAnswer
        | Code::RestartNotFound
        | Code::RestartNoAnswer
        | Code::CordonNotFound
        | Code::CordonNoAnswer
        | Code::SuspendNotFound
        | Code::SuspendNoAnswer
        | Code::TriggerNotFound
        | Code::TriggerNoAnswer
        | Code::WriteNotFound
        | Code::WriteNoAnswer
        | Code::WriteSyncRunning
        | Code::WriteRenewRunning
        | Code::WriteRolloutPaused
        | Code::WriteAutoSync
        | Code::WriteNotDeleting
        | Code::WriteRolloutIdle
        | Code::WriteRolloutAborted
        | Code::WriteRolloutNotAborted
        | Code::WriteRolloutNoStep
        | Code::WriteRolloutHeld
        | Code::WriteRolloutNoPods
        | Code::WritePolicyNotApplied
        | Code::WritePolicyModeSame
        | Code::WritePolicyModeFixed
        | Code::WriteExceptionsOff
        | Code::WriteExceptionsNoNamespace
        | Code::WriteExceptionExists
        | Code::WriteExceptionGone
        | Code::WriteBeingDeleted => (&[], &[KIND, NAMESPACE, NAME]),
        Code::WriteRolloutUndone => (&[], &[KIND, NAMESPACE, NAME, APPLICATION]),
        Code::WriteFinalizerGone => (&[], &[KIND, NAMESPACE, NAME, FINALIZER]),
        Code::WriteRevisionGone | Code::WriteRevisionCurrent | Code::WriteRevisionNoSource => {
            (&[], &[KIND, NAMESPACE, NAME, REVISION])
        }
        Code::ScaleConflict
        | Code::ScaleInvalid
        | Code::RestartConflict
        | Code::RestartInvalid
        | Code::CordonConflict
        | Code::CordonInvalid
        | Code::SuspendConflict
        | Code::SuspendInvalid
        | Code::TriggerConflict
        | Code::TriggerInvalid
        | Code::WriteConflict
        | Code::WriteInvalid => (&[], &[KIND, NAMESPACE, NAME, MESSAGE]),
        Code::ScaleFailed
        | Code::RestartFailed
        | Code::CordonFailed
        | Code::SuspendFailed
        | Code::TriggerFailed
        | Code::ReadFailed
        | Code::WriteFailed => (&[], &[KIND, NAMESPACE, NAME, STATUS, MESSAGE]),
        // The objects of a text to create. `version` is the `apiVersion` written, `count`
        // the most one text creates; `command` is `kubectl auth can-i create
        // <plural.group> --namespace=… --context=…`, `message` the server's (never for a
        // Secret).
        Code::CreateNotAnObject | Code::CreateEmpty => (&[], &[]),
        Code::CreateTooMany => (&[], &[COUNT]),
        Code::CreateUnknownKind | Code::CreateDefinitionFirst | Code::CreateDuplicate => {
            (&[], &[KIND, VERSION, NAMESPACE, NAME])
        }
        Code::CreateForbidden => (&[], &[KIND, NAMESPACE, NAME, USER, COMMAND, MESSAGE]),
        Code::CreateNotFound | Code::CreateExists | Code::CreateInvalid => {
            (&[], &[KIND, NAMESPACE, NAME, MESSAGE])
        }
        Code::CreateFailed => (&[], &[KIND, NAMESPACE, NAME, STATUS, MESSAGE]),
        Code::CreateNoAnswer => (&[], &[KIND, NAMESPACE, NAME]),
        // `count` is the most one group action takes, `total` what is checked.
        Code::GroupTooMany => (&[], &[COUNT, TOTAL]),
        Code::GroupRunning
        | Code::GroupNothingToSend
        | Code::GroupAlreadyCordoned
        | Code::GroupAlreadyUncordoned
        | Code::GroupAlreadySuspended
        | Code::GroupAlreadyActive
        | Code::GroupAlreadyScaled => (&[], &[]),
        // `path` is how the PATH was read (the login shell, the fixed environment).
        Code::PortForwardKubectlNotFound => (&[], &[PATH]),
        Code::PortForwardLimit => (&[], &[COUNT]),
        Code::PortForwardNoPorts => (&[], &[KIND, NAME]),
        Code::PortForwardPortNotDeclared => (&[], &[PORT, KIND, NAME]),
        Code::PortForwardInvalidPort | Code::PortForwardLocalPortBusy => (&[], &[PORT]),
        Code::PortForwardExited => (&[], &[EXIT_CODE, SIGNAL]),
        Code::PortForwardLostConnection => (&[], &[]),
        Code::PortForwardStartTimeout => (&[], &[SECONDS]),
        // `path` is the absolute path of the kubectl that could not be started.
        Code::PortForwardSpawnFailed => (&[], &[PATH]),
        Code::PortForwardPodNotReady | Code::PortForwardTargetGone => (&[], &[KIND, NAME]),
        Code::PortForwardChanged => (&[], &[CONTEXT]),
        Code::PortForwardPodGone
        | Code::PortForwardRefused
        | Code::PortForwardUnreachable
        | Code::PortForwardSignIn
        | Code::PortForwardForbidden
        | Code::PortForwardDenied
        | Code::PortForwardWokeUp => (&[], &[]),
        Code::AssistantNotConfigured
        | Code::AssistantNoKey
        | Code::AssistantInvalidUrl
        | Code::AssistantUnauthorized
        | Code::AssistantRateLimited
        | Code::AssistantProxyFailed
        | Code::AssistantBadAnswer
        | Code::AssistantNotReady
        | Code::AssistantOffline
        | Code::AssistantInvalidCall => (&[], &[]),
        // `status` is the OSStatus the Keychain answered (macOS only).
        Code::AssistantKeychainFailed => (&[], &[STATUS]),
        // `message` comes from the server's error body: display-safe, redacted, 300 chars.
        Code::AssistantForbidden | Code::AssistantToolsRefused => (&[], &[MESSAGE]),
        // `server` is `scheme://authority` of the base URL, never its path.
        Code::AssistantNotFound | Code::AssistantUnreachable | Code::AssistantTlsFailed => {
            (&[], &[SERVER])
        }
        Code::AssistantRejected | Code::AssistantServerError => (&[], &[STATUS, MESSAGE]),
        Code::AssistantTimeout => (&[], &[SECONDS]),
        // `name` is `namespace/name` (or `name` for a cluster-scoped kind).
        Code::AssistantAbsent => (&[], &[KIND, NAME]),
        // `name` is `namespace/service:port`, as the user picked it. `command` is `kubectl auth
        // can-i get services/<service>:<port> --subresource=proxy --namespace=… --context=…`,
        // `message` the error of the Prometheus, display-safe and cut at 200 characters.
        Code::UsageHistoryForbidden => (&[NAME], &[USER, COMMAND]),
        Code::UsageHistoryNotFound
        | Code::UsageHistoryUnreachable
        | Code::UsageHistoryTimeout
        | Code::UsageHistoryRefused
        | Code::UsageHistoryNotPrometheus
        | Code::UsageHistoryTooLarge
        | Code::UsageHistorySeveralClusters => (&[NAME], &[]),
        Code::UsageHistoryQueryFailed => (&[NAME], &[MESSAGE]),
        // `command` is `kubectl auth can-i list services --all-namespaces --context=…`.
        Code::UsageHistorySearchForbidden => (&[], &[USER, COMMAND]),
        Code::UsageHistorySearchFailed => (&[], &[]),
        // `kind` is a plural as it is shown (`ClusterRoles`). `command` is `kubectl auth can-i
        // list clusterroles.rbac.authorization.k8s.io --all-namespaces --context=…`.
        Code::AccessForbidden => (&[KIND], &[USER, COMMAND]),
        Code::AccessTooMany | Code::AccessTimeout | Code::AccessFailed => (&[KIND], &[]),
        Code::GenericSettingsInvalid | Code::GenericEngineRestarted => (&[], &[PATH]),
        Code::GenericEngineOffline => (&[], &[COUNT]),
        Code::Unknown => (&[], &[]),
    };
    ParamSpec { required, optional }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::{is_well_formed, placeholders};

    /// Every template list of a code in `locale`, with a name for messages: its main
    /// text, its singular text and, for `rbac.forbidden`, the cluster-scope text.
    fn template_lists(locale: Locale, code: Code) -> Vec<(&'static str, &'static [String])> {
        let text = code_text(locale, code);
        let mut lists = vec![
            ("message", text.message),
            ("action", text.action),
            ("label", text.label),
        ];
        if let Some(singular) = singular_code_text(locale, code) {
            lists.push(("singular message", singular.message));
            lists.push(("singular action", singular.action));
            lists.push(("singular label", singular.label));
        }
        if code == Code::RbacForbidden {
            let cluster_scope = rbac_forbidden_cluster_scope(locale);
            lists.push(("cluster-scope message", cluster_scope.message));
            lists.push(("cluster-scope action", cluster_scope.action));
        }
        lists
    }

    fn params(pairs: &[(&str, &str)]) -> kd_api::Params {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn singular_texts_keep_the_action_and_count_their_noun() {
        for locale in Locale::ALL {
            for code in Code::ALL {
                let Some(singular) = singular_code_text(locale, code) else {
                    continue;
                };
                let plural = code_text(locale, code);
                assert_eq!(singular.action, plural.action, "{locale} {code}");
                assert_eq!(
                    singular.message.len(),
                    plural.message.len(),
                    "{locale} {code}"
                );
                assert!(
                    placeholders(&singular.message[0]).contains(&"count"),
                    "{locale} {code}: the singular text does not count"
                );
            }
        }
        let one = params(&[("count", "1"), ("total", "4")]);
        assert_eq!(
            code_text_for(Locale::Fr, Code::RbacNamespaceCap, &one).message[0],
            "{count} namespace sur {total} (plafond)"
        );
        let many = params(&[("count", "2"), ("total", "4")]);
        assert_eq!(
            code_text_for(Locale::Fr, Code::RbacNamespaceCap, &many),
            code_text(Locale::Fr, Code::RbacNamespaceCap)
        );
        // 0 is singular in French and Portuguese, plural in English, German and Spanish.
        let zero = params(&[("count", "0"), ("total", "4")]);
        for locale in Locale::ALL {
            let singular = singular_code_text(locale, Code::RbacNamespaceCap);
            assert!(singular.is_some(), "{locale}");
            let expected = match locale.plural_form(0) {
                crate::PluralForm::One => singular,
                crate::PluralForm::Other => Some(code_text(locale, Code::RbacNamespaceCap)),
            };
            assert_eq!(
                Some(code_text_for(locale, Code::RbacNamespaceCap, &zero)),
                expected,
                "{locale}"
            );
            assert_eq!(
                Some(code_text_for(locale, Code::RbacNamespaceCap, &one)),
                singular,
                "{locale}"
            );
        }
    }

    #[test]
    fn only_cluster_scoped_kinds_without_namespace_use_the_cluster_scope_text() {
        for locale in Locale::ALL {
            let cluster_scope = rbac_forbidden_cluster_scope(locale);
            let plain = code_text(locale, Code::RbacForbidden);
            let store = params(&[("kind", "ClusterSecretStore"), ("verb", "list, watch")]);
            assert_eq!(
                code_text_for(locale, Code::RbacForbidden, &store),
                cluster_scope
            );
            let pods = params(&[("kind", "Pod"), ("verb", "list, watch")]);
            assert_eq!(code_text_for(locale, Code::RbacForbidden, &pods), plain);
            let odd = params(&[("kind", "ClusterSecretStore"), ("namespace", "payments")]);
            assert_eq!(code_text_for(locale, Code::RbacForbidden, &odd), plain);
            let unknown = params(&[("kind", "Widget")]);
            assert_eq!(code_text_for(locale, Code::RbacForbidden, &unknown), plain);
            assert_ne!(cluster_scope, plain, "{locale}");
        }
    }

    #[test]
    fn every_code_has_a_non_empty_message_in_every_locale() {
        for locale in Locale::ALL {
            for code in Code::ALL {
                let text = code_text(locale, code);
                assert!(!text.message.is_empty(), "{locale}: {code} has no message");
                for template in text.message {
                    assert!(
                        !template.trim().is_empty(),
                        "{locale}: {code} has an empty message"
                    );
                }
            }
        }
    }

    #[test]
    fn templates_are_well_formed_and_non_empty() {
        for locale in Locale::ALL {
            for code in Code::ALL {
                for (part, templates) in template_lists(locale, code) {
                    for template in templates {
                        assert!(
                            is_well_formed(template),
                            "{locale} {code} {part}: {template}"
                        );
                        assert!(
                            !template.trim().is_empty(),
                            "{locale} {code} {part} is empty"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_placeholder_is_a_parameter_of_its_code() {
        for locale in Locale::ALL {
            for code in Code::ALL {
                let spec = code_params(code);
                for (part, templates) in template_lists(locale, code) {
                    for template in templates {
                        for name in placeholders(template) {
                            assert!(
                                spec.allows(name),
                                "{locale} {code} {part} uses {{{name}}}, not a parameter of the code"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_last_template_only_needs_required_parameters() {
        for locale in Locale::ALL {
            for code in Code::ALL {
                let spec = code_params(code);
                for (part, templates) in template_lists(locale, code) {
                    let Some(last) = templates.last() else {
                        continue;
                    };
                    for name in placeholders(last) {
                        assert!(
                            spec.required.contains(&name),
                            "{locale} {code} {part}: the last template uses optional {{{name}}}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn parameter_names_come_from_the_api() {
        let known = [
            param::KIND,
            param::NAMESPACE,
            param::NAME,
            param::KEY,
            param::CONTAINER,
            param::STORE,
            param::STORE_KIND,
            param::VERB,
            param::RESOURCE,
            param::USER,
            param::SERVICE_ACCOUNT,
            param::PLUGIN,
            param::CONTEXT,
            param::SECONDS,
            param::COUNT,
            param::TOTAL,
            param::AT,
            param::VERSION,
            param::FROM_VERSION,
            param::TO_VERSION,
            param::JSON_PATH,
            param::PATH,
            param::REVISION,
            param::FINALIZER,
            param::APPLICATION,
            param::EXIT_CODE,
            param::SERVER,
            param::COMMAND,
            param::TERMINAL,
            param::SHELL,
            param::STATUS,
            param::STATE,
            param::REASON,
            param::MESSAGE,
            param::PORT,
            param::SIGNAL,
            param::LINE,
            param::COLUMN,
        ];
        for code in Code::ALL {
            let spec = code_params(code);
            for name in spec.required.iter().chain(spec.optional) {
                assert!(known.contains(name), "{code}: unknown parameter {name}");
            }
        }
    }

    /// The Status of a Pod that cannot pull its image goes from one state to the other: the chain
    /// quotes the one that was read, as the list and the summary of a report do.
    #[test]
    fn a_container_that_cannot_pull_its_image_is_in_the_state_that_was_read() {
        let code = Code::ReasonImagePullBackOff;
        let said = |locale: Locale, state: Option<&str>| {
            let catalog = crate::Catalog::french_utc().with_locale(locale);
            let mut params = kd_api::codes::Params::new();
            params.insert(param::CONTAINER.to_string(), "main".to_string());
            params.extend(state.map(|state| (param::STATE.to_string(), state.to_string())));
            (
                catalog.label(code, &params, 0),
                catalog.message(code, &params, 0),
            )
        };
        let pair = |label: &str, message: &str| (label.to_string(), message.to_string());
        assert_eq!(
            said(Locale::Fr, Some("ErrImagePull")),
            pair("ErrImagePull", "Conteneur main en ErrImagePull")
        );
        assert_eq!(
            said(Locale::Fr, None),
            pair("ImagePullBackOff", "Conteneur main en ImagePullBackOff")
        );
        for locale in Locale::ALL {
            let (label, message) = said(locale, Some("ErrImagePull"));
            assert_eq!(label, "ErrImagePull", "{locale}");
            assert!(message.contains("main") && message.ends_with("ErrImagePull"));
        }
    }

    #[test]
    fn edge_labels_are_the_ds2_sentences() {
        let labels: Vec<&str> = [
            Code::EdgeSecretKeyRef,
            Code::EdgeVolume,
            Code::EdgeEnvFrom,
            Code::EdgeImagePull,
            Code::EdgeWrites,
            Code::EdgeReadsFromStore,
            Code::EdgeOwnedBy,
        ]
        .iter()
        .map(|code| code_text(Locale::Fr, *code).label[0].as_str())
        .collect();
        assert_eq!(
            labels,
            vec![
                "lit la clé via secretKeyRef",
                "monte en volume",
                "importe via envFrom",
                "tire l'image avec",
                "écrit",
                "lit depuis le store",
                "appartient à",
            ]
        );
    }
}
