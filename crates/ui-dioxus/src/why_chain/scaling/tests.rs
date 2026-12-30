use kd_api::Code;
use kd_api::scaling::{
    Amount, BlockGravity, CutList, DownNote, KedaPause, NodeCause, Step, StepState, autoscalers,
    scaled_objects,
};

use super::*;
use crate::fixture::NOW;
use crate::fixture::scaling::{
    at_maximum, autoscaler, block, cpu, driven, enough, full_pool, keda_fails, key, no_room,
    not_known, pod_waits, pod_waits_full, pod_waits_stuck, quota, read, reason, refused,
};

fn state(state: &ScalingState, key: &ObjectKey, expanded: bool) -> WhyState {
    let input = ScalingInput { key, state };
    let context = Some("kind-dev");
    scaling_chain(&Catalog::french_utc(), input, expanded, true, context, NOW)
}

fn draw_with(scaling: Scaling, expanded: bool) -> WhyChain {
    let key = scaling.start.clone();
    match state(&read(scaling), &key, expanded) {
        WhyState::Shown(chain) => *chain,
        other => panic!("no chain: {other:?}"),
    }
}

fn draw(scaling: Scaling) -> WhyChain {
    draw_with(scaling, false)
}

fn plain_spaces(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn flat(segments: &[TextSegment]) -> String {
    let parts: Vec<&str> = (segments.iter())
        .map(|segment| segment.text.as_str())
        .collect();
    plain_spaces(&parts.concat())
}

fn title(chain: &WhyChain) -> String {
    flat(&chain.header.headline)
}

/// Each step, cause first, then its edge.
fn way(chain: &WhyChain) -> Vec<String> {
    (chain.lines.iter())
        .map(|line| match line {
            WhyLine::Node(node) => format!("{} {}", node.kind, node.name),
            WhyLine::Edge(edge) => format!("← {}", edge.label),
            WhyLine::Group(group) => group.summary.clone(),
        })
        .collect()
}

/// The steps of the road: "Métrique · cpu est lue", their details, how they are marked.
fn steps_of(scaling: &Scaling) -> Vec<(Mark, String)> {
    road(&Catalog::french_utc(), scaling)
        .iter()
        .map(|line| {
            let mut parts = vec![line.name.clone(), flat(&line.said)];
            parts.extend(line.details.iter().map(|detail| flat(detail)));
            (line.mark, parts.join(" · "))
        })
        .collect()
}

/// What the road says of `step`.
fn step_of(scaling: &Scaling, step: Step) -> (Mark, String) {
    let at = (scaling.road.iter()).position(|found| found.step == step);
    steps_of(scaling).swap_remove(at.expect("the road has the step"))
}

/// The rows of the sections: "4 Nodes sur 6 | Pas assez de CPU libre".
fn rows_of(sides: &[Side]) -> Vec<String> {
    let row = |row: &SideRow| {
        let label = row.count.iter().chain([&row.label]);
        let label: Vec<&str> = label.map(String::as_str).collect();
        let mut parts = vec![plain_spaces(&label.join(" ")), flat(&row.value)];
        parts.extend(row.detail.as_deref().map(flat));
        parts.extend(row.state.as_ref().map(|state| plain_spaces(&state.text)));
        parts.retain(|part| !part.is_empty());
        parts.join(" | ")
    };
    sides
        .iter()
        .flat_map(|side| {
            [format!("# {}", side.title)]
                .into_iter()
                .chain(side.lead.as_deref().map(flat))
                .chain(side.rows.iter().map(row))
        })
        .collect()
}

fn sections(scaling: &Scaling) -> Vec<String> {
    rows_of(&sides(&Catalog::french_utc(), scaling, NOW))
}

/// The road of the autoscaler `shop/checkout`, stopped at `step` by `what`.
fn stopped(step: Step, what: Stops, gravity: BlockGravity) -> Scaling {
    let mut scaling = at_maximum();
    scaling.blocks = vec![block(step, what, gravity)];
    for found in &mut scaling.road {
        found.state = match found.step.cmp(&step) {
            std::cmp::Ordering::Less => StepState::Passed,
            std::cmp::Ordering::Equal => StepState::Blocks,
            std::cmp::Ordering::Greater => StepState::NotReached,
        };
    }
    scaling
}

#[test]
fn a_maximum_is_a_limit_and_not_a_failure() {
    let scaling = at_maximum();
    let chain = draw(scaling.clone());
    assert_eq!(
        title(&chain),
        "checkout est à son maximum de 10 Pods, et sa métrique en demande 14"
    );
    assert_eq!(way(&chain), ["HorizontalPodAutoscaler shop/checkout"]);
    assert_eq!(chain.header.gravity, Some(Gravity::Attention));
    let node = chain.cause().expect("the cause");
    assert_eq!(node.tone, Tone::Warning);
    assert!(node.tags.iter().any(|tag| tag.class == "root held"));
    assert!(chain.header.since.is_some());
    assert_eq!(
        steps_of(&scaling),
        [
            (
                Mark::Passed,
                "Workload · 10 Pods demandés, 10 prêts · Deployment shop/checkout".to_string()
            ),
            (Mark::Passed, "Métrique · cpu est lue".to_string()),
            (
                Mark::Passed,
                "Demande · 97 % pour une cible de 70 % · Il faudrait 14 Pods".to_string()
            ),
            (
                Mark::Held,
                "Bornes · Maximum de 10 atteint · Entre 2 et 10 Pods".to_string()
            ),
            (
                Mark::Passed,
                "Rythme · Rien ne le retient · Jusqu'à 4 Pods ou le double toutes les 15s"
                    .to_string()
            ),
            (Mark::Passed, "Création · 10 Pods créés sur 10".to_string()),
            (Mark::Passed, "Place · Chaque Pod a un Node".to_string()),
        ]
    );
    let line = &road(&Catalog::french_utc(), &scaling)[2];
    assert_eq!(line.meter.expect("the metric").now_permille, 1_385);
}

#[test]
fn nothing_blocks_is_an_answer_with_its_numbers() {
    let scaling = enough();
    let chain = draw(scaling.clone());
    assert_eq!(
        title(&chain),
        "3 Pods suffisent : 41 % pour une cible de 70 %"
    );
    assert!(chain.lines.is_empty() && chain.cause().is_none());
    assert_eq!(chain.header.gravity, None);
    let outcome = plain_spaces(chain.outcome.as_deref().expect("what was checked"));
    assert!(outcome.starts_with("Rien ne bloque"), "{outcome}");
    let (_, bounds) = step_of(&scaling, Step::Bounds);
    assert!(bounds.contains("3 est son minimum"), "{bounds}");
    let (_, count) = step_of(&scaling, Step::Count);
    assert!(count.ends_with("2 Pods suffiraient"), "{count}");
    assert!(sections(&scaling).is_empty());
}

/// What could not be read proves nothing, and is said.
#[test]
fn what_is_not_known_is_said_as_not_known() {
    let scaling = not_known();
    let chain = draw(scaling.clone());
    assert!(chain.cause().is_none());
    assert_eq!(chain.header.gravity, None);
    assert_eq!(chain.notes.len(), 1);
    let copied = plain_spaces(&chain.markdown());
    assert!(
        copied.contains("kubectl auth can-i get deployments.apps --namespace shop"),
        "{copied}"
    );
    for step in [
        Step::Target,
        Step::Metric,
        Step::Count,
        Step::Create,
        Step::Room,
    ] {
        let (mark, text) = step_of(&scaling, step);
        assert_eq!(mark, Mark::Unknown, "{text}");
    }
    assert_eq!(step_of(&scaling, Step::Bounds).0, Mark::Passed);
}

/// The reason can be in the part of a list that was not read: the page never says that nothing
/// blocks, and names the list.
#[test]
fn a_list_that_was_cut_is_named_and_nothing_is_said_to_be_fine() {
    let mut scaling = enough();
    scaling.verdict = Verdict::NotKnown;
    scaling.cut = vec![CutList {
        kinds: "ReplicaSets".to_string(),
        read: 500,
    }];
    let chain = draw(scaling.clone());
    let name = scaling.start.name.clone();
    assert_eq!(
        title(&chain),
        format!("Ce qui bloque {name} n'a peut-être pas été lu")
    );
    let outcome = plain_spaces(chain.outcome.as_deref().expect("what was checked"));
    assert_eq!(
        outcome,
        "Une liste n'a été lue qu'en partie : cette réponse n'est pas complète."
    );
    let copied = plain_spaces(&chain.markdown());
    let cut =
        "Seuls les 500 premiers ReplicaSets ont été lus : la raison est peut-être dans un autre.";
    assert!(copied.contains(cut), "{copied}");
    assert!(!copied.contains("Rien ne bloque"), "{copied}");
    // Pods are missing: the headline says so, and what is not explained.
    let hop = scaling.target.as_mut().expect("the workload");
    (hop.wanted, hop.ready) = (5, 2);
    let missing = title(&draw(scaling));
    assert!(missing.starts_with("Il manque des Pods à "), "{missing}");
}

/// What adds Nodes says its state in a ConfigMap of `kube-system`, wherever the Pod is.
#[test]
fn a_refused_step_says_the_right_with_the_namespace_that_was_read() {
    let mut scaling = pod_waits_full();
    scaling.unread = vec![refused("events"), refused("configmaps")];
    let chain = draw(scaling);
    // What was refused is said once.
    let notes = chain.notes.iter().map(|note| plain_spaces(&note.text));
    assert_eq!(
        notes.collect::<Vec<_>>(),
        [
            "Pas vérifié : get est refusé sur events.",
            "Pas vérifié : get est refusé sur configmaps."
        ]
    );
    let copied = plain_spaces(&chain.markdown());
    for command in [
        "`kubectl auth can-i get events --namespace shop --context=kind-dev`",
        "`kubectl auth can-i get configmaps --namespace kube-system --context=kind-dev`",
    ] {
        assert!(copied.contains(command), "{command} in {copied}");
    }
}

#[test]
fn a_kind_the_app_may_not_read_has_no_road() {
    let start = at_maximum().start;
    let read = refused("horizontalpodautoscalers.autoscaling");
    let WhyState::Shown(chain) = state(&ScalingState::Unread { read }, &start, false) else {
        panic!("a chain that says it");
    };
    assert!(chain.lines.is_empty());
    assert_eq!(chain.notes.len(), 1);
    for (said, empty) in [(ScalingState::Gone, true), (ScalingState::Nothing, true)] {
        let is_empty = matches!(state(&said, &start, false), WhyState::Empty(_));
        assert_eq!(is_empty, empty, "{said:?}");
    }
    let reading = state(&ScalingState::Reading, &start, false);
    assert!(matches!(reading, WhyState::Waiting { .. }));
}

#[test]
fn pods_without_room_wait_for_the_pool_that_is_full() {
    let scaling = no_room();
    let chain = draw(scaling.clone());
    assert_eq!(
        title(&chain),
        "3 Pods de orders attendent : aucun Node n'a la place, et Karpenter est à sa limite"
    );
    assert_eq!(
        way(&chain),
        [
            "NodePool default",
            "← attend un Node de",
            "Pod shop/orders-6c8d9f7b5-x2kqp",
            "+2 Pods",
            "← crée",
            "Deployment shop/orders",
        ]
    );
    // As in "Problèmes": the Pods wait, nothing is broken.
    assert_eq!(chain.header.gravity, Some(Gravity::Attention));
    assert_eq!(chain.header.affected.as_deref(), Some("3 Pods"));
    let open = chain.open.as_ref().expect("the NodePool opens");
    assert_eq!(open.label, "Ouvrir le NodePool");
    assert_eq!(open.target.name, "default");
    let (mark, text) = step_of(&scaling, Step::Room);
    assert_eq!(mark, Mark::Held);
    assert_eq!(
        text,
        "Place · 3 Pods sans Node · Aucun nouveau Node : les NodePools de Karpenter sont à leur limite"
    );
    // The limit that is reached, not the ones that are not.
    assert_eq!(
        sections(&scaling),
        [
            "# Place sur les Nodes",
            "4 Nodes sur 6 | Pas assez de CPU libre",
            "2 Nodes sur 6 | Taint que le Pod ne tolère pas : dedicated=gpu",
            "# Nouveau Node",
            "NodePool | default | cpu 64 sur 64",
            "NodePool | batch-spot | nodes 5 sur 5",
        ]
    );
    let unfolded = way(&draw_with(no_room(), true));
    let pods = unfolded.iter().filter(|line| line.starts_with("Pod "));
    assert_eq!(pods.count(), 3);
}

/// A workload without one Pod that serves is critical, whatever it waits for (I3, A5).
#[test]
fn no_room_is_a_failure_when_no_pod_is_ready() {
    let at = |ready| {
        let mut scaling = no_room();
        scaling.target.as_mut().expect("the workload").ready = ready;
        let start = scaling.start.clone();
        let data = Some(crate::fixture::scaling::data(scaling.clone()));
        let chain = draw(scaling.clone());
        let pod = chain.nodes().find(|node| node.kind == "Pod");
        (
            chain.header.gravity,
            pod.expect("the Pod").tone,
            step_of(&scaling, Step::Room).0,
            crate::scaling::fails(&data, &start),
        )
    };
    let critical = Some(Gravity::Critical);
    assert_eq!(at(0), (critical, Tone::Critical, Mark::Broken, true));
    let attention = Some(Gravity::Attention);
    assert_eq!(at(1), (attention, Tone::Warning, Mark::Held, false));
    // The page of the Pod knows nothing of its workload.
    let own = draw(pod_waits_full());
    assert_eq!(own.header.gravity, attention);
}

/// What an old list of Pods says is less sure, and as serious as when it was read (A8).
#[test]
fn no_room_keeps_its_gravity_when_the_list_of_pods_gets_old() {
    let old = |ready| {
        let mut scaling = no_room();
        scaling.target.as_mut().expect("the workload").ready = ready;
        scaling.blocks[0].certain = false;
        let data = Some(crate::fixture::scaling::data(scaling.clone()));
        let fails = crate::scaling::fails(&data, &scaling.start);
        let chain = draw(scaling.clone());
        let cause = chain.cause().expect("the cause");
        assert!(chain.header.probable);
        assert_eq!((cause.tone, cause.tags[0].class), (Tone::Probable, "prob"));
        let mark = step_of(&scaling, Step::Room).0;
        (chain.header.gravity, mark, fails)
    };
    assert_eq!(old(0), (Some(Gravity::Critical), Mark::Broken, true));
    assert_eq!(old(1), (Some(Gravity::Attention), Mark::Held, false));
}

/// A word agrees with the number before it: with the maximum in "1/5 Pods".
#[test]
fn one_pod_is_never_written_in_the_plural() {
    let said = |maximum: u32, wanted: u32| {
        let mut scaling = at_maximum();
        let hop = scaling.autoscaler.as_mut().expect("the autoscaler");
        (hop.minimum, hop.current, hop.maximum) = (1, 1, maximum);
        let hop = scaling.target.as_mut().expect("the workload");
        (hop.wanted, hop.ready) = (wanted, 1);
        let (_, workload) = step_of(&scaling, Step::Target);
        let (_, bounds) = step_of(&scaling, Step::Bounds);
        let cause = draw(scaling).cause().expect("the cause").clone();
        let state = plain_spaces(&cause.state_parts[0].text);
        let last = |said: String, at: usize| said.split(" · ").nth(at).map(str::to_string);
        (state, last(workload, 1), last(bounds, 2))
    };
    let expected = |state: &str, workload: &str, bounds: &str| {
        let [workload, bounds] = [workload, bounds].map(|said| Some(said.to_string()));
        (state.to_string(), workload, bounds)
    };
    let one = expected("1/1 Pod", "1 Pod demandé, 1 prêt", "Entre 1 et 1 Pod");
    assert_eq!(said(1, 1), one);
    let five = expected("1/5 Pods", "3 Pods demandés, 1 prêt", "Entre 1 et 5 Pods");
    assert_eq!(said(5, 3), five);
}

/// The number of Pods of a cause is not what is wrong with it when they are all ready.
#[test]
fn a_count_that_is_whole_is_never_red() {
    let state = |what: Stops, gravity, pods: u32| {
        let mut scaling = stopped(Step::Metric, what, gravity);
        let hop = scaling.target.as_mut().expect("the workload");
        (hop.wanted, hop.created, hop.ready) = (pods, pods, pods);
        let cause = draw(scaling).cause().expect("the cause").clone();
        let part = cause.state_parts[0].clone();
        (cause.tone, plain_spaces(&part.text), part.tone)
    };
    let request = Stops::RequestMissing {
        resource: "cpu".to_string(),
        container: "app".to_string(),
        pod: None,
    };
    assert_eq!(
        state(request, BlockGravity::Broken, 1),
        (Tone::Critical, "1/1 Pod prêt".to_string(), Tone::Good)
    );
    // That it has none is what turns its autoscaler off.
    assert_eq!(
        state(Stops::TurnedOff, BlockGravity::Choice, 0),
        (Tone::Warning, "0/0 Pod prêt".to_string(), Tone::Warning)
    );
}

/// "1 Pod manque": what refuses it refuses one.
#[test]
fn who_refuses_the_pods_agrees_with_their_number() {
    let said = |missing: u32, refusal: Refusal| {
        let what = Stops::CreationRefused { refusal };
        let mut scaling = stopped(Step::Create, what, BlockGravity::Broken);
        let hop = scaling.target.as_mut().expect("the workload");
        (hop.wanted, hop.created, hop.ready) = (missing, 0, 0);
        step_of(&scaling, Step::Create).1
    };
    let rule = || refused_by(&["require-owner"]);
    let one = said(1, rule());
    assert!(
        one.ends_with(" · Refusé par Kyverno require-owner"),
        "{one}"
    );
    let two = said(2, rule());
    assert!(
        two.ends_with(" · Refusés par Kyverno require-owner"),
        "{two}"
    );
    let one = said(1, Refusal::Other);
    assert!(one.ends_with(" · Le cluster le refuse"), "{one}");
    let two = said(2, Refusal::Other);
    assert!(two.ends_with(" · Le cluster les refuse"), "{two}");
}

/// Nothing says "nothing will add a Node" when the app only sees none.
#[test]
fn what_adds_nodes_is_said_as_it_is_known() {
    let by = NodeScaler::ClusterAutoscaler;
    let step = |new_nodes| {
        let mut scaling = no_room();
        let room = scaling.room.as_mut().expect("the room");
        room.new_nodes = new_nodes;
        room.groups.clear();
        let (_, text) = step_of(&scaling, Step::Room);
        (text, title(&draw(scaling.clone())), sections(&scaling))
    };
    let (text, title, sides) = step(NewNodes::NotSeen);
    assert!(text.contains("ne voit"), "{text}");
    assert!(title.ends_with("aucun Node n'a la place"), "{title}");
    assert_eq!(sides.len(), 3, "the step says it already: {sides:?}");
    let (text, ..) = step(NewNodes::Unread);
    assert!(!text.contains("Aucun nouveau Node"), "{text}");
    let (text, ..) = step(NewNodes::Silent { by });
    assert!(text.contains("cluster-autoscaler"), "{text}");
    let coming = NewNodes::Coming { by, name: None };
    let (_, title, _) = step(coming);
    assert!(title.ends_with("un Node qui arrive"), "{title}");
    let reasons = vec![
        reason(3, NodeCause::GroupMaximum, None),
        reason(
            1,
            NodeCause::Other,
            Some("node(s) had volume node affinity"),
        ),
    ];
    let refused = NewNodes::Refused {
        by,
        reasons,
        said: None,
    };
    let (_, title, sides) = step(refused);
    assert!(title.contains("n'en ajoute pas"), "{title}");
    // A reason the app does not know is shown as it is.
    assert_eq!(
        sides.last().map(String::as_str),
        Some("1 groupe | node(s) had volume node affinity")
    );
}

#[test]
fn a_pod_that_waits_has_its_own_words() {
    let chain = draw(pod_waits_full());
    assert_eq!(
        title(&chain),
        "orders-6c8d9f7b5-x2kqp attend : aucun Node n'a la place, et Karpenter est à sa limite"
    );
    assert_eq!(
        way(&chain),
        [
            "NodePool default",
            "← attend un Node de",
            "Pod shop/orders-6c8d9f7b5-x2kqp",
        ]
    );
    assert_eq!(chain.header.affected, None);
    let stuck = draw(pod_waits_stuck());
    assert_eq!(way(&stuck)[0], "NodeClaim default-8xk2p");
    assert!(title(&stuck).ends_with("attend un Node qui n'arrive pas"));
    // Nothing is known of a new Node: the Pod is its own cause, with what the scheduler says.
    let alone = draw(pod_waits(NewNodes::NotSeen));
    assert_eq!(way(&alone), ["Pod shop/orders-6c8d9f7b5-x2kqp"]);
    let cause = alone.cause().expect("the Pod");
    let raw = cause.raw.as_ref().expect("the scheduler");
    assert!(raw.message.starts_with("0/6 nodes are available"));
    let classes: Vec<&str> = cause.tags.iter().map(|tag| tag.class).collect();
    assert_eq!(classes, [HELD_CAUSE, "start"]);
    // A Node on its way is no failure.
    let by = NodeScaler::Karpenter;
    let coming = draw(pod_waits(NewNodes::Coming { by, name: None }));
    assert_eq!(coming.header.gravity, Some(Gravity::Attention));
}

/// The message of the NodeClaim is said once: by the chain when it draws the claim, by the
/// section under a chain of the core.
#[test]
fn a_pod_says_what_adds_a_node_under_any_chain() {
    let catalog = Catalog::french_utc();
    let scaling = pod_waits_stuck();
    let room = scaling.room.as_ref().expect("the room");
    let own = room_sides(&catalog, room, true, NOW);
    let under = room_sides(&catalog, room, false, NOW);
    assert_eq!(own.len(), 2);
    assert!(own[1].lead.is_some() && own[1].raw.is_none());
    let raw = under[1].raw.as_ref().expect("the message");
    assert!(raw.head.contains("InsufficientCapacityError"));
}

#[test]
fn keda_names_its_trigger_and_holds_a_number_of_pods() {
    let scaling = keda_fails();
    let chain = draw(scaling.clone());
    assert_eq!(
        title(&chain),
        "KEDA ne lit plus un déclencheur : invoices reste à 4 Pods, son nombre de secours"
    );
    assert_eq!(way(&chain), ["ScaledObject billing/invoices"]);
    assert_eq!(chain.header.gravity, Some(Gravity::Critical));
    // The fallback is said with the trigger, not once more as another lead.
    assert!(chain.others.is_none());
    let (mark, keda) = step_of(&scaling, Step::Keda);
    assert_eq!(mark, Mark::Broken);
    assert!(
        keda.starts_with("KEDA · 1 déclencheur sur 2 échoue · "),
        "{keda}"
    );
    let (_, count) = step_of(&scaling, Step::Count);
    assert!(count.contains("4 Pods"), "{count}");
    assert_eq!(
        sections(&scaling),
        [
            "# Déclencheurs",
            "rabbitmq | invoices-queue | Accès par TriggerAuthentication rabbitmq-auth | 12 échecs de suite",
            "cron | office-hours | Lu",
        ]
    );
    // From the workload, the object of KEDA is above it.
    let mut from_target = scaling;
    from_target.start = from_target
        .target
        .as_ref()
        .and_then(|hop| hop.key.clone())
        .expect("its key");
    let lines = way(&draw(from_target));
    assert_eq!(lines[0], "ScaledObject billing/invoices");
    assert_eq!(
        lines.last().map(String::as_str),
        Some("Deployment billing/invoices")
    );
}

/// A pause is somebody's choice: amber, no failure.
#[test]
fn a_pause_of_keda_is_a_choice() {
    let mut scaling = keda_fails();
    let replicas = Some(0);
    scaling.blocks = vec![block(
        Step::Keda,
        Stops::KedaPaused { replicas },
        BlockGravity::Choice,
    )];
    let hop = scaling.keda.as_mut().expect("KEDA");
    hop.paused = Some(KedaPause::Whole { replicas });
    hop.fallback = false;
    let chain = draw(scaling.clone());
    assert_eq!(chain.header.gravity, Some(Gravity::Attention));
    assert!(title(&chain).contains("invoices"), "{}", title(&chain));
    assert_eq!(step_of(&scaling, Step::Keda).0, Mark::Held);
}

#[test]
fn a_quota_is_the_cause_above_the_workload() {
    let scaling = quota();
    let chain = draw(scaling.clone());
    assert_eq!(
        way(&chain),
        [
            "ResourceQuota shop/team-quota",
            "← refusé par",
            "Deployment shop/cart",
        ]
    );
    let raw = chain.cause().and_then(|node| node.raw.as_ref());
    assert!(raw.expect("the message").message.contains("exceeded quota"));
    let (mark, text) = step_of(&scaling, Step::Create);
    assert_eq!(mark, Mark::Broken);
    assert!(text.contains("ResourceQuota team-quota"), "{text}");
    assert_eq!(step_of(&scaling, Step::Room).0, Mark::NotReached);
    let rows = sections(&scaling);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[1].starts_with("requests.cpu | 8 "), "{rows:?}");
    assert!(rows[1].contains("500m"), "{rows:?}");
}

