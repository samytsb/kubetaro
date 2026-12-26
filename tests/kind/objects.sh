#!/usr/bin/env bash
# tests/kind/objects.sh: what a real cluster answers about the policies of an engine, kept as
# files: they are the models of the fixtures of the tests that need no cluster.
#
# Usage: tests/kind/objects.sh <kyverno-old|kyverno|gatekeeper>
#
#   kyverno-old   applies the samples of the family `kyverno.io` and waits for their reports;
#                 tools.sh does it by itself before it installs Kyverno 1.20 over 1.19
#   kyverno       the same with the samples of both families, then writes the files
#   gatekeeper    applies the samples, waits for an audit, then writes the files
#
# Run it after `tools.sh <the engine>`. The files go to private/objects (never committed):
#   served.txt            the kinds and the versions the cluster serves for the engine
#   <kind>.json           every object of the kind, with its status and its managed fields
#   <kind>.txt            the columns `kubectl get -o wide` prints for them
#   arguments.json        the arguments of its programs
#   applied-<file>.txt    what `kubectl apply` said of each sample, warnings and refusals
#   refused-*.txt         the message of a creation, or of a change, that is refused
# None of them holds a Secret: no kind but those of the engine is read.
#
# It uses the guards of it.sh. Exit codes: 0 success, 1 failure, 2 usage error.
set -euo pipefail

TOOLS_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
# shellcheck source=it.sh
. "$TOOLS_DIR/it.sh"
# shellcheck source=tools.env
. "$TOOLS_DIR/tools.env"

OUT="$PRIVATE_DIR/objects"
NS_SAMPLES=kd-it-samples

objects_usage() {
  sed -n '5,11p' "$TOOLS_DIR/objects.sh" | sed 's/^# \{0,1\}//' >&2
  exit "$EXIT_PREREQ"
}

