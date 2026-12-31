//! The texts of the page "Compliance", of the detail of a rule and of the popups of its changes
//! (X11 to X20 of `docs/behaviour.md`).

use kd_api::compliance::{PolicyMode, PolicyOrder};

/// The keys, each with its English text.
pub mod keys {
    /// "Compliance".
    pub const TITLE: &str = "compliance.title";
    /// "The rules, or who breaks them".
    pub const TABS: &str = "compliance.tabs";
    /// "Rules".
    pub const TAB_RULES: &str = "compliance.tab.rules";
    /// "Who breaks them".
    pub const TAB_WHO: &str = "compliance.tab.who";
    /// "All".
    pub const KEEP_ALL: &str = "compliance.keep.all";
    /// "Blocking".
    pub const KEEP_BLOCK: &str = "compliance.keep.block";
    /// "Warning".
    pub const KEEP_WARN: &str = "compliance.keep.warn";
    /// "Observing".
    pub const KEEP_OBSERVE: &str = "compliance.keep.observe";
    /// "New rule…".
    pub const NEW: &str = "compliance.new";
    /// "Reading the rules…".
    pub const READING: &str = "compliance.reading";
    /// "Read the rules again".
    pub const REFRESH: &str = "compliance.refresh";
    /// "Blocks".
    pub const MODE_BLOCK: &str = "compliance.mode.block";
    /// "Blocks in part".
    pub const MODE_BLOCK_PART: &str = "compliance.mode.block_part";
    /// "Warns".
    pub const MODE_WARN: &str = "compliance.mode.warn";
    /// "Warns in part".
    pub const MODE_WARN_PART: &str = "compliance.mode.warn_part";
    /// "Observes".
    pub const MODE_OBSERVE: &str = "compliance.mode.observe";
    /// "Changes".
    pub const DOES_CHANGES: &str = "compliance.does.changes";
    /// "Creates".
    pub const DOES_CREATES: &str = "compliance.does.creates";
    /// "Deletes".
    pub const DOES_DELETES: &str = "compliance.does.deletes";
    /// "Not ready".
    pub const NOT_READY: &str = "compliance.not_ready";
    /// "No longer applied".
    pub const NOT_APPLIED: &str = "compliance.not_applied";
    /// "Mode".
    pub const COL_MODE: &str = "compliance.col.mode";
    /// "How many".
    pub const COL_COUNT: &str = "compliance.col.count";
    /// "Exceptions".
    pub const COL_EXCEPTIONS: &str = "compliance.col.exceptions";
    /// "Object": a workload most often, or what no workload made.
    pub const COL_WORKLOAD: &str = "compliance.col.workload";
    /// "The rules it breaks".
    pub const COL_BREAKS: &str = "compliance.col.breaks";
    /// "objects" (counted).
    pub const UNIT_OBJECTS: &str = "compliance.unit.objects";
    /// "violations" (counted).
    pub const UNIT_VIOLATIONS: &str = "compliance.unit.violations";
    /// "rules" (counted).
    pub const UNIT_RULES: &str = "compliance.unit.rules";
    /// "{count} listed" (counted).
    pub const LISTED: &str = "compliance.listed";
    /// "Without a namespace".
    pub const SEC_CLUSTER: &str = "compliance.section.cluster";
    /// "Not respected".
    pub const SEC_BROKEN: &str = "compliance.section.broken";
    /// "Not ready or not applied".
    pub const SEC_OFF: &str = "compliance.section.off";
    /// "Not known".
    pub const SEC_UNKNOWN: &str = "compliance.section.unknown";
    /// "Respected".
    pub const SEC_RESPECTED: &str = "compliance.section.respected";
    /// "Changing or creating objects".
    pub const FOLD_CHANGES: &str = "compliance.fold.changes";
    /// "nothing to respect, so no mode".
    pub const FOLD_CHANGES_TEXT: &str = "compliance.fold.changes_text";
    /// "Checks of Trivy".
    pub const FOLD_CHECKS: &str = "compliance.fold.checks";
    /// "Trivy only reports: these checks have no mode and no exception, and are not managed from
    /// here".
    pub const FOLD_CHECKS_TEXT: &str = "compliance.fold.checks_text";
    /// "Rules of other tools".
    pub const FOLD_OTHERS: &str = "compliance.fold.others";
    /// "broken by the reports, and not managed from here".
    pub const FOLD_OTHERS_TEXT: &str = "compliance.fold.others_text";
    /// "{count} rules are not respected: {modes}" (counted).
    pub const LEDE_BROKEN: &str = "compliance.lede.broken";
    /// "{count} block" (counted).
    pub const FEW_BLOCK: &str = "compliance.few.block";
    /// "{count} warn" (counted).
    pub const FEW_WARN: &str = "compliance.few.warn";
    /// "{count} observe" (counted).
    pub const FEW_OBSERVE: &str = "compliance.few.observe";
    /// "{count} in modes of their own" (counted).
    pub const FEW_OTHER: &str = "compliance.few.other";
    /// "{count} rules were checked, and all are respected" (counted).
    pub const LEDE_RESPECTED: &str = "compliance.lede.respected";
    /// "Nobody can say yet who breaks the rules".
    pub const LEDE_UNKNOWN: &str = "compliance.lede.unknown";
    /// "No report speaks of {namespace}": every one is read (counted, the namespaces picked).
    pub const LEDE_NO_REPORT: &str = "compliance.lede.no_report";
    /// "No rule here yet".
    pub const LEDE_NONE: &str = "compliance.lede.none";
    /// "The rules could not be read".
    pub const LEDE_UNREADABLE: &str = "compliance.lede.unreadable";
    /// "{count} objects break at least one rule" (counted): a rule can be about a ConfigMap.
    pub const LEDE_WHO: &str = "compliance.lede.who";
    /// "{what}, in {count} namespaces" (counted).
    pub const IN_NAMESPACES: &str = "compliance.lede.in_namespaces";
    /// "No report says that something here breaks a rule".
    pub const LEDE_WHO_NONE: &str = "compliance.lede.who_none";
    /// "{count} rules of {tools}." (counted).
    pub const FACT_RULES: &str = "compliance.fact.rules";
    /// "{first} and {second}".
    pub const AND: &str = "compliance.and";
    /// "Every report is read.".
    pub const FACT_ALL_READ: &str = "compliance.fact.all_read";
    /// "The part of {tool} that sees what comes does not run: its rules check nothing new.".
    pub const FACT_GUARD: &str = "compliance.fact.guard";
    /// "The part of {tool} that looks at what exists does not run: its numbers are from before.".
    pub const FACT_LOOKS: &str = "compliance.fact.looks";
    /// "Kyverno {version} no longer applies {count} rules of kyverno.io: they do nothing until
    /// they are written again in policies.kyverno.io." (counted).
    pub const FACT_NOT_APPLIED: &str = "compliance.fact.not_applied";
    /// "For each object, what blocks comes first.".
    pub const FACT_ORDER: &str = "compliance.fact.order";
    /// "Gatekeeper lists only a part of the violations of each rule: objects can be missing.".
    pub const FACT_CUT: &str = "compliance.fact.cut";
    /// "being read…".
    pub const UNKNOWN_READING: &str = "compliance.unknown.reading";
    /// "nothing to respect".
    pub const UNKNOWN_NOTHING: &str = "compliance.unknown.nothing";
    /// "Kyverno no longer applies the rules of kyverno.io".
    pub const UNKNOWN_NOT_APPLIED: &str = "compliance.unknown.not_applied";
    /// "its engine says it is not ready".
    pub const UNKNOWN_NOT_READY: &str = "compliance.unknown.not_ready";
    /// "checked only when an object arrives".
    pub const UNKNOWN_NO_BACKGROUND: &str = "compliance.unknown.no_background";
    /// "the audit has not looked at it yet".
    pub const UNKNOWN_NEVER_AUDITED: &str = "compliance.unknown.never_audited";
    /// "its engine could not check everything".
    pub const UNKNOWN_NOT_CHECKED: &str = "compliance.unknown.not_checked";
    /// "no report speaks of it".
    pub const UNKNOWN_NO_REPORT: &str = "compliance.unknown.no_report";
    /// "the reports only speak of objects left out".
    pub const UNKNOWN_SKIPPED: &str = "compliance.unknown.skipped";
    /// "some reports are not read yet".
    pub const UNKNOWN_NOT_ALL_READ: &str = "compliance.unknown.not_all_read";
    /// "none listed here, and the list is cut".
    pub const UNKNOWN_LIST_CUT: &str = "compliance.unknown.list_cut";
    /// "this cluster keeps no report".
    pub const UNKNOWN_NO_REPORTS: &str = "compliance.unknown.no_reports";
    /// "the reports could not be read".
    pub const UNKNOWN_UNREAD: &str = "compliance.unknown.unread";
    /// "No rule here has this mode.".
    pub const NO_RULE_LEFT: &str = "compliance.no_rule_left";
    /// "Gatekeeper counts violations, not objects.".
    pub const LIMIT_COUNTS: &str = "compliance.limit.counts";
    /// "The ValidatingAdmissionPolicies of Kubernetes are not shown.".
    pub const LIMIT_NATIVE: &str = "compliance.limit.native";
    /// "{count} more rules are not shown: pick a namespace." (counted).
    pub const LIMIT_ROWS: &str = "compliance.limit.rows";
    /// "{count} more objects are not shown: pick a namespace." (counted).
    pub const LIMIT_DEBTORS: &str = "compliance.limit.debtors";
    /// "This page shows the rules of Kyverno and Gatekeeper, and who breaks them".
    pub const EMPTY: &str = "compliance.empty.title";
    /// "This cluster has neither: there is nothing to read. The app installs nothing.".
    pub const EMPTY_NOTE: &str = "compliance.empty.note";
    /// "The cluster did not say what it serves: whether it has one of them is not known.".
    pub const EMPTY_UNKNOWN: &str = "compliance.empty.unknown";
    /// "Rules not read ({resource}).".
    pub const GAP_RULES: &str = "compliance.gap.rules";
    /// "Exceptions not read ({resource}).".
    pub const GAP_EXCEPTIONS: &str = "compliance.gap.exceptions";
    /// "Models of Gatekeeper not read ({resource}).".
    pub const GAP_TEMPLATES: &str = "compliance.gap.templates";
    /// "Version and settings of the engines not read ({resource}).".
    pub const GAP_ENGINES: &str = "compliance.gap.engines";
    /// "Reports not read ({resource}).".
    pub const GAP_REPORTS: &str = "compliance.gap.reports";
    /// "{count} objects do not respect it." (counted).
    pub const RULE_OBJECTS: &str = "compliance.rule.objects";
    /// "{count} violations at the last audit." (counted).
    pub const RULE_VIOLATIONS: &str = "compliance.rule.violations";
    /// "Everything it checked respects it.".
    pub const RULE_RESPECTED: &str = "compliance.rule.respected";
    /// "In the reports read, {count} objects were not checked: its engine left them out."
    /// (counted).
    pub const RULE_SKIPPED: &str = "compliance.rule.skipped";
    /// The same with what left them out: "the exception {name} left them out." (counted).
    pub const RULE_SKIPPED_EXCEPT: &str = "compliance.rule.skipped_except";
    /// The same: "the exception {name} left them out, though its end has passed." (counted).
    pub const RULE_SKIPPED_ENDED: &str = "compliance.rule.skipped_ended";
    /// "Nobody knows who breaks it: {why}.".
    pub const RULE_UNKNOWN: &str = "compliance.rule.unknown";
    /// "It blocks: what does not respect it is refused.".
    pub const NOW_BLOCK: &str = "compliance.rule.now.block";
    /// "Its parts do not all have the same mode.".
    pub const NOW_PART: &str = "compliance.rule.now.part";
    /// "It warns: nothing is refused, and whoever sends the object reads a warning.".
    pub const NOW_WARN: &str = "compliance.rule.now.warn";
    /// "It observes: nothing is refused.".
    pub const NOW_OBSERVE: &str = "compliance.rule.now.observe";
    /// "Its mode is {mode}: the app does not know it.".
    pub const NOW_OTHER: &str = "compliance.rule.now.other";
    /// "It changes objects as they come: there is nothing to respect.".
    pub const NOW_CHANGES: &str = "compliance.rule.now.changes";
    /// "It creates other objects: there is nothing to respect.".
    pub const NOW_CREATES: &str = "compliance.rule.now.creates";
    /// "It deletes objects: there is nothing to respect.".
    pub const NOW_DELETES: &str = "compliance.rule.now.deletes";
    /// "{tool} says that it is not ready, so it may do nothing now: {why}".
    pub const NOW_NOT_READY: &str = "compliance.rule.now.not_ready";
    /// "It does nothing: this version of Kyverno no longer applies the rules of kyverno.io. Write
    /// it again in policies.kyverno.io.".
    pub const NOW_NOT_APPLIED: &str = "compliance.rule.now.not_applied";
    /// "Not checked".
    pub const SEC_UNCHECKED: &str = "compliance.rule.sec.unchecked";
    /// "Not respecting it".
    pub const SEC_OBJECTS: &str = "compliance.rule.sec.objects";
    /// "What {tool} says".
    pub const SAYS_OF: &str = "compliance.rule.says_of";
    /// "What it looks at".
    pub const SEC_TARGETS: &str = "compliance.rule.sec.targets";
    /// "Types".
    pub const TARGET_KINDS: &str = "compliance.rule.target.kinds";
    /// "Namespaces".
    pub const TARGET_NAMESPACES: &str = "compliance.rule.target.namespaces";
    /// "all".
    pub const TARGET_ALL: &str = "compliance.rule.target.all";
    /// "picked by their labels".
    pub const TARGET_LABELS: &str = "compliance.rule.target.labels";
    /// "all but {names}".
    pub const TARGET_BUT: &str = "compliance.rule.target.but";
    /// "{only}, but not {names}".
    pub const TARGET_ONLY_BUT: &str = "compliance.rule.target.only_but";
    /// "Other conditions narrow it: its YAML says them.".
    pub const TARGET_NARROWED: &str = "compliance.rule.target.narrowed";
    /// "Its parts".
    pub const SEC_PARTS: &str = "compliance.rule.sec.parts";
    /// "{mode} in {namespaces}".
    pub const OVERRIDE: &str = "compliance.rule.override";
    /// "namespaces picked by their labels".
    pub const OVERRIDE_LABELS: &str = "compliance.rule.override_labels";
    /// "Managed by".
    pub const SEC_MANAGER: &str = "compliance.rule.sec.manager";
    /// "Exceptions".
    pub const SEC_EXCEPTIONS: &str = "compliance.rule.sec.exceptions";
    /// "None.".
    pub const EXC_NONE: &str = "compliance.exception.none";
    /// "the whole namespaces" (counted).
    pub const EXC_NAMESPACE: &str = "compliance.exception.namespace";
    /// "Everything it looks at".
    pub const EXC_EVERYTHING: &str = "compliance.exception.everything";
    /// "What a condition of its YAML says".
    pub const EXC_WRITTEN: &str = "compliance.exception.written";
    /// "Nobody wrote why.".
    pub const EXC_NO_REASON: &str = "compliance.exception.no_reason";
    /// "“{reason}”": what somebody wrote, between the quotes of the language.
    pub const EXC_REASON: &str = "compliance.exception.reason";
    /// "Until {time}.".
    pub const EXC_ENDS: &str = "compliance.exception.ends";
    /// "Does nothing: Kyverno takes no exception on this cluster.".
    pub const EXC_OFF: &str = "compliance.exception.off";
    /// "Does nothing: Kyverno only takes those of the namespace {namespace}.".
    pub const EXC_ELSEWHERE: &str = "compliance.exception.elsewhere";
    /// "Does nothing any more: its end has passed.".
    pub const EXC_ENDED: &str = "compliance.exception.ended";
    /// "Whether it does something is not known: the settings of Kyverno were not read.".
    pub const EXC_UNKNOWN: &str = "compliance.exception.unknown";
    /// "Also for {rules}.".
    pub const EXC_ALSO: &str = "compliance.exception.also";
    /// "Remove…".
    pub const EXC_REMOVE: &str = "compliance.exception.remove";
    /// "Change the mode".
    pub const ACTION_MODE: &str = "compliance.action.mode";
    /// "Make an exception…".
    pub const ACTION_EXCEPT: &str = "compliance.action.except";
    /// "Exception…".
    pub const ROW_EXCEPT: &str = "compliance.action.row_except";
    /// "Block…".
    pub const MENU_BLOCK: &str = "compliance.menu.block";
    /// "refuse what does not respect it".
    pub const MENU_BLOCK_TEXT: &str = "compliance.menu.block_text";
    /// "Warn…".
    pub const MENU_WARN: &str = "compliance.menu.warn";
    /// "let it through, with a warning".
    pub const MENU_WARN_TEXT: &str = "compliance.menu.warn_text";
    /// "Observe…".
    pub const MENU_OBSERVE: &str = "compliance.menu.observe";
    /// "let it through, and note it".
    pub const MENU_OBSERVE_TEXT: &str = "compliance.menu.observe_text";
    /// "now".
    pub const MENU_NOW: &str = "compliance.menu.now";
    /// "It has no mode: it changes, creates or deletes objects.".
    pub const FIXED_NO_MODE: &str = "compliance.fixed.no_mode";
    /// "Kyverno no longer applies it and refuses every change of it. Delete it, or write it again
    /// in policies.kyverno.io.".
    pub const FIXED_NOT_APPLIED: &str = "compliance.fixed.not_applied";
    /// "It has a mode for each place it is applied from: its YAML says which.".
    pub const FIXED_BY_PLACE: &str = "compliance.fixed.by_place";
    /// "It only looks at what exists already: it could block nothing.".
    pub const FIXED_ONLY_LATER: &str = "compliance.fixed.only_later";
    /// "The app does not know its mode: change it in its YAML.".
    pub const FIXED_UNKNOWN: &str = "compliance.fixed.unknown";
    /// "Kyverno takes no exception on this cluster (--enablePolicyException).".
    pub const EXCEPT_OFF: &str = "compliance.except.off";
    /// "Kyverno has no namespace for the exceptions of these rules (--exceptionNamespace).".
    pub const EXCEPT_NO_NAMESPACE: &str = "compliance.except.no_namespace";
    /// "Set to block: {kind} {name}".
    pub const TITLE_BLOCK: &str = "compliance.popup.block.title";
    /// "Set to warn: {kind} {name}".
    pub const TITLE_WARN: &str = "compliance.popup.warn.title";
    /// "Set to observe: {kind} {name}".
    pub const TITLE_OBSERVE: &str = "compliance.popup.observe.title";
    /// "Make an exception: {kind} {name}".
    pub const TITLE_EXCEPT: &str = "compliance.popup.except.title";
    /// "Remove an exception: {kind} {name}".
    pub const TITLE_UNEXCEPT: &str = "compliance.popup.unexcept.title";
    /// "Block".
    pub const SUBMIT_BLOCK: &str = "compliance.popup.block.submit";
    /// "Warn".
    pub const SUBMIT_WARN: &str = "compliance.popup.warn.submit";
    /// "Observe".
    pub const SUBMIT_OBSERVE: &str = "compliance.popup.observe.submit";
    /// "Make the exception".
    pub const SUBMIT_EXCEPT: &str = "compliance.popup.except.submit";
    /// "Remove".
    pub const SUBMIT_UNEXCEPT: &str = "compliance.popup.unexcept.submit";
    /// "It blocks now: {kind} {name}".
    pub const APPLIED_BLOCK: &str = "compliance.popup.block.applied";
    /// "It warns now: {kind} {name}".
    pub const APPLIED_WARN: &str = "compliance.popup.warn.applied";
    /// "It observes now: {kind} {name}".
    pub const APPLIED_OBSERVE: &str = "compliance.popup.observe.applied";
    /// "Exception made: {kind} {name}".
    pub const APPLIED_EXCEPT: &str = "compliance.popup.except.applied";
    /// "Exception removed: {kind} {name}".
    pub const APPLIED_UNEXCEPT: &str = "compliance.popup.unexcept.applied";
    /// "Reading the rule…".
    pub const POPUP_READING: &str = "compliance.popup.reading";
    /// "What runs keeps running. What does not respect it will be refused at its next change, or
    /// when its Pods are made again: a restart, a new version, a drained Node.".
    pub const EFFECT_BLOCK: &str = "compliance.popup.effect.block";
    /// "What runs keeps running, and what breaks it already can still be changed. What is new
    /// will be refused, and so will Pods made again: a restart, a new version, a drained Node.".
    pub const EFFECT_TOLERATES: &str = "compliance.popup.effect.tolerates";
    /// "Nothing is refused: whoever sends an object that does not respect it reads a warning.".
    pub const EFFECT_WARN: &str = "compliance.popup.effect.warn";
    /// "Nothing is refused: what does not respect it is only noted.".
    pub const EFFECT_OBSERVE: &str = "compliance.popup.effect.observe";
    /// "The rule will no longer apply to this {kind} nor to its Pods. The other rules stay.".
    pub const EFFECT_EXCEPT_WORKLOAD: &str = "compliance.popup.effect.except_workload";
    /// "The rule will no longer apply to anything in {namespace}, what comes later included. The
    /// other rules stay.".
    pub const EFFECT_EXCEPT_NAMESPACE: &str = "compliance.popup.effect.except_namespace";
    /// "The rule applies again in {namespace}. If it blocks, what does not respect it will be
    /// refused at its next change.".
    pub const EFFECT_UNEXCEPT: &str = "compliance.popup.effect.unexcept";
    /// "These namespaces keep the mode of their own: {namespaces}.".
    pub const EFFECT_OVERRIDES: &str = "compliance.popup.effect.overrides";
    /// "{count} objects do not respect it today" (counted).
    pub const NOW_REFUSED: &str = "compliance.popup.now.objects";
    /// "{count} violations at the last audit" (counted).
    pub const NOW_VIOLATIONS: &str = "compliance.popup.now.violations";
    /// "Nothing it checked breaks it today.".
    pub const NOW_NONE: &str = "compliance.popup.now.none";
    /// "Nobody knows what it would refuse: {why}.".
    pub const NOW_UNKNOWN: &str = "compliance.popup.now.unknown";
    /// "The settings of Kyverno could not be read: this exception may do nothing.".
    pub const NOTE_PLACE: &str = "compliance.popup.note.place";
    /// "This rule is in the namespace of {tool} itself.".
    pub const NOTE_ENGINE: &str = "compliance.popup.note.engine";
    /// "Argo CD manages this rule: it will put back what is written in Git.".
    pub const NOTE_ARGO: &str = "compliance.popup.note.argo";
    /// "Argo CD manages this rule (Application {name}): it will put back what is written in
    /// Git.".
    pub const NOTE_ARGO_APP: &str = "compliance.popup.note.argo_app";
    /// "Flux manages this rule ({name}): it will put back what is written in Git.".
    pub const NOTE_FLUX: &str = "compliance.popup.note.flux";
    /// "This rule comes from the Helm release {name}: its next upgrade can put back the old
    /// value.".
    pub const NOTE_HELM: &str = "compliance.popup.note.helm";
    /// "Creates".
    pub const ROW_CREATES: &str = "compliance.popup.row.creates";
    /// "Reason".
    pub const ROW_REASON: &str = "compliance.popup.row.reason";
    /// "For".
    pub const ROW_FOR: &str = "compliance.popup.row.for";
    /// "The whole namespace {namespace}".
    pub const PICK_NAMESPACE: &str = "compliance.pick.namespace";
    /// "in the namespace {namespace}, and its Pods".
    pub const PICK_WORKLOAD: &str = "compliance.pick.workload";
    /// "{count} listed objects there do not respect the rule" (counted).
    pub const PICK_COUNT: &str = "compliance.pick.count";
    /// "Name".
    pub const PICK_NAMES: &str = "compliance.pick.names";
    /// "Empty: the whole namespace.".
    pub const PICK_NAME_HELP: &str = "compliance.pick.name_help";
    /// "Reason, written on the exception".
    pub const REASON: &str = "compliance.pick.reason";
    /// "Gatekeeper can only leave out whole namespaces.".
    pub const GATEKEEPER_ONLY: &str = "compliance.pick.gatekeeper";
    /// "New rule".
    pub const NEW_TITLE: &str = "compliance.new.title";
    /// "Models of rules".
    pub const NEW_FROM: &str = "compliance.new.from";
    /// "A required label".
    pub const STARTER_LABELS: &str = "compliance.new.labels";
    /// "A workload says which application it belongs to".
    pub const STARTER_LABELS_TEXT: &str = "compliance.new.labels_text";
    /// "A fixed image tag".
    pub const STARTER_TAG: &str = "compliance.new.image_tag";
    /// "Neither an image without a tag, nor latest".
    pub const STARTER_TAG_TEXT: &str = "compliance.new.image_tag_text";
    /// "CPU and memory requested".
    pub const STARTER_REQUESTS: &str = "compliance.new.requests";
    /// "Each container has its requests".
    pub const STARTER_REQUESTS_TEXT: &str = "compliance.new.requests_text";
    /// "No privileged container".
    pub const STARTER_PRIVILEGED: &str = "compliance.new.privileged";
    /// "It would have nearly every right on its Node".
    pub const STARTER_PRIVILEGED_TEXT: &str = "compliance.new.privileged_text";
    /// "Known registries".
    pub const STARTER_REGISTRIES: &str = "compliance.new.registries";
    /// "Images come from a list of registries".
    pub const STARTER_REGISTRIES_TEXT: &str = "compliance.new.registries_text";
    /// "An empty YAML".
    pub const STARTER_BLANK: &str = "compliance.new.blank";
    /// "Write the rule, or paste it".
    pub const STARTER_BLANK_TEXT: &str = "compliance.new.blank_text";
    /// "Each model starts by observing: creating it refuses nothing. Its YAML opens first, to
    /// read and adapt.".
    pub const NEW_NOTE: &str = "compliance.new.note";
    /// "A rule of Gatekeeper is two objects. Its model opens first; once it is created, come back
    /// here for the rule itself.".
    pub const NEW_TEMPLATE: &str = "compliance.new.template";
    /// "Its model is in the cluster already: the rule itself opens.".
    pub const NEW_READY: &str = "compliance.new.ready";
    /// "Open the YAML".
    pub const OPEN_YAML: &str = "compliance.new.open";
    /// "{target} cannot create its Pods: {count} rules refuse them" (counted).
    pub const WHY_TITLE: &str = "compliance.why.title";
    /// "{count} rules refuse the Pods before they exist: {rules}" (counted).
    pub const WHY_NODE: &str = "compliance.why.node";
    /// "Open the rule".
    pub const WHY_OPEN: &str = "compliance.why.open";
}

