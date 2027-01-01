#!/usr/bin/env bash
# tests/kind/it.sh: the kd-it kind cluster of the integration tests.
#
# Usage: tests/kind/it.sh <command>
#
#   up       create the kd-it cluster with the pinned node image and
#            tests/kind/cluster.yaml, write private/kd-it.kubeconfig (idempotent:
#            an existing kd-it cluster is kept and its kubeconfig written again)
#   status   nodes, Pods, the API server flags that make 410 deterministic, and the
#            files of the fixtures
#   load     apply the test fixtures (namespaces, Pods, Secrets with witness values,
#            ConfigMaps, the ESO CRDs and objects with their status, the restricted
#            ServiceAccount and its kubeconfigs, the golden Status Pods); idempotent
#   down     delete the kd-it cluster (and kd-it-two, the second one that
#            `tools.sh clusters` makes) and the private files of this script
#
# Then: KD_IT_KIND=1 cargo test -p kd-core -p kd-shell --test kind -- --test-threads=1
#
# Safety (every context of the author is production):
# - the only clusters this script touches are the local kind clusters kd-it and kd-it-two;
# - kind is always called with --kubeconfig private/kd-it.kubeconfig (without it, kind
#   edits ~/.kube/config and switches its current context);
# - every kubectl call passes --kubeconfig private/kd-it.kubeconfig --context
#   kind-kd-it, and runs only after a guard checked that this context points at
#   https://127.0.0.1:<port>;
# - no image is pulled: the node image must already be present (pinned by digest in
#   tests/kind/versions.env); the test Pods use images that exist in the node or that
#   cannot resolve (`kd-it.invalid`).
#
# Exit codes: 0 success, 1 failure, 2 missing prerequisite or usage error.
# Runs on macOS bash 3.2 and Linux bash 5.
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
REPO_ROOT=$(cd "$SCRIPT_DIR/../.." && pwd -P)
VERSIONS_FILE="$SCRIPT_DIR/versions.env"

CLUSTER_NAME="kd-it"
CONTEXT="kind-$CLUSTER_NAME"
CONTROL_PLANE="$CLUSTER_NAME-control-plane"
# Made by `tools.sh clusters`, for the page that reads several clusters.
SECOND_NAME="kd-it-two"
KIND_CONFIG="$SCRIPT_DIR/cluster.yaml"
MANIFESTS="$SCRIPT_DIR/manifests"
GOLDEN_DIR="$REPO_ROOT/crates/core/tests/fixtures/pods/status"
EXEC_PLUGIN="$SCRIPT_DIR/exec-plugin.sh"

PRIVATE_DIR="$REPO_ROOT/private"
KCFG="$PRIVATE_DIR/kd-it.kubeconfig"
SECOND_KCFG="$PRIVATE_DIR/kd-it-two.kubeconfig"
SA_TOKEN_FILE="$PRIVATE_DIR/kd-it-reader.token"
RESTRICTED_KCFG="$PRIVATE_DIR/kd-it-restricted.kubeconfig"
EXEC_KCFG="$PRIVATE_DIR/kd-it-exec.kubeconfig"
CA_FILE="$PRIVATE_DIR/kd-it-ca.crt"

# Namespaces of the fixtures (also read by the tests).
NS_APP="kd-it-app"
NS_OTHER="kd-it-other"
NS_GOLDEN="kd-it-golden"
SA_NAME="kd-it-reader"
GHOST_NODE="kd-it-ghost"
# kubeconfig user names of the restricted kubeconfigs.
SA_USER="kd-it-reader"
EXEC_USER="kd-it-exec"

EXIT_FAIL=1
EXIT_PREREQ=2

info() { printf 'it.sh: %s\n' "$*" >&2; }
die() {
  local code=$1
  shift
  printf 'it.sh: error: %s\n' "$*" >&2
  exit "$code"
}

usage() {
  sed -n '2,17p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
  exit "$EXIT_PREREQ"
}

need() {
  command -v "$1" >/dev/null 2>&1 || die "$EXIT_PREREQ" "$1 is not installed"
}

