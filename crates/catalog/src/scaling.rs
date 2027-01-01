//! The texts of "Pourquoi ça ne scale pas ?": what blocks a scale-up, the road from the metric
//! to the Nodes, why the Nodes are of no use to a Pod and whether something adds one. The words
//! shared with the other "Pourquoi ?" are in [`crate::why`] and [`crate::reach`]. Kubernetes
//! words (a Pod, a Node, a taint, a ScaledObject) are never translated.

/// The keys, each with its English text.
pub mod keys {
    /// "Following the scale-up…": the line while the road is read.
    pub const READING: &str = "scaling.reading";
    /// "Why {name} does or does not scale": the heading before it is read.
    pub const HEADING: &str = "scaling.heading";
    /// "No autoscaler drives {name}, and none of its Pods waits for room": a workload that nothing
    /// drives and that lacks no Pod.
    pub const NOTHING: &str = "scaling.nothing";

    // What blocks: the headline of the page.

    /// "KEDA is paused: {name} is held at {count} Pods": counted: KEDA paused, with a number of
    /// Pods.
    pub const TITLE_PAUSED_AT: &str = "scaling.title.paused_at";
    /// "KEDA is paused: {name} stays as it is": KEDA paused as it was.
    pub const TITLE_PAUSED: &str = "scaling.title.paused";
    /// "KEDA is told not to add Pods to {name}": KEDA told not to add Pods.
    pub const TITLE_PAUSED_OUT: &str = "scaling.title.paused_out";
    /// "KEDA cannot look after {name}: its {kind} is not ready": a ScaledObject that is not ready,
    /// for a reason that is not a trigger.
    pub const TITLE_NOT_READY: &str = "scaling.title.not_ready";
    /// "KEDA cannot read {count} triggers of {name}": counted: the triggers that fail.
    pub const TITLE_TRIGGERS: &str = "scaling.title.triggers";
    /// "KEDA cannot read a trigger: {name} stays at {count} Pods, its fallback number": counted by
    /// the Pods: one trigger fails and KEDA holds its fallback number.
    pub const TITLE_TRIGGER_FALLBACK: &str = "scaling.title.trigger_fallback";
    /// "KEDA is in fallback: {name} stays at {count} Pods": counted by the Pods: KEDA in fallback.
    pub const TITLE_FALLBACK_AT: &str = "scaling.title.fallback_at";
    /// "KEDA is in fallback: {name} no longer follows its triggers": KEDA in fallback, at a number
    /// that is not known.
    pub const TITLE_FALLBACK: &str = "scaling.title.fallback";
    /// "{kind} {target} does not exist: {name} has nothing to scale": the workload is not there.
    pub const TITLE_TARGET_MISSING: &str = "scaling.title.target_missing";
    /// "{name} cannot read {kind} {target}": the autoscaler cannot read the workload.
    pub const TITLE_TARGET_UNREAD: &str = "scaling.title.target_unread";
    /// "The selector of {target} cannot be used: the autoscaler counts no Pod": a selector that
    /// gives no Pod.
    pub const TITLE_SELECTOR: &str = "scaling.title.selector";
    /// "{name} does nothing: another autoscaler counts the same Pods": two autoscalers on the same
    /// Pods, reported by the cluster.
    pub const TITLE_SHARED: &str = "scaling.title.shared";
    /// "Two autoscalers drive {target}, and they can contradict each other": two autoscalers on the
    /// same workload, as the app sees it.
    pub const TITLE_SHARED_LEAD: &str = "scaling.title.shared_lead";
    /// "{target} is scaled to 0: its autoscaler is off": a workload at 0.
    pub const TITLE_OFF: &str = "scaling.title.off";
    /// "No controller has answered {name} yet": an autoscaler no controller wrote in.
    pub const TITLE_NO_ANSWER: &str = "scaling.title.no_answer";
    /// "{name} cannot count its {resource}: container {container} has no request": a container
    /// without the request its percentage is counted on.
    pub const TITLE_REQUEST: &str = "scaling.title.request";
    /// "{name} has no metric: {api} is not installed": no API serves the metric.
    pub const TITLE_API_MISSING: &str = "scaling.title.api_missing";
    /// "{name} has no metric: {api} does not answer": the API that serves the metric does not
    /// answer.
    pub const TITLE_API_DOWN: &str = "scaling.title.api_down";
    /// "{name} cannot read its metric {metric}": one metric that is not read.
    pub const TITLE_METRIC: &str = "scaling.title.metric";
    /// "{name} cannot read its metrics": metrics that are not read, the cluster does not say which.
    pub const TITLE_METRICS: &str = "scaling.title.metrics";
    /// "{name} is at its maximum of {count} Pods, and its metric asks for {wants}": counted by the
    /// maximum: the workload is at it, and its metric asks for more.
    pub const TITLE_MAXIMUM_WANTS: &str = "scaling.title.maximum_wants";
    /// "{name} is at its maximum of {count} Pods, and it needs more": counted: the workload is at
    /// its maximum.
    pub const TITLE_MAXIMUM: &str = "scaling.title.maximum";
    /// "{name} is told never to add Pods": selectPolicy Disabled.
    pub const TITLE_UP_OFF: &str = "scaling.title.up_off";
    /// "{name} goes up, no faster than its policies let it": the policies of the scale-up hold it.
    pub const TITLE_POLICY: &str = "scaling.title.policy";
    /// "{name} waits for the metric to stay high for {duration} before it adds Pods": the
    /// stabilization window of the scale-up holds it.
    pub const TITLE_WINDOW: &str = "scaling.title.window";
    /// "The cluster refuses the new number of Pods of {target}": the cluster refuses the new number
    /// of Pods.
    pub const TITLE_UPDATE_REFUSED: &str = "scaling.title.update_refused";
    /// "{target} cannot create its Pods: the quota {quota} is used up": a ResourceQuota used up.
    pub const TITLE_QUOTA: &str = "scaling.title.quota";
    /// "{target} cannot create its Pods: the quota {quota} wants {fields}": a ResourceQuota that
    /// wants requests or limits.
    pub const TITLE_QUOTA_NEEDS: &str = "scaling.title.quota_needs";
    /// "{target} cannot create its Pods: a LimitRange refuses them": a LimitRange refuses the Pods.
    pub const TITLE_LIMIT_RANGE: &str = "scaling.title.limit_range";
    /// "{target} cannot create its Pods: the Pod Security level {level} refuses them": the Pod
    /// Security level refuses the Pods.
    pub const TITLE_POD_SECURITY: &str = "scaling.title.pod_security";
    /// "{target} cannot create its Pods: the webhook {webhook} refuses them": an admission webhook
    /// refuses the Pods.
    pub const TITLE_WEBHOOK: &str = "scaling.title.webhook";
    /// "{target} cannot create its Pods: the ServiceAccount {account} does not exist": the
    /// ServiceAccount of the Pods is not there.
    pub const TITLE_ACCOUNT: &str = "scaling.title.account";
    /// "The cluster refuses to create the Pods of {target}": the Pods are refused for a reason the
    /// app does not name.
    pub const TITLE_REFUSED: &str = "scaling.title.refused";
    /// "{target} creates its Pods one after another, and {pod} is not ready": a StatefulSet whose
    /// next Pods wait.
    pub const TITLE_WAITS: &str = "scaling.title.waits";
    /// "{target} has been paused since it was created: no Pod is created before it is resumed": a
    /// workload created with `spec.paused`.
    pub const TITLE_NEVER_STARTED: &str = "scaling.title.never_started";
    /// "{count} Pods of {target} wait: no Node has room": counted: Pods without room, and nothing
    /// more is known.
    pub const TITLE_ROOM: &str = "scaling.title.room";
    /// "{count} Pods of {target} wait for a Node that is on its way": counted: a Node is on its
    /// way.
    pub const TITLE_ROOM_COMING: &str = "scaling.title.room_coming";
    /// "{count} Pods of {target} wait for a Node that does not arrive": counted: a Node was asked
    /// for and does not arrive.
    pub const TITLE_ROOM_STUCK: &str = "scaling.title.room_stuck";
    /// "{count} Pods of {target} wait: no Node has room, and {scaler} is at its limit": counted:
    /// every group of Nodes is at its limit.
    pub const TITLE_ROOM_FULL: &str = "scaling.title.room_full";
    /// "{count} Pods of {target} wait: no Node has room, and {scaler} adds none": counted: a new
    /// Node would not help.
    pub const TITLE_ROOM_REFUSED: &str = "scaling.title.room_refused";

