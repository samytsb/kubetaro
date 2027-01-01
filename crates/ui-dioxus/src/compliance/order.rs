//! What can be changed in a rule (X15 to X19 of `docs/behaviour.md`), without drawing: why an
//! action is not offered, the menu of the modes, the form of a new exception, the form of a new
//! rule, and what the popup of an order says ([`crate::ui::compliance_orders`] draws them).
//!
//! A form only prepares: "Continue…" asks the host for its popup, "Open the YAML" opens the
//! editor of "Create from a YAML…". Nothing is sent to the cluster before the button of a popup.

use kd_api::compliance::{
    ComplianceReport, ExceptionFor, ExceptionPlace, KYVERNO_GROUP, KYVERNO_OLD_GROUP,
    MAX_REASON_CHARS, ModeFixed, PolicyFacts, PolicyFamily, PolicyFinding, PolicyManager,
    PolicyMode, PolicyOrder, PolicyRule, PolicyStance,
};
use kd_api::edit::EditDraft;
use kd_api::protected::ProtectedAction;
use kd_api::resources::KindList;
use kd_api::scans::RuleObject;
use kd_api::{Command, ObjectKey};
use kd_catalog::Catalog;
use kd_catalog::compliance::keys;

use super::{Reader, amount, checks, mode_word, tool_name};
use crate::keys::Effect;
use crate::protected::ProtectedUi;
use crate::scans::safe;
use crate::state::UiState;

/// Where Kyverno takes the exceptions of `rule` from; anywhere for Gatekeeper, whose rules hold
/// theirs.
pub(crate) fn place<'a>(report: &'a ComplianceReport, rule: &PolicyRule) -> &'a ExceptionPlace {
    if rule.family == PolicyFamily::Gatekeeper {
        return &ExceptionPlace::Anywhere;
    }
    report
        .engines
        .iter()
        .find(|engine| engine.tool == rule.family.tool())
        .map_or(&ExceptionPlace::Unknown, |engine| engine.place(rule.family))
}

/// Why the mode of `rule` cannot be changed here: the key of a text.
pub fn mode_block(rule: &PolicyRule) -> Option<&'static str> {
    let fixed = rule.fixed.or_else(|| {
        // Nothing to pick: the host would refuse any.
        rule.offers.is_empty().then_some(ModeFixed::Unknown)
    })?;
    Some(match fixed {
        ModeFixed::NoMode => keys::FIXED_NO_MODE,
        ModeFixed::NotApplied => keys::FIXED_NOT_APPLIED,
        ModeFixed::ByPlace => keys::FIXED_BY_PLACE,
        ModeFixed::OnlyLater => keys::FIXED_ONLY_LATER,
        ModeFixed::Unknown => keys::FIXED_UNKNOWN,
    })
}

/// Why `rule` takes no exception: the key of a text.
pub fn except_block(report: &ComplianceReport, rule: &PolicyRule) -> Option<&'static str> {
    if !checks(rule) {
        return Some(keys::FIXED_NO_MODE);
    }
    if rule.fixed == Some(ModeFixed::NotApplied) {
        return Some(keys::FIXED_NOT_APPLIED);
    }
    match place(report, rule) {
        ExceptionPlace::Off => Some(keys::EXCEPT_OFF),
        ExceptionPlace::NoNamespace => Some(keys::EXCEPT_NO_NAMESPACE),
        ExceptionPlace::Anywhere | ExceptionPlace::In(_) | ExceptionPlace::Unknown => None,
    }
}

/// An item of the menu "Change the mode".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeItem {
    /// The mode.
    pub mode: PolicyMode,
    /// "Block…".
    pub title: String,
    /// What it does with what breaks the rule.
    pub text: String,
    /// "now": the rule has it.
    pub now: Option<String>,
}

/// The modes `rule` can take, the strongest first.
pub fn mode_items(catalog: &Catalog, rule: &PolicyRule) -> Vec<ModeItem> {
    PolicyMode::ALL
        .into_iter()
        .filter(|mode| rule.offers.contains(mode))
        .map(|mode| {
            let (title, text) = match mode {
                PolicyMode::Block => (keys::MENU_BLOCK, keys::MENU_BLOCK_TEXT),
                PolicyMode::Warn => (keys::MENU_WARN, keys::MENU_WARN_TEXT),
                PolicyMode::Observe => (keys::MENU_OBSERVE, keys::MENU_OBSERVE_TEXT),
            };
            let now = rule.stance == PolicyStance::One(mode);
            ModeItem {
                mode,
                title: catalog.text(title),
                text: catalog.text(text),
                now: now.then(|| catalog.text(keys::MENU_NOW)),
            }
        })
        .collect()
}

