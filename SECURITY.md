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
  chain JSON or Markdown ("Copy chain"). The intended exceptions are the Copy button of
  a Secret value, which uses the concealed pasteboard type and is cleared after 30 s on
  macOS, and the YAML tab's Copy of a Secret read in full, a plain copy of its data in
  base64 (see the known limits);
- an archive or a name of a container that makes a copy of its files write, or lead a link,
  outside the folder of the copy, or that changes what the app runs in the container;
- a path, a name or a content of the files of a container that reaches the logs, the cache,
  the diagnostic report or the assistant;
- anything typed or shown in a shell of the app that reaches the logs, the disk, the
  diagnostic report or the assistant, or text of a container that makes the app do
  something else than draw it (set the clipboard, open a link, type in the shell);
- a value of a Helm release (typed in the editor, read from a revision, given by a dry run) or
  a text that `helm` answered that reaches an argument of a program, a file, the logs, the
  cache, the diagnostic report or the assistant; a value of a Secret shown in what an upgrade
  or a roll back changes; a name, a version, an address or a path that `helm` reads as an
  option; an upgrade or a roll back of another release, revision, chart or values than the
  ones shown, or run on another context;
- an exec plugin that runs without your approval, or after its program, arguments or
  environment changed without a new approval;
- a plugin folder added with "Add folder…" (kept in `plugin_folders` of
  `preferences.toml`) that shadows a program found earlier in the login-shell PATH or
  the `extra_path` of `settings.toml`, or a plugin found there that runs without its
  approval;
- a bypass of the protected actions (delete, edit, scale, restart, cordon, uncordon,
  suspend, resume, trigger, drain, exec, a debug container, a file sent to a container, and the
  upgrade and the roll back of a Helm release) or of their confirmation dialog, which the
  host checks: an action that runs without a press on its action button, a press that
  runs on another request, context, identity or (for a delete, an edit, a scale, a
  restart, a cordon, a suspend or a trigger) object or uid than the dialog showed, an
  edit sent with another patch or resourceVersion than its dialog showed, a scale sent
  with another replica count than its dialog showed, a trigger that creates a Job of
  another name than its dialog showed, a drain that runs another command than
  `kubectl drain <node> --ignore-daemonsets --delete-emptydir-data` on the context of
  the dialog, or an edit, a scale, a restart, a cordon, a suspend, a trigger or a drain
  proposed, prepared, checked or confirmed by the assistant;
- any write other than the listed ones (the `DELETE` of one confirmed object with its
  uid precondition; the JSON merge `PATCH` of one edited object, its dry run, then the
  one confirmed, with its uid and resourceVersion; the JSON merge `PATCH` of one
  confirmed scale, with its uid and `spec.replicas` only; the JSON merge `PATCH` of one
  confirmed restart, with its uid and the `kubectl.kubernetes.io/restartedAt`
  annotation of its Pod template only; the JSON merge `PATCH` of one confirmed cordon
  or uncordon of a Node, with its uid and `spec.unschedulable` only; the JSON merge
  `PATCH` of one confirmed suspend or resume of a CronJob, with its uid and
  `spec.suspend` only; the `POST` of one Job of a confirmed trigger, after one `GET` of
  its CronJob whose uid must be the one shown, with the Job template of that CronJob,
  the `cronjob.kubernetes.io/instantiate: manual` annotation and its ownerReference
  only; the `PATCH` of `pods/ephemeralcontainers` of one confirmed debug container, with the
  uid of its Pod and that one container only), or one sent without the confirmation. A drain
  sends nothing itself: kubectl does, in your terminal. Neither does the change of a Helm
  release: your `helm` does;
- a debug container with another image, other rights or beside another container than its
  dialog showed, one added or proposed by the assistant, or one that keeps running once the
  app closed its shell, quit or lost the cluster;
- a port-forward that listens on anything but 127.0.0.1, starts without the dialog's
  Start, or outlives a Stop, a context switch, a quit or a relaunch;
- a login command opened in a terminal without a click on "Run in terminal", a
  command there other than `aws sso login [--profile <name>]`, `gcloud auth login` or
  `az login` (a plain profile name only), or a login script that holds a token, a plugin
  argument or an environment value other than the PATH of plugins;
- injection into the webview: markup or script from cluster data, a way around the
  content security policy, a navigation away from the app;
- a Secret value (a Secret value shown in the app included), a token, the API key or a
  URL with credentials that reaches the assistant server, a log or a file; a write or a context switch done by the assistant; a
  proposal that acts without the user's confirmation in the usual dialog;
- any network request beyond the ones listed in [docs/network.md](docs/network.md).

Known limits, documented in the code and not new reports: the clipboard is not cleared
after a value copy outside macOS; the TLS and HTTP buffers of the transport, the YAML
text of a Secret and the heap of the webview are not wiped after values are shown; shown
values stay on screen until you leave the Secret, press Hide, or it changes: there is no
timer and no masking when the window loses focus (the old Reveal had both); the YAML
tab's Copy puts every value of the Secret, in base64, on the general clipboard, which
clipboard managers and Universal Clipboard can keep; the YAML tab is a snapshot: it is
not refreshed when the Secret changes while the tab stays open, unless values were
shown; the answer to a Secret's DELETE holds its data:
the app never reads it, but the transport buffers are not wiped; while you edit an
object in its YAML tab, the draft lives in the webview (and, for a Secret, holds its
data in base64): the host keeps the object read for the edit in memory only, and no
draft, patch or Secret value reaches a log, the store or the assistant, but the heap of
the webview is not wiped; what a shell shows and what you type in it are not wiped from
memory either once it is closed; a debug container has one more right than the others
(`SYS_PTRACE`, unless you take the restricted rights), can read the processes of the container
it is beside, runs the image you name, and stays listed in its Pod, stopped, until the Pod is
replaced; with an image whose `sh` cannot wait for a limited time (dash without bash), one the
app added and never reached, because it quit at that moment, is not ended after 90 s; a copy of
the files of a container is a plain file in
your Downloads folder, for your account only, that nothing removes; what an exec plugin
contacts to get a token is the plugin's own traffic; a running port-forward accepts any
connection from this machine (any local process or user), as `kubectl port-forward`
does; a hard kill of the app (SIGKILL, power loss) leaves kubectl running until you kill
it; the same kill leaves a `helm` that changes a release running to its end; the values of a
Helm release you edit live in the webview, whose heap is not wiped, and what `helm` answers
can quote one of them on screen; a value under 4 characters (6 for a number) is hidden in what
changes only when it is the whole text; on Windows, which has no process group, the app
ends kubectl and what it started with `taskkill`, so a process whose parent is already gone is missed. The optional assistant
sends cluster data (names, YAML, events, logs) to the server you chose: choose one you
trust. Its redaction is heuristic: a
credential that does not look like one (a short password in a log line) can pass, and a
Secret value you type or paste into a question is only caught by that redaction. Its API
key stays in the memory of the app while it runs, saved or not, and the heap of the webview
you type it in is not wiped. Text the assistant reads (logs, annotations) can try to steer
the model (prompt injection): it can still only read and propose. macOS may ask for
Keychain access after each rebuild of an unsigned binary. On Linux the API key crosses your
session bus as it is, and any program you run can ask an unlocked keyring for it; on Windows
any program you run can read it in the Credential Manager. Models that require their
reasoning sent back during tool calls fail with the server's error.