    // When nothing blocks: the headline, then the line under it.

    /// "{name} waits: no Node has room": the page of a Pod without room, and nothing more is known.
    pub const TITLE_POD_ROOM: &str = "scaling.title.pod_room";
    /// "{name} waits for a Node that is on its way": the page of a Pod, a Node is on its way.
    pub const TITLE_POD_ROOM_COMING: &str = "scaling.title.pod_room_coming";
    /// "{name} waits for a Node that does not arrive": the page of a Pod, a Node was asked for and
    /// does not arrive.
    pub const TITLE_POD_ROOM_STUCK: &str = "scaling.title.pod_room_stuck";
    /// "{name} waits: no Node has room, and {scaler} is at its limit": the page of a Pod, every
    /// group of Nodes is at its limit.
    pub const TITLE_POD_ROOM_FULL: &str = "scaling.title.pod_room_full";
    /// "{name} waits: no Node has room, and {scaler} adds none": the page of a Pod, a new Node
    /// would not help.
    pub const TITLE_POD_ROOM_REFUSED: &str = "scaling.title.pod_room_refused";
    /// "{count} Pods are enough: {now} for a target of {target}": counted: the Pods are enough,
    /// with the metric that asks for the most.
    pub const FINE_ENOUGH: &str = "scaling.fine.enough";
    /// "{now} for a target of {target}: the autoscaler tolerates this gap": a metric over its
    /// target by less than the tolerance.
    pub const FINE_TOLERATED: &str = "scaling.fine.tolerated";
    /// "{target} is going up: {count} Pods ready out of {wanted}": counted: a scale-up under way.
    pub const FINE_GROWING: &str = "scaling.fine.growing";
    /// "KEDA sees nothing to do: {target} stays at {count} Pods": counted: KEDA sees nothing to do.
    pub const FINE_IDLE: &str = "scaling.fine.idle";
    /// "KEDA reads the triggers of {name}: it creates Jobs when there is work": a ScaledJob whose
    /// triggers are read.
    pub const FINE_JOBS: &str = "scaling.fine.jobs";
    /// "Nothing blocks {name} in what could be read": a step could not be read, and no other one
    /// blocks.
    pub const FINE_NOT_KNOWN: &str = "scaling.fine.not_known";
    /// "What blocks {name} may not have been read": a list was read in part, and nothing in that
    /// part blocks.
    pub const FINE_CUT: &str = "scaling.fine.cut";
    /// "{target} lacks Pods, and nothing that was read explains it": Pods are missing and nothing
    /// that was read explains it.
    pub const FINE_SHORT: &str = "scaling.fine.short";
    /// "Nothing blocks {name} in what was read": every step was read, and none blocks.
    pub const FINE_NOTHING: &str = "scaling.fine.nothing";
    /// "Nothing blocks on the road that was checked. The app shows what the autoscaler read, it
    /// does not ask for the metric itself.": under a headline that says that the Pods are enough.
    pub const OUTCOME_FINE: &str = "scaling.outcome.fine";
    /// "Nothing blocks on the road that was checked. The app shows what KEDA says, it does not ask
    /// its triggers.": under a headline about KEDA alone.
    pub const OUTCOME_KEDA: &str = "scaling.outcome.keda";
    /// "The new Pods were asked for a moment ago: they are being created and started.": under a
    /// scale-up under way.
    pub const OUTCOME_GROWING: &str = "scaling.outcome.growing";
    /// "A step could not be read: this answer is not complete.": under a headline that is not
    /// complete.
    pub const OUTCOME_PARTIAL: &str = "scaling.outcome.partial";
    /// "A list was read in part: this answer is not complete.": under a headline when a list was
    /// cut.
    pub const OUTCOME_CUT: &str = "scaling.outcome.cut";
    /// "Only the first {count} {kinds} were read: the reason may be in another one.": a note, for
    /// each list that was cut; `kinds` is Kubernetes' word ("ReplicaSets").
    pub const CUT: &str = "scaling.cut";
    /// "Each step below was read, and none of them stops it.": under a headline when every step was
    /// read and none explains it.
    pub const OUTCOME_READ: &str = "scaling.outcome.read";

