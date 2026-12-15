# Architecture

QuorumLens is an experimental fixed three-node replicated key-value service.
Rust 1.97.1, OpenRaft 0.9.25, and Turmoil 0.7.2 form the verified dependency
combination. Cargo.lock fixes the complete dependency resolution.

## Components

| Component | Responsibility |
| --- | --- |
| `src/service.rs` | Fixed voter identities, client admission, writes and consistent reads |
| `src/network.rs` | Versioned length-prefixed JSON; native or simulated TCP |
| `src/storage.rs` | Exclusive store ownership, checksummed WAL, flush and recovery |
| `src/runtime.rs` | Seed propagation for OpenRaft tasks in simulation builds |
| `src/history.rs` | Independent bounded sequential key-value specification |
| `src/recording.rs` | Bounded phased native workload execution and observed v2 histories |
| `src/isolation.rs` | Whole-key failure isolation with a shared search budget |
| `src/demo.rs` | Real three-node service using explicit volatile/durable disk images |
| `src/report.rs` | Escaped standalone HTML and JSON observations |

The service fixes voter IDs to 1, 2 and 3 and binds each native store to its node
ID and configured peer addresses. There is no membership-change endpoint. Native
listeners and peer addresses must be loopback. Local processes are trusted;
the protocol provides no authentication or transport encryption.

A put passes admission checks and submits a command to OpenRaft. Its successful
response contains the previous value, if present. A get awaits OpenRaft's
`ensure_linearizable`, which confirms quorum leadership and waits for the read
barrier to be applied, before reading the state machine. A timed-out put can
still commit. There is no automatic write retry or request deduplication.

## Persistence

The native backend serializes WAL mutations under one lock. Each record has a
bounded length, header CRC and payload CRC. The file is flushed with `sync_all`
before the mutation is exposed or its persistence callback is completed. Votes,
log appends, truncation, application state, and storage-level snapshots all use
this path. Application state is persisted directly, so the optional OpenRaft
`save_committed` hook is not implemented.

Recovery replays complete validated records. It truncates only an incomplete
final frame; a complete corrupt frame or invalid state is an error. Native
stores reject concurrent opens, links and unrelated files. `node.json` records
the service identity and is checked before starting the node.

Snapshot build, install and recovery implement the storage trait and are tested.
The service disables automatic snapshots, snapshot transfer and compaction.
The WAL byte cap covers its entire lifetime and is not reclaimed after a purge.

## Bounds

| Resource | Limit |
| --- | --- |
| Key / value | 1..256 / 0..4096 UTF-8 bytes |
| Wire frame | 256 KiB |
| Request deadline / retained task records | 5 seconds / 64 |
| Retained log / lifetime WAL | 10,000 entries / 64 MiB |
| Client admission reserve | 512 log entries and 8 MiB for consensus work |
| WAL record | 48 MiB |
| History input / operation count | 256 KiB / 24 |
| History search | 100,000 explored states; exhausted budget returns unknown |

## Investigation and evidence

The disk model uses the same WAL encoding, state transitions and recovery as the
native backend. Its deliberately faulty mode acknowledges writes while retaining
only volatile bytes. An explicit model crash drops those bytes and invalidates
old handles. The native demo runs a fixed sequence, stops the nodes, applies that
modeled loss, restarts them and checks their client history. It does not promise
identical election timings or physical power-loss behavior.

The Rust reference checker is separate from the service and sees no Raft state.
It checks successful put acknowledgements and get results starting from an empty
map. Version 2 histories can also check the previous value observed by a successful put. Pending writes may take
effect or remain absent. Equal timestamps are concurrent; distinct logical event
positions preserve known response-before-invocation order.

Turmoil tests seeded virtual networking, partition failover and healing. The
repeated-seed assertion compares normalized outcomes, not every internal event.
Native hard-kill/restart checks are separate from modeled loss of volatile bytes.
See [observed validation](../governance/verification-and-validation.md).

`isolate` checks a history and then its whole-key projections. It preserves all
operations on the selected key and returns only a checked failing projection.
Original and projection searches share the existing state budget. See
[ADR 0002](decisions/0002-whole-key-failure-isolation.md) for the contract and limits.

## Export a directly checkable failing history

Add optional `isolate PATH --output HISTORY` to export only an already-proven failing whole-key projection. Serialize within the existing 256 KiB input bound, create the destination exclusively, flush it, and preserve the existing stdout record and verdict exit codes.

See `docs/architecture/decisions/0003-isolation-export.md` for the evidence boundary.

## Check the previous value returned by a write

Version 2 histories admit a completed put with `{"status":"put_result","previous":"old"}`. Explicit `null` means the key was absent. The checker compares the observed previous value with the candidate state immediately before applying the write. The crash demo records the actual put response. Pending writes stay optional, and version 1 acknowledgement-only histories keep their original interpretation.

`record` executes an explicit phased workload once against a trusted native
endpoint. A shared logical counter records observed call/response order; unknown
writes retain no completion boundary. New output is reserved before any request.
The command saves observations without running the checker or asserting initial
state. See [ADR 0004](decisions/0004-native-workload-recording.md).

## WAL recovery boundary matrix

Exercise every byte cut of the final apply and single-bit changes at every
byte of an interior append in `tests/storage.rs`. Only incomplete final frames
may be discarded. Complete corruption must preserve the evidence for diagnosis.
The tests cover retry and a second reopen without changing the WAL format.
