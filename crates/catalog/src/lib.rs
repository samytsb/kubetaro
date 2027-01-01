//! String catalog: renders kd-api codes, parameters, times and ages as text, in one of
//! several languages.
//!
//! The core never produces a sentence: it emits [`kd_api::Code`]s and
//! [`kd_api::Params`]. The UI renders every word it shows through this crate, so that
//! no sentence is spelled by hand in the UI code.
//!
//! # Locales
//!
//! Every text lives in one flat JSON file per language, `locales/<code>.json` (English,
//! French, Spanish, German, Brazilian Portuguese: [`Locale`]), embedded in the binary
//! and read once ([`tables`]). English is the default and the source of truth: a key
//! missing from another file reads in English, and an unknown key reads as the key
//! itself. The rules that are not words stay in Rust, in [`Locale`]: the plural rule,
//! the number and date formats, French typography and French elision.
//!
//! # Use from a UI
//!
//! ```
//! use kd_api::{Code, Params};
//! use kd_catalog::{Catalog, Locale, keys};
//!
//! let catalog = Catalog::french_utc();
//! let mut params = Params::new();
//! params.insert("key".to_string(), "password".to_string());
//! let now = 1_794_681_060_000; // 2026-11-14T18:31:00Z
//! assert_eq!(
//!     catalog.label(Code::RuleKeyMissingSyncFailed, &params, now),
//!     "clé absente, synchro en échec"
//! );
//! assert_eq!(catalog.text(keys::CHAIN_ROOT_CAUSE), "Cause racine");
//! assert_eq!(catalog.age(now - 12 * 60_000, now), "12m");
//! assert_eq!(catalog.time(now), "18:31");
//! assert_eq!(catalog.count(50_000), "50\u{a0}000");
//!
//! let english = catalog.with_locale(Locale::En);
//! assert_eq!(english.locale(), Locale::En);
//! assert_eq!(english.count(50_000), "50,000");
//! assert_eq!(english.date(now - 86_400_000, now), "Nov 13");
//! ```
//!
//! # Rules
//!
//! - Times are 24 h in every locale, in the local time zone of the machine
//!   ([`Catalog::new`]); tests use [`Catalog::english_utc`] or [`Catalog::french_utc`].
//!   A time shows its date when it is not today, in the date format of the locale.
//! - Ages follow `kubectl get pods` (`12m`, `3h`, `5d`) in every locale.
//! - Numbers use the separators of the locale (`50,000`, `50 000` with a no-break space,
//!   `50.000`).
//! - In French, French spacing (no-break space before `:`, `?`, `;`, `!` and inside
//!   guillemets) is applied to the templates by the catalog, never to a value; raw
//!   cluster messages are never passed through it.

pub mod application;
pub mod application_set;
pub mod argo_rollout;
pub mod chain_copy;
pub mod chain_look;
pub mod changes;
pub mod clusters;
pub mod codes;
pub mod compare;
pub mod compliance;
pub mod create;
pub mod debug_shell;
pub mod deletion;
pub mod detail;
pub mod format;
pub mod group;
pub mod incident;
pub mod issues;
pub mod kinds;
pub mod lists;
pub mod locale;
pub mod new_version;
pub mod notify;
pub mod operate;
pub mod overview;
pub mod pod_files;
pub mod pod_shell;
pub mod reach;
pub mod release_changes;
pub mod rights;
pub mod rollout;
pub mod room;
pub mod scaling;
pub mod scans;
pub mod sizing;
pub mod strings;
pub mod tables;
pub mod talk;
pub mod template;
pub mod upgrade;
pub mod usage;
pub mod usage_history;
pub mod volume_fill;
pub mod why;

use jiff::tz::TimeZone;
use kd_api::chain::{
    ChainDocument, ChainEdge, ChainNode, ChainOutcome, ChainTrack, Fix, GlobalLabel, TrackSeverity,
};
use kd_api::codes::param;
use kd_api::connection::AccessLimitReason;
use kd_api::rows::{EsoSyncState, ReadyCount};
use kd_api::view::{SortColumn, SortDirection, SortSpec};
use kd_api::{Code, Freshness, Kind, ObjectKey, Params, UnixMillis};

pub use chain_copy::{
    CopyChain, CopyLine, CopyList, CopyNode, CopyPart, CopyRaw, CopyText, chain_json,
    write_markdown,
};
pub use chain_look::{NodeTag, Tone, node_tags, node_tone};
pub use codes::{CodeText, ParamSpec, code_params, code_text, code_text_for};
pub use locale::{Locale, PluralForm};
pub use strings::{ALL_KEYS, keys};

/// The arrow of a sort direction, in the sort chip and the sorted column header.
pub fn sort_arrow(direction: SortDirection) -> &'static str {
    match direction {
        SortDirection::Ascending => "↑",
        SortDirection::Descending => "↓",
    }
}

/// Columns of the Pods table, in display order.
pub const PODS_COLUMNS: [SortColumn; 9] = [
    SortColumn::Name,
    SortColumn::Namespace,
    SortColumn::Ready,
    SortColumn::Status,
    SortColumn::Restarts,
    SortColumn::Cpu,
    SortColumn::Memory,
    SortColumn::Node,
    SortColumn::Age,
];

/// Columns of the ExternalSecrets table, in display order ("24 h" is v0.1).
pub const EXTERNAL_SECRETS_COLUMNS: [SortColumn; 5] = [
    SortColumn::Name,
    SortColumn::Namespace,
    SortColumn::Store,
    SortColumn::State,
    SortColumn::LastSuccess,
];

/// A line with one part drawn in mono: the chain title "Pourquoi `api-0` n'est pas
/// Ready ?" is `before` "Pourquoi ", `mono` "api-0", `after` " n'est pas Ready ?".
/// A title without an object name has an empty `mono` and `after`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextParts {
    /// Text before the mono part.
    pub before: String,
    /// The mono part (an object name), empty when there is none.
    pub mono: String,
    /// Text after the mono part.
    pub after: String,
}

impl TextParts {
    /// The whole line, for accessible names and tests.
    pub fn joined(&self) -> String {
        format!("{}{}{}", self.before, self.mono, self.after)
    }
}

/// The values of the lines of the exec script ([`Catalog::exec_script_texts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecScriptValues<'a> {
    /// The namespace of the Pod.
    pub namespace: &'a str,
    /// The Pod.
    pub pod: &'a str,
    /// The container.
    pub container: &'a str,
    /// The context.
    pub context: &'a str,
    /// The `kubectl debug -it <pod> --image=busybox:1.36 --target=<container>
    /// --namespace=<ns> --context=<ctx>` command line.
    pub debug_command: &'a str,
}

/// The lines the exec script prints.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExecScriptTexts {
    /// The first line.
    pub header: String,
    /// The hint on exit 126 or 127, or "executable file not found".
    pub no_shell_hint: String,
    /// The prompt before the script waits for Enter.
    pub press_enter: String,
}

/// The lines the login script of "Lancer dans un terminal" prints
/// ([`Catalog::login_script_texts`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoginScriptTexts {
    /// The first line, with the login command.
    pub header: String,
    /// After the command: go back to the app and click "Réessayer".
    pub retry: String,
    /// The prompt before the script waits for Enter.
    pub press_enter: String,
}

/// The lines the drain script of "Drainer…" prints ([`Catalog::drain_script_texts`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DrainScriptTexts {
    /// The first line: the Node and the context.
    pub header: String,
    /// The prompt before the script waits for Enter.
    pub press_enter: String,
}

/// The catalog: a locale, and the time zone used for times and dates.
///
/// Cheap to clone; build it once at startup and share it. [`Catalog::with_locale`]
/// gives the same catalog in another language.
#[derive(Debug, Clone)]
pub struct Catalog {
    locale: Locale,
    time_zone: TimeZone,
}

impl Default for Catalog {
    fn default() -> Self {
        Catalog::english()
    }
}

impl Catalog {
    /// The catalog of `locale` in the local time zone of the machine (UTC when it
    /// cannot be read).
    pub fn new(locale: Locale) -> Catalog {
        Catalog {
            locale,
            time_zone: TimeZone::try_system().unwrap_or(TimeZone::UTC),
        }
    }

    /// The same catalog (same time zone) in `locale`.
    pub fn with_locale(self, locale: Locale) -> Catalog {
        Catalog { locale, ..self }
    }

    /// The language of the catalog.
    pub fn locale(&self) -> Locale {
        self.locale
    }

    /// The English catalog in the local time zone of the machine (UTC when it cannot be
    /// read).
    pub fn english() -> Catalog {
        Catalog::new(Locale::En)
    }