    // The nodes of the chain.

    /// "drives": an autoscaler and the workload above it.
    pub const EDGE_DRIVES: &str = "scaling.edge.drives";
    /// "driven by": a workload and the autoscaler above it.
    pub const EDGE_DRIVEN: &str = "scaling.edge.driven";
    /// "creates": a workload and its Pod above it, a ScaledObject and its autoscaler.
    pub const EDGE_CREATES: &str = "scaling.edge.creates";
    /// "created by": an autoscaler and the ScaledObject that made it.
    pub const EDGE_CREATED: &str = "scaling.edge.created";
    /// "waits for a Node from": a Pod and the NodePool or NodeClaim above it.
    pub const EDGE_NODE: &str = "scaling.edge.node";
    /// "reads its metrics from": an autoscaler and the API above it.
    pub const EDGE_READS: &str = "scaling.edge.reads";
    /// "refused by": a workload and what refuses its Pods.
    pub const EDGE_REFUSED: &str = "scaling.edge.refused";
    /// "needs": a workload and the ServiceAccount its Pods name.
    pub const EDGE_NEEDS: &str = "scaling.edge.needs";
    /// "waits for": a StatefulSet and the Pod it waits for.
    pub const EDGE_WAITS: &str = "scaling.edge.waits";
    /// "counts the same Pods as": an autoscaler and the other one on the same Pods.
    pub const EDGE_SHARES: &str = "scaling.edge.shares";
    /// "{count}/{wanted} Pods ready" (counted): the state of a workload.
    pub const STATE_READY: &str = "scaling.state.ready";
    /// "{pods}/{count} Pods": counted by its maximum: the state of an autoscaler.
    pub const STATE_PODS: &str = "scaling.state.pods";
    /// "In fallback": the state of a ScaledObject in fallback.
    pub const STATE_FALLBACK: &str = "scaling.state.fallback";
    /// "Paused": the state of a ScaledObject that is paused.
    pub const STATE_PAUSED: &str = "scaling.state.paused";
    /// "Not ready": the state of a ScaledObject.
    pub const STATE_NOT_READY: &str = "scaling.state.not_ready";
    /// "Limit reached": the state of a NodePool that is full.
    pub const STATE_LIMIT: &str = "scaling.state.limit";
    /// "It asks for {count} Pods": counted: an autoscaler at the end of the chain.
    pub const NODE_WANTS: &str = "scaling.node.wants";
    /// "Its autoscaler asks for {count} Pods": counted: a workload, or a ScaledObject, and what its
    /// autoscaler asks for.
    pub const NODE_SCALER_WANTS: &str = "scaling.node.scaler_wants";
    /// "An annotation of KEDA stops it": KEDA paused.
    pub const NODE_ANNOTATED: &str = "scaling.node.annotated";
    /// "KEDA cannot use it as it is written": a ScaledObject that is not ready.
    pub const NODE_NOT_READY: &str = "scaling.node.not_ready";
    /// "Its trigger {trigger} fails": one trigger fails.
    pub const NODE_TRIGGER: &str = "scaling.node.trigger";
    /// "{count} triggers fail": counted: triggers fail.
    pub const NODE_TRIGGERS: &str = "scaling.node.triggers";
    /// "Its triggers failed for too long": KEDA in fallback.
    pub const NODE_FALLBACK: &str = "scaling.node.fallback";
    /// "The autoscaler names it, and it is not there": a workload that is not there.
    pub const NODE_TARGET_MISSING: &str = "scaling.node.target_missing";
    /// "The autoscaler cannot read how many Pods it has": a workload the autoscaler cannot read.
    pub const NODE_TARGET_UNREAD: &str = "scaling.node.target_unread";
    /// "Its selector gives no Pod to count": a workload whose selector cannot be used.
    pub const NODE_SELECTOR: &str = "scaling.node.selector";
    /// "It drives the same Pods": another autoscaler.
    pub const NODE_SHARED: &str = "scaling.node.shared";
    /// "At 0 Pods, an autoscaler does nothing": a workload at 0.
    pub const NODE_OFF: &str = "scaling.node.off";
    /// "Its status is empty": an autoscaler without a status.
    pub const NODE_NO_ANSWER: &str = "scaling.node.no_answer";
    /// "Its container {container} does not say how much {resource} it asks for": a workload with a
    /// container without a request.
    pub const NODE_REQUEST: &str = "scaling.node.request";
    /// "Nothing serves these metrics in this cluster": an API that is not installed.
    pub const NODE_API_MISSING: &str = "scaling.node.api_missing";
    /// "It serves these metrics, and it does not answer": an API that does not answer.
    pub const NODE_API_DOWN: &str = "scaling.node.api_down";
    /// "Without this number, it adds no Pod": an autoscaler that cannot read.
    pub const NODE_METRIC: &str = "scaling.node.metric";
    /// "Its other metrics can still add Pods": an autoscaler that cannot read one of its metrics.
    pub const NODE_METRIC_LEAD: &str = "scaling.node.metric_lead";
    /// "It cannot ask for more": an autoscaler at its maximum.
    pub const NODE_MAXIMUM: &str = "scaling.node.maximum";
    /// "Its behavior block sets this pace": an autoscaler that its behaviour holds.
    pub const NODE_PACE: &str = "scaling.node.pace";
    /// "It could not write the number it wants": an autoscaler whose number is refused.
    pub const NODE_UPDATE_REFUSED: &str = "scaling.node.update_refused";
    /// "It lets no other Pod in": a ResourceQuota used up.
    pub const NODE_QUOTA: &str = "scaling.node.quota";
    /// "Each container has to set {fields}": a ResourceQuota that wants requests or limits.
    pub const NODE_QUOTA_NEEDS: &str = "scaling.node.quota_needs";
    /// "Its Pod Security level is {level}": the Namespace whose level refuses the Pods.
    pub const NODE_POD_SECURITY: &str = "scaling.node.pod_security";
    /// "It refuses the Pods before they exist": an admission webhook.
    pub const NODE_WEBHOOK: &str = "scaling.node.webhook";
    /// "The Pods name it, and it is not there": a ServiceAccount that is not there.
    pub const NODE_ACCOUNT: &str = "scaling.node.account";
    /// "The cluster refuses its new Pods": a workload whose Pods are refused.
    pub const NODE_REFUSED: &str = "scaling.node.refused";
    /// "The next Pods wait until it is ready": the Pod a StatefulSet waits for.
    pub const NODE_HOLDS: &str = "scaling.node.holds";
    /// "Paused since it was created": the same workload, in the chain and under the road.
    pub const NODE_NEVER_STARTED: &str = "scaling.node.never_started";
    /// "Karpenter can add no more Nodes": a NodePool at its limit.
    pub const NODE_POOL_FULL: &str = "scaling.node.pool_full";
    /// "None of the {count} Nodes can take it": counted: a Pod no Node can take.
    pub const NODE_NO_ROOM: &str = "scaling.node.no_room";
    /// "No Node can take it": a Pod no Node can take, when the cluster gives no count.
    pub const NODE_NO_ROOM_ANY: &str = "scaling.node.no_room_any";
    /// "The machine was not launched": a NodeClaim that is not launched.
    pub const NODE_LAUNCH: &str = "scaling.node.launch";
    /// "The machine runs, and it did not join the cluster": a NodeClaim whose machine did not join.
    pub const NODE_REGISTER: &str = "scaling.node.register";
    /// "The Node is there, and it is not ready for Pods": a NodeClaim whose Node is not ready for
    /// Pods.
    pub const NODE_INITIALIZE: &str = "scaling.node.initialize";
    /// "+{count} Pods": counted: the other Pods that wait, or that are missing.
    pub const MORE_PODS: &str = "scaling.more_pods";
    /// "{count} Pods": counted: what is affected.
    pub const PODS: &str = "scaling.pods";
    /// "The rollout of {target} is paused: it still gets new Pods, of its last version.": a line:
    /// the workload is paused.
    pub const PAUSED_ROLLOUT: &str = "scaling.paused_rollout";

