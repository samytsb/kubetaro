//! What the page "Who can talk to whom" says (E1 to E12 of `docs/behaviour.md`): the answer in
//! one sentence, the two ends and what each lets through, every rule with what it asks for and
//! what misses, and what the app does not know.
//!
//! Nothing here says that something works: the sentences are about what the NetworkPolicies
//! let through.

use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{
    CheckHint, CheckWhat, HalfWhy, SideState, Sure, TalkAnswer, TalkAround, TalkBetween, TalkCheck,
    TalkDns, TalkEnd, TalkHalf, TalkNamespaces, TalkNow, TalkOther, TalkPass, TalkPeer, TalkQuery,
    TalkReport, TalkRule, TalkSide, TalkWay, network_policies,
};
use kd_api::{Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_catalog::kinds::keys as kind_keys;
use kd_catalog::rights::keys as rights_keys;
use kd_catalog::talk::keys;

use super::{TalkUi, kind_name, safe};
use crate::access::{GapText, Part, Tone, joined, list_of};
use crate::text::with_context;

/// Most ports a sentence says before "and 3 others".
const MAX_PORTS: usize = 4;

/// Most names a sentence says before "and 3 others".
const MAX_NAMES: usize = 3;

/// How a rule, a line of it or a way stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// It lets through, or fits.
    Open,
    /// It does not.
    Shut,
    /// It cannot be told.
    Unsure,
    /// It is about something else.
    Aside,
}

impl From<Sure> for Mark {
    fn from(sure: Sure) -> Self {
        match sure {
            Sure::Yes => Mark::Open,
            Sure::Unknown => Mark::Unsure,
            Sure::No => Mark::Shut,
        }
    }
}

/// The icon of a rule: how it stands, or whom it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// How it stands for the other end.
    Mark(Mark),
    /// Pods picked by their labels.
    Pods,
    /// Whole namespaces.
    Namespaces,
    /// Services.
    Services,
    /// Addresses, names, and everybody.
    World,
}

/// An end of the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndText {
    /// Its kind; `None`: an address.
    pub kind: Option<Kind>,
    /// Its name.
    pub name: String,
    /// "Deployment, shop, 3 Pods".
    pub about: String,
}

/// What one end lets through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    /// How it stands.
    pub mark: Mark,
    /// "It may come in".
    pub title: String,
    /// Why.
    pub text: String,
}

/// The way from one end to the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    /// Who talks.
    pub from: EndText,
    /// What it may send.
    pub out: Gate,
    /// What the other one takes in.
    pub into: Gate,
    /// Who is talked to.
    pub to: EndText,
}

/// How the last words of a rule are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FateTone {
    /// What matters is in it.
    Said,
    /// The one thing that misses, or a refusal.
    Missing,
    /// Not about the other end at all.
    Quiet,
    /// To look at.
    Unsure,
}

/// What a rule does with the other end, or the Pods it is about now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fate {
    /// The words.
    pub parts: Vec<Part>,
    /// How they are drawn.
    pub tone: FateTone,
}

/// One rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// Its DOM key, unique on the page.
    pub id: String,
    /// Its icon.
    pub icon: Icon,
    /// Whom it is about.
    pub who: Vec<Part>,
    /// Its ports, as the policy writes them; empty for a policy without a rule.
    pub ports: String,
    /// It is about every port.
    pub all_ports: bool,
    /// What it does with the other end.
    pub fate: Fate,
    /// The name of its policy.
    pub policy_name: String,
    /// The policy, which a click opens.
    pub policy: ObjectKey,
    /// Whether its lines are unfolded; `None`: it has none.
    pub open: Option<bool>,
}

/// One line of a rule: what it asks for, and what the other end has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// What is looked at.
    pub what: String,
    /// What the rule asks for.
    pub wanted: String,
    /// What the other end has.
    pub found: String,
    /// `found` is words of the app, not a value of the cluster.
    pub is_said: bool,
    /// Whether it fits.
    pub mark: Mark,
}

/// The lines of a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checks {
    /// The title of what the other end has: "storefront has".
    pub has: String,
    /// The lines.
    pub rows: Vec<Check>,
    /// What the reader should know of them.
    pub hints: Vec<String>,
}

/// Something to know, in a box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// What it is.
    pub title: String,
    /// What it means.
    pub text: String,
}

/// One line of the page, from top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The title of a way, with a word about its rules.
    Section(String, String),
    /// A rule.
    Rule(Box<Rule>),
    /// What the rule above asks for.
    Checks(Checks),
    /// A sentence in the place of the rules, or after them. The mark says how the way stands.
    Said(Mark, String),
    /// Rules that are not shown.
    Text(String),
    /// Something to know.
    Notice(Notice),
}

/// The answer in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The answer in one sentence.
    pub lede: String,
    /// The facts under it.
    pub facts: Vec<Vec<Part>>,
    /// What makes the answer incomplete.
    pub gaps: Vec<GapText>,
    /// What makes the rules themselves count for nothing.
    pub notices: Vec<Notice>,
    /// The two ends, for a question between two of them.
    pub way: Option<Way>,
    /// The rules of each way, and what follows them.
    pub lines: Vec<Line>,
    /// What the page counts, and what it does not know.
    pub limits: Vec<String>,
}

fn part(text: impl Into<String>, tone: Tone) -> Part {
    Part {
        text: text.into(),
        tone,
    }
}

fn number(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// The answer of `report` in words, with the rules `ui` unfolded. `context`: the context in use.
/// `None`: no answer yet.
pub fn page(
    catalog: &Catalog,
    report: &TalkReport,
    ui: &TalkUi,
    context: Option<&str>,
) -> Option<Page> {
    let words = Words {
        catalog,
        report,
        ui,
        context,
    };
    let mut page = match report.answer.as_ref()? {
        TalkAnswer::Between(answer) => words.between(answer),
        TalkAnswer::Around(answer) => words.around(answer),
    };
    page.limits = words.limits();
    page.notices = words.not_applied();
    Some(page)
}

/// What puts an answer in words.
struct Words<'a> {
    catalog: &'a Catalog,
    report: &'a TalkReport,
    ui: &'a TalkUi,
    context: Option<&'a str>,
}

