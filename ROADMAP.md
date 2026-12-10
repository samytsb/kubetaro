# Roadmap

Kubetaro is pre-alpha and has no release yet. This page says what works today, what
is left for v0.1 and what comes after. It gives no dates.

> **The live mode has only run against a local kind cluster.** The opt-in kind tests
> pass on Kubernetes v1.37.0 and `kd probe` reads that cluster (see "Not verified
> yet"); no managed cluster (EKS, GKE, AKS, OpenShift) has been tried. Every live test
> that runs by default, in CI too, uses kd-core's in-process `FakeApiServer` (with the
> real auth layer and fake exec plugins written into temp folders) or a fixture
> kubeconfig whose server is `127.0.0.1`, where nothing listens. The assistant has only
> talked to a fake OpenAI-compatible server in the same process, and exec and
> port-forwards never ran a real kubectl. Treat the live mode and the assistant as a
> preview.

## What works today

Built, and tested on fixtures, fake scripts and in-process fake servers:

- **A live host that writes only through protected actions.** The kubeconfig is
  merged as kubectl does. Exec plugins run only after your approval, with the
  environment of your login shell.
  `SelfSubjectReview` confirms your identity, and the local cache keeps one partition
  per identity. The app watches Pods, ExternalSecrets, SecretStores,
  ClusterSecretStores and two filtered Event streams, and Secret and ConfigMap metadata
  only in the namespaces it needs. A refused cluster-wide watch falls back to
  per-namespace watches, and a line over the list says how many namespaces the view is
  limited to, with a `kubectl auth can-i` command to copy. A context with
  `insecure-skip-tls-verify` shows a "TLS not verified" badge. Every request is listed
  in [docs/network.md](docs/network.md). The one write is the delete of one object,
  after you type its name, with its uid as precondition.
- **A persistent cache.** The last known state is the first frame at startup. The
  change journal is kept 7 days and 500 MB at most; a damaged file is rebuilt; caches
  unused for 30 days are evicted, and above 2 GB in all, the oldest journal entries of
  the other caches go first.
- **The screens**, in the "Triage" design ([DESIGN.md](DESIGN.md)): a full-height
  sidebar with the context switcher, the failing or watch counts of its entries and the
  connection in its foot, and one main bar per screen. The "Overview" dashboard with
  its local history (1 h, 24 h, 7 days); the lists (Pods, External Secrets with a
  24-hour history per ExternalSecret, Argo CD, cert-manager, a generic table for every
  basic kind and every custom resource), each with saved views, filter tokens and a
  peek of the selected row. Pods, ExternalSecrets, Argo CD Applications and
  cert-manager Certificates share one "Why?" (cert-manager follows the issuance chain
  down to the ACME Challenges).
- **The Issues screen**, where the app opens (⌘0): every problem the app already
  reads, Critical then Needs attention, with the problems that share one root cause
  merged into one issue (a store that denies access, its ExternalSecrets, their Secret
  and the Pods that cannot start). Tabs Open, Watching and Resolved today. Its pane
  shows the "Why?" and, for an RBAC denial, a `kubectl auth can-i` command to copy.
  Moving over the list sends nothing.
- **The detail page** of an object (Overview with its related objects, Why, Events,
  read-only YAML) and the **streaming logs** of a Pod (the previous run too, a level
  filter, a search, a download of the lines).
- **"Copy chain"**: the chain as Markdown or JSON, without any Secret value.
- **The command palette** (⌘K) and the shortcuts sheet (`?`). The palette finds by
  name any object the app already holds (Pods, Deployments, ExternalSecrets, stores,
  the Secrets it watches, Argo CD Applications, Certificates, the rows of open tables)
  and lists its actions; a protected one still asks for a typed name. ⌘⇧N picks the
  namespace of the list shown. Searching reads memory only and sends nothing.
- **Three protected actions**: delete one object (after you type its name, with what
  deleting it does shown first), exec in your system terminal, and "Reveal key X",
  which reads one Secret once and keeps only key X, in memory, masked after 30 s. Exec
  and reveal ask you to type the cluster's short name first.
