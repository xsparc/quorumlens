# Record a native workload

Start a fresh three-node cluster using [the operations guide](operations.md),
initialize it once and wait for a leader. For leader 1, run:

```sh
quorumlens record --address 127.0.0.1:7401 --workload examples/native-workload.json --output recorded-history.json
quorumlens check recorded-history.json
quorumlens isolate recorded-history.json
```

The example writes `first`, then concurrently writes `second` and reads the same
key, then reads once more. The concurrent read may see either value. The final
read must see `second` when all requests succeed. The write records the actual
previous value; the checker chooses an ordering consistent with observed events.

Use fresh synthetic keys known to be absent before recording and include every
client touching those keys. The checker starts from an empty map. Existing data
or unrecorded writers can explain an apparent violation; the recorder does not
reset a cluster or establish its initial state.

## Workload and result contract

The JSON workload has exactly `schema_version: 1` and `phases`, an array of arrays
of existing put/get action objects. Each phase contains 1–4 concurrent operations;
there are at most eight operations overall and 16 KiB of serialized workload.
Keys/values keep the service's 256/4096 UTF-8-byte bounds. Every phase finishes
its client observations before the next begins. There are no retries, redirects,
implicit initialization calls or provider requests. Each ordinary wire request
retains the five-second deadline, so eight single-operation phases may take
approximately forty seconds when every endpoint request times out.

The recorder uses distinct logical event positions, not wall-clock timestamps or
latency measurements. Successful puts use v2 `put_result` outcomes. A disconnected
or timed-out write remains `unknown` without a completion boundary because it
can commit later. Only `key_size`, `value_size` and `storage_capacity` pre-admission
errors establish a rejected write. Failed reads are rejected, with no invented
value. The recorder never converts a timeout into proof of absence.

The output must be new. Its file is reserved before any workload request is sent;
existing files, including the input path, are preserved. Recording returns exit
0 only after the validated history is written and flushed. Stdout reports counts
of recorded operations, unknown writes and rejected observations, with
`checked:false`. It is not a consistency verdict. Use `check` separately.

On validation, output, malformed-success or other recording errors, exit 2 emits
a fixed diagnostic. Some writes may already have occurred, and an empty/partial
reserved output can remain. Do not retry an entire workload assuming it had no
effect. Caller directories must remain under stable operator control. Histories
contain original synthetic keys and values; review them before sharing.

This is a native client for trusted loopback peers. Simulation builds refuse the
command. No authentication, failure injector, benchmark, physical durability
claim or replay guarantee is added. See [ADR 0004](architecture/decisions/0004-native-workload-recording.md)
and [verification evidence](governance/native-recording-validation.md).

A lost write response leaves a pending operation. The checker can consider
that write applied, but it cannot invent a value that was never submitted.
The eight-operation round-trip regression records one lost response followed
by seven reads. An impossible final read still fails after JSON reload, while
a zero search budget remains inconclusive.
