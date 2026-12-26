# The tests on a real cluster

The unit tests talk to a fake API server: it says what we believe a cluster says. The tests of
this folder talk to a real one, with the real tools, through the public API of kd-shell: what the
UI calls. They look at what the cluster became with `kubectl`, not only at what the app shows.

The cluster is a throwaway one: `kd-it`, made by [kind](https://kind.sigs.k8s.io) and
[it.sh](it.sh), with one node and nobody using it.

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
KD_IT_KIND=1 KD_IT_TOOLS=argo-cd cargo test -p kd-shell --test kind_argo
```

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
| `kind_rollouts` | Argo Rollouts 1 | a canary by weights without a router: each order (go on, to the end, pause, abort, retry, restart), those that are refused, a version that changes while the popup is open; analyses that fail, pass and do not decide; a blue-green; Pods that come from a Deployment |
| `kind_kyverno` | Kyverno 1.19 and 1.20 | the policies of both families on the page of the scans and in the tab of a Deployment and of its Pod; a rule that cannot be computed; a change that a policy refuses |
| `kind_gatekeeper` | Gatekeeper 3 | templates and constraints in the browser, with the numbers of the audit; a change that a constraint refuses |
| `kind_external_secrets` | External Secrets 2 and 3 | a resync that brings a new value; a store that fails, its "Why?" chain, its repair |
| `kind_cert_manager` | cert-manager, an issuer that signs itself | a Certificate, its issuance, its renewal |
| `kind_metrics` | metrics-server, Prometheus | the usage now; the curve of a week; what the workloads ask for beside what they used, from an invented week |
| `kind_pods` | nothing more | a shell and its size, a debug container (added, entered, restricted), the files of a Pod both ways, the logs of a workload whose Pods change, a port-forward whose Pod is replaced |
| `kind_workloads` | the fixtures | scale, restart and roll back a Deployment; create from a text; who has which right; a restricted account; the page before an upgrade; why a Service or an Ingress does not answer |

At the end of each test of the last ten lines, the values of the Secrets, the text typed in a
shell and the content of the files are looked for, plain and in base64, in the events, the state,
the files of the app and its logs: none may be there.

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
  refuse, sync waves and hooks, the ApplicationSets.
- **Argo Rollouts**: a traffic router (Istio, an ingress controller, the Gateway API), so what a
  canary does to the requests; experiments, and the providers of metrics other than a web address
  and a Job.
- **Kyverno**: the reports of `openreports.io`, which its release keeps off.
- **External Secrets**: a real provider (Vault, AWS, GCP, Azure), a ClusterSecretStore, a
  PushSecret.
- **cert-manager**: ACME, so the Orders and the Challenges, and an issuer that refuses.
- **Prometheus**: the Prometheus Operator, Thanos, Mimir, a server that asks for a password, a
  container killed for its memory, an autoscaler.
- **Service and Ingress**: a request that really goes through an ingress controller or a Gateway,
  the HTTPRoutes, a NetworkPolicy that a network plugin applies.
- **The assistant, the notifications, the diagnostic report**, and a large cluster.
