# Implementation roadmap

## QL001: initial MVP

Approved scope: implement the QuorumLens MVP and prepare a private draft PR.
Acceptance requires a working local three-node put/get service, restart recovery,
a reproducible deliberately faulty persistence example and corrected comparison,
bounded protocol/storage inputs, an independent history checker, documentation,
automated checks, and independent review of the final candidate.

| Stage | Observed state |
| --- | --- |
| Dependency combination | Rust 1.97.1, OpenRaft 0.9.25 and Turmoil 0.7.2 exercised on Windows and hosted Linux |
| Durable service | Fixed three-node put/get, persisted identity, bounded WAL and native recovery implemented |
| Fault investigation | Faulty/correct disk-model comparison and bounded Rust history checker implemented |
| Failure tests | Native leader kill, full-cluster hard kill/restart, and seeded network partition/healing passed |
| Review handoff | Commit `63a6cd5` independently reviewed; hosted Linux and Windows CI passed; private draft PR #1 opened |

The [validation record](../governance/verification-and-validation.md) identifies
the tested source snapshot and its limits. QL001's implementation and draft
handoff are complete in [draft PR #1](https://github.com/xsparc/quorumlens/pull/1).
PR #1 was squash-merged as `94c774e`, and the maintainer made the repository public.

## QL002: bounded failure isolation

Add `isolate PATH` to extract a proven failing whole-key history from an admitted
history. Preserve all same-key operations and their ambiguous outcomes, share
one search budget, and emit JSON that can be rechecked. Acceptance and design
are in [ADR 0002](../architecture/decisions/0002-whole-key-failure-isolation.md).
Validation is recorded in the [validation record](../governance/verification-and-validation.md).
Storage protocol changes, arbitrary operation minimization and workload replay
remain outside this milestone.

## Deferred

Service-level snapshot transfer/compaction, membership changes, sharding,
transactions, leases, external effects, automated failure minimization, a hosted
dashboard, and physical storage durability require later bounded work. The
storage snapshot trait exists for library conformance and does not expand the
service's exposed scope.

Track replacement of OpenRaft's unmaintained transitive chrono dependency before
promoting beyond trusted local use. See the [threat model](../security/threat-model.md).

## QL003-ISOLATION-EXPORT: Export a directly checkable failing history

Add optional `isolate PATH --output HISTORY` to export only an already-proven failing whole-key projection. Serialize within the existing 256 KiB input bound, create the destination exclusively, flush it, and preserve the existing stdout record and verdict exit codes.

Acceptance: Rechecking the exported file must fail under the same specification. Preserve every operation of the selected key, including pending writes. Existing destinations, source paths and directories are never overwritten. Passing or invalid inputs create no file; unavailable destinations emit no success record.

Design: `docs/architecture/decisions/0003-isolation-export.md`. Evidence: `docs/governance/isolation-export-validation.md`.

## Check the previous value returned by a write

Version 2 histories admit a completed put with `{"status":"put_result","previous":"old"}`. See [verification](../../tests/put_results.rs).

## QL004-NATIVE-RECORDING: record native client observations

Execute bounded concurrent phases of explicit put/get actions and save actual
v2 histories for the existing checker/isolation workflow. Preserve ambiguous
writes, successful previous values and known phase ordering. Recording itself
does not establish a consistency verdict or initial state. Acceptance and limits
are in [ADR 0004](../architecture/decisions/0004-native-workload-recording.md),
with [observed evidence](../governance/native-recording-validation.md).

## WAL recovery boundary matrix

Exercise every byte cut of the final apply and single-bit changes at every
byte of an interior append in `tests/storage.rs`. Only incomplete final frames
may be discarded. Complete corruption must preserve the evidence for diagnosis.
The tests cover retry and a second reopen without changing the WAL format.

## Exact search budgets for converging histories

Count each distinct expanded state once within a check. Concurrent identical
writes can reach a previously rejected state in another order. Reuse that
proof at the budget boundary and preserve unknown for unexamined states.
