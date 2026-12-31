# QuorumLens

Experimental Rust replicated key-value storage with durable logging and
reproducible crash-recovery investigations.

Run three Raft nodes, acknowledge a write, discard unflushed state, and inspect
the result. The included experiment demonstrates why reporting persistence too
early can lose an acknowledged value. The corrected adapter preserves it under
the same modeled fault.

## Try the investigation

Install the Rust toolchain declared in `rust-toolchain.toml`, then run:

```sh
git clone https://github.com/xsparc/quorumlens.git
cd quorumlens
cargo run --locked -- demo --output demo-output
```

Open `demo-output/report.html`. The report compares two actual OpenRaft clusters
using the same service, WAL encoding, and recovery logic. The disks are modeled:
the deliberately faulty adapter reports a flush without retaining the bytes.
No provider account, GPU, cloud service, or production data is needed.

The output directory must be new. The command returns success only when the
faulty adapter produces a rejected history and the correct adapter produces a
consistent one. It also writes JSON histories for independent inspection:

```sh
cargo run --locked -- check demo-output/correct-history.json
cargo run --locked -- check demo-output/faulty-history.json
```

The checker returns exit `0` for a consistent history, `1` for a violation, and
`2` for invalid input or an exhausted analysis budget. The second command above
is expected to return `1`.

## Isolate a failing key

```sh
cargo run --locked -- isolate demo-output/faulty-history.json
cargo run --locked -- isolate examples/isolation-history.json
```

The synthetic example reduces four operations on two keys to the two operations
on `lost`, whose acknowledged write disappeared. Both commands return 1.
Each prints JSON containing the original check, an optional `isolated_history`,
its independent check, and total explored states. The exit code describes the
original history using the same 0/1/2 convention as `check`; this example returns 1.
Save the `isolated_history` object as JSON to inspect it with `check`.

Isolation removes unrelated keys while preserving every operation on the selected
key, including ambiguous writes. It chooses the first proven failing key in
lexical order and shares one 100,000-state budget across all searches.
Revisiting a proven dead state within a search costs no additional state.
For example, two overlapping acknowledged writes of the same value followed
by a stale read of an absent key take four states to disprove. With only
three states available the result remains unknown. A null
projection means no key was isolated; consult the original verdict and reason.
This is not operation minimization or a replay. The demo already uses one key,
so its history is returned unchanged. Use synthetic histories: output contains
their original keys and values.

## The service

Capture real client observations with
`quorumlens record --address 127.0.0.1:7401 --workload examples/native-workload.json --output recorded-history.json`,
then pass the result to `check` or `isolate`. Use the current leader and fresh
synthetic keys. The [native recording guide](docs/native-recording.md) explains
concurrent phases, ambiguous writes and the empty-initial-state assumption.

The native `node` command runs a persistent service with fixed node IDs 1, 2, 3.
It supports `put`, linearizable `get`, `status`, and one-time `init`. Reads use
a quorum barrier; unavailable quorums return an error. A timed-out write can
still commit, so callers must preserve its unknown outcome.

See [running a native cluster](docs/operations.md) for complete commands.

| Component | Behavior |
| --- | --- |
| Consensus | OpenRaft 0.9.25; three fixed voters |
| Storage | Checksummed, bounded WAL; flush before reporting persistence; restart recovery |
| Transport | Versioned, length-prefixed JSON over loopback TCP; bounded frames and deadlines |
| Crash experiment | Real service and storage state transitions with an explicit volatile/durable disk model |
| History checking | Independent bounded sequential key-value specification; unknown writes may take effect |
| Report | Standalone HTML and JSON, escaped observations, no remote assets |

This is an experimental local system for trusted peers. It has no client or
peer authentication. Local processes can send protocol messages. Use synthetic
data in a disposable directory; see [security](SECURITY.md).

Native disk flushes, process restarts, and modeled loss of volatile bytes are
different evidence. The demo does not validate physical power-loss behavior.
Its steps and outcomes are repeatable; native election timings are not promised
to be identical. A passing finite history is not a proof of all executions.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --features simulation
python scripts/test_governance.py
python scripts/check_governance.py --strict --as-of today
```

The simulation feature selects virtual networking for tests; run the ordinary
CLI without it. Dependencies are locked. The initial supported toolchain and
CI targets are documented in [contributing](CONTRIBUTING.md).

Read the [architecture](docs/architecture/overview.md),
[design decision](docs/architecture/decisions/0001-bounded-replicated-store.md),
[roadmap](docs/roadmap/implementation-roadmap.md), and
[observed validation](docs/governance/verification-and-validation.md).
Snapshots/compaction, changing membership, transactions, sharding, and automated
failure minimization are outside the initial milestone.

MIT licensed. OpenRaft and Turmoil supply consensus and simulation foundations;
their licenses remain applicable. The bounded reference checker is implemented
locally; Porcupine and Maelstrom informed the research but are not dependencies.

## Check the previous value returned by a write

Version 2 histories admit a completed put with `{"status":"put_result","previous":"old"}`. Explicit `null` means the key was absent. The checker compares the observed previous value with the candidate state immediately before applying the write. The crash demo records the actual put response. Pending writes stay optional, and version 1 acknowledgement-only histories keep their original interpretation.

Run `quorumlens check history.json` or `quorumlens isolate history.json --output failing.json`. A `put_result` requires a completion boundary and an explicit `previous` member. An ordinary `ok` put still records an acknowledgement only.

## Reproduce a torn write at every frame boundary

Run `cargo test --locked --test storage`. The recovery matrix builds a real
WAL with a vote, two log entries and two applied states. It truncates the final
apply at every byte, checks the retained prefix and previous value, retries
the pending apply, and reopens the store. A separate test flips one bit at
every byte of a complete interior append. Recovery must reject each damaged
log without altering its bytes. These are deterministic file mutations on
temporary storage, not physical power-loss tests.

### Check conflicting write replies

Run `cargo test --locked --test put_results` to compare the checker with
both possible orders of two overlapping writes to an empty key. Of 64
combinations of previous values and a subsequent read, exactly two are
consistent. Reversing the serialized operation list must preserve each
verdict and the exact successful order. This tests the history checker
independently of network and storage behavior.

### Unrelated timeouts in a history

After validating the entire input, the checker leaves a pending write out
of the search if no successful read or v2 previous-value reply observes
its key. A timeout has no response edge to later calls. Omitting it keeps
all required observations intact. This can turn an exhausted search into
a verdict without raising the budget. A missing ID in the witness does
not imply that the service aborted that write.