/// Asks the host for the popup of `order` on the rule `object`.
pub fn ask(object: ObjectKey, order: PolicyOrder) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::OrderPolicy { object, order },
    }
}

// ---------------------------------------------------------------- the form of an exception

/// The forms of a change that come before the popup of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDialog {
    /// "Make an exception…".
    Except(Box<ExceptDialog>),
    /// "New rule…".
    New(NewRule),
}

/// The kinds of workloads an exception can be for, in the form where they are picked.
pub const WORKLOADS: [&str; 6] = [
    "Deployment",
    "StatefulSet",
    "DaemonSet",
    "CronJob",
    "Job",
    "Pod",
];

/// "Make an exception…".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExceptDialog {
    /// The rule.
    pub rule: ObjectKey,
    /// Its kind.
    pub kind_name: String,
    /// It only leaves out whole namespaces (Gatekeeper).
    pub namespaces_only: bool,
    /// The workload it was opened on: the choice is between it and its namespace.
    pub from: Option<ExceptionFor>,
    /// The whole namespace is picked.
    pub whole: bool,
    /// The namespace, in the form.
    pub namespace: String,
    /// The kind of the workload, in the form.
    pub kind: String,
    /// The name of the workload, in the form; empty: the whole namespace.
    pub name: String,
    /// Why.
    pub reason: String,
}

impl ExceptDialog {
    /// The form for `rule`, on the object `from` when it was opened on one.
    pub fn new(rule: &PolicyRule, from: Option<ExceptionFor>) -> ExceptDialog {
        let namespaces_only = rule.family == PolicyFamily::Gatekeeper;
        ExceptDialog {
            rule: rule.key.clone(),
            kind_name: rule.kind.clone(),
            namespaces_only,
            whole: namespaces_only,
            from,
            // A rule of one namespace applies nowhere else.
            namespace: rule.key.namespace.clone().unwrap_or_default(),
            kind: WORKLOADS[0].to_string(),
            name: String::new(),
            reason: String::new(),
        }
    }

    /// What it is for. `None`: no namespace yet.
    pub fn target(&self) -> Option<ExceptionFor> {
        let (namespace, workload) = match &self.from {
            Some(from) => (from.namespace.clone(), from.workload.clone()),
            None => {
                let name = self.name.trim();
                let own = (!name.is_empty()).then(|| (self.kind.clone(), name.to_string()));
                (self.namespace.trim().to_string(), own)
            }
        };
        let whole = self.namespaces_only || (self.from.is_some() && self.whole);
        (!namespace.is_empty()).then(|| ExceptionFor {
            namespace,
            workload: workload.filter(|_| !whole),
        })
    }

    /// The order it asks for. `None`: something is missing, or the reason is too long.
    pub fn order(&self) -> Option<PolicyOrder> {
        let reason = self.reason.trim();
        let fits = !reason.is_empty() && reason.chars().count() <= MAX_REASON_CHARS;
        Some(PolicyOrder::Except {
            target: self.target().filter(|_| fits)?,
            reason: reason.to_string(),
        })
    }
}

/// How many of the objects listed under a rule are in `namespace`.
pub fn listed_in(objects: &[RuleObject], namespace: &str) -> u32 {
    let here = objects
        .iter()
        .filter(|object| object.namespace.as_deref() == Some(namespace));
    amount(here.count())
}

/// Opens the form of an exception of `rule`.
pub fn open_except(ui: &mut UiState, rule: &PolicyRule, from: Option<ExceptionFor>) -> Vec<Effect> {
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu = false;
        detail.mode_menu = false;
    }
    let form = PolicyDialog::Except(Box::new(ExceptDialog::new(rule, from)));
    ui.protected.policy = Some(Box::new(form));
    Vec::new()
}

/// Changes the form of an exception that shows.
pub fn change_except(ui: &mut ProtectedUi, change: impl FnOnce(&mut ExceptDialog)) {
    if let Some(PolicyDialog::Except(form)) = ui.policy.as_deref_mut() {
        change(form);
    }
}