# --- pinned versions ------------------------------------------------------------
read_versions() {
  [ -f "$VERSIONS_FILE" ] || die "$EXIT_PREREQ" "missing $VERSIONS_FILE"
  # shellcheck source=../versions.env
  . "$VERSIONS_FILE"
  : "${KIND_VERSION:?}" "${KIND_NODE_IMAGE:?}" "${KIND_NODE_K8S_VERSION:?}"
}

check_kind_version() {
  local version wanted_minor
  version=$(kind version 2>/dev/null | awk '{print $2}')
  wanted_minor=${KIND_VERSION%.*}
  case "$version" in
    "$wanted_minor".*) ;;
    *) die "$EXIT_PREREQ" "kind $version found, $KIND_VERSION expected (tests/kind/versions.env)" ;;
  esac
}

# The node image must be present already: this script never pulls an image.
check_node_image() {
  local digest=${KIND_NODE_IMAGE#*@}
  if ! docker image inspect "kindest/node@$digest" >/dev/null 2>&1; then
    die "$EXIT_PREREQ" "the node image $KIND_NODE_IMAGE is not present; pull it once yourself (docker pull) after checking the pin"
  fi
}

# --- the guarded kubectl --------------------------------------------------------
kc() {
  kubectl --kubeconfig "$KCFG" --context "$CONTEXT" "$@"
}

# cluster_exists [name]: kd-it by default. No `grep -q`: it stops at the first name, and kind
# would fail to write the second one.
cluster_exists() {
  kind get clusters 2>/dev/null | grep -x "${1:-$CLUSTER_NAME}" >/dev/null
}

# Refuses unless the kubeconfig's context kind-kd-it points at the local kind API
# server (https://127.0.0.1:<port>) and is the current context of that file.
guard() {
  [ -f "$KCFG" ] || die "$EXIT_FAIL" "missing $KCFG (run: tests/kind/it.sh up)"
  local current server
  current=$(kubectl --kubeconfig "$KCFG" config current-context 2>/dev/null || true)
  [ "$current" = "$CONTEXT" ] ||
    die "$EXIT_FAIL" "the current context of $KCFG is '$current', not $CONTEXT: refusing"
  server=$(kubectl --kubeconfig "$KCFG" config view --minify --context "$CONTEXT" \
    -o 'jsonpath={.clusters[0].cluster.server}' 2>/dev/null || true)
  case "$server" in
    https://127.0.0.1:[0-9]*) ;;
    *) die "$EXIT_FAIL" "context $CONTEXT of $KCFG points at '$server', not https://127.0.0.1:<port>: refusing" ;;
  esac
  case "$server" in
    https://127.0.0.1:*[!0-9]*) die "$EXIT_FAIL" "unexpected server '$server': refusing" ;;
  esac
}

# --- up -------------------------------------------------------------------------
cmd_up() {
  need docker
  need kind
  need kubectl
  read_versions
  check_kind_version
  mkdir -p "$PRIVATE_DIR"
  chmod 700 "$PRIVATE_DIR"
  if cluster_exists; then
    info "the $CLUSTER_NAME cluster exists: writing its kubeconfig again"
    kind export kubeconfig --name "$CLUSTER_NAME" --kubeconfig "$KCFG"
  else
    local others
    others=$(kind get clusters 2>/dev/null | grep -vx "$CLUSTER_NAME" || true)
    if [ -n "$others" ]; then
      die "$EXIT_PREREQ" "another kind cluster runs ($others): one single-node cluster at a time"
    fi
    check_node_image
    info "creating $CLUSTER_NAME with $KIND_NODE_IMAGE"
    kind create cluster --name "$CLUSTER_NAME" --image "$KIND_NODE_IMAGE" \
      --config "$KIND_CONFIG" --kubeconfig "$KCFG" --wait 180s
  fi
  chmod 600 "$KCFG"
  guard
  kc wait --for=condition=Ready node --all --timeout=180s >/dev/null
  kc -n kube-system wait --for=condition=Available deployment/coredns --timeout=180s >/dev/null
  info "ready: $KCFG (context $CONTEXT)"
}

