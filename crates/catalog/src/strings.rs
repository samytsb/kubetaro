//! Fixed UI strings of the screens and of the host errors, by key.
//!
//! Keys of kd-api ([`kd_api::catalog`]: freshness badges, ESO states, column headers) and
//! the keys of [`keys`] (everything else a UI shows) all resolve here, in the locale
//! files ([`crate::tables`]). A UI never writes a word itself: it asks the catalog for
//! a key.
//!
//! Entries may hold `{name}` placeholders, filled by [`crate::Catalog::text_with`].
//! Counted entries come in pairs `<key>.one` / `<key>.other`, read by
//! [`crate::Catalog::text_count`]; which counts take `.one` is a rule of the locale
//! ([`Locale::plural_form`]).

use crate::Locale;

/// Keys of the UI strings, so that the UI never spells a key by hand.
pub mod keys {
    // ---- main bar and sidebar foot ----
    /// "état du {datetime}": the date of the cached data shown above a table.
    pub const HEADER_STATE_OF: &str = "header.state_of";
    /// "resync {received}/{expected}" in the main bar (compact counts).
    pub const HEADER_RESYNC: &str = "header.resync";
    /// "{count} objets surveillés" (counted): the tooltip of the live state of the main
    /// bar.
    pub const STATUS_WATCHED: &str = "status.watched";
    /// "watches périmées ({count})": the warning chip of the main bar.
    pub const STATUS_STALE_WATCHES: &str = "status.stale_watches";
    /// "Consulter ne change rien · chaque action demande une confirmation": the tooltip of
    /// the "Protégé" mark.
    pub const STATUS_PROTECTED: &str = "status.protected";
    /// "{count} non décodés" (counted): a warning chip of the main bar.
    pub const STATUS_UNDECODED: &str = "status.undecoded";
    /// "Rapport de diagnostic": the title of the report preview.
    pub const DIAGNOSTIC_TITLE: &str = "diagnostic.title";
    /// What the report leaves out, above the preview.
    pub const DIAGNOSTIC_NOTE: &str = "diagnostic.note";
    /// "Copier le rapport".
    pub const DIAGNOSTIC_COPY: &str = "diagnostic.copy";
    /// "Fermer".
    pub const DIAGNOSTIC_CLOSE: &str = "diagnostic.close";
    /// "live": the global label of a chain whose inputs are all live.
    pub const STATUS_LIVE: &str = "status.live";
    /// "Protégé": the mark of the main bar, on every screen (viewing writes nothing;
    /// every action that changes the cluster asks for a confirmation in a popup).
    pub const MAINBAR_PROTECTED: &str = "mainbar.protected";

    // ---- sidebar ----
    /// "Pods".
    pub const NAV_PODS: &str = "nav.pods";
    /// "External Secrets".
    pub const NAV_EXTERNAL_SECRETS: &str = "nav.external_secrets";
    /// "Rechercher ou lancer…": the search row of the sidebar, which opens the command
    /// palette (⌘K); also the accessible name of the palette.
    pub const SIDEBAR_SEARCH: &str = "sidebar.search";
    /// "Connecté": the connection in the sidebar foot (the context is the switcher's).
    pub const SIDEBAR_CONNECTED: &str = "sidebar.connected";
    /// "En échec : {count}": the tooltip of a failing count of a sidebar entry.
    pub const SIDEBAR_FAILING: &str = "sidebar.failing";
    /// "Le cluster n'a pas dit quels types il sert…": under the custom resources of the
    /// sidebar, while the kinds of the cluster could not be read.
    pub const SIDEBAR_KINDS_UNREAD: &str = "sidebar.kinds_unread";
    /// "Langue": the accessible name of the language button of the sidebar foot and
    /// of its menu (the languages themselves are listed under their own names,
    /// [`crate::Locale::native_name`]).
    pub const SIDEBAR_LANGUAGE: &str = "sidebar.language";
    /// "Plus": the accessible name of the "⋯" button of the sidebar foot.
    pub const SIDEBAR_MORE: &str = "sidebar.more";
    /// "Rapport de diagnostic…": the item of the "⋯" menu that opens the report
    /// preview.
    pub const SIDEBAR_DIAGNOSTIC: &str = "sidebar.diagnostic";
    /// "Aucun contexte": the context switcher before a pick (live mode).
    pub const SIDEBAR_NO_CONTEXT: &str = "sidebar.no_context";
    /// "Non connecté": the connection of the sidebar foot before a pick.
    pub const SIDEBAR_NOT_CONNECTED: &str = "sidebar.not_connected";

    // ---- tables ----
    /// "Filtrer".
    pub const TABLE_FILTER_PLACEHOLDER: &str = "table.filter_placeholder";
    /// "{count} Pods" (counted).
    pub const TABLE_POD_COUNT: &str = "table.pod_count";
    /// "{count} ExternalSecrets" (counted).
    pub const TABLE_EXTERNAL_SECRET_COUNT: &str = "table.external_secret_count";
    /// "Rien dans le namespace {namespace}": a table limited to a namespace that holds
    /// no row of its kind.
    pub const TABLE_EMPTY_NAMESPACE: &str = "table.empty_namespace";
    /// "Rien dans les namespaces choisis": a table limited to several namespaces that
    /// hold no row of its kind.
    pub const TABLE_EMPTY_NAMESPACES: &str = "table.empty_namespaces";
    /// "{count} mises à jour · R pour réordonner" (counted).
    pub const TABLE_PENDING_UPDATES: &str = "table.pending_updates";
    /// "supprimé": a row deleted while the order is frozen.
    pub const TABLE_ROW_DELETED: &str = "table.row_deleted";
    /// "jamais": an ExternalSecret that never synced.
    pub const TABLE_NEVER: &str = "table.never";
    /// "—": a cell or a KPI without a value (no node yet, no summary yet).
    pub const TABLE_CELL_EMPTY: &str = "table.cell_empty";
    /// "dans {duration}": a date cell in the future (the expiry of a certificate).
    pub const TABLE_CELL_IN: &str = "table.cell_in";
    /// "Chargement des {kind} · {progress}": cold start, rows arrive page by page.
    pub const TABLE_LOADING: &str = "table.loading";
    /// "Tri : gravité, namespace, nom": the sort chip under the default sort.
    pub const TABLE_SORT_DEFAULT: &str = "table.sort_default";
    /// "Tri : gravité": the sort label of a list's filter row under the default sort
    /// (the whole order, [`TABLE_SORT_DEFAULT`], in its tooltip).
    pub const TABLE_SORT_DEFAULT_SHORT: &str = "table.sort_default_short";
    /// "Tri : {column} {arrow}": the sort chip under a column sort ("Tri : nom ↑").
    pub const TABLE_SORT_BY: &str = "table.sort_by";
    /// "Effacer le filtre": the button of a list its filter leaves empty.
    pub const EMPTY_FILTER_CLEAR: &str = "empty.filter_clear";
    /// "Aucun résultat pour « {text} »".
    pub const EMPTY_FILTER_NO_RESULT: &str = "empty.filter_no_result";
    /// What the filter looks in, under "Aucun résultat pour « {text} »".
    pub const EMPTY_FILTER_WHERE: &str = "empty.filter_where";
    /// "Aucun ExternalSecret dans les namespaces suivis".
    pub const EMPTY_NO_EXTERNAL_SECRETS: &str = "empty.no_external_secrets";
    /// "Aucun Pod dans les namespaces suivis".
    pub const EMPTY_NO_PODS: &str = "empty.no_pods";
    /// "Vue limitée à {count} namespaces (droits)" (counted: "1 namespace").
    pub const EMPTY_LIMITED_VIEW: &str = "empty.limited_view";
    /// "{received} / ~{expected}" (full counts) of a list in progress.
    pub const LOADING_PROGRESS: &str = "loading.progress";
    /// "{received} reçus" when the total is not known.
    pub const LOADING_PROGRESS_UNKNOWN_TOTAL: &str = "loading.progress_unknown_total";

    // ---- ESO view: KPIs, segments, charts ----
    /// "Fenêtre d'échec": the background tint.
    pub const CHART_LEGEND_FAILURE_WINDOW: &str = "chart.legend.failure_window";

    // ---- the "24 h" column of the ESO table ----
    /// "24 h": the header of the column (not sortable).
    pub const HISTORY_COLUMN: &str = "history.column";
    /// "{count} synchros réussies" (counted): a tooltip line of one hour.
    pub const HISTORY_SYNCS: &str = "history.syncs";
    /// "Aucune synchro": an hour without a successful sync.
    pub const HISTORY_NO_SYNC: &str = "history.no_sync";
    /// "En échec pendant {duration}".
    pub const HISTORY_FAILING: &str = "history.failing";
    /// "App ouverte {duration} sur 60 min": an hour the app observed in part.
    pub const HISTORY_COVERED: &str = "history.covered";
    /// "App fermée": an hour the app did not observe (hatched).
    pub const HISTORY_CLOSED: &str = "history.closed";
    /// "Avant le début de la collecte": an hour before the local history started.
    pub const HISTORY_BEFORE: &str = "history.before";
    /// "Dernières 24 h : {syncs}": the accessible name of a row's hours.
    pub const HISTORY_SUMMARY: &str = "history.summary";
    /// "Dernières 24 h : {syncs}, en échec pendant {duration}".
    pub const HISTORY_SUMMARY_FAILING: &str = "history.summary_failing";

    // ---- chain panel ----
    /// "Pourquoi {name} n'est pas Ready ?".
    pub const CHAIN_TITLE_POD: &str = "chain.title_pod";
    /// "Pourquoi {name} échoue ?".
    pub const CHAIN_TITLE_EXTERNAL_SECRET: &str = "chain.title_external_secret";
    /// "Ce Pod est Ready, avec un avertissement": the title of a Pod chain whose Pod is
    /// healthy and whose tracks are all warnings (S4, a stale Secret).
    pub const CHAIN_TITLE_POD_READY_WARNING: &str = "chain.title_pod_ready_warning";
    /// "{count} masqués" (counted): members of a folded sibling group that are not drawn.
    pub const CHAIN_GROUP_HIDDEN: &str = "chain.group_hidden";
    /// "Sélectionne un objet pour voir pourquoi il échoue".
    pub const CHAIN_EMPTY: &str = "chain.empty";
    /// "Calcul de la chaîne…".
    pub const CHAIN_COMPUTING: &str = "chain.computing";
    /// "{name} supprimé à {time}".
    pub const CHAIN_START_DELETED: &str = "chain.start_deleted";
    /// "Objet introuvable dans l'état courant".
    pub const CHAIN_START_NOT_FOUND: &str = "chain.start_not_found";
    /// "Cause racine".
    pub const CHAIN_ROOT_CAUSE: &str = "chain.root_cause";
    /// "piste probable".
    pub const CHAIN_PROBABLE_LEAD: &str = "chain.probable_lead";
    /// "point de départ".
    pub const CHAIN_STARTING_POINT: &str = "chain.starting_point";
    /// "Autres pistes ({count})".
    pub const CHAIN_OTHER_LEADS: &str = "chain.other_leads";
    /// "d'après l'état de {time}".
    pub const CHAIN_BASED_ON: &str = "chain.based_on";
    /// "live · {time}": the live indicator of the chain panel, and of the main bar (the
    /// time of the data shown).
    pub const CHAIN_LIVE_AT: &str = "chain.live_at";
    /// "{state} · {time}": the first line of a raw message box (node state, message time).
    pub const CHAIN_STATE_AT: &str = "chain.state_at";
    /// "Conclusion mise à jour à {time}".
    pub const CHAIN_CONCLUSION_UPDATED: &str = "chain.conclusion_updated";
    /// "En échec depuis {time}".
    pub const CHAIN_FAILING_SINCE: &str = "chain.failing_since";
    /// "Dernière réussite à {time}".
    pub const CHAIN_LAST_SUCCESS: &str = "chain.last_success";
    /// "optionnelle": an `optional: true` reference.
    pub const CHAIN_OPTIONAL: &str = "chain.optional";
    /// "conteneur {container}".
    pub const CHAIN_CONTAINER: &str = "chain.container";
    /// "Correctifs proposés".
    pub const CHAIN_FIXES: &str = "chain.fixes";
    /// "Contexte : {context}": the context line of the copied chain ("Copier la chaîne",
    /// [`crate::Catalog::chain_markdown`]); the context name is drawn in code.
    pub const CHAIN_COPY_CONTEXT: &str = "chain.copy_context";
    /// "Ouvrir".
    pub const ACTION_OPEN: &str = "action.open";
    /// "Ouvrir le {kind}": the primary button of the chain panel ("Ouvrir le SecretStore",
    /// the ↵ keycap is drawn apart).
    pub const ACTION_OPEN_KIND: &str = "action.open_kind";
    /// "Ouvrir l'{kind}": the same before a kind that starts with a vowel
    /// ("Ouvrir l'ExternalSecret").
    pub const ACTION_OPEN_KIND_ELIDED: &str = "action.open_kind_elided";
    /// "Copier la chaîne".
    pub const ACTION_COPY_CHAIN: &str = "action.copy_chain";
    /// "Copier en JSON".
    pub const ACTION_COPY_JSON: &str = "action.copy_json";
    /// "Réordonner".
    pub const ACTION_REORDER: &str = "action.reorder";
    /// "Réessayer".
    pub const ACTION_RETRY: &str = "action.retry";
    /// "Annuler".
    pub const ACTION_CANCEL: &str = "action.cancel";
    /// "Fermer": the close button of the chain drawer (its tooltip and accessible name).
    pub const ACTION_CLOSE: &str = "action.close";
    /// "Choisir un fichier…".
    pub const ACTION_CHOOSE_FILE: &str = "action.choose_file";