    // The road under the chain: its title, the names of its steps, how each one stands.

    /// "The road": the section.
    pub const ROAD: &str = "scaling.road.title";
    /// "KEDA": the step where KEDA looks at its triggers.
    pub const STEP_KEDA: &str = "scaling.road.keda";
    /// "Workload": the step where the workload is found.
    pub const STEP_TARGET: &str = "scaling.road.target";
    /// "Metric": the step where the metric is read.
    pub const STEP_METRIC: &str = "scaling.road.metric";
    /// "Demand": the step where the number of Pods is worked out.
    pub const STEP_COUNT: &str = "scaling.road.count";
    /// "Bounds": the step of the minimum and the maximum.
    pub const STEP_BOUNDS: &str = "scaling.road.bounds";
    /// "Pace": the step of the behaviour.
    pub const STEP_PACE: &str = "scaling.road.pace";
    /// "Creation": the step where the Pods are created.
    pub const STEP_CREATE: &str = "scaling.road.create";
    /// "Room": the step where each Pod finds a Node.
    pub const STEP_ROOM: &str = "scaling.road.room";
    /// "Passed": what a screen reader says of a step.
    pub const MARK_PASSED: &str = "scaling.mark.passed";
    /// "Blocks here": what a screen reader says of a step.
    pub const MARK_BLOCKS: &str = "scaling.mark.blocks";
    /// "Under way": what a screen reader says of a step.
    pub const MARK_WAITS: &str = "scaling.mark.waits";
    /// "Not known": a step that could not be read.
    pub const UNKNOWN: &str = "scaling.step.unknown";
    /// "Not reached": a step after the one that stops the autoscaler.
    pub const NOT_REACHED: &str = "scaling.step.not_reached";
    /// "{count} triggers read": counted: the triggers KEDA reads.
    pub const KEDA_READ: &str = "scaling.step.keda_read";
    /// "They see no work to do": under it, when none of them is active.
    pub const KEDA_IDLE: &str = "scaling.step.keda_idle";
    /// "Told not to remove Pods": under it, when KEDA is told not to remove Pods.
    pub const KEDA_PAUSED_IN: &str = "scaling.step.keda_paused_in";
    /// "Paused": KEDA paused.
    pub const KEDA_PAUSED: &str = "scaling.step.keda_paused";
    /// "Held at {count} Pods": counted: under it, the number it is held at.
    pub const KEDA_HELD: &str = "scaling.step.keda_held";
    /// "Told not to add Pods": KEDA told not to add Pods.
    pub const KEDA_PAUSED_OUT: &str = "scaling.step.keda_paused_out";
    /// "{kind} not ready": a ScaledObject that is not ready.
    pub const KEDA_NOT_READY: &str = "scaling.step.keda_not_ready";
    /// "{count} triggers out of {total} fail": counted by those that fail: the triggers.
    pub const KEDA_FAILS: &str = "scaling.step.keda_fails";
    /// "In fallback": KEDA in fallback.
    pub const KEDA_FALLBACK: &str = "scaling.step.keda_fallback";
    /// "In fallback: {count} Pods, whatever the triggers say": counted: under it, the number of
    /// Pods.
    pub const KEDA_FALLBACK_AT: &str = "scaling.step.keda_fallback_at";
    /// "{count} Pods asked for, {ready}": counted by those asked for: the Pods of the workload,
    /// `{ready}` being [`TARGET_READY`].
    pub const TARGET_READ: &str = "scaling.step.target_read";
    /// "{count} ready": counted.
    pub const TARGET_READY: &str = "scaling.step.target_ready";
    /// "Does not exist": the workload is not there.
    pub const TARGET_MISSING: &str = "scaling.step.target_missing";
    /// "The autoscaler cannot read it": the autoscaler cannot read it.
    pub const TARGET_UNREAD: &str = "scaling.step.target_unread";
    /// "Its selector cannot be used": its selector cannot be used.
    pub const TARGET_SELECTOR: &str = "scaling.step.target_selector";
    /// "Another autoscaler on the same Pods": another autoscaler on the same Pods.
    pub const TARGET_SHARED: &str = "scaling.step.target_shared";
    /// "Scaled to 0, which turns the autoscaler off": a workload at 0.
    pub const TARGET_OFF: &str = "scaling.step.target_off";
    /// "{metric} is read": one metric.
    pub const METRIC_READ: &str = "scaling.step.metric_read";
    /// "{count} metrics read": counted: several metrics.
    pub const METRICS_READ: &str = "scaling.step.metrics_read";
    /// "Read by KEDA": the metrics come from KEDA.
    pub const METRIC_KEDA: &str = "scaling.step.metric_keda";
    /// "Container {container} has no {resource} request": a container without a request.
    pub const METRIC_REQUEST: &str = "scaling.step.metric_request";
    /// "A percentage is counted on the request": under it.
    pub const METRIC_REQUEST_WHY: &str = "scaling.step.metric_request_why";
    /// "{api} is not installed": no API serves the metric.
    pub const METRIC_API_MISSING: &str = "scaling.step.metric_api_missing";
    /// "{api} does not answer": the API does not answer.
    pub const METRIC_API_DOWN: &str = "scaling.step.metric_api_down";
    /// "{metric} is not read": one metric that is not read.
    pub const METRIC_UNREAD: &str = "scaling.step.metric_unread";
    /// "Its metrics are not read": metrics that are not read.
    pub const METRICS_UNREAD: &str = "scaling.step.metrics_unread";
    /// "{now} for a target of {target}": a metric against its target.
    pub const COUNT_AGAINST: &str = "scaling.step.count_against";
    /// "It would take {count} Pods": counted: under it, more Pods than there are.
    pub const COUNT_NEEDS: &str = "scaling.step.count_needs";
    /// "{count} Pods would do": counted: under it, fewer Pods than there are.
    pub const COUNT_FEWER: &str = "scaling.step.count_fewer";
    /// "One Pod fewer would be too few": under it, when the number is rounded up.
    pub const COUNT_ROUNDS: &str = "scaling.step.count_rounds";
    /// "The gap is under the tolerance of {tolerance}": under it, a gap under the tolerance.
    pub const COUNT_TOLERATED: &str = "scaling.step.count_tolerated";
    /// "{count} Pods, the fallback number": counted: KEDA in fallback.
    pub const COUNT_FALLBACK: &str = "scaling.step.count_fallback";
    /// "{count} Pods asked for": counted: a metric without its numbers.
    pub const COUNT_ASKED: &str = "scaling.step.count_asked";
    /// "No answer from the controller yet": an autoscaler without a status.
    pub const COUNT_NO_ANSWER: &str = "scaling.step.count_no_answer";
    /// "Between {minimum} and {count} Pods": counted by the maximum.
    pub const BOUNDS_BETWEEN: &str = "scaling.step.bounds_between";
    /// "Maximum of {maximum} reached": the maximum is reached.
    pub const BOUNDS_MAXIMUM: &str = "scaling.step.bounds_maximum";
    /// "It goes no lower: {minimum} is its minimum": under the bounds: it does not go down.
    pub const BOUNDS_MINIMUM: &str = "scaling.step.bounds_minimum";
    /// "Nothing holds it back": nothing of the behaviour holds it.
    pub const PACE_FREE: &str = "scaling.step.pace_free";
    /// "Told never to add Pods": selectPolicy Disabled.
    pub const PACE_OFF: &str = "scaling.step.pace_off";
    /// "Held by its rules": held by its policies.
    pub const PACE_POLICY: &str = "scaling.step.pace_policy";
    /// "Waits {duration} before it adds Pods": held by its window.
    pub const PACE_WINDOW: &str = "scaling.step.pace_window";
    /// "Up to {paces}": under it: what it may add at once.
    pub const PACE_UP_TO: &str = "scaling.step.pace_up_to";
    /// "{count} Pods": counted: one of them, a number of Pods.
    pub const PACE_PODS: &str = "scaling.step.pace_pods";
    /// "twice as many": one of them, 100 %.
    pub const PACE_DOUBLE: &str = "scaling.step.pace_double";
    /// "{percent} more": one of them, a percentage.
    pub const PACE_PERCENT: &str = "scaling.step.pace_percent";
    /// "{first} or {second}": between two of them.
    pub const PACE_OR: &str = "scaling.step.pace_or";
    /// "{what} every {duration}": how often.
    pub const PACE_EVERY: &str = "scaling.step.pace_every";
    /// "It does not go down: that is turned off": under it: the scale-down is off.
    pub const PACE_DOWN_OFF: &str = "scaling.step.pace_down_off";
    /// "It goes down once the metric stays low for {duration}": under it: the window of the
    /// scale-down.
    pub const PACE_DOWN_WINDOW: &str = "scaling.step.pace_down_window";
    /// "{count} Pods created out of {wanted}": counted by those created: the Pods.
    pub const CREATE_READ: &str = "scaling.step.create_read";
    /// "{count} Pods missing out of {wanted}": counted: the Pods that are refused.
    pub const CREATE_REFUSED: &str = "scaling.step.create_refused";
    /// "The new number of Pods is refused": the new number is refused.
    pub const CREATE_NUMBER: &str = "scaling.step.create_number";
    /// "Refused by {what}": counted by the Pods that are refused: under it: what refuses them.
    pub const CREATE_BY: &str = "scaling.step.create_by";
    /// "The cluster refuses them": counted by those Pods: under it, for a reason the app does not
    /// name.
    pub const CREATE_CLUSTER: &str = "scaling.step.create_cluster";
    /// "Waits for {pod}": a StatefulSet waits for a Pod.
    pub const CREATE_WAITS: &str = "scaling.step.create_waits";
    /// "Every Pod has a Node": every Pod has a Node.
    pub const ROOM_PASSED: &str = "scaling.step.room_passed";
    /// "{count} Pods without a Node": counted: the Pods without a Node.
    pub const ROOM_MISSING: &str = "scaling.step.room_missing";

