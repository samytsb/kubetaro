//! A rule opened (X13 of `docs/behaviour.md`), in words: what it does now, who breaks it and
//! what its engine says of them, its exceptions, what it looks at, and the tool that manages it.
//! It is the overview of the detail of the rule, drawn by [`crate::ui::compliance`].

use kd_api::ObjectKey;
use kd_api::UnixMillis;
use kd_api::compliance::{
    ComplianceReport, ExceptionCovers, ExceptionFor, ExceptionPlace, ExceptionWorks, PolicyDoes,
    PolicyException, PolicyFinding, PolicyHealth, PolicyManager, PolicyOverride, PolicyPart,
    PolicyRule, PolicySkipped, PolicyStance, PolicyTargets,
};
use kd_catalog::Catalog;
use kd_catalog::compliance::keys;

use super::{Look, Mode, Reader, amount, checks, mode_word, object_row, order, tool_name};
use crate::scans::{ObjectRow, safe};

/// An object that breaks the rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breaker {
    /// The object, and what the engine says of it.
    pub row: ObjectRow,
    /// What an exception made from here is for.
    pub except: Option<ExceptionFor>,
}

/// How an exception is taken away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removal {
    /// Its object is deleted.
    Delete(ObjectKey),
    /// The rule itself holds this namespace.
    Namespace(String),
}

/// An exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExceptionRow {
    /// What it is for.
    pub who: String,
    /// "Deployment · orders", "the whole namespace".
    pub place: String,
    /// Why, by whoever made it, between quotes.
    pub reason: Option<String>,
    /// Why it does nothing.
    pub off: Option<String>,
    /// Its name when nothing else tells it, until when, and for which other rules.
    pub notes: Vec<String>,
    /// How to take it away.
    pub remove: Option<Removal>,
}

/// A part of a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartRow {
    /// Its name.
    pub name: String,
    /// Its mode.
    pub mode: Mode,
    /// What it says to whoever breaks it.
    pub says: String,
}

/// The tool that manages a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manager {
    /// "Argo CD".
    pub tool: &'static str,
    /// "Application policies".
    pub what: String,
}

/// A rule opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// Its mode.
    pub mode: Mode,
    /// The answer in one or two sentences.
    pub lede: String,
    /// How many objects its engine left out, and what left them out.
    pub skipped: Vec<String>,
    /// What it checks, by whoever wrote it.
    pub says: String,
    /// "What Kyverno says".
    pub says_of: String,
    /// Those that break it.
    pub breakers: Vec<Breaker>,
    /// Those the engine could not check, and why.
    pub unchecked: Vec<Breaker>,
    /// How many objects break it. Of violations, only those listed say which objects they are.
    pub total: u32,
    /// "And 14 other objects.", or that the list is cut.
    pub more: Option<String>,
    /// Its parts, when they differ or when there are several.
    pub parts: Vec<PartRow>,
    /// "warns in staging, dev-*".
    pub overrides: Vec<String>,
    /// Its exceptions. `None`: nothing to make an exception of.
    pub exceptions: Option<Vec<ExceptionRow>>,
    /// What it looks at: a label and a value.
    pub targets: Vec<(String, String)>,
    /// Other conditions narrow it.
    pub narrowed: Option<String>,
    /// The tool that would undo a change.
    pub manager: Option<Manager>,
}

/// The rule `rule` of `report`, in words.
pub fn card(
    catalog: &Catalog,
    report: &ComplianceReport,
    rule: &PolicyRule,
    now: UnixMillis,
) -> Card {
    Reader::new(catalog, report, now, false).card(rule)
}