/// "Continue…" of the form of an exception: the command that asks the host for its popup. The
/// form closes. `None`: it is not complete.
pub fn submit_except(ui: &mut ProtectedUi) -> Option<Command> {
    let Some(PolicyDialog::Except(form)) = ui.policy.as_deref() else {
        return None;
    };
    let command = ask(form.rule.clone(), form.order()?);
    ui.policy = None;
    Some(command)
}

// ---------------------------------------------------------------- the form of a new rule

/// What a new rule can start from: a model, by its name in [`kd_shell::policy_models`], and its
/// texts. The last one is an empty YAML.
pub const MODELS: [(&str, &str, &str); 6] = [
    ("labels", keys::STARTER_LABELS, keys::STARTER_LABELS_TEXT),
    ("image_tag", keys::STARTER_TAG, keys::STARTER_TAG_TEXT),
    (
        "requests",
        keys::STARTER_REQUESTS,
        keys::STARTER_REQUESTS_TEXT,
    ),
    (
        "privileged",
        keys::STARTER_PRIVILEGED,
        keys::STARTER_PRIVILEGED_TEXT,
    ),
    (
        "registries",
        keys::STARTER_REGISTRIES,
        keys::STARTER_REGISTRIES_TEXT,
    ),
    ("", keys::STARTER_BLANK, keys::STARTER_BLANK_TEXT),
];

/// "New rule…".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRule {
    /// How it is written, so the tool that will apply it.
    pub family: PolicyFamily,
    /// The model picked, in [`MODELS`].
    pub model: usize,
}

/// The families a rule can be written in, in the order of the switch: those the cluster serves.
/// Of the two of Kyverno, the one written in CEL is first: Kyverno 1.20 does not apply the other
/// one.
pub fn new_families(report: &ComplianceReport, kinds: &KindList) -> Vec<PolicyFamily> {
    let serves = |group: &str, plural: &str| {
        let mut kinds = kinds.kinds.iter();
        kinds.any(|kind| kind.group == group && kind.plural == plural)
    };
    let cel = serves(KYVERNO_GROUP, "validatingpolicies");
    let old = serves(KYVERNO_OLD_GROUP, "clusterpolicies");
    let tools = report.tools;
    [
        (tools.kyverno && cel, PolicyFamily::Kyverno),
        (tools.kyverno && (old || !cel), PolicyFamily::KyvernoOld),
        (tools.gatekeeper, PolicyFamily::Gatekeeper),
    ]
    .into_iter()
    .filter_map(|(is, family)| is.then_some(family))
    .collect()
}

/// What the switch calls `family` among `families`: its tool, or its group when the tool has
/// another one there.
pub fn family_name(family: PolicyFamily, families: &[PolicyFamily]) -> &'static str {
    let same = families.iter().filter(|own| own.tool() == family.tool());
    let several = same.count() > 1;
    match family {
        PolicyFamily::Kyverno if several => KYVERNO_GROUP,
        PolicyFamily::KyvernoOld if several => KYVERNO_OLD_GROUP,
        _ => tool_name(family.tool()),
    }
}

/// Opens "New rule…".
pub fn open_new(ui: &mut UiState, report: &ComplianceReport, kinds: &KindList) -> Vec<Effect> {
    if let Some(family) = new_families(report, kinds).first() {
        ui.protected.policy = Some(Box::new(PolicyDialog::New(NewRule {
            family: *family,
            model: 0,
        })));
    }
    Vec::new()
}

/// Changes the form of a new rule that shows.
pub fn change_new(ui: &mut ProtectedUi, change: impl FnOnce(&mut NewRule)) {
    if let Some(PolicyDialog::New(form)) = ui.policy.as_deref_mut() {
        change(form);
    }
}

/// Moves the choice of a model by `by` rows; it stays on the list.
pub fn move_model(ui: &mut ProtectedUi, by: isize) {
    change_new(ui, |form| {
        let last = MODELS.len() - 1;
        form.model = form.model.saturating_add_signed(by).min(last);
    });
}

/// "Open the YAML": the form closes, and the editor of "Create from a YAML…" opens on the model.
/// A text already in that editor is never replaced.
pub fn open_yaml(ui: &mut UiState, kinds: &KindList) -> Vec<Effect> {
    let Some(PolicyDialog::New(form)) = ui.protected.policy.as_deref() else {
        return Vec::new();
    };
    let (id, ..) = MODELS[form.model.min(MODELS.len() - 1)];
    let text = kd_shell::policy_models::text(id, form.family, kinds);
    ui.protected.policy = None;
    let effects = crate::create::open(ui);
    if let (Some(text), Some(create)) = (text, ui.protected.create.as_mut())
        && create.is_blank()
    {
        create.draft = std::sync::Arc::new(EditDraft::new(text.to_string()));
    }
    effects
}

