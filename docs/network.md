# What the app reads, sends and runs

This page lists every request the app sends and every program it runs. The short
version is in the [README](../README.md#what-it-wont-do-behind-your-back). Tests over
in-process fake API servers check these requests (for example, no request to `/api/v1/secrets` unless you open the
generic Secrets page). The opt-in kind tests check some of them on a local kind cluster,
for example that Secrets are listed and watched as metadata only; no managed cluster
was tried.

## Who is contacted

- **Only the Kubernetes API servers of your kubeconfig, your exec authentication
  plugins and, if you turn them on, the assistant server and GitHub for a new version.**
  The plugins are the ones your kubeconfig configures (for example `aws`,
  `gke-gcloud-auth-plugin`, `kubelogin`). They run as local processes, and whatever they
  contact to get you a token is their own traffic. Proxies are taken from your resolved
  environment: `HTTPS_PROXY`, `NO_PROXY` and the kubeconfig `proxy-url` are honoured.
- **The optional assistant contacts the one server you set up.** It is off until you
  enter a base URL, a model and an API key (⌘J, then "Set up…"). Then each question
  sends the following to `<base URL>/chat/completions`:
  - the question and the conversation of this context;
  - what the assistant read: lists the app holds, objects as YAML without Secret data,
    literal env values, the parameters of Argo CD sources and generators, the values of an
    analysis or the settings of a KEDA trigger, events, log lines, the "Why?"
    chain and the issues.

  "Save and test" in its settings sends one short request without cluster data. Secret
  values are never read for the assistant, and the values the app shows you are never
  sent. Text that looks like a token, a password or an API key (`sk-…`)
  is replaced with `[REDACTED]`; this is a heuristic. The key stays in the safe
  place of your system: the macOS Keychain, the keyring of your Linux desktop (the app
  talks to it over your session bus) or the Credential Manager of Windows. Where there is
  none, it can stay in memory until you quit. To the cluster the assistant sends only
  GETs, and it never writes: a delete or a port-forward it proposes goes through the usual
  dialog.
- **GitHub, for a new version, only if you ask.** Off until you turn on "Tell me about new
  versions" in the "⋯" menu. Then the app sends one
  `GET https://github.com/samytsb/kubetaro/releases/latest`, at once and later once every 24
  hours at most, while it is open on a context:
  - The request has no token, no identifier and no cookie, and says neither your version nor
    your system: its only header of its own is `User-Agent: kubetaro`. GitHub sees your IP
    address, or the one of your proxy, as for any page you open.
  - It is the public page and not the API: GitHub answers with an empty redirection to the
    latest release, so there is nothing to download, and the limit of the API (60 requests
    an hour for everyone behind one address) does not count. The redirection is not
    followed.
  - Only a version `vX.Y.Z` is read from the answer. The app compares it with its own, and
    builds the address of the page itself.
  - The time of the request is kept in `preferences.toml` before it leaves, also when the
    switch is turned off: restarting the app or turning the switch off and on sends nothing
    more that day. When that file cannot be written, nothing is sent.
  - No answer, a refusal or a limit (403, 429) leaves one line in the log, and the next try
    is the day after.

  Nothing is downloaded or installed. The page of the release opens in your browser, on a
  click only.
- **Nothing else.** No telemetry, no account, no crash upload. Logs and the diagnostic
  report stay on your machine; you preview and copy the report yourself, and the app
  never sends it. Signed automatic updates are planned and will be opt-in. Without
  opting in, the app makes no other outbound call.

## Your kubeconfig and Secrets

- **Your kubeconfig never leaves the machine,** and the app never writes it. It reads
  `--kubeconfig <file>` (repeatable), else `KUBECONFIG`, else `~/.kube/config`, merged
  as kubectl does. A context with `insecure-skip-tls-verify` shows a "TLS not verified"
  badge.
- **Secret values are not read by default.** Every Secret request the app sends on its
  own uses the metadata form:
  - The watches and the GET of a Secret you open use the metadata media types: the list
    form for a LIST, the object form for a WATCH or a GET.
  - The generic Secrets page asks for a `Table` with `includeObject=Metadata`. On a 406,
    or on an answer that is not a `Table`, it falls back to the metadata list form.
  - Any other answer ends the read, which is never retried as a full read.
- **Values only on your request.** "Show values" on a Secret, and its YAML tab, each
  send one `GET` of that one Secret in full (`Accept: application/json`). Your account's
  rights decide: on a 403 the values show the `kubectl auth can-i get secrets` command,
  and the YAML tab shows the metadata the app already holds, with a note. It sends no
  second GET: RBAC refuses `get secrets` whatever the `Accept`. The values stay in
  memory while the Secret is open; they go when you leave it, press "Hide", or the
  Secret changes.
- **Helm releases.** Helm keeps a release in Secrets, one per revision. The list and the
  history come from the labels of those Secrets, in metadata form. "Show content", or a
  click on a revision, sends one `GET` of the Secret of that revision in full, under the
  same rules as "Show values". Upgrading a release and rolling it back are done by your own
  `helm` ([below](#what-you-start-yourself)).
- **Where Secrets are watched.** Only in these namespaces:
  - the namespaces that contain ExternalSecrets;
  - the namespace of the selected Pod, or of the last "Why?" chain you asked for;
  - the namespace set on the kubeconfig context.

  All of these stay within the namespace cap (`namespace_cap` in `settings.toml`, 50 by
  default). The app never watches Secrets cluster-wide on its own initiative; its Secret
  counts come from those watches. ConfigMaps are watched, metadata only, in the same
  namespaces. The app sends no GET of a single Secret or ConfigMap unless you open it.
  The cluster-wide reads of Secrets are yours. Opening the generic Secrets page lists
  and watches their metadata in every namespace, in `Table` form. Opening the Helm
  releases does the same for the Secrets labelled `owner=helm`, in the metadata list form.
  Opening one Secret from elsewhere (a chain, a related object, a link, an issue, the palette, the
  assistant) does not open that page: its drawer opens over the screen shown and GETs
  that Secret alone, in metadata form, then again every 10 s while it is open. A namespace picked
  only filters those rows in the app; only when that list is refused (403) or too big
  to watch does the app list each namespace picked instead, still metadata only.
- **These reads are visible to your cluster's administrators.** `list`, `watch` and `get`
  requests on Secrets appear in the API server audit logs, like those of any other
  client, also when only metadata is requested. The requests the app sends itself (to
  the API servers and the assistant server) carry the user agent `kubetaro/<version>`.

## What the app sends on its own

The app sends these requests for as long as a context is connected, on any screen:

- **Core watches.** LIST and WATCH of:
  - Pods, ExternalSecrets and SecretStores (cluster-wide, or per namespace when that is
    refused: the context's namespace, then the namespaces picked for every list, then
    the other namespaces the app needs, within the namespace cap). A refused
    cluster-wide watch is tried again every 30 to 60 s while the per-namespace watches
    run (after a lost connection, first up to four times within
    about 15 s); once it lists, they stop. Each refused try is a 403 in the API server
    audit log;
  - ClusterSecretStores;
  - two filtered Event watches, `involvedObject.kind=ExternalSecret` then
    `type=Warning`. When either one is refused cluster-wide, Events are also watched per
    namespace, and the refused watch is tried again the same way.
- **Secret and ConfigMap metadata.** LIST and WATCH of their **metadata**, never their
  values, in the namespaces listed above.
- **Namespaces.** When discovery lists them, LIST and WATCH of the Namespaces in
  `Table` form (metadata only), cluster-wide, as a page of the generic browser does
  (above 5 000 rows a snapshot, not watched). The namespace token offers their names.
  While that list is refused (403), the token offers the namespaces the app already
  sees, and the list is tried again every 60 s for as long as the context is
  connected. Each refused try is a 403 in the API server audit log.
- **The overview readings.** These are cluster-wide `LIST`s, one at a time, one every
  15 s. The first pass over the twelve kinds goes one second apart, right after
  connecting. The two extra readings below come in it after the Nodes, the Deployments and
  the PersistentVolumeClaims, when the cluster serves them. When their kind appears later, its
  first reading comes about a second after the app found it.
  - **What is read for each kind:**
    - Nodes: `Table` pages. Every minute with cells only
      (`limit=500&includeObject=None`). With the full object (`includeObject=Object`) at
      the first reading (and the first one after a refusal), every minute up to 50 Nodes,
      and otherwise at most every 5 minutes when a new Node appeared, or once an hour.
      Only the name, the creation time, the zone label, the state and `allocatable` are
      kept.
    - Services and Endpoints: `Table` pages of cells only
      (`limit=500&includeObject=None`).
    - Deployments and PersistentVolumeClaims: `Table` pages with row metadata
      (`limit=500&includeObject=Metadata`). Of a Deployment, the number of its revision is
      kept too, for the page "What changed".
    - At most 10 pages for each of those kinds.
    - Ingresses, ConfigMaps, ServiceAccounts, Roles, RoleBindings, ClusterRoles and
      ClusterRoleBindings: counted with a metadata list (`limit=1`, read from
      `remainingItemCount`). They are read in pages of 500 only when the server does not
      give that count.
  - **How often:** Nodes and PersistentVolumeClaims every minute, Deployments every 2
    minutes, each other kind about every 6 minutes. That becomes 9 minutes when at least
    one of the two extra readings below is served.
  - **Two extra readings for the Issues screen,** when the cluster serves them: every 2
    minutes when only one is served, each every 4 minutes when both are:
    - Argo CD Applications (`includeObject=Metadata`). When the sync or the revision of an
      Application is not the one of the reading before, one more `GET` reads that
      Application, for the page "What changed": at most 10 after each reading, one after the
      other. Only the revisions, the times and the results of its syncs, whether each was
      automatic, and the namespace it deploys to are kept: not who started them, nor a
      message;
    - cert-manager Certificates (`includeObject=Object`; only the metadata, `notBefore`,
      `notAfter`, `renewalTime` and whether there is a `revision` are kept).
  - **When the server says no:**
    - A refused kind (403) is asked again only after skipping ten of its turns.
    - A count the server cannot answer in metadata form is not asked again until the
      next connection.
    - A kind that gets a 429 or a 5xx is asked again after the `Retry-After`, and a pause
      that doubles, up to 5 minutes. The other kinds keep their turns: one that always fails
      does not empty the Overview of the others. A server in trouble gets one failing request
      per kind and per pause at most, twelve of them one second apart after a connection.
    - Without any answer, no kind is asked before a pause that doubles the same way.
  - **The page "What changed" sends nothing.** It reads what the app recorded on this
    computer. The new versions come from the Pods that the app watches, never from a list
    or a watch of the ReplicaSets.
  - **Secrets are never among these readings.** The app's Secret count is the count of
    the namespace watches.
- **The CPU and memory used.** When discovery lists `metrics.k8s.io` (metrics-server), two
  GETs, `/apis/metrics.k8s.io/v1beta1/nodes` and `/apis/metrics.k8s.io/v1beta1/pods`,
  every 30 s, or every minute above 1 000 Pods.
  - When discovery does not list it, neither is sent. When discovery failed, one try tells.
  - While the cluster does not serve it, one GET of `/apis/metrics.k8s.io/v1beta1` every 5
    minutes (a few hundred bytes) tells whether it does now, so that a metrics-server
    installed or started later is found. It stops at the first answer.
  - When the Pods of every namespace are refused (403), they are read in the namespaces the
    app watches, one GET each (`/apis/metrics.k8s.io/v1beta1/namespaces/<ns>/pods`), at
    most about twelve requests a minute. A refused read is asked again after skipping ten
    of its turns.
  - A 429, a 5xx or no answer: the same pauses as for the overview readings, for the two
    lists together.
  - The numbers stay in memory, for an hour at most.
  - The past before that comes from your Prometheus, only if you pick one ([below](#what-you-start-yourself)).
- **Discovery and identity.** GETs for discovery and the server version, and one `POST`
  of a `SelfSubjectReview` per connection attempt, and one after each renewal of the
  credentials (every 5 s until the server answers), to learn who you are. The API server
  stores nothing for it.
  - Discovery is read again after you refresh a list or a page (`r`), once every 30 s at most;
    1, 5, 15 and 30 s after you created or deleted a CustomResourceDefinition, a ConstraintTemplate
    or an APIService in the app; and after a failure, 2 s later, then twice as long each time, 5
    minutes at most. It is one or two GETs (`/api` and `/apis`), or one per API group on a cluster
    older than Kubernetes 1.26. The CustomResourceDefinitions are never watched for it.
  - `/apis/external-secrets.io` is read once per connection, and at that same pace after a failure,
    until the cluster answers.
- **The ESO version, for the diagnostic report.** One metadata LIST per connection of
  the Deployments labelled `app.kubernetes.io/name=external-secrets`. It is
  cluster-wide, or in the `external-secrets` namespace when that is refused, with
  `limit=20` and labels only. It is skipped when discovery found no ESO API.
- **What the network cut.** When the network goes while an open page or an open object is being
  read, the same requests are sent again: every 30 s, three times at most, and once when the
  network is back.

## What you start yourself

- **A page of the generic browser.** It lists that kind in `Table` form across every
  namespace: pages of 500, then a WATCH below 5 000 rows. The namespaces picked for
  every list filter its rows in the app, with no new request. When the list of every
  namespace is refused (403) or above 5 000 rows (a snapshot), the app lists each
  namespace picked instead, one list per namespace, the same way. It keeps running 30 s after you leave
  the page. That includes the generic **Secrets** page, which lists and watches Secret
  **metadata** cluster-wide, never their values.
- **Opening an object.** The app GETs it (a Secret in metadata form only), unless it already
  watches it (a Pod, an ExternalSecret, a store, a Secret or a ConfigMap of a namespace it
  follows), and lists its Events
  (`fieldSelector=involvedObject.uid=…&limit=500`, then the next pages; a static Pod is named by its
  annotation `kubernetes.io/config.mirror`, as kubectl does; those of a Node are asked by
  `involvedObject.kind=Node,involvedObject.name=…`). Those of an object it
  watches are listed once the object has been open for 250 ms, and again when a watch brings one
  about it, 2 s apart at least. The Logs tab streams the logs of a Pod (`GET` of `pods/log`). For a
  Deployment, StatefulSet, DaemonSet, ReplicaSet, Job or Rollout it opens one such stream per Pod,
  20 at once at most, and one more for each Pod that joins or container that restarts
  while the tab reads; the Pods are those the app already watches, with no request to
  find them. The first 403 stops them all. The streams close when you leave the object or
  switch context. Opened from elsewhere (a chain, a
  related object, a link, an issue, the palette, the dashboard, the assistant), the
  object shows over its own list, so the app also lists and watches that kind as its
  page does (above), unless that page is already shown. A Secret is the exception: it
  opens over the screen shown, so no list of Secrets starts.
- **While the object is open.** The same two requests (the `GET` and the list of its Events) are
  sent again when the watch of its list says that it changed, 2 s apart at least. When no such
  watch runs (a Secret opened over another screen, a kind that has no list, or whose list is
  refused or too big to watch), or when the `GET` failed, they are sent every 10 s instead: about
  12 a minute, one after the other, and still in metadata form for a Secret. They stop when you
  leave the object, when it is gone (404), when it is refused (403) or too large, and while the app
  is offline.
- **Opening a Deployment** also reads its versions: one `GET` of the Deployment, then one
  `LIST` of the ReplicaSets of its namespace that match its own selector
  (`labelSelector=…&limit=100`, then the next pages). Both are sent again when the
  Deployment changes, 3 s apart at least, and stop when you leave it.
- **Opening a Rollout of Argo Rollouts** also reads its versions and its analyses, when a
  version comes or when its strategy names an analysis; otherwise nothing more is sent. One `GET`
  of the Rollout, then:
  - one `LIST` of the ReplicaSets of its versions
    (`labelSelector=rollouts-pod-template-hash in (…)&limit=200`), for their numbers and images;
  - one `LIST` of the AnalysisRuns of its version
    (`labelSelector=rollouts-pod-template-hash=…&limit=200`), only when its strategy names an
    analysis and the cluster serves them. Their arguments and the values they measured are
    dropped as they are read.
  - They are sent again when what the Rollout says of them changes, 3 s apart at least, and every
    10 s while an analysis runs. They stop when you leave it.
- **Opening an ApplicationSet of Argo CD** sends nothing more than for any object: its
  Applications and its steps are in its own status.
- **Opening a Service, an Ingress or an HTTPRoute** follows the way of a request, to say where
  it stops. The app sends nothing to the Service itself, nor to the Gateway.
  - A Service: one `GET` of it, one `LIST` of its EndpointSlices
    (`labelSelector=kubernetes.io/service-name=<service>&limit=500`), one `LIST` of the
    NetworkPolicies of its namespace (`limit=200`, only when it has a selector). An
    ExternalName sends the `GET` only.
  - An Ingress: one `GET` of it, one of its IngressClass (or one `LIST` of the classes,
    `limit=100`, when it names none), one per Service it sends to (10 at most), one of the
    metadata of each TLS Secret (10 at most: its name, never its contents), then the two
    `LIST`s above once for all its Services.
  - An HTTPRoute: one `GET` of it, one per Gateway it is attached to (3 at most), one of the
    GatewayClass of a Gateway only when no controller answered for that Gateway, one per
    Service it sends to (10 at most), then the two `LIST`s above once for each namespace of
    these Services. For each of these namespaces that is not its own, one `LIST` of the
    ReferenceGrants (`limit=200`). They are asked in the version of the Gateway API the
    cluster serves.
  - When a selector matches no Pod: one `LIST` of the Deployments and one of the StatefulSets
    of its namespace (`limit=500`), to know whether they are scaled to 0.
  - They are sent again when the Pods or the object change, 3 s apart at least, and every 30 s
    while something is wrong. They stop when you leave it, and what was refused is not asked
    again while it stays open.
- **Opening an object that is being deleted** reads what keeps it. An object nobody deleted costs
  nothing, and no list does. One `GET` of the object (of its metadata only for a Secret and a
  ConfigMap), then:
  - A Namespace: one `GET` of the APIService of each API its conditions say does not answer (5 at
    most), and one `LIST` of each kind they say remains (8 kinds at most, `limit=50`, metadata
    only).
  - A CustomResourceDefinition: one `LIST` of the objects of its kind (`limit=50`, metadata
    only).
  - A Pod: one `GET` of its Node.
  - A Deployment, a CronJob, a Rollout or a Certificate deleted in the foreground: one `LIST` of
    the kind it creates in its namespace (`limit=500`, metadata only).
  - They are sent again when the object changes, 3 s apart at least, and every 30 s while it is
    there. They stop when you leave it, and what was refused is not asked again while it stays
    open. There is no watch.
- **Opening a HorizontalPodAutoscaler, a ScaledObject, a ScaledJob, a Deployment, a StatefulSet, a
  ReplicaSet or a Rollout** follows the road of a scale-up, to say which step blocks. The app
  changes nothing, and asks the metrics to no one but the autoscaler that already read them.
  - An autoscaler: one `GET` of it, one of the workload it names, and one `LIST` of the
    autoscalers of its namespace (`limit=500`), to find another one of the same workload. When
    KEDA owns it, one `GET` of the ScaledObject.
  - A workload: one `GET` of it and the same `LIST`. When no autoscaler names it and the cluster
    serves KEDA, one `LIST` of the ScaledObjects of its namespace (`limit=500`): KEDA removes the
    autoscaler of one that is paused.
  - A ScaledObject: one `GET` of it, one of its autoscaler and one of its workload. A ScaledJob:
    one `GET`.
  - Only when a metric cannot be read: one `GET` of its APIService (`v1beta1.metrics.k8s.io`, or
    the one of the custom or the external metrics).
  - Only when a trigger of KEDA fails: one `LIST` of the Events of the ScaledObject or the
    ScaledJob (`fieldSelector=involvedObject.uid=<uid>&limit=100`). The metadata of a trigger,
    which can hold a connection string, is dropped with the answer; its values are taken out of
    every message shown. No TriggerAuthentication and no Secret is read.
  - Only when Pods are asked for and not created: one `LIST` of the Events of a StatefulSet, or
    of the ReplicaSets of the namespace (`limit=500`) for a Rollout or a paused Deployment.
  - Only when a Pod waits for room on a Node, for that one or from its own detail: one `LIST` of
    its Events, then, when the cluster serves Karpenter, one of the NodePools (`limit=50`) and
    one of the NodeClaims (`limit=200`), else one `GET` of the ConfigMap
    `kube-system/cluster-autoscaler-status`, of which only the groups of Nodes are kept. When
    several wait, only the one that waits for the longest is asked about.
  - They are sent again when the Pods or one of these objects change, 3 s apart at least, and
    every 30 s while an autoscaler drives the workload or something blocks. A workload that
    nothing drives and that lacks no Pod is read once. They stop when you leave it, and what was
    refused is not asked again while it stays open. There is no watch.
- **"Incident report…"** reads the last log lines of the container that fails: one `GET` of
  `pods/log` (`tailLines=200`, of the run before when the container was started again), and a
  second one of the current run only when the kubelet no longer has that one. It has 20 s, and
  stops when you close the dialog. With a Prometheus picked, the two GETs of the charts (below) are
  sent for that Pod too, once. The rest of the report is what the app holds already. The text
  leaves the app by your hand only: you copy it, or save it in your downloads folder.
- **"Prometheus history…", off until you pick a Service.** For each context on its own:
  - Opening the setting LISTs the Services of the cluster once, names and labels with their
    ports, in pages of 500, 10 pages at most, to propose those that look like a Prometheus.
  - Once you picked one, the charts of a Pod, a Node or a workload send two GETs, one for the
    CPU and one for the memory, to
    `/api/v1/namespaces/<ns>/services/<service>:<port>/proxy/api/v1/query_range` (with the
    path of your server before `/api/v1/query_range` when it has one). They go through the API
    server with your account, which needs `get` on `services/proxy`. The app never contacts
    the Prometheus itself, and has no address nor password for it.
  - The query holds the names of the object and its namespace. The API server writes it in its
    audit logs, and Prometheus may in its own.
  - They are sent when the charts show and when you pick a period, then again every 2 minutes
    for one hour, every 10 minutes for 24 hours and every hour for 7 days, and stop when you
    leave the object. An answer has 20 s and 1 MiB at most. After a failure they wait 2
    minutes, after a refusal 10.
  - **How full the volumes are.** While the list of the PersistentVolumeClaims or the detail of
    one shows, one GET to the same `query_range`, for the last 24 hours of the claims of the
    namespaces shown (of every namespace above 40): what the kubelets say of the bytes and of
    the inodes of each volume. It is sent again every 5 minutes, and stops when you leave the
    list. An answer has 20 s and 8 MiB at most. After a failure it waits 2 minutes, after a
    refusal 10. The detail of a claim sends one more for its curve, at the pace of the charts
    above. The queries hold the namespaces shown, and the name of the claim that is open. The
    kubelets are never asked through the Nodes.
  - **The volumes nearly full, for "Issues".** Once connected, then every 10 minutes while the
    context is open and whatever shows, one GET to the same `query_range` for the last minute: the
    volumes of the cluster that are 90 % full or more, and no other. It names no namespace and no
    object. An answer has 20 s and 8 MiB at most. After a failure it waits 2 minutes, after a
    refusal 10. "Turn off" in the setting stops it.
  - The numbers stay in memory. They are never written on disk nor given to the assistant, which
    reads in the list of the issues which claim is nearly full, without its numbers.
- **"Right-sizing".** Nothing before you open the page, and nothing at all without a Prometheus
  picked above. As it opens:
  - one LIST of the HorizontalPodAutoscalers, and one of the VerticalPodAutoscalers when the
    cluster serves them (`limit=500`, 20 pages at most each);
  - three GETs for a group of namespaces, one after the other, to
    `/api/v1/namespaces/<ns>/services/<service>:<port>/proxy/api/v1/query`, through the API
    server as above. A group is about 300 running containers and 40 namespaces at most. After 10
    groups it waits for you to press "Read the rest". The Prometheus works out the 7 days itself
    and answers one number per container, 4 MiB and 20 s at most;
  - the queries hold the names of the namespaces, never those of the workloads.
  - Unfolding a row sends one `GET` of that workload, to write its YAML.
  - Nothing is watched nor sent again by itself: only "Refresh", "Retry", "Read the rest" or a
    page opened more than an hour later. Leaving the page stops the reading. What it read stays in
    memory: never on disk, in a log, in the diagnostic report or for the assistant.
- **"Access rights".** The page LISTs the ClusterRoles, the Roles, the ClusterRoleBindings and
  the RoleBindings of the cluster (`GET /apis/rbac.authorization.k8s.io/v1/…?limit=500`, then
  the next pages: 20 at most for each, 60 s in all), and sends one `SelfSubjectReview`
  (`POST`, which creates nothing) for your name as RBAC has it.
  - It does so when the page asks its first question, when you press "Refresh", and for a
    question more than 5 minutes after the last reading. The other questions are answered in the
    app. Nothing is watched, and a reading stops when you leave the page.
  - When the Roles or the RoleBindings of the whole cluster are refused (403), it LISTs them in
    the namespaces picked, the one of the context and the one of the account, 10 at most.
  - It never reads a Secret to say who can. What it read stays in memory: never on disk, in a
    log, in the diagnostic report or for the assistant.
- **"Who can talk to whom".** Nothing before you pick an end, and nothing is ever sent between
  the Pods. For the namespaces of the two ends, each read once, it sends:
  - one LIST of the NetworkPolicies (`limit=500`), one `GET` of the Namespace for its labels, and
    one `GET` of the end itself when it is a Service, or a workload without a Pod;
  - when the cluster serves them, one LIST of the CiliumNetworkPolicies of each namespace and one
    of the CiliumClusterwideNetworkPolicies (`limit=500` each);
  - when the cluster serves other kinds of policy (AdminNetworkPolicy, those of Calico, Antrea,
    Istio, Amazon, Google and OVN), one LIST each with `limit=50`, to say how many there are and no
    more. Those of Istio are asked for in `istio-system` too;
  - one `GET` of one Pod of each end, for its addresses and to know whether it is on the network of
    its Node.
  - What was read answers the next questions for 5 minutes; "Refresh" reads it again. Nothing is
    watched, and a reading stops when you leave the page. It stays in memory: never on disk, in a
    log, in the diagnostic report or for the assistant.
- **"Before an upgrade".** Opening the page sends GETs only, in pages of 500, 40 at most and 60 s
  for each list:
  - `/version`, the discovery (`/apis`), the Nodes, the Pods, the PodDisruptionBudgets, the
    Deployments, the StatefulSets, the PersistentVolumes, the two kinds of admission webhook
    configurations, then the EndpointSlices of the Services behind those that refuse what they
    cannot check (50 Services at most).
  - The metadata alone of the objects of each API version that is about to go away, asked for in
    a version that stays. The metadata alone of the Secrets with `labelSelector=owner=helm`, to count
    the releases: it shows as `list` on Secrets in the audit logs.
  - `/metrics` of the API server, read line by line, to its counter of the calls to the deprecated
    APIs and no further, within 128 MiB and 60 s. Nothing else of it is kept.
  - It does so when the page opens, when you press "Read the cluster again" and when you open it or
    pick a target more than 5 minutes after the last reading. Nothing is watched, and a reading stops
    when you leave the page.
  - "Read the manifests" sends one full `GET` of the Secret of the last revision of each release, 4
    at a time, 500 at most. The app keeps the `apiVersion` and the `kind` of the objects of the
    manifest, and drops the rest, values included.
  - What it read stays in memory: never on disk, in a log, in the diagnostic report or for the
    assistant. The names leave the app when you copy the page.
- **"Scan results", and the tab "Scans" of a workload.** Only when the cluster serves the reports of
  Trivy Operator or of a policy engine: otherwise nothing is sent. GETs only, all to your cluster.
  - Opening the page sends a LIST of `vulnerabilityreports` of `aquasecurity.github.io`, asked for as a
    `Table`, without the objects, in pages of 500, 40 at most and 60 s. With namespaces picked, the list
    is sent in each of them, 4 at a time.
  - Then one `GET` of each whole report it reads by itself: 20 at most, 4 at a time, 8 MiB each. The
    button sends the next ones, and unfolding an image sends its own.
  - The tab of a workload sends in its namespace a LIST of each kind of report the cluster serves (the one
    above and those of "Compliance"), then a `GET` of the reports of its containers and of its rules.
  - It does so when the page or the tab opens, when you press "Read the reports again" and when you
    open it more than 5 minutes after the last reading. Nothing is watched, and a reading stops when
    you leave.
  - `exposedsecretreports` and `clusterexposedsecretreports` are never asked for, by this page or by
    any other part of the app, the assistant included.
  - Nothing is sent to Trivy, to Kyverno or to a vulnerability database. A link to one of those
    opens in your browser, and only when you click it.
  - What it read stays in memory: never on disk, in a log, in the diagnostic report or for the
    assistant. It leaves the app when you copy the page.
- **"Compliance".** Only when the cluster serves the rules of Kyverno or of Gatekeeper, or reports about
  rules: otherwise nothing is sent. All to your cluster, GETs only until you confirm a change.
  - Opening the page sends a LIST of each kind of rule it serves: the policies of `kyverno.io` and of
    `policies.kyverno.io`, their `policyexceptions`, the `constrainttemplates` of
    `templates.gatekeeper.sh`, and each kind of `constraints.gatekeeper.sh`, 200 at most. They are whole
    objects, in pages of 500, 40 at most and 60 s for each, 4 lists at a time. With namespaces picked, what
    lives in a namespace is listed in each of them.
  - It also sends a LIST of the Deployments with the label of each engine, to know its version, whether its
    parts run and whether Kyverno takes exceptions.
  - Beside them, a LIST of each kind of report about rules: `configauditreports` of
    `aquasecurity.github.io`, `policyreports` and `clusterpolicyreports` of `wgpolicyk8s.io`, the same of
    `openreports.io`, as a `Table` and with the limits of "Scan results". Then one `GET` of each whole report
    it reads by itself: 100 with broken rules and 40 others at most, for the policies and for the checks of
    Trivy apart. The button sends the next ones.
  - It does so when the page opens, when you press "Read the rules again" and when you open it more than 5
    minutes after the last reading. The rules alone are read again after a change. Nothing is watched, and a
    reading stops when you leave.
  - The mode and the exceptions: one `GET` of the rule when the popup opens (and, for an exception of Kyverno,
    a LIST of its Deployments), the same again when you confirm, then one change. It is a `PATCH` of the
    rule for its mode and for an exception of Gatekeeper, and a `POST` of one `PolicyException` for Kyverno. It
    carries the uid and the `resourceVersion` that were read. Nothing is sent twice.
  - The models of rules are in the app: none is downloaded.
  - What it read stays in memory: never on disk, in a log, in the diagnostic report or for the
    assistant. It leaves the app when you copy the page.
- **"Compare".** For each of the two namespaces you choose, the page sends GETs only, in pages of
  500, 40 at most and 60 s for each list:
  - the namespace itself, then a LIST in it of the Deployments, the StatefulSets, the DaemonSets, the
    CronJobs, the Ingresses, the Services, the ConfigMaps, the HorizontalPodAutoscalers and, when the
    cluster has them, the ExternalSecrets (`/apis/external-secrets.io` says so);
  - the Secrets as a `Table` with `includeObject=None`: their name, their type and their age, without
    their content, their labels or their annotations. The metadata alone of the ones with
    `labelSelector=owner=helm`, for the releases. Both show as `list` on Secrets in the audit logs.
  - It does so when the page has its two sides, when you press "Read both sides again" and when you open
    it more than 5 minutes after the last reading. Nothing is watched, and a reading stops when you
    leave the page.
  - **Another cluster** of your kubeconfig is contacted when you press "Read and compare" (or
    "Retry", or "Read both sides again" once it was read), never when you only choose it. The app runs
    its exec plugin, if you approved it as for any context, sends one `SelfSubjectReview` (`POST`,
    which creates nothing) for the name of your account, then the same GETs in one namespace. It then
    closes the connection. The cluster you have open stays as it was. When that one is not
    connected, nothing is sent to the other: neither then, nor once it is back. When it fails during
    the reading, the reading ends.
  - What it read stays in memory: never on disk, in a log, in the diagnostic report or for the
    assistant. The names leave the app when you copy the page, and never a value it does not show.
- **"All my clusters".** Choosing the clusters of the page, starting the app and opening the page contact
  nothing. "Read", "Read again", "Retry" and "Read them all" contact the clusters they name, once each:
  - the app runs the exec plugin of the context, if you approved it as for any context, one login at a
    time, and sends one `SelfSubjectReview` (`POST`, which creates nothing) for the name of your account;
  - then GETs only: `/version`, `/apis/external-secrets.io` and the version of it that the app reads,
    `/apis/argoproj.io/v1alpha1` and `/apis/cert-manager.io/v1`; a LIST of the Pods, of the ExternalSecrets and their stores, of the
    Events with `involvedObject.kind=ExternalSecret` and of those with `type=Warning`; the metadata of the
    Namespaces; the Nodes, the Deployments, the PersistentVolumeClaims, the Applications and the
    Certificates as a `Table`. Those that are refused in the whole cluster are asked for in a few
    namespaces: the one of the context, those of your settings and those that hold ExternalSecrets;
  - **the metadata alone of the Secrets and the ConfigMaps**, never their content, only in the
    namespaces of a problem that could come from one. Both show as `list` in the audit logs.
  - Pages of 500, 40 at most and 60 s for each list (10 for a `Table`, 30 s each), 4 lists at a time,
    120 s in all, two clusters at a time. The app then closes the connection. Nothing is watched, and
    nothing is read again by itself. Leaving the page stops what is being read.
  - What it read stays in memory: never on disk, in a log, in the diagnostic report or for the
    assistant. Only the names of the contexts you chose are kept, in `preferences.toml`.
- **The Helm releases.** The page LISTs, then WATCHes, the metadata of the Secrets with
  `labelSelector=owner=helm`, in every namespace. When that is refused (403), it does so
  in each namespace whose Secrets the app already watches, or in each one you pick.
  Opening a release sends one more metadata LIST, `labelSelector=owner=helm,name=<release>`
  in its namespace, again each time the release changes. All of them show as `list` and
  `watch` on Secrets in the audit logs.
- **Upgrading and rolling back a Helm release.** The page of either one reads the Secrets of
  the revisions it compares, with one full `GET` each: the last one, and the one to go back
  to. Then:
  - **"See what changes"** runs `helm upgrade --dry-run=server`, which asks the API server but
    changes nothing;
  - after you confirm, the app sends one more metadata LIST of the revisions of that release,
    to check that nothing moved, then runs `helm upgrade` or `helm rollback`. What follows is
    asked by Helm, not by the app: it reads and writes the objects of the chart and the
    Secrets of the release, with the rights of your account.
- **"Show values", the YAML tab of a Secret and the content of a Helm release.** Each
  sends one `GET` of that one Secret in full. With the two pages above, these are the only
  full Secret reads, and nothing asks for them but you. There is no confirmation dialog:
  your account's rights decide.
- **Exec.** `s` on a Pod asks where to open a shell, then:
  - **"Open the shell"** opens it in the app, which sends one
    `GET …/pods/<pod>/exec?container=…&command=…&stdin=true&stdout=true&tty=true` that
    becomes a WebSocket (`v5.channel.k8s.io`, or `v4.channel.k8s.io` before
    Kubernetes 1.29), on a connection of its own, open until the shell ends. The keys you
    type, the text of the program, the size of the terminal and a ping every 15 s go
    through it. The API server checks `get` on `pods/exec`, and `create` too since
    Kubernetes 1.35. There is no retry and no reconnection. The connection closes when you
    close the tab, on a context switch and at quit.
  - **"In my terminal"** opens `kubectl exec` in your system terminal. That request is
    kubectl's, not the app's.
  - What a shell of the app shows and what you type stay in memory, 5 000 lines at most:
    never in a log, a file, the diagnostic report or the assistant. The log has one line
    when a shell opens and one when it ends: the context, the Pod, the container, the
    program, why it ended.
- **A debug container.** "Debug container…", for a container whose image has no shell, opens a
  dialog, which sends one `GET` of the Pod. Its button then sends, in this order:
  - one `PATCH …/pods/<pod>/ephemeralcontainers` (strategic merge) with the uid of the Pod and
    the new container only: its image, its rights, the container it is beside, and a fixed
    script that waits for signs of the app. No retry. **The audit log of your cluster keeps it.
    Your Node downloads the image, from the registry its name says;** the app contacts no
    registry;
  - a `GET` of the Pod every second, then every two, until the container runs or cannot: five
    minutes at most, and closing the tab stops it;
  - one `GET …/pods/<pod>/attach?container=…&stdin=true&stdout=true` that becomes a WebSocket:
    one empty line every 15 s keeps the container alive. It closes with the last shell of the app
    in it, and the container ends;
  - the `exec` of a shell, as above.

  The API server checks `get` on `pods`, `patch` on `pods/ephemeralcontainers`, then `get` on
  `pods/attach` and `pods/exec` (and `create` on both since Kubernetes 1.35). When a debug
  container runs in the Pod already, the dialog offers a shell in it: only the `exec` is sent.
  With a `kubectl debug` template in `settings.toml`, or while the app is not connected,
  `kubectl debug` opens in your system terminal instead, and its requests are kubectl's. The log
  has one line: the context, the Pod, the container and how it went, never the image.
- **The files of a container.** The Files tab of a Pod (`f`) sends one
  `GET …/pods/<pod>/exec?container=…&command=…&stdout=true&stderr=true` for each folder you
  open, each copy and each "Read again", on a WebSocket of its own as for a shell, without a
  terminal, closed when it ends. The API server checks the same rights. Moving to the tab with
  the arrows sends nothing.
  - The command is `sh -c <script of the app> sh <path> …`. The script is the same for
    everybody (`crates/core/src/pod_files/scripts.rs`), and the path is a separate argument. **So
    the path is in the request: the audit log of your cluster may keep it, as it does for
    `kubectl cp`.**
  - A folder is listed with `stat` and `readlink`, 5 000 entries and 30 s at most. A file comes
    through `cat`, a folder through `du` (10 s at most) then `tar`, 5 GiB and 100 000 files at
    most.
  - Sending a file adds `stdin=true`, and happens only after you press "Send" in the
    confirmation dialog: `head` writes it under a hidden name in its folder, then `chmod` and
    `mv` put it in place. The app writes nothing else in a container.
  - There is no retry. Stopping a copy, leaving the tab while a folder is read, a context
    switch and quitting close the connection.
  - What was listed stays in memory until you leave the tab. A copy is only in the file you
    asked for. Paths, names and contents are never in a log, the cache, the diagnostic report
    or the assistant. The log has one line when a copy starts and one when it ends: the
    context, the Pod, the container, whether it is a file or a folder, why it ended.
- **Delete.** After you press "Delete" in its confirmation dialog, the app sends one
  `DELETE` of that object, with `propagationPolicy: Background` and its `uid` as
  precondition. Never on a collection. The answer to the `DELETE` of a Secret holds its
  data; the app drops it unread. "Force the deletion…" on a Pod whose Node does not answer sends
  the same `DELETE`, after its own dialog, with `gracePeriodSeconds: 0`.
- **Remove a finalizer.** "Remove this finalizer…" on an object that is being deleted sends one
  `GET` of its metadata as its dialog opens, to say what else keeps it. Only after you press
  "Remove" does the app send that `GET` again, then one JSON merge `PATCH`
  (`application/merge-patch+json`) of `metadata.finalizers` without that one, with its uid and
  its resourceVersion: the server refuses it (409) when the object changed. Nothing is sent when
  it is not being deleted any more, when the finalizer is gone, or when what remains is no longer
  what the dialog said. The answers are asked for in metadata form.
- **Edit.** When you check an edited YAML tab, the app compares your draft with the
  object it read for the tab. A draft that changes nothing sends nothing. Otherwise it
  sends one `PATCH` of that object with `dryRun=All&fieldValidation=Strict`: the API
  server checks the change and changes nothing. Only after you press "Apply" in its
  confirmation dialog does it send the one real `PATCH`, with
  `fieldValidation=Strict`. Both are JSON merge patches
  (`application/merge-patch+json`) that carry only the changed fields, plus the
  `metadata.uid` and `metadata.resourceVersion` of the object read: the server refuses
  the change (409) when the object changed since. The answer to a `PATCH` holds the
  object (a Secret's data); the app drops it unread. Once the change is applied, the
  YAML tab sends one GET of the object again; "Reload" in the editor does the same.
  Typing in the editor sends nothing.
- **Create from YAML.** "Check…" in its editor reads the manifests you pasted and sends one
  `POST` per object to the collection of its kind
  (`/apis/apps/v1/namespaces/<ns>/deployments`, `/api/v1/namespaces`), with
  `dryRun=All&fieldValidation=Strict`: the API server checks it and creates nothing. An
  object whose Namespace is in the same text has no dry run. Only after you press "Create"
  in the confirmation dialog does the app send the same `POST`s with
  `fieldValidation=Strict` alone, one at a time, and it stops at the first refusal. The body
  is your manifest as JSON, with the namespace the dialog shows; what only the server writes in `metadata` (`uid`,
  `resourceVersion`, `creationTimestamp`, `generation`, `managedFields`, `selfLink`) is left
  out. An object that exists is refused by the server (409): the app sends no `PATCH`, no
  `PUT` and no `DELETE`. The answers are dropped unread. Typing in the editor sends nothing.
- **Scale.** "Scale…" on a Deployment, StatefulSet or ReplicaSet opens a small dialog
  with the number of replicas. It sends nothing: the count it starts from is the one
  the app already holds (the detail or the row). Only after you press "Scale" in its
  confirmation dialog does the app send one JSON merge `PATCH`
  (`application/merge-patch+json`) of that object, with no query:
  `{"metadata":{"uid":"…"},"spec":{"replicas":5}}`. The uid makes the server refuse
  the change when the object was replaced since: the uid is an immutable field, so the
  server answers 422 on `metadata.uid`, and the app says the object changed. The same
  holds for a restart, a cordon and a suspend. No resourceVersion: a scale applies to
  the current object. The answer holds the object; the app drops it unread.
- **Restart.** "Restart…" on a Deployment, StatefulSet or DaemonSet sends, after you
  press "Restart" in its confirmation dialog, one JSON merge `PATCH` of that object, as
  `kubectl rollout restart` does:
  `{"metadata":{"uid":"…"},"spec":{"template":{"metadata":{"annotations":{"kubectl.kubernetes.io/restartedAt":"2026-12-17T09:33:20Z"}}}}}`.
  The time is the clock of your machine, when the request leaves. The controller then
  replaces the Pods as its update strategy says.
- **Rollback.** "Roll back…" on a Deployment reads its versions as its dialog opens (the
  `GET` and the `LIST` above), to show what changes. Only after you press "Roll back" does
  the app send both reads again, then one JSON `PATCH` (`application/json-patch+json`), the
  one of `kubectl rollout undo --to-revision`: it replaces `/spec/template` with the Pod
  template of that version, `/metadata/annotations` with the ones kubectl puts there, and
  `/metadata/uid` with the uid shown, which the server refuses when the Deployment was
  replaced. Nothing is sent after the reads when the version or its changes are no longer
  the ones the dialog showed.
- **Cordon and uncordon.** "Cordon…" or "Uncordon…" on a Node (the one that applies)
  sends, after you press "Cordon" or "Uncordon" in its confirmation dialog, one JSON
  merge `PATCH` of that Node (`/api/v1/nodes/<name>`), with no query, as `kubectl
  cordon` does: `{"metadata":{"uid":"…"},"spec":{"unschedulable":true}}` (`false` to
  uncordon). No resourceVersion.
- **Suspend and resume.** "Suspend…" or "Resume…" on a CronJob sends, after you press
  "Suspend" or "Resume" in its confirmation dialog, one JSON merge `PATCH` of that
  CronJob: `{"metadata":{"uid":"…"},"spec":{"suspend":true}}` (`false` to resume). No
  resourceVersion.
- **Trigger.** "Trigger…" on a CronJob opens a dialog that names the Job it will
  create, `<cronjob>-manual-<suffix>` (63 characters at most; the suffix comes from the
  clock of your machine). It sends nothing. Only after you press "Create the Job" does
  the app send two requests, as `kubectl create job --from=cronjob/<name>` does:
  - one `GET` of the CronJob (`/apis/batch/v1/namespaces/<ns>/cronjobs/<name>`), to
    copy its Job template as the server has it; its uid must still be the one the
    dialog showed, or nothing more is sent;
  - one `POST` of the Job (`/apis/batch/v1/namespaces/<ns>/jobs`, no query,
    `application/json`): `apiVersion` `batch/v1`, `kind` `Job`, the name the dialog
    showed, the labels and annotations of the template plus
    `cronjob.kubernetes.io/instantiate: manual`, one ownerReference to the CronJob
    (`batch/v1`, `CronJob`, its name and uid, `controller: true`), and the `spec` of
    the template unchanged.

  Neither body is kept or logged; the answers are dropped unread.
- **Drain.** "Drain…" on a Node opens a confirmation dialog with the command. After you
  press "Drain in a terminal", the app opens your system terminal on
  `kubectl --context=<context> drain <node> --ignore-daemonsets --delete-emptydir-data`,
  with the kubeconfig files of the app, as for exec. The app itself sends nothing:
  kubectl cordons the Node and evicts its Pods.
- **Refresh of an Argo CD Application.** "Refresh…" sends, after you press "Refresh" in its
  confirmation dialog, one JSON merge `PATCH` of that Application, as Argo CD documents
  it: `{"metadata":{"annotations":{"argocd.argoproj.io/refresh":"normal"},"uid":"…"}}`
  (`hard` when you tick the hard refresh). The app never contacts an Argo CD server.
- **Sync of an Argo CD Application.** "Sync…" sends one `GET` of that Application as its
  dialog opens, to show the revision and what a prune would delete. Only after you press
  "Sync" does the app send two requests:
  - the same `GET` again: nothing more is sent when Argo CD already runs an operation, or
    when the Application no longer asks for the revision the dialog showed;
  - one JSON merge `PATCH` of its `operation` field, as an Argo CD server writes it: the
    uid and the resourceVersion read, `prune` (`false` unless you ticked it), the sync
    options and the retry of its own spec, and `initiatedBy.username`, the identity the
    dialog showed, which Argo CD keeps in the history of the Application.
- **Rollback of an Argo CD Application.** The "Resources" and "History" tabs send nothing:
  they show the Application the detail already read. "Roll back to this version…" sends one
  `GET` of that Application as its dialog opens. Only after you press "Roll back" does the
  app send two requests:
  - the same `GET` again: nothing more is sent when Argo CD syncs the Application by itself,
    already runs an operation on it, or no longer keeps the version as the dialog showed it;
  - one JSON `PATCH` (`application/json-patch+json`) that sets its `operation` field, as an
    Argo CD server writes it for `argocd app rollback`: the uid and the resourceVersion
    read, the revision and the source of that version, `prune` (`false` unless you ticked
    it), the sync options of its spec, the `apply` strategy, and `initiatedBy.username`,
    the identity the dialog showed. The source is copied word for word from the history of
    the Application, with its Helm values if it has some: it goes back to the cluster it
    came from, and is never shown nor logged.
- **Orders to a Rollout of Argo Rollouts.** "Promote…", "Promote to the end…", "Abort…",
  "Retry…" and "Restart…" each send one `GET` of that Rollout as the dialog opens. Only after you
  press its button does the app send the same `GET` again, then what `kubectl argo rollouts`
  sends, as a JSON merge `PATCH`:
  - promote: `{"status":{"pauseConditions":null}}` in a pause, with the number of the next step
    when it is not in one, on the `/status` of the Rollout, with the resourceVersion read; then
    `{"spec":{"paused":false}}` on the Rollout when its spec is paused;
  - promote to the end: `{"status":{"promoteFull":true}}`, with the resourceVersion read;
  - abort: `{"status":{"abort":true}}`; retry: `{"status":{"abort":false}}`;
  - restart: `{"spec":{"restartAt":"<now>"}}` on the Rollout, with its uid.

  A cluster without the `/status` of Rollouts answers 404: the same change then goes to the
  Rollout itself, as the plugin does. When the manifest of a Rollout that Argo CD tracks is
  paused, "Promote…" first sends one `LIST` of the Applications of that name
  (`fieldSelector=metadata.name=…&limit=20`), with each `GET`, to know whether Argo CD would undo
  it. The app never runs the plugin and never contacts the dashboard of Argo Rollouts.
- **Resync of an ExternalSecret.** "Resync…" sends, after you press "Resync now" in its
  confirmation dialog, one JSON merge `PATCH` of that ExternalSecret, the command External
  Secrets documents: `{"metadata":{"annotations":{"force-sync":"1766568800"},"uid":"…"}}`.
  The value is the clock of your machine, in seconds. External Secrets then reads the
  provider; the app never does.
- **Renewal of a Certificate.** "Renew…" sends, after you press "Renew" in its confirmation
  dialog, the two requests of `cmctl renew`: one `GET` of the Certificate, then one `PUT`
  of its `/status` with the object read and its `Issuing` condition set to `True`
  (`ManuallyTriggered`). Nothing is sent after the `GET` when its uid changed or when
  cert-manager is issuing it already.
- **The only writes** the app ever sends are these `DELETE`, `PATCH` and `POST`
  requests, and the one `PUT` on the `/status` of a Certificate: never another PUT, a
  strategic merge or apply patch, a `scale` subresource, an eviction, or a request on a
  whole collection (a `POST` creates one object: the Job of a trigger, or one of the
  manifests you pasted).
- **Port-forward.** "Port-forward…" (`⇧F` on a Pod, Service, Deployment or
  StatefulSet) sends one GET of that object for its dialog.
  - After "Start", the app runs `kubectl port-forward --address=127.0.0.1` as a child
    process. Its traffic is kubectl's, as for exec.
  - A forward that is lost runs again by itself, with the same command: the first time
    after 1 s, then at most every 30 s, for 5 min at most. The app sends no request of its
    own for that, and nothing through the forward.
  - It stops on "Stop", on a context switch, at quit and on a relaunch.
  - The ones you used before are listed from a file on this computer. The list sends
    nothing and starts nothing; its "Start…" sends the same one GET, for the same dialog.
- **The assistant.** A question to the assistant (⌘J, once you set it up) may send GETs
  of the objects, events and Pod logs it reads. Each is read once, with no watch and no
  follow. It never writes:
  - a delete or a port-forward it proposes is a card that opens the usual dialog;
  - it never proposes, prepares, checks or sends an edit, a scale, a restart, a rollback, a
    cordon, a suspend, a trigger, a drain, a refresh, a sync, a resync, a renewal, a
    creation, or the upgrade or the roll back of a Helm release;
  - it never opens a shell nor adds a debug container, and cannot read the ones you open;
  - the conversation stays in memory, and is cleared on a context switch and at quit.

## What the app runs on your machine

- **System helpers:**
  - the clipboard tool: `pbcopy`, `wl-copy`/`xclip`/`xsel` or `clip.exe`;
  - `open -R`, to show a log file in Finder;
  - your terminal emulator, opened through `open -a` on macOS, for exec, drain and
    login;
  - the app itself, restarted after a crash of its core.
- **Your login shell** (`$SHELL -il`, 3 s at most), to read the environment exec
  plugins get, as a terminal would see it. Only variable names and the PATH are ever
  shown. The check for a new version, when it is on, reads it too, for the proxy. An app
  started from the Finder or the Dock, without `--kubeconfig` and without `KUBECONFIG`,
  also reads `KUBECONFIG` from it once at start, so the kubeconfig files set in your shell
  rc are merged as in a terminal.
- **Exec plugins, only once you approve them.** The first time a context needs one
  (`aws`, `gcloud`, `kubelogin`, ...), the app shows the plugin, the program path and
  the kubeconfig file that defines it, and waits.
  - Declining it (Escape) keeps the app offline on its local cache.
  - Approving it is a click only; Enter does nothing.
  - The approval is kept in `exec-approvals.toml`. It is asked again when the program,
    its arguments or its environment change.
- **kubectl,** for a shell in your terminal and for port-forward, after their dialogs. A
  shell of the app runs no program on your machine.
- **helm,** the one you installed, to upgrade a Helm release or roll it back. The app looks for
  it when you open a release, and runs it from these pages only:
  - `helm version`, `helm search repo` (the list Helm keeps on this machine),
    `helm upgrade --dry-run=server`, then `helm upgrade` or `helm rollback` after the dialog;
  - `helm repo update` when you click "Refresh", and `helm pull` for a chart of a repository
    or of an address: these two contact the servers of your repositories, with the
    credentials Helm keeps;
  - `helm package` for a chart in a folder;
  - your values go through its standard input. They are never in an argument or a file, and
    neither they nor what `helm` answers reach a log;
  - the chart is copied in a private folder of the cache of the app, removed after use. It
    never holds your values;
  - on quit the app asks a running upgrade to stop and waits 10 s at most. It never kills it.
- **The login command of a failed connection,** in your system terminal, on a click on
  "Run in terminal" only.
  - The command is one of `aws sso login [--profile <name>]`, `gcloud auth login` or
    `az login`. The host rebuilds it; it is never text from the UI.
  - Its script, deleted after use, sets only the PATH of plugins: no token, no plugin
    argument and no other environment value.
  - The app never retries by itself: you click "Retry".
- **Plugin folders.** When a plugin is not found, "Add folder…" adds a folder
  you pick to the folders searched for exec plugins and kubectl.
  - It is searched after your login-shell PATH and the `extra_path` of
    `settings.toml`, so it never shadows a program found earlier.
  - It is kept in `plugin_folders` of `preferences.toml`, at most 20. To remove one,
    edit that file while the app is closed.
  - A plugin found in that folder is a new program path: it still needs your approval
    before it runs.

Child processes (exec plugins, port-forwards) get an argument list, never a shell line,
and an explicit environment. A port-forward runs in its own process group, so it is
stopped as a whole (on Windows, `taskkill` ends kubectl and the processes it started).

Tokens, client keys, plugin arguments, environment values and stderr never reach the
logs, the local store or debug output. The store keeps one partition per cluster
identity; a cache that belonged to another identity is hidden.
