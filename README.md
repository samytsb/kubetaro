# Kubetaro

Kubetaro is an open-source desktop Kubernetes client written in Rust. It is built around
a **"Why?" chain**: from an object in error, it follows references and conditions down to
the root cause. For example:

*SecretStore in `AccessDenied` → ExternalSecret failing → Secret without its `password` key
→ Pods in `CreateContainerConfigError`*

The chain is plain rules over Kubernetes objects, without AI.

Kubetaro (クベ太郎): like Momotarō, a little hero who goes into your cluster and hunts the
bugs down to their root cause.

## Status

**Pre-alpha.** It has been tested on fixtures, in-process fake API servers and a local
[kind](https://kind.sigs.k8s.io/) cluster only, not yet against a managed or production
cluster. What works and what is left is in [ROADMAP.md](ROADMAP.md).

It is built and tested on macOS only. The Linux build (WebKitGTK 4.1, GTK3, libxdo) is not
verified yet, and Windows is untested.

## Features

- **Issues.** Every problem of the cluster in one list, grouped by root cause.
- **Lists.** Pods, External Secrets, Argo CD Applications, cert-manager Certificates and
  every other kind, with saved views, filters and a peek pane.
- **Detail page.** An overview, related objects, the "Why?" chain, events, streaming
  logs and YAML.
- **Command palette.** ⌘K opens it, and `?` lists the keyboard shortcuts.
- **Protected actions.** Delete, shell and "Reveal key X" (see [Security](#security)).
- **Port-forwards.** They run through `kubectl port-forward`.
- **Local cache.** The last known state shows at startup.
- **Optional assistant.** It answers questions about the cluster through an
  OpenAI-compatible server you set up. It only reads, and you confirm any action it
  proposes.
- **Five languages.** English, French, Spanish, German and Portuguese.

## Getting started

You need a stable Rust toolchain. The app is its own Cargo workspace in
`crates/ui-dioxus`:

```sh
cd crates/ui-dioxus
cargo run --release
cargo run --release -- --kubeconfig ./a.yaml --context dev
```

To install it as a macOS app, run this from the repository root. It is a local build,
not signed:

```sh
cargo xtask bundle --install
open ~/Applications/Kubetaro.app
```

Without `--context`, the first launch opens the context picker, and the app contacts
nothing until you pick a context. After that it opens the `current-context` of your
kubeconfig, or the picker again when its authentication is not supported. ⌘O opens
the picker later on.

Main options:

- `--kubeconfig <file>` (repeatable);
- `--context <name>`;
- `--lang en|fr|es|de|pt`;
- `--log-level`;
- `--window WxH`.

`--help` lists them all, and [crates/ui-dioxus/README.md](crates/ui-dioxus/README.md)
describes each one.

## Configuration

The app keeps its files in `~/Library/Application Support/kubetaro` on macOS:

| File | What it holds |
|---|---|
| `settings.toml` | Your settings, such as extra kubeconfig files, `extra_path` for exec plugins and `namespace_cap`. The app never writes it. |
| `preferences.toml` | What the app remembers: the last context, environments, language, kubeconfig files opened in the app, plugin folders added in the app, and the assistant settings. |
| `exec-approvals.toml` | The exec plugins you approved. |

The app writes its logs to `~/Library/Logs/kubetaro` on macOS. The assistant's API key
is kept in the macOS Keychain only.

The app was called k8s-desktop before. On the first launch of Kubetaro:

- the `k8s-desktop` settings folder becomes `kubetaro`, with your files in it;
- the cache starts empty;
- the old `~/Library/Caches/k8s-desktop` and `~/Library/Logs/k8s-desktop` folders stay
  until you delete them;
- the assistant's key is copied to a `kubetaro` Keychain item when the assistant first
  needs it. The old `k8s-desktop` item stays until you delete it in Keychain Access, or
  until "Forget" in the assistant settings, which deletes both items.

Quit an older build first: while it is open, Kubetaro does not open and nothing moves.
An older `~/Applications/k8s-desktop.app` is not replaced: delete it yourself.

## Network

- **Contacted:** only the API servers of your kubeconfig, the exec plugins it configures
  and, if you set one up, the assistant server.
- **Nothing else:** no telemetry and no crash upload. Your kubeconfig never leaves the
  machine, and the app never writes it.
- **Secrets:** read as metadata only, never their values. The one exception is "Reveal
  key X", after you confirm it. Your cluster's audit logs show these reads like those of
  any client.
- **Writes:** only a delete you confirm by typing the object's name.
- **The assistant:** off until you set it up. It then sends your question and what it
  read to the server you chose. It never sends Secret values, and it redacts text that
  looks like a token.

[docs/network.md](docs/network.md) lists every request the app sends and every program
it runs.

## Security

- **Every context is treated as production.** Delete, shell and "Reveal key X" each ask
  you to type a name, on every context.
- **Exec plugins need your approval.** No plugin runs until you approve it, and the app
  asks again when it changes.
- **No leaks.** Tokens, keys, plugin arguments and environment values never reach the
  logs or the local store.

Report a vulnerability privately, as described in [SECURITY.md](SECURITY.md).

## Command line

`kd` checks a setup from the terminal. Run it from the repository root:

```sh
cargo run -p kd-shell --bin kd -- contexts                 # merged contexts, no network
cargo run -p kd-shell --bin kd -- print-env                # what exec plugins get
cargo run -p kd-shell --bin kd -- probe --context <name>   # read-only check, 10 s
```

## Repository layout

| Path | What it holds |
|---|---|
| `crates/api/` | `kd-api`: types shared by the core and the UI |
| `crates/core/` | `kd-core`: the engine (decoders, store, relation graph, "Why?" chain) |
| `crates/shell/` | `kd-shell`: the live host (kubeconfig, exec plugins, watches, protected actions) and the `kd` command line |
| `crates/catalog/` | `kd-catalog`: every UI text, one locale file per language |
| `crates/tokens/` | `kd-tokens`: the design tokens of the UI |
| `crates/ui-dioxus/` | `kd-dioxus`: the desktop app (Dioxus 0.7) |
| `docs/` | The behaviour rules of the UI, the network page and the design references |
| `schema/` | The JSON Schema of the chain JSON |
| `tests/kind/` | The opt-in integration tests on a local kind cluster |
| `xtask/` | Repository automation (`cargo xtask bundle`) |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Commits are signed off under the DCO
(`git commit -s`), and there is no CLA.

## Licence

[Apache-2.0](LICENSE). The project has no paid features, no account and no telemetry.