    // Whether something adds a Node.

    /// "Karpenter": what adds Nodes.
    pub const KARPENTER: &str = "scaling.scaler.karpenter";
    /// "the cluster-autoscaler": what adds Nodes.
    pub const CLUSTER_AUTOSCALER: &str = "scaling.scaler.cluster";
    /// "A new Node is on its way": a Node is on its way.
    pub const NEW_COMING: &str = "scaling.new.coming";
    /// "A new Node was asked for, and its machine is not launched": a Node that is not launched.
    pub const NEW_LAUNCH: &str = "scaling.new.launch";
    /// "A new Node was asked for, and its machine did not join the cluster": a machine that did not
    /// join.
    pub const NEW_REGISTER: &str = "scaling.new.register";
    /// "A new Node is there, and it is not ready for Pods": a Node that is not ready for Pods.
    pub const NEW_INITIALIZE: &str = "scaling.new.initialize";
    /// "No new Node: {scaler} finds none that suits this Pod": no group of Nodes would help.
    pub const NEW_REFUSED: &str = "scaling.new.refused";
    /// "No new Node: the NodePools of Karpenter are at their limit": every NodePool is full.
    pub const NEW_FULL_POOLS: &str = "scaling.new.full_pools";
    /// "No new Node: the groups of the cluster-autoscaler are at their maximum": every group of the
    /// cluster-autoscaler is full.
    pub const NEW_FULL_GROUPS: &str = "scaling.new.full_groups";
    /// "This cluster has {scaler}: it says nothing of this Pod": there is one, and it says nothing
    /// of the Pod.
    pub const NEW_SILENT: &str = "scaling.new.silent";
    /// "The app sees nothing that adds Nodes. A managed cluster can keep its autoscaler out of
    /// sight.": the app sees none.
    pub const NEW_NOT_SEEN: &str = "scaling.new.not_seen";
    /// "Whether something adds a Node could not be read": what would tell it could not be read.
    pub const NEW_UNREAD: &str = "scaling.new.unread";
    /// "Room on the Nodes": the section of the reasons of the scheduler.
    pub const ROOM_TITLE: &str = "scaling.room.title";
    /// "{count} Nodes out of {total}": counted by those the reason is about: Nodes.
    pub const ROOM_NODES: &str = "scaling.room.nodes";
    /// "{count} Nodes": counted: Nodes, when the cluster does not say how many it looked at.
    pub const ROOM_NODES_ONLY: &str = "scaling.room.nodes_only";
    /// "The Pod": a reason that is about the Pod itself.
    pub const ROOM_POD: &str = "scaling.room.pod";
    /// "New Node": the section of what adds a Node.
    pub const NODE_TITLE: &str = "scaling.room.node_title";
    /// "Group": a group of Nodes of the cluster-autoscaler.
    pub const GROUP: &str = "scaling.room.group";
    /// "{count} groups": counted: groups of Nodes a reason is about.
    pub const GROUPS: &str = "scaling.room.groups";
    /// "{resource} {used} of {limit}": a limit of a NodePool.
    pub const GROUP_LIMIT: &str = "scaling.room.group_limit";
    /// "{count} Nodes of {maximum}" (counted): the Nodes of a group and its maximum.
    pub const GROUP_NODES: &str = "scaling.room.group_nodes";