/// Every key of these texts (the counted ones without `.one` and `.other`).
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::TABS,
    keys::TAB_RULES,
    keys::TAB_WHO,
    keys::KEEP_ALL,
    keys::KEEP_BLOCK,
    keys::KEEP_WARN,
    keys::KEEP_OBSERVE,
    keys::NEW,
    keys::READING,
    keys::REFRESH,
    keys::MODE_BLOCK,
    keys::MODE_BLOCK_PART,
    keys::MODE_WARN,
    keys::MODE_WARN_PART,
    keys::MODE_OBSERVE,
    keys::DOES_CHANGES,
    keys::DOES_CREATES,
    keys::DOES_DELETES,
    keys::NOT_READY,
    keys::NOT_APPLIED,
    keys::COL_MODE,
    keys::COL_COUNT,
    keys::COL_EXCEPTIONS,
    keys::COL_WORKLOAD,
    keys::COL_BREAKS,
    keys::UNIT_OBJECTS,
    keys::UNIT_VIOLATIONS,
    keys::UNIT_RULES,
    keys::LISTED,
    keys::SEC_CLUSTER,
    keys::SEC_BROKEN,
    keys::SEC_OFF,
    keys::SEC_UNKNOWN,
    keys::SEC_RESPECTED,
    keys::FOLD_CHANGES,
    keys::FOLD_CHANGES_TEXT,
    keys::FOLD_CHECKS,
    keys::FOLD_CHECKS_TEXT,
    keys::FOLD_OTHERS,
    keys::FOLD_OTHERS_TEXT,
    keys::LEDE_BROKEN,
    keys::FEW_BLOCK,
    keys::FEW_WARN,
    keys::FEW_OBSERVE,
    keys::FEW_OTHER,
    keys::LEDE_RESPECTED,
    keys::LEDE_UNKNOWN,
    keys::LEDE_NO_REPORT,
    keys::LEDE_NONE,
    keys::LEDE_UNREADABLE,
    keys::LEDE_WHO,
    keys::IN_NAMESPACES,
    keys::LEDE_WHO_NONE,
    keys::FACT_RULES,
    keys::AND,
    keys::FACT_ALL_READ,
    keys::FACT_GUARD,
    keys::FACT_LOOKS,
    keys::FACT_NOT_APPLIED,
    keys::FACT_ORDER,
    keys::FACT_CUT,
    keys::UNKNOWN_READING,
    keys::UNKNOWN_NOTHING,
    keys::UNKNOWN_NOT_APPLIED,
    keys::UNKNOWN_NOT_READY,
    keys::UNKNOWN_NO_BACKGROUND,
    keys::UNKNOWN_NEVER_AUDITED,
    keys::UNKNOWN_NOT_CHECKED,
    keys::UNKNOWN_NO_REPORT,
    keys::UNKNOWN_SKIPPED,
    keys::UNKNOWN_NOT_ALL_READ,
    keys::UNKNOWN_LIST_CUT,
    keys::UNKNOWN_NO_REPORTS,
    keys::UNKNOWN_UNREAD,
    keys::NO_RULE_LEFT,
    keys::LIMIT_COUNTS,
    keys::LIMIT_NATIVE,
    keys::LIMIT_ROWS,
    keys::LIMIT_DEBTORS,
    keys::EMPTY,
    keys::EMPTY_NOTE,
    keys::EMPTY_UNKNOWN,
    keys::GAP_RULES,
    keys::GAP_EXCEPTIONS,
    keys::GAP_TEMPLATES,
    keys::GAP_ENGINES,
    keys::GAP_REPORTS,
    keys::RULE_OBJECTS,
    keys::RULE_VIOLATIONS,
    keys::RULE_RESPECTED,
    keys::RULE_SKIPPED,
    keys::RULE_SKIPPED_EXCEPT,
    keys::RULE_SKIPPED_ENDED,
    keys::RULE_UNKNOWN,
    keys::NOW_BLOCK,
    keys::NOW_PART,
    keys::NOW_WARN,
    keys::NOW_OBSERVE,
    keys::NOW_OTHER,
    keys::NOW_CHANGES,
    keys::NOW_CREATES,
    keys::NOW_DELETES,
    keys::NOW_NOT_READY,
    keys::NOW_NOT_APPLIED,
    keys::SEC_UNCHECKED,
    keys::SEC_OBJECTS,
    keys::SAYS_OF,
    keys::SEC_TARGETS,
    keys::TARGET_KINDS,
    keys::TARGET_NAMESPACES,
    keys::TARGET_ALL,
    keys::TARGET_LABELS,
    keys::TARGET_BUT,
    keys::TARGET_ONLY_BUT,
    keys::TARGET_NARROWED,
    keys::SEC_PARTS,
    keys::OVERRIDE,
    keys::OVERRIDE_LABELS,
    keys::SEC_MANAGER,
    keys::SEC_EXCEPTIONS,
    keys::EXC_NONE,
    keys::EXC_NAMESPACE,
    keys::EXC_EVERYTHING,
    keys::EXC_WRITTEN,
    keys::EXC_NO_REASON,
    keys::EXC_REASON,
    keys::EXC_ENDS,
    keys::EXC_OFF,
    keys::EXC_ELSEWHERE,
    keys::EXC_ENDED,
    keys::EXC_UNKNOWN,
    keys::EXC_ALSO,
    keys::EXC_REMOVE,
    keys::ACTION_MODE,
    keys::ACTION_EXCEPT,
    keys::ROW_EXCEPT,
    keys::MENU_BLOCK,
    keys::MENU_BLOCK_TEXT,
    keys::MENU_WARN,
    keys::MENU_WARN_TEXT,
    keys::MENU_OBSERVE,
    keys::MENU_OBSERVE_TEXT,
    keys::MENU_NOW,
    keys::FIXED_NO_MODE,
    keys::FIXED_NOT_APPLIED,
    keys::FIXED_BY_PLACE,
    keys::FIXED_ONLY_LATER,
    keys::FIXED_UNKNOWN,
    keys::EXCEPT_OFF,
    keys::EXCEPT_NO_NAMESPACE,
    keys::TITLE_BLOCK,
    keys::TITLE_WARN,
    keys::TITLE_OBSERVE,
    keys::TITLE_EXCEPT,
    keys::TITLE_UNEXCEPT,
    keys::SUBMIT_BLOCK,
    keys::SUBMIT_WARN,
    keys::SUBMIT_OBSERVE,
    keys::SUBMIT_EXCEPT,
    keys::SUBMIT_UNEXCEPT,
    keys::APPLIED_BLOCK,
    keys::APPLIED_WARN,
    keys::APPLIED_OBSERVE,
    keys::APPLIED_EXCEPT,
    keys::APPLIED_UNEXCEPT,
    keys::POPUP_READING,
    keys::EFFECT_BLOCK,
    keys::EFFECT_TOLERATES,
    keys::EFFECT_WARN,
    keys::EFFECT_OBSERVE,
    keys::EFFECT_EXCEPT_WORKLOAD,
    keys::EFFECT_EXCEPT_NAMESPACE,
    keys::EFFECT_UNEXCEPT,
    keys::EFFECT_OVERRIDES,
    keys::NOW_REFUSED,
    keys::NOW_VIOLATIONS,
    keys::NOW_NONE,
    keys::NOW_UNKNOWN,
    keys::NOTE_PLACE,
    keys::NOTE_ENGINE,
    keys::NOTE_ARGO,
    keys::NOTE_ARGO_APP,
    keys::NOTE_FLUX,
    keys::NOTE_HELM,
    keys::ROW_CREATES,
    keys::ROW_REASON,
    keys::ROW_FOR,
    keys::PICK_NAMESPACE,
    keys::PICK_WORKLOAD,
    keys::PICK_COUNT,
    keys::PICK_NAMES,
    keys::PICK_NAME_HELP,
    keys::REASON,
    keys::GATEKEEPER_ONLY,
    keys::NEW_TITLE,
    keys::NEW_FROM,
    keys::STARTER_LABELS,
    keys::STARTER_LABELS_TEXT,
    keys::STARTER_TAG,
    keys::STARTER_TAG_TEXT,
    keys::STARTER_REQUESTS,
    keys::STARTER_REQUESTS_TEXT,
    keys::STARTER_PRIVILEGED,
    keys::STARTER_PRIVILEGED_TEXT,
    keys::STARTER_REGISTRIES,
    keys::STARTER_REGISTRIES_TEXT,
    keys::STARTER_BLANK,
    keys::STARTER_BLANK_TEXT,
    keys::NEW_NOTE,
    keys::NEW_TEMPLATE,
    keys::NEW_READY,
    keys::OPEN_YAML,
    keys::WHY_TITLE,
    keys::WHY_NODE,
    keys::WHY_OPEN,
];