    // ---- context picker (Triage frame A7) ----
    /// "Contextes": the group of contexts of the command palette, and the accessible
    /// name of the list of the picker.
    pub const CONTEXT_TITLE: &str = "context.title";
    /// "Ouvrir un cluster": the heading of the picker.
    pub const CONTEXT_HEADING: &str = "context.heading";
    /// "Filtrer les contextes": the placeholder of the filter field of the picker.
    pub const CONTEXT_SEARCH_PLACEHOLDER: &str = "context.search_placeholder";
    /// "{count} contextes dans {path}." (counted): the sub-line of the picker when the
    /// contexts come from one kubeconfig file (its path in mono, the home folder as
    /// `~`).
    pub const CONTEXT_FROM_FILE: &str = "context.from_file";
    /// "{count} contextes dans {files}." (counted): the same from several files;
    /// `{files}` is [`CONTEXT_FILE_COUNT`], their paths in its tooltip.
    pub const CONTEXT_FROM_FILES: &str = "context.from_files";
    /// "{count} fichiers kubeconfig" (counted).
    pub const CONTEXT_FILE_COUNT: &str = "context.file_count";
    /// "Rien n'est contacté avant votre choix.": the second sentence of the sub-line
    /// while no context is open.
    pub const CONTEXT_NOTHING_CONTACTED: &str = "context.nothing_contacted";
    /// "{name} est ouvert.": the second sentence of the sub-line while a context is
    /// open (its name in mono).
    pub const CONTEXT_OPEN_NOW: &str = "context.open_now";
    /// "Récents": the contexts opened before in this app.
    pub const CONTEXT_GROUP_RECENT: &str = "context.group_recent";
    /// "Autres": the contexts never opened in this app.
    pub const CONTEXT_GROUP_OTHERS: &str = "context.group_others";
    /// "current-context": the chip of the kubeconfig's current context (the kubeconfig
    /// key, the same in every language).
    pub const CONTEXT_CURRENT: &str = "context.current";
    /// "ouvert": the chip of the context the app has open.
    pub const CONTEXT_OPEN_CHIP: &str = "context.open_chip";
    /// "sosie": the warning chip of a context whose name looks the same as another's
    /// (hidden characters and spacing aside). A label, never a protection.
    pub const CONTEXT_LOOK_ALIKE: &str = "context.look_alike";
    /// The tooltip of [`CONTEXT_LOOK_ALIKE`]: another context has a name that looks
    /// the same; hidden characters are shown by their code.
    pub const CONTEXT_LOOK_ALIKE_TIP: &str = "context.look_alike_tip";
    /// "aujourd'hui": last opened today.
    pub const CONTEXT_OPENED_TODAY: &str = "context.opened_today";
    /// "hier": last opened yesterday.
    pub const CONTEXT_OPENED_YESTERDAY: &str = "context.opened_yesterday";
    /// "il y a {count} jours" (counted): last opened 2 to 6 days ago.
    pub const CONTEXT_OPENED_DAYS_AGO: &str = "context.opened_days_ago";
    /// "jamais": never opened in this app.
    pub const CONTEXT_NEVER_OPENED: &str = "context.never_opened";
    /// "Ouvrir un fichier kubeconfig…": the button of the picker footer, an action of
    /// the palette, and the title of the open panel.
    pub const CONTEXT_OPEN_FILE: &str = "context.open_file";
    /// "Aucun kubeconfig à {path}.": no kubeconfig file was found.
    pub const CONTEXT_NO_KUBECONFIG: &str = "context.no_kubeconfig";
    /// "Aucun contexte trouvé pour « {text} »".
    pub const CONTEXT_NO_MATCH: &str = "context.no_match";
    /// "Aucun contexte lisible dans {path}".
    pub const CONTEXT_NONE: &str = "context.none";
    /// "Fichiers kubeconfig ouverts dans l'app": the caption of the box of the files
    /// opened with "Open a kubeconfig file…" (remembered from one launch to the next),
    /// under the box of the picker.
    pub const CONTEXT_FILES_HEADING: &str = "context.files_heading";
    /// "{count} contextes" (counted): the contexts a file opened in the app adds.
    pub const CONTEXT_FILE_CONTEXTS: &str = "context.file_contexts";
    /// "Aucun nouveau contexte": a file opened in the app that reads but adds no row.
    pub const CONTEXT_FILE_NO_NEW: &str = "context.file_no_new";
    /// "Déjà lu au lancement": a file opened in the app that is also a launch source.
    pub const CONTEXT_FILE_ALREADY_READ: &str = "context.file_already_read";
    /// "Fichier introuvable": a file opened in the app that is missing now.
    pub const CONTEXT_FILE_MISSING: &str = "context.file_missing";
    /// "Illisible": a file opened in the app that cannot be read or is not a
    /// kubeconfig now.
    pub const CONTEXT_FILE_UNREADABLE: &str = "context.file_unreadable";
    /// "Non lu": a file opened in the app that was not read (the kubeconfig of the
    /// launch cannot be read).
    pub const CONTEXT_FILE_NOT_READ: &str = "context.file_not_read";
    /// "Oublier": the button of a line of the files box (the file stays on disk).
    pub const CONTEXT_FILE_FORGET: &str = "context.file_forget";
    /// "Oublier {path} (le fichier reste sur le disque)": the tooltip and accessible
    /// name of [`CONTEXT_FILE_FORGET`].
    pub const CONTEXT_FILE_FORGET_LABEL: &str = "context.file_forget_label";
    /// "{name} est ouvert depuis ce fichier. Ouvrez un autre contexte pour l'oublier.":
    /// the tooltip of the disabled "Oublier" of the file of the open context.
    pub const CONTEXT_FILE_IN_USE: &str = "context.file_in_use";
    /// "Changer de contexte ?": title of the confirmation asked before a context switch
    /// while a dialog or the chain panel is open (rule L2 of `docs/behaviour.md`).
    pub const CONTEXT_SWITCH_TITLE: &str = "context.switch_title";
    /// "Quitter {from} pour ouvrir {to} ? Le dialogue et la chaîne ouverts seront
    /// fermés.": body of the switch confirmation. `{from}` is the context in use, `{to}`
    /// the one chosen; both are context names, drawn in mono with
    /// [`crate::Catalog::text_segments`] (see [`crate::Catalog::context_switch`]).
    pub const CONTEXT_SWITCH_BODY: &str = "context.switch_body";
    /// "Ouvrir": the confirm button of the switch (Entrée).
    pub const CONTEXT_SWITCH_CONFIRM: &str = "context.switch_confirm";
    /// "Annuler": the cancel button of the switch (Échap).
    pub const CONTEXT_SWITCH_CANCEL: &str = "context.switch_cancel";
    /// "exec · {plugin}".
    pub const AUTH_KIND_EXEC: &str = "auth_kind.exec";
    /// "jeton".
    pub const AUTH_KIND_TOKEN: &str = "auth_kind.token";
    /// "certificat client".
    pub const AUTH_KIND_CLIENT_CERTIFICATE: &str = "auth_kind.client_certificate";
    /// "oidc · non pris en charge".
    pub const AUTH_KIND_OIDC: &str = "auth_kind.oidc";
    /// "anonyme".
    pub const AUTH_KIND_ANONYMOUS: &str = "auth_kind.anonymous";
    /// "{name} · non pris en charge".
    pub const AUTH_KIND_UNSUPPORTED: &str = "auth_kind.unsupported";

    // ---- host errors and toasts ----
    /// "Le moteur n'a pas pu démarrer".
    pub const HOST_ERROR_ENGINE_FAILED: &str = "host_error.engine_failed";
    /// "Le moteur n'a pas pu démarrer" (the thread could not be created).
    pub const HOST_ERROR_SPAWN_FAILED: &str = "host_error.spawn_failed";
    /// "Le moteur s'est arrêté sur une erreur interne".
    pub const HOST_ERROR_ENGINE_PANICKED: &str = "host_error.engine_panicked";
    /// "Le moteur est arrêté".
    pub const HOST_ERROR_STOPPED: &str = "host_error.stopped";
    /// "Copié dans le presse-papiers": confirmation toast of "Copier la chaîne".
    pub const TOAST_COPIED: &str = "toast.copied";

    // ---- help and keyboard ----
    /// "naviguer": key hint after j k (tables) and ↑ ↓ (picker footer).
    pub const HINT_NAVIGATE: &str = "hint.navigate";
    /// "ouvrir": key hint after ↵ (picker footer).
    pub const HINT_OPEN: &str = "hint.open";
    /// "oublier": key hint after ↵ on a line of the files box of the picker.
    pub const HINT_FORGET: &str = "hint.forget";
    /// "pourquoi ?": key hint after w (tables).
    pub const HINT_WHY: &str = "hint.why";
    /// "Échap": the keycap of the closing key of the shortcuts sheet.
    pub const KEY_ESCAPE: &str = "key.escape";

    // ---- live connection ----
    /// "Lancer le plugin d'authentification ?": title of the exec approval dialog.
    pub const APPROVAL_TITLE: &str = "approval.title";
    /// "{plugin} va s'exécuter pour se connecter à {context}".
    pub const APPROVAL_BODY: &str = "approval.body";
    /// "Programme : {program}".
    pub const APPROVAL_PROGRAM: &str = "approval.program";
    /// "Défini dans : {path}": the kubeconfig file of the user.
    pub const APPROVAL_KUBECONFIG: &str = "approval.kubeconfig";
    /// The note under the dialog: approval is asked again when the plugin changes.
    pub const APPROVAL_NOTE: &str = "approval.note";
    /// "Approuver et se connecter".
    pub const APPROVAL_APPROVE: &str = "approval.approve";
    /// "Ne pas lancer".
    pub const APPROVAL_REJECT: &str = "approval.reject";
    /// "Commande à relancer : {command}".
    pub const RELOGIN_COMMAND: &str = "relogin.command";
    /// "Copier la commande".
    pub const ACTION_COPY_COMMAND: &str = "action.copy_command";
    /// "Lancer dans un terminal": opens the login command of the banner in the system
    /// terminal.
    pub const ACTION_RUN_IN_TERMINAL: &str = "action.run_in_terminal";
    /// "Ouvert dans {terminal}": next to "Lancer dans un terminal" once the terminal
    /// opened.
    pub const LOGIN_OPENED: &str = "login.opened";
    /// "Reconnexion : {command}": the first line the login script prints.
    pub const LOGIN_SCRIPT_HEADER: &str = "login.script.header";
    /// "Une fois connecté, revenez dans l'app et cliquez sur « Réessayer »": printed by
    /// the login script after the command.
    pub const LOGIN_SCRIPT_RETRY: &str = "login.script.retry";
    /// "Ajouter un dossier…": add a folder to the extra PATH (plugin not found).
    pub const ACTION_ADD_FOLDER: &str = "action.add_folder";
    /// "Approuvé" / dialog-less status of an approval rejected: "Plugin non lancé".
    pub const CONNECTION_PLUGIN_REJECTED: &str = "connection.plugin_rejected";
    /// "Code : {code}": the device code, shown large in the banner.
    pub const CONNECTION_DEVICE_CODE: &str = "connection.device_code";
    /// "Ouvrir {url}".
    pub const CONNECTION_OPEN_URL: &str = "connection.open_url";
    /// "Sortie du plugin": heading of the sanitized stderr lines.
    pub const CONNECTION_PLUGIN_OUTPUT: &str = "connection.plugin_output";
    /// "Installation : {hint}": the `installHint` of the kubeconfig.
    pub const CONNECTION_INSTALL_HINT: &str = "connection.install_hint";
    /// "à demander à un admin": after a copyable `kubectl auth can-i` command.
    pub const ACCESS_ASK_ADMIN: &str = "access.ask_admin";
    /// "Choisir…": choose the tracked namespaces (namespace cap).
    pub const ACCESS_CHOOSE_NAMESPACES: &str = "access.choose_namespaces";
    /// "Supprimer ce cache", next to the "identité différente" state.
    pub const ACTION_DELETE_CACHE: &str = "action.delete_cache";