    // Why a Node is of no use to a Pod.

    /// "Not enough CPU left": a Node.
    pub const REASON_CPU: &str = "scaling.reason.cpu";
    /// "Not enough memory left": a Node.
    pub const REASON_MEMORY: &str = "scaling.reason.memory";
    /// "Not enough {detail} left": a Node.
    pub const REASON_RESOURCE: &str = "scaling.reason.resource";
    /// "It already has the most Pods it can hold": a Node.
    pub const REASON_PODS: &str = "scaling.reason.pods";
    /// "Taint the Pod does not tolerate: {detail}": a Node.
    pub const REASON_TAINT: &str = "scaling.reason.taint";
    /// "A taint the Pod does not tolerate": a Node, when the cluster does not name the taint.
    pub const REASON_TAINT_ANY: &str = "scaling.reason.taint_any";
    /// "Not one the Pod asks for (node selector or affinity)": a Node.
    pub const REASON_NODE_AFFINITY: &str = "scaling.reason.node_affinity";
    /// "The Pod wants to be near other Pods that are not there": a Node.
    pub const REASON_POD_AFFINITY: &str = "scaling.reason.pod_affinity";
    /// "The Pod keeps away from a Pod that is there (anti-affinity)": a Node.
    pub const REASON_POD_ANTI_AFFINITY: &str = "scaling.reason.pod_anti_affinity";
    /// "The Pods would not be spread as asked (topology spread)": a Node.
    pub const REASON_SPREAD: &str = "scaling.reason.spread";
    /// "Cordoned: it takes no new Pod": a Node.
    pub const REASON_CORDONED: &str = "scaling.reason.cordoned";
    /// "The volume of the Pod is in another zone": a Node.
    pub const REASON_VOLUME_ZONE: &str = "scaling.reason.volume_zone";
    /// "No volume there suits the claim of the Pod": a Node.
    pub const REASON_VOLUME_MISSING: &str = "scaling.reason.volume_missing";
    /// "It already has the most volumes it can hold": a Node.
    pub const REASON_VOLUME_LIMIT: &str = "scaling.reason.volume_limit";
    /// "Its claim is not ready": a Pod.
    pub const REASON_CLAIM: &str = "scaling.reason.claim";
    /// "The port of the host is taken": a Node.
    pub const REASON_PORT: &str = "scaling.reason.port";
    /// "At its maximum": a group of Nodes.
    pub const REASON_GROUP_MAXIMUM: &str = "scaling.reason.group_maximum";
    /// "The last try failed: it waits before the next one": a group of Nodes.
    pub const REASON_GROUP_BACKOFF: &str = "scaling.reason.group_backoff";
    /// "Not ready": a group of Nodes.
    pub const REASON_GROUP_NOT_READY: &str = "scaling.reason.group_not_ready";
    /// "The limit of the whole cluster is reached": the whole cluster.
    pub const REASON_CLUSTER_LIMIT: &str = "scaling.reason.cluster_limit";

