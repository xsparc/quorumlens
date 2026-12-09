# Native workload recording evidence

Baseline `f6472e0109d8a385eaabb232ecb8c163e429dd03`, inspected 10 December 2026.
The active service has a healthy hosted foundation and no open feature draft.
Version 2 previous-value checking is already merged. Recording actual native
observations has more immediate investigation value than another retained-file
validator or an unbounded storage/membership expansion.

`tests/recording.rs` includes a real three-node native cluster and separate
protocol fixtures. They verify previous values, phase boundaries, actual overlap,
no automatic retries, a lost write response followed by its visible effect,
documented rejection versus ambiguity, and draining a phase after an invalid
response. `tests/recording_cli.rs` verifies real framed responses through the CLI,
direct checker consumption, bounded input, and no requests when output already
exists. `scripts/test_cli.py` records and rechecks a fresh-key workload against
three actual node processes before its existing kill/restart checks.

Verification commands are `cargo fmt --check`, `cargo clippy --locked --all-targets
-- -D warnings`, `cargo test --locked`, the simulation-feature test/lint variants,
`cargo build --locked`, `python scripts/test_cli.py`, the documented `demo`, and
both governance scripts. Exact observed results and current hosted checks are
recorded in the draft PR. Native execution, protocol fixtures, virtual networking
and modeled disk loss remain distinct evidence. None establishes physical
power-loss behavior or consistency of unobserved executions.

Local observations: all 44 native tests passed, including eight new recording
tests. Formatting and both native and simulation strict Clippy checks passed.
The real three-process CLI recording/crash/restart check and the demo passed;
the governance suite passed five tests and strict registry validation passed.
The focused simulation and storage suites passed 12 tests. Windows Application
Control blocked an existing simulation-feature service test executable before
execution (OS error 4551), so the full local simulation run is **blocked**, not
passed. The unchanged hosted Linux and Windows jobs run that complete suite.
