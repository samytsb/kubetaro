# Event fixtures

core/v1 Events in YAML (the API server form, timestamps in RFC 3339). Read by `decode_meta`
in `tests/engine/decode_meta_events.rs`.

| File | Case | Expected |
|---|---|---|
| `pod-failedmount.yaml` | old-style `Warning` `FailedMount` about Pod `payments/api-0` (`count`, `firstTimestamp`, `lastTimestamp`) | attached to the Pod (`involved_key`, `State::events_for`); count 5 |
| `pod-scheduled.yaml` | old-style `Normal` about the same Pod, no `count` | count 1; listed after `FailedMount` (newest first) |
| `externalsecret-updatefailed.yaml` | new-style `Warning` about ExternalSecret `payments/db` (`eventTime`, `series`); the message holds `Bearer kd-witness-token` and a JWT whose payload is base64 of the witness | count 12; both tokens `[redacted]` |
| `events.list.yaml` | an `EventList` (items without `kind`): an older copy (series count 11) of the ExternalSecret Event, a message with ANSI escapes and a bidi override, a Node Event whose `involvedObject.uid` is the node name (as kubelet writes it), an invalid `lastTimestamp` | three items, one undecoded (`decode.invalid_timestamp` at `lastTimestamp`); the older copy is ignored by `RecentEvents`; controls removed from the message |

`RecentEvents` writes the Events into the `State` and removes the evicted ones in the same
call: the tests check that the `State` holds one copy of each kept Event and nothing beyond
the caps. The 20-per-object cap is tested on 25 Events generated in the test (delivered out
of order, then a 26th older than all), the global cap on the fixtures above with
`RecentEvents::with_capacity(3)`, and `RecentEvents::rebuild` on 25 Events written straight
into the `State`, as a loaded snapshot does.

Naming: `<involved-kind>-<reason>.yaml`, lists as `<name>.list.yaml`.