    /// The English catalog with times in UTC (tests and their headless renders, which
    /// must not depend on the time zone of the machine).
    pub fn english_utc() -> Catalog {
        Catalog {
            locale: Locale::En,
            time_zone: TimeZone::UTC,
        }
    }

    /// The French catalog in the local time zone of the machine (UTC when it cannot be
    /// read).
    pub fn french() -> Catalog {
        Catalog::new(Locale::Fr)
    }

    /// The French catalog with times in UTC (tests and their headless renders, which must
    /// not depend on the time zone of the machine).
    pub fn french_utc() -> Catalog {
        Catalog {
            locale: Locale::Fr,
            time_zone: TimeZone::UTC,
        }
    }

    /// The French catalog with a fixed offset from UTC, in whole hours (tests).
    pub fn french_with_offset_hours(hours: i8) -> Catalog {
        Catalog {
            locale: Locale::Fr,
            time_zone: TimeZone::fixed(jiff::tz::offset(hours)),
        }
    }

    // ---------------------------------------------------------------- codes

    /// The main sentence of a code with its parameters (a notice "what failed" line, a
    /// rule or node sentence, a fix text, an edge label). `now` dates the `at` parameter.
    /// A code without a message in the locale files reads as its key
    /// (`code.<code>.message`), as an unknown UI key does.
    pub fn message(&self, code: Code, params: &Params, now: UnixMillis) -> String {
        let templates = code_text_for(self.locale, code, params).message;
        if templates.is_empty() {
            return format!("{}.message", codes::code_key_prefix(code));
        }
        let value_of = |name: &str| self.param_value(params, name, now);
        template::render_first(templates, &value_of, self.locale)
    }

    /// The action line of a notice, `None` when the code has none.
    pub fn action(&self, code: Code, params: &Params, now: UnixMillis) -> Option<String> {
        let templates = code_text_for(self.locale, code, params).action;
        if templates.is_empty() {
            return None;
        }
        let value_of = |name: &str| self.param_value(params, name, now);
        Some(template::render_first(templates, &value_of, self.locale))
    }

    /// The action line of what is read or sent once. The one of a watch is left out: it promises
    /// a new try that nothing makes here.
    pub fn action_once(&self, code: Code, params: &Params, now: UnixMillis) -> Option<String> {
        let of_a_watch = matches!(
            code,
            Code::WatchError | Code::WatchUnreachable | Code::WatchThrottled
        );
        (!of_a_watch).then(|| self.action(code, params, now))?
    }

    /// The short label of a code (chain badges, edges), or its message when it has none.
    pub fn label(&self, code: Code, params: &Params, now: UnixMillis) -> String {
        let templates = code_text_for(self.locale, code, params).label;
        if templates.is_empty() {
            return self.message(code, params, now);
        }
        let value_of = |name: &str| self.param_value(params, name, now);
        template::render_first(templates, &value_of, self.locale)
    }

    /// The text of one parameter: `at` as a time (dated when not today), `count` and
    /// `total` with the thousands separators of the locale, a Helm release, which is no kind of
    /// Kubernetes, in the words of the locale, the rest as is. `None` when absent.
    fn param_value(&self, params: &Params, name: &str, now: UnixMillis) -> Option<String> {
        let value = params.get(name)?;
        let formatted = match name {
            param::AT => value
                .parse::<UnixMillis>()
                .map(|at| self.date_time(at, now))
                .unwrap_or_else(|_| value.clone()),
            param::COUNT | param::TOTAL => value
                .parse::<u64>()
                .map(|count| format::count(count, self.locale))
                .unwrap_or_else(|_| value.clone()),
            param::KIND if value == kd_api::helm::KIND_NAME => self.text(compare::keys::RELEASE),
            _ => value.clone(),
        };
        Some(formatted)
    }

    // ---------------------------------------------------------------- chain ("Why?")

    /// The sentence of a chain node (the third line of a node): the rule sentence for a
    /// cause node, the state sentence otherwise. The undecoded API version is added as
    /// the `version` parameter.
    pub fn node_sentence(&self, node: &ChainNode, now: UnixMillis) -> String {
        let params = node_params(node);
        match node.rule {
            Some(rule) => self.message(rule, &params, now),
            None => self.message(node.reason, &params, now),
        }
    }

    /// The sentence of the cause of a chain (the headline of the "Why?" and the cause
    /// banner): its own rule sentence, or, when the node carries no rule while it heads
    /// the main track, the rule of the track with the parameters of the node ("La clé
    /// `api-token` n'est pas mappée…" rather than its state "Synchronisé").
    pub fn cause_sentence(
        &self,
        document: &ChainDocument,
        cause: &ChainNode,
        now: UnixMillis,
    ) -> String {
        match document.tracks.first() {
            Some(track) if cause.rule.is_none() && track.nodes.first() == Some(&cause.id) => {
                self.message(track.rule, &node_params(cause), now)
            }
            _ => self.node_sentence(cause, now),
        }
    }

    /// The short state label of a chain node (`clé absente`, `store en erreur`).
    pub fn node_label(&self, node: &ChainNode, now: UnixMillis) -> String {
        self.label(node.reason, &node_params(node), now)
    }

    /// The freshness badge of a chain node, `None` when it is live (one live indicator
    /// per panel, badges only on non-live nodes).
    pub fn node_badge(&self, node: &ChainNode, now: UnixMillis) -> Option<String> {
        self.badge_if_not_live(&node.freshness, now)
    }

    /// The label of an edge, with the key when the reference names one:
    /// `lit la clé password via secretKeyRef`.
    pub fn edge_label(&self, edge: &ChainEdge) -> String {
        let mut params = Params::new();
        if let Some(key) = &edge.key {
            params.insert(param::KEY.to_string(), key.clone());
        }
        if let Some(container) = &edge.container {
            params.insert(param::CONTAINER.to_string(), container.clone());
        }
        let label = self.message(edge.code, &params, 0);
        if edge.optional {
            format!("{label} ({})", self.text(keys::CHAIN_OPTIONAL))
        } else {
            label
        }
    }

    /// The copyable text of a fix. `context` (the active context name) completes the
    /// `kubectl auth can-i` command.
    pub fn fix_text(&self, fix: &Fix, context: Option<&str>, now: UnixMillis) -> String {
        let mut params = fix.params.clone();
        if let Some(context) = context {
            params.insert(param::CONTEXT.to_string(), context.to_string());
        }
        self.message(fix.code, &params, now)
    }

    /// The title of a chain document, with the start object name as its mono part:
    /// "Pourquoi `name` n'est pas Ready ?" for a Pod, "Pourquoi `name` échoue ?"
    /// otherwise, and "Ce Pod est Ready, avec un avertissement" (no mono part) for a
    /// Pod whose own state is healthy while the chain only has warning tracks (S4).
    pub fn chain_heading(&self, document: &ChainDocument) -> TextParts {
        if is_ready_with_warning(document) {
            return TextParts {
                before: self.text(keys::CHAIN_TITLE_POD_READY_WARNING),
                ..TextParts::default()
            };
        }
        self.start_heading(&document.start)
    }

    /// The chain title from its start alone ("Pourquoi `api-0` n'est pas Ready ?"):
    /// the UI draws it above "Calcul de la chaîne…" while the chain is computing, so
    /// that the title does not jump when the chain arrives (`docs/behaviour.md`).
    pub fn start_heading(&self, start: &ObjectKey) -> TextParts {
        let key = if start.kind == Kind::Pod {
            keys::CHAIN_TITLE_POD
        } else {
            keys::CHAIN_TITLE_EXTERNAL_SECRET
        };
        self.text_parts(key, "name", &start.name)
    }

    /// "2 masqués": the members of a folded sibling group that are not drawn (the group
    /// header shows it on the right).
    pub fn group_hidden(&self, hidden: usize) -> String {
        self.text_count(keys::CHAIN_GROUP_HIDDEN, hidden as u64, &[])
    }

    /// The first line of the raw message box of a node (rule R1 of `docs/behaviour.md`):
    /// the raw condition reason when the core knows it (`SecretSyncedError`), else the
    /// node state label; followed by " · HH:MM" when the message is dated
    /// (`chain.state_at`).
    pub fn raw_box_head(&self, node: &ChainNode, now: UnixMillis) -> String {
        let state = match &node.condition_reason {
            Some(reason) if !reason.trim().is_empty() => {
                kd_api::text::display_safe(reason).into_owned()
            }
            _ => self.node_label(node, now),
        };
        match node.message_at {
            Some(at) => self.text_with(
                keys::CHAIN_STATE_AT,
                &[("state", &state), ("time", &self.date_time(at, now))],
            ),
            None => state,
        }
    }