    // ---- detail view ----
    /// "Détail": the title of the detail region (its accessible name).
    pub const DETAIL_TITLE: &str = "detail.title";
    /// "Objet introuvable dans l'état courant".
    pub const DETAIL_NOT_FOUND: &str = "detail.not_found_state";
    /// "{name} supprimé à {time}": the object was deleted while its detail was open.
    pub const DETAIL_DELETED: &str = "detail.deleted";
    /// "Suppression demandée à {time}".
    pub const DETAIL_DELETING: &str = "detail.deleting";
    /// "Labels".
    pub const DETAIL_LABELS: &str = "detail.labels";
    /// "Annotations".
    pub const DETAIL_ANNOTATIONS: &str = "detail.annotations";
    /// "Conditions".
    pub const DETAIL_CONDITIONS: &str = "detail.conditions";
    /// "Aucune condition".
    pub const DETAIL_NO_CONDITIONS: &str = "detail.no_conditions";
    /// "Conteneurs".
    pub const DETAIL_CONTAINERS: &str = "detail.containers";
    /// "Phase".
    pub const DETAIL_PHASE: &str = "detail.phase";
    /// "Nœud".
    pub const DETAIL_NODE: &str = "detail.node";
    /// "non planifié": a Pod without node.
    pub const DETAIL_NOT_SCHEDULED: &str = "detail.not_scheduled";
    /// "{count} redémarrages" (counted).
    pub const DETAIL_RESTARTS: &str = "detail.restarts";
    /// "Dernier arrêt : {reason} (code {exit_code}) à {time}".
    pub const DETAIL_LAST_TERMINATED: &str = "detail.last_terminated";
    /// "Dernier arrêt : {reason} (code {exit_code})": the same without a time.
    pub const DETAIL_LAST_TERMINATED_UNDATED: &str = "detail.last_terminated_undated";
    /// "Store".
    pub const DETAIL_STORE: &str = "detail.store";
    /// "un store par entrée": an ExternalSecret without main store.
    pub const DETAIL_NO_MAIN_STORE: &str = "detail.no_main_store";
    /// "Secret cible".
    pub const DETAIL_TARGET_SECRET: &str = "detail.target_secret";
    /// "Intervalle de synchro".
    pub const DETAIL_REFRESH_INTERVAL: &str = "detail.refresh_interval";
    /// "toutes les {duration}": the refresh interval, `duration` formatted like an age.
    pub const DETAIL_REFRESH_EVERY: &str = "detail.refresh_every";
    /// "pas de synchro périodique" (`refreshInterval: 0`).
    pub const DETAIL_NO_PERIODIC_REFRESH: &str = "detail.no_periodic_refresh";
    /// "Dernière synchro réussie" (with [`TABLE_NEVER`] when there is none).
    pub const DETAIL_LAST_SYNC: &str = "detail.last_sync";
    /// "Clés écrites": `spec.data[].secretKey`.
    pub const DETAIL_DATA_KEYS: &str = "detail.data_keys";
    /// "avec dataFrom".
    pub const DETAIL_DATA_FROM: &str = "detail.data_from";
    /// "avec template (corps non lu)".
    pub const DETAIL_TEMPLATE: &str = "detail.template";
    /// "Provider".
    pub const DETAIL_PROVIDER: &str = "detail.provider";
    /// "Clés".
    pub const DETAIL_KEYS: &str = "detail.keys";
    /// "clés inconnues": `managedFields` gives no key name.
    pub const DETAIL_KEYS_UNKNOWN: &str = "detail.keys_unknown";
    /// "aucune clé".
    pub const DETAIL_KEYS_NONE: &str = "detail.keys_none";
    /// "Aucun événement".
    pub const DETAIL_NO_EVENTS: &str = "detail.no_events";
    /// The Events tab without a row, of a kind whose Warning Events alone are read.
    pub const DETAIL_NO_WARNINGS: &str = "detail.no_warnings";
    /// "{count} fois" (counted): the count of an Event.
    pub const DETAIL_EVENT_COUNT: &str = "detail.event_count";
    /// "Chargement du YAML…".
    pub const YAML_LOADING: &str = "yaml.loading";
    /// "Metadata seulement : ce compte ne peut pas lire les valeurs de ce Secret (403)":
    /// the YAML tab of a Secret whose full read was refused.
    pub const YAML_VALUES_FORBIDDEN: &str = "yaml.values_forbidden";
    /// "Lecture seule".
    pub const YAML_READ_ONLY: &str = "yaml.read_only";
    /// "Conteneur": the container selector.
    pub const LOGS_CONTAINER: &str = "logs.container";
    /// "Précédent": the `--previous` toggle.
    pub const LOGS_PREVIOUS: &str = "logs.previous";
    /// "Suivre": the follow toggle.
    pub const LOGS_FOLLOW: &str = "logs.follow";
    /// "Reprendre": resume a cut or paused stream from the time of its last line.
    pub const LOGS_RESUME: &str = "logs.resume";
    /// "Pause".
    pub const LOGS_PAUSE: &str = "logs.pause";
    /// "Rechercher": the placeholder of the search of the logs (`/` in the logs).
    pub const LOGS_SEARCH: &str = "logs.search";
    /// "{count} résultats" (counted).
    pub const LOGS_SEARCH_MATCHES: &str = "logs.search_matches";
    /// "Aucun résultat pour « {text} » · Échap pour effacer".
    pub const LOGS_SEARCH_NO_MATCH: &str = "logs.search_no_match";
    /// "Horodatage": the toggle of the time column of the logs.
    pub const LOGS_TIMESTAMPS: &str = "logs.timestamps";
    /// "Résultat précédent": the search of the logs goes to the previous match.
    pub const LOGS_SEARCH_PREVIOUS: &str = "logs.search_previous";
    /// "Résultat suivant": the search of the logs goes to the next match.
    pub const LOGS_SEARCH_NEXT: &str = "logs.search_next";
    /// "Copier".
    pub const ACTION_COPY: &str = "action.copy";
    /// "Aucune ligne pour l'instant".
    pub const LOGS_EMPTY: &str = "logs.empty";
    /// "{count} lignes plus anciennes retirées (tampon plein)" (counted).
    pub const LOGS_DROPPED: &str = "logs.dropped";
    /// "ligne tronquée": a line longer than the limit.
    pub const LOGS_TRUNCATED: &str = "logs.truncated";