# --- status ---------------------------------------------------------------------
cmd_status() {
  need kubectl
  guard
  kc get nodes -o wide
  echo
  kc get pods -A -o wide
  echo
  info "API server flags of the 410 recipe:"
  kc -n kube-system get pod "kube-apiserver-$CONTROL_PLANE" \
    -o 'jsonpath={range .spec.containers[0].command[*]}{@}{"\n"}{end}' |
    grep -E -- '--(watch-cache-sizes|etcd-compaction-interval)=' ||
    info "warning: the 410 flags are missing from the API server"
  echo
  local file
  for file in "$KCFG" "$SA_TOKEN_FILE" "$RESTRICTED_KCFG" "$EXEC_KCFG" "$CA_FILE"; do
    if [ -f "$file" ]; then info "present: $file"; else info "missing: $file (run load)"; fi
  done
}

# --- load -----------------------------------------------------------------------

# The name of an image already in the node's containerd store (never pulled): the
# pause image kubeadm preloads.
local_pause_image() {
  docker exec "$CONTROL_PLANE" crictl images -o json |
    jq -r '[.images[].repoTags[]? | select(test("/pause:"))] | first // empty'
}

# Waits for a CRD to be established.
wait_crd() {
  kc wait --for=condition=Established "crd/$1" --timeout=60s >/dev/null
}

# Sets the status of an ESO object through the status subresource (no controller).
set_status() {
  local resource=$1 namespace=$2 name=$3 status=$4
  # An empty array is an unbound variable for bash 3.2.
  kc ${namespace:+-n "$namespace"} patch "$resource" "$name" --subresource=status --type=merge \
    -p "{\"status\": $status}" >/dev/null
}

load_base() {
  kc apply -f "$MANIFESTS/namespaces.yaml" >/dev/null
  kc apply -f "$MANIFESTS/eso-crds.yaml" >/dev/null
  wait_crd externalsecrets.external-secrets.io
  wait_crd secretstores.external-secrets.io
  wait_crd clustersecretstores.external-secrets.io
  # Client-side apply on purpose: it writes the last-applied-configuration annotation,
  # which holds the witness values of stringData (the leak checks look for them).
  kc apply -f "$MANIFESTS/secrets.yaml" >/dev/null
  kc apply -f "$MANIFESTS/configmaps.yaml" >/dev/null
  kc apply -f "$MANIFESTS/eso-objects.yaml" >/dev/null
  kc apply -f "$MANIFESTS/rbac.yaml" >/dev/null
}

# The Pods last, once the Secrets they read exist (the kubelet messages then name the
# missing key, not a missing Secret).
load_pods() {
  local pause=$1
  sed "s|__KD_IT_LOCAL_IMAGE__|$pause|g" "$MANIFESTS/pods.yaml" | kc apply -f - >/dev/null
}

# The ESO objects have no controller: their status is written here, as the
# controller would (Ready conditions, refreshTime).
load_eso_status() {
  local now
  now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  set_status secretstore.external-secrets.io "$NS_APP" source \
    '{"conditions":[{"type":"Ready","status":"False","reason":"ValidationFailed","message":"secrets \"db-source\" is forbidden: User \"system:serviceaccount:kd-it-app:eso-reader\" cannot get resource \"secrets\"","lastTransitionTime":"'"$now"'"}]}'
  set_status secretstore.external-secrets.io "$NS_APP" vault \
    '{"conditions":[{"type":"Ready","status":"True","reason":"Valid","message":"store validated","lastTransitionTime":"'"$now"'"}]}'
  set_status clustersecretstore.external-secrets.io "" shared \
    '{"conditions":[{"type":"Ready","status":"True","reason":"Valid","message":"store validated","lastTransitionTime":"'"$now"'"}]}'
  set_status externalsecret.external-secrets.io "$NS_APP" db \
    '{"refreshTime":"'"$now"'","conditions":[{"type":"Ready","status":"False","reason":"SecretSyncedError","message":"could not get secret data from provider","lastTransitionTime":"'"$now"'"}]}'
  set_status externalsecret.external-secrets.io "$NS_APP" api-keys \
    '{"refreshTime":"'"$now"'","syncedResourceVersion":"1-0123456789abcdef","conditions":[{"type":"Ready","status":"True","reason":"SecretSynced","message":"secret synced","lastTransitionTime":"'"$now"'"}]}'
}

