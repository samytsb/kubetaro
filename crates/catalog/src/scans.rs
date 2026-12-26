//! The texts of the page "Scan results" and of the tab "Scans" of a workload (X1 to X10 of
//! `docs/behaviour.md`).

/// The keys, each with its English text.
pub mod keys {
    /// "Scan results".
    pub const TITLE: &str = "scans.title";
    /// "Images or rules".
    pub const TABS: &str = "scans.tabs";
    /// "Images".
    pub const TAB_IMAGES: &str = "scans.tab.images";
    /// "Rules".
    pub const TAB_RULES: &str = "scans.tab.rules";
    /// "All".
    pub const FLOOR_ALL: &str = "scans.floor.all";
    /// "Critical and high".
    pub const FLOOR_SERIOUS: &str = "scans.floor.serious";
    /// "Critical".
    pub const FLOOR_CRITICAL: &str = "scans.floor.critical";
    /// "With a fix".
    pub const FIXABLE: &str = "scans.fixable";
    /// "Reading the reports…"
    pub const READING: &str = "scans.reading";
    /// "Reading whole reports: {read} of {total}".
    pub const READING_WHOLE: &str = "scans.reading_whole";
    /// "Read the reports again".
    pub const REFRESH: &str = "scans.refresh";
    /// "Copy as Markdown".
    pub const COPY: &str = "scans.copy";
    /// "{count} critical vulnerabilities" (counted).
    pub const AMOUNT_CRITICAL: &str = "scans.amount.critical";
    /// "{count} high vulnerabilities" (counted).
    pub const AMOUNT_HIGH: &str = "scans.amount.high";
    /// "{count} critical vulnerabilities and {high}" (counted): `high` is [`FEW_HIGH`].
    pub const AMOUNT_BOTH: &str = "scans.amount.both";
    /// "{count} critical" (counted).
    pub const FEW_CRITICAL: &str = "scans.few.critical";
    /// "{count} high" (counted).
    pub const FEW_HIGH: &str = "scans.few.high";
    /// "{count} medium" (counted).
    pub const FEW_MEDIUM: &str = "scans.few.medium";
    /// "{count} low" (counted).
    pub const FEW_LOW: &str = "scans.few.low";
    /// "{count} of unknown severity" (counted).
    pub const FEW_UNKNOWN: &str = "scans.few.unknown";
    /// "A fix exists for {amount}, in {count} images" (counted): `amount` is one of the amounts
    /// above.
    pub const LEDE_FIX: &str = "scans.lede.fix";
    /// "No published fix for the critical and high vulnerabilities read".
    pub const LEDE_NO_FIX: &str = "scans.lede.no_fix";
    /// "{count} images have critical or high vulnerabilities" (counted): no whole report is read
    /// yet.
    pub const LEDE_SERIOUS: &str = "scans.lede.serious";
    /// "No critical nor high vulnerability in the reports".
    pub const LEDE_MINOR: &str = "scans.lede.minor";
    /// "No report yet about the images that run here".
    pub const LEDE_NO_REPORT: &str = "scans.lede.no_report";
    /// "No image runs here".
    pub const LEDE_NO_IMAGE: &str = "scans.lede.no_image";
    /// "The reports about the images could not be read".
    pub const LEDE_UNREADABLE: &str = "scans.lede.unreadable";
    /// "{count} images run." (counted).
    pub const FACT_RUN: &str = "scans.fact.run";
    /// "The Pods are not known: these are the images of the reports, whether they run or not."
    pub const FACT_BLIND: &str = "scans.fact.blind";
    /// "{count} are read in full, the most affected first." (counted).
    pub const FACT_WHOLE: &str = "scans.fact.whole";
    /// "{count} others have critical or high ones." (counted).
    pub const FACT_LEFT: &str = "scans.fact.left";
    /// "{count} have no report: nothing is known of them." (counted).
    pub const FACT_UNSCANNED: &str = "scans.fact.unscanned";
    /// "Image".
    pub const COL_IMAGE: &str = "scans.col.image";
    /// "Runs in".
    pub const COL_RUNS: &str = "scans.col.runs";
    /// "Critical".
    pub const COL_CRITICAL: &str = "scans.col.critical";
    /// "High".
    pub const COL_HIGH: &str = "scans.col.high";
    /// "Scan age".
    pub const COL_AGE: &str = "scans.col.age";
    /// "{fixed} of {total}".
    pub const OF: &str = "scans.of";
    /// "old".
    pub const OLD: &str = "scans.old";
    /// "This report is more than 7 days old: newer vulnerabilities are not in it."
    pub const OLD_TITLE: &str = "scans.old_title";
    /// "not read".
    pub const CELL_UNREAD: &str = "scans.cell.unread";
    /// "being read…"
    pub const CELL_READING: &str = "scans.cell.reading";
    /// "could not be read".
    pub const CELL_FAILED: &str = "scans.cell.failed";
    /// "no report".
    pub const CELL_NONE: &str = "scans.cell.none";
    /// "report about another image".
    pub const CELL_CHANGED: &str = "scans.cell.changed";
    /// "Not read yet".
    pub const FOLD_UNREAD: &str = "scans.fold.unread";
    /// "their whole report says what has a fix".
    pub const FOLD_UNREAD_TEXT: &str = "scans.fold.unread_text";
    /// "Without a published fix".
    pub const FOLD_NO_FIX: &str = "scans.fold.no_fix";
    /// "critical or high ones, and nothing to install for now".
    pub const FOLD_NO_FIX_TEXT: &str = "scans.fold.no_fix_text";
    /// "critical ones, and nothing to install for them for now".
    pub const FOLD_NO_FIX_CRITICAL: &str = "scans.fold.no_fix_critical";
    /// "Neither critical nor high".
    pub const FOLD_MINOR: &str = "scans.fold.minor";
    /// "medium, low or of unknown severity only".
    pub const FOLD_MINOR_TEXT: &str = "scans.fold.minor_text";
    /// "Nothing found".
    pub const FOLD_EMPTY: &str = "scans.fold.empty";
    /// "Trivy scanned the image and lists nothing".
    pub const FOLD_EMPTY_TEXT: &str = "scans.fold.empty_text";
    /// "Without a report".
    pub const FOLD_UNSCANNED: &str = "scans.fold.unscanned";
    /// "not scanned, or their report is not there yet: nothing is known of them".
    pub const FOLD_UNSCANNED_TEXT: &str = "scans.fold.unscanned_text";
    /// "Report not read".
    pub const FOLD_REFUSED: &str = "scans.fold.refused";
    /// "the list of the reports could not be read: nothing is known of them".
    pub const FOLD_REFUSED_TEXT: &str = "scans.fold.refused_text";
    /// "Read {count} more" (counted).
    pub const READ_MORE: &str = "scans.read_more";
    /// "Read more": the next reports about rules.
    pub const READ_NEXT: &str = "scans.read_next";
    /// "No image read has this."
    pub const NO_IMAGE_LEFT: &str = "scans.no_image_left";
    /// "Package to update".
    pub const PACKAGE: &str = "scans.package";
    /// "Installed".
    pub const INSTALLED: &str = "scans.installed";
    /// "Fixed in".
    pub const FIXED_IN: &str = "scans.fixed_in";
    /// "The worst one".
    pub const WORST: &str = "scans.worst";
    /// "Base image".
    pub const FROM_BASE: &str = "scans.from.base";
    /// "Application".
    pub const FROM_APP: &str = "scans.from.app";
    /// "Origin not said".
    pub const FROM_UNKNOWN: &str = "scans.from.unknown";
    /// "{system} gets no fix any more."
    pub const ENDED: &str = "scans.ended";
    /// "What has no fix here is settled by another base image."
    pub const ENDED_TEXT: &str = "scans.ended_text";
    /// "{count} other packages have a fix, for less serious ones." (counted).
    pub const MORE_PACKAGES: &str = "scans.more_packages";
    /// "In all: {counts}."
    pub const ALL_COUNTS: &str = "scans.all_counts";
    /// "No published fix for now."
    pub const NO_FIX: &str = "scans.no_fix";
    /// "Reading its whole report…"
    pub const WHOLE_READING: &str = "scans.whole.reading";
    /// "Its whole report could not be read."
    pub const WHOLE_FAILED: &str = "scans.whole.failed";
    /// "Trivy scanned this image and lists nothing."
    pub const NOTHING: &str = "scans.nothing";
    /// "No report."
    pub const NO_REPORT: &str = "scans.no_report";
    /// "The image was not scanned, or its report is not there yet: nothing is known of it."
    pub const NO_REPORT_TEXT: &str = "scans.no_report_text";
    /// "Report not read."
    pub const REFUSED: &str = "scans.refused";
    /// "The list of the reports could not be read: nothing says whether there is one."
    pub const REFUSED_TEXT: &str = "scans.refused_text";
    /// "The image changed."
    pub const CHANGED: &str = "scans.changed";
    /// "The report there is is about another one: this one was not scanned yet."
    pub const CHANGED_TEXT: &str = "scans.changed_text";
    /// "This report is about {image}: the one that runs was not scanned yet."
    pub const CHANGED_FROM: &str = "scans.changed_from";
    /// "{count} policies are broken" (counted).
    pub const LEDE_POLICIES: &str = "scans.lede.policies";
    /// "{count} checks of Trivy fail" (counted).
    pub const LEDE_CHECKS: &str = "scans.lede.checks";
    /// "{rules}, by {count} objects" (counted): `rules` is [`LEDE_POLICIES`].
    pub const LEDE_BY: &str = "scans.lede.by";
    /// "No report says that a rule is broken here".
    pub const LEDE_NO_RULE: &str = "scans.lede.no_rule";
    /// "The reports about the rules could not be read".
    pub const LEDE_RULES_UNREADABLE: &str = "scans.lede.rules_unreadable";
    /// "{read} reports read of {total}, those with the most failures first."
    pub const FACT_RULES: &str = "scans.fact.rules";
    /// "{count} reports are not read yet: the numbers above can go up." (counted).
    pub const RULES_LEFT: &str = "scans.rules_left";
    /// "No broken rule read has this severity."
    pub const NO_RULE_LEFT: &str = "scans.no_rule_left";
    /// "Rule".
    pub const COL_RULE: &str = "scans.col.rule";
    /// "What breaks it".
    pub const COL_BROKEN_BY: &str = "scans.col.broken_by";
    /// "Objects".
    pub const COL_OBJECTS: &str = "scans.col.objects";
    /// "Severity".
    pub const COL_SEVERITY: &str = "scans.col.severity";
    /// "Tool".
    pub const COL_TOOL: &str = "scans.col.tool";
    /// "Policies".
    pub const SEC_POLICIES: &str = "scans.sec.policies";
    /// "Checks of Trivy".
    pub const SEC_CHECKS: &str = "scans.sec.checks";
    /// "Critical".
    pub const SEVERITY_CRITICAL: &str = "scans.severity.critical";
    /// "High".
    pub const SEVERITY_HIGH: &str = "scans.severity.high";
    /// "Medium".
    pub const SEVERITY_MEDIUM: &str = "scans.severity.medium";
    /// "Low".
    pub const SEVERITY_LOW: &str = "scans.severity.low";
    /// "Not said".
    pub const SEVERITY_UNKNOWN: &str = "scans.severity.unknown";
    /// "warning".
    pub const WARNS: &str = "scans.warns";
    /// "The policy only warns: it blocks nothing."
    pub const WARNS_TITLE: &str = "scans.warns_title";
    /// "not checked".
    pub const UNCHECKED: &str = "scans.unchecked";
    /// "The engine could not check this rule: whether it is broken is not known."
    pub const UNCHECKED_TITLE: &str = "scans.unchecked_title";
    /// "Object".
    pub const OBJECT: &str = "scans.object";
    /// "Kind".
    pub const OBJECT_KIND: &str = "scans.object_kind";
    /// "What the rule says".
    pub const SAYS: &str = "scans.says";
    /// "And {count} other objects." (counted).
    pub const MORE_OBJECTS: &str = "scans.more_objects";
    /// "Taken as it is from {tools}."
    pub const LIMIT_FROM: &str = "scans.limit.from";
    /// "A rule nothing breaks is not listed."
    pub const LIMIT_LISTED: &str = "scans.limit.listed";
    /// "{count} reports could not be read: rules may be missing here." (counted).
    pub const RULES_LOST: &str = "scans.rules_lost";
    /// "The oldest of its reports is more than 7 days old."
    pub const RULES_OLD_TITLE: &str = "scans.rules_old_title";
    /// "{count} reports are not counted: their ReplicaSet or their Job has no Pod any more."
    /// (counted).
    pub const LIMIT_IDLE: &str = "scans.limit.idle";
    /// "A report of more than 7 days is marked old."
    pub const LIMIT_OLD: &str = "scans.limit.old";
    /// "The app compares the names of the images: a tag that was moved does not show."
    pub const LIMIT_TAG: &str = "scans.limit.tag";
    /// "{count} more images are not shown: pick a namespace." (counted).
    pub const LIMIT_ROWS: &str = "scans.limit.rows";
    /// "This page shows what Trivy Operator and Kyverno write in the cluster".
    pub const EMPTY: &str = "scans.empty.title";
    /// "This cluster has neither: there is nothing to read. The app scans nothing itself."
    pub const EMPTY_NOTE: &str = "scans.empty.note";
    /// "The cluster did not say what it serves: whether it has one of them is not known."
    pub const TOOLS_UNKNOWN: &str = "scans.empty.unknown";
    /// "This is not whole."
    pub const INCOMPLETE: &str = "scans.incomplete";
    /// "Reports about the images not read."
    pub const GAP_IMAGES: &str = "scans.gap.images";
    /// "Checks of Trivy not read."
    pub const GAP_CHECKS: &str = "scans.gap.checks";
    /// "Reports of the policies not read."
    pub const GAP_POLICIES: &str = "scans.gap.policies";
    /// "In {namespace}:".
    pub const GAP_IN: &str = "scans.gap.in";
    /// "Scanned less than an hour ago".
    pub const SCANNED_NOW: &str = "scans.scanned.now";
    /// "Scanned {count} hours ago" (counted).
    pub const SCANNED_HOURS: &str = "scans.scanned.hours";
    /// "Scanned {count} days ago" (counted).
    pub const SCANNED_DAYS: &str = "scans.scanned.days";
    /// "{scanned}, on {system}": `scanned` is one of the three above.
    pub const SCANNED_ON: &str = "scans.scanned.on";
    /// "Identifier".
    pub const COL_ID: &str = "scans.col.id";
    /// "Package".
    pub const COL_PACKAGE: &str = "scans.col.package";
    /// "Title".
    pub const COL_TITLE: &str = "scans.col.title";
    /// "{count} other critical and high with a fix" (counted).
    pub const TAB_MORE_FIX: &str = "scans.tab_fold.more_fix";
    /// "{count} without a published fix" (counted).
    pub const TAB_NO_FIX: &str = "scans.tab_fold.no_fix";
    /// "critical or high, nothing to install for now".
    pub const TAB_NO_FIX_TEXT: &str = "scans.tab_fold.no_fix_text";
    /// "{count} less serious" (counted).
    pub const TAB_MINOR: &str = "scans.tab_fold.minor";
    /// "{count} have a fix" (counted).
    pub const TAB_MINOR_TEXT: &str = "scans.tab_fold.minor_text";
    /// "And {count} others, not listed." (counted).
    pub const MORE_FLAWS: &str = "scans.more_flaws";
    /// "Broken rules".
    pub const BROKEN_RULES: &str = "scans.broken_rules";
    /// "Its reports name no broken rule."
    pub const NO_BROKEN_RULE: &str = "scans.no_broken_rule";
    /// "Whether it breaks a rule is not known."
    pub const NO_RULE_REPORT_TEXT: &str = "scans.no_rule_report_text";
    /// "It has no Pod, and nothing about its images was found."
    pub const NO_CONTAINER_TEXT: &str = "scans.no_container_text";
    /// "Only what has a fix".
    pub const SHORTCUT_FIX: &str = "scans.shortcut.fix";
    /// "with a scanner": the tab is there only when the cluster has Trivy Operator or a policy
    /// engine.
    pub const SHORTCUT_WHERE: &str = "scans.shortcut.where";
    /// "{context}, read on {datetime}".
    pub const MARKDOWN_HEAD: &str = "scans.markdown.head";
}