/// Each other step that blocks: its sentence, the object it is on, how it is marked.
#[test]
fn each_step_that_blocks_says_what_and_where() {
    use BlockGravity::{Broken, Choice, Limit};
    let refusal = |refusal| Stops::CreationRefused { refusal };
    let pod = ObjectKey::namespaced(Kind::Pod, "shop", "checkout-0");
    let scaler = "HorizontalPodAutoscaler shop/checkout";
    let target = "Deployment shop/checkout";
    let cases = [
        (Step::Target, Stops::TargetMissing, Broken, target),
        (Step::Target, Stops::TargetUnread, Broken, target),
        (Step::Target, Stops::SelectorInvalid, Broken, target),
        (
            Step::Target,
            Stops::SharedPods {
                others: vec!["checkout-old".to_string()],
            },
            Broken,
            "HorizontalPodAutoscaler shop/checkout-old",
        ),
        (Step::Target, Stops::TurnedOff, Choice, target),
        (
            Step::Metric,
            Stops::RequestMissing {
                resource: "cpu".to_string(),
                container: "app".to_string(),
                pod: None,
            },
            Broken,
            target,
        ),
        (
            Step::Metric,
            Stops::MetricsApi {
                api: "v1beta1.metrics.k8s.io".to_string(),
                exists: false,
            },
            Broken,
            "APIService v1beta1.metrics.k8s.io",
        ),
        (
            Step::Metric,
            Stops::MetricUnread { metric: None },
            Broken,
            scaler,
        ),
        (Step::Count, Stops::NoAnswer, Broken, scaler),
        (Step::Pace, Stops::ScaleUpOff, Choice, scaler),
        (Step::Pace, Stops::HeldByPolicy, Limit, scaler),
        (
            Step::Pace,
            Stops::HeldByWindow { seconds: 300 },
            Limit,
            scaler,
        ),
        (Step::Create, Stops::UpdateRefused, Broken, scaler),
        (
            Step::Create,
            refusal(Refusal::QuotaNeeds {
                quota: "team".to_string(),
                fields: vec!["limits.cpu".to_string()],
            }),
            Broken,
            "ResourceQuota shop/team",
        ),
        (Step::Create, refusal(Refusal::LimitRange), Broken, target),
        (
            Step::Create,
            refusal(Refusal::PodSecurity {
                level: "restricted".to_string(),
            }),
            Broken,
            "Namespace shop",
        ),
        (
            Step::Create,
            refusal(Refusal::Webhook {
                name: "policy.example.com".to_string(),
                rules: Vec::new(),
            }),
            Broken,
            "Webhook policy.example.com",
        ),
        (
            Step::Create,
            refusal(refused_by(&["require-owner"])),
            Broken,
            "Kyverno require-owner",
        ),
        (
            Step::Create,
            refusal(Refusal::ServiceAccount {
                name: "runner".to_string(),
            }),
            Broken,
            "ServiceAccount shop/runner",
        ),
        (Step::Create, refusal(Refusal::Other), Broken, target),
        (Step::Create, Stops::PausedFromStart, Choice, target),
        (
            Step::Create,
            Stops::WaitsForPod { pod },
            Limit,
            "Pod shop/checkout-0",
        ),
    ];
    let mut titles = BTreeSet::new();
    for (step, what, gravity, cause) in cases {
        let scaling = stopped(step, what.clone(), gravity);
        let chain = draw(scaling.clone());
        assert_eq!(way(&chain)[0], cause, "{what:?}");
        assert_eq!(
            way(&chain).last().map(String::as_str),
            Some(scaler),
            "{what:?}"
        );
        assert!(chain.cause().is_some(), "{what:?}");
        // Every step stands between two named edges.
        let edges = chain
            .lines
            .iter()
            .filter(|line| matches!(line, WhyLine::Edge(_)));
        assert_eq!(
            edges.count(),
            way(&chain).len() / 2,
            "{what:?}: {:?}",
            way(&chain)
        );
        let (mark, text) = step_of(&scaling, step);
        let expected = match gravity {
            Broken => Mark::Broken,
            Limit | Choice => Mark::Held,
        };
        assert_eq!(mark, expected, "{what:?}");
        let title = title(&chain);
        // A name or a value that was forgotten would stay in braces.
        assert!(
            !title.contains('{') && !text.contains('{'),
            "{title} / {text}"
        );
        assert!(titles.insert(title.clone()), "said twice: {title}");
    }
}

