# Changelog

Every release of Kubetaro, newest first. Versions follow
[Semantic Versioning](https://semver.org/), and commits follow
[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).

## 0.5.0 - 2026-12-25

### Features

- Refresh and sync Argo CD, resync External Secrets, renew certificates ([9fb2c3f](https://github.com/samytsb/kubetaro/commit/9fb2c3fc267c17495fd1f707381db45dc4c1fac0))
- Roll a Deployment back to a version it keeps ([df6f457](https://github.com/samytsb/kubetaro/commit/df6f457cd932e97b95e8c5501902b57225d82d61))
- Say when a newer version is out ([d61761a](https://github.com/samytsb/kubetaro/commit/d61761a714da2ac656fc6c719d570f75abdb7cd1))
- List the port-forwards used before, after a restart too ([c129535](https://github.com/samytsb/kubetaro/commit/c129535b25894f1d770cc7a400fddc56b2a84f5d))
- Create objects from YAML manifests ([b9eaa55](https://github.com/samytsb/kubetaro/commit/b9eaa55885971b95550bfb34bc8c5a0f147f5b9f))
- Let the assistant save its key on Linux and Windows ([df80492](https://github.com/samytsb/kubetaro/commit/df80492cee5e39c26e79ef91fed2942277a5316b))
- **ui:** Draw the lists in the look of the overview ([4f785aa](https://github.com/samytsb/kubetaro/commit/4f785aa785e1f8e7d2685a56d3129dc15cf7ebe9))
- **ui:** Open a detail in the place of its list ([428adb4](https://github.com/samytsb/kubetaro/commit/428adb46760503880463450e0ee806a46aa8ffc2))
- **ui:** Draw the logs in the shapes of the lists ([b58633d](https://github.com/samytsb/kubetaro/commit/b58633de09f0a47cd6f70edf2e20e865cca8b6fe))
- **ui:** Draw the chain of a "Why" from left to right ([843d33d](https://github.com/samytsb/kubetaro/commit/843d33d2625a4007b3e59fc3cde614793b0a6c16))
- **ui:** Draw Issues in the shapes of the lists ([258f963](https://github.com/samytsb/kubetaro/commit/258f963dab02cf59c7838aae2db12cddd7476e14))
- **ui:** Draw the port-forwards in the shapes of the lists ([9edb1ce](https://github.com/samytsb/kubetaro/commit/9edb1cece7ea6c936e11bbe910c32bc23c58a62e))
- **ui:** Draw the banners as one box on the colour of their severity ([0fa804b](https://github.com/samytsb/kubetaro/commit/0fa804bf3945b18539b0e5df984e3bb1391d28a1))
- **ui:** Draw the context picker and the first launch in the new look ([15b5a5e](https://github.com/samytsb/kubetaro/commit/15b5a5e77dca937555503404769265cd02a9a4e5))
- **ui:** Draw the assistant in the look of the other screens ([4be1546](https://github.com/samytsb/kubetaro/commit/4be15465cf63310fe4f378949ecc8017b6c6b897))
- **ui:** Draw the revisions of a release and the messages of the editor like the lists ([02f3f3e](https://github.com/samytsb/kubetaro/commit/02f3f3eff29a19e549a6a145edad56d4aa358644))
- Show the past of the CPU and memory from the Prometheus of the cluster ([77c5712](https://github.com/samytsb/kubetaro/commit/77c5712cf965540237b24b243ddfc80a57a4c308))
- **core:** Read and copy the files of a container ([bbdd52d](https://github.com/samytsb/kubetaro/commit/bbdd52d1a39a82218af6e77b969ad953a1884f46))
- Look at the files of a container and copy them in or out ([62afcd5](https://github.com/samytsb/kubetaro/commit/62afcd54a78fe33f60913ce6ad17154b8d5b8737))
- Show what changed in the cluster, in order of time ([7a6d270](https://github.com/samytsb/kubetaro/commit/7a6d270cc8b772daa0db7c3fb5293573fc2d1036))
- Say why a Service or an Ingress does not answer ([ff4df62](https://github.com/samytsb/kubetaro/commit/ff4df62e5b1e01a5227f0d6356deadc2102f64ac))
- Open a debug shell in the app beside a container without a shell ([d4b8c2c](https://github.com/samytsb/kubetaro/commit/d4b8c2c9e0cc4f6270f2489486b564b14c9fca58))
- Upgrade a Helm release and roll it back ([1c863e7](https://github.com/samytsb/kubetaro/commit/1c863e79fe8438f18934849bd1e12eead7c2ae29))

### Bug fixes

- **shell:** Keep the sidebar still while a shell is open ([67d4d88](https://github.com/samytsb/kubetaro/commit/67d4d887ec2dafef524975a340c6070345164d4b))
- **ui:** Say a failed download in red text, without a bar on its side ([366d0bf](https://github.com/samytsb/kubetaro/commit/366d0bff95c4e2cc02270a22c473acb497c1bb24))

[Full diff](https://github.com/samytsb/kubetaro/compare/v0.4.0...v0.5.0)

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
