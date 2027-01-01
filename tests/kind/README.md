# The tests on a real cluster

The unit tests talk to a fake API server: it says what we believe a cluster says. The tests of
this folder talk to a real one, with the real tools, through the public API of kd-shell: what the
UI calls. They look at what the cluster became with `kubectl`, not only at what the app shows.

The cluster is a throwaway one: `kd-it`, made by [kind](https://kind.sigs.k8s.io) and
[it.sh](it.sh), with one node and nobody using it. One job makes a second one beside it, `kd-it-two`
(`tools.sh clusters`), for the page that reads several clusters.

## Where they run

On GitHub, by [real-cluster.yml](../../.github/workflows/real-cluster.yml): push a branch named
`real-cluster/<something>`, or run the workflow by hand from the Actions tab once it is on the
default branch. There is no schedule. Each tool has its own job and its own cluster. The versions
of the tools and the images are in [versions.env](versions.env) and [tools.env](tools.env), each
with its checksum; nothing else is downloaded.

By hand, on a computer with docker, kind, kubectl and helm, once the node image of
[versions.env](versions.env) is pulled (`it.sh` never pulls it):

```bash
tests/kind/it.sh up
```

```bash
KD_IT_PULL=1 tests/kind/tools.sh image
KD_IT_PULL=1 tests/kind/tools.sh argo-cd
```

```bash
KD_IT_KIND=1 KD_IT_TOOLS=argo-cd cargo test -p kd-shell --test kind kind_argo::
```

One subject at a time, as here: they share the cluster, and two of them stop it. For all those that
a cluster can run, give `-- --test-threads=1` in place of a name.

Then `tests/kind/it.sh down`. Use one cluster per tool: the fixtures of `it.sh load` hold objects
of External Secrets that have no operator, on purpose. The tests of Argo CD also need the
repository and the commit to deploy from (`KD_IT_ARGO_REPO`, `KD_IT_ARGO_REVISION`): Argo CD
fetches them from GitHub.

## The objects of the policy engines

The app reads what Kyverno and Gatekeeper write. [objects.sh](objects.sh) gives them a few
policies of each kind and each mode ([tools/samples-kyverno-old.yaml](tools/samples-kyverno-old.yaml),
[tools/samples-kyverno-new.yaml](tools/samples-kyverno-new.yaml),
[tools/samples-gatekeeper.yaml](tools/samples-gatekeeper.yaml)) and keeps what the cluster answers:
the versions it serves, each object with its status, the arguments of the engine, the message of a
refusal. The workflow keeps these files seven days, as the artifacts `objects-…` of its run: they are
the models of the fixtures of the tests that need no cluster.

## What is covered

| Test | With | What it does |
|---|---|---|
| `kind_eso`, `kind_golden`, `kind_identity`, `kind_watch` (kd-core) | the fixtures | decoding, the status of a Pod as `kubectl` says it, the identity, lists and watches, 410 |
| `kind_live`, `kind_pause`, `kind_probe`, `kind_rbac`, `kind_restart` | the fixtures | the live host, a cluster that stops answering or restarts, a restricted account, an exec plugin |
| `kind_helm` | Helm 3, Helm 4 | the list, the history and the content of a release; an upgrade simulated, then run; one that fails, and comes back; a roll back; a chart from a folder, a repository or an address; the values by the standard input only |
| `kind_argo` | Argo CD 3 | the comparison, a refresh, a sync, what is deployed and was deployed, the way back with and without its prune, its refusal while Argo CD syncs by itself, several sources |
| `kind_application_sets` | Argo CD 3 | an ApplicationSet that makes its Applications, three that cannot and one that matches nothing, one that goes step by step |
| `kind_rollouts` | Argo Rollouts 1 | a canary by weights without a router: each order (go on, to the end, pause, abort, retry, restart), those that are refused, a version that changes while the popup is open; analyses that fail, pass and do not decide; a blue-green; Pods that come from a Deployment |
| `kind_kyverno` | Kyverno 1.19 and 1.20 | the policies of both families on the page "Compliance" and in the tab of a Deployment and of its Pod; one switched from observing to blocking; a rule that cannot be computed; a change that a policy refuses |
| `kind_gatekeeper` | Gatekeeper 3 | templates and constraints in the browser, with the numbers of the audit; one on the page "Compliance", with a namespace that is left out and comes back; a change that a constraint refuses |
| `kind_trivy` | Trivy Operator 0.37 | the flaws of an old image and their fixes, the checks of its workload, on the pages and in the tab; an image nobody could scan; a report of an exposed secret, written by hand, that is never read |
| `kind_external_secrets` | External Secrets 2 and 3 | a resync that brings a new value; a store that fails, its "Why?" chain, its repair |
| `kind_cert_manager` | cert-manager, an issuer that signs itself | a Certificate, its issuance, its renewal |
| `kind_metrics` | metrics-server, Prometheus | the usage now; the curve of a week; what the workloads ask for beside what they used, from an invented week |
| `kind_scaling` | metrics-server | why a workload does not grow: a metric nobody serves, an autoscaler at its maximum, a container that asks for nothing, a quota and what else refuses a Pod, a Pod no node has room for |
| `kind_keda` | KEDA 2 | triggers that fail, the fallback and the pause of a ScaledObject; a ScaledJob |
| `kind_volumes` | Prometheus | a `local` volume that a Pod nearly fills, measured by the kubelet: its share, in how long it is full, its curve, its problem; a `hostPath` one, which the kubelet does not measure. The days before are invented |
| `kind_clusters` | the fixtures, a second cluster | the page of all the clusters: the same problems as once the cluster is open; one that stops answering, a wrong address, certificate or login; a login command that waits for its approval |
| `kind_incident` | nothing more | the report of a container that crashes: its warnings, its end, its last lines, without the password it wrote in them |
| `kind_pods` | nothing more | a shell and its size, a debug container (added, entered, restricted), the files of a Pod both ways, the logs of a workload whose Pods change, a port-forward whose Pod is replaced |
| `kind_workloads` | the fixtures | scale, restart and roll back a Deployment; create from a text; who has which right; a restricted account; the page before an upgrade; why a Service or an Ingress does not answer |

At the end of each test, those of the first two lines left out, the values of the Secrets, the text
typed in a shell and the content of the files are looked for, plain and in base64, in the events,
the state, the files of the app and its logs: none may be there. The page of the clusters has no
events: its files and its logs are searched, for the names of the clusters too.

## What a test has to know

- The app takes the identity of an object from the list that is open, and follows an open detail
  through it: a test opens the list (`open_kind`, `wait_row`) before a protected action, or before
  it waits for a detail to change by itself.
- An event of the host may come a moment before the state it announces: a test waits for the state.

## What is not covered

- **The window.** These tests call what the UI calls: no page is drawn, nothing is clicked. The
  page tests of `crates/ui-dioxus` do that, on fake data.
- **macOS and Windows** against a real cluster: the runner is Linux.
- **Managed clusters** (EKS, GKE, AKS, OpenShift): their sign-in plugins, their proxies and their
  policies. The exec plugin tested is a script.
- **More than one node**: no drain, no cordon, no Pod that moves, no skew between the versions of
  the kubelets.
- **Other versions of Kubernetes** than the one of [versions.env](versions.env), and an upgrade
  that really happens.
- **Edit a YAML, suspend or trigger a CronJob, act on several objects at once**: only on the fake
  API server.
- **Helm**: a registry (OCI), a repository with a password, a release that Flux manages, stopping
  an upgrade that runs.
- **Argo CD**: a private repository, Helm or Kustomize sources, another cluster, projects that
  refuse, sync waves and hooks; the ApplicationSets that read a repository, a cluster or a pull
  request.
- **Argo Rollouts**: a traffic router (Istio, an ingress controller, the Gateway API), so what a
  canary does to the requests; experiments, and the providers of metrics other than a web address
  and a Job.
- **Kyverno**: the reports of `openreports.io`, which its release keeps off.
- **What adds nodes**: Karpenter and cluster-autoscaler ask a cloud for machines, and kind has
  none. What the app says when they cannot is only tested on the fake API server.
- **KEDA**: a trigger that works on a real queue, and what it does to the load. It counts the
  failures of a trigger only where a `fallback` waits for them: elsewhere, there is no number.
- **Trivy Operator**: a report of an exposed secret that it writes itself, the reports about the
  nodes, the accounts and the compliance; which kind of package a flaw is in, which it only writes
  when `trivy.additionalVulnerabilityReportFields` asks for it. The flaws change with its database: the tests say what
  must be there, not how many.
- **Volumes**: the drivers of the clouds (CSI), a raw block device, a volume without an end (NFS,
  EFS), and a growth that is really measured over a day.
- **All the clusters**: more than two, a login that opens a browser.
- **The incident report**: the window that chooses its parts. A value that a container prints
  alone, with nothing that says it is a password, is not recognized: the window says so.
- **External Secrets**: a real provider (Vault, AWS, GCP, Azure), a ClusterSecretStore, a
  PushSecret.
- **cert-manager**: ACME, so the Orders and the Challenges, and an issuer that refuses.
- **Prometheus**: the Prometheus Operator, Thanos, Mimir, a server that asks for a password, a
  container killed for its memory.
- **Service and Ingress**: a request that really goes through an ingress controller or a Gateway,
  the HTTPRoutes, a NetworkPolicy that a network plugin applies.
- **The assistant, the notifications, the diagnostic report**, and a large cluster.
