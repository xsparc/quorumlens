# Threat model

## Intended boundary

The MVP serves synthetic data to trusted peers and clients on loopback. It has
no public identity service, transport encryption, or tenant isolation. Loopback
binding limits network exposure; it does not authenticate other local processes.
Run it under an unprivileged account in an operator-controlled directory.

## Risks and required evidence

| Risk | Required behavior | Verification |
| --- | --- | --- |
| False persistence acknowledgement | Durable state reaches the documented flush boundary before completion | Interrupted-write and recovery tests; faulty/correct incident |
| Truncated or corrupt WAL | Validate record length and checksum; document recoverable trailing fragments and refuse unexplained corruption | Synthetic tail truncation and bit corruption fixtures |
| Two processes mutate one store | Exclusive ownership or refusal of concurrent opens | Native double-open test |
| Malformed or oversized messages | Reject bounded frames before large allocations; validate node and operation fields | Negative protocol tests |
| Resource exhaustion | Bound retained log, values, concurrent work, deadlines, histories and search budget | Limit and exhaustion fixtures |
| Misleading reduced incident | Preserve all operations on the selected key; recheck projections; share the total search budget | Isolation preservation, budget and CLI fixtures |
| Stale or ambiguous operations | Use consistent reads; preserve timeout ambiguity | Partition and pending-operation histories |
| Untrusted incident content | Escape rendered values and labels; load no remote scripts/assets | Report injection fixtures and offline demo inspection |
| Dependency or build compromise | Review direct dependencies; lock versions; run CI with read-only token and no persisted credentials | Lockfile, advisory check, pinned CI action revisions |

Checksums detect accidental corruption and are not an authenticity mechanism.
An attacker who controls a storage directory or peer process is outside the MVP's
trust boundary. No security certification or production readiness is implied.

## Deferred exposure

Public service deployment requires a new design covering authentication, peer
identity, authorization, TLS, abuse controls, operator secrets, and protected
storage. Physical durability and availability claims require evidence on the
named filesystem, operating system, hardware, and workload.

## Dependency maintenance

The 2026-12-07 RustSec audit of the initial lockfile found no known vulnerabilities
and reported `RUSTSEC-2026-0543`: transitive `chrono` 0.4.45 is unmaintained.
OpenRaft and its macros depend on it. No advisory was suppressed. Track upstream
dependency replacement before promoting this experimental service beyond local
use; an informational maintenance warning is not a clean maintenance bill.