impl Reader<'_> {
    fn card(&self, rule: &PolicyRule) -> Card {
        let tool = tool_name(rule.family.tool());
        let id = super::rule_id(&rule.key);
        let excepts = order::except_block(self.report, rule).is_none();
        let breakers: Vec<Breaker> = rule
            .objects
            .iter()
            .map(|object| Breaker {
                row: object_row(&id, object),
                except: object
                    .namespace
                    .as_ref()
                    .filter(|_| excepts)
                    .map(|namespace| ExceptionFor {
                        namespace: namespace.clone(),
                        workload: Some((object.kind.clone(), object.name.clone())),
                    }),
            })
            .collect();
        // The title of their part says that they were not checked.
        let unchecked = rule
            .unchecked
            .iter()
            .map(|object| Breaker {
                row: ObjectRow {
                    unchecked: false,
                    ..object_row(&id, object)
                },
                except: None,
            })
            .collect();
        // Violations and objects are not the same number: an object can have several.
        let listed = rule.objects.len();
        let (total, more) = match rule.finding {
            PolicyFinding::Violations { cut, .. } => {
                (amount(listed), cut.then(|| self.text(keys::FACT_CUT)))
            }
            finding => {
                let more = (finding.count() as usize).saturating_sub(listed);
                let more = (more > 0).then(|| self.more_objects(more));
                (finding.count(), more)
            }
        };
        Card {
            mode: self.mode(rule),
            lede: self.lede(rule, tool),
            skipped: self.skipped(rule),
            says: safe(if rule.says.is_empty() {
                &rule.title
            } else {
                &rule.says
            }),
            says_of: self.with(keys::SAYS_OF, &[("tool", tool)]),
            breakers,
            unchecked,
            total,
            more,
            parts: self.parts(rule),
            overrides: self.overrides(&rule.overrides),
            exceptions: checks(rule).then(|| {
                let own = rule.exceptions.iter();
                own.map(|exception| self.exception(rule, exception))
                    .collect()
            }),
            targets: self.targets(&rule.targets),
            narrowed: rule
                .targets
                .narrowed
                .then(|| self.text(keys::TARGET_NARROWED)),
            manager: rule.manager.as_ref().map(manager),
        }
    }

    /// "8 objects do not respect it. It observes: nothing is refused."
    fn lede(&self, rule: &PolicyRule, tool: &str) -> String {
        let now = self.now(rule, tool);
        if !checks(rule) || rule.health == PolicyHealth::NotApplied {
            return now;
        }
        let found = match rule.finding {
            PolicyFinding::Objects { total, .. } => {
                self.words.counted(keys::RULE_OBJECTS, total, &[])
            }
            PolicyFinding::Violations { total, .. } => {
                self.words.counted(keys::RULE_VIOLATIONS, total, &[])
            }
            PolicyFinding::Respected { .. } => self.text(keys::RULE_RESPECTED),
            PolicyFinding::Unknown(why) => {
                self.with(keys::RULE_UNKNOWN, &[("why", &self.unknown(why))])
            }
        };
        format!("{found} {now}")
    }

    /// "In the reports read, 1 object was not checked: the exception team/old left it out."
    pub(super) fn skipped(&self, rule: &PolicyRule) -> Vec<String> {
        let own = |skipped: &PolicySkipped| {
            let name = safe(skipped.exception.as_deref().unwrap_or_default());
            let key = match (&skipped.exception, skipped.ended) {
                (None, _) => keys::RULE_SKIPPED,
                (Some(_), false) => keys::RULE_SKIPPED_EXCEPT,
                (Some(_), true) => keys::RULE_SKIPPED_ENDED,
            };
            self.words.counted(key, skipped.objects, &[("name", &name)])
        };
        rule.skipped.iter().map(own).collect()
    }

    /// What the rule does now.
    fn now(&self, rule: &PolicyRule, tool: &str) -> String {
        match &rule.health {
            PolicyHealth::NotApplied => return self.text(keys::NOW_NOT_APPLIED),
            PolicyHealth::NotReady(message) => {
                let why = safe(message);
                return self.with(keys::NOW_NOT_READY, &[("tool", tool), ("why", &why)]);
            }
            PolicyHealth::Ready | PolicyHealth::Silent => {}
        }
        match (&rule.stance, rule.does) {
            (PolicyStance::One(mode), _) => self.text(match mode_word(*mode).0 {
                Look::Block => keys::NOW_BLOCK,
                Look::Warn => keys::NOW_WARN,
                _ => keys::NOW_OBSERVE,
            }),
            (PolicyStance::Mixed(_), _) => self.text(keys::NOW_PART),
            (PolicyStance::Other(value), _) => {
                self.with(keys::NOW_OTHER, &[("mode", &safe(value))])
            }
            (PolicyStance::None, PolicyDoes::Changes) => self.text(keys::NOW_CHANGES),
            (PolicyStance::None, PolicyDoes::Creates) => self.text(keys::NOW_CREATES),
            (PolicyStance::None, PolicyDoes::Deletes) => self.text(keys::NOW_DELETES),
            (PolicyStance::None, PolicyDoes::Checks | PolicyDoes::ChecksImages) => {
                self.with(keys::NOW_OTHER, &[("mode", "–")])
            }
        }
    }

    fn parts(&self, rule: &PolicyRule) -> Vec<PartRow> {
        let own = |part: &PolicyPart| PartRow {
            name: safe(&part.name),
            mode: match part.mode {
                Some(mode) => {
                    let (look, key) = mode_word(mode);
                    let text = self.text(key);
                    Mode { look, text }
                }
                None => Mode {
                    look: Look::Plain,
                    text: super::does_word(part.does)
                        .map_or_else(|| "–".to_string(), |key| self.text(key)),
                },
            },
            says: safe(&part.says),
        };
        rule.parts.iter().map(own).collect()
    }

    pub(crate) fn overrides(&self, overrides: &[PolicyOverride]) -> Vec<String> {
        let own = |own: &PolicyOverride| {
            let mut namespaces: Vec<String> =
                own.namespaces.iter().map(|name| safe(name)).collect();
            if own.by_labels {
                namespaces.push(self.text(keys::OVERRIDE_LABELS));
            }
            let mode = self.text(mode_word(own.mode).1);
            let values = [("mode", &*mode), ("namespaces", &*namespaces.join(", "))];
            self.with(keys::OVERRIDE, &values)
        };
        overrides.iter().map(own).collect()
    }

    fn exception(&self, rule: &PolicyRule, exception: &PolicyException) -> ExceptionRow {
        let joined = |names: &[String]| {
            let names: Vec<String> = names.iter().map(|name| safe(name)).collect();
            names.join(", ")
        };
        let (who, place) = match &exception.covers {
            ExceptionCovers::Workload {
                namespace,
                kind,
                name,
            } => (safe(name), format!("{} · {}", safe(kind), safe(namespace))),
            ExceptionCovers::Namespaces { namespaces } => {
                let count = amount(namespaces.len());
                let place = self.words.counted(keys::EXC_NAMESPACE, count, &[]);
                (joined(namespaces), place)
            }
            ExceptionCovers::Named {
                kinds,
                namespaces,
                names,
            } => {
                let who = if names.is_empty() { kinds } else { names };
                let place: Vec<String> = [kinds, namespaces]
                    .into_iter()
                    .filter(|list| !list.is_empty() && *list != who)
                    .map(|list| joined(list))
                    .collect();
                (joined(who), place.join(" · "))
            }
            ExceptionCovers::Everything => (self.text(keys::EXC_EVERYTHING), String::new()),
            ExceptionCovers::Written => (self.text(keys::EXC_WRITTEN), String::new()),
        };
        let mut notes = Vec::new();
        // Several can say the same: only their names tell them.
        if let (ExceptionCovers::Everything | ExceptionCovers::Written, Some(key)) =
            (&exception.covers, &exception.key)
        {
            let namespace = key.namespace.as_deref().unwrap_or_default();
            notes.push(safe(&format!("{namespace}/{}", key.name)));
        }
        if let Some(at) = exception
            .ends_at
            .filter(|_| exception.works != ExceptionWorks::Ended)
        {
            let time = self.words.catalog.date_time(at, self.words.now);
            notes.push(self.with(keys::EXC_ENDS, &[("time", &time)]));
        }
        if !exception.also_for.is_empty() {
            let rules = joined(&exception.also_for);
            notes.push(self.with(keys::EXC_ALSO, &[("rules", &rules)]));
        }
        let remove = match (&exception.key, &exception.covers) {
            (Some(key), _) => Some(Removal::Delete(key.clone())),
            (None, ExceptionCovers::Namespaces { namespaces }) => {
                namespaces.first().cloned().map(Removal::Namespace)
            }
            _ => None,
        };
        ExceptionRow {
            who,
            place,
            reason: (!exception.reason.is_empty())
                .then(|| self.with(keys::EXC_REASON, &[("reason", &safe(&exception.reason))])),
            off: self.off(rule, exception.works),
            notes,
            remove,
        }
    }

    /// Why an exception does nothing, or that nobody knows.
    fn off(&self, rule: &PolicyRule, works: ExceptionWorks) -> Option<String> {
        Some(match works {
            ExceptionWorks::Yes => return None,
            ExceptionWorks::Off => self.text(keys::EXC_OFF),
            ExceptionWorks::Ended => self.text(keys::EXC_ENDED),
            ExceptionWorks::Unknown => self.text(keys::EXC_UNKNOWN),
            ExceptionWorks::Elsewhere => {
                let place = order::place(self.report, rule);
                let ExceptionPlace::In(namespace) = place else {
                    return Some(self.text(keys::EXCEPT_NO_NAMESPACE));
                };
                self.with(keys::EXC_ELSEWHERE, &[("namespace", &safe(namespace))])
            }
        })
    }

    fn targets(&self, targets: &PolicyTargets) -> Vec<(String, String)> {
        let joined = |names: &[String]| {
            let names: Vec<String> = names.iter().map(|name| safe(name)).collect();
            names.join(", ")
        };
        let mut rows = Vec::new();
        if !targets.kinds.is_empty() {
            rows.push((self.text(keys::TARGET_KINDS), joined(&targets.kinds)));
        }
        let but = joined(&targets.excluded);
        let only = match (targets.namespaces.is_empty(), targets.by_labels) {
            (_, false) => joined(&targets.namespaces),
            (true, true) => self.text(keys::TARGET_LABELS),
            (false, true) => {
                let labels = self.text(keys::OVERRIDE_LABELS);
                format!("{}, {labels}", joined(&targets.namespaces))
            }
        };
        let namespaces = match (only.is_empty(), but.is_empty()) {
            (true, true) => self.text(keys::TARGET_ALL),
            (true, false) => self.with(keys::TARGET_BUT, &[("names", &but)]),
            (false, true) => only,
            (false, false) => self.with(keys::TARGET_ONLY_BUT, &[("only", &only), ("names", &but)]),
        };
        rows.push((self.text(keys::TARGET_NAMESPACES), namespaces));
        rows
    }
}

/// The words of what a tool calls its objects are its own: never translated.
fn manager(manager: &PolicyManager) -> Manager {
    match manager {
        PolicyManager::ArgoCd { application } => Manager {
            tool: "Argo CD",
            what: application
                .as_deref()
                .map(|name| format!("Application {}", safe(name)))
                .unwrap_or_default(),
        },
        PolicyManager::Flux { name } => Manager {
            tool: "Flux",
            what: safe(name),
        },
        PolicyManager::Helm { release } => Manager {
            tool: "Helm",
            what: format!("release {}", safe(release)),
        },
    }
}
