<p align="center">
  <img src="crates/ui-dioxus/assets/macos/icon.svg" width="104" alt="">
</p>

<h1 align="center">Kubetaro</h1>

<p align="center">A Kubernetes desktop client that tells you why your Pod won't start.</p>

<p align="center">
  <a href="https://github.com/samytsb/kubetaro/releases/latest"><img src="https://img.shields.io/github/v/release/samytsb/kubetaro?label=release&color=2f6f7a" alt="Latest release"></a>
  <a href="https://github.com/samytsb/kubetaro/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/samytsb/kubetaro/ci.yml?branch=main&label=CI" alt="CI status"></a>
  <a href="#install"><img src="https://img.shields.io/badge/runs%20on-macOS%20%7C%20Linux%20%7C%20Windows-2f6f7a" alt="Runs on macOS, Linux and Windows"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/samytsb/kubetaro?color=2f6f7a" alt="Apache-2.0 licence"></a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-night.webp">
  <img src="docs/images/overview-day.webp" alt="The Overview of a cluster: failing Pods over the last 24 hours, five open issues, the Nodes by zone and the free room">
</picture>

Your Pod is stuck in `CreateContainerConfigError`. You describe it and learn that a Secret has
no `password` key. An ExternalSecret is supposed to write that key, so you describe that one
too. It stopped syncing. You look up its SecretStore, and there it finally is: AWS has been
answering `AccessDenied` for almost three hours.

That's four objects to open before you know what to fix, and the Pod never mentioned AWS.

Kubetaro follows that trail for you. Select the Pod, press `w`, and you get the whole chain,
starting with the root cause. When nothing is on fire, it's a
regular client for your clusters: every kind of resource has its list, with logs, shells,
port-forwards and YAML close at hand.

