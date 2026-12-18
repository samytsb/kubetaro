# Kubetaro

Kubetaro is a desktop Kubernetes client written in Rust. It is built around a **"Why?"
chain**: from an object in error, it follows references and conditions down to the root
cause. For example:

*SecretStore in `AccessDenied` → ExternalSecret failing → Secret without its `password` key
→ Pods in `CreateContainerConfigError`*

## How it works

- **Your kubeconfig, one context at a time.** The app watches the cluster and keeps the
  last known state in a local cache, shown at the next start.
- **Screens.** Issues lists the problems the app detects (failing Pods, External
  Secrets and their stores, Deployments, Nodes, volume claims, Argo CD Applications,
  cert-manager Certificates) and merges those that share a root cause. Every kind has a list
  (Pods, External Secrets, Argo CD Applications, cert-manager Certificates…). A click on
  a row, or Enter, opens its details in a drawer on the right, as in Lens: events, logs,
  YAML and, for an object that fails, the "Why?" chain. The list stays usable beside it,
  and j/k move the drawer from row to row. Escape closes it; `z` gives it the whole
  main panel (the list hides) and back; drag its left edge to resize it. After you pick a context, the app
  opens on the cluster Overview. The drawer shows the actions of the object on one bar:
  Edit and Delete on every kind, and Logs, Shell, Port-forward, Scale (a Deployment,
  StatefulSet or ReplicaSet), Restart (a Deployment, StatefulSet or DaemonSet),
  Cordon or Uncordon and Drain (a Node), Trigger and Suspend or Resume (a CronJob)
  where they apply. Drain runs `kubectl drain` in your terminal; Trigger creates a Job
  from the CronJob's template now.
  Edit (⌘E) turns the YAML tab into an editor: "Check…" asks the cluster for a dry
  run, then a dialog lists the changed fields before "Apply" sends the change. Leaving
  a changed draft asks first. Each row has the same actions in its menu:
  "⋮" at its end, a right-click, or ⇧F10. In the detail of a Service, a Deployment, a
  StatefulSet or a Pod, each declared TCP port has its own Forward button; the running
  forwards have their page under Network. The sidebar is one tree, as in Lens: the kinds
  the cluster serves and you may list, by section. That includes the less common
  built-in kinds: Endpoints, ReplicationControllers, Leases, RuntimeClasses, the
  admission webhooks, APIServices, CSRs, the CSI kinds, VolumeAttachments, FlowSchemas
  and PriorityLevelConfigurations. Every list and Issues share one
  search (`/`): it matches the name, the namespace, the status, any column, and labels
  (`app=web`); `c` picks the columns of a list. ⌘K opens the command palette, which
  goes to any of them by name, and `?` lists the keyboard shortcuts.
- **Reads first.** Secrets are listed and watched as metadata only. Their values are read
  only when you press "Show values" on a Secret, or open its YAML tab: one GET of that
  Secret, like `kubectl get secret`, and only if your account may read it. Delete, edit,
  scale, restart, cordon, drain, trigger, suspend and shell ask for confirmation in a
  dialog first, on every context; a
  scale dialog shows "3 → 5" and warns when an autoscaler or Argo CD may set it back;
  an edit dialog never shows a Secret value. The assistant never
  receives Secret values.
- **Exec plugins** of your kubeconfig (`aws`, `gke-gcloud-auth-plugin`, `kubelogin`…)
  run only after you approve them.
- **Network.** The app contacts only the API servers of your kubeconfig, the exec
  plugins it configures and, if you set one up, the assistant server. No telemetry.
  [docs/network.md](docs/network.md) lists every request.
- **Optional assistant.** It answers questions about the cluster through an
  OpenAI-compatible server you set up.
- **Languages.** English, French, Spanish, German and Portuguese.

## Install

Each [release](https://github.com/samytsb/kubetaro/releases/latest) has an archive for
macOS; the releases after 0.1.0 also have one for Linux.

**macOS** (Apple silicon): download `Kubetaro-<version>-macos-arm64.zip`, open it and
move `Kubetaro.app` to `~/Applications`. The app is not signed, so macOS blocks its first
launch: allow it in System Settings > Privacy & Security > Open Anyway, or remove the
quarantine flag:

```sh
xattr -dr com.apple.quarantine ~/Applications/Kubetaro.app
```

**Linux** (x86_64): download `Kubetaro-<version>-linux-x86_64.tar.gz`. The Linux build
is new: it is built for each release, but not yet tried much on a Linux desktop. It needs
WebKitGTK 4.1, libxdo and glibc 2.39 or later (Ubuntu 24.04, Debian 13, Fedora 40). The
assistant cannot keep an API key there yet, as there is no Keychain.

```sh
sudo apt install libwebkit2gtk-4.1-0 libxdo3   # Debian, Ubuntu
tar -xzf Kubetaro-<version>-linux-x86_64.tar.gz
cd Kubetaro-<version>-linux-x86_64
install -Dm755 kubetaro ~/.local/bin/kubetaro
install -Dm644 kubetaro.desktop ~/.local/share/applications/kubetaro.desktop
install -Dm644 kubetaro.svg ~/.local/share/icons/hicolor/scalable/apps/kubetaro.svg
```

To build it yourself instead, see [Build](#build).

## Launch

Open Kubetaro from the Finder, Launchpad or Spotlight, or from a terminal:

```sh
open ~/Applications/Kubetaro.app
open ~/Applications/Kubetaro.app --args --kubeconfig "$PWD/a.yaml" --context dev
```

Give `--kubeconfig` an absolute path: an app started with `open` does not run in your
current folder. Quit Kubetaro first, or `open` only brings it to the front and ignores
`--args`.

Without `--context`, the first launch opens the context picker, and the app contacts
nothing until you pick a context. After that it opens the `current-context` of your
kubeconfig, or the picker if that context is missing or uses an authentication the app
does not support. ⌘O opens the picker again.

Main options:

- `--kubeconfig <file>`: repeatable; by default `KUBECONFIG`, then `~/.kube/config`;
- `--context <name>`;
- `--lang en|fr|es|de|pt`;
- `--log-level error|warn|info|debug|trace`;
- `--window WxH`.

To list them all, run the binary itself:

```sh
~/Applications/Kubetaro.app/Contents/MacOS/kubetaro --help
```

Your settings (extra kubeconfig files, `extra_path` for exec plugins) go in
`~/Library/Application Support/kubetaro/settings.toml`, and the logs in
`~/Library/Logs/kubetaro`. On Linux they go in `~/.config/kubetaro/settings.toml` and
`~/.local/state/kubetaro/logs`.

## Build

You need Rust 1.100 or later, and:

- on macOS, the Xcode Command Line Tools (`xcode-select --install`);
- on Linux, WebKitGTK 4.1, GTK 3, libxdo and OpenSSL with their headers (on Debian or
  Ubuntu: `sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libxdo-dev
  libssl-dev`).

Windows is untested.

Run the app from its own Cargo workspace:

```sh
cd crates/ui-dioxus
cargo run --release
```

Build and install `~/Applications/Kubetaro.app`, from the repository root (a local
build, not signed):

```sh
cargo xtask bundle --install
```

The `kd` command line checks a setup from the terminal, read only:

```sh
cargo run --release -p kd-shell --bin kd -- contexts
cargo run --release -p kd-shell --bin kd -- probe --context <name>
```

## License

[Apache-2.0](LICENSE).
