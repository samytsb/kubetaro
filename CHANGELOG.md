# Changelog

Every release of Kubetaro, newest first. Versions follow
[Semantic Versioning](https://semver.org/), and commits follow
[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).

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