/// One way of an answer, with who is at each side of it.
struct Side<'a> {
    half: &'a TalkHalf,
    /// How the page names whom the policies select.
    me: &'a str,
    /// How it names the other end; none around one end.
    other: Option<&'a str>,
}

impl Side<'_> {
    /// Whose ports the rules are about.
    fn target(&self) -> &str {
        match self.half.way {
            TalkWay::In => self.me,
            TalkWay::Out => self.other.unwrap_or(self.me),
        }
    }

    /// The order of the ways: first what stops, then what may, then what the rules open.
    fn rank(&self) -> u8 {
        let half = self.half;
        if half.passes == TalkPass::Nothing {
            0
        } else if half.passes == TalkPass::Unknown || !half.others.is_empty() {
            1
        } else if !half.rules.is_empty() {
            2
        } else {
            3
        }
    }
}

impl Words<'_> {
    /// The text of `key`; the parts of `values` stand where it names them.
    fn fill(&self, key: &str, values: &[(&str, Vec<Part>)]) -> Vec<Part> {
        let markers: Vec<String> = (0..values.len())
            .map(|index| format!("\u{0}{index}"))
            .collect();
        let named: Vec<(&str, &str)> = values
            .iter()
            .zip(&markers)
            .map(|((name, _), marker)| (*name, marker.as_str()))
            .collect();
        let mut parts = Vec::new();
        for segment in self.catalog.text_segments(key, &named) {
            let at = markers.iter().position(|marker| *marker == segment.text);
            match at.and_then(|at| values.get(at)) {
                Some((_, value)) => parts.extend(value.iter().cloned()),
                None => parts.push(part(segment.text, Tone::Plain)),
            }
        }
        parts
    }

    /// "a, b and 3 others".
    fn some_of(&self, names: &[String], more: usize, most: usize) -> String {
        let shown = names.len().min(most);
        let left = names.len() - shown + more;
        let shown = names.get(..shown).unwrap_or_default();
        if left == 0 {
            return joined(&list_of(self.catalog, shown, Tone::Plain));
        }
        let others = self
            .catalog
            .text_count(rights_keys::OTHERS, number(left), &[]);
        format!("{} {others}", shown.join(", "))
    }

    /// The values of a rule, each in mono.
    fn values(names: &[String]) -> Vec<Part> {
        let mut parts = Vec::new();
        for (index, name) in names.iter().enumerate() {
            if index > 0 {
                parts.push(part(", ", Tone::Plain));
            }
            parts.push(part(safe(name), Tone::Mono));
        }
        parts
    }

    /// How a sentence names `end`: by its name, with its namespace when the other end has the
    /// same one.
    fn name(&self, end: &TalkEnd, other: Option<&TalkEnd>) -> String {
        match (end, other) {
            (TalkEnd::Object { key }, Some(TalkEnd::Object { key: other }))
                if key.name == other.name && key.namespace != other.namespace =>
            {
                let namespace = key.namespace.as_deref().unwrap_or_default();
                format!("{}/{}", safe(namespace), safe(&key.name))
            }
            (TalkEnd::Object { key }, _) => safe(&key.name),
            (TalkEnd::Address { address }, _) => address.to_string(),
        }
    }

    fn end(&self, side: &TalkSide, name: &str) -> EndText {
        let (kind, about) = match &side.end {
            TalkEnd::Address { .. } => (None, self.catalog.text(keys::OUTSIDE)),
            TalkEnd::Object { key } => {
                let mut about = vec![
                    kind_name(key.kind).to_string(),
                    safe(key.namespace.as_deref().unwrap_or_default()),
                ];
                if key.kind != Kind::Pod && side.state == SideState::Known {
                    let pods = u64::from(side.pods);
                    about.push(self.catalog.text_count(keys::PODS, pods, &[]));
                }
                (Some(key.kind), about.join(", "))
            }
        };
        EndText {
            kind,
            name: name.to_string(),
            about,
        }
    }

    /// What there is to say of an end without a Pod to read the rules against.
    fn missing(&self, side: &TalkSide, name: &str) -> Option<String> {
        let key = match side.state {
            SideState::Known => return None,
            SideState::Gone => keys::GONE,
            SideState::Ended => keys::ENDED,
            SideState::NoPods => keys::NO_PODS,
            SideState::Unread { .. } => keys::UNREAD,
        };
        Some(self.catalog.text_with(key, &[("name", name)]))
    }

    // ---- between two ends

    fn between(&self, answer: &TalkBetween) -> Page {
        let from = self.name(&answer.from.end, Some(&answer.to.end));
        let to = self.name(&answer.to.end, Some(&answer.from.end));
        let missing = self
            .missing(&answer.from, &from)
            .or_else(|| self.missing(&answer.to, &to));
        let is_whole = missing.is_none();
        let out = Side {
            half: &answer.out,
            me: &from,
            other: Some(&to),
        };
        let into = Side {
            half: &answer.into,
            me: &to,
            other: Some(&from),
        };
        let way = Way {
            from: self.end(&answer.from, &from),
            out: self.gate(&out, &answer.from),
            into: self.gate(&into, &answer.to),
            to: self.end(&answer.to, &to),
        };
        let mut lines = Vec::new();
        self.dns(&mut lines, &answer.dns, &from);
        let mut sides = [out, into];
        // The first way stays first when both stand the same.
        sides.sort_by_key(Side::rank);
        let shown = sides
            .iter()
            .filter(|side| is_whole && side.half.why != HalfWhy::Address);
        for (index, side) in shown.enumerate() {
            self.section(&mut lines, side, index == 0);
        }
        let facts = if is_whole {
            self.facts(answer, &sides)
        } else {
            Vec::new()
        };
        Page {
            lede: missing.unwrap_or_else(|| self.between_lede(answer, &from, &to)),
            facts,
            gaps: self.gaps(&[&answer.out, &answer.into], &[&answer.from, &answer.to]),
            notices: Vec::new(),
            way: Some(way),
            lines,
            limits: Vec::new(),
        }
    }

    /// The port the question is about.
    fn port(&self) -> Option<String> {
        match &self.report.query {
            TalkQuery::Between { port, .. } => port.map(|port| port.to_string()),
            TalkQuery::Around { .. } => None,
        }
    }

    /// "The NetworkPolicies let storefront reach api, on port 8080/TCP only".
    fn between_lede(&self, answer: &TalkBetween, from: &str, to: &str) -> String {
        let port = self.port();
        let mut values = vec![("from", from), ("to", to)];
        let (plain, on_port) = match answer.passes {
            TalkPass::All => (keys::LEDE_ALL, keys::LEDE_ALL_PORT),
            TalkPass::Nothing => (keys::LEDE_NOTHING, keys::LEDE_NOTHING_PORT),
            TalkPass::Unknown => (keys::LEDE_UNKNOWN, keys::LEDE_UNKNOWN_PORT),
            TalkPass::Some => (keys::LEDE_SOME_PORTS, keys::LEDE_SOME_PORTS),
        };
        let mut lede = if answer.passes == TalkPass::Some && !answer.open.is_empty() {
            let ports = self.some_of(&answer.open, 0, MAX_PORTS);
            values.push(("ports", &ports));
            self.catalog
                .text_count(keys::LEDE_SOME, number(answer.open.len()), &values)
        } else if let Some(port) = &port {
            values.push(("port", port));
            self.catalog.text_with(on_port, &values)
        } else {
            self.catalog.text_with(plain, &values)
        };
        let passes = matches!(answer.passes, TalkPass::All | TalkPass::Some);
        if passes && (answer.out.filters || answer.into.filters) {
            lede.push_str(&self.catalog.text(keys::LEDE_FILTERS));
        }
        let others = [&answer.out, &answer.into]
            .iter()
            .any(|half| !half.others.is_empty());
        if others && answer.passes != TalkPass::Unknown {
            lede.push_str(&self.catalog.text(keys::LEDE_OTHERS));
        }
        lede
    }

    fn facts(&self, answer: &TalkBetween, sides: &[Side<'_>; 2]) -> Vec<Vec<Part>> {
        let mut facts = Vec::new();
        let shut = sides
            .iter()
            .find(|side| side.half.passes == TalkPass::Nothing);
        if let Some(shut) = shut {
            facts.extend(self.nearest(shut));
        } else if answer.passes == TalkPass::Nothing {
            facts.push(vec![part(
                self.catalog.text(keys::NO_COMMON_PORT),
                Tone::Plain,
            )]);
        }
        if let (Some(service), Some(pod)) = (self.port(), answer.pod_port) {
            facts.push(self.fill(
                keys::POD_PORT,
                &[
                    ("service", vec![part(service, Tone::Mono)]),
                    ("pod", vec![part(pod.to_string(), Tone::Mono)]),
                ],
            ));
        }
        for side in [&answer.from, &answer.to] {
            if !side.differ.is_empty() {
                let names: Vec<String> = side.differ.iter().map(|name| safe(name)).collect();
                let names = self.some_of(&names, 0, MAX_NAMES);
                facts.push(vec![part(
                    self.catalog.text_with(keys::DIFFER, &[("names", &names)]),
                    Tone::Plain,
                )]);
            }
        }
        facts
    }

    /// The one thing the nearest rule of a closed way misses.
    fn nearest(&self, side: &Side<'_>) -> Option<Vec<Part>> {
        let rule = side.half.rules.first().filter(|rule| rule.near)?;
        let check = rule.checks.iter().find(|check| check.passes == Sure::No)?;
        let key = match (check.what, &check.found) {
            (CheckWhat::Label, Some(_)) => keys::NEAR_LABEL,
            (CheckWhat::Label, None) => keys::NEAR_LABEL_NONE,
            (CheckWhat::NamespaceLabel, Some(_)) => keys::NEAR_NAMESPACE_LABEL,
            (CheckWhat::NamespaceLabel, None) => keys::NEAR_NAMESPACE_LABEL_NONE,
            (CheckWhat::Namespace, Some(_)) => keys::NEAR_NAMESPACE,
            (CheckWhat::Port, Some(_)) => keys::NEAR_PORT,
            _ => return None,
        };
        let found = check.found.as_deref().unwrap_or_default();
        Some(self.fill(
            key,
            &[
                ("wanted", vec![part(safe(&check.wanted), Tone::Mono)]),
                ("found", vec![part(safe(found), Tone::Mono)]),
                ("who", vec![part(side.other?, Tone::Plain)]),
            ],
        ))
    }

    /// What one end lets through, on the way.
    fn gate(&self, side: &Side<'_>, end: &TalkSide) -> Gate {
        let half = side.half;
        let unsure = |text: String| Gate {
            mark: Mark::Unsure,
            title: self.catalog.text(keys::GATE_UNSURE),
            text,
        };
        if end.state != SideState::Known {
            return unsure(self.catalog.text(keys::GATE_NO_END));
        }
        if let Some(other) = half.others.first() {
            let mut kind = safe(&other.kind);
            // The one of Calico has the name of the one of Kubernetes.
            if kind == "NetworkPolicy" {
                kind = format!("{kind} ({})", safe(&other.group));
            }
            return unsure(
                self.catalog
                    .text_with(keys::GATE_OTHERS, &[("kind", &kind)]),
            );
        }
        let (open, shut) = match half.way {
            TalkWay::Out => (keys::GATE_OUT, keys::GATE_OUT_NOT),
            TalkWay::In => (keys::GATE_IN, keys::GATE_IN_NOT),
        };
        let own = match half.why {
            HalfWhy::Itself => Some(keys::GATE_ITSELF),
            HalfWhy::Address => Some(keys::GATE_ADDRESS),
            HalfWhy::HostNetwork => Some(keys::GATE_HOST),
            HalfWhy::ItsNode => Some(keys::GATE_ITS_NODE),
            HalfWhy::Unread { .. } => Some(keys::GATE_UNREAD),
            HalfWhy::NoPolicy | HalfWhy::Rules => None,
        }
        .map(|key| self.catalog.text(key));
        match half.passes {
            TalkPass::All | TalkPass::Some => Gate {
                mark: Mark::Open,
                title: self.catalog.text(open),
                text: own.unwrap_or_else(|| self.opened_by(half)),
            },
            TalkPass::Nothing => Gate {
                mark: Mark::Shut,
                title: self.catalog.text(shut),
                text: self.closed_by(half),
            },
            TalkPass::Unknown => unsure(own.unwrap_or_else(|| self.catalog.text(keys::GATE_MAYBE))),
        }
    }

    /// The policies of `rules`, each once.
    fn policies_of<'r>(rules: impl Iterator<Item = &'r TalkRule>) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for rule in rules {
            let name = safe(&rule.policy.name);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    fn opened_by(&self, half: &TalkHalf) -> String {
        let passing = half
            .rules
            .iter()
            .filter(|rule| !rule.denies && rule.passes == Sure::Yes);
        let policies = Self::policies_of(passing);
        let ports = match half.passes {
            TalkPass::Some => self.some_of(&half.open, 0, MAX_PORTS),
            _ if self.port().is_none() => self.catalog.text(keys::ALL_PORTS),
            _ => String::new(),
        };
        if policies.is_empty() {
            return match half.passes {
                TalkPass::Some if !ports.is_empty() => ports,
                _ => self.catalog.text(match half.way {
                    TalkWay::Out => keys::GATE_OPEN_OUT,
                    TalkWay::In => keys::GATE_OPEN_IN,
                }),
            };
        }
        let policy = self.some_of(&policies, 0, 1);
        if ports.is_empty() {
            self.catalog
                .text_with(keys::GATE_BY, &[("policy", &policy)])
        } else {
            self.catalog.text_with(
                keys::GATE_BY_PORTS,
                &[("policy", &policy), ("ports", &ports)],
            )
        }
    }

    fn closed_by(&self, half: &TalkHalf) -> String {
        let refusing = half
            .rules
            .iter()
            .filter(|rule| rule.denies && rule.passes == Sure::Yes);
        let refusing = Self::policies_of(refusing);
        if refusing.is_empty() {
            self.catalog
                .text_count(keys::GATE_NO_RULE, number(half.policies.len()), &[])
        } else {
            let policy = self.some_of(&refusing, 0, 1);
            self.catalog
                .text_with(keys::GATE_REFUSED, &[("policy", &policy)])
        }
    }

    // ---- the rules

    /// The rules of one way between two ends. The nearest rule of a way that is closed shows
    /// what it asks for at once.
    fn section(&self, lines: &mut Vec<Line>, side: &Side<'_>, is_first: bool) {
        let half = side.half;
        let title = match half.way {
            TalkWay::In => keys::SECTION_IN,
            TalkWay::Out => keys::SECTION_OUT,
        };
        let title = self.catalog.text_with(title, &[("name", side.me)]);
        let note = if is_first { self.reading(half) } else { None };
        lines.push(Line::Section(title, note.unwrap_or_default()));
        let is_shut = is_first && half.passes == TalkPass::Nothing;
        self.rules(lines, side, |index, rule| {
            is_shut && index == 0 && rule.near
        });
        self.said(lines, half);
    }

    /// How the rules count together, when some let through.
    fn reading(&self, half: &TalkHalf) -> Option<String> {
        let opens = half.rules.iter().any(is_opening);
        let refuses = half.rules.iter().any(|rule| rule.denies);
        opens.then(|| {
            self.catalog.text(if refuses {
                keys::ONE_UNLESS_REFUSED
            } else {
                keys::ONE_IS_ENOUGH
            })
        })
    }

    fn rules(
        &self,
        lines: &mut Vec<Line>,
        side: &Side<'_>,
        opens_first: impl Fn(usize, &TalkRule) -> bool,
    ) {
        let way = match side.half.way {
            TalkWay::In => "in",
            TalkWay::Out => "out",
        };
        let mut before: Vec<&ObjectKey> = Vec::new();
        for (index, rule) in side.half.rules.iter().enumerate() {
            let nth = before.iter().filter(|key| **key == &rule.policy).count();
            before.push(&rule.policy);
            let policy = &rule.policy;
            let namespace = policy.namespace.as_deref().unwrap_or_default();
            // A policy of Cilium can have the name of a NetworkPolicy.
            let kind = if policy.kind == Kind::Resource(network_policies()) {
                "kubernetes"
            } else {
                "cilium"
            };
            let id = format!("{way}-{kind}-{namespace}/{}-{nth}", policy.name);
            let open = (!rule.checks.is_empty())
                .then(|| opens_first(index, rule) != self.ui.toggled.contains(&id));
            lines.push(Line::Rule(Box::new(Rule {
                id,
                icon: icon(rule, side.other.is_some()),
                who: self.who(rule),
                ports: self.rule_ports(rule),
                all_ports: rule.ports.is_empty(),
                fate: match side.other {
                    Some(_) => self.fate(rule, side),
                    None => self.now(rule),
                },
                policy_name: safe(&policy.name),
                policy: policy.clone(),
                open,
            })));
            if open == Some(true) {
                lines.push(Line::Checks(self.checks(rule, side)));
            }
        }
        if side.half.more_rules > 0 {
            let more = u64::from(side.half.more_rules);
            lines.push(Line::Text(self.catalog.text_count(
                keys::MORE_RULES,
                more,
                &[],
            )));
        }
    }

    /// The sentence of a way that has no rule to show, or that something else decides.
    fn said(&self, lines: &mut Vec<Line>, half: &TalkHalf) {
        let (mark, key) = match (&half.why, half.passes) {
            (HalfWhy::NoPolicy, TalkPass::All | TalkPass::Some) => (
                Mark::Open,
                match half.way {
                    TalkWay::In => keys::OPEN_IN,
                    TalkWay::Out => keys::OPEN_OUT,
                },
            ),
            // A part of the policies only was read, and none of those selects the Pods.
            (HalfWhy::NoPolicy, _) | (HalfWhy::Unread { .. }, _) => {
                (Mark::Unsure, keys::POLICIES_UNREAD)
            }
            (HalfWhy::Itself, _) => (Mark::Open, keys::OPEN_ITSELF),
            (HalfWhy::ItsNode, _) => (Mark::Open, keys::OPEN_ITS_NODE),
            (HalfWhy::HostNetwork, _) => (Mark::Unsure, keys::ON_NODE),
            (HalfWhy::Rules | HalfWhy::Address, _) => return,
        };
        lines.push(Line::Said(mark, self.catalog.text(key)));
    }

    /// Whom a rule is about.
    fn who(&self, rule: &TalkRule) -> Vec<Part> {
        let mut parts = Vec::new();
        if rule.denies {
            parts.push(part(self.catalog.text(keys::REFUSES), Tone::Strong));
        }
        let plain = |key: &str| vec![part(self.catalog.text(key), Tone::Plain)];
        let named = |key: &str, names: &[String]| self.fill(key, &[("names", Self::values(names))]);
        parts.extend(match &rule.peer {
            TalkPeer::Nobody => vec![
                part(self.catalog.text(keys::NOBODY), Tone::Strong),
                part(self.catalog.text(keys::NOBODY_TEXT), Tone::Plain),
            ],
            TalkPeer::Everybody => plain(keys::EVERYBODY),
            TalkPeer::Pods { labels, namespaces } => self.pods(labels, namespaces),
            TalkPeer::Block { cidr, except } => {
                let cidr = ("cidr", Self::values(std::slice::from_ref(cidr)));
                if except.is_empty() {
                    self.fill(keys::BLOCK, &[cidr])
                } else {
                    let except = ("except", Self::values(except));
                    self.fill(keys::BLOCK_EXCEPT, &[cidr, except])
                }
            }
            TalkPeer::Entities { names } => named(keys::ENTITIES, names),
            TalkPeer::Names { names } => named(keys::NAMES, names),
            TalkPeer::Services { names } => named(keys::SERVICES, names),
            TalkPeer::Elsewhere { text } => named(keys::ELSEWHERE, std::slice::from_ref(text)),
            TalkPeer::Unreadable => plain(keys::UNREADABLE),
        });
        if rule.filters {
            parts.push(part(self.catalog.text(keys::SOME_REQUESTS), Tone::Muted));
        }
        parts
    }

    fn pods(&self, labels: &[String], namespaces: &TalkNamespaces) -> Vec<Part> {
        let (some, all, namespace) = match namespaces {
            TalkNamespaces::Own { name } | TalkNamespaces::Named { name } => (
                keys::PODS_IN,
                keys::ALL_PODS_IN,
                vec![part(safe(name), Tone::Strong)],
            ),
            TalkNamespaces::Labels { labels } => (
                keys::PODS_IN_SOME,
                keys::ALL_PODS_IN_SOME,
                Self::values(labels),
            ),
            TalkNamespaces::All => (keys::PODS_ANYWHERE, keys::ALL_PODS, Vec::new()),
        };
        let key = if labels.is_empty() { all } else { some };
        self.fill(
            key,
            &[("labels", Self::values(labels)), ("namespace", namespace)],
        )
    }

    fn rule_ports(&self, rule: &TalkRule) -> String {
        if rule.peer == TalkPeer::Nobody {
            String::new()
        } else if rule.ports.is_empty() {
            self.catalog.text(keys::ALL_PORTS)
        } else {
            safe(&rule.ports.join(", "))
        }
    }

    /// What a rule does with the other end: lets it through, or what misses.
    fn fate(&self, rule: &TalkRule, side: &Side<'_>) -> Fate {
        let said = |key: &str, tone: FateTone| Fate {
            parts: vec![part(self.catalog.text(key), Tone::Plain)],
            tone,
        };
        match (rule.passes, rule.denies) {
            (Sure::Yes, false) => return said(keys::PASSES, FateTone::Said),
            (Sure::Yes, true) => {
                return Fate {
                    parts: vec![part(self.catalog.text(keys::REFUSED), Tone::Strong)],
                    tone: FateTone::Missing,
                };
            }
            (Sure::Unknown, _) => return said(keys::UNSURE, FateTone::Unsure),
            (Sure::No, _) => {}
        }
        if rule.peer == TalkPeer::Nobody {
            return Fate {
                parts: Vec::new(),
                tone: FateTone::Quiet,
            };
        }
        let missing: Vec<&TalkCheck> = rule
            .checks
            .iter()
            .filter(|check| check.passes == Sure::No)
            .collect();
        if let [check] = missing.as_slice()
            && rule.near
            && let Some(parts) = self.instead(check)
        {
            return Fate {
                parts,
                tone: FateTone::Missing,
            };
        }
        let mut reasons: Vec<String> = Vec::new();
        for check in missing {
            let reason = self.catalog.text(self.reason(check.what, side));
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        }
        if reasons.is_empty() {
            reasons.push(self.catalog.text(keys::SOMETHING_ELSE));
        }
        Fate {
            parts: vec![part(reasons.join(", "), Tone::Plain)],
            tone: FateTone::Quiet,
        }
    }

    /// "**tier=web** instead of front": the one thing a rule misses.
    fn instead(&self, check: &TalkCheck) -> Option<Vec<Part>> {
        if !matches!(
            check.what,
            CheckWhat::Label | CheckWhat::NamespaceLabel | CheckWhat::Namespace | CheckWhat::Port
        ) {
            return None;
        }
        let Some(found) = &check.found else {
            let wanted = vec![part(safe(&check.wanted), Tone::Strong)];
            return Some(self.fill(keys::WITHOUT, &[("wanted", wanted)]));
        };
        // Both are the same label: its value is enough the second time.
        let key = found.split_once('=').map(|(key, _)| key);
        let wanted = key
            .and_then(|key| check.wanted.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or(&check.wanted);
        Some(self.fill(
            keys::INSTEAD,
            &[
                ("found", vec![part(safe(found), Tone::Strong)]),
                ("wanted", vec![part(safe(wanted), Tone::Plain)]),
            ],
        ))
    }

    fn reason(&self, what: CheckWhat, side: &Side<'_>) -> &'static str {
        let is_pod = match &self.report.query {
            TalkQuery::Between { from, to, .. } => {
                let other = match side.half.way {
                    TalkWay::In => from,
                    TalkWay::Out => to,
                };
                matches!(other, Some(TalkEnd::Object { .. }))
            }
            TalkQuery::Around { .. } => false,
        };
        match what {
            CheckWhat::Namespace | CheckWhat::NamespaceLabel => keys::OTHER_NAMESPACE,
            CheckWhat::Label => keys::OTHER_LABELS,
            CheckWhat::Port => keys::OTHER_PORT,
            CheckWhat::Address if is_pod => keys::NOT_PODS,
            CheckWhat::Address => keys::OTHER_ADDRESS,
            CheckWhat::Pods if !is_pod => keys::NOT_ADDRESSES,
            CheckWhat::Pods | CheckWhat::Entity | CheckWhat::Name | CheckWhat::Service => {
                keys::SOMETHING_ELSE
            }
        }
    }

    /// What a rule asks for, line by line.
    fn checks(&self, rule: &TalkRule, side: &Side<'_>) -> Checks {
        let mut hints: Vec<String> = Vec::new();
        let rows = rule
            .checks
            .iter()
            .map(|check| {
                if let Some(hint) = &check.hint {
                    let text = self.hint(hint);
                    if !hints.contains(&text) {
                        hints.push(text);
                    }
                }
                self.check(check, side)
            })
            .collect();
        Checks {
            has: self
                .catalog
                .text_with(keys::HAS, &[("name", side.other.unwrap_or(side.me))]),
            rows,
            hints,
        }
    }

    fn check(&self, check: &TalkCheck, side: &Side<'_>) -> Check {
        let catalog = self.catalog;
        let what = match check.what {
            CheckWhat::Namespace => catalog.text(keys::WHAT_NAMESPACE),
            CheckWhat::NamespaceLabel => catalog.text(keys::WHAT_NAMESPACE_LABEL),
            CheckWhat::Label => catalog.text(keys::WHAT_LABEL),
            CheckWhat::Address => catalog.text(keys::WHAT_ADDRESS),
            CheckWhat::Pods => catalog.text(keys::WHAT_PODS),
            CheckWhat::Port => catalog.text_with(keys::WHAT_PORT, &[("name", side.target())]),
            CheckWhat::Entity => catalog.text(keys::WHAT_ENTITY),
            CheckWhat::Name => catalog.text(keys::WHAT_NAME),
            CheckWhat::Service => catalog.text(keys::WHAT_SERVICE),
        };
        let wanted = match check.what {
            CheckWhat::Pods => catalog.text(keys::A_POD),
            _ => safe(&check.wanted),
        };
        let (found, is_said) = match &check.found {
            // Only an address has something there, and it is in the title already.
            Some(_) if check.what == CheckWhat::Pods => (catalog.text(keys::OUTSIDE), true),
            Some(found) => (safe(found), false),
            None if check.what == CheckWhat::Pods => (catalog.text(keys::GATE_HOST), true),
            None if check.passes == Sure::Unknown => (catalog.text(keys::FOUND_UNKNOWN), true),
            None => (catalog.text(keys::FOUND_NOTHING), true),
        };
        Check {
            what,
            wanted,
            found,
            is_said,
            mark: check.passes.into(),
        }
    }

    fn hint(&self, hint: &CheckHint) -> String {
        let key = match hint {
            CheckHint::ServicePort { service, pod } => {
                return self.catalog.text_with(
                    keys::HINT_SERVICE_PORT,
                    &[("service", &service.to_string()), ("pod", &pod.to_string())],
                );
            }
            CheckHint::OwnNamespaceOnly => keys::HINT_OWN_NAMESPACE,
            CheckHint::BlockOfPods => keys::HINT_BLOCK_OF_PODS,
            CheckHint::NotDeclared => keys::HINT_NOT_DECLARED,
            CheckHint::NoSuchName => keys::HINT_NO_SUCH_NAME,
            CheckHint::HostNetwork => keys::HINT_HOST_NETWORK,
            CheckHint::BlockNotPods => keys::HINT_BLOCK_NOT_PODS,
            CheckHint::IgnoredLabel => keys::HINT_IGNORED_LABEL,
        };
        self.catalog.text(key)
    }

    // ---- around one end

    fn around(&self, answer: &TalkAround) -> Page {
        let name = self.name(&answer.who.end, None);
        let missing = self.missing(&answer.who, &name);
        let end = self.end(&answer.who, &name);
        let mut facts = vec![vec![part(end.about, Tone::Plain)]];
        let mut lines = Vec::new();
        let lede = match missing {
            Some(missing) => missing,
            None => {
                facts.extend(self.closed(answer));
                for (half, title) in [(&answer.into, keys::WHO_IN), (&answer.out, keys::WHERE_OUT)]
                {
                    let side = Side {
                        half,
                        me: &name,
                        other: None,
                    };
                    let policies: Vec<String> =
                        half.policies.iter().map(|key| safe(&key.name)).collect();
                    let policies = self.some_of(&policies, 0, MAX_NAMES);
                    lines.push(Line::Section(self.catalog.text(title), policies));
                    self.rules(&mut lines, &side, |_, _| false);
                    self.said(&mut lines, half);
                }
                self.dns(&mut lines, &answer.dns, &name);
                if !answer.who.host_network {
                    lines.push(Line::Said(Mark::Aside, self.catalog.text(keys::ALWAYS)));
                }
                self.around_lede(answer, &name)
            }
        };
        Page {
            lede,
            facts,
            gaps: self.gaps(&[&answer.into, &answer.out], &[&answer.who]),
            notices: Vec::new(),
            way: None,
            lines,
            limits: Vec::new(),
        }
    }

    /// "3 rules let others in to api, and 2 let it out".
    fn around_lede(&self, answer: &TalkAround, name: &str) -> String {
        let catalog = self.catalog;
        let name = [("name", name)];
        let into = match opening(&answer.into) {
            Opening::All => catalog.text_with(keys::AROUND_IN_ALL, &name),
            Opening::AllBut => catalog.text_with(keys::AROUND_IN_BUT, &name),
            Opening::Rules(count) => catalog.text_count(keys::AROUND_IN, count, &name),
            Opening::Nothing => catalog.text_with(keys::AROUND_IN_NOTHING, &name),
            Opening::Unknown => catalog.text_with(keys::AROUND_IN_UNKNOWN, &name),
        };
        let out = match opening(&answer.out) {
            Opening::All => catalog.text(keys::AROUND_OUT_ALL),
            Opening::AllBut => catalog.text(keys::AROUND_OUT_BUT),
            Opening::Rules(count) => {
                // "2" alone is about the rules the sentence starts with.
                let key = match opening(&answer.into) {
                    Opening::Rules(_) => keys::AROUND_OUT,
                    _ => keys::AROUND_OUT_RULES,
                };
                catalog.text_count(key, count, &[])
            }
            Opening::Nothing => catalog.text(keys::AROUND_OUT_NOTHING),
            Opening::Unknown => catalog.text(keys::AROUND_OUT_UNKNOWN),
        };
        catalog.text_with(keys::AROUND_BOTH, &[("into", &into), ("out", &out)])
    }

    /// What the rules leave closed beside what they open.
    fn closed(&self, answer: &TalkAround) -> Option<Vec<Part>> {
        let some = |half: &TalkHalf| matches!(opening(half), Opening::Rules(_));
        let key = match (some(&answer.into), some(&answer.out)) {
            (true, true) => keys::CLOSED_BOTH,
            (true, false) => keys::CLOSED_IN,
            (false, true) => keys::CLOSED_OUT,
            (false, false) => return None,
        };
        Some(vec![part(self.catalog.text(key), Tone::Plain)])
    }

    /// The Pods a rule is about now.
    fn now(&self, rule: &TalkRule) -> Fate {
        let said = |key: &str, tone: FateTone| Fate {
            parts: vec![part(self.catalog.text(key), Tone::Plain)],
            tone,
        };
        let has_labels = matches!(&rule.peer, TalkPeer::Pods { labels, .. } if !labels.is_empty());
        match &rule.now {
            None => Fate {
                parts: Vec::new(),
                tone: FateTone::Quiet,
            },
            Some(TalkNow::Outside) => said(keys::NOW_OUTSIDE, FateTone::Said),
            Some(TalkNow::Unknown) => said(keys::NOW_UNKNOWN, FateTone::Quiet),
            Some(TalkNow::Pods { pods: 0, .. }) if has_labels => {
                said(keys::NOW_NO_LABELS, FateTone::Unsure)
            }
            Some(TalkNow::Pods { pods: 0, .. }) => said(keys::NOW_NONE, FateTone::Unsure),
            Some(TalkNow::Pods { names, more, pods }) => {
                let first = names.first().map(|name| safe(name)).unwrap_or_default();
                let left = number(names.len().saturating_sub(1)) + u64::from(*more);
                let mut text = String::new();
                if left > 0 {
                    text.push(' ');
                    text.push_str(&self.catalog.text_count(rights_keys::OTHERS, left, &[]));
                }
                text.push_str(", ");
                text.push_str(&self.catalog.text_count(keys::PODS, u64::from(*pods), &[]));
                Fate {
                    parts: vec![part(first, Tone::Strong), part(text, Tone::Plain)],
                    tone: FateTone::Said,
                }
            }
        }
    }

    // ---- what to know

    fn dns(&self, lines: &mut Vec<Line>, dns: &TalkDns, name: &str) {
        let TalkDns::Closed { server } = dns else {
            return;
        };
        let server = match server {
            Some(server) => safe(server),
            None => self.catalog.text(keys::DNS_SERVER),
        };
        lines.push(Line::Notice(Notice {
            title: self.catalog.text_with(keys::DNS_TITLE, &[("name", name)]),
            text: self
                .catalog
                .text_with(keys::DNS_TEXT, &[("server", &server)]),
        }));
    }

    /// What could change the answer: the policies of another kind, what was not read, the
    /// policies Cilium did not take.
    fn gaps(&self, halves: &[&TalkHalf], sides: &[&TalkSide]) -> Vec<GapText> {
        let catalog = self.catalog;
        let said = |text: String| GapText {
            text,
            command: None,
        };
        let mut gaps = Vec::new();
        let mut others: Vec<&TalkOther> = Vec::new();
        for other in halves.iter().flat_map(|half| &half.others) {
            if !others.contains(&other) {
                others.push(other);
            }
        }
        gaps.extend(others.into_iter().map(|other| said(self.other(other))));
        for side in sides {
            if let (SideState::Unread { read }, TalkEnd::Object { key }) = (&side.state, &side.end)
            {
                gaps.extend(self.unread(kind_name(key.kind), key.namespace.as_deref(), read));
            }
        }
        for gap in &self.report.gaps {
            gaps.extend(self.unread(&gap.resource, gap.namespace.as_deref(), &gap.read));
        }
        if self.report.kinds_unknown {
            gaps.push(said(catalog.text(keys::GAP_KINDS)));
        }
        let mut invalid: Vec<String> = Vec::new();
        for key in halves.iter().flat_map(|half| &half.invalid) {
            let name = safe(&key.name);
            if !invalid.contains(&name) {
                invalid.push(name);
            }
        }
        if !invalid.is_empty() {
            let names = self.some_of(&invalid, 0, MAX_NAMES);
            gaps.push(said(
                catalog.text_with(keys::GAP_INVALID, &[("names", &names)]),
            ));
        }
        gaps
    }

    fn other(&self, other: &TalkOther) -> String {
        let catalog = self.catalog;
        let mut count = catalog.count(u64::from(other.count));
        let (kind, group) = (safe(&other.kind), safe(&other.group));
        let namespace = other.namespace.as_deref().map(safe);
        let key = match namespace {
            Some(_) => keys::GAP_OTHERS,
            None => keys::GAP_OTHERS_CLUSTER,
        };
        let namespace = namespace.unwrap_or_default();
        let values = [
            ("kind", kind.as_str()),
            ("group", &group),
            ("namespace", &namespace),
        ];
        if !other.more {
            return catalog.text_count(key, u64::from(other.count), &values);
        }
        // Only the first ones were counted.
        count.push('+');
        let [kind, group, namespace] = values;
        catalog.text_with(
            &format!("{key}.other"),
            &[("count", &count), kind, group, namespace],
        )
    }

    /// What was not read, with the command that checks the right that misses.
    fn unread(&self, resource: &str, namespace: Option<&str>, read: &ChainRead) -> Option<GapText> {
        let catalog = self.catalog;
        let resource = safe(resource);
        let (text, command) = match read {
            ChainRead::Loading | ChainRead::Unavailable { .. } => return None,
            // Its first objects only.
            ChainRead::Listed => (
                catalog.text_with(keys::GAP_CUT, &[("resource", &resource)]),
                None,
            ),
            ChainRead::Failed { code } => (
                catalog.text_with(
                    keys::GAP_FAILED,
                    &[("resource", &resource), ("code", code.as_str())],
                ),
                None,
            ),
            ChainRead::Forbidden { verb, resource } => {
                let mut values = vec![("verb", verb.as_str()), ("resource", resource.as_str())];
                match namespace.map(safe) {
                    Some(namespace) => {
                        values.push(("namespace", &namespace));
                        (
                            catalog.text_with(keys::GAP_FORBIDDEN, &values),
                            Some(
                                catalog.text_with(kind_keys::FORBIDDEN_COMMAND_NAMESPACE, &values),
                            ),
                        )
                    }
                    None => (
                        catalog.text_with(keys::GAP_FORBIDDEN_CLUSTER, &values),
                        Some(catalog.text_with(kind_keys::FORBIDDEN_COMMAND, &values)),
                    ),
                }
            }
        };
        let command = command.map(|command| with_context(command, self.context));
        Some(GapText { text, command })
    }

    /// The network plugin of the cluster does not apply the rules: they close nothing.
    fn not_applied(&self) -> Vec<Notice> {
        let plugin = self.report.enforcer.as_ref();
        plugin
            .filter(|plugin| plugin.enforces == Sure::No)
            .map(|plugin| Notice {
                title: self.catalog.text(keys::NOT_ENFORCED),
                text: self
                    .catalog
                    .text_with(keys::NOT_ENFORCED_TEXT, &[("name", &safe(&plugin.name))]),
            })
            .into_iter()
            .collect()
    }

    fn limits(&self) -> Vec<String> {
        let catalog = self.catalog;
        let counted = if self.report.cilium {
            keys::LIMIT_CILIUM
        } else {
            keys::LIMIT_KUBERNETES
        };
        let applied = match &self.report.enforcer {
            Some(plugin) => {
                let name = safe(&plugin.name);
                let key = match plugin.enforces {
                    Sure::Yes => Some(keys::APPLIED),
                    Sure::Unknown => Some(keys::APPLIED_MAYBE),
                    // The page says it above the rules.
                    Sure::No => None,
                };
                key.map(|key| catalog.text_with(key, &[("name", &name)]))
            }
            None => Some(catalog.text(keys::APPLIED_UNSEEN)),
        };
        [catalog.text(keys::LIMIT_READS), catalog.text(counted)]
            .into_iter()
            .chain(applied)
            .collect()
    }
}

/// A rule that lets somebody through.
fn is_opening(rule: &TalkRule) -> bool {
    !rule.denies && rule.peer != TalkPeer::Nobody
}

/// What a way of one end lets through, whoever is at the other end.
enum Opening {
    All,
    /// All but what a rule refuses.
    AllBut,
    /// What so many rules open.
    Rules(u64),
    Nothing,
    Unknown,
}

fn opening(half: &TalkHalf) -> Opening {
    match half.passes {
        TalkPass::All => Opening::All,
        TalkPass::Nothing => Opening::Nothing,
        TalkPass::Unknown => Opening::Unknown,
        TalkPass::Some => {
            let mut rules = half.rules.iter().filter(|rule| is_opening(rule));
            let count = number(rules.clone().count()) + u64::from(half.more_rules);
            let refuses = half.rules.iter().any(|rule| rule.denies);
            let is_open = count == 0
                || rules.any(|rule| rule.peer == TalkPeer::Everybody && rule.ports.is_empty());
            if refuses && is_open {
                Opening::AllBut
            } else {
                Opening::Rules(count)
            }
        }
    }
}

fn icon(rule: &TalkRule, is_judged: bool) -> Icon {
    if is_judged {
        return Icon::Mark(match (rule.denies, rule.passes) {
            (true, Sure::Yes) => Mark::Shut,
            (true, Sure::No) => Mark::Aside,
            (_, passes) => passes.into(),
        });
    }
    if rule.denies {
        return Icon::Mark(Mark::Shut);
    }
    match &rule.peer {
        TalkPeer::Nobody => Icon::Mark(Mark::Shut),
        TalkPeer::Unreadable => Icon::Mark(Mark::Unsure),
        TalkPeer::Pods { labels, .. } if labels.is_empty() => Icon::Namespaces,
        TalkPeer::Pods { .. } => Icon::Pods,
        TalkPeer::Services { .. } => Icon::Services,
        TalkPeer::Everybody
        | TalkPeer::Block { .. }
        | TalkPeer::Entities { .. }
        | TalkPeer::Names { .. }
        | TalkPeer::Elsewhere { .. } => Icon::World,
    }
}