/// A paused workload still gets Pods of the version it has: one without a version gets none.
#[test]
fn a_workload_paused_from_the_start_never_says_that_it_gets_pods() {
    let gets = "il reçoit quand même de nouveaux Pods";
    let mut scaling = stopped(Step::Create, Stops::PausedFromStart, BlockGravity::Choice);
    let hop = scaling.target.as_mut().expect("the workload");
    (hop.paused, hop.wanted, hop.created, hop.ready) = (true, 2, 0, 0);
    let chain = draw(scaling.clone());
    assert_eq!(
        title(&chain),
        "checkout est en pause depuis sa création : aucun Pod n'est créé avant sa reprise"
    );
    assert_eq!(chain.header.gravity, Some(Gravity::Attention));
    assert!(chain.notes.iter().all(|note| !note.text.contains(gets)));
    assert_eq!(
        step_of(&scaling, Step::Create).1,
        "Création · 2 Pods manquent sur 2 · En pause depuis sa création"
    );
    let refusal = refused_by(&["require-owner"]);
    scaling.blocks[0].what = Stops::CreationRefused { refusal };
    let notes = draw(scaling).notes;
    assert!(notes.iter().any(|note| note.text.contains(gets)));
}

/// A lead is never red, whatever it is about.
#[test]
fn a_lead_is_probable_and_amber() {
    let what = Stops::MetricUnread {
        metric: Some("queue_depth".to_string()),
    };
    let mut scaling = stopped(Step::Metric, what, BlockGravity::Broken);
    scaling.blocks[0].certain = false;
    let chain = draw(scaling.clone());
    assert!(chain.header.probable);
    assert_eq!(chain.header.gravity, Some(Gravity::Attention));
    assert_eq!(step_of(&scaling, Step::Metric).0, Mark::Held);
    let lead = chain.cause().expect("the lead");
    assert_eq!((lead.tone, lead.tags[0].class), (Tone::Probable, "prob"));
}

