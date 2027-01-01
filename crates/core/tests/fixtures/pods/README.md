# Pod fixtures

Kubernetes Pods (and PodLists) in YAML, as the API server sends them (RFC 3339
timestamps, camelCase fields, plenty of fields the core skips). Tests convert them with
`common::fixture_as_json` and decode them with `kd_core::decode_pod::decode_pod` or
`decode_pod_list`.

| File | Read by | What it checks |
|---|---|---|
| `full-pod.yaml` | `tests/engine/decode_pod_decode.rs`, `tests/engine/decode_pod_robustness.rs` | every kept field, the leak witnesses, and (robustness) that each member set to `null` decodes like a missing member |
| `full-pod.expected.yaml` | `tests/engine/decode_pod_decode.rs` | the exact compact `Pod` expected from `full-pod.yaml`, in the model serde form (timestamps in Unix milliseconds) |
| `pods.list.yaml` | `tests/engine/decode_pod_decode.rs` | a `PodList`: good items are kept, bad ones become `Undecoded` records (code and JSON path), strings are interned |
| `status/*.yaml` | `tests/engine/decode_pod_status.rs` | one Pod per `kubectl get pods` case |
| `status/golden.txt` | `tests/engine/decode_pod_status.rs` | the READY, STATUS and RESTARTS columns kubectl prints for each Pod |

## `full-pod.yaml`

Covers every reference kind: `secret` volumes (`secretName`, `items[].key`), `configMap`
volumes (`name`, `optional`), `projected` volumes (one reference per `secret` or
`configMap` source; other sources are skipped), `env[].valueFrom.secretKeyRef` and
`configMapKeyRef`, `envFrom[].secretRef` and `configMapRef`, `imagePullSecrets`, in
regular, init (with a `restartPolicy: Always` sidecar) and ephemeral containers. Also
container statuses (waiting, running, terminated, `lastState.terminated.finishedAt`),
True and non-True conditions, labels, owner references and one allowlisted annotation.

The leak marker `kd-witness` (base64 `a2Qtd2l0bmVzcw==`) is planted in env literal
`value`s, annotations outside the allowlist, `last-applied-configuration`,
`managedFields`, image names, commands, args, probes, termination messages, the message of
a True condition, and as tokens inside the Pod `status.message`, kubelet and condition
messages (redacted by `RawMessage`). It must appear nowhere in the decoded Pod
(`Debug` and serde JSON).

## Status golden cases

`status/golden.txt` is written like the output of `kubectl get pods` without AGE:

```text
NAME                  READY   STATUS             RESTARTS
crash-loop-back-off   0/1     CrashLoopBackOff   5
```

`NAME` is both the file name (without `.yaml`) and the Pod `metadata.name`. Every
`status/*.yaml` file must have exactly one row in `golden.txt` (a test checks it). The
expected values follow `printPod` of kubectl 1.28 and later
(`k8s.io/kubernetes/pkg/printers/internalversion`): `status.reason` and
`SchedulingGated`, init containers (`Init:N/M`, `Init:<reason>`, `Init:Signal:N`,
`Init:ExitCode:N`), sidecars (`restartPolicy: Always`) counted in READY, regular
containers read from last to first, `Signal:N` and `ExitCode:N`, `Completed` turned into
`NotReady` or `Running`, then `Terminating` and `Unknown` (NodeLost) for deleted Pods. One
word differs in the app: a deleted Pod whose containers have ended (`terminating-succeeded`)
is `Terminating`, where kubectl prints the word of its container.
RESTARTS sums the init containers read while the Pod is initializing; once it is
initialized (or no init container is pending), only sidecars and regular containers
count, as kubectl 1.28 and later does.

The severity used by the default sort is not a kubectl column: it is checked against
the `EXPECTED_SEVERITY` table of `tests/engine/decode_pod_status.rs`, one entry per fixture
(a Pod whose phase is `Failed` is failing, see `admission-sysctl-forbidden`).

To add a case: write `status/<case>.yaml` with `metadata.name: <case>`, add its row to
`golden.txt`, with the values a real `kubectl get pods` prints for that object, and its
severity to `EXPECTED_SEVERITY`.