    // ---- protected actions: confirmation, exec, delete ----
    /// "Action protégée sur {context}": the title of the confirmation popup.
    pub const CONFIRM_TITLE: &str = "confirm.title";
    /// "Contexte".
    pub const CONFIRM_CONTEXT: &str = "confirm.context";
    /// "Namespace".
    pub const CONFIRM_NAMESPACE: &str = "confirm.namespace";
    /// "Objet".
    pub const CONFIRM_OBJECT: &str = "confirm.object";
    /// "Action".
    pub const CONFIRM_ACTION: &str = "confirm.action";
    /// "Identité".
    pub const CONFIRM_IDENTITY: &str = "confirm.identity";
    /// "Supprimer {kind} {name}": the action line of the popup of a delete.
    pub const CONFIRM_DELETE_OBJECT: &str = "confirm.delete_object";
    /// "Supprimer": the action button of the popup of a delete (danger style).
    pub const CONFIRM_DELETE_SUBMIT: &str = "confirm.delete_submit";
    /// "Ouvrir le shell": the action button of the popup of an exec.
    pub const CONFIRM_EXEC_SUBMIT: &str = "confirm.exec_submit";
    /// "Appliquer": the action button of the popup of an edit.
    pub const CONFIRM_EDIT_SUBMIT: &str = "confirm.edit_submit";
    /// "UID": the recap row of the uid of the object to delete.
    pub const CONFIRM_UID: &str = "confirm.uid";
    /// "Supprimer…": the delete of an object (the "⋯" menu, the palette, the sheet).
    pub const DELETE_ACTION: &str = "delete.action";
    /// "Tout ce que contient le namespace {name} est supprimé avec lui : …".
    pub const DELETE_CONSEQUENCE_NAMESPACE: &str = "delete.consequence.namespace";
    /// "Tous les objets {kind} du cluster sont supprimés avec cette définition".
    pub const DELETE_CONSEQUENCE_DEFINITION: &str = "delete.consequence.definition";
    /// "Géré par {owner_kind} {owner_name} : un nouvel objet sera probablement créé à
    /// sa place".
    pub const DELETE_CONSEQUENCE_RECREATED: &str = "delete.consequence.recreated";
    /// "Ses objets dépendants sont supprimés aussi, en arrière-plan ({count} connus de
    /// l'app)" (counted).
    pub const DELETE_CONSEQUENCE_DEPENDENTS_COUNT: &str = "delete.consequence.dependents_count";
    /// "Ses objets dépendants sont supprimés aussi, en arrière-plan".
    pub const DELETE_CONSEQUENCE_DEPENDENTS: &str = "delete.consequence.dependents";
    /// "Une suppression ne s'annule pas": the last line of the consequences, always.
    pub const DELETE_CONSEQUENCE_FINAL: &str = "delete.consequence.final";
    /// "Suppression de {name} en cours…": the dialog while the delete is in flight.
    pub const DELETE_WAITING: &str = "delete.waiting";
    /// "Suppression demandée : {kind} {name}": the toast after the API server accepted.
    pub const DELETE_REQUESTED: &str = "delete.requested";
    /// "Réponse du cluster : {message}": the server message under a failed delete.
    pub const DELETE_SERVER_MESSAGE: &str = "delete.server_message";
    /// "Éditer": the edit of an object from its YAML tab (the action bar, the menu of a
    /// row, the palette, the sheet).
    pub const EDIT_ACTION: &str = "edit.action";
    /// "Édition": the tag of the YAML tab while it edits (in place of "Lecture seule").
    pub const EDIT_TAG: &str = "edit.tag";
    /// "Vérifier…": sends the draft to the host (its dry run, then the popup).
    pub const EDIT_CHECK: &str = "edit.check";
    /// "Vérification…": the check of the draft is under way.
    pub const EDIT_CHECKING: &str = "edit.checking";
    /// "Recharger": reads the YAML again and starts the editor from it.
    pub const EDIT_RELOAD: &str = "edit.reload";
    /// "Abandonner les modifications ?": the title of the dialog before a changed draft
    /// is dropped.
    pub const EDIT_LEAVE_TITLE: &str = "edit.leave_title";
    /// "Le brouillon de {kind} {name} n'a pas été appliqué : il sera perdu.".
    pub const EDIT_LEAVE_BODY: &str = "edit.leave_body";
    /// "Continuer l'édition": the button that keeps the draft (it has the focus).
    pub const EDIT_LEAVE_KEEP: &str = "edit.leave_keep";
    /// "Abandonner": the button that drops the draft.
    pub const EDIT_LEAVE_DISCARD: &str = "edit.leave_discard";
    /// "Modifier {kind} {name}": the action line of the popup of an edit.
    pub const CONFIRM_EDIT_OBJECT: &str = "confirm.edit_object";
    /// "Version de l'objet": the recap row of the resourceVersion an edit carries.
    pub const CONFIRM_RESOURCE_VERSION: &str = "confirm.resource_version";
    /// "Changements": the heading of the changed paths of an edit.
    pub const CONFIRM_CHANGES: &str = "confirm.changes";
    /// "valeur masquée": a value of a Secret in the changes of an edit.
    pub const CONFIRM_MASKED: &str = "confirm.masked";
    /// "+{count} autres changements" (counted): the changes the popup does not list.
    pub const CONFIRM_MORE_CHANGES: &str = "confirm.more_changes";
    /// "Modification de {name} en cours…": the popup while the edit is in flight.
    pub const EDIT_WAITING: &str = "edit.waiting";
    /// "Modification appliquée : {kind} {name}": the toast after the API server accepted.
    pub const EDIT_APPLIED: &str = "edit.applied";
    /// "Mettre à l'échelle…": the scale of a Deployment, a StatefulSet or a ReplicaSet
    /// (the action bar, the menu of a row, the palette).
    pub const SCALE_ACTION: &str = "scale.action";
    /// "Redémarrer…": the restart of a Deployment, a StatefulSet or a DaemonSet (the
    /// action bar, the menu of a row, the palette).
    pub const RESTART_ACTION: &str = "restart.action";
    /// "Réplicas": the field of the scale dialog, and the recap row of its popup.
    pub const SCALE_REPLICAS: &str = "scale.replicas";
    /// "Actuellement : {replicas}": the replicas the object asks for now, under the
    /// field of the scale dialog.
    pub const SCALE_CURRENT: &str = "scale.current";
    /// "Un nombre de 0 à {max}": the bounds of the field of the scale dialog.
    pub const SCALE_BOUNDS: &str = "scale.bounds";
    /// "Continuer…": the button of the scale dialog that asks for the popup.
    pub const SCALE_CONTINUE: &str = "scale.continue";
    /// "Mettre à l'échelle {kind} {name}": the title of the scale dialog and the action
    /// line of its popup.
    pub const CONFIRM_SCALE_OBJECT: &str = "confirm.scale_object";
    /// "Redémarrer {kind} {name}": the action line of the popup of a restart.
    pub const CONFIRM_RESTART_OBJECT: &str = "confirm.restart_object";
    /// "Mettre à l'échelle": the action button of the popup of a scale.
    pub const CONFIRM_SCALE_SUBMIT: &str = "confirm.scale_submit";
    /// "Redémarrer": the action button of the popup of a restart.
    pub const CONFIRM_RESTART_SUBMIT: &str = "confirm.restart_submit";
    /// "Le HorizontalPodAutoscaler {name} gère ses réplicas…": a note of the popup of a
    /// scale.
    pub const SCALE_NOTE_AUTOSCALER: &str = "scale.note_autoscaler";
    /// "Argo CD suit cet objet (Application {application})…": a note of the popup of a
    /// scale, when the Application is known.
    pub const SCALE_NOTE_ARGO_APP: &str = "scale.note_argo_app";
    /// "Argo CD suit cet objet…": a note of the popup of a scale.
    pub const SCALE_NOTE_ARGO: &str = "scale.note_argo";
    /// "Ses Pods sont remplacés selon sa stratégie de mise à jour.": what a restart does,
    /// in its popup.
    pub const RESTART_ROLLOUT: &str = "restart.rollout";
    /// "Mise à l'échelle de {name} en cours…": the popup while the scale is in flight.
    pub const SCALE_WAITING: &str = "scale.waiting";
    /// "Redémarrage de {name} en cours…": the popup while the restart is in flight.
    pub const RESTART_WAITING: &str = "restart.waiting";
    /// "Mise à l'échelle demandée : {kind} {name} à {replicas}": the toast after the API
    /// server accepted.
    pub const SCALE_APPLIED: &str = "scale.applied";
    /// "Redémarrage demandé : {kind} {name}": the toast after the API server accepted.
    pub const RESTART_APPLIED: &str = "restart.applied";
    /// "Cordonner…": the cordon of a Node that is not cordoned (the action bar, the
    /// menu of a row, the palette).
    pub const CORDON_ACTION: &str = "cordon.action";
    /// "Décordonner…": the uncordon of a cordoned Node.
    pub const UNCORDON_ACTION: &str = "uncordon.action";
    /// "Drainer…": `kubectl drain` of a Node, in a terminal.
    pub const DRAIN_ACTION: &str = "drain.action";
    /// "Suspendre…": the suspend of a CronJob that is not suspended.
    pub const SUSPEND_ACTION: &str = "suspend.action";
    /// "Reprendre…": the resume of a suspended CronJob.
    pub const RESUME_ACTION: &str = "resume.action";
    /// "Déclencher…": a Job created now from a CronJob.
    pub const TRIGGER_ACTION: &str = "trigger.action";
    /// "Cordonner {kind} {name}": the action line of the popup of a cordon.
    pub const CONFIRM_CORDON_OBJECT: &str = "confirm.cordon_object";
    /// "Décordonner {kind} {name}": the action line of the popup of an uncordon.
    pub const CONFIRM_UNCORDON_OBJECT: &str = "confirm.uncordon_object";
    /// "Drainer {kind} {name}": the action line of the popup of a drain.
    pub const CONFIRM_DRAIN_OBJECT: &str = "confirm.drain_object";
    /// "Suspendre {kind} {name}": the action line of the popup of a suspend.
    pub const CONFIRM_SUSPEND_OBJECT: &str = "confirm.suspend_object";
    /// "Reprendre {kind} {name}": the action line of the popup of a resume.
    pub const CONFIRM_RESUME_OBJECT: &str = "confirm.resume_object";
    /// "Déclencher {kind} {name}": the action line of the popup of a trigger.
    pub const CONFIRM_TRIGGER_OBJECT: &str = "confirm.trigger_object";
    /// "Cordonner": the action button of the popup of a cordon.
    pub const CONFIRM_CORDON_SUBMIT: &str = "confirm.cordon_submit";
    /// "Décordonner": the action button of the popup of an uncordon.
    pub const CONFIRM_UNCORDON_SUBMIT: &str = "confirm.uncordon_submit";
    /// "Drainer dans un terminal": the action button of the popup of a drain.
    pub const CONFIRM_DRAIN_SUBMIT: &str = "confirm.drain_submit";
    /// "Suspendre": the action button of the popup of a suspend.
    pub const CONFIRM_SUSPEND_SUBMIT: &str = "confirm.suspend_submit";
    /// "Reprendre": the action button of the popup of a resume.
    pub const CONFIRM_RESUME_SUBMIT: &str = "confirm.resume_submit";
    /// "Créer le Job": the action button of the popup of a trigger.
    pub const CONFIRM_TRIGGER_SUBMIT: &str = "confirm.trigger_submit";
    /// "Nouveau Job": the recap row of the popup of a trigger (the name of the Job).
    pub const CONFIRM_JOB: &str = "confirm.job";
    /// "Commande": the recap row of the popup of a drain (the kubectl command).
    pub const CONFIRM_COMMAND: &str = "confirm.command";
    /// What a cordon does, in its popup.
    pub const CORDON_EFFECT: &str = "cordon.effect";
    /// What an uncordon does, in its popup.
    pub const UNCORDON_EFFECT: &str = "uncordon.effect";
    /// What a drain does, in its popup.
    pub const DRAIN_EFFECT: &str = "drain.effect";
    /// What a suspend does, in its popup.
    pub const SUSPEND_EFFECT: &str = "suspend.effect";
    /// What a resume does, in its popup.
    pub const RESUME_EFFECT: &str = "resume.effect";
    /// What a trigger does, in its popup.
    pub const TRIGGER_EFFECT: &str = "trigger.effect";
    /// "Cordonnage de {name} en cours…": the popup while the cordon is in flight.
    pub const CORDON_WAITING: &str = "cordon.waiting";
    /// "Décordonnage de {name} en cours…": the popup while the uncordon is in flight.
    pub const UNCORDON_WAITING: &str = "uncordon.waiting";
    /// "Suspension de {name} en cours…": the popup while the suspend is in flight.
    pub const SUSPEND_WAITING: &str = "suspend.waiting";
    /// "Reprise de {name} en cours…": the popup while the resume is in flight.
    pub const RESUME_WAITING: &str = "resume.waiting";
    /// "Création du Job {job} en cours…": the popup while the trigger is in flight.
    pub const TRIGGER_WAITING: &str = "trigger.waiting";
    /// "Cordonné : {kind} {name}": the toast after the API server accepted.
    pub const CORDON_APPLIED: &str = "cordon.applied";
    /// "Décordonné : {kind} {name}": the toast after the API server accepted.
    pub const UNCORDON_APPLIED: &str = "uncordon.applied";
    /// "Suspendu : {kind} {name}": the toast after the API server accepted.
    pub const SUSPEND_APPLIED: &str = "suspend.applied";
    /// "Repris : {kind} {name}": the toast after the API server accepted.
    pub const RESUME_APPLIED: &str = "resume.applied";
    /// "Job {job} créé depuis {kind} {name}": the toast after the API server created
    /// the Job.
    pub const TRIGGER_APPLIED: &str = "trigger.applied";
    /// "Drainage ouvert dans {terminal}": the toast once the terminal of a drain opened.
    pub const DRAIN_LAUNCHED: &str = "drain.launched";
    /// "Redirection de port…": the port-forward of an object (the "⋯" menu, the
    /// palette, the sheet).
    pub const PORT_FORWARD_ACTION: &str = "port_forward.action";
    /// "port local sur 127.0.0.1": the secondary text of the palette row.
    pub const PORT_FORWARD_PALETTE_HINT: &str = "port_forward.palette_hint";
    /// "Redirections de port": the sidebar entry of the page of the port-forwards (in
    /// "Network"), its title and the palette row that opens it.
    pub const PORT_FORWARD_SECTION: &str = "port_forward.section";
    /// "Aucune redirection de port. Lancez-en une depuis un Service, un Pod, un
    /// Deployment ou un StatefulSet (⇧F).": the page of the port-forwards with none.
    pub const PORT_FORWARD_EMPTY: &str = "port_forward.empty";
    /// "Redirection de port sur {context}": the title of the dialog.
    pub const PORT_FORWARD_TITLE: &str = "port_forward.title";
    /// "Rediriger un port de cet ordinateur vers {kind} {name}.".
    pub const PORT_FORWARD_OBJECT_LINE: &str = "port_forward.object_line";
    /// "Port distant".
    pub const PORT_FORWARD_REMOTE_PORT: &str = "port_forward.remote_port";
    /// "Port local".
    pub const PORT_FORWARD_LOCAL_PORT: &str = "port_forward.local_port";
    /// "Déclarés :": before the chips of the declared ports.
    pub const PORT_FORWARD_DECLARED: &str = "port_forward.declared";
    /// "Aucun port déclaré : tapez le port du conteneur.".
    pub const PORT_FORWARD_NO_DECLARED: &str = "port_forward.no_declared";
    /// "Sur 127.0.0.1, de 1024 à 65535": the helper of the local port.
    pub const PORT_FORWARD_LOCAL_HINT: &str = "port_forward.local_hint";
    /// "Cet ordinateur aura accès à {kind} {name} de {context} sur {url}.".
    pub const PORT_FORWARD_REACH: &str = "port_forward.reach";
    /// "Rien ne change dans le cluster. …": the calm line of the dialog.
    pub const PORT_FORWARD_CALM: &str = "port_forward.calm";
    /// "Démarrer".
    pub const PORT_FORWARD_START: &str = "port_forward.start";
    /// "Copier l'URL".
    pub const PORT_FORWARD_COPY_URL: &str = "port_forward.copy_url";
    /// "Ouvrir dans le navigateur".
    pub const PORT_FORWARD_OPEN: &str = "port_forward.open";
    /// "Arrêter".
    pub const PORT_FORWARD_STOP: &str = "port_forward.stop";
    /// "Relancer…".
    pub const PORT_FORWARD_RESTART: &str = "port_forward.restart";
    /// "Retirer".
    pub const PORT_FORWARD_REMOVE: &str = "port_forward.remove";
    /// "{kind} {name} · port {port}": the target line of an unfolded row of the page of
    /// the port-forwards.
    pub const PORT_FORWARD_TARGET: &str = "port_forward.target";
    /// "Sortie de kubectl": the caption of the stderr of a failed forward.
    pub const PORT_FORWARD_OUTPUT: &str = "port_forward.output";
    /// "Nouvelle tentative automatique, …": what the app does while a forward reconnects
    /// (L8: `GIVE_UP_MS` of the host).
    pub const PORT_FORWARD_RETRYING: &str = "port_forward.retrying";
    /// "Nouvelles tentatives pendant {duration}, sans succès": under the reason of a
    /// forward that failed after them.
    pub const PORT_FORWARD_RETRIED: &str = "port_forward.retried";
    /// "{count} redirections se reconnectent" (counted): the tooltip of the number of the
    /// sidebar entry.
    pub const PORT_FORWARD_RECONNECTING: &str = "port_forward.reconnecting";
    /// "{state} : {url} vers {kind} {name}, port {port}": the label of a row of the page
    /// of the port-forwards.
    pub const PORT_FORWARD_ROW_LABEL: &str = "port_forward.row_label";
    /// "{count} redirections de port de {context} arrêtées" (counted): the toast of a
    /// context switch that stopped running forwards.
    pub const PORT_FORWARD_STOPPED_ON_SWITCH: &str = "port_forward.stopped_on_switch";
    /// "Ports": the title of the section of the declared ports of a Service, a
    /// Deployment or a StatefulSet.
    pub const PORT_FORWARD_PORTS: &str = "port_forward.ports";
    /// "Rediriger…": the button of one declared TCP port (the dialog with that port).
    pub const PORT_FORWARD_FORWARD: &str = "port_forward.forward";
    /// "Rediriger le port {port}…": the accessible name of that button.
    pub const PORT_FORWARD_FORWARD_PORT: &str = "port_forward.forward_port";
    /// "Arrêter la redirection du port {port}": the accessible name of the "Arrêter"
    /// button of a port whose forward runs.
    pub const PORT_FORWARD_STOP_PORT: &str = "port_forward.stop_port";
    /// "Utilisées récemment": those used before in this context, under the rows of the
    /// page of the port-forwards.
    pub const PORT_FORWARD_RECENT: &str = "port_forward.recent";
    /// "Démarrer…" of one of them: it opens the dialog.
    pub const PORT_FORWARD_START_SAVED: &str = "port_forward.start_saved";
    /// "Épingler".
    pub const PORT_FORWARD_PIN: &str = "port_forward.pin";
    /// "Désépingler".
    pub const PORT_FORWARD_UNPIN: &str = "port_forward.unpin";
    /// "{max} redirections épinglées au plus": why "Épingler" is dimmed.
    pub const PORT_FORWARD_PIN_LIMIT: &str = "port_forward.pin_limit";
    /// "n'existe plus": the object of one of them was not found.
    pub const PORT_FORWARD_GONE: &str = "port_forward.gone";
    // ---- the cluster assistant (chatbot-spec.md, section 9) ----
    /// "Assistant": the panel title, the entry of the sidebar foot, the palette row and
    /// the sheet line.
    pub const ASSISTANT_TITLE: &str = "assistant.title";
    /// "Poser une question sur ce contexte": the secondary text of the palette row.
    pub const ASSISTANT_PALETTE_HINT: &str = "assistant.palette_hint";
    /// "Réglages de l'assistant…": the gear of the panel, the palette row, the foot menu row.
    pub const ASSISTANT_SETTINGS_ACTION: &str = "assistant.settings_action";
    /// "Nouvelle conversation": the button of the panel header.
    pub const ASSISTANT_NEW_CONVERSATION: &str = "assistant.new_conversation";
    /// "Envoyé à {url} : …": the one sentence of where the data goes, always under the header.
    pub const ASSISTANT_DATA_NOTICE: &str = "assistant.data_notice";
    /// "L'assistant ne fait que lire et proposer. …": the empty state.
    pub const ASSISTANT_READ_ONLY_NOTE: &str = "assistant.read_only_note";
    /// "Une question sur {context} ?": the title of the empty state.
    pub const ASSISTANT_EMPTY_TITLE: &str = "assistant.empty_title";
    /// "Pourquoi {name} est-il en échec ?": a chip of the empty state (the object looked at).
    pub const ASSISTANT_SUGGEST_FOCUS: &str = "assistant.suggest_focus";
    /// "Pourquoi des pods sont-ils en échec ?": a chip of the empty state.
    pub const ASSISTANT_SUGGEST_FAILING: &str = "assistant.suggest_failing";
    /// "Résume les problèmes ouverts": a chip of the empty state.
    pub const ASSISTANT_SUGGEST_ISSUES: &str = "assistant.suggest_issues";
    /// "Que disent les événements d'avertissement récents ?": a chip of the empty state.
    pub const ASSISTANT_SUGGEST_EVENTS: &str = "assistant.suggest_events";
    /// "Posez une question…": the placeholder and the label of the composer.
    pub const ASSISTANT_PLACEHOLDER: &str = "assistant.placeholder";
    /// "Entrée pour envoyer · Maj+Entrée pour une nouvelle ligne": under the composer.
    pub const ASSISTANT_COMPOSER_HINT: &str = "assistant.composer_hint";
    /// "Envoyer".
    pub const ASSISTANT_SEND: &str = "assistant.send";
    /// "Arrêter": stops the question running.
    pub const ASSISTANT_STOP: &str = "assistant.stop";
    /// "En cours…": next to Stop.
    pub const ASSISTANT_WORKING: &str = "assistant.working";
    /// "Arrêt en cours…": next to Stop once pressed.
    pub const ASSISTANT_STOPPING: &str = "assistant.stopping";
    /// "Ouvrez un contexte pour poser des questions.".
    pub const ASSISTANT_NO_CONTEXT: &str = "assistant.no_context";
    /// "L'assistant est désactivé": not set up.
    pub const ASSISTANT_OFF_TITLE: &str = "assistant.off_title";
    /// What the assistant sends, before it is set up.
    pub const ASSISTANT_OFF_BODY: &str = "assistant.off_body";
    /// "Configurer…": opens the settings dialog.
    pub const ASSISTANT_SET_UP: &str = "assistant.set_up";
    /// "Conversation effacée : le contexte est maintenant {context}.".
    pub const ASSISTANT_CLEARED_ON_SWITCH: &str = "assistant.cleared_on_switch";
    /// "{count} valeurs masquées avant l'envoi" (counted): under a question.
    pub const ASSISTANT_HIDDEN_BEFORE_SEND: &str = "assistant.hidden_before_send";
    /// "{count} valeurs masquées" (counted): after a tool line.
    pub const ASSISTANT_HIDDEN: &str = "assistant.hidden";
    /// "Lu : liste des {kind} dans {scope}": a tool line.
    pub const ASSISTANT_TOOL_LIST: &str = "assistant.tool.list";
    /// "tous les namespaces": the `{scope}` of a list or warning-events read without a
    /// namespace (lowercase, inside the sentence).
    pub const ASSISTANT_TOOL_EVERY_NAMESPACE: &str = "assistant.tool.every_namespace";
    /// "Lu : {kind} {name}": a tool line.
    pub const ASSISTANT_TOOL_OBJECT: &str = "assistant.tool.object";
    /// "Lu : événements de {kind} {name}": a tool line.
    pub const ASSISTANT_TOOL_OBJECT_EVENTS: &str = "assistant.tool.object_events";
    /// "Lu : événements d'avertissement dans {scope}": a tool line.
    pub const ASSISTANT_TOOL_SCOPE_EVENTS: &str = "assistant.tool.scope_events";
    /// "Lu : {count} dernières lignes de log de {name} ({container})": a tool line.
    pub const ASSISTANT_TOOL_LOGS: &str = "assistant.tool.logs";
    /// The log line of a tool that read the run before the last restart.
    pub const ASSISTANT_TOOL_LOGS_PREVIOUS: &str = "assistant.tool.logs_previous";
    /// "Lu : chaîne « Pourquoi ? » de {kind} {name}": a tool line.
    pub const ASSISTANT_TOOL_WHY: &str = "assistant.tool.why";
    /// "Lu : problèmes ouverts": a tool line.
    pub const ASSISTANT_TOOL_ISSUES: &str = "assistant.tool.issues";
    /// "Proposé : supprimer {kind} {name}": the title of a delete card.
    pub const ASSISTANT_CARD_DELETE_TITLE: &str = "assistant.card.delete_title";
    /// "Proposé : redirection de port vers {kind} {name}, port {port}": a port-forward card.
    pub const ASSISTANT_CARD_FORWARD_TITLE: &str = "assistant.card.forward_title";
    /// "Raison donnée par l'assistant : {reason}": the reason line of a card.
    pub const ASSISTANT_CARD_REASON: &str = "assistant.card.reason";
    /// Under a delete card: nothing was done; the button opens the confirmation popup,
    /// where the user checks the object and presses "Supprimer".
    pub const ASSISTANT_CARD_DELETE_NOTE: &str = "assistant.card.delete_note";
    /// Under a port-forward card: nothing was started; the button opens the usual dialog.
    pub const ASSISTANT_CARD_FORWARD_NOTE: &str = "assistant.card.forward_note";
    /// "Arrêté.": a question stopped.
    pub const ASSISTANT_END_STOPPED: &str = "assistant.end.stopped";
    /// "La réponse a été coupée.".
    pub const ASSISTANT_END_CUT: &str = "assistant.end.cut";
    /// "Arrêté après {count} étapes de lecture : …": the model kept asking for tools.
    pub const ASSISTANT_END_TOO_MANY_STEPS: &str = "assistant.end.too_many_steps";
    /// "Réglages de l'assistant": the dialog title.
    pub const ASSISTANT_SETTINGS_TITLE: &str = "assistant.settings.title";
    /// The first line of the settings dialog.
    pub const ASSISTANT_SETTINGS_INTRO: &str = "assistant.settings.intro";
    /// "URL de base": a field label.
    pub const ASSISTANT_SETTINGS_URL: &str = "assistant.settings.url";
    /// The helper of the URL field.
    pub const ASSISTANT_SETTINGS_URL_HINT: &str = "assistant.settings.url_hint";
    /// A URL the checks refuse.
    pub const ASSISTANT_SETTINGS_URL_INVALID: &str = "assistant.settings.url_invalid";
    /// "Modèle": a field label.
    pub const ASSISTANT_SETTINGS_MODEL: &str = "assistant.settings.model";
    /// The helper of the model field.
    pub const ASSISTANT_SETTINGS_MODEL_HINT: &str = "assistant.settings.model_hint";
    /// A model name the checks refuse.
    pub const ASSISTANT_SETTINGS_MODEL_INVALID: &str = "assistant.settings.model_invalid";
    /// "Clé d'API": a field label.
    pub const ASSISTANT_SETTINGS_KEY: &str = "assistant.settings.key";
    /// "Enregistrée dans le trousseau": a key is saved (never shown).
    pub const ASSISTANT_SETTINGS_KEY_SAVED: &str = "assistant.settings.key_saved";
    /// The helper of the key field.
    pub const ASSISTANT_SETTINGS_KEY_WHERE: &str = "assistant.settings.key_where";
    /// A key the checks refuse.
    pub const ASSISTANT_SETTINGS_KEY_INVALID: &str = "assistant.settings.key_invalid";
    /// No key saved and none typed.
    pub const ASSISTANT_SETTINGS_KEY_NEEDED: &str = "assistant.settings.key_needed";
    /// The Keychain refused to save.
    pub const ASSISTANT_SETTINGS_KEYCHAIN_FAILED: &str = "assistant.settings.keychain_failed";
    /// [`ASSISTANT_SETTINGS_KEY_SAVED`] on Windows (the Credential Manager).
    pub const ASSISTANT_SETTINGS_KEY_SAVED_WINDOWS: &str = "assistant.settings.key_saved_windows";
    /// [`ASSISTANT_SETTINGS_KEY_SAVED`] on Linux (the keyring of the desktop).
    pub const ASSISTANT_SETTINGS_KEY_SAVED_LINUX: &str = "assistant.settings.key_saved_linux";
    /// "Gardée en mémoire jusqu'à la fermeture de Kubetaro": a key that is not saved.
    pub const ASSISTANT_SETTINGS_KEY_SAVED_MEMORY: &str = "assistant.settings.key_saved_memory";
    /// [`ASSISTANT_SETTINGS_KEY_WHERE`] on Windows.
    pub const ASSISTANT_SETTINGS_KEY_WHERE_WINDOWS: &str = "assistant.settings.key_where_windows";
    /// [`ASSISTANT_SETTINGS_KEY_WHERE`] on Linux.
    pub const ASSISTANT_SETTINGS_KEY_WHERE_LINUX: &str = "assistant.settings.key_where_linux";
    /// Under a key kept in memory: nothing is written, the next launch asks again.
    pub const ASSISTANT_SETTINGS_KEY_WHERE_MEMORY: &str = "assistant.settings.key_where_memory";
    /// The Credential Manager refused.
    pub const ASSISTANT_SETTINGS_STORE_FAILED_WINDOWS: &str =
        "assistant.settings.store_failed_windows";
    /// The keyring refused, or stayed locked.
    pub const ASSISTANT_SETTINGS_STORE_FAILED_LINUX: &str = "assistant.settings.store_failed_linux";
    /// The system has no safe place for the key (no keyring answers on Linux).
    pub const ASSISTANT_SETTINGS_NO_STORE: &str = "assistant.settings.no_store";
    /// After a store that failed: the key can stay in memory instead.
    pub const ASSISTANT_SETTINGS_MEMORY_OFFER: &str = "assistant.settings.memory_offer";
    /// "Garder jusqu'à la fermeture": keeps the typed key in memory.
    pub const ASSISTANT_SETTINGS_KEEP_IN_MEMORY: &str = "assistant.settings.keep_in_memory";
    /// "Remplacer": type a new key.
    pub const ASSISTANT_SETTINGS_REPLACE: &str = "assistant.settings.replace";
    /// "Oublier": forget the saved key.
    pub const ASSISTANT_SETTINGS_FORGET: &str = "assistant.settings.forget";
    /// "Ce qui est envoyé".
    pub const ASSISTANT_SETTINGS_SENT_TITLE: &str = "assistant.settings.sent_title";
    /// What the assistant sends, in the dialog.
    pub const ASSISTANT_SETTINGS_SENT_BODY: &str = "assistant.settings.sent_body";
    /// "Enregistrer".
    pub const ASSISTANT_SETTINGS_SAVE: &str = "assistant.settings.save";
    /// "Enregistrer et tester".
    pub const ASSISTANT_SETTINGS_SAVE_TEST: &str = "assistant.settings.save_test";
    /// "Test en cours…".
    pub const ASSISTANT_SETTINGS_TESTING: &str = "assistant.settings.testing";
    /// The test request was answered.
    pub const ASSISTANT_SETTINGS_TEST_OK: &str = "assistant.settings.test_ok";
    /// "Ouvrez un contexte pour tester.": Save and test without a context.
    pub const ASSISTANT_SETTINGS_TEST_NEEDS_CONTEXT: &str = "assistant.settings.test_needs_context";
    /// "Afficher les valeurs": the button of the key list of a Secret (one read of the
    /// Secret, no confirmation).
    pub const SECRET_VALUES_SHOW: &str = "secret_values.show";
    /// "Lecture des valeurs…": the button while the Secret is read.
    pub const SECRET_VALUES_LOADING: &str = "secret_values.loading";
    /// "Masquer": hides the values shown.
    pub const SECRET_VALUES_HIDE: &str = "secret_values.hide";
    /// "base64": the tag of a value that is not UTF-8 text.
    pub const SECRET_VALUES_BASE64: &str = "secret_values.base64";
    /// "base64 : la valeur n'est pas du texte UTF-8".
    pub const SECRET_VALUES_BASE64_NOTE: &str = "secret_values.base64_note";
    /// "Copié · le presse-papiers sera vidé dans 30 s".
    pub const SECRET_VALUES_COPIED: &str = "secret_values.copied";
    /// "Copié · pensez à vider le presse-papiers": the OS does not let the app clear it.
    pub const SECRET_VALUES_COPIED_NO_CLEAR: &str = "secret_values.copied_no_clear";
    /// "Ce Secret ne contient aucune valeur": a Secret read with an empty `data`.
    pub const SECRET_VALUES_EMPTY: &str = "secret_values.empty";
    /// "Le Secret a changé : valeurs masquées": the values went with a new version (or
    /// a delete) of the Secret.
    pub const SECRET_VALUES_CHANGED: &str = "secret_values.changed";
    /// "Shell": the exec action (`s`).
    pub const EXEC_ACTION: &str = "exec.action";
    /// "Shell ouvert dans {terminal}".
    pub const EXEC_LAUNCHED: &str = "exec.launched";
    /// "Commande copiée : collez-la dans un terminal".
    pub const EXEC_COPIED: &str = "exec.copied";
    /// "Copiez la commande et lancez-la dans un terminal".
    pub const EXEC_COPY_MANUAL: &str = "exec.copy_manual";
    /// "Shell dans {namespace}/{pod} ({container}) · contexte {context}": the first line
    /// the exec script prints.
    pub const EXEC_SCRIPT_HEADER: &str = "exec.script.header";
    /// "pas de shell dans ce conteneur ? essayez {command}": printed by the exec script
    /// on exit 126 or 127, or "executable file not found".
    pub const EXEC_SCRIPT_NO_SHELL: &str = "exec.script.no_shell";
    /// "Appuyez sur Entrée pour fermer".
    pub const EXEC_SCRIPT_PRESS_ENTER: &str = "exec.script.press_enter";
    /// "Drainage du Node {node} · contexte {context}": the first line of the drain
    /// script.
    pub const DRAIN_SCRIPT_HEADER: &str = "drain.script.header";

