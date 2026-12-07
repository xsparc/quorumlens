# Design history

This directory indexes requirements and observed evidence. It does not grant
operational authority or replace architecture, roadmap, code, or tests.

| Decision | Requirement | Consequence |
| --- | --- | --- |
| [ADR 0001](../architecture/decisions/0001-bounded-replicated-store.md) | REQ-DURABLE-STORAGE | Explicit persistence and recovery boundaries |
| ADR 0001 | REQ-FIXED-CLUSTER | Fixed three-node put/get service |
| ADR 0001 | REQ-FAILURE-INVESTIGATION | Explain a deliberately faulty durability boundary |
| ADR 0001 | REQ-BOUNDED-INPUT | Bound protocol, storage, and analysis work |
| [ADR 0002](../architecture/decisions/0002-whole-key-failure-isolation.md) | REQ-FAILURE-ISOLATION | Preserve whole-key semantics and bound total analysis effort |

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
PR #1 was subsequently squash-merged as `94c774e` and the repository made public
by the maintainer. These events do not establish production readiness.

The planned external checker was replaced by a bounded Rust reference checker;
the [ADR](../architecture/decisions/0001-bounded-replicated-store.md) records the
toolchain reason, input limits and narrower specification. Porcupine and Maelstrom
remain research references, not runtime dependencies.

## 2026-12-08: Export a directly checkable failing history

QL003-ISOLATION-EXPORT extends the offline workflow. Design: `docs/architecture/decisions/0003-isolation-export.md`.
Observed checks and limits: `docs/governance/isolation-export-validation.md`.
Draft review remains pending; historical evidence is unchanged.