/// The texts of the popup of an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderTexts {
    /// Its title (`{kind}`, `{name}`).
    pub title: &'static str,
    /// Its action button.
    pub submit: &'static str,
    /// Its toast (`{kind}`, `{name}`).
    pub applied: &'static str,
}

/// The texts of `order`.
pub fn order(order: &PolicyOrder) -> OrderTexts {
    let (title, submit, applied) = match order {
        PolicyOrder::SetMode {
            mode: PolicyMode::Block,
        } => (keys::TITLE_BLOCK, keys::SUBMIT_BLOCK, keys::APPLIED_BLOCK),
        PolicyOrder::SetMode {
            mode: PolicyMode::Warn,
        } => (keys::TITLE_WARN, keys::SUBMIT_WARN, keys::APPLIED_WARN),
        PolicyOrder::SetMode {
            mode: PolicyMode::Observe,
        } => (
            keys::TITLE_OBSERVE,
            keys::SUBMIT_OBSERVE,
            keys::APPLIED_OBSERVE,
        ),
        PolicyOrder::Except { .. } => (
            keys::TITLE_EXCEPT,
            keys::SUBMIT_EXCEPT,
            keys::APPLIED_EXCEPT,
        ),
        PolicyOrder::Unexcept { .. } => (
            keys::TITLE_UNEXCEPT,
            keys::SUBMIT_UNEXCEPT,
            keys::APPLIED_UNEXCEPT,
        ),
    };
    OrderTexts {
        title,
        submit,
        applied,
    }
}