// ---------------------------------------------------------------- the popup of an order

/// Who breaks a rule now: what "Block" would refuse.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Breaking {
    /// How many, or that nobody does, or that nobody knows.
    pub title: String,
    /// Their name, their kind and their namespace.
    pub objects: Vec<(String, String, String)>,
    /// "and 12 more".
    pub more: Option<String>,
    /// How many objects its engine left out: they may be refused too.
    pub skipped: Vec<String>,
}

/// A row of the recap of an order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OrderRow {
    /// Its label.
    pub label: String,
    /// The value before, for what changes.
    pub before: Option<String>,
    /// The value; the kind, for an object.
    pub value: String,
    /// The name of the object, as `kubectl` takes it.
    pub name: Option<String>,
}

/// What the popup of an order says beside the recap of every popup.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OrderText {
    /// The rows of the recap.
    pub rows: Vec<OrderRow>,
    /// What it does.
    pub effects: Vec<String>,
    /// "Block" only: who breaks the rule now.
    pub breaking: Option<Breaking>,
    /// What to know before: who undoes it, a setting not read.
    pub notes: Vec<String>,
}

/// What the popup of `order` on a rule says, once the host read it (`facts`). `rule`: the rule
/// as the page read it, for who breaks it now.
pub fn order_text(
    catalog: &Catalog,
    report: &ComplianceReport,
    order: &PolicyOrder,
    facts: Option<&PolicyFacts>,
    rule: Option<&PolicyRule>,
) -> OrderText {
    let reader = Reader::new(catalog, report, 0, false);
    let mut text = OrderText::default();
    let row = |key: &str, value: String| OrderRow {
        label: catalog.text(key),
        value,
        ..OrderRow::default()
    };
    match order {
        PolicyOrder::SetMode { mode } => {
            let word = |mode: PolicyMode| catalog.text(mode_word(mode).1);
            let before = facts.map(|facts| match &facts.stance {
                PolicyStance::One(own) => word(*own),
                PolicyStance::Mixed(PolicyMode::Block) => catalog.text(keys::MODE_BLOCK_PART),
                PolicyStance::Mixed(PolicyMode::Warn) => catalog.text(keys::MODE_WARN_PART),
                PolicyStance::Mixed(PolicyMode::Observe) => word(PolicyMode::Observe),
                PolicyStance::Other(own) => safe(own),
                PolicyStance::None => "–".to_string(),
            });
            text.rows.push(OrderRow {
                before,
                ..row(keys::COL_MODE, word(*mode))
            });
        }
        PolicyOrder::Except { target, reason } => {
            let whole = [("namespace", &*safe(&target.namespace))];
            text.rows.push(match &target.workload {
                Some((kind, name)) => OrderRow {
                    name: Some(safe(name)),
                    ..row(keys::ROW_FOR, safe(kind))
                },
                None => row(
                    keys::ROW_FOR,
                    catalog.text_with(keys::PICK_NAMESPACE, &whole),
                ),
            });
            if let Some(new) = facts.and_then(|facts| facts.creates.as_ref()) {
                text.rows.push(OrderRow {
                    name: Some(safe(&format!("{}/{}", new.namespace, new.name))),
                    ..row(keys::ROW_CREATES, "PolicyException".to_string())
                });
            }
            text.rows.push(row(keys::ROW_REASON, safe(reason)));
        }
        PolicyOrder::Unexcept { namespace } => {
            let whole = [("namespace", &*safe(namespace))];
            let who = catalog.text_with(keys::PICK_NAMESPACE, &whole);
            text.rows.push(row(keys::ROW_FOR, who));
        }
    }
    // The page read who breaks the rule: this never waits for the host.
    if let PolicyOrder::SetMode {
        mode: PolicyMode::Block,
    } = order
    {
        text.breaking = Some(reader.breaking(rule));
    }
    // The effect depends on what was read: until then the popup says it reads.
    let Some(facts) = facts else {
        text.effects.push(catalog.text(keys::POPUP_READING));
        return text;
    };
    text.effects = reader.effects(order, facts);
    text.notes = reader.notes(order, facts);
    text
}