/// The other things that block are "Autres pistes", each with its object.
#[test]
fn the_other_blocks_are_other_leads() {
    let mut scaling = no_room();
    let what = Stops::AtMaximum {
        maximum: 20,
        wants: None,
    };
    let other = block(Step::Bounds, what, BlockGravity::Limit);
    scaling.blocks.push(other);
    let others = draw(scaling).others.expect("the other lead");
    assert_eq!(others.rows.len(), 1);
    assert_eq!(others.rows[0].severity, "warn");
    let who = others.rows[0].who.as_ref().expect("its object");
    assert_eq!(who.0, "HorizontalPodAutoscaler");
}

#[test]
fn several_metrics_are_listed_and_the_one_that_asks_for_the_most_is_named() {
    let mut scaling = at_maximum();
    let hop = scaling.autoscaler.as_mut().expect("the autoscaler");
    let mut queue = cpu(10, 70, 3);
    queue.name = "queue_depth".to_string();
    queue.now = Some(Amount::Quantity("12".to_string()));
    queue.target = Some(Amount::Quantity("30".to_string()));
    hop.metrics.push(queue);
    let mut silent = cpu(0, 50, 0);
    silent.name = "memory".to_string();
    silent.now = None;
    hop.metrics.push(silent);
    hop.more_metrics = 2;
    let (_, count) = step_of(&scaling, Step::Count);
    assert!(
        count.contains("97 %") && count.contains(" · cpu · "),
        "{count}"
    );
    let (_, metric) = step_of(&scaling, Step::Metric);
    assert!(metric.contains('5'), "{metric}");
    let rows = sections(&scaling);
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert!(
        rows[2].starts_with("queue_depth | 12 pour une cible de 30"),
        "{rows:?}"
    );
}

