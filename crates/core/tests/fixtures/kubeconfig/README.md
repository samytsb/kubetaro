# Kubeconfig fixtures

Read by `tests/engine/kubeconfig_*.rs` through `kd_core::kubeconfig`. Fake servers only
(`https://k8s.test:6443` and other `*.test` hosts); no file here is a real kubeconfig.
Every secret value (token, key, exec argument or env value, proxy password, auth-provider
config, basic-auth password) contains the marker `kd-witness` (base64: `a2Qtd2l0bmVzcw==`),
and the tests assert that it never appears in a `Debug` output or an error.

| File | Case |
|---|---|
| `split/contexts.yaml` + `split/creds/users.yaml` | context and user in two files, first file wins, relative paths resolved against each file |
| `data.yaml` | `*-data` fields against file fields, `token` against `tokenFile` |
| `exec.yaml` | exec plugins: relative and bare commands, arguments, env, interactive mode |
| `unsupported.yaml` | `auth-provider` oidc and gcp, basic auth, impersonation |
| `proxy.yaml` | `proxy-url`, `tls-server-name`, `insecure-skip-tls-verify` |
| `unknown-fields.yaml` | fields kubectl knows or not, all ignored |
| `malformed.yaml`, `wrong-type.yaml` | invalid files: location only, no text |
| `short-names.yaml` | the context name formats that short names are read from (EKS, GKE, eksctl, kubeadm, OpenShift) |
| `lenient/duplicate-key.yaml`, `lenient/trailing-document.yaml`, `lenient/only-marker.yaml` | files kubectl accepts: a key written twice (last wins), a trailing `---`, a file holding only `---` |
