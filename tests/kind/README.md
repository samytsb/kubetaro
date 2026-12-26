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

## What is covered

| Test | With | What it does |
|---|---|---|
| `kind_eso`, `kind_golden`, `kind_identity`, `kind_watch` (kd-core) | the fixtures | decoding, the status of a Pod as `kubectl` says it, the identity, lists and watches, 410 |
| `kind_live`, `kind_pause`, `kind_probe`, `kind_rbac`, `kind_restart` | the fixtures | the live host, a cluster that stops answering or restarts, a restricted account, an exec plugin |
| `kind_helm` | Helm 3, Helm 4 | the list, the history and the content of a release; an upgrade simulated, then run; one that fails, and comes back; a roll back; a chart from a folder, a repository or an address; the values by the standard input only |
| `kind_argo` | Argo CD 3 | the comparison, a refresh, a sync, what is deployed and was deployed, the way back with and without its prune, its refusal while Argo CD syncs by itself, several sources |
| `kind_external_secrets` | External Secrets 2 and 3 | a resync that brings a new value; a store that fails, its "Why?" chain, its repair |
| `kind_cert_manager` | cert-manager, an issuer that signs itself | a Certificate, its issuance, its renewal |
| `kind_metrics` | metrics-server, Prometheus | the usage now; the curve of a week; what the workloads ask for beside what they used, from an invented week |
| `kind_pods` | nothing more | a shell and its size, a debug container (added, entered, restricted), the files of a Pod both ways, the logs of a workload whose Pods change, a port-forward whose Pod is replaced |
| `kind_workloads` | the fixtures | scale, restart and roll back a Deployment; create from a text; who has which right; a restricted account; the page before an upgrade; why a Service or an Ingress does not answer |

At the end of each test of the last seven lines, the values of the Secrets, the text typed in a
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
- **External Secrets**: a real provider (Vault, AWS, GCP, Azure), a ClusterSecretStore, a
  PushSecret.
- **cert-manager**: ACME, so the Orders and the Challenges, and an issuer that refuses.
- **Prometheus**: the Prometheus Operator, Thanos, Mimir, a server that asks for a password, a
  container killed for its memory, an autoscaler.
- **Service and Ingress**: a request that really goes through an ingress controller or a Gateway,
  the HTTPRoutes, a NetworkPolicy that a network plugin applies.
- **The assistant, the notifications, the diagnostic report**, and a large cluster.