/// The word follows the number of the Pods that are ready.
#[test]
fn a_scale_up_under_way_counts_its_pods() {
    let title_at = |ready| {
        let mut scaling = enough();
        scaling.verdict = Verdict::Growing;
        let hop = scaling.target.as_mut().expect("the workload");
        (hop.ready, hop.wanted) = (ready, 4);
        title(&draw(scaling))
    };
    assert!(title_at(1).ends_with("monte : 1 Pod prêt sur 4"));
    assert!(title_at(2).ends_with("monte : 2 Pods prêts sur 4"));
}

/// Why it does not go down either.
#[test]
fn a_low_metric_says_what_keeps_the_pods() {
    let down = |note| {
        let mut scaling = enough();
        scaling.down = Some(note);
        let (_, pace) = step_of(&scaling, Step::Pace);
        pace
    };
    let window = down(DownNote::Window { seconds: 3_600 });
    assert!(window.contains("1h"), "{window}");
    assert_ne!(down(DownNote::Off), window);
}

/// The copy has the road and its sections, and escapes nothing that is not from the cluster.
#[test]
fn the_copy_has_the_road_and_its_sections() {
    let copied = plain_spaces(&draw(no_room()).markdown());
    for part in [
        "Le chemin",
        "Place sur les Nodes",
        "Nouveau Node",
        "3 Pods sans Node",
    ] {
        assert!(copied.contains(part), "{part} in {copied}");
    }
    let copied = plain_spaces(&draw(pod_waits_full()).markdown());
    assert!(
        copied.contains("Nouveau Node") && !copied.contains("Le chemin"),
        "{copied}"
    );
}

