#!/usr/bin/env bash
# tests/kind/tools.sh: one operator in the kd-it cluster, for the tests that need it.
#
# Usage: KD_IT_PULL=1 tests/kind/tools.sh <image|argo-cd|argo-rollouts|external-secrets-2|
#                                          external-secrets-3|cert-manager|metrics|
#                                          kyverno-1.19|kyverno-1.20|gatekeeper|keda|trivy|clusters>
# `image` pulls the image of the test Pods into the node, and nothing else. `clusters` makes a
# second cluster, kd-it-two, beside the first; that one keeps the fixtures of `it.sh load`.
#
# Run it after `it.sh up`, in a cluster without the fixtures of `it.sh load` (their CRDs of
# External Secrets have no operator). Then:
#   KD_IT_KIND=1 KD_IT_TOOLS=<tool> cargo test -p kd-shell --test kind -- --test-threads=1
#
# It uses the guards of it.sh: only the context kind-kd-it on https://127.0.0.1:<port>,
# always with an explicit --kubeconfig and --context. Unlike it.sh it makes the cluster pull
# images, so it asks for KD_IT_PULL=1. The manifests are the ones the releases publish, at
# the versions of tools.env, checked against their SHA-256 before anything is applied.
#
# Exit codes: 0 success, 1 failure, 2 missing prerequisite or usage error.
set -euo pipefail

TOOLS_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
# shellcheck source=it.sh
. "$TOOLS_DIR/it.sh"
# shellcheck source=tools.env
. "$TOOLS_DIR/tools.env"

GITHUB=https://github.com

tools_usage() {
  sed -n '2,9p' "$TOOLS_DIR/tools.sh" | sed 's/^# \{0,1\}//' >&2
  exit "$EXIT_PREREQ"
}

# manifest <url> <sha256>: downloads a published manifest into $WORK/manifest.yaml.
manifest() {
  curl --fail --silent --show-error --location --proto '=https' --retry 3 --max-time 300 \
    --output "$WORK/manifest.yaml" "$1"
  local found
  if command -v sha256sum >/dev/null 2>&1; then
    found=$(sha256sum "$WORK/manifest.yaml" | cut -d ' ' -f 1)
  else
    found=$(shasum -a 256 "$WORK/manifest.yaml" | cut -d ' ' -f 1)
  fi
  [ "$found" = "$2" ] || die "$EXIT_FAIL" "wrong checksum of $1: $found"
}

# ready <namespace> <kind/name>...: waits for the rollouts.
ready() {
  local namespace=$1
  shift
  local workload
  for workload in "$@"; do
    kc -n "$namespace" rollout status "$workload" --timeout=300s
  done
}

# try <what> <command>...: again for 2 minutes, for a webhook that does not answer yet.
try() {
  local what=$1 waited=0
  shift
  until "$@" >/dev/null 2>"$WORK/said"; do
    waited=$((waited + 5))
    [ "$waited" -lt 120 ] || die "$EXIT_FAIL" "$what: $(tail -n 3 "$WORK/said")"
    sleep 5
  done
}

# Before the tests, and again when the registry pushes back: a kubelet waits longer and
# longer between two tries, and a test would end first.
pull_image() {
  try "the image of the test Pods" docker exec "$CONTROL_PLANE" crictl pull "$BUSYBOX_IMAGE"
}

install_argo_cd() {
  # The core install: the controller, the server of the repositories and its cache. No API
  # server, so no account and no password.
  manifest "https://raw.githubusercontent.com/argoproj/argo-cd/$ARGO_CD_COMMIT/manifests/core-install.yaml" \
    "$ARGO_CD_SHA256"
  # Its Redis comes from the mirror that answers 429 to the runners (see tools.env): the same
  # image is taken from Docker Hub.
  sed -i.published 's|public\.ecr\.aws/docker/library/|docker.io/library/|' "$WORK/manifest.yaml"
  if grep -q 'public\.ecr\.aws' "$WORK/manifest.yaml"; then
    die "$EXIT_FAIL" "the manifest of Argo CD still names public.ecr.aws"
  fi
  kc create namespace argocd
  # Server-side: the CRD of the ApplicationSets is too big for the annotation of an apply.
  kc -n argocd apply --server-side --force-conflicts -f "$WORK/manifest.yaml" >/dev/null
  # Off unless it is asked for: an ApplicationSet that goes step by step.
  kc -n argocd patch configmap argocd-cmd-params-cm --type=merge \
    -p '{"data":{"applicationsetcontroller.enable.progressive.syncs":"true"}}'
  kc -n argocd rollout restart deployment/argocd-applicationset-controller
  ready argocd deployment/argocd-redis deployment/argocd-repo-server \
    deployment/argocd-applicationset-controller statefulset/argocd-application-controller
  kc apply -f "$TOOLS_DIR/tools/argo-project.yaml"
}