    // ---- words and formats the catalog uses itself ----
    /// "propriétaires": the plural of the owners of a sibling group ("3 propriétaires").
    pub const CHAIN_KIND_PLURAL_OWNER: &str = "chain.kind_plural.owner";
    /// "objets": the plural of the objects of another kind in a sibling group.
    pub const CHAIN_KIND_PLURAL_RESOURCE: &str = "chain.kind_plural.resource";
    /// "{value} %": a share in percent, `{value}` with the decimal separator of the
    /// locale ([`crate::Catalog::percent`]).
    pub const FORMAT_PERCENT: &str = "format.percent";
    // ---- command palette (⌘K) ----
    /// "Rechercher des objets, des écrans et des actions…": the placeholder of the
    /// palette field.
    pub const PALETTE_PLACEHOLDER: &str = "palette.placeholder";
    /// "Filtrer les namespaces…": the placeholder of the palette in namespace mode.
    pub const PALETTE_NAMESPACE_PLACEHOLDER: &str = "palette.namespace_placeholder";
    /// "Ressources": the group of the objects found.
    pub const PALETTE_GROUP_RESOURCES: &str = "palette.group.resources";
    /// "Actions sur {name}": the group of the actions of the highlighted object.
    pub const PALETTE_GROUP_ACTIONS_ON: &str = "palette.group.actions_on";
    /// "Aller à": the group of the screens.
    pub const PALETTE_GROUP_GO_TO: &str = "palette.group.go_to";
    /// "Actions": the group of the actions of the app.
    pub const PALETTE_GROUP_ACTIONS: &str = "palette.group.actions";
    /// "Namespace de {list}": the group of the namespace mode (`{list}` the title of
    /// the list).
    pub const PALETTE_GROUP_NAMESPACES: &str = "palette.group.namespaces";
    /// "Pas de filtre de namespace sur cet écran": the namespace mode where the screen
    /// has no namespace token.
    pub const PALETTE_NO_NAMESPACE: &str = "palette.no_namespace";
    /// "Rien ne correspond à « {query} »".
    pub const PALETTE_NO_RESULT: &str = "palette.no_result";
    /// "Lecture de ce que l'app a en mémoire…": the index is not there yet.
    pub const PALETTE_INDEXING: &str = "palette.indexing";
    /// "Ouvrir": the first action of an object (its detail).
    pub const PALETTE_ACTION_OPEN: &str = "palette.action.open";
    /// "Pourquoi ça échoue ?": the chain (or the "Pourquoi ?" panel) of an object.
    pub const PALETTE_ACTION_WHY: &str = "palette.action.why";
    /// "Afficher les valeurs": opens the detail of a Secret and reads its values (no
    /// confirmation; the same read as the button of its key list).
    pub const PALETTE_ACTION_SHOW_VALUES: &str = "palette.action.show_values";
    /// "Copier la chaîne en Markdown".
    pub const PALETTE_ACTION_COPY_CHAIN: &str = "palette.action.copy_chain";
    /// "protégée · demande une confirmation": the note of a protected action (exec,
    /// delete).
    pub const PALETTE_PROTECTED: &str = "palette.protected";
    /// "{count} en échec" (counted): the failing objects of a screen.
    pub const PALETTE_FAILING: &str = "palette.failing";
    /// "{count} dans le kubeconfig" (counted): the contexts of "Changer de contexte…".
    pub const PALETTE_CONTEXTS: &str = "palette.contexts";
    /// "Changer de contexte…".
    pub const PALETTE_SWITCH_CONTEXT: &str = "palette.switch_context";
    /// "Changer de namespace…".
    pub const PALETTE_SWITCH_NAMESPACE: &str = "palette.switch_namespace";
    /// "Langue…": opens the language menu of the sidebar foot.
    pub const PALETTE_LANGUAGE: &str = "palette.language";
    /// "Mode automatique (comme le système)": light or dark, as the system (O7).
    pub const PALETTE_LIGHT_AUTO: &str = "palette.light_auto";
    /// "Actuel": beside the mode in force.
    pub const PALETTE_LIGHT_CURRENT: &str = "palette.light_current";
    /// "Mode clair".
    pub const PALETTE_LIGHT_DAY: &str = "palette.light_day";
    /// "Mode sombre".
    pub const PALETTE_LIGHT_NIGHT: &str = "palette.light_night";
    /// "actions": the footer hint after ⇥.
    pub const PALETTE_HINT_ACTIONS: &str = "palette.hint.actions";
    /// "voir dans la liste": the footer hint after ⌘↵ (the row selected in its list).
    pub const PALETTE_HINT_SHOW_IN_LIST: &str = "palette.hint.show_in_list";
    /// "Tous les raccourcis": the footer link to the shortcuts sheet.
    pub const PALETTE_ALL_SHORTCUTS: &str = "palette.all_shortcuts";

