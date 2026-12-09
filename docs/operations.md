# Running a native cluster

Build once with `cargo build --locked --release`. The executable is
`target/release/quorumlens` (`quorumlens.exe` on Windows). The following commands
use `quorumlens` to refer to that executable. Run each node in a separate terminal.
Use a new parent directory for the three stores. Each node directory is owned
exclusively by QuorumLens and must be empty on its first use.

```sh
quorumlens node --id 1 --listen 127.0.0.1:7401 --data-dir data/node1 --peer 1=127.0.0.1:7401 --peer 2=127.0.0.1:7402 --peer 3=127.0.0.1:7403
quorumlens node --id 2 --listen 127.0.0.1:7402 --data-dir data/node2 --peer 1=127.0.0.1:7401 --peer 2=127.0.0.1:7402 --peer 3=127.0.0.1:7403
quorumlens node --id 3 --listen 127.0.0.1:7403 --data-dir data/node3 --peer 1=127.0.0.1:7401 --peer 2=127.0.0.1:7402 --peer 3=127.0.0.1:7403
```

Initialize once through one node:

```sh
quorumlens init --address 127.0.0.1:7401
quorumlens status --address 127.0.0.1:7401
```

Wait for a leader and send writes and reads to its address. For leader 1:

```sh
quorumlens put --address 127.0.0.1:7401 example acknowledged
quorumlens get --address 127.0.0.1:7401 example
```

Errors can include a leader ID. The client does not automatically retry writes:
an ambiguous write could already have committed. The MVP has no request
deduplication or exactly-once API. Repeating an identical put preserves that
value but is still a new consensus operation.

Stop a node with Ctrl+C. Restart with exactly the same ID, addresses, and store.
Do not reinitialize a cluster after restart or reuse a node's data for a new
identity. Wait for a quorum before expecting requests to succeed. Stopping two
nodes makes the cluster unavailable until enough members return.

## Storage limits and recovery

The WAL is bounded to 64 MiB and 10,000 retained log entries. There is no automatic
compaction. Capacity checks reject new writes; reserve enough disk space and use
small synthetic workloads. Recovery accepts an incomplete final frame as a torn
tail and rejects checksum failures or invalid state. It must not silently skip
a corrupt complete record. Keep the store on a local filesystem in an
operator-controlled directory; shared and network filesystems are unsupported.

The service uses OS flush requests before reporting durability. This is not a
claim about every device, filesystem, power failure, or external modification.
Never alter WAL files while a node is running.

## History files

`check` accepts a regular JSON file of at most 256 KiB and 24 operations starting
from an empty map. Keys are 1..256 UTF-8 bytes; values are at most 4096 bytes.
The exhaustive search visits at most 100,000 states. An exhausted budget gives
`unknown`. Completion boundaries encode observed order rather than synchronized
wall clocks. Unknown writes have no completion boundary and can take effect
later. A `rejected` outcome is appropriate only when no effect is guaranteed.
An earlier completion constrains a later call only when its boundary is strictly
smaller. Equal boundaries are treated as concurrent; use distinct increasing
event positions when recording a known response-before-invocation order.

The checker is separate from the service implementation; it sees only client
operations and their outcomes. It does not prove liveness or authenticate the
history. Version 1 uses acknowledgement-only puts with null results; version 2
can retain and check the service's actual previous value in `put_result`.
`report.json` includes the model and the fixed scenario steps.

Use [native workload recording](native-recording.md) to collect version 2 client
observations. It does not establish initial state or include unrecorded clients.

## Exporting an isolated history

Use `quorumlens isolate history.json --output isolated.json`, then
`quorumlens check isolated.json`. Both return 1 for a proven violation.
See [isolation export](isolation-export.md) for no-overwrite behavior,
no-projection handling and sharing limits.
