# ADR 0001: A bounded replicated store with explicit durability

- Status: accepted
- Date: 2026-12-07

## Context

The first useful result is an executable explanation of a replicated service
acknowledging a write before it becomes durable. A general distributed-system
simulator would duplicate substantial existing work. OpenRaft supplies consensus;
Turmoil supplies simulated faults; established history checkers provide independent
specification checks. The application must still implement storage and transport
correctly. See the [direction brief](../../governance/direction-brief.json).

## Decision

Implement a fixed three-node Rust service with put and linearizable get. The MVP
pins OpenRaft 0.9.25 and Turmoil 0.7.2 and uses Rust 1.97.1. Keep log
entries, votes, and recovery metadata durable before reporting the relevant
persistence operation complete. Bound keys, values, protocol frames, retained
logs, outstanding work, and checker effort.

Build one repeatable incident: a test-only adapter reports a flush too early,
modeled volatile state is lost on crash, and a completed write disappears after
recovery. Compare this with the correct persistence boundary. Explain the model
and retain evidence about the exact scenario, build and seed.

The sequential history specification is independent of the replication code.
Timed-out operations retain ambiguous outcomes. Analysis limits produce an
unknown result, never a success. The MVP uses an original bounded Rust reference
checker because the Go toolchain needed for Porcupine was unavailable. This keeps
the local demonstration within the Rust toolchain. The checker uses independent
positive, negative, overlapping, pending-operation and exhausted-budget fixtures.
It admits at most 24 operations and explores at most 100,000 states. It validates
put acknowledgements and get observations; put's returned previous value is
outside this specification. It is not a Porcupine integration or a general proof.

## Consequences

The MVP is for trusted local experimentation. It does not promise production
availability, physical power-loss durability, complete fault exploration, or
exactly-once external effects. Reads may fail when quorum is unavailable. A client
timeout does not imply that its write was rolled back.

Keep fixed membership and retained logs until their limits are reached. Defer
sharding, transactions, leases, dynamic membership, and general failure reduction.
The storage snapshot build/install/recovery trait is implemented and exercised by
storage tests. The service does not expose snapshot transfer or enable automatic
snapshotting/compaction. Add those service behaviors through a later reviewed
storage contract. No operation may report success for an unsupported behavior.

The native incident is a controlled sequence with repeatable verdicts; its
election timing is nondeterministic. Seeded Turmoil tests compare normalized
partition/failover/healing outcomes. These two scopes must stay explicit.

## Sources

- [OpenRaft application interfaces](https://docs.rs/openraft/latest/openraft/docs/getting_started/index.html)
- [Turmoil simulation framework](https://docs.rs/turmoil/0.7.2/turmoil/)
- [Maelstrom distributed systems workbench](https://github.com/jepsen-io/maelstrom)
- [Porcupine history checker](https://github.com/anishathalye/porcupine)