# install_external_secrets <version> <sha256>
install_external_secrets() {
  manifest "$GITHUB/external-secrets/external-secrets/releases/download/$1/external-secrets.yaml" "$2"
  kc apply --server-side -f "$WORK/manifest.yaml" >/dev/null
  wait_crd externalsecrets.external-secrets.io
  ready default deployment/external-secrets-cert-controller \
    deployment/external-secrets-webhook deployment/external-secrets
  try "the webhook of External Secrets" kc apply --dry-run=server -f "$TOOLS_DIR/tools/eso-probe.yaml"
}

install_cert_manager() {
  manifest "$GITHUB/cert-manager/cert-manager/releases/download/$CERT_MANAGER_VERSION/cert-manager.yaml" \
    "$CERT_MANAGER_SHA256"
  kc apply --server-side -f "$WORK/manifest.yaml" >/dev/null
  wait_crd certificates.cert-manager.io
  ready cert-manager deployment/cert-manager-cainjector deployment/cert-manager-webhook \
    deployment/cert-manager
  try "the webhook of cert-manager" kc apply -f "$TOOLS_DIR/tools/self-signed-issuer.yaml"
}

install_metrics() {
  manifest "$GITHUB/kubernetes-sigs/metrics-server/releases/download/$METRICS_SERVER_VERSION/components.yaml" \
    "$METRICS_SERVER_SHA256"
  kc apply -f "$WORK/manifest.yaml" >/dev/null
  # The kubelet of kind has a certificate that no authority of the cluster signed.
  kc -n kube-system patch deployment metrics-server --type=json \
    -p '[{"op":"add","path":"/spec/template/spec/containers/0/args/-","value":"--kubelet-insecure-tls"}]'
  sed -e "s|__KD_IT_BUSYBOX_IMAGE__|$BUSYBOX_IMAGE|g" \
    -e "s|__KD_IT_PROMETHEUS_IMAGE__|$PROMETHEUS_IMAGE|g" \
    "$TOOLS_DIR/tools/prometheus.yaml" | kc apply -f -
  ready kube-system deployment/metrics-server
  # The API server asks a new API whether it answers, and lists it from then on only.
  kc wait --for=condition=Available apiservice/v1beta1.metrics.k8s.io --timeout=180s
  try "the measures of the node" kc get --raw /apis/metrics.k8s.io/v1beta1/nodes
  ready kd-it-monitoring deployment/prometheus
}

install_argo_rollouts() {
  manifest "$GITHUB/argoproj/argo-rollouts/releases/download/$ARGO_ROLLOUTS_VERSION/install.yaml" \
    "$ARGO_ROLLOUTS_SHA256"
  kc create namespace argo-rollouts
  # Server-side: its CRDs are too big for the annotation of an apply.
  kc -n argo-rollouts apply --server-side -f "$WORK/manifest.yaml" >/dev/null
  wait_crd rollouts.argoproj.io
  ready argo-rollouts deployment/argo-rollouts
}

# install_kyverno <version> <sha256>: as its release, with the exceptions on. They are off in
# the published manifest, and an exception would do nothing.
install_kyverno() {
  manifest "$GITHUB/kyverno/kyverno/releases/download/$1/install.yaml" "$2"
  awk '/- --enablePolicyException=false$/ {
      sub(/false$/, "true"); print
      sub(/--enablePolicyException=true$/, "--exceptionNamespace=*")
    } { print }' "$WORK/manifest.yaml" >"$WORK/kyverno.yaml"
  [ "$(grep -c -- '--exceptionNamespace=' "$WORK/kyverno.yaml")" = 3 ] ||
    die "$EXIT_FAIL" "the manifest of Kyverno $1 has other arguments than expected"
  kc apply --server-side --force-conflicts -f "$WORK/kyverno.yaml" >/dev/null
  wait_crd validatingpolicies.policies.kyverno.io
  ready kyverno deployment/kyverno-admission-controller \
    deployment/kyverno-background-controller deployment/kyverno-cleanup-controller \
    deployment/kyverno-reports-controller
  # Ready is not reached: after an upgrade, its Service refuses for a few seconds more, and an old
  # policy that blocks makes the API server refuse every change meanwhile.
  try "the webhooks of Kyverno" kc apply --dry-run=server -f "$TOOLS_DIR/tools/kyverno-probe.yaml"
}