    /// The sentence of a track for the "Autres pistes (n)" rows (rule R2 of
    /// `docs/behaviour.md`): the rule sentence of the track with the parameters of its
    /// cause node. Empty when the track has no node.
    pub fn track_sentence(
        &self,
        document: &ChainDocument,
        track: &ChainTrack,
        now: UnixMillis,
    ) -> String {
        let Some(cause) = track
            .nodes
            .first()
            .and_then(|id| document.nodes.get(*id as usize))
        else {
            return String::new();
        };
        self.message(track.rule, &node_params(cause), now)
    }

    /// The label of the primary button of the "Why?": "Ouvrir le SecretStore",
    /// "Ouvrir l'ExternalSecret" (the ↵ keycap is drawn apart). `node` is the cause of
    /// the main track; `None` (no track) gives "Ouvrir".
    pub fn open_button(&self, node: Option<&ChainNode>) -> String {
        match node {
            Some(node) => self.open_kind(node_kind_name(node)),
            None => self.text(keys::ACTION_OPEN),
        }
    }

    /// "Ouvrir le {kind}", elided before a vowel in French: "Ouvrir l'ExternalSecret", and
    /// feminine for the kinds that its texts make feminine: "Ouvrir la Gateway". The other
    /// locales say the same for every kind.
    pub fn open_kind(&self, kind: &str) -> String {
        const FEMININE: [&str; 4] = [
            "CertificateRequest",
            "Gateway",
            "GatewayClass",
            "NetworkPolicy",
        ];
        let elided = self.locale.elides_before_vowel()
            && kind
                .chars()
                .next()
                .is_some_and(|first| "AEIOUYaeiouy".contains(first));
        let key = if elided {
            keys::ACTION_OPEN_KIND_ELIDED
        } else if FEMININE.contains(&kind) {
            keys::ACTION_OPEN_KIND_FEMININE
        } else {
            keys::ACTION_OPEN_KIND
        };
        self.text_with(key, &[("kind", kind)])
    }

    /// The line that replaces the tracks when the chain has none: no anomaly, incomplete
    /// decode, start not found, or start deleted. `None` for an anomaly.
    pub fn outcome_text(&self, document: &ChainDocument, now: UnixMillis) -> Option<String> {
        match &document.outcome {
            ChainOutcome::Anomaly => None,
            ChainOutcome::NoAnomaly => Some(self.message(Code::RuleNoAnomaly, &Params::new(), now)),
            ChainOutcome::IncompleteDecode => {
                Some(self.message(Code::IncompleteDecode, &Params::new(), now))
            }
            ChainOutcome::StartNotFound => Some(self.text(keys::CHAIN_START_NOT_FOUND)),
            ChainOutcome::StartDeleted { at } => Some(self.text_with(
                keys::CHAIN_START_DELETED,
                &[
                    ("name", &document.start.name),
                    ("time", &self.date_time(*at, now)),
                ],
            )),
        }
    }

    /// The global label of a chain: "live" when every input is live,
    /// "d'après l'état de HH:MM" otherwise, followed by "Conclusion mise à jour à HH:MM"
    /// when the conclusion changed while the panel was open.
    pub fn global_label(&self, label: &GlobalLabel, now: UnixMillis) -> String {
        let mut parts = Vec::new();
        match (label.all_live, label.based_on) {
            (false, Some(at)) => parts
                .push(self.text_with(keys::CHAIN_BASED_ON, &[("time", &self.date_time(at, now))])),
            _ => parts.push(self.text(keys::STATUS_LIVE)),
        }
        if let Some(at) = label.conclusion_updated_at {
            parts.push(self.text_with(
                keys::CHAIN_CONCLUSION_UPDATED,
                &[("time", &self.date_time(at, now))],
            ));
        }
        parts.join(" · ")
    }

    /// "Autres pistes (n)".
    pub fn other_leads(&self, count: usize) -> String {
        self.text_with(
            keys::CHAIN_OTHER_LEADS,
            &[("count", &self.count(count as u64))],
        )
    }

    /// A sibling group: "50 Pods · 3 CreateContainerConfigError, 47 Running".
    pub fn sibling_summary(&self, group: &kd_api::chain::SiblingGroup, kind: Kind) -> String {
        let counts: Vec<String> = group
            .counts
            .iter()
            .map(|status| format!("{} {}", self.count(u64::from(status.count)), status.status))
            .collect();
        format!(
            "{} {} · {}",
            self.count(group.members.len() as u64),
            self.kind_plural(kind),
            counts.join(", ")
        )
    }

    // ---------------------------------------------------------------- freshness

    /// The badge of a freshness: `live`, `cache 18:31` (`cache 13/11 18:31` when not
    /// today), `possiblement périmé (18:31)`, `non lisible (403)`, `absent (404)`,
    /// `absent (404) · cache 18:31`, `absent ?`, `non suivi`.
    pub fn freshness_badge(&self, freshness: &Freshness, now: UnixMillis) -> String {
        let key = kd_api::catalog::freshness_key(freshness);
        match freshness.dated_at() {
            Some(at) => self.text_with(key, &[("time", &self.date_time(at, now))]),
            None => self.text(key),
        }
    }

    /// The badge of a freshness, `None` when it is live.
    pub fn badge_if_not_live(&self, freshness: &Freshness, now: UnixMillis) -> Option<String> {
        if freshness.is_live() {
            None
        } else {
            Some(self.freshness_badge(freshness, now))
        }
    }

    // ---------------------------------------------------------------- tables

    /// The header of a column.
    pub fn column(&self, column: SortColumn) -> String {
        self.text(kd_api::catalog::column_key(column))
    }

    /// The text of the sort chip: "Tri : gravité, namespace, nom" under the default
    /// sort, "Tri : nom ↑" under a column sort.
    pub fn sort_label(&self, sort: SortSpec) -> String {
        if sort == SortSpec::default() {
            return self.text(keys::TABLE_SORT_DEFAULT);
        }
        let column = self.column(sort.column);
        let column = match sort.column {
            // An acronym keeps its capitals.
            SortColumn::Cpu => column,
            _ if self.locale().keeps_noun_capitals() => column,
            _ => column.to_lowercase(),
        };
        self.text_with(
            keys::TABLE_SORT_BY,
            &[("column", &column), ("arrow", sort_arrow(sort.direction))],
        )
    }

    /// The sort label of a list's filter row: "Tri : gravité" under the default sort
    /// (the whole order is [`Catalog::sort_label`], its tooltip), "Tri : nom ↑" under
    /// a column sort.
    pub fn sort_label_short(&self, sort: SortSpec) -> String {
        if sort == SortSpec::default() {
            return self.text(keys::TABLE_SORT_DEFAULT_SHORT);
        }
        self.sort_label(sort)
    }

    /// The label of an ExternalSecret state (state bar segments and State column).
    pub fn eso_state(&self, state: EsoSyncState) -> String {
        self.text(kd_api::catalog::eso_state_key(state))
    }

    /// The Ready column: `1/2`.
    pub fn ready(&self, ready: ReadyCount) -> String {
        format!("{}/{}", ready.ready, ready.total)
    }

    /// The Age column, kubectl style: `12m`, `3h`, `5d`.
    pub fn age(&self, from: UnixMillis, now: UnixMillis) -> String {
        format::age(from, now)
    }

    /// A date cell: its age when past ("5d"), the time left when future ("dans 42d").
    pub fn date_cell(&self, at: UnixMillis, now: UnixMillis) -> String {
        if at > now + 1_000 {
            self.text_with(
                keys::TABLE_CELL_IN,
                &[("duration", &format::human_duration(at - now))],
            )
        } else {
            format::age(at, now)
        }
    }

    /// The "Last success" column: the age of the last sync, or "jamais".
    pub fn last_success(&self, at: Option<UnixMillis>, now: UnixMillis) -> String {
        match at {
            Some(at) => format::age(at, now),
            None => self.text(keys::TABLE_NEVER),
        }
    }

    /// "Aucun résultat pour « x » · Échap pour effacer".
    pub fn filter_no_result(&self, filter: &str) -> String {
        self.text_with(keys::EMPTY_FILTER_NO_RESULT, &[("text", filter)])
    }

    /// "n mises à jour · R pour réordonner".
    pub fn pending_updates(&self, count: u32) -> String {
        self.text_count(keys::TABLE_PENDING_UPDATES, u64::from(count), &[])
    }

