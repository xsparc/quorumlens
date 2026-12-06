# Contributing

Keep changes bounded to a reproducible behavior. Read the architecture and
roadmap before changing durability, replication, recovery, or protocol semantics.
Explain the expected behavior, failure model, and evidence in each pull request.

Use Rust 1.97.1 from rust-toolchain.toml and the dependency resolution in Cargo.lock.
Python 3.11 or newer runs the
dependency-free governance checks. Follow the commands in
[verification and validation](docs/governance/verification-and-validation.md).
Run the README demo when changing user-visible behavior.
Native and simulation feature builds exercise different transports; run both.
The CI matrix targets Linux and Windows. Check the observed validation record
before treating a configured platform as an executed result.

Tests should cover the invariant at risk, including negative and interrupted
operations. Do not describe a process restart as physical power-loss testing.
Keep intentional faulty adapters restricted to explicit synthetic demonstrations.
Never convert a timeout, skipped check, or exhausted search budget into a pass.

Use repository-relative paths and synthetic data in documentation and examples.
Never commit credentials, personal data, machine configuration, generated runtime
stores, or unreviewed execution logs. Do not change Git author identity for a PR.

Dependency updates must identify the affected storage/runtime contract and run
its regression tests. CI action revisions are pinned; review official changes
before updating them. Contributions are distributed under the repository's MIT
license. Publication, releases, and deployment are maintainer decisions.