# The Secrets `db` and `api-keys` as the ESO controller would have written them: owned
# by their ExternalSecret, field manager `external-secrets`, with the key `user` only.
load_eso_secrets() {
  local db_uid api_uid
  if kc -n "$NS_APP" get secret db >/dev/null 2>&1 &&
    kc -n "$NS_APP" get secret api-keys >/dev/null 2>&1; then
    return 0
  fi
  db_uid=$(kc -n "$NS_APP" get externalsecret.external-secrets.io db -o 'jsonpath={.metadata.uid}')
  api_uid=$(kc -n "$NS_APP" get externalsecret.external-secrets.io api-keys -o 'jsonpath={.metadata.uid}')
  [ -n "$db_uid" ] && [ -n "$api_uid" ] || die "$EXIT_FAIL" "the ExternalSecrets have no uid"
  kc -n "$NS_APP" delete secret db api-keys --ignore-not-found >/dev/null
  sed -e "s|__KD_IT_DB_UID__|$db_uid|g" -e "s|__KD_IT_API_KEYS_UID__|$api_uid|g" \
    "$MANIFESTS/eso-secret.yaml" | kc create --field-manager=external-secrets -f - >/dev/null
}

# A token of the restricted ServiceAccount (TokenRequest, 24 h), the kubeconfig that
# uses it as a bearer token, and the kubeconfig that gets it from the fake exec plugin.
load_restricted() {
  local server token
  server=$(kubectl --kubeconfig "$KCFG" config view --minify --context "$CONTEXT" \
    -o 'jsonpath={.clusters[0].cluster.server}')
  kubectl --kubeconfig "$KCFG" config view --minify --raw --context "$CONTEXT" \
    -o 'jsonpath={.clusters[0].cluster.certificate-authority-data}' | base64 -d >"$CA_FILE.tmp"
  mv "$CA_FILE.tmp" "$CA_FILE"
  token=$(kc -n "$NS_APP" create token "$SA_NAME" --duration=24h)
  [ -n "$token" ] || die "$EXIT_FAIL" "no token for $SA_NAME"
  umask 077
  printf '%s' "$token" >"$SA_TOKEN_FILE.tmp"
  mv "$SA_TOKEN_FILE.tmp" "$SA_TOKEN_FILE"
  cat >"$RESTRICTED_KCFG.tmp" <<EOF
apiVersion: v1
kind: Config
clusters:
  - name: $CONTEXT
    cluster:
      server: $server
      certificate-authority: $CA_FILE
users:
  - name: $SA_USER
    user:
      tokenFile: $SA_TOKEN_FILE
contexts:
  - name: $CONTEXT
    context: {cluster: $CONTEXT, user: $SA_USER, namespace: $NS_APP}
current-context: $CONTEXT
EOF
  mv "$RESTRICTED_KCFG.tmp" "$RESTRICTED_KCFG"
  cat >"$EXEC_KCFG.tmp" <<EOF
apiVersion: v1
kind: Config
clusters:
  - name: $CONTEXT
    cluster:
      server: $server
      certificate-authority: $CA_FILE
users:
  - name: $EXEC_USER
    user:
      exec:
        apiVersion: client.authentication.k8s.io/v1
        command: $EXEC_PLUGIN
        interactiveMode: Never
        env:
          - name: KD_IT_TOKEN_FILE
            value: $SA_TOKEN_FILE
contexts:
  - name: $CONTEXT
    context: {cluster: $CONTEXT, user: $EXEC_USER, namespace: $NS_APP}
current-context: $CONTEXT
EOF
  mv "$EXEC_KCFG.tmp" "$EXEC_KCFG"
  umask 022
}