    // ---- shortcuts sheet (?) ----
    /// "Raccourcis clavier": the title of the sheet, and its action in the palette.
    pub const SHORTCUTS_TITLE: &str = "shortcuts.title";
    /// "fermer": before the Échap keycap of the sheet.
    pub const SHORTCUTS_CLOSE: &str = "shortcuts.close";
    /// "Partout": a group of the sheet.
    pub const SHORTCUTS_ANYWHERE: &str = "shortcuts.anywhere";
    /// "Listes".
    pub const SHORTCUTS_LISTS: &str = "shortcuts.lists";
    /// "Pourquoi".
    pub const SHORTCUTS_WHY: &str = "shortcuts.why";
    /// "Sur les Pods et External Secrets, et dans le détail d'une Application ou d'un
    /// Certificate": where the keys of the "Pourquoi" group work (the generic lists have
    /// no chain).
    pub const SHORTCUTS_WHY_WHERE: &str = "shortcuts.why_where";
    /// "Objet".
    pub const SHORTCUTS_OBJECT: &str = "shortcuts.object";
    /// "Rechercher ou lancer".
    pub const SHORTCUTS_SEARCH: &str = "shortcuts.search";
    /// "Changer de contexte".
    pub const SHORTCUTS_SWITCH_CONTEXT: &str = "shortcuts.switch_context";
    /// "Changer de namespace".
    pub const SHORTCUTS_SWITCH_NAMESPACE: &str = "shortcuts.switch_namespace";
    /// "Aller à {screen}".
    pub const SHORTCUTS_GO_TO: &str = "shortcuts.go_to";
    /// "Retour".
    pub const SHORTCUTS_BACK: &str = "shortcuts.back";
    /// "Zone suivante / précédente".
    pub const SHORTCUTS_REGIONS: &str = "shortcuts.regions";
    /// "Cette fiche".
    pub const SHORTCUTS_SHEET: &str = "shortcuts.sheet";
    /// "Se déplacer".
    pub const SHORTCUTS_MOVE: &str = "shortcuts.move";
    /// "Ouvrir en pleine page".
    pub const SHORTCUTS_OPEN: &str = "shortcuts.open";
    /// "Filtrer".
    pub const SHORTCUTS_FILTER: &str = "shortcuts.filter";
    /// "Retrier une liste figée".
    pub const SHORTCUTS_RESORT: &str = "shortcuts.resort";
    /// "Afficher la chaîne".
    pub const SHORTCUTS_SHOW_CHAIN: &str = "shortcuts.show_chain";
    /// "Copier la chaîne".
    pub const SHORTCUTS_COPY_CHAIN: &str = "shortcuts.copy_chain";
    /// "une fois affichée": the tag of a key that works with the focus in a chain (the
    /// chain panel, the Why tab), not in the list.
    pub const SHORTCUTS_IN_CHAIN: &str = "shortcuts.in_chain";
    /// "quand il échoue": the tag of the Why tab key, which works only while the object
    /// fails (the tab shows only then).
    pub const SHORTCUTS_WHEN_FAILING: &str = "shortcuts.when_failing";
    /// "Onglet précédent / suivant".
    pub const SHORTCUTS_TABS: &str = "shortcuts.tabs";
    /// "protégé": the tag of a protected action in the sheet (exec, delete): it asks for
    /// a confirmation in a popup.
    pub const SHORTCUTS_PROTECTED: &str = "shortcuts.protected";
    /// "Rechercher, suivant, précédent".
    pub const SHORTCUTS_SEARCH_LOGS: &str = "shortcuts.search_logs";
    /// "Suivre la fin".
    pub const SHORTCUTS_FOLLOW: &str = "shortcuts.follow";
    /// "puis": between the two keys of a sequence (G puis P).
    pub const SHORTCUTS_THEN: &str = "shortcuts.then";
    /// "ou": between two sets of keys.
    pub const SHORTCUTS_OR: &str = "shortcuts.or";
    /// The note on the protected actions under the sheet: they ask for a confirmation,
    /// and Enter alone never confirms.
    pub const SHORTCUTS_NOTE: &str = "shortcuts.note";
}

/// The text of a key in `locale` (a key of [`keys`], of the other `keys` modules, or
/// built by `kd_api::catalog`), else its English text; `None` when the key is unknown.
/// The text is the raw template: [`crate::Catalog::text`] applies the typography of the
/// locale.
pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    crate::tables::text(locale, key)
}

