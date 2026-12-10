# Security policy

## Supported versions

Kubetaro is pre-alpha. Only the latest release and the `main` branch are supported.

## Reporting a vulnerability

Report it privately through GitHub private vulnerability reporting: open the **Security**
tab of the repository, then **Report a vulnerability**. Do not open a public issue, pull
request or discussion for it. The report and the fix stay in the private advisory until
the fix is published.

Say what you ran (commit, OS, command line), what you expected and what happened. Never
put real cluster data, a kubeconfig, a token or a Secret value in a report: reproduce on a
local kind cluster, or use placeholders.

## Scope

In scope:

- a Secret value or a credential (token, client key, exec plugin argument or environment
  value, plugin stderr) that reaches the logs, the local store, the clipboard or the
  chain JSON or Markdown ("Copy chain"). The one intended exception is the copy of a
  revealed key, which uses the concealed pasteboard type and is cleared after 30 s on
  macOS;
- an exec plugin that runs without your approval, or after its program, arguments or
  environment changed without a new approval;
- a plugin folder added with "Add folder…" (kept in `plugin_folders` of
  `preferences.toml`) that shadows a program found earlier in the login-shell PATH or
  the `extra_path` of `settings.toml`, or a plugin found there that runs without its
  approval;
- a bypass of the protected actions (delete, exec, "Reveal key X") or of their typed
  confirmation (the object's name for a delete, the cluster's short name for the other
  two), which the host checks;
- any DELETE other than the one confirmed object, or without its uid precondition, and
  any PUT or PATCH;
- a port-forward that listens on anything but 127.0.0.1, starts without the dialog's
  Start, or outlives a Stop, a context switch, a quit or a relaunch;
- a login command opened in a terminal without a click on "Run in terminal", a
  command there other than `aws sso login [--profile <name>]`, `gcloud auth login` or
  `az login` (a plain profile name only), or a login script that holds a token, a plugin
  argument or an environment value other than the PATH of plugins;
- injection into the webview: markup or script from cluster data, a way around the
  content security policy, a navigation away from the app;
- a Secret value, a token, the API key or a URL with credentials that reaches the
  assistant server, a log or a file; a write or a context switch done by the assistant; a
  proposal that acts without the user's confirmation in the usual dialog;
- any network request beyond the ones listed in [docs/network.md](docs/network.md).

Known limits, documented in the code and not new reports: the clipboard is not cleared
after a reveal outside macOS; the TLS and HTTP buffers of the transport and the heap of
the webview are not wiped after a reveal; the answer to a Secret's DELETE holds its data:
the app never reads it, but the transport buffers are not wiped; what an exec plugin
contacts to get a token is the plugin's own traffic; a running port-forward accepts any
connection from this machine (any local process or user), as `kubectl port-forward`
does; a hard kill of the app (SIGKILL, power loss) leaves kubectl running until you kill
it; on Windows there is no process group: Stop and a context switch end the kubectl
process only (not a credential plugin it started), and a port-forward outlives a quit or
a relaunch after a panic. The optional assistant sends cluster data (names, YAML, events,
logs) to the server you chose: choose one you trust. Its redaction is heuristic: a
credential that does not look like one (a short password in a log line) can pass. Text the
assistant reads (logs, annotations) can try to steer the model (prompt injection): it can
still only read and propose. macOS may ask for Keychain access after each rebuild of an
unsigned binary. Models that require their reasoning sent back during tool calls fail with
the server's error.
