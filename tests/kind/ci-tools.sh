#!/usr/bin/env bash
# tests/kind/ci-tools.sh: kind, kubectl and helm for a job of real-cluster.yml.
#
# Usage: tests/kind/ci-tools.sh <folder> <3|4>
#
# Downloads the versions pinned in versions.env and tools.env (linux/amd64) into <folder>,
# each checked against its SHA-256 before it can run. The second argument is the major
# version of helm. Only for a runner of GitHub Actions: it refuses to run anywhere else.
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
# shellcheck source=versions.env
. "$SCRIPT_DIR/versions.env"
# shellcheck source=tools.env
. "$SCRIPT_DIR/tools.env"

die() {
  printf 'ci-tools.sh: error: %s\n' "$*" >&2
  exit 2
}

[ "${GITHUB_ACTIONS:-}" = "true" ] || die "only a runner of GitHub Actions downloads these tools"
[ "$(uname -s)/$(uname -m)" = "Linux/x86_64" ] || die "the pins are for linux/amd64"
[ $# -eq 2 ] || die "usage: ci-tools.sh <folder> <3|4>"

folder=$1
case "$2" in
  3) helm_version=$HELM_3_VERSION helm_sha=$HELM_3_SHA256 ;;
  4) helm_version=$HELM_4_VERSION helm_sha=$HELM_4_SHA256 ;;
  *) die "helm 3 or 4, not '$2'" ;;
esac

mkdir -p "$folder"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# fetch <url> <sha256> <file>
fetch() {
  curl --fail --silent --show-error --location --proto '=https' --retry 3 --max-time 300 \
    --output "$3" "$1"
  printf '%s  %s\n' "$2" "$3" | sha256sum --check --quiet - || die "wrong checksum: $1"
}

fetch "https://github.com/kubernetes-sigs/kind/releases/download/$KIND_VERSION/kind-linux-amd64" \
  "$KIND_SHA256" "$work/kind"
fetch "https://dl.k8s.io/release/$KUBECTL_VERSION/bin/linux/amd64/kubectl" \
  "$KUBECTL_SHA256" "$work/kubectl"
fetch "https://get.helm.sh/helm-$helm_version-linux-amd64.tar.gz" "$helm_sha" "$work/helm.tar.gz"
tar -xzf "$work/helm.tar.gz" -C "$work" linux-amd64/helm

install -m 0755 "$work/kind" "$work/kubectl" "$work/linux-amd64/helm" "$folder/"
"$folder/kind" version
"$folder/kubectl" version --client
"$folder/helm" version --short