impl Reader<'_> {
    fn effects(&self, order: &PolicyOrder, facts: &PolicyFacts) -> Vec<String> {
        let mut lines = Vec::new();
        match order {
            PolicyOrder::SetMode { mode } => {
                lines.push(self.text(match mode {
                    // What breaks it already may still change, not what is made again.
                    PolicyMode::Block if facts.tolerates => keys::EFFECT_TOLERATES,
                    PolicyMode::Block => keys::EFFECT_BLOCK,
                    PolicyMode::Warn => keys::EFFECT_WARN,
                    PolicyMode::Observe => keys::EFFECT_OBSERVE,
                }));
                let overrides = self.overrides(&facts.overrides);
                if !overrides.is_empty() {
                    let own = [("namespaces", &*overrides.join("; "))];
                    lines.push(self.with(keys::EFFECT_OVERRIDES, &own));
                }
            }
            PolicyOrder::Except { target, .. } => lines.push(match &target.workload {
                Some((kind, _)) => {
                    self.with(keys::EFFECT_EXCEPT_WORKLOAD, &[("kind", &safe(kind))])
                }
                None => {
                    let own = [("namespace", &*safe(&target.namespace))];
                    self.with(keys::EFFECT_EXCEPT_NAMESPACE, &own)
                }
            }),
            PolicyOrder::Unexcept { namespace } => {
                let own = [("namespace", &*safe(namespace))];
                lines.push(self.with(keys::EFFECT_UNEXCEPT, &own));
            }
        }
        lines
    }

    /// Who breaks the rule now, by what the page read: what "Block" would refuse.
    fn breaking(&self, rule: Option<&PolicyRule>) -> Breaking {
        let Some(rule) = rule else {
            let why = self.text(keys::UNKNOWN_READING);
            return Breaking {
                title: self.with(keys::NOW_UNKNOWN, &[("why", &why)]),
                ..Breaking::default()
            };
        };
        let skipped = self.skipped(rule);
        let only = |title: String| Breaking {
            title,
            skipped: skipped.clone(),
            ..Breaking::default()
        };
        let title = match rule.finding {
            PolicyFinding::Objects { total, .. } => {
                self.words.counted(keys::NOW_REFUSED, total, &[])
            }
            PolicyFinding::Violations { total, .. } => {
                self.words.counted(keys::NOW_VIOLATIONS, total, &[])
            }
            PolicyFinding::Respected { .. } => return only(self.text(keys::NOW_NONE)),
            PolicyFinding::Unknown(why) => {
                let why = self.unknown(why);
                return only(self.with(keys::NOW_UNKNOWN, &[("why", &why)]));
            }
        };
        let row = |object: &RuleObject| {
            let namespace = object.namespace.as_deref().unwrap_or_default();
            (safe(&object.name), safe(&object.kind), safe(namespace))
        };
        Breaking {
            title,
            objects: rule.objects.iter().map(row).collect(),
            more: self.without_a_row(rule),
            skipped,
        }
    }

    fn notes(&self, order: &PolicyOrder, facts: &PolicyFacts) -> Vec<String> {
        let mut lines = Vec::new();
        let tool = tool_name(facts.family.tool());
        // An exception of Kyverno is an object of its own: nothing puts it back.
        let undone = facts.creates.is_none() || !matches!(order, PolicyOrder::Except { .. });
        if let Some(manager) = facts.manager.as_ref().filter(|_| undone) {
            lines.push(match manager {
                PolicyManager::ArgoCd {
                    application: Some(name),
                } => self.with(keys::NOTE_ARGO_APP, &[("name", &safe(name))]),
                PolicyManager::ArgoCd { application: None } => self.text(keys::NOTE_ARGO),
                PolicyManager::Flux { name } => {
                    self.with(keys::NOTE_FLUX, &[("name", &safe(name))])
                }
                PolicyManager::Helm { release } => {
                    self.with(keys::NOTE_HELM, &[("name", &safe(release))])
                }
            });
        }
        if facts.in_engine {
            lines.push(self.with(keys::NOTE_ENGINE, &[("tool", tool)]));
        }
        if facts.creates.is_some() && facts.place == ExceptionPlace::Unknown {
            lines.push(self.text(keys::NOTE_PLACE));
        }
        lines
    }
}