# As a cluster that is upgraded: the policies of the old family are written under 1.19.
install_kyverno_1_20() {
  install_kyverno "$KYVERNO_1_19_VERSION" "$KYVERNO_1_19_SHA256"
  "$TOOLS_DIR/objects.sh" kyverno-old
  install_kyverno "$KYVERNO_1_20_VERSION" "$KYVERNO_1_20_SHA256"
}

install_gatekeeper() {
  manifest "https://raw.githubusercontent.com/open-policy-agent/gatekeeper/$GATEKEEPER_COMMIT/deploy/gatekeeper.yaml" \
    "$GATEKEEPER_SHA256"
  kc apply --server-side -f "$WORK/manifest.yaml" >/dev/null
  wait_crd constrainttemplates.templates.gatekeeper.sh
  ready gatekeeper-system deployment/gatekeeper-controller-manager deployment/gatekeeper-audit
}

install_keda() {
  manifest "$GITHUB/kedacore/keda/releases/download/v$KEDA_VERSION/keda-$KEDA_VERSION.yaml" \
    "$KEDA_SHA256"
  # Server-side: the CRD of the ScaledJobs is too big for the annotation of an apply.
  kc apply --server-side -f "$WORK/manifest.yaml" >/dev/null
  wait_crd scaledobjects.keda.sh
  ready keda deployment/keda-operator deployment/keda-metrics-apiserver deployment/keda-admission
  kc wait --for=condition=Available apiservice/v1beta1.external.metrics.k8s.io --timeout=180s
}

# Trivy Operator, for the images and the configuration of the workloads. The rest of what it
# looks at (the nodes, the accounts, the compliance) and the namespaces of the system are left
# out: they would take the runner most of the time.
install_trivy() {
  manifest "https://raw.githubusercontent.com/aquasecurity/trivy-operator/$TRIVY_OPERATOR_COMMIT/deploy/static/trivy-operator.yaml" \
    "$TRIVY_OPERATOR_SHA256"
  sed -E -e 's/(OPERATOR_(RBAC|INFRA)_ASSESSMENT_SCANNER_ENABLED|OPERATOR_CLUSTER_COMPLIANCE_ENABLED): "true"/\1: "false"/' \
    -e '/name: OPERATOR_EXCLUDE_NAMESPACES/{n;s/value: ""/value: "kube-system,local-path-storage,trivy-system"/;}' \
    "$WORK/manifest.yaml" >"$WORK/trivy.yaml"
  [ "$(diff "$WORK/manifest.yaml" "$WORK/trivy.yaml" | grep -c '^>')" = 4 ] ||
    die "$EXIT_FAIL" "the manifest of Trivy Operator has other settings than expected"
  # Server-side: its CRDs are too big for the annotation of an apply.
  kc apply --server-side -f "$WORK/trivy.yaml" >/dev/null
  wait_crd vulnerabilityreports.aquasecurity.github.io
  ready trivy-system deployment/trivy-operator
}

# As the first, from the same image; `it.sh down` removes it too.
install_clusters() {
  need docker
  need kind
  read_versions
  check_kind_version
  check_node_image
  if ! cluster_exists "$SECOND_NAME"; then
    kind create cluster --name "$SECOND_NAME" --image "$KIND_NODE_IMAGE" \
      --config "$KIND_CONFIG" --kubeconfig "$SECOND_KCFG" --wait 180s
  fi
  chmod 600 "$SECOND_KCFG"
}

[ $# -eq 1 ] || tools_usage
[ "${KD_IT_PULL:-}" = "1" ] ||
  die "$EXIT_PREREQ" "the cluster pulls the images of $1: set KD_IT_PULL=1 to allow it"
need kubectl
need curl
guard
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
case "$1" in
  image) pull_image ;;
  argo-cd) install_argo_cd ;;
  external-secrets-2)
    install_external_secrets "$ESO_2_VERSION" "$ESO_2_SHA256"
    ;;
  external-secrets-3)
    install_external_secrets "$ESO_3_VERSION" "$ESO_3_SHA256"
    ;;
  cert-manager) install_cert_manager ;;
  metrics) install_metrics ;;
  argo-rollouts) install_argo_rollouts ;;
  kyverno-1.19) install_kyverno "$KYVERNO_1_19_VERSION" "$KYVERNO_1_19_SHA256" ;;
  kyverno-1.20) install_kyverno_1_20 ;;
  gatekeeper) install_gatekeeper ;;
  keda) install_keda ;;
  trivy) install_trivy ;;
  clusters) install_clusters ;;
  *) tools_usage ;;
esac
info "installed: $1"