- **Port-forward** (`⇧F` on a Pod, Service, Deployment or StatefulSet). A dialog names
  the context, the object and the ports, and nothing runs before "Start". The app then
  runs `kubectl port-forward` on 127.0.0.1 only, as a child process; any process of
  this machine can connect to it while it runs. The sidebar lists the forwards
  ("Port-forwards"): copy the URL, open it, stop it, start it again. A forward stops
  with Stop, on a context switch, at quit and on a relaunch; a hard kill of the app can
  leave kubectl running ([SECURITY.md](SECURITY.md#scope)).
- **The cluster assistant** (⌘J), off until you set it up. It sends your questions and
  what it reads to the OpenAI-compatible server you choose (base URL and model in
  `preferences.toml`, the API key in the macOS Keychain): lists the app holds, objects
  as YAML without Secret values or literal env values, events, log tails, the "Why?"
  chain and the issues. To the cluster it sends only GETs. It only proposes a delete or
  a port-forward, as a card that opens the usual dialog. It never reads Secret values,
  so it cannot send them; text that looks like a token is replaced with `[REDACTED]` (a
  heuristic). The conversation stays in memory and is cleared on a context switch and
  at quit. What it sends is in [docs/network.md](docs/network.md).
- **The context picker** (⌘O), with the context switch inside the app. The app opens
  the context of `--context`; else, on the first launch, the picker, and nothing is
  contacted until you pick; else the kubeconfig's `current-context` when its
  authentication is supported; else the picker again. Environments (PROD, STAGING, DEV,
  LOCAL) are guessed from the context name or a local server address, or set by hand
  (⌘E); they are labels only: every context is treated as production. "Open a
  kubeconfig file…" adds a file's contexts to the list and remembers the file from one
  launch to the next; it never changes which context opens at launch.
- **Logins** in the banner: the device code and the login URL of an interactive login;
  after a failure, the command to run again by hand (a button copies it, the app never
  runs it), the install hint of a plugin not found, and the last lines the exec plugin
  printed on stderr, cleaned, shown in the window only.
- **The diagnostic report**, previewed and copied by you, never sent; it names no
  object, user or server.
- **The `kd` command line**: `kd contexts`, `kd print-env`, `kd probe --context <name>`.
- **A local macOS app**: `cargo xtask bundle --install` (not signed or notarized).
- **An English UI by default, with locale files**: one JSON file per language (English,
  French, Spanish, German, Brazilian Portuguese) in `kd-catalog`, the rules that are not
  words (plurals, numbers, dates, French typography) in Rust. The language button of the
  sidebar foot switches the whole window at once and remembers the choice
  (`preferences.toml`, written by the app); `--lang` sets the language of one run. The
  lines the exec script prints follow the language of the UI.

The theme is dark only.

## Not verified yet

- **A real API server beyond kind.** The kind integration tests (`kind_*` in kd-core
  and kd-shell, on the local `kd-it` cluster of [tests/kind/it.sh](tests/kind/it.sh))
  pass on Kubernetes v1.37.0, but they are opt-in (`KD_IT_KIND=1`) and not part of CI.
  They need the `kindest/node` image pinned in
  [tests/kind/versions.env](tests/kind/versions.env) to be present already: the script
  pulls no image. They confirm what the fakes assume: the metadata media types on
  WATCH, `sendInitialEvents`, the 410 relist path, the RBAC fallback to per-namespace
  watches, `SelfSubjectReview`, and the recovery after an API server restart (its first
  run found a fallback that never ended after a short 403). They do not check the
  `Table` reads (generic browser, overview, Issues), Pod logs, the delete, Argo CD or
  cert-manager.
- **A real cluster.** `kd probe` read the kind cluster. The author still runs
  `kd probe --context <name>` on their own clusters (read only, throwaway store), then
  the app.
- **A real window.** No automated check opens a real window. The screens are checked
  as the standalone pages that the SSR tests of the app write (`KD_DIOXUS_DUMP_DIR`, see
  [crates/ui-dioxus/README.md](crates/ui-dioxus/README.md)), rendered by a headless
  browser. Mouse interactions are tested through the keyboard reducer and the rendered
  HTML only. The content security policy at runtime, the refusal of a foreign connection
  to the local WebSocket (checked by hand), the `kd://` stylesheet, resize events, DOM
  focus and the width of the docked peek are not checked automatically. The live
  states, the copy of the login command, the protected dialogs, the language menu and
  the restart after a panic never ran in a real window. The port-forward dialog, its
  list and popover, the assistant panel and its settings, and the context switch
  confirmation are checked as rendered HTML only; no test opens the system panel of
  "Open a kubeconfig file…".
- **A real terminal.** Exec plugins and the login-shell reader start in a new session
  (`setsid`), with no controlling terminal; this was never checked with the app started
  from a real terminal. Exec was tested with a recording launcher only: no terminal
  window was opened and kubectl never ran.
- **A real port-forward.** It was tested with fake `kubectl` scripts: their output and
  the kill of their whole process group are checked, but `kubectl port-forward` never
  ran and no connection went through a forwarded port.
- **The delete on a real API server.** It was sent to `FakeApiServer` only: the uid
  precondition, `propagationPolicy: Background`, a 409 and an object with finalizers
  leaving through the watch were never seen on a real server.
- **A real assistant server.** The assistant was tested against a fake
  OpenAI-compatible server in the same process, with its key in memory: no real model,
  no real server and no Keychain were used.
- **A real Argo CD, a real cert-manager and a real cache.**
- **Linux.** The Linux build of the app (WebKitGTK 4.1, GTK3, libxdo) is not verified,
  and CI builds and tests on macOS only.

## Next

Nothing new is decided beyond the lists of this page. The redesign of the main screens
("Triage", [DESIGN.md](DESIGN.md)) is built: see "What works today".

## Left for v0.1

- **Signed releases** for macOS and Linux: signing, notarization, a Homebrew cask.
- **Supervision.** A panicking watch task ends silently and is restarted only on the
  next reconcile. A panic of the engine or I/O thread relaunches the whole app; there
  is no restart of one thread.
- **The Pod chain.** The targeted metadata GETs that prove an absence (absent with a
  404, checked at a given time) are not wired.
- **Watches.** The storage version of the ESO CRDs is not read (discovery picks `v1`,
  then `v1beta1`). A relist of the ExternalSecret Event watch drops the Warning Events
  for the time of their own relist. The Secret and ConfigMap watches that follow the
  selected Pod stop only when the set of namespaces of interest changes. The clock skew
  between the machine and the API server is not taken into account.
- **Disabled buttons**: deleting the cache of another identity, choosing the namespaces
  of a view limited by the namespace cap. A plugin folder added from the banner
  ("Add folder…") has no button to remove it: delete its entry from the
  `plugin_folders` list in `preferences.toml` while the app is closed. A file chosen
  from the banner ("Choose file…") cannot help while a launch source itself (a
  `--kubeconfig` file, `~/.kube/config`) is unreadable: the list stays empty and the
  file reads "Not read" until that source is fixed.
- **Catalog texts the app does not use.** The dedicated text of the context switch
  confirmation is not used yet.
- **The generic browser.** One live test opens a generic table over the fake cluster
  (the ExternalSecrets of one namespace); no test opens the table of a built-in kind or
  the generic Secrets page live. A detail refreshes only when its row changes; some
  built-in kinds are hidden (Leases, webhooks, CSI objects, ReplicationControllers,
  Endpoints).
- **The dashboard.** Its "Recent events" card has no "see all" list (the Issues screen
  links to the Events list). History buckets are aligned on UTC, not local time. A
  period without a sample is drawn at 0 in the area charts (its tooltip says why).
- **Port-forwards.** A hard kill of the app (SIGKILL, power loss) leaves kubectl
  running until you kill it. A running forward accepts any connection from this
  machine, as `kubectl port-forward` does, and a failed one does not reconnect.
- **The assistant.** Its key is kept in the macOS Keychain only: outside macOS it
  cannot be set up. Its redaction is a heuristic both ways: a credential that does not
  look like one can pass, and a name that looks like a key is hidden (`sk-`, then 16
  characters or more with a digit or a capital, as in `sk-payments-worker-0`). Models
  that need their reasoning sent back during tool calls fail with the server's error.
- **Buffers in memory.** Outside macOS the clipboard is not cleared after a reveal. The
  TLS and HTTP buffers of the transport and the heap of the webview are not wiped after
  a reveal, nor the buffers that held the answer to the delete of a Secret (the app
  never reads it).
- **Transport tests**: HTTP/2 end to end, keep-alive against a silent peer, and
  certificates generated in the test instead of committed throwaway ones.
- **Core tests.** The replay fixture `s1-cluster.jsonl` is generated, not recorded on a
  cluster; the kubectl Status golden values are derived by hand (the opt-in
  `kind_golden` test compares them with a real `kubectl get pods`); the end-to-end
  scenarios cover env `secretKeyRef` only; the memory size of a Pod in the store is not
  measured.
- **A troubleshooting section** in the README.
- **Before publishing and the first release.** A maintenance commitment (release cadence,
  what happens if the project stops) is still to be written. No crate or document gives
  the repository URL yet. The GitHub Actions are pinned by tag (`actions/checkout@v4`),
  to be pinned by commit SHA before the first release; the gitleaks image is pinned by
  tag too.

## After v0.1

- A light theme (v0.2). Its tokens exist, and their contrast is tested.
- A sync latency chart per store, which needs Prometheus (v0.2).
- Signed automatic updates, opt-in (v0.3). Without opting in, the app sends no update
  request (its outbound calls are listed in [docs/network.md](docs/network.md)).
- A trademark policy for the name Kubetaro.
