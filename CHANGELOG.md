# Changelog

Every release of Kubetaro, newest first. Versions follow
[Semantic Versioning](https://semver.org/), and commits follow
[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).

## 0.4.0 - 2026-12-24

### Features

- **linux:** Add a Debian package to the releases ([c08dcc4](https://github.com/samytsb/kubetaro/commit/c08dcc4a943384ca8e28f576d814bc2766a7437d))
- Show the CPU and memory used, read from metrics-server ([a9364ff](https://github.com/samytsb/kubetaro/commit/a9364ff52c8103a423e1e6258813e72e1ae1f2ee))
- **logs:** Read the logs of a whole workload ([290a4f6](https://github.com/samytsb/kubetaro/commit/290a4f6b090c188cfda87232fc201cb565f88a4f))
- Bring a lost port-forward back by itself ([25a6c55](https://github.com/samytsb/kubetaro/commit/25a6c5543e1fbdb402a134d20bd2c479bd332e78))
- Say the new problems while the app is in the background ([fe4303c](https://github.com/samytsb/kubetaro/commit/fe4303c857bb08609b5c868b3aa2c8d1f39056ae))
- Show the Helm releases, with their history and values ([3b67797](https://github.com/samytsb/kubetaro/commit/3b67797e7d7e0a0182604a156990a66114814f41))
- Open the shell of a Pod in the app ([df27096](https://github.com/samytsb/kubetaro/commit/df27096d0bf74669c74f1462ee2f65760ba8c4c8))

### Bug fixes

- **deps:** Update serde_json and url for their security fixes ([441be97](https://github.com/samytsb/kubetaro/commit/441be97eb805964c68929022b7ae5b5c4582f83f))

[Full diff](https://github.com/samytsb/kubetaro/compare/v0.3.0...v0.4.0)

## 0.3.0 - 2026-12-24

### Features

- Lens-like navigation with object actions and cluster writes ([d695904](https://github.com/samytsb/kubetaro/commit/d695904ba707112b1817ae3694e4917eb13aa124))
- New look, an overview in charts and actions on several rows ([372988b](https://github.com/samytsb/kubetaro/commit/372988b4776e2c85006bd7819d5268665d79db36))
- **ui:** Light, dark and automatic modes ([a5e3e9c](https://github.com/samytsb/kubetaro/commit/a5e3e9c239fa8e67efdc4ce8fabf2713c5d6110f))
- Run on Windows ([0da3e46](https://github.com/samytsb/kubetaro/commit/0da3e4637fce341ce66136f9cd2c2a739e11687a))

### Bug fixes

- Stop dropping actions sent from a generic-kind drawer ([5d8d3c3](https://github.com/samytsb/kubetaro/commit/5d8d3c376dc08c06fc51ca3278d8ff0bdc7457b9))
- **ui:** Keep the sidebar still when an entry is clicked ([4724bdf](https://github.com/samytsb/kubetaro/commit/4724bdf8dffce50a764563f2778ccf31a0af6420))

[Full diff](https://github.com/samytsb/kubetaro/compare/v0.2.0...v0.3.0)

## 0.2.0 - 2026-12-13

### Features

- Read Secret values on demand and simplify confirmations ([aba54e1](https://github.com/samytsb/kubetaro/commit/aba54e1d77baff88c6730076039f05e466e1c267))

[Full diff](https://github.com/samytsb/kubetaro/compare/v0.1.0...v0.2.0)

## 0.1.0 - 2026-12-10

### Features

- First public version of Kubetaro ([a54e207](https://github.com/samytsb/kubetaro/commit/a54e207b30c2c14705fce9d54fd19c527ab9a621))

### Bug fixes

- **live:** Recover watches after a transient 403 ([3fe2382](https://github.com/samytsb/kubetaro/commit/3fe2382f242e4a8013d79638cb5d2181f99d380b))
- **auth:** Stop waiting for plugin pipes after the plugin exits ([f12b49d](https://github.com/samytsb/kubetaro/commit/f12b49d719220079ab639443da5c39ac6c07160b))