# The golden Status Pods: each Pod of crates/core/tests/fixtures/pods/status, created
# in kd-it-golden on a Node object without kubelet (kd-it-ghost), then given the status
# of its fixture through the status subresource. The API server then prints them for
# `kubectl get pods` (server-side printing), which the test compares with
# golden.txt and with the decoder.
load_golden() {
  local file name json spec_json status_json deleting
  kc apply -f "$MANIFESTS/ghost-node.yaml" >/dev/null
  for file in "$GOLDEN_DIR"/*.yaml; do
    name=$(basename "$file" .yaml)
    if kc -n "$NS_GOLDEN" get pod "$name" >/dev/null 2>&1; then
      continue
    fi
    json=$(kc create --dry-run=client -o json -f "$file" --validate=false)
    deleting=$(printf '%s' "$json" | jq -r 'if .metadata.deletionTimestamp then "yes" else "no" end')
    spec_json=$(printf '%s' "$json" | jq --arg ns "$NS_GOLDEN" --arg node "$GHOST_NODE" '
      {
        apiVersion: "v1",
        kind: "Pod",
        metadata: ({name: .metadata.name, namespace: $ns,
                    labels: {"kd-it/golden": "true"}}
                   + (if .metadata.deletionTimestamp then {finalizers: ["kd-it/hold"]} else {} end)),
        spec: (.spec
               | del(.nodeName)
               | if .schedulingGates then . else . + {nodeName: $node} end
               | . + {tolerations: [{operator: "Exists"}],
                      terminationGracePeriodSeconds: 30})
      }')
    printf '%s' "$spec_json" | kc create -f - >/dev/null
    status_json=$(printf '%s' "$json" | jq -c '.status')
    kc -n "$NS_GOLDEN" patch pod "$name" --subresource=status --type=merge \
      -p "{\"status\": $status_json}" >/dev/null ||
      info "warning: the status of golden Pod $name was refused"
    if [ "$deleting" = "yes" ]; then
      kc -n "$NS_GOLDEN" delete pod "$name" --wait=false >/dev/null
    fi
  done
}

cmd_load() {
  need kubectl
  need jq
  need docker
  guard
  local pause
  pause=$(local_pause_image)
  [ -n "$pause" ] || die "$EXIT_FAIL" "no pause image in the node"
  info "local image for running Pods: $pause"
  load_base
  load_eso_status
  load_eso_secrets
  load_pods "$pause"
  load_restricted
  load_golden
  info "waiting for the kubelet to report the fixture Pods"
  local waited=0 pending
  while [ "$waited" -lt 120 ]; do
    # Pods of the fixtures still without a container state other than ContainerCreating.
    pending=$(kc get pods -A -l kd-it/expect -o json | jq '[.items[]
      | select((.status.containerStatuses[0].state.waiting.reason // "none")
               | test("^(none|ContainerCreating)$"))
      | select(.status.containerStatuses[0].state.running == null)] | length')
    [ "$pending" = "0" ] && break
    sleep 3
    waited=$((waited + 3))
  done
  kc get pods -n "$NS_APP"
  kc get pods -n "$NS_OTHER"
  info "fixtures loaded"
}

# --- down -----------------------------------------------------------------------
cmd_down() {
  need kind
  if cluster_exists; then
    kind delete cluster --name "$CLUSTER_NAME" --kubeconfig "$KCFG"
  else
    info "no $CLUSTER_NAME cluster"
  fi
  if cluster_exists "$SECOND_NAME"; then
    kind delete cluster --name "$SECOND_NAME" --kubeconfig "$SECOND_KCFG"
  fi
  rm -f "$KCFG" "$SECOND_KCFG" "$SA_TOKEN_FILE" "$RESTRICTED_KCFG" "$EXEC_KCFG" "$CA_FILE"
}

main() {
  [ $# -eq 1 ] || usage
  case "$1" in
    up) cmd_up ;;
    status) cmd_status ;;
    load) cmd_load ;;
    down) cmd_down ;;
    *) usage ;;
  esac
}

# Sourced (tests/kind/tools.sh), it only gives its functions.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