It's written in Rust, and it's still young. **[Download it](#install)**, or
[build it yourself](#build-it-yourself).

## Start from what's broken

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/why-night.webp">
  <img src="docs/images/why-day.webp" alt="The Issues screen, with the chain from a SecretStore refused by AWS down to the Pods that cannot start">
</picture>

**Issues** gathers what's wrong in the cluster: Pods that crash or can't be scheduled, Nodes
that went away, volumes nobody provides, Argo CD Applications out of sync, certificates that
won't renew. If one broken SecretStore takes six objects down with it, you get one issue marked
"6 affected" instead of six alerts to connect yourself.

A Service that answers nobody has its why too: Kubetaro follows a request from the Ingress
or the Gateway to the Pods and stops at the wrong label, the wrong port or the Pod that isn't
ready. A Namespace stuck in `Terminating` has one as well: what still holds it, and what you'd
leave behind by forcing it. And a workload that doesn't get its Pods shows you where the
scale-up stops, from the metric to the full NodePool.

And when you wonder what moved just before it broke, **What changed** lists the new versions,
the syncs and the failures in order of time. **Access rights** tells you who can read the Secrets
of a namespace, and which role lets them. **Who can talk to whom** says whether your network
policies let one Pod reach another, and which rule stops it. **Before an upgrade** lists what
would break or block on the way to the next version of Kubernetes. **Compare** puts two
namespaces side by side, of one cluster or of two, and shows what is not the same. **All my
clusters** puts the problems of each one on a single page, read when you ask.
If you run Trivy Operator, **Scan results** says which images have a fix waiting. With Kyverno or
Gatekeeper, **Compliance** lists every rule and who breaks it, and lets you switch one between
observing and blocking, or make an exception.

Each step of the chain shows the message the cluster really gave. When the answer is a missing
permission, you also get the `kubectl auth can-i` command to check it. `y` copies the chain as
Markdown, and **Incident report** writes the whole story, logs and changes included, ready to paste
in the incident channel.

## Then look closer

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/logs-night.webp">
  <img src="docs/images/logs-day.webp" alt="The logs of a crashing Pod: it loses its database, tries again five times and exits">
</picture>

Click a row to open its details: overview, events, logs, YAML. `j` and `k` take you straight to
the next object, and `Esc` brings you back to the list, right where you left it.

If your cluster runs metrics-server, Pods and Nodes show the CPU and memory they use, next to
what they asked for and their limit. In the list, the memory of a Pod about to hit its limit
turns red. The curves start when you open the app, because metrics-server keeps no history. If
your cluster has a Prometheus, pick it once in the `⋯` menu and they go back 24 hours or 7 days.
**Right-sizing** then tells you which workloads reserve too much and which may run short,
and you see how full your volumes are, with a warning before one runs out of room.

Everything you can do to an object sits at the top of its details: edit, delete, scale, restart,
open a shell, forward a port, drain a Node, trigger a CronJob. You'll find the same actions with
a right-click on its row. A shell opens at the bottom of the window and stays while you look
around. No shell in the image? A debug container can bring one along. The Files tab of a Pod
lets you look through a container and copy files in or out. Roll a Deployment back to the
version that worked, or press `⌘K`, type "YAML" and paste a manifest. An Argo CD Application
lists what it deploys and what it deployed before, and can go back to it. A canary of Argo
Rollouts shows the step it waits at and the check that stopped it. Custom resources are in
the sidebar with everything else, and so are your Helm releases: change their values or their
chart, see what it does before you send it, and roll back if you need to.

If you come from Lens, you'll know your way around. If you come from k9s, `j`, `k`, `/`, `l`
and `s` do what your fingers expect.

## Clean up in one go

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/select-night.webp">
  <img src="docs/images/select-day.webp" alt="Five Pods checked in the list, with the bar to copy their names or delete them">
</picture>

Check a few rows, or press `⌘A` for every row shown, and act on the lot: delete Pods, restart
Deployments, cordon Nodes, suspend CronJobs. You confirm once, with the list of names in front
of you.

## What it won't do behind your back

Every action that changes the cluster asks you first, whether the context is called `prod` or
`test`.

Secrets are listed without their contents. Kubetaro reads the values of one Secret when you
click "Show values" or open its YAML, and only if your account is allowed to.

There's no account and no telemetry. The app talks to the clusters in your kubeconfig, and
runs the login tools that kubeconfig names (`aws`, `kubelogin`…) once you've approved them. If
you ask it to, it also looks on GitHub for a new version, once a day at most.
[docs/network.md](docs/network.md) lists every request it sends.

There is an assistant, and it's off until you connect it to an OpenAI-compatible server of
your choice. It can answer questions about the cluster, but it never receives the value of a
Secret, and anything it suggests goes through the same confirmation as the rest.

## Install

Take the file for your system from the
[latest release](https://github.com/samytsb/kubetaro/releases/latest). Port-forwards and
drains go through your own `kubectl`, so keep it installed.

**macOS (Apple silicon).** With Homebrew:

```sh
brew install --cask samytsb/tap/kubetaro
```

Without it, unzip `Kubetaro-<version>-macos-arm64.zip` and move `Kubetaro.app` to
`/Applications`. Either way the app isn't signed yet, so macOS refuses to open a new version
the first time. Allow it in System Settings > Privacy & Security, or run:

```sh
xattr -dr com.apple.quarantine /Applications/Kubetaro.app
```

**Linux (x86_64).** This build is newer and has seen far fewer desktops than the Mac one. On
Ubuntu 24.04, Debian 13 or anything more recent, add the
[apt repository](https://github.com/samytsb/apt) and updates will come with the rest of your
system:

```sh
sudo wget -O /etc/apt/keyrings/kubetaro.asc https://samytsb.github.io/apt/kubetaro.asc
sudo wget -O /etc/apt/sources.list.d/kubetaro.sources https://samytsb.github.io/apt/kubetaro.sources
sudo apt update
sudo apt install kubetaro
```

Each release also has the `.deb` on its own. On other distributions, use the `.tar.gz`. You
need WebKitGTK 4.1, libxdo and glibc 2.39 or later, so Fedora 40 or anything more recent.

<details>
<summary>Commands for the .tar.gz</summary>

```sh
tar -xzf Kubetaro-<version>-linux-x86_64.tar.gz
cd Kubetaro-<version>-linux-x86_64
install -Dm755 kubetaro ~/.local/bin/kubetaro
install -Dm644 kubetaro.desktop ~/.local/share/applications/kubetaro.desktop
install -Dm644 kubetaro.svg ~/.local/share/icons/hicolor/scalable/apps/kubetaro.svg
```

</details>

**Windows (x86_64).** The newest of the three. Unzip `Kubetaro-<version>-windows-x86_64.zip`
where you keep your programs and start `Kubetaro.exe`. It isn't signed either, so SmartScreen
stops it the first time: click More info, then Run anyway. It draws its window with WebView2,
which Windows 11 and Edge already have.

On Linux, the assistant saves its API key in your desktop's keyring (GNOME Keyring or
KWallet), and on Windows in the Credential Manager. If there's no keyring, Kubetaro can hold
the key in memory until you quit.

## First launch

Kubetaro reads the same kubeconfig as `kubectl`, and never writes to it. The first
time, it asks which context to open and contacts nothing until you've picked one. After that
it opens on your current context.

| Key | What it does |
|---|---|
| `⌘K` | find any object, screen or action by name |
| `/` | filter the list, by name, status or label (`app=web`) |
| `w` | why is this failing? |
| `l` `s` `⇧F` | logs, shell, port-forward |
| `⌘E` `⌘⌫` | edit, delete |
| `⌘O` | switch to another context |
| `?` | all the other shortcuts |

On Linux and Windows, use `Ctrl` instead of `⌘`. The app speaks English, French, Spanish,
German and Portuguese, and follows the light or dark mode of your system unless you choose
one.

<details>
<summary>Command line, settings and logs</summary>

To open a given kubeconfig and context, quit the app, then:

```sh
open -a Kubetaro --args --kubeconfig "$PWD/a.yaml" --context dev
```

Use an absolute path here, because `open` doesn't start the app in your current folder.

| Option | |
|---|---|
| `--kubeconfig <file>` | can be repeated; otherwise `KUBECONFIG`, then `~/.kube/config` |
| `--context <name>` | the context to open |
| `--lang en\|fr\|es\|de\|pt` | the language, for this run |
| `--log-level error\|warn\|info\|debug\|trace` | `info` by default |
| `--window <W>x<H>` | the size of the window |

`/Applications/Kubetaro.app/Contents/MacOS/kubetaro --help` prints them all.

| | Settings | Logs |
|---|---|---|
| macOS | `~/Library/Application Support/kubetaro/settings.toml` | `~/Library/Logs/kubetaro` |
| Linux | `~/.config/kubetaro/settings.toml` | `~/.local/state/kubetaro/logs` |
| Windows | `%APPDATA%\kubetaro\settings.toml` | `%LOCALAPPDATA%\kubetaro\logs` |

</details>

## Build it yourself

You need Rust 1.100 or later. On a Mac, add the Xcode Command Line Tools
(`xcode-select --install`). On Debian or Ubuntu:

```sh
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libxdo-dev libssl-dev
```

On Windows, install the "Desktop development with C++" workload of the Visual Studio Build
Tools. Then run it:

```sh
cd crates/ui-dioxus
cargo run --release
```

Or, on a Mac, put a real app in `~/Applications`, from the root of the repository:

```sh
cargo xtask bundle --install
```

Found a bug, or a chain that points at the wrong culprit?
[Open an issue](https://github.com/samytsb/kubetaro/issues). If you want to fix it yourself,
[CONTRIBUTING.md](CONTRIBUTING.md) explains how the project works.

## License

[Apache-2.0](LICENSE). The screenshots show demo data.
