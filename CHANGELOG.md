# Changelog

Every release of Kubetaro, newest first. Versions follow
[Semantic Versioning](https://semver.org/), and commits follow
[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).

## 0.8.0 - 2026-12-26

### Features

- **core:** Read the problems of a cluster that is not open, once ([5fcb5f7](https://github.com/samytsb/kubetaro/commit/5fcb5f78f51d17a6b2071b1bf354e4103d5b1cc5))
- Read what an incident report is written with ([444525a](https://github.com/samytsb/kubetaro/commit/444525adecec2df11d30daef088499209293659a))
- Read Argo Rollouts and ApplicationSets in the core ([5a70f89](https://github.com/samytsb/kubetaro/commit/5a70f8979d68c3b0b0bc0bde6f17336c5cd635cf))
- Follow the road of a scale-up and find the step that blocks ([376f5ee](https://github.com/samytsb/kubetaro/commit/376f5ee7449b73753971e2ac92d2cd8bd46701a5))
- Read how full the volumes of the claims are ([f86cbd6](https://github.com/samytsb/kubetaro/commit/f86cbd63a9a866cc2635893f5aae2d69006f1856))
- Write an incident report as Markdown ([469ea9d](https://github.com/samytsb/kubetaro/commit/469ea9d3696709ab1ab8b1f08e6e2039f2934913))
- **shell:** Read the clusters of a list one after the other, beside the open one ([db99bdf](https://github.com/samytsb/kubetaro/commit/db99bdf1f72de4e736fc6f84c1c489a408db7bf5))
- Show how full the volumes are and warn before one is full ([6341f97](https://github.com/samytsb/kubetaro/commit/6341f9735a84dcc4551a880e228190bb4332d087))
- **core:** Read what Trivy Operator and the policy engines wrote ([61ffc1a](https://github.com/samytsb/kubetaro/commit/61ffc1af9fbd6902ceda6c9c5203fcb7d0f56748))
- **shell:** Read the reports of the scanners when their page or their tab opens ([c110f52](https://github.com/samytsb/kubetaro/commit/c110f5204fbe60630bee81e9598ec55cfe8caa01))
- **core:** Say how many reports about the rules could not be read ([743765c](https://github.com/samytsb/kubetaro/commit/743765c408ceda17368447696a005bedf015cbc9))
- Add the page "Scan results" and the tab "Scans" of a workload ([0c90997](https://github.com/samytsb/kubetaro/commit/0c90997b22d8440a66332a389ad9fd278db0152a))
- **app:** All my clusters on one page ([290e70d](https://github.com/samytsb/kubetaro/commit/290e70de47be6110b50e4e869353f9c745a3a658))
- **catalog:** Name what the summary of an incident report holds ([7780a3a](https://github.com/samytsb/kubetaro/commit/7780a3aed39d7d71ef89a9709f80b607e04ff497))
- **ui:** Write an incident report to paste or to save ([914f9e8](https://github.com/samytsb/kubetaro/commit/914f9e8740622b1e59b94bb65e76a3db77647afe))
- Show why a workload does not scale, step by step ([b53b1d9](https://github.com/samytsb/kubetaro/commit/b53b1d9ffa0830a3b2a1661b7dcf6b8ba3a97f08))
- Show and drive Argo Rollouts, and say why an ApplicationSet makes nothing ([009f20d](https://github.com/samytsb/kubetaro/commit/009f20d7d06327e0e2c2dd343864e532692128f1))

### Bug fixes

- Find a metrics-server that comes after the connection ([8fee5ce](https://github.com/samytsb/kubetaro/commit/8fee5ce684ecd6feb7e4c38bf8045a4c627f7f85))
- **ui:** Keep the sentence of the cluster list on one line ([24c342f](https://github.com/samytsb/kubetaro/commit/24c342f1ae39b14f52f8b2e53e4d00996f3ad1c5))
- **assistant:** Hide the settings of the KEDA triggers from the model ([8e5102c](https://github.com/samytsb/kubetaro/commit/8e5102c0f6d2f977b3deb024ec304308c76ebbac))
- **core:** Find what a Rollout runs for its scan results ([c07face](https://github.com/samytsb/kubetaro/commit/c07face00029eae7929ca42df12f4a53e2e133e0))
- **ui:** Keep what changed before a problem on the object that causes it ([84edc11](https://github.com/samytsb/kubetaro/commit/84edc11109287c46cc87bca1a4dfc6f5bc93b146))

[Full diff](https://github.com/samytsb/kubetaro/compare/v0.7.0...v0.8.0)

## 0.7.0 - 2026-12-26

### Features

- **core:** Say what the NetworkPolicies let through between two ends ([2e2a1c5](https://github.com/samytsb/kubetaro/commit/2e2a1c568b328d78c287b63101ab964a7b36f07d))
- **core:** Count the policies of Cilium as well as the NetworkPolicies ([c3f293c](https://github.com/samytsb/kubetaro/commit/c3f293c0b44534f1f3396b3c6390eea6ebc8cc88))
- **shell:** Answer who can talk to whom on demand ([7ecf0d9](https://github.com/samytsb/kubetaro/commit/7ecf0d98b58bdfc18ce643f44fa9f44d67eabd95))
- **compare:** Compare two namespaces, of one cluster or of two ([8dd3cca](https://github.com/samytsb/kubetaro/commit/8dd3cca43f3d43992cb8a0aa5adc586cf76750dd))
- **catalog:** Word who can talk to whom in five languages ([3ebcbe0](https://github.com/samytsb/kubetaro/commit/3ebcbe03579698efbfd230d3405666098576af9b))
- **ui:** Show who can talk to whom ([9c61af7](https://github.com/samytsb/kubetaro/commit/9c61af78097d44bf48f613bae00dfaac2c13ce8e))
- Say why a deleted object is still there ([aea99c4](https://github.com/samytsb/kubetaro/commit/aea99c46aae739c6a7b1fc35edb0d15ba3c9d422))
- **ui:** Show what keeps an object that does not go away ([1536092](https://github.com/samytsb/kubetaro/commit/15360922589fb529637809b79b17cea92a5f5c73))
- **compare:** The page that puts two sides next to each other ([fb5000e](https://github.com/samytsb/kubetaro/commit/fb5000ee6e5b8d6e8d529263ce4c0470e656dd89))

### Bug fixes

- **shell:** Read the open object again when it changes in the cluster ([a289228](https://github.com/samytsb/kubetaro/commit/a28922861d902e0bebc3a8b4c246fa78a8ef5b9c))
- **core:** Do not count the noise of a rate as one thousandth of a core more ([7834f2b](https://github.com/samytsb/kubetaro/commit/7834f2b471f45fd3524fbb907c46e684c48e15aa))
- **ui:** Keep saying that nothing is related, above the link to the network ([57ce405](https://github.com/samytsb/kubetaro/commit/57ce4058b42da6f536a3251eb3ef168dd2287d5c))
- **shell:** Force only the Pod that was read ([94fbac6](https://github.com/samytsb/kubetaro/commit/94fbac66d0e85244282841e5e23d2e6c8fe978f9))
- Compare two sides without a false "the same" ([30e452b](https://github.com/samytsb/kubetaro/commit/30e452b873252be954498a7b4ce856de63f0d4ad))
- Judge names, releases and defaults of Compare with both sides ([0593a22](https://github.com/samytsb/kubetaro/commit/0593a226344676a6db09306474086bc907f271e7))

[Full diff](https://github.com/samytsb/kubetaro/compare/v0.6.0...v0.7.0)

## 0.6.0 - 2026-12-25

### Features

- **core:** Work out who the RBAC of a cluster gives a right to ([a4e88bc](https://github.com/samytsb/kubetaro/commit/a4e88bc326e3ff57fd4456f5a64fcf38780ac296))
- **core:** Read the roles and the bindings of the cluster ([5206716](https://github.com/samytsb/kubetaro/commit/52067162fbbf1d552e232c139257e02b33e4428d))
- **shell:** Answer the questions of the page of the access rights ([4287802](https://github.com/samytsb/kubetaro/commit/42878026929d726083ac8e79146b85e8c055668d))
- Follow a request through a Gateway and its HTTPRoute ([823b397](https://github.com/samytsb/kubetaro/commit/823b3976598745fd50e96742f5118143ee0e78d6))
- **catalog:** Write the texts of the page of the access rights ([ac62bf8](https://github.com/samytsb/kubetaro/commit/ac62bf81e27f12e08148f6e4aed050b989af7afb))
- **ui:** Show who has a right, and the rights of an account ([6be4c39](https://github.com/samytsb/kubetaro/commit/6be4c39dde593c3313dc11613baf611a0d624e3e))
- Compare what the workloads ask for with what they used ([0f16379](https://github.com/samytsb/kubetaro/commit/0f16379be6d93850c5d10ad9fbb3f7de1cc3b007))
- Read what an Argo CD Application deploys and take it back ([4c2c499](https://github.com/samytsb/kubetaro/commit/4c2c499c308ae02d3884e79ba9fbae2aab1a6515))
- **ui:** Show what an Argo CD Application deploys and deployed ([0c049e2](https://github.com/samytsb/kubetaro/commit/0c049e210c0f59531a8cf9015fbb5df0ce3f9535))
- **core:** Read what stands before an upgrade of Kubernetes ([1993571](https://github.com/samytsb/kubetaro/commit/1993571a6f94edcc3e1defd45d8b4c7176d3bc9a))
- **ui:** Open a page before an upgrade from the Nodes and the palette ([d62ead7](https://github.com/samytsb/kubetaro/commit/d62ead7be60e5ae3f0d78613f5d278d808fa4206))
- **ui:** Add the page "Right-sizing" ([ba14964](https://github.com/samytsb/kubetaro/commit/ba1496477096c1b3fdf8428f4dd6e21a8f761220))

### Bug fixes

- **ui:** Keep the row of the keyboard below the filter row ([dca789f](https://github.com/samytsb/kubetaro/commit/dca789fdb0a442ef6cef45bc100dcc8c39569649))
- **assistant:** Take the parameters of Argo CD sources out of what it reads ([041a562](https://github.com/samytsb/kubetaro/commit/041a56274efc384063b0b3055294252621ab2c5a))
- **ui:** Place the line of the versions without a style attribute ([94d9dfe](https://github.com/samytsb/kubetaro/commit/94d9dfeed6a1ed352239b10e19ee22c4acdc5d63))

[Full diff](https://github.com/samytsb/kubetaro/compare/v0.5.0...v0.6.0)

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