/// Every key of [`keys`] (for the coverage tests of the UI and of this crate).
pub const ALL_KEYS: &[&str] = &[
    keys::HEADER_STATE_OF,
    keys::HEADER_RESYNC,
    keys::STATUS_WATCHED,
    keys::STATUS_STALE_WATCHES,
    keys::DIAGNOSTIC_TITLE,
    keys::DIAGNOSTIC_NOTE,
    keys::DIAGNOSTIC_COPY,
    keys::DIAGNOSTIC_CLOSE,
    keys::STATUS_PROTECTED,
    keys::STATUS_UNDECODED,
    keys::STATUS_LIVE,
    keys::MAINBAR_PROTECTED,
    keys::NAV_PODS,
    keys::NAV_EXTERNAL_SECRETS,
    keys::SIDEBAR_SEARCH,
    keys::SIDEBAR_CONNECTED,
    keys::SIDEBAR_FAILING,
    keys::SIDEBAR_KINDS_UNREAD,
    keys::SIDEBAR_LANGUAGE,
    keys::SIDEBAR_MORE,
    keys::SIDEBAR_DIAGNOSTIC,
    keys::SIDEBAR_NO_CONTEXT,
    keys::SIDEBAR_NOT_CONNECTED,
    keys::TABLE_FILTER_PLACEHOLDER,
    keys::TABLE_POD_COUNT,
    keys::TABLE_EXTERNAL_SECRET_COUNT,
    keys::TABLE_EMPTY_NAMESPACE,
    keys::TABLE_EMPTY_NAMESPACES,
    keys::TABLE_PENDING_UPDATES,
    keys::TABLE_ROW_DELETED,
    keys::TABLE_NEVER,
    keys::TABLE_CELL_EMPTY,
    keys::TABLE_CELL_IN,
    keys::TABLE_LOADING,
    keys::TABLE_SORT_DEFAULT,
    keys::TABLE_SORT_DEFAULT_SHORT,
    keys::TABLE_SORT_BY,
    keys::EMPTY_FILTER_CLEAR,
    keys::EMPTY_FILTER_NO_RESULT,
    keys::EMPTY_FILTER_WHERE,
    keys::EMPTY_NO_EXTERNAL_SECRETS,
    keys::EMPTY_NO_PODS,
    keys::EMPTY_LIMITED_VIEW,
    keys::LOADING_PROGRESS,
    keys::LOADING_PROGRESS_UNKNOWN_TOTAL,
    keys::CHART_LEGEND_FAILURE_WINDOW,
    keys::HISTORY_COLUMN,
    keys::HISTORY_SYNCS,
    keys::HISTORY_NO_SYNC,
    keys::HISTORY_FAILING,
    keys::HISTORY_COVERED,
    keys::HISTORY_CLOSED,
    keys::HISTORY_BEFORE,
    keys::HISTORY_SUMMARY,
    keys::HISTORY_SUMMARY_FAILING,
    keys::CHAIN_TITLE_POD,
    keys::CHAIN_TITLE_EXTERNAL_SECRET,
    keys::CHAIN_TITLE_POD_READY_WARNING,
    keys::CHAIN_GROUP_HIDDEN,
    keys::CHAIN_EMPTY,
    keys::CHAIN_COMPUTING,
    keys::CHAIN_START_DELETED,
    keys::CHAIN_START_NOT_FOUND,
    keys::CHAIN_ROOT_CAUSE,
    keys::CHAIN_PROBABLE_LEAD,
    keys::CHAIN_STARTING_POINT,
    keys::CHAIN_OTHER_LEADS,
    keys::CHAIN_BASED_ON,
    keys::CHAIN_LIVE_AT,
    keys::CHAIN_STATE_AT,
    keys::CHAIN_CONCLUSION_UPDATED,
    keys::CHAIN_FAILING_SINCE,
    keys::CHAIN_LAST_SUCCESS,
    keys::CHAIN_OPTIONAL,
    keys::CHAIN_CONTAINER,
    keys::CHAIN_FIXES,
    keys::CHAIN_COPY_CONTEXT,
    keys::ACTION_OPEN,
    keys::ACTION_OPEN_KIND,
    keys::ACTION_OPEN_KIND_ELIDED,
    keys::ACTION_COPY_CHAIN,
    keys::ACTION_COPY_JSON,
    keys::ACTION_REORDER,
    keys::ACTION_RETRY,
    keys::ACTION_CANCEL,
    keys::ACTION_CLOSE,
    keys::ACTION_CHOOSE_FILE,
    keys::CONTEXT_TITLE,
    keys::CONTEXT_HEADING,
    keys::CONTEXT_SEARCH_PLACEHOLDER,
    keys::CONTEXT_FROM_FILE,
    keys::CONTEXT_FROM_FILES,
    keys::CONTEXT_FILE_COUNT,
    keys::CONTEXT_NOTHING_CONTACTED,
    keys::CONTEXT_OPEN_NOW,
    keys::CONTEXT_GROUP_RECENT,
    keys::CONTEXT_GROUP_OTHERS,
    keys::CONTEXT_CURRENT,
    keys::CONTEXT_OPEN_CHIP,
    keys::CONTEXT_LOOK_ALIKE,
    keys::CONTEXT_LOOK_ALIKE_TIP,
    keys::CONTEXT_OPENED_TODAY,
    keys::CONTEXT_OPENED_YESTERDAY,
    keys::CONTEXT_OPENED_DAYS_AGO,
    keys::CONTEXT_NEVER_OPENED,
    keys::CONTEXT_OPEN_FILE,
    keys::CONTEXT_NO_KUBECONFIG,
    keys::CONTEXT_NO_MATCH,
    keys::CONTEXT_NONE,
    keys::CONTEXT_FILES_HEADING,
    keys::CONTEXT_FILE_CONTEXTS,
    keys::CONTEXT_FILE_NO_NEW,
    keys::CONTEXT_FILE_ALREADY_READ,
    keys::CONTEXT_FILE_MISSING,
    keys::CONTEXT_FILE_UNREADABLE,
    keys::CONTEXT_FILE_NOT_READ,
    keys::CONTEXT_FILE_FORGET,
    keys::CONTEXT_FILE_FORGET_LABEL,
    keys::CONTEXT_FILE_IN_USE,
    keys::CONTEXT_SWITCH_TITLE,
    keys::CONTEXT_SWITCH_BODY,
    keys::CONTEXT_SWITCH_CONFIRM,
    keys::CONTEXT_SWITCH_CANCEL,
    keys::AUTH_KIND_EXEC,
    keys::AUTH_KIND_TOKEN,
    keys::AUTH_KIND_CLIENT_CERTIFICATE,
    keys::AUTH_KIND_OIDC,
    keys::AUTH_KIND_ANONYMOUS,
    keys::AUTH_KIND_UNSUPPORTED,
    keys::HOST_ERROR_ENGINE_FAILED,
    keys::HOST_ERROR_SPAWN_FAILED,
    keys::HOST_ERROR_ENGINE_PANICKED,
    keys::HOST_ERROR_STOPPED,
    keys::TOAST_COPIED,
    keys::HINT_NAVIGATE,
    keys::HINT_OPEN,
    keys::HINT_FORGET,
    keys::HINT_WHY,
    keys::KEY_ESCAPE,
    keys::APPROVAL_TITLE,
    keys::APPROVAL_BODY,
    keys::APPROVAL_PROGRAM,
    keys::APPROVAL_KUBECONFIG,
    keys::APPROVAL_NOTE,
    keys::APPROVAL_APPROVE,
    keys::APPROVAL_REJECT,
    keys::RELOGIN_COMMAND,
    keys::ACTION_COPY_COMMAND,
    keys::ACTION_RUN_IN_TERMINAL,
    keys::LOGIN_OPENED,
    keys::LOGIN_SCRIPT_HEADER,
    keys::LOGIN_SCRIPT_RETRY,
    keys::ACTION_ADD_FOLDER,
    keys::CONNECTION_PLUGIN_REJECTED,
    keys::CONNECTION_DEVICE_CODE,
    keys::CONNECTION_OPEN_URL,
    keys::CONNECTION_PLUGIN_OUTPUT,
    keys::CONNECTION_INSTALL_HINT,
    keys::ACCESS_ASK_ADMIN,
    keys::ACCESS_CHOOSE_NAMESPACES,
    keys::ACTION_DELETE_CACHE,
    keys::DETAIL_TITLE,
    keys::DETAIL_NOT_FOUND,
    keys::DETAIL_DELETED,
    keys::DETAIL_DELETING,
    keys::DETAIL_LABELS,
    keys::DETAIL_ANNOTATIONS,
    keys::DETAIL_CONDITIONS,
    keys::DETAIL_NO_CONDITIONS,
    keys::DETAIL_CONTAINERS,
    keys::DETAIL_PHASE,
    keys::DETAIL_NODE,
    keys::DETAIL_NOT_SCHEDULED,
    keys::DETAIL_RESTARTS,
    keys::DETAIL_LAST_TERMINATED,
    keys::DETAIL_LAST_TERMINATED_UNDATED,
    keys::DETAIL_STORE,
    keys::DETAIL_NO_MAIN_STORE,
    keys::DETAIL_TARGET_SECRET,
    keys::DETAIL_REFRESH_INTERVAL,
    keys::DETAIL_REFRESH_EVERY,
    keys::DETAIL_NO_PERIODIC_REFRESH,
    keys::DETAIL_LAST_SYNC,
    keys::DETAIL_DATA_KEYS,
    keys::DETAIL_DATA_FROM,
    keys::DETAIL_TEMPLATE,
    keys::DETAIL_PROVIDER,
    keys::DETAIL_KEYS,
    keys::DETAIL_KEYS_UNKNOWN,
    keys::DETAIL_KEYS_NONE,
    keys::DETAIL_NO_EVENTS,
    keys::DETAIL_NO_WARNINGS,
    keys::DETAIL_EVENT_COUNT,
    keys::YAML_LOADING,
    keys::YAML_VALUES_FORBIDDEN,
    keys::YAML_READ_ONLY,
    keys::LOGS_CONTAINER,
    keys::LOGS_PREVIOUS,
    keys::LOGS_FOLLOW,
    keys::LOGS_RESUME,
    keys::LOGS_PAUSE,
    keys::LOGS_SEARCH,
    keys::LOGS_SEARCH_MATCHES,
    keys::LOGS_SEARCH_NO_MATCH,
    keys::LOGS_TIMESTAMPS,
    keys::LOGS_SEARCH_PREVIOUS,
    keys::LOGS_SEARCH_NEXT,
    keys::ACTION_COPY,
    keys::LOGS_EMPTY,
    keys::LOGS_DROPPED,
    keys::LOGS_TRUNCATED,
    keys::CONFIRM_TITLE,
    keys::CONFIRM_CONTEXT,
    keys::CONFIRM_NAMESPACE,
    keys::CONFIRM_OBJECT,
    keys::CONFIRM_ACTION,
    keys::CONFIRM_IDENTITY,
    keys::CONFIRM_DELETE_OBJECT,
    keys::CONFIRM_DELETE_SUBMIT,
    keys::CONFIRM_EXEC_SUBMIT,
    keys::CONFIRM_EDIT_SUBMIT,
    keys::CONFIRM_UID,
    keys::DELETE_ACTION,
    keys::DELETE_CONSEQUENCE_NAMESPACE,
    keys::DELETE_CONSEQUENCE_DEFINITION,
    keys::DELETE_CONSEQUENCE_RECREATED,
    keys::DELETE_CONSEQUENCE_DEPENDENTS_COUNT,
    keys::DELETE_CONSEQUENCE_DEPENDENTS,
    keys::DELETE_CONSEQUENCE_FINAL,
    keys::DELETE_WAITING,
    keys::DELETE_REQUESTED,
    keys::DELETE_SERVER_MESSAGE,
    keys::EDIT_ACTION,
    keys::EDIT_TAG,
    keys::EDIT_CHECK,
    keys::EDIT_CHECKING,
    keys::EDIT_RELOAD,
    keys::EDIT_LEAVE_TITLE,
    keys::EDIT_LEAVE_BODY,
    keys::EDIT_LEAVE_KEEP,
    keys::EDIT_LEAVE_DISCARD,
    keys::CONFIRM_EDIT_OBJECT,
    keys::CONFIRM_RESOURCE_VERSION,
    keys::CONFIRM_CHANGES,
    keys::CONFIRM_MASKED,
    keys::CONFIRM_MORE_CHANGES,
    keys::EDIT_WAITING,
    keys::EDIT_APPLIED,
    keys::SCALE_ACTION,
    keys::RESTART_ACTION,
    keys::SCALE_REPLICAS,
    keys::SCALE_CURRENT,
    keys::SCALE_BOUNDS,
    keys::SCALE_CONTINUE,
    keys::CONFIRM_SCALE_OBJECT,
    keys::CONFIRM_RESTART_OBJECT,
    keys::CONFIRM_SCALE_SUBMIT,
    keys::CONFIRM_RESTART_SUBMIT,
    keys::SCALE_NOTE_AUTOSCALER,
    keys::SCALE_NOTE_ARGO_APP,
    keys::SCALE_NOTE_ARGO,
    keys::RESTART_ROLLOUT,
    keys::SCALE_WAITING,
    keys::RESTART_WAITING,
    keys::SCALE_APPLIED,
    keys::RESTART_APPLIED,
    keys::CORDON_ACTION,
    keys::UNCORDON_ACTION,
    keys::DRAIN_ACTION,
    keys::SUSPEND_ACTION,
    keys::RESUME_ACTION,
    keys::TRIGGER_ACTION,
    keys::CONFIRM_CORDON_OBJECT,
    keys::CONFIRM_UNCORDON_OBJECT,
    keys::CONFIRM_DRAIN_OBJECT,
    keys::CONFIRM_SUSPEND_OBJECT,
    keys::CONFIRM_RESUME_OBJECT,
    keys::CONFIRM_TRIGGER_OBJECT,
    keys::CONFIRM_CORDON_SUBMIT,
    keys::CONFIRM_UNCORDON_SUBMIT,
    keys::CONFIRM_DRAIN_SUBMIT,
    keys::CONFIRM_SUSPEND_SUBMIT,
    keys::CONFIRM_RESUME_SUBMIT,
    keys::CONFIRM_TRIGGER_SUBMIT,
    keys::CONFIRM_JOB,
    keys::CONFIRM_COMMAND,
    keys::CORDON_EFFECT,
    keys::UNCORDON_EFFECT,
    keys::DRAIN_EFFECT,
    keys::SUSPEND_EFFECT,
    keys::RESUME_EFFECT,
    keys::TRIGGER_EFFECT,
    keys::CORDON_WAITING,
    keys::UNCORDON_WAITING,
    keys::SUSPEND_WAITING,
    keys::RESUME_WAITING,
    keys::TRIGGER_WAITING,
    keys::CORDON_APPLIED,
    keys::UNCORDON_APPLIED,
    keys::SUSPEND_APPLIED,
    keys::RESUME_APPLIED,
    keys::TRIGGER_APPLIED,
    keys::DRAIN_LAUNCHED,
    keys::PORT_FORWARD_ACTION,
    keys::PORT_FORWARD_PALETTE_HINT,
    keys::PORT_FORWARD_SECTION,
    keys::PORT_FORWARD_EMPTY,
    keys::PORT_FORWARD_TITLE,
    keys::PORT_FORWARD_OBJECT_LINE,
    keys::PORT_FORWARD_REMOTE_PORT,
    keys::PORT_FORWARD_LOCAL_PORT,
    keys::PORT_FORWARD_DECLARED,
    keys::PORT_FORWARD_NO_DECLARED,
    keys::PORT_FORWARD_LOCAL_HINT,
    keys::PORT_FORWARD_REACH,
    keys::PORT_FORWARD_CALM,
    keys::PORT_FORWARD_START,
    keys::PORT_FORWARD_COPY_URL,
    keys::PORT_FORWARD_OPEN,
    keys::PORT_FORWARD_STOP,
    keys::PORT_FORWARD_RESTART,
    keys::PORT_FORWARD_REMOVE,
    keys::PORT_FORWARD_TARGET,
    keys::PORT_FORWARD_OUTPUT,
    keys::PORT_FORWARD_RETRYING,
    keys::PORT_FORWARD_RETRIED,
    keys::PORT_FORWARD_RECONNECTING,
    keys::PORT_FORWARD_ROW_LABEL,
    keys::PORT_FORWARD_STOPPED_ON_SWITCH,
    keys::PORT_FORWARD_PORTS,
    keys::PORT_FORWARD_FORWARD,
    keys::PORT_FORWARD_FORWARD_PORT,
    keys::PORT_FORWARD_STOP_PORT,
    keys::PORT_FORWARD_RECENT,
    keys::PORT_FORWARD_START_SAVED,
    keys::PORT_FORWARD_PIN,
    keys::PORT_FORWARD_UNPIN,
    keys::PORT_FORWARD_PIN_LIMIT,
    keys::PORT_FORWARD_GONE,
    keys::ASSISTANT_TITLE,
    keys::ASSISTANT_PALETTE_HINT,
    keys::ASSISTANT_SETTINGS_ACTION,
    keys::ASSISTANT_NEW_CONVERSATION,
    keys::ASSISTANT_DATA_NOTICE,
    keys::ASSISTANT_READ_ONLY_NOTE,
    keys::ASSISTANT_EMPTY_TITLE,
    keys::ASSISTANT_SUGGEST_FOCUS,
    keys::ASSISTANT_SUGGEST_FAILING,
    keys::ASSISTANT_SUGGEST_ISSUES,
    keys::ASSISTANT_SUGGEST_EVENTS,
    keys::ASSISTANT_PLACEHOLDER,
    keys::ASSISTANT_COMPOSER_HINT,
    keys::ASSISTANT_SEND,
    keys::ASSISTANT_STOP,
    keys::ASSISTANT_WORKING,
    keys::ASSISTANT_STOPPING,
    keys::ASSISTANT_NO_CONTEXT,
    keys::ASSISTANT_OFF_TITLE,
    keys::ASSISTANT_OFF_BODY,
    keys::ASSISTANT_SET_UP,
    keys::ASSISTANT_CLEARED_ON_SWITCH,
    keys::ASSISTANT_HIDDEN_BEFORE_SEND,
    keys::ASSISTANT_HIDDEN,
    keys::ASSISTANT_TOOL_LIST,
    keys::ASSISTANT_TOOL_EVERY_NAMESPACE,
    keys::ASSISTANT_TOOL_OBJECT,
    keys::ASSISTANT_TOOL_OBJECT_EVENTS,
    keys::ASSISTANT_TOOL_SCOPE_EVENTS,
    keys::ASSISTANT_TOOL_LOGS,
    keys::ASSISTANT_TOOL_LOGS_PREVIOUS,
    keys::ASSISTANT_TOOL_WHY,
    keys::ASSISTANT_TOOL_ISSUES,
    keys::ASSISTANT_CARD_DELETE_TITLE,
    keys::ASSISTANT_CARD_FORWARD_TITLE,
    keys::ASSISTANT_CARD_REASON,
    keys::ASSISTANT_CARD_DELETE_NOTE,
    keys::ASSISTANT_CARD_FORWARD_NOTE,
    keys::ASSISTANT_END_STOPPED,
    keys::ASSISTANT_END_CUT,
    keys::ASSISTANT_END_TOO_MANY_STEPS,
    keys::ASSISTANT_SETTINGS_TITLE,
    keys::ASSISTANT_SETTINGS_INTRO,
    keys::ASSISTANT_SETTINGS_URL,
    keys::ASSISTANT_SETTINGS_URL_HINT,
    keys::ASSISTANT_SETTINGS_URL_INVALID,
    keys::ASSISTANT_SETTINGS_MODEL,
    keys::ASSISTANT_SETTINGS_MODEL_HINT,
    keys::ASSISTANT_SETTINGS_MODEL_INVALID,
    keys::ASSISTANT_SETTINGS_KEY,
    keys::ASSISTANT_SETTINGS_KEY_SAVED,
    keys::ASSISTANT_SETTINGS_KEY_WHERE,
    keys::ASSISTANT_SETTINGS_KEY_INVALID,
    keys::ASSISTANT_SETTINGS_KEY_NEEDED,
    keys::ASSISTANT_SETTINGS_KEYCHAIN_FAILED,
    keys::ASSISTANT_SETTINGS_KEY_SAVED_WINDOWS,
    keys::ASSISTANT_SETTINGS_KEY_SAVED_LINUX,
    keys::ASSISTANT_SETTINGS_KEY_SAVED_MEMORY,
    keys::ASSISTANT_SETTINGS_KEY_WHERE_WINDOWS,
    keys::ASSISTANT_SETTINGS_KEY_WHERE_LINUX,
    keys::ASSISTANT_SETTINGS_KEY_WHERE_MEMORY,
    keys::ASSISTANT_SETTINGS_STORE_FAILED_WINDOWS,
    keys::ASSISTANT_SETTINGS_STORE_FAILED_LINUX,
    keys::ASSISTANT_SETTINGS_NO_STORE,
    keys::ASSISTANT_SETTINGS_MEMORY_OFFER,
    keys::ASSISTANT_SETTINGS_KEEP_IN_MEMORY,
    keys::ASSISTANT_SETTINGS_REPLACE,
    keys::ASSISTANT_SETTINGS_FORGET,
    keys::ASSISTANT_SETTINGS_SENT_TITLE,
    keys::ASSISTANT_SETTINGS_SENT_BODY,
    keys::ASSISTANT_SETTINGS_SAVE,
    keys::ASSISTANT_SETTINGS_SAVE_TEST,
    keys::ASSISTANT_SETTINGS_TESTING,
    keys::ASSISTANT_SETTINGS_TEST_OK,
    keys::ASSISTANT_SETTINGS_TEST_NEEDS_CONTEXT,
    keys::SECRET_VALUES_SHOW,
    keys::SECRET_VALUES_LOADING,
    keys::SECRET_VALUES_HIDE,
    keys::SECRET_VALUES_BASE64,
    keys::SECRET_VALUES_BASE64_NOTE,
    keys::SECRET_VALUES_COPIED,
    keys::SECRET_VALUES_COPIED_NO_CLEAR,
    keys::SECRET_VALUES_EMPTY,
    keys::SECRET_VALUES_CHANGED,
    keys::EXEC_ACTION,
    keys::EXEC_LAUNCHED,
    keys::EXEC_COPIED,
    keys::EXEC_COPY_MANUAL,
    keys::EXEC_SCRIPT_HEADER,
    keys::EXEC_SCRIPT_NO_SHELL,
    keys::EXEC_SCRIPT_PRESS_ENTER,
    keys::DRAIN_SCRIPT_HEADER,
    keys::CHAIN_KIND_PLURAL_OWNER,
    keys::CHAIN_KIND_PLURAL_RESOURCE,
    keys::FORMAT_PERCENT,
    keys::PALETTE_PLACEHOLDER,
    keys::PALETTE_NAMESPACE_PLACEHOLDER,
    keys::PALETTE_GROUP_RESOURCES,
    keys::PALETTE_GROUP_ACTIONS_ON,
    keys::PALETTE_GROUP_GO_TO,
    keys::PALETTE_GROUP_ACTIONS,
    keys::PALETTE_GROUP_NAMESPACES,
    keys::PALETTE_NO_NAMESPACE,
    keys::PALETTE_NO_RESULT,
    keys::PALETTE_INDEXING,
    keys::PALETTE_ACTION_OPEN,
    keys::PALETTE_ACTION_WHY,
    keys::PALETTE_ACTION_SHOW_VALUES,
    keys::PALETTE_ACTION_COPY_CHAIN,
    keys::PALETTE_PROTECTED,
    keys::PALETTE_FAILING,
    keys::PALETTE_CONTEXTS,
    keys::PALETTE_SWITCH_CONTEXT,
    keys::PALETTE_SWITCH_NAMESPACE,
    keys::PALETTE_LANGUAGE,
    keys::PALETTE_LIGHT_AUTO,
    keys::PALETTE_LIGHT_CURRENT,
    keys::PALETTE_LIGHT_DAY,
    keys::PALETTE_LIGHT_NIGHT,
    keys::PALETTE_HINT_ACTIONS,
    keys::PALETTE_HINT_SHOW_IN_LIST,
    keys::PALETTE_ALL_SHORTCUTS,
    keys::SHORTCUTS_TITLE,
    keys::SHORTCUTS_CLOSE,
    keys::SHORTCUTS_ANYWHERE,
    keys::SHORTCUTS_LISTS,
    keys::SHORTCUTS_WHY,
    keys::SHORTCUTS_WHY_WHERE,
    keys::SHORTCUTS_OBJECT,
    keys::SHORTCUTS_SEARCH,
    keys::SHORTCUTS_SWITCH_CONTEXT,
    keys::SHORTCUTS_SWITCH_NAMESPACE,
    keys::SHORTCUTS_GO_TO,
    keys::SHORTCUTS_BACK,
    keys::SHORTCUTS_REGIONS,
    keys::SHORTCUTS_SHEET,
    keys::SHORTCUTS_MOVE,
    keys::SHORTCUTS_OPEN,
    keys::SHORTCUTS_FILTER,
    keys::SHORTCUTS_RESORT,
    keys::SHORTCUTS_SHOW_CHAIN,
    keys::SHORTCUTS_COPY_CHAIN,
    keys::SHORTCUTS_IN_CHAIN,
    keys::SHORTCUTS_WHEN_FAILING,
    keys::SHORTCUTS_TABS,
    keys::SHORTCUTS_PROTECTED,
    keys::SHORTCUTS_SEARCH_LOGS,
    keys::SHORTCUTS_FOLLOW,
    keys::SHORTCUTS_THEN,
    keys::SHORTCUTS_OR,
    keys::SHORTCUTS_NOTE,
];