/// An object of another cluster page, a pool without a limit it says: never an empty state.
#[test]
fn a_full_pool_that_says_no_limit_has_no_empty_words() {
    let mut scaling = no_room();
    let room = scaling.room.as_mut().expect("the room");
    room.groups = vec![full_pool("default", Vec::new())];
    let rows = sections(&scaling);
    assert_eq!(rows.last().map(String::as_str), Some("NodePool | default"));
}

/// The word follows the number of the Nodes of a group.
#[test]
fn a_group_counts_its_nodes() {
    let row_at = |nodes| {
        let mut scaling = no_room();
        let room = scaling.room.as_mut().expect("the room");
        let mut group = full_pool("workers", Vec::new());
        (group.key, group.nodes, group.maximum) = (None, Some(nodes), Some(5));
        room.groups = vec![group];
        sections(&scaling).pop().expect("the row of the group")
    };
    assert_eq!(row_at(1), "Groupe | workers | 1 Node sur 5");
    assert_eq!(row_at(5), "Groupe | workers | 5 Nodes sur 5");
}

/// Two leads on two kinds of objects: the names of the start are never the ones of another
/// namespace.
#[test]
fn the_objects_of_the_road_are_in_its_namespace() {
    let scaler = autoscaler(key(autoscalers(), "shop", "web"), (1, 4), 1, 1);
    let missing = block(Step::Target, Stops::TargetMissing, BlockGravity::Broken);
    let mut scaling = driven(
        "web",
        scaler,
        (1, 1, 1),
        Some(missing),
        StepState::NotReached,
    );
    let hop = scaling.target.as_mut().expect("the workload");
    hop.exists = false;
    let chain = draw(scaling);
    let cause = chain.cause().expect("the workload");
    assert!(cause.absent);
    assert_eq!(cause.name, "shop/web");
}