/// Every key of [`keys`] (counted keys without their suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::TABS,
    keys::TAB_IMAGES,
    keys::TAB_RULES,
    keys::FLOOR_ALL,
    keys::FLOOR_SERIOUS,
    keys::FLOOR_CRITICAL,
    keys::FIXABLE,
    keys::READING,
    keys::READING_WHOLE,
    keys::REFRESH,
    keys::COPY,
    keys::AMOUNT_CRITICAL,
    keys::AMOUNT_HIGH,
    keys::AMOUNT_BOTH,
    keys::FEW_CRITICAL,
    keys::FEW_HIGH,
    keys::FEW_MEDIUM,
    keys::FEW_LOW,
    keys::FEW_UNKNOWN,
    keys::LEDE_FIX,
    keys::LEDE_NO_FIX,
    keys::LEDE_SERIOUS,
    keys::LEDE_MINOR,
    keys::LEDE_NO_REPORT,
    keys::LEDE_NO_IMAGE,
    keys::LEDE_UNREADABLE,
    keys::FACT_RUN,
    keys::FACT_BLIND,
    keys::FACT_WHOLE,
    keys::FACT_LEFT,
    keys::FACT_UNSCANNED,
    keys::COL_IMAGE,
    keys::COL_RUNS,
    keys::COL_CRITICAL,
    keys::COL_HIGH,
    keys::COL_AGE,
    keys::OF,
    keys::OLD,
    keys::OLD_TITLE,
    keys::CELL_UNREAD,
    keys::CELL_READING,
    keys::CELL_FAILED,
    keys::CELL_NONE,
    keys::CELL_CHANGED,
    keys::FOLD_UNREAD,
    keys::FOLD_UNREAD_TEXT,
    keys::FOLD_NO_FIX,
    keys::FOLD_NO_FIX_TEXT,
    keys::FOLD_NO_FIX_CRITICAL,
    keys::FOLD_MINOR,
    keys::FOLD_MINOR_TEXT,
    keys::FOLD_EMPTY,
    keys::FOLD_EMPTY_TEXT,
    keys::FOLD_UNSCANNED,
    keys::FOLD_UNSCANNED_TEXT,
    keys::FOLD_REFUSED,
    keys::FOLD_REFUSED_TEXT,
    keys::READ_MORE,
    keys::READ_NEXT,
    keys::NO_IMAGE_LEFT,
    keys::PACKAGE,
    keys::INSTALLED,
    keys::FIXED_IN,
    keys::WORST,
    keys::FROM_BASE,
    keys::FROM_APP,
    keys::FROM_UNKNOWN,
    keys::ENDED,
    keys::ENDED_TEXT,
    keys::MORE_PACKAGES,
    keys::ALL_COUNTS,
    keys::NO_FIX,
    keys::WHOLE_READING,
    keys::WHOLE_FAILED,
    keys::NOTHING,
    keys::NO_REPORT,
    keys::NO_REPORT_TEXT,
    keys::REFUSED,
    keys::REFUSED_TEXT,
    keys::CHANGED,
    keys::CHANGED_TEXT,
    keys::CHANGED_FROM,
    keys::LEDE_POLICIES,
    keys::LEDE_CHECKS,
    keys::LEDE_BY,
    keys::LEDE_NO_RULE,
    keys::LEDE_RULES_UNREADABLE,
    keys::FACT_RULES,
    keys::RULES_LEFT,
    keys::NO_RULE_LEFT,
    keys::COL_RULE,
    keys::COL_BROKEN_BY,
    keys::COL_OBJECTS,
    keys::COL_SEVERITY,
    keys::COL_TOOL,
    keys::SEC_POLICIES,
    keys::SEC_CHECKS,
    keys::SEVERITY_CRITICAL,
    keys::SEVERITY_HIGH,
    keys::SEVERITY_MEDIUM,
    keys::SEVERITY_LOW,
    keys::SEVERITY_UNKNOWN,
    keys::WARNS,
    keys::WARNS_TITLE,
    keys::UNCHECKED,
    keys::UNCHECKED_TITLE,
    keys::OBJECT,
    keys::OBJECT_KIND,
    keys::SAYS,
    keys::MORE_OBJECTS,
    keys::LIMIT_FROM,
    keys::LIMIT_LISTED,
    keys::RULES_LOST,
    keys::RULES_OLD_TITLE,
    keys::LIMIT_IDLE,
    keys::LIMIT_OLD,
    keys::LIMIT_TAG,
    keys::LIMIT_ROWS,
    keys::EMPTY,
    keys::EMPTY_NOTE,
    keys::TOOLS_UNKNOWN,
    keys::INCOMPLETE,
    keys::GAP_IMAGES,
    keys::GAP_CHECKS,
    keys::GAP_POLICIES,
    keys::GAP_IN,
    keys::SCANNED_NOW,
    keys::SCANNED_HOURS,
    keys::SCANNED_DAYS,
    keys::SCANNED_ON,
    keys::COL_ID,
    keys::COL_PACKAGE,
    keys::COL_TITLE,
    keys::TAB_MORE_FIX,
    keys::TAB_NO_FIX,
    keys::TAB_NO_FIX_TEXT,
    keys::TAB_MINOR,
    keys::TAB_MINOR_TEXT,
    keys::MORE_FLAWS,
    keys::BROKEN_RULES,
    keys::NO_BROKEN_RULE,
    keys::NO_RULE_REPORT_TEXT,
    keys::NO_CONTAINER_TEXT,
    keys::SHORTCUT_FIX,
    keys::SHORTCUT_WHERE,
    keys::MARKDOWN_HEAD,
];