    // The other sections: the metrics, a quota, the triggers of KEDA.

    /// "Metrics": the section of several metrics.
    pub const METRICS_TITLE: &str = "scaling.metrics.title";
    /// "+{count} metrics": counted: those not shown.
    pub const METRICS_MORE: &str = "scaling.metrics.more";
    /// "Quota": the section of a ResourceQuota.
    pub const QUOTA_TITLE: &str = "scaling.quota.title";
    /// "{used} used out of {limit}": what is used of it.
    pub const QUOTA_USED: &str = "scaling.quota.used";
    /// "+{requested} per Pod": what one Pod asks for.
    pub const QUOTA_ASKS: &str = "scaling.quota.asks";
    /// "Triggers": the section of the triggers.
    pub const TRIGGERS_TITLE: &str = "scaling.triggers.title";
    /// "+{count} triggers": counted: those not shown.
    pub const TRIGGERS_MORE: &str = "scaling.triggers.more";
    /// "Access by TriggerAuthentication {name}": under a trigger: the TriggerAuthentication it
    /// names.
    pub const TRIGGER_AUTH: &str = "scaling.triggers.authentication";
    /// "Read": a trigger KEDA reads.
    pub const TRIGGER_READ: &str = "scaling.triggers.read";
    /// "{count} failures in a row": counted: its failures in a row.
    pub const TRIGGER_FAILS: &str = "scaling.triggers.fails";
    /// "The settings of a trigger can hold a secret: the app does not show them.": under them.
    pub const TRIGGERS_NOTE: &str = "scaling.triggers.note";
}

