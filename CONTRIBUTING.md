# Contributing to Kubetaro

Thank you for your interest. The project is **pre-alpha**.
Small, focused contributions are the easiest to review; for anything larger, open an issue
first so we can agree on the approach. Security problems are not reported in public issues:
see [SECURITY.md](SECURITY.md).

## Licence, no CLA

There is **no Contributor License Agreement**: you keep the copyright on your work, and you
license it under [Apache-2.0](LICENSE), the licence of the project (section 5 of the licence:
contributions are made under the same terms).

## Commit messages

Commits follow [Conventional Commits 1.0](https://www.conventionalcommits.org/en/v1.0.0/):
`<type>(<scope>): <summary>`, in English, in the imperative, without a final full stop.

| Type | For | In the changelog |
|---|---|---|
| `feat` | a new feature for users | Features |
| `fix` | a bug fix | Bug fixes |
| `perf` | a speed or memory gain | Performance |
| `refactor`, `docs`, `test`, `build`, `ci`, `chore`, `style`, `revert` | everything else | no |

The scope is optional: a crate or an area, such as `core`, `shell`, `ui`, `auth`, `live`,
`chain`, `xtask` or `deps`. A change that breaks a setting, a file format or a command line
option adds `!` after the type (`feat(shell)!: …`) or a `BREAKING CHANGE:` footer.

```sh
git commit -m "fix(chain): follow a SecretStore referenced from another namespace"
```

Versions follow [Semantic Versioning](https://semver.org/). The maintainers cut a release
with `cargo xtask release`: it picks the next version from the commits since the last tag
(`feat` raises the minor version, `fix` and `perf` the patch version, a breaking change the
major version, or the minor version before 1.0), writes [CHANGELOG.md](CHANGELOG.md), and
creates the release commit and its tag on an up-to-date `main`. Pushing both
(`git push --atomic origin main vX.Y.Z`) publishes the GitHub release. The
[Homebrew tap](https://github.com/samytsb/homebrew-tap) and the
[apt repository](https://github.com/samytsb/apt) look for a new release every day; their
READMEs say how to update them at once.

## Building and testing

You need a stable Rust toolchain with rustfmt and clippy (edition 2024, `rust-version`
1.100 in [Cargo.toml](Cargo.toml)).

```sh
cargo test
```

At the root, `cargo build` and `cargo test` cover the default members of the workspace:
`kd-api`, `kd-core`, `kd-tokens`, `kd-catalog` and `kd-shell`. They need **no Xcode and no
WebKitGTK**. The other member, `xtask`, needs nothing special: `cargo xtask` builds and
runs it (`cargo xtask bundle [--install]` builds the local macOS app).

kd-shell has a `testkit` feature: ready-made live hosts over an in-process fake cluster,
for the UI tests. Its own tests run with it turned on:

```sh
cargo test -p kd-shell --features testkit --test testkit
```

The app, `crates/ui-dioxus` (binary `kd-dioxus`), is its own Cargo workspace with its own
`Cargo.lock`, so it is built and tested from its directory with a plain `cargo test`:

```sh
cd crates/ui-dioxus
cargo test
```

The UI tests turn on the crate's `fixtures` feature by themselves (a dev-dependency of the
crate on itself). The default build, release included, and the app of `cargo xtask
bundle` never contain the fixtures. On macOS the app needs
nothing more than the root workspace (the Command Line Tools, no `dx` CLI). On Linux it
needs WebKitGTK 4.1, GTK3, libxdo and OpenSSL with their headers (the Dioxus desktop
dependencies). On Windows it needs the C++ build tools of Visual Studio. The release workflow
builds the Linux app on Ubuntu 24.04 and the Windows one on Windows Server; the tests of CI
run on macOS, and the unit tests on Windows too.

The integration tests of a crate are the modules of one program, since each program links the
whole crate again: `tests/engine/` in kd-core, `tests/shell/` in kd-shell, `tests/app/` in the
app. A new file goes there, with its `mod` line in `main.rs`; `cargo test --test app palette::`
runs one of them. A test that needs a process for itself has its own program, and `main.rs`
says which ones and why.

Before you open a pull request, run what CI runs ([.github/workflows/ci.yml](.github/workflows/ci.yml)):

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo clippy -p kd-shell --features testkit --all-targets --locked -- -D warnings
cargo test -p kd-shell --features testkit --locked --test testkit

cd crates/ui-dioxus
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

CI also scans the whole git history for secrets with gitleaks, using the allowlist in
[.gitleaks.toml](.gitleaks.toml).

These commands never reach a cluster. The integration tests on a real one (`--test kind` in kd-core
and kd-shell) are opt-in: without `KD_IT_KIND=1` they are skipped and pass. With it, they run
against the throwaway `kd-it` cluster of [tests/kind/it.sh](tests/kind/it.sh) only. The workflow
[real-cluster.yml](.github/workflows/real-cluster.yml) runs them on GitHub, on Linux, when a
branch named `real-cluster/<something>` is pushed: it makes the cluster, installs Helm, Argo CD,
External Secrets, cert-manager, metrics-server and Prometheus in it, one per job, and removes it.
[tests/kind/README.md](tests/kind/README.md) says what they cover and what they do not.

The workspace lints in [Cargo.toml](Cargo.toml) apply to every root member; they deny
`unsafe` code. `crates/ui-dioxus` repeats the same lints in its own `Cargo.toml`. One
[clippy.toml](clippy.toml) at the root covers both workspaces.

## Safety rules

These hold for code, tests, scripts and examples alike:

- **Treat every Kubernetes context as production.** Tests never contact a cluster that
  serves someone: they use fixtures, in-process fake API servers and the throwaway kind cluster
  that [tests/kind/it.sh](tests/kind/it.sh) creates, on the runner of a CI job or by hand. A
  script that talks to a cluster passes an explicit `--context=` for a cluster it created, and
  refuses to run otherwise.
- **Never log, persist or commit a Secret value,** a token, a client key or a kubeconfig. Secret
  objects are listed, watched and opened as metadata only; their values are read only by
  `kd_core::secret_values` ("Show values", the YAML tab) and go only to the UI, never to the
  assistant.
- **Never commit data from a real cluster**: no object, log, screenshot or measurement of
  one. `private/` is gitignored, for local files only.
- **No network calls** other than those listed in [docs/network.md](docs/network.md). No telemetry.

## Language

- **Code, comments, documentation, commit messages, script output and error messages are written
  in English.**
- The core emits **codes and parameters, never sentences**; user-facing text is rendered by the UI
  from a string catalogue (`kd-catalog`). Every text lives in one JSON file per language in
  [crates/catalog/locales/](crates/catalog/locales/) (English, French, Spanish, German,
  Brazilian Portuguese), with English as the source of truth and the fallback. The rules that
  are not words (plurals, number and date formats, French spacing and elision) live in Rust, in
  `crates/catalog/src/locale.rs`. The app opens in English, or in the language given with
  `--lang` or last picked with the language button of the sidebar foot (saved by the app in
  `preferences.toml`); it does not follow the language of the system. Tests that assert
  words pin their language (`Catalog::french_utc()`, `Catalog::english_utc()`).

## Where the design lives

- [ARCHITECTURE.md](ARCHITECTURE.md): the crates, the data flow, the live path and the
  security rules;
- [DESIGN.md](DESIGN.md): the look of every screen;
- [docs/design/triage/DESIGN.md](docs/design/triage/DESIGN.md): the look before it
  (Triage), which still says what the parts of a screen are where DESIGN.md does not;
- [docs/behaviour.md](docs/behaviour.md): the behaviour rules of the UI (R1 to R9, L1 to L8,
  O1 to O10 and the others), which code comments cite by id.

The design changes only on evidence from code or measurements.

## Adding a language

Copy `crates/catalog/locales/en.json` to `<code>.json` and translate the values, never the
keys. Keep every `{placeholder}` (their order may change), the number of templates in each
`code.*` list (the most precise first), and the file sorted with one key per line. Kubernetes
words (kinds, statuses, `kubectl` commands) stay as they are. Then add the variant to `Locale`
in `crates/catalog/src/locale.rs` with its rules (plural form, separators, date patterns) and
its file in `crates/catalog/src/tables.rs`, and run `cargo test -p kd-catalog`: the tests of
`crates/catalog/tests/locales.rs` hold the new file to the keys and placeholders of `en.json`.
`action.open_kind_elided` is read in French only; other languages copy `action.open_kind`.
The language menu of the sidebar foot lists every `Locale` by itself; add the code to
`LOCALIZATIONS` in `xtask/src/bundle.rs` too (the `CFBundleLocalizations` of the macOS app; a
test compares that list with the locale files).

A new UI text is a new key: a constant in a `keys` module, listed in its `ALL_KEYS` registry
(the tests refuse a key that no registry knows), and an entry in every locale file.

## Adding a chain rule

The rules live in `crates/core/src/chain/`. Each case is a pair of fixtures (the input state
and the expected codes); the steps and the test command are in
[crates/core/tests/fixtures/chain/README.md](crates/core/tests/fixtures/chain/README.md).

## Pull requests

- One topic per pull request, with Conventional Commits messages.
- Say what you tested and how (command and result).
- A change to a behaviour rule updates [docs/behaviour.md](docs/behaviour.md) in the same pull
  request, and keeps the rule's id.