    /// The progress of an initial list: "12 000 / ~50 000", or "12 000 reçus" when the
    /// total is unknown (cold start).
    pub fn list_progress(&self, received: u64, expected: Option<u64>) -> String {
        let received = self.count(received);
        match expected {
            Some(expected) => self.text_with(
                keys::LOADING_PROGRESS,
                &[("received", &received), ("expected", &self.count(expected))],
            ),
            None => self.text_with(
                keys::LOADING_PROGRESS_UNKNOWN_TOTAL,
                &[("received", &received)],
            ),
        }
    }

    /// The compact resync progress of the main bar: "resync 12k/50k".
    pub fn header_resync(&self, received: u64, expected: u64) -> String {
        self.text_with(
            keys::HEADER_RESYNC,
            &[
                ("received", &format::compact_count(received, self.locale)),
                ("expected", &format::compact_count(expected, self.locale)),
            ],
        )
    }

    /// When a context was last opened in the app, for the context picker:
    /// "aujourd'hui", "hier", "il y a 3 jours" (up to 6 days, by local calendar day),
    /// then its date ("17/11", "Nov 17"), or "jamais" when it never was (`at` is
    /// `None`). A time after `now` (a clock that moved back) reads as today.
    pub fn last_opened(&self, at: Option<UnixMillis>, now: UnixMillis) -> String {
        let Some(at) = at else {
            return self.text(keys::CONTEXT_NEVER_OPENED);
        };
        match format::days_before(at, now, &self.time_zone) {
            Some(days) if days <= 0 => self.text(keys::CONTEXT_OPENED_TODAY),
            Some(1) => self.text(keys::CONTEXT_OPENED_YESTERDAY),
            Some(days @ 2..=6) => {
                let days = u64::try_from(days).unwrap_or_default();
                self.text_count(keys::CONTEXT_OPENED_DAYS_AGO, days, &[])
            }
            _ => self.date(at, now),
        }
    }

    // ---------------------------------------------------------------- detail and logs

    /// The name of a detail tab: "Vue d'ensemble", "Pourquoi", "Événements", "Logs",
    /// "YAML".
    pub fn detail_tab(&self, tab: kd_api::detail::DetailTab) -> String {
        self.text(kd_api::catalog::detail_tab_key(tab))
    }

    /// The line of a log state for the container `container` (already display-safe):
    /// "Connexion au flux…", "Le conteneur app n'a pas encore démarré
    /// (ContainerCreating)", "Flux coupé à 18:31", and the message of the code for a
    /// failed state ("Accès refusé (403) : get pods/log dans payments", "Aucun
    /// conteneur précédent pour app").
    pub fn log_state(
        &self,
        state: &kd_api::detail::LogState,
        container: &str,
        now: UnixMillis,
    ) -> String {
        use kd_api::detail::LogState;
        let key = kd_api::catalog::log_state_key(state);
        match state {
            LogState::Failed { code, params } => self.message(*code, params, now),
            LogState::WaitingToStart { reason } => {
                let reason = reason.as_deref().unwrap_or_default();
                self.text_with(key, &[("container", container), ("reason", reason)])
            }
            LogState::Paused { last_at: Some(at) } | LogState::Cut { at: Some(at), .. } => {
                self.text_with(key, &[("time", &self.date_time(*at, now))])
            }
            _ => self.text(key),
        }
    }

    // ---------------------------------------------------------------- protected actions

    /// The action line of the confirmation dialog: "Ouvrir un shell bash dans le
    /// conteneur app", "Supprimer", "Modifier".
    pub fn protected_action(&self, action: &kd_api::ProtectedAction) -> String {
        let key = kd_api::catalog::protected_action_key(action);
        match action {
            kd_api::ProtectedAction::Exec {
                container, shell, ..
            } => {
                let shell = self.text(kd_api::catalog::exec_shell_key(*shell));
                self.text_with(key, &[("container", container), ("shell", &shell)])
            }
            kd_api::ProtectedAction::SendFile { container, .. } => {
                self.text_with(key, &[("container", container)])
            }
            kd_api::ProtectedAction::Scale { replicas, .. } => {
                self.text_with(key, &[("replicas", &replicas.to_string())])
            }
            kd_api::ProtectedAction::Rollback {
                revision: Some(revision),
                ..
            } => self.text_with(key, &[("revision", &revision.to_string())]),
            kd_api::ProtectedAction::RollBackRelease { revision, .. } => {
                self.text_with(key, &[("revision", &revision.to_string())])
            }
            kd_api::ProtectedAction::RemoveFinalizer { finalizer, .. } => {
                self.text_with(key, &[("finalizer", finalizer)])
            }
            kd_api::ProtectedAction::UpgradeRelease { .. }
            | kd_api::ProtectedAction::Delete { .. }
            | kd_api::ProtectedAction::Edit { .. }
            | kd_api::ProtectedAction::Restart { .. }
            | kd_api::ProtectedAction::Cordon { .. }
            | kd_api::ProtectedAction::Suspend { .. }
            | kd_api::ProtectedAction::Trigger { .. }
            | kd_api::ProtectedAction::Refresh { .. }
            | kd_api::ProtectedAction::Sync { .. }
            | kd_api::ProtectedAction::Resync { .. }
            | kd_api::ProtectedAction::Renew { .. }
            | kd_api::ProtectedAction::Rollback { .. }
            | kd_api::ProtectedAction::RollBackApplication { .. }
            | kd_api::ProtectedAction::ForceDelete { .. }
            | kd_api::ProtectedAction::OrderRollout { .. }
            | kd_api::ProtectedAction::OrderPolicy { .. }
            | kd_api::ProtectedAction::Drain { .. } => self.text(key),
        }
    }

    /// The lines the drain script of "Drainer…" prints: its header (the Node and the
    /// context, printed as they are) and the prompt that waits for Enter.
    pub fn drain_script_texts(&self, node: &str, context: &str) -> DrainScriptTexts {
        let header = self
            .text_segments(
                keys::DRAIN_SCRIPT_HEADER,
                &[("node", node), ("context", context)],
            )
            .into_iter()
            .map(|segment| segment.text)
            .collect();
        DrainScriptTexts {
            header,
            press_enter: self.text(keys::EXEC_SCRIPT_PRESS_ENTER),
        }
    }

    /// The lines the exec script prints: its header, the "pas de shell
    /// dans ce conteneur ?" hint with the `kubectl debug` command, and the prompt that
    /// waits for Enter. The values are printed as they are (no French spacing inside a
    /// command line).
    pub fn exec_script_texts(&self, values: ExecScriptValues<'_>) -> ExecScriptTexts {
        // The typography of the locale goes into the template text only, never into a
        // value (a context or a command line is printed as it is).
        let joined = |key: &str, values: &[(&str, &str)]| -> String {
            self.text_segments(key, values)
                .into_iter()
                .map(|segment| segment.text)
                .collect()
        };
        ExecScriptTexts {
            header: joined(
                keys::EXEC_SCRIPT_HEADER,
                &[
                    ("namespace", values.namespace),
                    ("pod", values.pod),
                    ("container", values.container),
                    ("context", values.context),
                ],
            ),
            no_shell_hint: joined(
                keys::EXEC_SCRIPT_NO_SHELL,
                &[("command", values.debug_command)],
            ),
            press_enter: self.text(keys::EXEC_SCRIPT_PRESS_ENTER),
        }
    }

    /// The lines the login script prints: its header with the login `command`, "go
    /// back to the app and click Réessayer", and the prompt that waits for Enter. The
    /// command is printed as it is (no French spacing inside a command line).
    pub fn login_script_texts(&self, command: &str) -> LoginScriptTexts {
        let header = self
            .text_segments(keys::LOGIN_SCRIPT_HEADER, &[("command", command)])
            .into_iter()
            .map(|segment| segment.text)
            .collect();
        LoginScriptTexts {
            header,
            retry: self.text(keys::LOGIN_SCRIPT_RETRY),
            press_enter: self.text(keys::EXEC_SCRIPT_PRESS_ENTER),
        }
    }

    // ---------------------------------------------------------------- times and numbers

    /// "20261118-084106": `at` in the catalog time zone, for a file name.
    pub fn file_stamp(&self, at: UnixMillis) -> String {
        format::file_stamp(at, &self.time_zone)
    }

    /// "this {kind}" at the end of the chain line of a cause banner, elided before a
    /// vowel in French ("cet ExternalSecret").
    pub fn this_kind(&self, kind: &str) -> String {
        let elided = self.locale.elides_before_vowel()
            && kind
                .chars()
                .next()
                .is_some_and(|first| "AEIOUYaeiouy".contains(first));
        let key = if elided {
            detail::keys::CHAIN_THIS_ELIDED
        } else {
            detail::keys::CHAIN_THIS
        };
        self.text_with(key, &[("kind", kind)])
    }