/// One key hint: keycaps drawn side by side, then a catalog label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyHint {
    /// The keycaps, in order (`j`, `k`). Key names are not translated.
    pub keys: &'static [&'static str],
    /// The catalog key of the label ([`keys::HINT_NAVIGATE`]).
    pub label: &'static str,
}

/// The key hints of the context picker footer, in order: "↑ ↓ naviguer · ↵ ouvrir".
pub const PICKER_FOOTER_HINTS: [KeyHint; 2] = [
    KeyHint {
        keys: &["↑", "↓"],
        label: keys::HINT_NAVIGATE,
    },
    KeyHint {
        keys: &["↵"],
        label: keys::HINT_OPEN,
    },
];

/// The key hints of the picker footer while the highlight is on a line of the files
/// box: "↑ ↓ naviguer · ↵ oublier". Only the first one ("↑ ↓ naviguer") when the file
/// cannot be forgotten (the file of the open context), or when no row is listed.
pub const PICKER_FILE_FOOTER_HINTS: [KeyHint; 2] = [
    KeyHint {
        keys: &["↑", "↓"],
        label: keys::HINT_NAVIGATE,
    },
    KeyHint {
        keys: &["↵"],
        label: keys::HINT_FORGET,
    },
];

/// Whether a key is counted (looked up as `<key>.one` and `<key>.other`), in English,
/// the source of truth of the key set.
pub fn is_counted(key: &str) -> bool {
    lookup(Locale::En, &format!("{key}.one")).is_some()
        && lookup(Locale::En, &format!("{key}.other")).is_some()
}
