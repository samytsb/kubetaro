//! The adapter of an object that is being deleted ([`kd_api::deletion`]): the "Pourquoi ?" of
//! any kind, for as long as it is there. Rules B1 to B9 of `docs/behaviour.md`.
//!
//! What keeps it is drawn first: the Pods that use a claim, the objects a Namespace still
//! holds, the API that does not answer, the Node of a Pod, the controller that does not run;
//! then the finalizers they keep, then the object. Amber waits, red is broken. The Namespace's
//! own `kubernetes` is no step: it says no more than the Namespace. Nothing is a cause before
//! the object is said to be stuck ([`Deletion::stuck`]).

use kd_api::deletion::{
    ApiServiceHop, Block as Kept, BlockGravity, BlockKind as Keeps, ControllerHop, ControllerSeen,
    Deletion, DeletionState, FinalizerHop, KnownFinalizer, LeftHop, LeftIn, LeftObject, NodeHop,
    PodUse, STUCK_AFTER_MS, Said as ClusterSaid,
};
use kd_catalog::deletion::{keys as words, waits_key};
use kd_catalog::reach::keys as reach_keys;

use super::reach::{Said, empty_chain, link, say, say_count, unread_note};
use super::*;

/// The ids of the steps that stand alone; those of siblings come from their names.
const START_ID: u32 = 0;
const CAUSE_ID: u32 = 1;
const NAMED_ID: u32 = 100;

/// Kubernetes' word for an object that is being deleted.
const TERMINATING: &str = "Terminating";

/// The kinds that are in no namespace among those read here.
const CLUSTER_RESOURCES: [&str; 5] = [
    "nodes",
    "namespaces",
    "persistentvolumes",
    "apiservices.apiregistration.k8s.io",
    "customresourcedefinitions.apiextensions.k8s.io",
];

/// What the adapter reads.
#[derive(Debug, Clone, Copy)]
pub struct DeletionInput<'a> {
    /// The object.
    pub key: &'a ObjectKey,
    /// Where the reading stands.
    pub state: &'a DeletionState,
}

/// The "Why?" of an object that is being deleted. `expanded` says whether the folded objects
/// are unfolded, `others_open` whether "Autres pistes" is.
pub fn deletion_chain(
    catalog: &Catalog,
    input: DeletionInput<'_>,
    expanded: bool,
    others_open: bool,
    context: Option<&str>,
    now: UnixMillis,
) -> WhyState {
    let name = safe(&input.key.name);
    let heading = segments(catalog, words::HEADING, &[("name", &name)], &["name"]);
    match input.state {
        DeletionState::Reading => WhyState::Waiting {
            heading,
            line: catalog.text(words::READING),
        },
        DeletionState::Gone => WhyState::Empty(catalog.text(reach_keys::GONE)),
        DeletionState::Unread { read } => {
            let mut whole = empty_chain(input.key, heading);
            let namespace = input.key.namespace.as_deref();
            whole
                .notes
                .extend(unread_note(catalog, &step_of(read, &name), read, namespace));
            whole.reveal_key = reveal_key_of(&[&input.key.name, "unread"]);
            whole.copy = summary_copy(catalog, &whole, &[], &[], context);
            WhyState::Shown(Box::new(whole))
        }
        DeletionState::Read { deletion } => {
            let drawn = Drawn {
                catalog,
                deletion,
                now,
            };
            WhyState::Shown(Box::new(drawn.chain(expanded, others_open, context)))
        }
    }
}

/// What a note calls a step that was not read: what was asked for, else the object.
fn step_of(read: &ChainRead, name: &str) -> String {
    match read {
        ChainRead::Forbidden { resource, .. } | ChainRead::Unavailable { resource } => {
            safe(resource)
        }
        _ => name.to_string(),
    }
}

/// A sentence and its values.
type Sentence = (&'static str, u32, Vec<(&'static str, String)>);

/// The deletion being drawn.
struct Drawn<'a> {
    catalog: &'a Catalog,
    deletion: &'a Deletion,
    now: UnixMillis,
}

