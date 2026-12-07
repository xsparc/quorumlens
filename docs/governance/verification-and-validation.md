# Verification and validation

## Acceptance contract

QL001 is complete only when the following behavior has observed evidence and
independent review of the same candidate:

1. Three local nodes accept put/get; reads use the consensus library's consistency
   barrier. Loss of quorum fails or times out rather than claiming success.
2. Votes, logs, and required metadata recover according to the pinned library's
   contract. Interrupted writes and checksum errors have explicit outcomes.
3. The synthetic faulty persistence case loses an acknowledged value, the checker
   rejects its history, and the corrected case retains the acknowledged value.
4. Invalid/oversized requests, exhausted storage, and checker budget exhaustion
   have bounded explicit error/unknown results.
5. A documented demo, test suite, formatting, lint, and strict governance checks
   run on the candidate. Platform coverage is limited to observed environments.

## Verification commands

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo clippy --locked --features simulation --all-targets -- -D warnings
cargo test --locked --features simulation
cargo build --locked
python scripts/test_cli.py target/debug/quorumlens.exe
cargo run --locked -- demo --output demo-output
cargo run --locked -- check demo-output/correct-history.json
cargo run --locked -- check demo-output/faulty-history.json
python scripts/test_governance.py
python scripts/check_governance.py
python scripts/check_governance.py --as-of 2026-12-07 --strict
```

The process-test command above is for Windows; omit `.exe` on Linux. Use a new
demo output directory. The faulty history command intentionally returns exit 1.
A passing governance check validates the index only; it cannot certify the Rust
code. A dependency advisory scan is an additional check, not implied by tests.

## Observed results

Validation date: 2026-12-07. Executed platform: Windows x86-64 with Rust 1.97.1.
The implementation commit is `63a6cd50f178da039ec5f3878fa2392338806ff1`, following
baseline `d13a2fd`. Independent review approved this exact commit for private
draft review. Its source/test/toolchain snapshot SHA-256 is
`e4b8dca62ad57d4d966920417174531200980ae1546252756a3dbb6975c3c869`.

This digest covers `.cargo/config.toml`, `Cargo.toml`, `Cargo.lock`,
`rust-toolchain.toml`, all `src/**/*.rs`, `tests/**/*.rs`, and `scripts/*.py`.
Sort repository-relative POSIX paths, then hash each UTF-8 path, a NUL byte,
file contents with CRLF normalized to LF, and another NUL byte. Documentation
and CI definitions are excluded so this record can name the tested code without
a self-referential hash. Any covered-file change requires rechecking affected
evidence and updating the snapshot.

| Check | Observed result |
| --- | --- |
| Formatting | `cargo fmt --check` passed |
| Native warnings-denied clippy | Passed for all targets |
| Native Rust tests | 24 passed: 11 library, 2 service, 11 storage |
| OpenRaft storage conformance | Full `Suite::test_all` passed inside the storage test; its optional `save_committed` subcase is not implemented because application state is synchronously durable |
| Simulation warnings-denied clippy | Passed for all targets |
| Simulation Rust tests | 22 passed: 10 library, 1 partition/failover/healing, 11 storage |
| Repeated-seed simulation | Seed 42 produced the same normalized leader/outcome sequence twice; no all-event trace identity claim |
| Native subprocess regression | Three processes: acknowledged put, hard-kill leader, elect/read/write, hard-kill all, restart same stores without init, read both values; mismatched identity rejected without changing its record; children cleaned up |
| Executable demo | Faulty adapter produced the expected rejected history; correct adapter produced a consistent history |
| Check CLI | Correct history exit 0; faulty history exit 1 |
| Governance checker tests | 5 passed |
| Static and dated strict governance | Passed with no findings |
| RustSec lockfile audit | 0 known vulnerabilities; one unsuppressed unmaintained-dependency warning for chrono 0.4.45, `RUSTSEC-2026-0543` |

The advisory database subject was
`7720381ba9643c278c87f0a39c94c5e129d1522d`, dated 2026-12-05. The chrono warning
is tracked in the [threat model](../security/threat-model.md); it is not presented
as a clean maintenance result.

Independent source review covered storage, service, transport, history checking,
the demo, and HTML generation. It identified three issues subsequently corrected:
native restarts rejected `node.json`; membership validation did not enforce the
fixed voter configuration; and completed task records lacked a hard cap. The
updated source was reviewed and the tests above ran after those fixes. The
commit-specific review found no unresolved blocking issue within the documented
experimental scope.

[Draft PR #1](https://github.com/xsparc/quorumlens/pull/1) contains the implementation.
[Hosted CI run 47662053590](https://github.com/xsparc/quorumlens/actions/runs/47662053590)
passed both `ubuntu-latest` and `windows-latest` jobs for that implementation
commit, including native tests, process-crash recovery, simulated partition
tests, both lint modes, and governance checks. Documentation closeout preserves
the tested source digest. The CI trigger now runs on pull requests and main
pushes to avoid duplicate feature-branch and pull-request jobs.

The generated JSON was inspected and HTML escaping/CSP source tests passed.
Browser rendering was not visually verified: the available browser surface
prohibited the local `file://` preview. No screenshot or visual pass is claimed.
No benchmark or physical power-loss validation was performed.

## QL002: whole-key failure isolation

Validated on Windows x86-64 with Rust 1.97.1 on 2026-12-07, based on merged
main `94c774e`. Source/test/toolchain snapshot SHA-256, using the method above:
`950d57b83768d8b6d0d250e97765333b774c8f780bb9c8342345b76edf056706`.
The QL001 digest and results above remain historical evidence for that milestone.

- Seven new regression tests passed: whole-key preservation, passing-history
  safety, pending/rejected preservation, shared-budget exhaustion, deterministic
  selection/single-key reuse, malformed input/budget validation, and CLI round-trip.
- `cargo fmt --check`, native and simulation clippy with `-D warnings`, and both
  complete Rust suites passed: 31 native tests and 29 simulation-build tests.
- Native process regression passed leader kill, full restart, retained values,
  and identity rejection. The demo passed; `check` returned 0 for correct and
  1 for faulty persistence. `isolate` returned 1 for the faulty demo history.
- `isolate examples/isolation-history.json` returned the two `lost` operations
  from the four-operation fixture, with a failing projection and 8 total explored
  states. Single-key demo isolation retained its original two operations.
- Five governance checker tests, static structure and dated strict governance
  passed without findings. Source review covered projection preservation,
  budget accounting, input bounds, JSON output, and exit semantics.

The compiler emitted filesystem cache hard-link fallback warnings; compilation
and lint completed successfully. No dependency changed and no new advisory scan
was run. Hosted Linux/Windows validation belongs to the resulting PR's CI run;
local results do not claim hosted execution. No workload replay, operation-level
minimality, physical power-loss testing, or additional fault coverage is claimed.

## Evidence boundaries

- A model crash drops the volatile state explicitly named by the simulator.
  It does not emulate every filesystem, controller, or hardware failure.
- A native process restart tests application recovery; it is not a power-cut test.
  The hard-kill regression leaves the operating system's page cache intact.
- A checker success concerns the admitted history and sequential specification.
  It is not a proof for every execution. Pending writes may have taken effect.
- A dependency lockfile fixes resolution; it does not constitute a vulnerability
  scan. Record the actual advisory check separately.
- Hosted results above apply to the linked run and its exact implementation
  commit. Later source changes require new affected verification.