    /// "18:31:09" in the catalog time zone, for readings less than a minute apart.
    pub fn time_seconds(&self, at: UnixMillis) -> String {
        format::time_hms(at, &self.time_zone)
    }

    /// "18:31" in the catalog time zone.
    pub fn time(&self, at: UnixMillis) -> String {
        format::time_hm(at, &self.time_zone)
    }

    /// The minute of the day of `at` in the catalog time zone (0 to 1439): "06:12" is
    /// 372. The light of the window follows it, so it agrees with [`Catalog::time`].
    pub fn minute_of_day(&self, at: UnixMillis) -> u16 {
        format::minute_of_day(at, &self.time_zone)
    }

    /// "18:31" today, "13/11 18:31" (French) or "Nov 13 18:31" (English) another day.
    pub fn date_time(&self, at: UnixMillis, now: UnixMillis) -> String {
        format::date_time(at, now, &self.time_zone, self.locale)
    }

    /// "13/11" ("13/11/2025" another year) in French, "Nov 13" ("Nov 13, 2025") in
    /// English, for the "last opened" of the context picker.
    pub fn date(&self, at: UnixMillis, now: UnixMillis) -> String {
        format::date_dm(at, now, &self.time_zone, self.locale)
    }

    /// "50 000" in French, "50,000" in English, "50.000" in German.
    pub fn count(&self, value: u64) -> String {
        format::count(value, self.locale)
    }

    /// A count in short ([`format::compact_count`]): "999", "1,4k" in French, "1.4k"
    /// in English, "12k".
    pub fn compact_count(&self, value: u64) -> String {
        format::compact_count(value, self.locale)
    }

    /// A share in percent with its sign, from the locale's `format.percent` template:
    /// "98,5 %" (no-break space) in French, "98.5%" in English. `value` is the share in
    /// percent (0 to 100), rounded as [`format::percent`] says.
    pub fn percent(&self, value: f64) -> String {
        self.text_with(
            keys::FORMAT_PERCENT,
            &[("value", &self.percent_number(value))],
        )
    }

    /// The number of [`Catalog::percent`] alone ("98,5", "98.5"), for the sentences
    /// that carry the sign themselves ("{share} % des {pods}").
    pub fn percent_number(&self, value: f64) -> String {
        format::percent(value, self.locale)
    }

    /// The plural of a Kubernetes kind for group lines ([`kind_plural`] in the locale of
    /// the catalog).
    pub fn kind_plural(&self, kind: Kind) -> &'static str {
        kind_plural(kind, self.locale)
    }

    // ---------------------------------------------------------------- fixed strings

    /// The raw template of a key in the locale of the catalog, else in English.
    fn lookup(&self, key: &str) -> Option<&'static str> {
        strings::lookup(self.locale, key)
    }

    /// The text of a UI key ([`keys`], or a key built by `kd_api::catalog`), with the
    /// typography of the locale. A key missing from the locale reads in English; an
    /// unknown key gives the key itself, so a missing entry is visible but never a crash.
    pub fn text(&self, key: &str) -> String {
        self.lookup(key).map_or_else(
            || key.to_string(),
            |text| template::typography(text, self.locale),
        )
    }

    /// The text of a UI key with its placeholders filled from `values`. A placeholder
    /// without value shows `?`.
    pub fn text_with(&self, key: &str, values: &[(&str, &str)]) -> String {
        let Some(template) = self.lookup(key) else {
            return key.to_string();
        };
        let value_of = |name: &str| {
            values
                .iter()
                .find(|(candidate, _)| *candidate == name)
                .map(|(_, value)| value.to_string())
        };
        template::fill_or_mark(template, &value_of, self.locale)
    }

    /// The text of a key cut around one placeholder, filled with `value` and returned as
    /// the mono part ([`TextParts`]); the other placeholders of the template are not
    /// filled (`?`). A template without the placeholder gives the whole text in
    /// `before`. An unknown key gives the key in `before`.
    pub fn text_parts(&self, key: &str, placeholder: &str, value: &str) -> TextParts {
        let Some(template) = self.lookup(key) else {
            return TextParts {
                before: key.to_string(),
                ..TextParts::default()
            };
        };
        let marker = format!("{{{placeholder}}}");
        let no_values = |_: &str| None;
        match template.split_once(&marker) {
            Some((before, after)) => TextParts {
                before: template::fill_or_mark(before, &no_values, self.locale),
                mono: value.to_string(),
                after: template::fill_or_mark(after, &no_values, self.locale),
            },
            None => TextParts {
                before: template::fill_or_mark(template, &no_values, self.locale),
                ..TextParts::default()
            },
        }
    }

    /// The text of a counted key (`<key>.one` or `<key>.other`, by the plural rule of
    /// the locale: [`Locale::plural_form`]), with `{count}` filled with the formatted
    /// count and other placeholders from `values`.
    pub fn text_count(&self, key: &str, count: u64, values: &[(&str, &str)]) -> String {
        let form = self.locale.plural_form(count).suffix();
        let formatted = self.count(count);
        let mut all: Vec<(&str, &str)> = vec![("count", formatted.as_str())];
        all.extend_from_slice(values);
        self.text_with(&format!("{key}.{form}"), &all)
    }

    /// The text of a counted key whose number is one of `values`, already written: the form
    /// follows `shown`, that number after it was rounded ([`Locale::plural_form_of`]).
    pub fn text_amount(&self, key: &str, shown: f64, values: &[(&str, &str)]) -> String {
        let form = self.locale.plural_form_of(shown).suffix();
        self.text_with(&format!("{key}.{form}"), values)
    }

    /// The text of a UI key cut at each placeholder: the template text in plain
    /// segments, each placeholder value in a mono segment (context and object names are
    /// drawn in mono). The typography of the locale (French spacing) is applied to the
    /// template text only, never to a value. A placeholder without value gives a plain
    /// `?`; an unknown key gives the key as one plain segment. Empty segments are left
    /// out.
    pub fn text_segments(&self, key: &str, values: &[(&str, &str)]) -> Vec<TextSegment> {
        self.segments(key, values, None)
    }

    /// [`Catalog::text_segments`] of a counted key (`<key>.one` or `<key>.other`, as
    /// [`Catalog::text_count`] picks it): `{count}` is the formatted count in a plain
    /// segment, the other placeholder values are mono segments ("5 contextes dans
    /// `~/.kube/config`.").
    pub fn text_count_segments(
        &self,
        key: &str,
        count: u64,
        values: &[(&str, &str)],
    ) -> Vec<TextSegment> {
        let form = self.locale.plural_form(count).suffix();
        let formatted = self.count(count);
        self.segments(&format!("{key}.{form}"), values, Some(&formatted))
    }

    /// The segments of `key`: every value of `values` in mono, `count` (when given) as
    /// the plain value of `{count}`.
    fn segments(
        &self,
        key: &str,
        values: &[(&str, &str)],
        count: Option<&str>,
    ) -> Vec<TextSegment> {
        let Some(template) = self.lookup(key) else {
            return vec![TextSegment::plain(key)];
        };
        let spaced = template::typography(template, self.locale);
        let mut segments = Vec::new();
        let mut rest = spaced.as_str();
        while let Some(open) = rest.find('{') {
            let after_open = &rest[open + 1..];
            let Some(close) = after_open.find('}') else {
                break;
            };
            push_segment(&mut segments, &rest[..open], false);
            let name = &after_open[..close];
            match (name, count) {
                ("count", Some(count)) => push_segment(&mut segments, count, false),
                _ => match values.iter().find(|(candidate, _)| *candidate == name) {
                    Some((_, value)) => push_segment(&mut segments, value, true),
                    None => push_segment(&mut segments, "?", false),
                },
            }
            rest = &after_open[close + 1..];
        }
        push_segment(&mut segments, rest, false);
        // Plain neighbours join (the count and the text around it).
        let mut joined: Vec<TextSegment> = Vec::with_capacity(segments.len());
        for segment in segments {
            match joined.last_mut() {
                Some(last) if !last.mono && !segment.mono && count.is_some() => {
                    last.text.push_str(&segment.text);
                }
                _ => joined.push(segment),
            }
        }
        joined
    }

    /// The confirmation of a context switch asked while a dialog or a chain (the Why tab
    /// of the drawer) is open: "Changer de contexte ?", "Quitter `from` pour ouvrir `to` ? Le
    /// dialogue et la chaîne ouverts seront fermés." (the names in mono), "Ouvrir"
    /// (Entrée) and "Annuler" (Échap). The names must already be display-safe
    /// (`kd_api::text::display_safe`): they come from the kubeconfig.
    pub fn context_switch(&self, from: &str, to: &str) -> ContextSwitchText {
        ContextSwitchText {
            title: self.text(keys::CONTEXT_SWITCH_TITLE),
            body: self.text_segments(keys::CONTEXT_SWITCH_BODY, &[("from", from), ("to", to)]),
            confirm: self.text(keys::CONTEXT_SWITCH_CONFIRM),
            cancel: self.text(keys::CONTEXT_SWITCH_CANCEL),
        }
    }

    /// The header line of an access limit, with the right singular or plural: "Vue
    /// limitée à 1 namespace (droits)", "Vue limitée à 3 namespaces (droits)", "non
    /// lisible : droits insuffisants", "1 namespace sur 83 (plafond)". Prefer it to
    /// `text_with(access_limit_key(..))`, which always gives the plural.
    pub fn access_limit(&self, reason: &AccessLimitReason) -> String {
        let key = kd_api::catalog::access_limit_key(reason);
        match reason {
            AccessLimitReason::Rights { namespaces, .. } => {
                let count = u64::try_from(namespaces.len()).unwrap_or(u64::MAX);
                self.text_count(key, count, &[])
            }
            AccessLimitReason::Unreadable { .. } => self.text(key),
            AccessLimitReason::NamespaceCap { tracked, total, .. } => {
                let total = self.count(u64::from(*total));
                self.text_count(key, u64::from(*tracked), &[("total", &total)])
            }
        }
    }

    /// "Vue limitée à n namespaces (droits)" of an empty table, singular for 0 and 1.
    pub fn limited_view(&self, namespaces: u64) -> String {
        self.text_count(keys::EMPTY_LIMITED_VIEW, namespaces, &[])
    }
}

