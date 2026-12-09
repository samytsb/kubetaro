#!/bin/sh
# tests/kind/exec-plugin.sh: a fake exec credential plugin for the kd-it cluster.
#
# Prints an ExecCredential (client.authentication.k8s.io/v1) whose token is the
# content of $KD_IT_TOKEN_FILE (the TokenRequest token of the restricted
# ServiceAccount, written by tests/kind/it.sh load). When $KD_IT_EXEC_MARKER is set,
# appends one line to that file each time it runs, so that a test can prove that an
# unapproved plugin never ran. Writes one progress line on stderr (shown live by the
# app, never logged). POSIX sh.
set -eu
if [ -n "${KD_IT_EXEC_MARKER:-}" ]; then
  echo "ran" >>"$KD_IT_EXEC_MARKER"
fi
: "${KD_IT_TOKEN_FILE:?KD_IT_TOKEN_FILE is not set}"
[ -r "$KD_IT_TOKEN_FILE" ] || {
  echo "kd-it exec plugin: no token file" >&2
  exit 1
}
echo "kd-it exec plugin: issuing a token" >&2
# `read` is a builtin: the plugin works whatever PATH it gets. The token file has no
# final newline, so `read` returns non-zero after reading it.
token=""
IFS= read -r token <"$KD_IT_TOKEN_FILE" || true
[ -n "$token" ] || {
  echo "kd-it exec plugin: empty token file" >&2
  exit 1
}
printf '{"apiVersion":"client.authentication.k8s.io/v1","kind":"ExecCredential","status":{"token":"%s"}}\n' "$token"