# samples <file>: applies each object of tools/<file>.yaml by itself, twice when the
# first answer is a refusal (a kind that a sample just made), and keeps what was said.
samples() {
  local file=$1 said="$OUT/applied-$1.txt" folder part
  folder=$(mktemp -d)
  sed "s|__KD_IT_BUSYBOX_IMAGE__|$BUSYBOX_IMAGE|g" "$TOOLS_DIR/tools/$file.yaml" |
    awk -v folder="$folder" 'BEGIN { part = 10 } /^---$/ { part++; next }
      { print > (folder "/" part ".yaml") }'
  : >"$said"
  for part in "$folder"/*.yaml; do
    if ! kc apply -f "$part" >"$folder/said" 2>&1; then
      sleep 10
      kc apply -f "$part" >"$folder/said" 2>&1 || true
    fi
    cat "$folder/said" >>"$said"
  done
  rm -rf "$folder"
  cat "$said"
}

# refused <name> <command>...: a command that the engine should refuse, and its message.
refused() {
  local name=$1
  shift
  if "$@" >"$OUT/refused-$name.txt" 2>&1; then
    echo "it was accepted" >>"$OUT/refused-$name.txt"
  fi
  cat "$OUT/refused-$name.txt"
}

# waits <seconds> <what> <command>...: until the command succeeds. Not a failure: what is there
# is written anyway, and the output says that it is not whole.
waits() {
  local most=$1 what=$2 waited=0
  shift 2
  until "$@" >/dev/null 2>&1; do
    waited=$((waited + 5))
    if [ "$waited" -ge "$most" ]; then
      info "warning: still not there after ${most}s: $what"
      return 0
    fi
    sleep 5
  done
}

# written <api group>: the kinds the cluster serves for the group, and all their objects.
written() {
  local group=$1 kind
  {
    echo "--- $group"
    kc get --raw "/apis/$group" | jq -r '.versions[].groupVersion'
    kc api-resources --api-group="$group" -o wide
  } >>"$OUT/served.txt"
  kc api-resources --api-group="$group" -o name | while read -r kind; do
    kc get "$kind" --all-namespaces -o json --show-managed-fields >"$OUT/$kind.json"
    kc get "$kind" --all-namespaces -o wide >"$OUT/$kind.txt" 2>&1
  done
}

# arguments <namespace>: the arguments of each Deployment.
arguments() {
  kc -n "$1" get deployments -o json |
    jq '[.items[] | {name: .metadata.name, containers: [.spec.template.spec.containers[]
      | {name, image, args}]}]' >"$OUT/arguments.json"
}

# Whether every Deployment of the samples has a report where the policy $1 is.
reported() {
  kc -n "$NS_SAMPLES" get policyreports.wgpolicyk8s.io -o json |
    jq -e --arg policy "$1" '[.items[] | select(.scope.kind == "Deployment")
      | select(any(.results[]?; .policy == $policy)) | .scope.name] | length >= 2'
}

with_label() {
  kc -n "$NS_SAMPLES" create configmap "$1" --dry-run=client -o json |
    jq --arg value "$2" '.metadata.labels = {"kd-it-refuse": $value}' >"$OUT/.try.json"
  kc create -f "$OUT/.try.json"
}

kyverno_old() {
  samples samples-kyverno
  samples samples-kyverno-old
  waits 240 "the reports of the old family" reported kd-it-old-team
  refused old-creation with_label refused-old old
}

kyverno() {
  if [ -f "$OUT/applied-samples-kyverno-old.txt" ]; then
    # Kyverno 1.20: the old family was applied under 1.19. What becomes of it now.
    refused old-policy-new-label kc label clusterpolicy.kyverno.io kd-it-old-team kd-it=changed
    refused old-policy-new-mode kc patch clusterpolicy.kyverno.io kd-it-old-mixed --type=json \
      -p '[{"op":"replace","path":"/spec/rules/0/validate/failureAction","value":"Audit"}]'
    refused old-creation-after with_label refused-old-after old
    sed 's/name: kd-it-old/name: kd-it-late/' "$TOOLS_DIR/tools/samples-kyverno-old.yaml" \
      >"$OUT/.late.yaml"
    refused old-policies-after kc create -f "$OUT/.late.yaml"
  else
    kyverno_old
  fi
  samples samples-kyverno-new
  waits 240 "the reports of the new family" reported kd-it-new-team
  refused new-creation with_label refused-new new
  # What comes of a policy that makes and of one that changes.
  kc create namespace kd-it-made-one >/dev/null
  kc -n "$NS_SAMPLES" create configmap changed >/dev/null
  waits 60 "the ConfigMap that Kyverno makes" kc -n kd-it-made-one get configmap made-by-kyverno
  local group
  for group in kyverno.io policies.kyverno.io wgpolicyk8s.io reports.kyverno.io; do
    written "$group"
  done
  # Those the API server applies itself.
  kc get validatingadmissionpolicies,validatingadmissionpolicybindings -o json \
    >"$OUT/validatingadmissionpolicies.json"
  arguments kyverno
}

# Whether an audit saw every ConfigMap.
audited() {
  kc get kditlabels.constraints.gatekeeper.sh kd-it-dryrun -o json |
    jq -e '.status.totalViolations >= 25'
}

gatekeeper() {
  samples samples-gatekeeper
  local number
  for number in $(seq 10 34); do
    kc -n "$NS_SAMPLES" create configmap "bare-$number" >/dev/null
  done
  refused gatekeeper-creation with_label refused gatekeeper
  refused gatekeeper-warning kc -n "$NS_SAMPLES" patch deployment bare --type=merge \
    -p '{"metadata":{"annotations":{"kd-it":"changed"}}}'
  waits 300 "an audit of all the objects" audited
  local group
  for group in templates.gatekeeper.sh constraints.gatekeeper.sh config.gatekeeper.sh \
    status.gatekeeper.sh; do
    written "$group"
  done
  arguments gatekeeper-system
}

[ $# -eq 1 ] || objects_usage
need kubectl
need jq
guard
mkdir -p "$OUT"
case "$1" in
  kyverno-old) kyverno_old ;;
  kyverno) kyverno ;;
  gatekeeper) gatekeeper ;;
  *) objects_usage ;;
esac
rm -f "$OUT/.try.json" "$OUT/.late.yaml"
info "written: $OUT"