/// Every key of [`keys`]; a counted key without its suffix.
pub const ALL_KEYS: &[&str] = &[
    keys::READING,
    keys::HEADING,
    keys::NOTHING,
    keys::TITLE_PAUSED_AT,
    keys::TITLE_PAUSED,
    keys::TITLE_PAUSED_OUT,
    keys::TITLE_NOT_READY,
    keys::TITLE_TRIGGERS,
    keys::TITLE_TRIGGER_FALLBACK,
    keys::TITLE_FALLBACK_AT,
    keys::TITLE_FALLBACK,
    keys::TITLE_TARGET_MISSING,
    keys::TITLE_TARGET_UNREAD,
    keys::TITLE_SELECTOR,
    keys::TITLE_SHARED,
    keys::TITLE_SHARED_LEAD,
    keys::TITLE_OFF,
    keys::TITLE_NO_ANSWER,
    keys::TITLE_REQUEST,
    keys::TITLE_API_MISSING,
    keys::TITLE_API_DOWN,
    keys::TITLE_METRIC,
    keys::TITLE_METRICS,
    keys::TITLE_MAXIMUM_WANTS,
    keys::TITLE_MAXIMUM,
    keys::TITLE_UP_OFF,
    keys::TITLE_POLICY,
    keys::TITLE_WINDOW,
    keys::TITLE_UPDATE_REFUSED,
    keys::TITLE_QUOTA,
    keys::TITLE_QUOTA_NEEDS,
    keys::TITLE_LIMIT_RANGE,
    keys::TITLE_POD_SECURITY,
    keys::TITLE_WEBHOOK,
    keys::TITLE_ACCOUNT,
    keys::TITLE_REFUSED,
    keys::TITLE_WAITS,
    keys::TITLE_NEVER_STARTED,
    keys::TITLE_ROOM,
    keys::TITLE_ROOM_COMING,
    keys::TITLE_ROOM_STUCK,
    keys::TITLE_ROOM_FULL,
    keys::TITLE_ROOM_REFUSED,
    keys::TITLE_POD_ROOM,
    keys::TITLE_POD_ROOM_COMING,
    keys::TITLE_POD_ROOM_STUCK,
    keys::TITLE_POD_ROOM_FULL,
    keys::TITLE_POD_ROOM_REFUSED,
    keys::FINE_ENOUGH,
    keys::FINE_TOLERATED,
    keys::FINE_GROWING,
    keys::FINE_IDLE,
    keys::FINE_JOBS,
    keys::FINE_NOT_KNOWN,
    keys::FINE_CUT,
    keys::FINE_SHORT,
    keys::FINE_NOTHING,
    keys::OUTCOME_FINE,
    keys::OUTCOME_KEDA,
    keys::OUTCOME_GROWING,
    keys::OUTCOME_PARTIAL,
    keys::OUTCOME_CUT,
    keys::CUT,
    keys::OUTCOME_READ,
    keys::EDGE_DRIVES,
    keys::EDGE_DRIVEN,
    keys::EDGE_CREATES,
    keys::EDGE_CREATED,
    keys::EDGE_NODE,
    keys::EDGE_READS,
    keys::EDGE_REFUSED,
    keys::EDGE_NEEDS,
    keys::EDGE_WAITS,
    keys::EDGE_SHARES,
    keys::STATE_READY,
    keys::STATE_PODS,
    keys::STATE_FALLBACK,
    keys::STATE_PAUSED,
    keys::STATE_NOT_READY,
    keys::STATE_LIMIT,
    keys::NODE_WANTS,
    keys::NODE_SCALER_WANTS,
    keys::NODE_ANNOTATED,
    keys::NODE_NOT_READY,
    keys::NODE_TRIGGER,
    keys::NODE_TRIGGERS,
    keys::NODE_FALLBACK,
    keys::NODE_TARGET_MISSING,
    keys::NODE_TARGET_UNREAD,
    keys::NODE_SELECTOR,
    keys::NODE_SHARED,
    keys::NODE_OFF,
    keys::NODE_NO_ANSWER,
    keys::NODE_REQUEST,
    keys::NODE_API_MISSING,
    keys::NODE_API_DOWN,
    keys::NODE_METRIC,
    keys::NODE_METRIC_LEAD,
    keys::NODE_MAXIMUM,
    keys::NODE_PACE,
    keys::NODE_UPDATE_REFUSED,
    keys::NODE_QUOTA,
    keys::NODE_QUOTA_NEEDS,
    keys::NODE_POD_SECURITY,
    keys::NODE_WEBHOOK,
    keys::NODE_ACCOUNT,
    keys::NODE_REFUSED,
    keys::NODE_HOLDS,
    keys::NODE_NEVER_STARTED,
    keys::NODE_POOL_FULL,
    keys::NODE_NO_ROOM,
    keys::NODE_NO_ROOM_ANY,
    keys::NODE_LAUNCH,
    keys::NODE_REGISTER,
    keys::NODE_INITIALIZE,
    keys::MORE_PODS,
    keys::PODS,
    keys::PAUSED_ROLLOUT,
    keys::ROAD,
    keys::STEP_KEDA,
    keys::STEP_TARGET,
    keys::STEP_METRIC,
    keys::STEP_COUNT,
    keys::STEP_BOUNDS,
    keys::STEP_PACE,
    keys::STEP_CREATE,
    keys::STEP_ROOM,
    keys::MARK_PASSED,
    keys::MARK_BLOCKS,
    keys::MARK_WAITS,
    keys::UNKNOWN,
    keys::NOT_REACHED,
    keys::KEDA_READ,
    keys::KEDA_IDLE,
    keys::KEDA_PAUSED_IN,
    keys::KEDA_PAUSED,
    keys::KEDA_HELD,
    keys::KEDA_PAUSED_OUT,
    keys::KEDA_NOT_READY,
    keys::KEDA_FAILS,
    keys::KEDA_FALLBACK,
    keys::KEDA_FALLBACK_AT,
    keys::TARGET_READ,
    keys::TARGET_READY,
    keys::TARGET_MISSING,
    keys::TARGET_UNREAD,
    keys::TARGET_SELECTOR,
    keys::TARGET_SHARED,
    keys::TARGET_OFF,
    keys::METRIC_READ,
    keys::METRICS_READ,
    keys::METRIC_KEDA,
    keys::METRIC_REQUEST,
    keys::METRIC_REQUEST_WHY,
    keys::METRIC_API_MISSING,
    keys::METRIC_API_DOWN,
    keys::METRIC_UNREAD,
    keys::METRICS_UNREAD,
    keys::COUNT_AGAINST,
    keys::COUNT_NEEDS,
    keys::COUNT_FEWER,
    keys::COUNT_ROUNDS,
    keys::COUNT_TOLERATED,
    keys::COUNT_FALLBACK,
    keys::COUNT_ASKED,
    keys::COUNT_NO_ANSWER,
    keys::BOUNDS_BETWEEN,
    keys::BOUNDS_MAXIMUM,
    keys::BOUNDS_MINIMUM,
    keys::PACE_FREE,
    keys::PACE_OFF,
    keys::PACE_POLICY,
    keys::PACE_WINDOW,
    keys::PACE_UP_TO,
    keys::PACE_PODS,
    keys::PACE_DOUBLE,
    keys::PACE_PERCENT,
    keys::PACE_OR,
    keys::PACE_EVERY,
    keys::PACE_DOWN_OFF,
    keys::PACE_DOWN_WINDOW,
    keys::CREATE_READ,
    keys::CREATE_REFUSED,
    keys::CREATE_NUMBER,
    keys::CREATE_BY,
    keys::CREATE_CLUSTER,
    keys::CREATE_WAITS,
    keys::ROOM_PASSED,
    keys::ROOM_MISSING,
    keys::KARPENTER,
    keys::CLUSTER_AUTOSCALER,
    keys::NEW_COMING,
    keys::NEW_LAUNCH,
    keys::NEW_REGISTER,
    keys::NEW_INITIALIZE,
    keys::NEW_REFUSED,
    keys::NEW_FULL_POOLS,
    keys::NEW_FULL_GROUPS,
    keys::NEW_SILENT,
    keys::NEW_NOT_SEEN,
    keys::NEW_UNREAD,
    keys::ROOM_TITLE,
    keys::ROOM_NODES,
    keys::ROOM_NODES_ONLY,
    keys::ROOM_POD,
    keys::NODE_TITLE,
    keys::GROUP,
    keys::GROUPS,
    keys::GROUP_LIMIT,
    keys::GROUP_NODES,
    keys::REASON_CPU,
    keys::REASON_MEMORY,
    keys::REASON_RESOURCE,
    keys::REASON_PODS,
    keys::REASON_TAINT,
    keys::REASON_TAINT_ANY,
    keys::REASON_NODE_AFFINITY,
    keys::REASON_POD_AFFINITY,
    keys::REASON_POD_ANTI_AFFINITY,
    keys::REASON_SPREAD,
    keys::REASON_CORDONED,
    keys::REASON_VOLUME_ZONE,
    keys::REASON_VOLUME_MISSING,
    keys::REASON_VOLUME_LIMIT,
    keys::REASON_CLAIM,
    keys::REASON_PORT,
    keys::REASON_GROUP_MAXIMUM,
    keys::REASON_GROUP_BACKOFF,
    keys::REASON_GROUP_NOT_READY,
    keys::REASON_CLUSTER_LIMIT,
    keys::METRICS_TITLE,
    keys::METRICS_MORE,
    keys::QUOTA_TITLE,
    keys::QUOTA_USED,
    keys::QUOTA_ASKS,
    keys::TRIGGERS_TITLE,
    keys::TRIGGERS_MORE,
    keys::TRIGGER_AUTH,
    keys::TRIGGER_READ,
    keys::TRIGGER_FAILS,
    keys::TRIGGERS_NOTE,
];