/// What the cluster writes is cleaned before it is drawn or copied.
#[test]
fn a_message_of_the_cluster_is_cleaned() {
    let mut scaling = keda_fails();
    let said = scaling.blocks[0].said.as_mut().expect("the message");
    said.message = "dial\u{202e} tcp\u{1b}[31m".to_string();
    let chain = draw(scaling);
    let raw = chain.cause().and_then(|node| node.raw.as_ref());
    let message = &raw.expect("the message").message;
    assert!(!message.contains(['\u{202e}', '\u{1b}']), "{message:?}");
}

/// A read that failed is a note of its own, without a right to ask for.
#[test]
fn a_step_that_failed_is_a_note() {
    let mut scaling = keda_fails();
    scaling.unread = vec![ChainRead::Failed {
        code: Code::ReadFailed,
    }];
    let chain = draw(scaling);
    assert_eq!(chain.notes.len(), 1);
    assert!(!chain.markdown().contains("auth can-i"));
    assert_eq!(chain.start.kind, Kind::Resource(scaled_objects()));
}

/// The refusal of the webhook of Kyverno, for these rules.
fn refused_by(rules: &[&str]) -> Refusal {
    Refusal::Webhook {
        name: "validate.kyverno.svc-fail".to_string(),
        rules: rules
            .iter()
            .map(|rule| kd_api::compliance::NamedRule {
                tool: kd_api::compliance::PolicyTool::Kyverno,
                name: rule.to_string(),
            })
            .collect(),
    }
}

#[test]
fn a_rule_that_refuses_the_pods_is_named_and_opens() {
    let chain = |rules: &[&str]| {
        let refusal = refused_by(rules);
        draw(stopped(
            Step::Create,
            Stops::CreationRefused { refusal },
            BlockGravity::Broken,
        ))
    };
    let one = chain(&["require-owner"]);
    assert!(flat(&one.header.headline).contains("la règle require-owner"));
    let open = one.open.as_ref().expect("a way to the rule");
    assert_eq!(open.label, "Ouvrir la règle");
    assert_eq!(
        crate::compliance::rule_name(&open.target),
        Some("require-owner")
    );
    let two = chain(&["require-owner", "require-limits"]);
    assert!(flat(&two.header.headline).contains("2 règles"));
    let cause = two.cause().expect("the cause");
    assert!(cause.sentence.contains("require-owner, require-limits"));
}
