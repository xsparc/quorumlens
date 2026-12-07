# ADR 0002: Whole-key failure isolation

- Status: accepted
- Date: 2026-12-07

## Context

QL002 adds a bounded investigation step after the initial durability demo.
Deleting a successful write while retaining its subsequent read can manufacture
a violation. Arbitrary operation deletion is therefore unsuitable for reducing
recorded histories without a workload replay and an explicit reduction contract.

[Porcupine's documentation](https://github.com/anishathalye/porcupine) describes
independent key partitions for key-value specifications. QuorumLens's current
specification has only single-key put/get operations and starts from an empty map.

## Decision

Add `isolate PATH` and a library function that first checks the admitted original
history, then checks whole-key projections in lexical key order. Return the first
proven failing projection. Preserve operation order, IDs, timestamps, values,
and all pending and rejected operations on the selected key. Never delete a
same-key operation. A single-key input reuses its original check result.

The existing 256 KiB input and 24-operation limits remain. All checker calls
share at most 100,000 explored states, including the original check. Exhaustion
does not establish a failure. An original failure remains a failure even if the
remaining budget cannot isolate a key. JSON distinguishes the original result
from the optional isolated history and its check result. Exit codes describe
the original check: 0 pass, 1 fail, 2 unknown or invalid input.

## Acceptance and limits

Verify exact preservation, independently recheck emitted projections, reject
malformed histories, test global budget exhaustion, and never emit a projection
for a passing or unknown original. Exercise JSON round-trip through the CLI.
Run existing native/simulation tests, demo, lints, and governance checks.

This is key isolation, not an operation-minimal counterexample, workload replay,
causal root-cause diagnosis, or new fault coverage. It adds no storage or network
behavior and no dependency. Cross-key transactions would require a new contract.