/// One part of a line cut by [`Catalog::text_segments`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSegment {
    /// The text.
    pub text: String,
    /// Drawn in mono: a placeholder value (a context or object name).
    pub mono: bool,
}

impl TextSegment {
    fn plain(text: &str) -> Self {
        TextSegment {
            text: text.to_string(),
            mono: false,
        }
    }
}

/// Adds a segment unless it is empty.
fn push_segment(segments: &mut Vec<TextSegment>, text: &str, mono: bool) {
    if !text.is_empty() {
        segments.push(TextSegment {
            text: text.to_string(),
            mono,
        });
    }
}

/// Joins segments back into one line (accessible names, tests).
pub fn joined_segments(segments: &[TextSegment]) -> String {
    segments
        .iter()
        .map(|segment| segment.text.as_str())
        .collect()
}

/// The texts of the context switch confirmation ([`Catalog::context_switch`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSwitchText {
    /// "Changer de contexte ?".
    pub title: String,
    /// The body, the two context names as mono segments.
    pub body: Vec<TextSegment>,
    /// "Ouvrir" (Entrée).
    pub confirm: String,
    /// "Annuler" (Échap).
    pub cancel: String,
}

/// The parameters used to render a chain node: its own, plus `version` for an undecoded
/// object.
pub(crate) fn node_params(node: &ChainNode) -> Params {
    let mut params = node.params.clone();
    if let Some(version) = &node.undecoded_version {
        params.insert(param::VERSION.to_string(), version.clone());
    }
    params
}

/// Whether a chain is the S4 case: a Pod start whose own state is healthy, and tracks
/// that are all warnings ("Ce Pod est Ready, avec un avertissement").
fn is_ready_with_warning(document: &ChainDocument) -> bool {
    if document.start.kind != Kind::Pod || document.outcome != ChainOutcome::Anomaly {
        return false;
    }
    let start_is_healthy = document
        .nodes
        .iter()
        .find(|node| node.object == document.start)
        .is_some_and(|node| node.reason == Code::ReasonHealthy);
    let only_warnings = !document.tracks.is_empty()
        && document
            .tracks
            .iter()
            .all(|track| track.severity == TrackSeverity::Warning);
    start_is_healthy && only_warnings
}

/// The Kubernetes kind a node shows: the real kind of an owner (`ReplicaSet`), else
/// the kind of its key.
pub fn node_kind_name(node: &ChainNode) -> &str {
    match (&node.owner_kind, node.object.kind) {
        (Some(owner_kind), Kind::Owner) => owner_kind,
        _ => node.object.kind.as_str(),
    }
}

