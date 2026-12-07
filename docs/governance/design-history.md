# Design history

This directory indexes requirements and observed evidence. It does not grant
operational authority or replace architecture, roadmap, code, or tests.

| Decision | Requirement | Consequence |
| --- | --- | --- |
| [ADR 0001](../architecture/decisions/0001-bounded-replicated-store.md) | REQ-DURABLE-STORAGE | Explicit persistence and recovery boundaries |
| ADR 0001 | REQ-FIXED-CLUSTER | Fixed three-node put/get service |
| ADR 0001 | REQ-FAILURE-INVESTIGATION | Explain a deliberately faulty durability boundary |
| ADR 0001 | REQ-BOUNDED-INPUT | Bound protocol, storage, and analysis work |

The [registry](project-evidence.toml) follows the OpenSteward v1 record structure.
The project-local checker validates record types, references, status transitions,
review dates, and accepted ADR coverage. It does not execute application tests or
establish that a referenced assertion is true.

The accepted direction is recorded in [DirectionBriefV1](direction-brief.json).
Implementation status and actual commands belong in
[verification and validation](verification-and-validation.md).

The initial implementation satisfies the four requirements under its documented
trusted-local and modeled-fault scope. Source review fixes, Windows checks,
independent review of `63a6cd5`, and successful hosted Linux/Windows execution are
recorded there. QL001 closes with [private draft PR #1](https://github.com/xsparc/quorumlens/pull/1).
The draft remains open for maintainer review; closure does not authorize merge
or production use.

The planned external checker was replaced by a bounded Rust reference checker;
the [ADR](../architecture/decisions/0001-bounded-replicated-store.md) records the
toolchain reason, input limits and narrower specification. Porcupine and Maelstrom
remain research references, not runtime dependencies.