impl Drawn<'_> {
    fn chain(&self, expanded: bool, others_open: bool, context: Option<&str>) -> WhyChain {
        let catalog = self.catalog;
        let deletion = self.deletion;
        // Before the object is said to be stuck, what it waits for is no cause.
        let main = deletion.blocks.first();
        let cause = main.filter(|_| deletion.stuck);
        let blocks = self.blocks(main);
        let edge = |upper, lower| self.edge(main, upper, lower);
        let every = all_lines(&blocks, edge);
        let root = every.iter().find_map(|line| match line {
            WhyLine::Node(node) if node.place == Place::Cause => Some(node.as_ref().clone()),
            _ => None,
        });
        let mut whole = empty_chain(&deletion.object, self.headline(cause));
        whole.header.gravity = deletion
            .stuck
            .then(|| match cause.map(|found| found.gravity) {
                Some(BlockGravity::Broken) => Gravity::Critical,
                _ => Gravity::Attention,
            });
        whole.header.since = Some(since_text(catalog, deletion.requested_at, self.now));
        whole.header.probable = cause.is_some_and(|found| !found.certain);
        whole.header.cause = root.as_ref().map(cause_text);
        whole.header.rows = self.times();
        whole.lines = adapter_lines(&blocks, expanded, edge);
        whole.others = self.others(main, others_open);
        whole.live = Some(Live {
            text: catalog.text_with(
                reach_keys::READ_AT,
                &[("time", &catalog.date_time(deletion.read_at, self.now))],
            ),
            on: false,
        });
        whole.outcome = (!deletion.stuck).then(|| catalog.text(words::RECENT));
        whole.notes = self.notes(cause);
        whole.facts = self.left_facts();
        // Each step is an object of the cluster: Enter opens the one it is on.
        whole.nodes_open = true;
        whole.open = root.as_ref().and_then(|node| {
            let target = node.object.clone()?;
            let label = display_safe(&catalog.open_kind(&node.kind)).into_owned();
            Some(OpenAction { label, target })
        });
        let title: String = (whole.header.headline.iter())
            .map(|segment| segment.text.as_str())
            .collect();
        whole.reveal_key = reveal_key_of(&[
            &deletion.object.name,
            &root.as_ref().map(cause_text).unwrap_or_default(),
            &title,
        ]);
        whole.copy = summary_copy(catalog, &whole, &every, &[], context);
        whole
    }

    // ---------------------------------------------------------------- the words

    fn headline(&self, cause: Option<&Kept>) -> Vec<TextSegment> {
        let name = safe(&self.deletion.object.name);
        let Some(found) = cause else {
            let key = if self.deletion.stuck {
                words::TITLE_NOTHING
            } else {
                words::TITLE_RECENT
            };
            return segments(self.catalog, key, &[("name", &name)], &["name"]);
        };
        let (text, names) = self.sentence(found);
        mono_segments(&text, &names)
    }

    /// The sentence of what keeps the object, and the names in it.
    fn sentence(&self, found: &Kept) -> (String, Vec<String>) {
        let (key, count, values) = self.words_of(found);
        let pairs: Vec<(&str, &str)> = values
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let text = match count {
            0 => self.catalog.text_with(key, &pairs),
            count => self.catalog.text_count(key, u64::from(count), &pairs),
        };
        (text, values.into_iter().map(|(_, value)| value).collect())
    }

    /// The key of the sentence, its count (0: it has none) and its values.
    fn words_of(&self, found: &Kept) -> Sentence {
        let name = ("name", safe(&self.deletion.object.name));
        match &found.what {
            Keeps::PodsUseClaim { pods, more } => {
                let pod = pods.first().map(|pod| safe(&pod.key.name));
                let values = vec![("pod", pod.unwrap_or_default()), name];
                (words::TITLE_PODS, total(pods.len(), *more), values)
            }
            Keeps::ClaimBound { claim } => {
                let claim = claim.as_ref().map(|claim| safe(&qualified_key(claim)));
                let claim = ("claim", claim.unwrap_or_else(|| "—".to_string()));
                (words::TITLE_BOUND, 0, vec![claim, name])
            }
            Keeps::ObjectsLeft { left } => {
                let Some(count) = left.total.filter(|count| *count > 0) else {
                    return (words::TITLE_LEFT_SOME, 0, vec![name]);
                };
                let key = match left.inside {
                    LeftIn::Namespace => words::TITLE_LEFT_NAMESPACE,
                    LeftIn::Definition => words::TITLE_LEFT_DEFINITION,
                    LeftIn::Owner => words::TITLE_LEFT_OWNER,
                };
                (key, count, vec![name])
            }
            Keeps::ApiServiceDown { service } => {
                let key = if found.certain {
                    words::TITLE_API
                } else {
                    words::TITLE_API_LEAD
                };
                (key, 0, vec![("api", safe(&service.group_version)), name])
            }
            Keeps::DeletionFailed { said } => {
                let reason = if said.reason.is_empty() {
                    &said.source
                } else {
                    &said.reason
                };
                (words::TITLE_FAILED, 0, vec![name, ("reason", safe(reason))])
            }
            Keeps::NodeDown { node } => {
                let key = if node.exists {
                    words::TITLE_NODE
                } else {
                    words::TITLE_NODE_GONE
                };
                (key, 0, vec![("node", safe(&node.key.name)), name])
            }
            Keeps::StillRunning { node, .. } => {
                let node = ("node", safe(&node.name));
                (words::TITLE_RUNNING, 0, vec![node, name])
            }
            Keeps::ControllerDown { controller } => {
                let key = match controller.seen {
                    ControllerSeen::NotFound { .. } => words::TITLE_CONTROLLER_MISSING,
                    _ => words::TITLE_CONTROLLER,
                };
                let controller = ("controller", safe(&controller.name));
                (key, 0, vec![controller, name])
            }
            Keeps::Finalizer => {
                let one = self.finalizers_of(found).next();
                let finalizer = one.map(|hop| safe(&hop.name)).unwrap_or_default();
                let silent = (self.deletion.blocks.iter())
                    .filter(|block| block.what == Keeps::Finalizer)
                    .count();
                let values = vec![("finalizer", finalizer), name];
                (words::TITLE_FINALIZER, total(silent, 0), values)
            }
        }
    }

    /// "Suppression demandée il y a 2d14h", and the time a Pod had to stop.
    fn times(&self) -> Vec<(String, String)> {
        let catalog = self.catalog;
        let ago = |at: UnixMillis| human_duration(self.now.saturating_sub(at).max(0));
        let mut rows = vec![(
            catalog.text(words::REQUESTED),
            catalog.text_with(
                words::AGO,
                &[("duration", &ago(self.deletion.requested_at))],
            ),
        )];
        if self.deletion.grace_seconds > 0 {
            let grace = human_duration(i64::from(self.deletion.grace_seconds) * 1_000);
            let value = if self.now >= self.deletion.due_at {
                let values = [("grace", &*grace), ("duration", &ago(self.deletion.due_at))];
                catalog.text_with(words::GRACE_OVER, &values)
            } else {
                grace
            };
            rows.push((catalog.text(words::GRACE), value));
        }
        rows
    }

    /// The other things that keep it, "Autres pistes (n)". A finalizer that is a step already
    /// is not said twice.
    fn others(&self, main: Option<&Kept>, open: bool) -> Option<OtherLeads> {
        let drawn = main.is_some_and(|found| self.draws_finalizers(found));
        let rows: Vec<OtherRow> = (self.deletion.blocks.iter())
            .enumerate()
            .skip(1)
            .filter(|(_, found)| !(drawn && found.what == Keeps::Finalizer))
            .map(|(index, found)| OtherRow {
                id: u32::try_from(index).unwrap_or(u32::MAX),
                severity: match found.gravity {
                    BlockGravity::Broken if found.certain => "crit",
                    _ => "warn",
                },
                sentence: self.sentence(found).0,
                who: (self.nodes_of(found).0.first())
                    .map(|node| (node.kind.clone(), node.name.clone())),
                probable: (!found.certain).then(|| self.catalog.text(keys::CHAIN_PROBABLE_LEAD)),
            })
            .collect();
        let summary = rows.first()?.who.as_ref();
        Some(OtherLeads {
            label: self.catalog.other_leads(rows.len()),
            summary: summary
                .map(|(kind, name)| format!("{kind} {name}"))
                .unwrap_or_default(),
            open,
            rows,
        })
    }

    /// What the cluster says of its last try, when it is not the cause, then the steps that
    /// were not read.
    fn notes(&self, cause: Option<&Kept>) -> Vec<WhyNote> {
        let deletion = self.deletion;
        let told = |said: &ClusterSaid| {
            cause.is_some_and(
                |found| matches!(&found.what, Keeps::DeletionFailed { said: main } if main == said),
            )
        };
        let said = deletion.said.as_ref().filter(|said| !told(said));
        let said = said.map(|said| {
            let values = [
                ("source", safe(&said.source)),
                ("reason", safe(&said.reason)),
                ("message", safe(&said.message)),
            ];
            let values: Vec<(&str, &str)> = values
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            WhyNote::from(say(self.catalog, words::SAID, &values))
        });
        let namespace = match deletion.kind_name.as_str() {
            "Namespace" => Some(deletion.object.name.as_str()),
            _ => deletion.object.namespace.as_deref(),
        };
        let unread = deletion.unread.iter().filter_map(|read| {
            let of_cluster = matches!(read, ChainRead::Forbidden { resource, .. }
                if CLUSTER_RESOURCES.contains(&resource.as_str()));
            unread_note(
                self.catalog,
                &step_of(read, &safe(&deletion.object.name)),
                read,
                namespace.filter(|_| !of_cluster),
            )
        });
        said.into_iter().chain(unread).collect()
    }

    /// "Ce qui reste": how many objects of each kind a Namespace still holds.
    fn left_facts(&self) -> Option<Facts> {
        let left = self
            .deletion
            .blocks
            .iter()
            .find_map(|found| match &found.what {
                Keeps::ObjectsLeft { left } if left.inside == LeftIn::Namespace => Some(left),
                _ => None,
            })?;
        let rows: Vec<(String, String, bool)> = (left.kinds.iter())
            .map(|kind| {
                let name = kind.kind_name.as_deref().unwrap_or(&kind.resource);
                let count = match kind.count {
                    Some(count) => self.catalog.count(u64::from(count)),
                    None => self.catalog.text(words::LEFT_UNCOUNTED),
                };
                (safe(name), count, false)
            })
            .collect();
        (!rows.is_empty()).then(|| Facts {
            title: self.catalog.text(words::LEFT_TITLE),
            rows,
        })
    }

    // ---------------------------------------------------------------- the steps

    /// The finalizers `found` keeps in place, but the Namespace's own.
    fn finalizers_of<'d>(&'d self, found: &'d Kept) -> impl Iterator<Item = &'d FinalizerHop> {
        (found.finalizers.iter())
            .filter_map(|index| self.deletion.finalizers.get(*index))
            .filter(|hop| hop.known != Some(KnownFinalizer::NamespaceContent))
    }

    /// Whether the finalizers are a step of the way of `found`.
    fn draws_finalizers(&self, found: &Kept) -> bool {
        self.finalizers_of(found).next().is_some()
    }

    /// The steps from what keeps the object to the object.
    fn blocks(&self, main: Option<&Kept>) -> Vec<Block> {
        let mut blocks = Vec::new();
        if let Some(found) = main {
            let more = |count| self.catalog.text_count(words::MORE_LEFT, count, &[]);
            if found.what != Keeps::Finalizer {
                let (mut nodes, hidden) = self.nodes_of(found);
                self.blame(&mut nodes, found);
                blocks.extend(sibling_blocks(BlockKind::Keeper, nodes, 0, hidden, more));
            }
            if self.draws_finalizers(found) {
                let more = |count| self.catalog.text_count(words::MORE_FINALIZERS, count, &[]);
                let mut nodes = self.finalizer_nodes(found);
                if found.what == Keeps::Finalizer {
                    self.blame(&mut nodes, found);
                }
                let hidden = self.deletion.more_finalizers;
                blocks.extend(sibling_blocks(BlockKind::Finalizer, nodes, 0, hidden, more));
            }
        }
        blocks.push(Block::Node(BlockKind::Leaving, Box::new(self.start(main))));
        blocks
    }

    /// Makes the first of `nodes` the cause, once the object is stuck: all of them as bad as
    /// what keeps it.
    fn blame(&self, nodes: &mut [WhyNode], found: &Kept) {
        if !self.deletion.stuck {
            return;
        }
        let tone = match found.gravity {
            BlockGravity::Broken => Tone::Critical,
            BlockGravity::Waits => Tone::Warning,
        };
        for node in nodes.iter_mut() {
            node.tone = tone;
            for part in &mut node.state_parts {
                part.tone = tone;
            }
        }
        if let Some(node) = nodes.first_mut() {
            mark_cause(self.catalog, node, None);
            if !found.certain
                && let Some(tag) = node.tags.first_mut()
            {
                *tag = WhyTag {
                    class: "prob",
                    text: self.catalog.text(why_keys::PROBABLE_CAUSE),
                };
            }
        }
    }

    /// The name of the edge between two steps, the lower one pointing at the upper one.
    fn edge(
        &self,
        main: Option<&Kept>,
        upper: BlockKind,
        lower: BlockKind,
    ) -> Option<(String, bool)> {
        let key = match (upper, lower) {
            (BlockKind::Finalizer, BlockKind::Leaving) => words::EDGE_HELD,
            (BlockKind::Keeper, BlockKind::Finalizer | BlockKind::Leaving) => {
                let by_a_finalizer = lower == BlockKind::Finalizer;
                match &main?.what {
                    Keeps::PodsUseClaim { .. } => words::EDGE_USED,
                    Keeps::ClaimBound { .. } if by_a_finalizer => words::EDGE_WAITS,
                    Keeps::ClaimBound { .. } => words::EDGE_BOUND,
                    Keeps::ObjectsLeft { left } if left.inside == LeftIn::Namespace => {
                        words::EDGE_CONTAINS
                    }
                    Keeps::ObjectsLeft { .. } | Keeps::Finalizer => words::EDGE_WAITS,
                    Keeps::ApiServiceDown { .. } => words::EDGE_ANSWER,
                    Keeps::DeletionFailed { .. } => words::EDGE_SAYS,
                    Keeps::NodeDown { .. } | Keeps::StillRunning { .. } => words::EDGE_RUNS,
                    Keeps::ControllerDown { .. } => words::EDGE_REMOVED,
                }
            }
            _ => return None,
        };
        Some((self.catalog.text(key), true))
    }

    /// What keeps the object, as nodes, and how many more there are.
    fn nodes_of(&self, found: &Kept) -> (Vec<WhyNode>, u32) {
        let one = |node: WhyNode| (vec![node], 0);
        match &found.what {
            Keeps::PodsUseClaim { pods, more } => {
                let mut nodes: Vec<WhyNode> = pods.iter().map(|pod| self.pod(pod)).collect();
                unique_ids(&mut nodes, &[START_ID, CAUSE_ID]);
                (nodes, *more)
            }
            Keeps::ClaimBound { claim } => one(self.claim(claim.as_ref())),
            Keeps::ObjectsLeft { left } => self.left(left),
            Keeps::ApiServiceDown { service } => one(self.api_service(service)),
            Keeps::DeletionFailed { said } => {
                let name = if said.reason.is_empty() {
                    "—".to_string()
                } else {
                    safe(&said.reason)
                };
                let mut node = link(CAUSE_ID, &safe(&said.source), name, Tone::Neutral)
                    .with_sentence(say(self.catalog, words::SAID_LAST, &[]));
                node.icon = NodeIcon::Condition;
                one(self.with_said(node, said))
            }
            Keeps::NodeDown { node } => one(self.node_down(node)),
            Keeps::StillRunning { node, containers } => {
                let names: Vec<String> = containers.iter().map(|name| safe(name)).collect();
                let said = match total(names.len(), 0) {
                    0 => say(self.catalog, words::RUNNING_NONE, &[]),
                    count => {
                        let values = [("containers", &*names.join(", "))];
                        say_count(self.catalog, words::RUNNING, count, &values)
                    }
                };
                let mut drawn = link(CAUSE_ID, "Node", safe(&node.name), Tone::Neutral);
                drawn.object = Some(node.clone());
                one(drawn.with_sentence(said))
            }
            Keeps::ControllerDown { controller } => one(self.controller(controller, found)),
            Keeps::Finalizer => (self.finalizer_nodes(found), 0),
        }
    }

    fn with_said(&self, node: WhyNode, said: &ClusterSaid) -> WhyNode {
        let mut head = vec![safe(&said.reason)];
        head.extend(said.at.map(|at| self.catalog.date_time(at, self.now)));
        head.retain(|part| !part.is_empty());
        node.with_raw(&head.join(" · "), safe(&said.message))
    }

    fn pod(&self, pod: &PodUse) -> WhyNode {
        let name = safe(&qualified_key(&pod.key));
        let key = if pod.ended {
            words::POD_ENDED
        } else {
            words::POD_HOLDS
        };
        let id = stable_id(NAMED_ID, &["Pod", &name]);
        let mut node = link(id, "Pod", name, Tone::Neutral)
            .with_state(vec![part(safe(&pod.status), Tone::Neutral)])
            .with_sentence(say(self.catalog, key, &[]));
        node.object = Some(pod.key.clone());
        node
    }

    fn claim(&self, claim: Option<&ObjectKey>) -> WhyNode {
        let name = claim.map_or_else(|| "—".to_string(), |claim| safe(&qualified_key(claim)));
        let mut node = link(CAUSE_ID, "PersistentVolumeClaim", name, Tone::Neutral)
            .with_sentence(say(self.catalog, words::CLAIM_HOLDS, &[]));
        node.object = claim.cloned();
        node
    }

    /// The objects that remain: those the app could name, else their first kind and how many.
    fn left(&self, left: &LeftHop) -> (Vec<WhyNode>, u32) {
        let mut nodes: Vec<WhyNode> = (left.objects.iter())
            .map(|object| self.left_object(object))
            .collect();
        unique_ids(&mut nodes, &[START_ID, CAUSE_ID]);
        let named = total(nodes.len(), 0);
        if !nodes.is_empty() {
            return (nodes, left.total.unwrap_or(named).saturating_sub(named));
        }
        let unnamed = left.kinds.iter().take(SHOWN_SIBLINGS).map(|kind| {
            let id = stable_id(NAMED_ID, &["left", &kind.resource]);
            let word = kind.kind_name.as_deref().unwrap_or(&kind.resource);
            let count = match kind.count {
                Some(count) => self.catalog.count(u64::from(count)),
                None => "—".to_string(),
            };
            let mut node = link(id, &safe(word), count, Tone::Neutral).with_sentence(say(
                self.catalog,
                words::LEFT_UNNAMED,
                &[],
            ));
            node.absent = true;
            node
        });
        let mut nodes: Vec<WhyNode> = unnamed.collect();
        unique_ids(&mut nodes, &[START_ID, CAUSE_ID]);
        if nodes.is_empty() {
            let name = "—".to_string();
            let node = link(CAUSE_ID, &self.deletion.kind_name, name, Tone::Neutral);
            nodes.push(node.with_sentence(say(self.catalog, words::LEFT_UNNAMED, &[])));
        }
        (nodes, 0)
    }

    fn left_object(&self, object: &LeftObject) -> WhyNode {
        let name = safe(&qualified_key(&object.key));
        let late = |due_at: UnixMillis| {
            let late = self.now.saturating_sub(due_at);
            (late >= STUCK_AFTER_MS).then(|| human_duration(late))
        };
        let said = match (object.due_at, object.finalizers.as_slice()) {
            (None, _) => say(self.catalog, words::LEFT_UNASKED, &[]),
            (Some(_), names @ [_, ..]) => {
                let names: Vec<String> = names.iter().map(|name| safe(name)).collect();
                let values = [("finalizers", &*names.join(", "))];
                say(self.catalog, words::LEFT_HELD, &values)
            }
            (Some(due_at), []) => match late(due_at) {
                Some(late) => say(self.catalog, words::LEFT_LATE, &[("duration", &late)]),
                None => say(self.catalog, words::LEFT_GOING, &[]),
            },
        };
        let kind = safe(&object.kind_name);
        let id = stable_id(NAMED_ID, &[&kind, &name]);
        let mut node = link(id, &kind, name, Tone::Neutral).with_sentence(said);
        if object.due_at.is_some() {
            node = node.with_state(vec![part(TERMINATING, Tone::Neutral)]);
        }
        node.object = Some(object.key.clone());
        node
    }

    fn api_service(&self, hop: &ApiServiceHop) -> WhyNode {
        let name = safe(&hop.key.name);
        let mut node = link(CAUSE_ID, "APIService", name, Tone::Neutral);
        node.object = hop.exists.then(|| hop.key.clone());
        if !hop.exists && hop.read == ChainRead::Listed {
            node.absent = true;
            return node.with_sentence(say(self.catalog, words::API_GONE, &[]));
        }
        let said = match (&hop.said, &hop.service) {
            (None, _) if hop.read == ChainRead::Listed => {
                Some(say(self.catalog, words::API_BACK, &[]))
            }
            (_, Some(service)) => {
                let service = safe(&qualified_key(service));
                Some(say(
                    self.catalog,
                    words::API_SERVED,
                    &[("service", &service)],
                ))
            }
            _ => None,
        };
        if let Some(said) = said {
            node = node.with_sentence(said);
        }
        match &hop.said {
            Some(said) => {
                let node = node.with_state(vec![part("Available: False", Tone::Neutral)]);
                self.with_said(node, said)
            }
            None => node,
        }
    }

    fn node_down(&self, hop: &NodeHop) -> WhyNode {
        let key = if hop.exists {
            words::NODE_SAYS
        } else {
            words::NODE_GONE
        };
        let state = if hop.exists {
            "NotReady".to_string()
        } else {
            self.catalog.text(words::NOT_FOUND)
        };
        let mut node = link(CAUSE_ID, "Node", safe(&hop.key.name), Tone::Neutral)
            .with_state(vec![part(state, Tone::Neutral)])
            .with_sentence(say(self.catalog, key, &[]));
        node.absent = !hop.exists;
        node.object = hop.exists.then(|| hop.key.clone());
        match &hop.said {
            Some(said) => self.with_said(node, said),
            None => node,
        }
    }

    fn controller(&self, controller: &ControllerHop, found: &Kept) -> WhyNode {
        let count = total(self.finalizers_of(found).count(), 0).max(1);
        let said = say_count(self.catalog, words::CONTROLLER_REMOVES, count, &[]);
        let (name, state, object) = match &controller.seen {
            ControllerSeen::Pods { pod, status, .. } => {
                (safe(&qualified_key(pod)), safe(status), Some(pod.clone()))
            }
            _ => (
                safe(&controller.name),
                self.catalog.text(words::NOT_FOUND),
                None,
            ),
        };
        let mut node = link(CAUSE_ID, "Pod", name, Tone::Neutral)
            .with_state(vec![part(state, Tone::Neutral)])
            .with_sentence(said);
        node.absent = object.is_none();
        node.object = object;
        node
    }

    /// The finalizers of the object, those `found` keeps first.
    fn finalizer_nodes(&self, found: &Kept) -> Vec<WhyNode> {
        let held = |hop: &FinalizerHop| self.finalizers_of(found).any(|other| other == hop);
        let all = (self.deletion.finalizers.iter())
            .filter(|hop| hop.known != Some(KnownFinalizer::NamespaceContent));
        let (first, rest): (Vec<_>, Vec<_>) = all.partition(|hop| held(hop));
        let tone = if self.deletion.stuck {
            Tone::Warning
        } else {
            Tone::Neutral
        };
        let mut nodes: Vec<WhyNode> = (first.into_iter().chain(rest))
            .map(|hop| {
                let key = hop.known.map_or(words::UNKNOWN, waits_key);
                let name = safe(&hop.name);
                let id = stable_id(NAMED_ID, &["finalizer", &name]);
                let kind = self.catalog.text(words::FINALIZER);
                let mut node =
                    link(id, &kind, name, tone).with_sentence(say(self.catalog, key, &[]));
                node.icon = NodeIcon::Finalizer;
                node
            })
            .collect();
        unique_ids(&mut nodes, &[START_ID, CAUSE_ID]);
        nodes
    }

    /// The object itself, and when it goes.
    fn start(&self, main: Option<&Kept>) -> WhyNode {
        let deletion = self.deletion;
        let kept = total(
            (deletion.finalizers.iter())
                .filter(|hop| hop.known != Some(KnownFinalizer::NamespaceContent))
                .count(),
            deletion.more_finalizers,
        );
        let plain = |key: &str| Some(say(self.catalog, key, &[]));
        let once_removed = || match kept {
            0 => None,
            count => Some(say_count(self.catalog, words::THEN_FINALIZERS, count, &[])),
        };
        let said: Option<Said> = match main.map(|found| &found.what) {
            Some(Keeps::PodsUseClaim { .. }) => plain(words::THEN_CLAIM),
            Some(Keeps::ApiServiceDown { .. }) => plain(words::THEN_EMPTY),
            Some(Keeps::ObjectsLeft { left }) if left.inside == LeftIn::Namespace => {
                plain(words::THEN_EMPTY)
            }
            Some(Keeps::ObjectsLeft { .. }) => plain(words::THEN_OBJECTS),
            Some(Keeps::NodeDown { .. }) => plain(words::THEN_POD),
            Some(_) => once_removed(),
            None if deletion.stuck => plain(words::THEN_NOTHING),
            None => None,
        };
        let name = safe(&qualified_key(&deletion.object));
        let mut node = link(START_ID, &deletion.kind_name, name, Tone::Neutral)
            .with_state(vec![part(TERMINATING, Tone::Neutral)]);
        if let Some(said) = said {
            node = node.with_sentence(said);
        }
        // It is the object of this detail: nothing to open.
        node.place = Place::Start;
        node.tags = vec![start_tag(self.catalog)];
        node
    }
}

/// `count` and `more`, as a number of the catalog.
pub(super) fn total(count: usize, more: u32) -> u32 {
    u32::try_from(count)
        .unwrap_or(u32::MAX)
        .saturating_add(more)
}

/// `text`, its `names` in mono.
fn mono_segments(text: &str, names: &[String]) -> Vec<TextSegment> {
    let mut segments = Vec::new();
    let mut rest = text;
    let next = |rest: &str| {
        (names.iter())
            .filter(|name| !name.is_empty())
            .filter_map(|name| rest.find(name.as_str()).map(|at| (at, name.len())))
            // The longest of two names that start at the same place.
            .min_by_key(|(at, length)| (*at, std::cmp::Reverse(*length)))
    };
    while let Some((at, length)) = next(rest) {
        let mut push = |text: &str, mono: bool| {
            if !text.is_empty() {
                let text = text.to_string();
                segments.push(TextSegment { text, mono });
            }
        };
        push(&rest[..at], false);
        push(&rest[at..at + length], true);
        rest = &rest[at + length..];
    }
    if !rest.is_empty() {
        segments.extend(plain(rest.to_string()));
    }
    segments
}

#[cfg(test)]
mod tests;