/// The plural of a Kubernetes kind for group lines ("50 Pods"). Kinds are never
/// translated; owners and objects of another kind have no Kubernetes kind and read in
/// `locale` ([`keys::CHAIN_KIND_PLURAL_OWNER`], [`keys::CHAIN_KIND_PLURAL_RESOURCE`]).
pub fn kind_plural(kind: Kind, locale: Locale) -> &'static str {
    let word = |key: &'static str| strings::lookup(locale, key).unwrap_or(key);
    match kind {
        Kind::Pod => "Pods",
        Kind::ExternalSecret => "ExternalSecrets",
        Kind::SecretStore => "SecretStores",
        Kind::ClusterSecretStore => "ClusterSecretStores",
        Kind::Secret => "Secrets",
        Kind::ConfigMap => "ConfigMaps",
        Kind::Event => "Events",
        Kind::Owner => word(keys::CHAIN_KIND_PLURAL_OWNER),
        Kind::Resource(_) => word(keys::CHAIN_KIND_PLURAL_RESOURCE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::chain::{Certainty, NodeRole, SiblingGroup, StatusCount};
    use kd_api::freshness::AbsenceProof;

    /// 2026-11-14T18:31:00Z.
    const NOW: UnixMillis = 1_794_681_060_000;
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;

    fn catalog() -> Catalog {
        Catalog::french_utc()
    }

    fn params(pairs: &[(&str, &str)]) -> Params {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    /// "Helm release" is no kind of Kubernetes: a sentence names it in its language.
    #[test]
    fn a_message_names_a_release_in_its_language() {
        let release = params(&[("kind", kd_api::helm::KIND_NAME), ("name", "web")]);
        for (locale, said) in [
            (Locale::En, "Helm release web"),
            (Locale::Fr, "Release Helm web"),
            (Locale::Es, "Release de Helm web"),
            (Locale::De, "Helm-Release web"),
            (Locale::Pt, "Release do Helm web"),
        ] {
            let catalog = catalog().with_locale(locale);
            let message = catalog.message(Code::ProtectedInvalidTarget, &release, NOW);
            assert!(message.contains(said), "{locale}: {message}");
        }
    }

    #[test]
    fn messages_pick_the_most_precise_template() {
        let catalog = catalog();
        let with_namespace = params(&[("kind", "Secret"), ("namespace", "payments")]);
        assert_eq!(
            catalog.message(Code::WatchError, &with_namespace, NOW),
            "La surveillance des objets Secret de payments a échoué"
        );
        let without = params(&[("kind", "Pod")]);
        assert_eq!(
            catalog.message(Code::WatchError, &without, NOW),
            "La surveillance des objets Pod a échoué"
        );
        assert_eq!(
            catalog.action(Code::WatchError, &without, NOW).as_deref(),
            Some("Nouvelle tentative automatique")
        );
        assert_eq!(catalog.action(Code::ReasonSynced, &without, NOW), None);
    }

    /// What tries again by itself is a watch: nothing else promises it.
    #[test]
    fn what_is_asked_once_promises_no_new_try() {
        let catalog = catalog();
        let none = params(&[]);
        for (code, promise) in [
            (Code::WatchError, "Nouvelle tentative automatique"),
            (Code::WatchUnreachable, "Nouvelle tentative automatique"),
            (Code::WatchThrottled, "reprennent d'elles-mêmes"),
        ] {
            let action = catalog.action(code, &none, NOW).expect("of the watch");
            assert!(action.contains(promise), "{code}: {action}");
            assert_eq!(catalog.action_once(code, &none, NOW), None, "{code}");
        }
        for code in [Code::WatchProxyFailed, Code::AuthTlsFailed] {
            let action = catalog.action(code, &none, NOW);
            assert!(action.is_some(), "{code}");
            assert_eq!(catalog.action_once(code, &none, NOW), action);
        }
    }

    /// Nobody is sent to a kubelet message that is not there.
    #[test]
    fn a_cause_without_a_message_names_the_state() {
        for locale in Locale::ALL {
            let catalog = Catalog::new(locale);
            let say = |pairs: &[(&str, &str)]| {
                catalog.message(Code::RuleCauseUntracked, &params(pairs), NOW)
            };
            assert!(say(&[]).contains("kubelet"), "{locale:?}");
            assert!(say(&[("container", "api")]).contains("kubelet"));
            let ended = [
                ("container", "api"),
                ("status", "OOMKilled"),
                ("exit_code", "137"),
            ];
            let text = say(&ended);
            for (_, value) in ended {
                assert!(text.contains(value), "{locale:?}: {text}");
            }
            assert!(!text.contains("kubelet"), "{locale:?}: {text}");
            let text = say(&[("container", "api"), ("status", "Terminating")]);
            assert!(text.contains("Terminating"), "{locale:?}: {text}");
            assert!(!text.contains("kubelet"), "{locale:?}: {text}");
        }
    }

    #[test]
    fn time_parameters_are_rendered_as_times() {
        let catalog = catalog();
        let at = (NOW - HOUR).to_string();
        let rendered = catalog.message(Code::StoreIo, &params(&[("at", &at)]), NOW);
        assert_eq!(
            rendered,
            "Erreur d'écriture du cache local à 17:31\u{a0}: mode mémoire"
        );
        let yesterday = (NOW - DAY).to_string();
        let rendered = catalog.message(Code::StoreIo, &params(&[("at", &yesterday)]), NOW);
        assert!(rendered.contains("13/11 18:31"), "{rendered}");
    }

    #[test]
    fn fixes_complete_the_can_i_command() {
        let catalog = catalog();
        let fix = Fix {
            track: 0,
            code: Code::FixCheckCanI,
            params: params(&[
                ("verb", "get"),
                ("resource", "secrets"),
                ("namespace", "payments"),
            ]),
        };
        assert_eq!(
            catalog.fix_text(&fix, Some("kind-kwok"), NOW),
            "kubectl auth can-i get secrets -n payments --context kind-kwok"
        );
        assert_eq!(
            catalog.fix_text(&fix, None, NOW),
            "kubectl auth can-i get secrets -n payments"
        );
    }

    #[test]
    fn freshness_badges_match_the_plan() {
        let catalog = catalog();
        let today = NOW - HOUR;
        let yesterday = NOW - DAY;
        let badge = |freshness: Freshness| catalog.freshness_badge(&freshness, NOW);
        assert_eq!(badge(Freshness::Live), "live");
        assert_eq!(badge(Freshness::Cache { at: today }), "cache 17:31");
        assert_eq!(
            badge(Freshness::Cache { at: yesterday }),
            "cache 13/11 18:31"
        );
        assert_eq!(
            badge(Freshness::PossiblyStale { last_proof: today }),
            "possiblement périmé (17:31)"
        );
        assert_eq!(
            badge(Freshness::Forbidden { at: today }),
            "non lisible (403)"
        );
        assert_eq!(
            badge(Freshness::Absent {
                proof: AbsenceProof::Get { verified_at: today }
            }),
            "absent (404)"
        );
        assert_eq!(
            badge(Freshness::Absent {
                proof: AbsenceProof::CachedList { list_at: today }
            }),
            "absent (404) · cache 17:31"
        );
        assert_eq!(
            badge(Freshness::AbsentUnconfirmed { list_at: None }),
            "absent\u{a0}?"
        );
        assert_eq!(badge(Freshness::Untracked), "non suivi");
        assert_eq!(catalog.badge_if_not_live(&Freshness::Live, NOW), None);
    }

    #[test]
    fn chain_nodes_and_edges_render_their_codes() {
        let catalog = catalog();
        let node = ChainNode {
            id: 0,
            object: ObjectKey::namespaced(Kind::Secret, "payments", "db-credentials"),
            owner_kind: None,
            role: NodeRole::Cause,
            certainty: Certainty::Certain,
            reason: Code::ReasonKeyAbsent,
            rule: Some(Code::RuleKeyMissingSyncFailed),
            params: params(&[("key", "password")]),
            raw_message: None,
            message_at: None,
            condition_reason: None,
            freshness: Freshness::Cache { at: NOW - HOUR },
            undecoded_version: None,
            group: None,
        };
        assert_eq!(
            catalog.node_sentence(&node, NOW),
            "La clé password est absente\u{a0}: la synchro de l'ExternalSecret qui l'écrit est en échec"
        );
        assert_eq!(catalog.node_label(&node, NOW), "clé absente");
        assert_eq!(
            catalog.node_badge(&node, NOW).as_deref(),
            Some("cache 17:31")
        );
        let edge = ChainEdge {
            from: 1,
            to: 0,
            code: Code::EdgeSecretKeyRef,
            key: Some("password".to_string()),
            container: Some("app".to_string()),
            optional: true,
        };
        assert_eq!(
            catalog.edge_label(&edge),
            "lit la clé password via secretKeyRef (optionnelle)"
        );
    }

    #[test]
    fn chain_titles_and_groups() {
        let catalog = catalog();
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        assert_eq!(
            catalog.start_heading(&pod).joined(),
            "Pourquoi api-0 n'est pas Ready\u{a0}?"
        );
        let group = SiblingGroup {
            id: 0,
            members: (0..50).collect(),
            counts: vec![
                StatusCount {
                    status: "Running".to_string(),
                    count: 47,
                },
                StatusCount {
                    status: "CreateContainerConfigError".to_string(),
                    count: 3,
                },
            ],
        };
        assert_eq!(
            catalog.sibling_summary(&group, Kind::Pod),
            "50 Pods · 47 Running, 3 CreateContainerConfigError"
        );
        assert_eq!(catalog.other_leads(2), "Autres pistes (2)");
        let label = GlobalLabel {
            all_live: false,
            based_on: Some(NOW - HOUR),
            conclusion_updated_at: Some(NOW),
        };
        assert_eq!(
            catalog.global_label(&label, NOW),
            "d'après l'état de 17:31 · Conclusion mise à jour à 18:31"
        );
    }

    /// A node of `kind`, live, without message.
    fn node(id: u32, object: ObjectKey, role: NodeRole, reason: Code) -> ChainNode {
        ChainNode {
            id,
            object,
            owner_kind: None,
            role,
            certainty: Certainty::Certain,
            reason,
            rule: None,
            params: Params::new(),
            raw_message: None,
            message_at: None,
            condition_reason: None,
            freshness: Freshness::Live,
            undecoded_version: None,
            group: None,
        }
    }

    /// A Pod chain: Secret (cause) and Pod (start), one track of `severity`; the Pod
    /// state is `pod_reason`.
    fn pod_document(pod_reason: Code, severity: TrackSeverity) -> ChainDocument {
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "worker-0");
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "session-keys");
        let mut cause = node(0, secret, NodeRole::Cause, Code::ReasonHealthy);
        cause.rule = Some(Code::RuleSecretStale);
        ChainDocument {
            schema_version: kd_api::chain::CHAIN_SCHEMA_VERSION,
            start: pod.clone(),
            computed_at: NOW,
            outcome: ChainOutcome::Anomaly,
            nodes: vec![cause, node(1, pod, NodeRole::Start, pod_reason)],
            edges: Vec::new(),
            tracks: vec![ChainTrack {
                id: 0,
                rule: Code::RuleSecretStale,
                severity,
                certainty: Certainty::Certain,
                dated: false,
                nodes: vec![0, 1],
            }],
            groups: Vec::new(),
            fixes: Vec::new(),
            label: GlobalLabel {
                all_live: true,
                based_on: None,
                conclusion_updated_at: None,
            },
        }
    }

    #[test]
    fn chain_headings_give_the_name_in_mono_and_the_s4_title() {
        let catalog = catalog();
        let failing = pod_document(Code::ReasonCreateContainerConfigError, TrackSeverity::Error);
        let heading = catalog.chain_heading(&failing);
        assert_eq!(heading.before, "Pourquoi ");
        assert_eq!(heading.mono, "worker-0");
        assert_eq!(heading.after, " n'est pas Ready\u{a0}?");
        assert_eq!(
            heading.joined(),
            catalog.start_heading(&failing.start).joined()
        );
        let stale = pod_document(Code::ReasonHealthy, TrackSeverity::Warning);
        let heading = catalog.chain_heading(&stale);
        assert_eq!(heading.joined(), "Ce Pod est Ready, avec un avertissement");
        assert!(heading.mono.is_empty() && heading.after.is_empty());
        // A failing Pod with a warning track only keeps the question.
        let not_ready = pod_document(Code::ReasonPodNotReady, TrackSeverity::Warning);
        assert_eq!(catalog.chain_heading(&not_ready).mono, "worker-0");
        let mut external_secret = failing.clone();
        external_secret.start = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db");
        let heading = catalog.chain_heading(&external_secret);
        assert_eq!(
            (
                heading.before.as_str(),
                heading.mono.as_str(),
                heading.after.as_str()
            ),
            ("Pourquoi ", "db", " échoue\u{a0}?")
        );
    }

    #[test]
    fn groups_open_buttons_and_tracks() {
        let catalog = catalog();
        assert_eq!(catalog.group_hidden(1), "1 masqué");
        assert_eq!(catalog.group_hidden(2), "2 masqués");
        assert_eq!(catalog.open_kind("SecretStore"), "Ouvrir le SecretStore");
        assert_eq!(
            catalog.open_kind("ExternalSecret"),
            "Ouvrir l'ExternalSecret"
        );
        assert_eq!(
            catalog.open_kind("CertificateRequest"),
            "Ouvrir la CertificateRequest"
        );
        assert_eq!(catalog.open_button(None), "Ouvrir");
        let mut owner = node(
            0,
            ObjectKey::namespaced(Kind::Owner, "payments", "api-7d9f8c6b5"),
            NodeRole::Link,
            Code::ReasonPodNotReady,
        );
        owner.owner_kind = Some("ReplicaSet".to_string());
        assert_eq!(catalog.open_button(Some(&owner)), "Ouvrir le ReplicaSet");
        let document = pod_document(Code::ReasonHealthy, TrackSeverity::Warning);
        let sentence = catalog.track_sentence(&document, &document.tracks[0], NOW);
        assert_eq!(
            sentence,
            catalog.message(Code::RuleSecretStale, &Params::new(), NOW)
        );
        assert!(!sentence.is_empty());
    }

    #[test]
    fn raw_box_head_prefers_the_condition_reason() {
        let catalog = catalog();
        let mut store = node(
            0,
            ObjectKey::namespaced(Kind::SecretStore, "payments", "vault-backend"),
            NodeRole::Cause,
            Code::ReasonStoreNotReady,
        );
        let label = catalog.node_label(&store, NOW);
        assert_eq!(catalog.raw_box_head(&store, NOW), label);
        store.message_at = Some(NOW - HOUR);
        assert_eq!(
            catalog.raw_box_head(&store, NOW),
            format!("{label} · 17:31")
        );
        store.condition_reason = Some("Invalid\u{202E}ProviderConfig".to_string());
        assert_eq!(
            catalog.raw_box_head(&store, NOW),
            "InvalidProviderConfig · 17:31"
        );
        store.message_at = None;
        assert_eq!(catalog.raw_box_head(&store, NOW), "InvalidProviderConfig");
    }

    #[test]
    fn picker_and_key_hints() {
        let catalog = catalog();
        let sub =
            catalog.text_count_segments(keys::CONTEXT_FROM_FILE, 5, &[("path", "~/.kube/config")]);
        assert_eq!(joined_segments(&sub), "5 contextes dans ~/.kube/config.");
        let mono: Vec<&str> = sub
            .iter()
            .filter(|segment| segment.mono)
            .map(|segment| segment.text.as_str())
            .collect();
        assert_eq!(mono, ["~/.kube/config"]);
        let one = catalog.text_count_segments(keys::CONTEXT_FROM_FILE, 1, &[("path", "a")]);
        assert_eq!(joined_segments(&one), "1 contexte dans a.");
        let files = catalog.text_count(keys::CONTEXT_FILE_COUNT, 3, &[]);
        assert_eq!(files, "3 fichiers kubeconfig");
        assert_eq!(
            joined_segments(&catalog.text_count_segments(
                keys::CONTEXT_FROM_FILES,
                12,
                &[("files", &files)]
            )),
            "12 contextes dans 3 fichiers kubeconfig."
        );
        // The footer, then the one of a line of the files box.
        let hints = [keys::HINT_NAVIGATE, keys::HINT_OPEN, keys::HINT_FORGET];
        let hints = hints.map(|key| catalog.text(key));
        assert_eq!(hints, ["naviguer", "ouvrir", "oublier"]);
    }

    /// "Last opened" by local calendar day: today, yesterday, 2 to 6 days, then the
    /// date; never.
    #[test]
    fn last_opened_reads_by_calendar_day() {
        let catalog = catalog();
        // 2026-11-24 10:00 UTC.
        let now = 1_795_514_400_000;
        let day = 24 * 3_600_000;
        assert_eq!(catalog.last_opened(Some(now - 60_000), now), "aujourd'hui");
        // 23:30 the day before is yesterday, even 10 h 30 earlier.
        assert_eq!(
            catalog.last_opened(Some(now - 10 * 3_600_000 - 30 * 60_000), now),
            "hier"
        );
        assert_eq!(
            catalog.last_opened(Some(now - 3 * day), now),
            "il y a 3 jours"
        );
        assert_eq!(
            catalog.last_opened(Some(now - 6 * day), now),
            "il y a 6 jours"
        );
        assert_eq!(catalog.last_opened(Some(now - 7 * day), now), "17/11");
        assert_eq!(catalog.last_opened(None, now), "jamais");
        assert_eq!(catalog.last_opened(Some(now + day), now), "aujourd'hui");
        let english = catalog.with_locale(Locale::En);
        assert_eq!(english.last_opened(Some(now - day), now), "yesterday");
        assert_eq!(english.last_opened(Some(now - 2 * day), now), "2 days ago");
        assert_eq!(english.last_opened(Some(now - 7 * day), now), "Nov 17");
        assert_eq!(english.last_opened(None, now), "never");
    }

    #[test]
    fn text_parts_cut_around_one_placeholder() {
        let catalog = catalog();
        let parts = catalog.text_parts(keys::CHAIN_START_DELETED, "name", "api-0");
        assert_eq!(parts.before, "");
        assert_eq!(parts.mono, "api-0");
        assert_eq!(parts.after, " supprimé à ?");
        let none = catalog.text_parts(keys::CHAIN_ROOT_CAUSE, "name", "x");
        assert_eq!(none.joined(), "Cause racine");
        assert_eq!(
            catalog.text_parts("no.such.key", "name", "x").before,
            "no.such.key"
        );
    }

    #[test]
    fn tables_and_charts() {
        let catalog = catalog();
        assert_eq!(catalog.column(SortColumn::LastSuccess), "Dernière réussite");
        assert_eq!(catalog.eso_state(EsoSyncState::Late), "En retard");
        assert_eq!(catalog.ready(ReadyCount { ready: 1, total: 2 }), "1/2");
        assert_eq!(catalog.last_success(None, NOW), "jamais");
        assert_eq!(
            catalog.pending_updates(1),
            "1 mise à jour · R pour réordonner"
        );
        assert_eq!(
            catalog.pending_updates(12),
            "12 mises à jour · R pour réordonner"
        );
        assert_eq!(
            catalog.list_progress(12_000, Some(50_000)),
            "12\u{a0}000 / ~50\u{a0}000"
        );
        assert_eq!(catalog.header_resync(12_000, 50_000), "resync 12k/50k");
        assert_eq!(
            catalog.filter_no_result("xyz"),
            "Aucun résultat pour «\u{a0}xyz\u{a0}»"
        );
        assert_eq!(
            catalog.text(keys::CHART_LEGEND_FAILURE_WINDOW),
            "Fenêtre d'échec"
        );
        assert_eq!(catalog.text("no.such.key"), "no.such.key");
    }

    #[test]
    fn the_sort_chip_names_the_order() {
        let catalog = Catalog::french_utc();
        assert_eq!(
            catalog.sort_label(SortSpec::default()),
            "Tri\u{a0}: gravité, namespace, nom"
        );
        let by_name = SortSpec {
            column: SortColumn::Name,
            direction: SortDirection::Ascending,
        };
        assert_eq!(catalog.sort_label(by_name), "Tri\u{a0}: nom ↑");
        assert_eq!(
            catalog.sort_label_short(SortSpec::default()),
            "Tri\u{a0}: gravité"
        );
        assert_eq!(catalog.sort_label_short(by_name), "Tri\u{a0}: nom ↑");
    }

    #[test]
    fn the_german_sort_chip_keeps_the_capitals_of_nouns() {
        let catalog = Catalog::french_utc().with_locale(Locale::De);
        for (column, label) in [
            (SortColumn::Name, "Sortiert nach Name ↑"),
            (SortColumn::Memory, "Sortiert nach Speicher ↑"),
        ] {
            let sort = SortSpec {
                column,
                direction: SortDirection::Ascending,
            };
            assert_eq!(catalog.sort_label(sort), label);
        }
    }

    #[test]
    fn local_time_zone_shifts_times() {
        let paris = Catalog::french_with_offset_hours(1);
        assert_eq!(paris.time(NOW), "19:31");
        assert_eq!(paris.minute_of_day(NOW), 19 * 60 + 31);
    }
}
