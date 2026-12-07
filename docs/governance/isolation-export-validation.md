# Export a directly checkable failing history: validation

Date: 2026-12-08. Baseline: `2f9a140872aec45b6604a40f8bb3b31456de4b48`.

Windows / Rust 1.97.1: 34 native and 32 simulation-build tests passed, including three export regressions. Native and simulation all-target Clippy with warnings denied and formatting passed. Unix permission/symlink coverage is compiled only on Unix. Compiler cache hard-link fallback warnings remain.

The implementation/test snapshot digest below binds local results; the PR head
binds the final documentation and code. Independent review and hosted checks are
reported separately and are not implied by local verification.

Scope: Rechecking the exported file must fail under the same specification. Preserve every operation of the selected key, including pending writes. Existing destinations, source paths and directories are never overwritten. Passing or invalid inputs create no file; unavailable destinations emit no success record.

Limitations: The export contains original keys, values and operation IDs: review it before sharing. It does not minimize individual operations, replay a workload, authenticate a history, or prove physical durability. New Unix files request mode 0600; Windows uses directory ACLs. A write/flush failure can leave a partial new file; remove it only after inspecting the failure, then retry to a new destination.

Snapshot SHA-256: `2118bb18e92c658c108b9f23d3b660fcee51d965e15df1f49e319c0b3e8c3e52`.
Method: sorted relative filenames and canonical LF bytes, each terminated with NUL.
Only platform line endings differ from the local test inputs.
Files: `Cargo.lock`, `Cargo.toml`, `rust-toolchain.toml`, `src/main.rs`, `tests/isolation.rs`, `tests/isolation_cli.rs`, `tests/isolation_export.rs`.

The native process crash/restart regression and the documented faulty/correct demo passed after rebuilding the native executable. The simulation-feature executable is not used for native-node validation.

Static governance and the strict gate dated 2026-12-08 passed.
Five governance regressions passed.
