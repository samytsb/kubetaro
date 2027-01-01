#!/usr/bin/env bash
# tests/kind/ci-run.sh: runs integration tests that another job built, against kd-it.
#
# Usage: KD_IT_KIND=1 tests/kind/ci-run.sh <list> <subject>...
#
# <list> has one line per subject, a module of a test program: its name, the folder of its crate
# and the path of the program, as the build job of real-cluster.yml writes them. The subjects run
# one after another, since they share the cluster, each from the folder of its crate, as cargo
# does. All of them run, even after a failure.
#
# A test that finds no cluster, or not its tool, says that it is skipped and passes: here
# that is a failure, so that a green job is one whose tests ran.
set -euo pipefail

[ $# -ge 2 ] || {
  echo "usage: ci-run.sh <list> <subject>..." >&2
  exit 2
}
list=$1
shift
said=$(mktemp)
trap 'rm -f "$said"' EXIT
failed=()

for name in "$@"; do
  echo "::group::$name"
  line=$(grep "^$name " "$list") || {
    echo "$name was not built" >&2
    exit 2
  }
  read -r _ folder program <<<"$line"
  if ! (cd "$folder" && "$program" --nocapture "$name::") 2>&1 | tee "$said"; then
    failed+=("$name")
  elif grep -q ": skipped (" "$said"; then
    failed+=("$name (skipped)")
  elif ! grep -Eq "^test result: ok\. [1-9][0-9]* passed" "$said"; then
    failed+=("$name (no test)")
  fi
  echo "::endgroup::"
done

if [ "${#failed[@]}" -gt 0 ]; then
  printf '::error::failed: %s\n' "${failed[@]}"
  exit 1
fi
echo "passed: $*"
