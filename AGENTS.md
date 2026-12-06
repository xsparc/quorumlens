# QuorumLens

QuorumLens is an experimental Rust replicated key-value service. Keep the MVP
bounded to three fixed nodes, put/get, durable storage, and reproducible failure
investigation. Never describe simulation as physical power-loss validation.

Read docs/architecture/overview.md and docs/roadmap/implementation-roadmap.md
before changing behavior. Keep requirements, risks, and observed validation in
docs/governance/. Follow OpenSteward research, delivery, and evidence workflows.

Use synthetic data. Never include private paths, operator configuration, raw
environment output, or credentials in public files. Preserve configured Git
identity. Publication, merge, release, and deployment need their own authority.

Run cargo fmt --check, cargo clippy --locked --all-targets -- -D warnings,
cargo test --locked, the documented demo, and the governance checker before
handoff. Review malformed input, durability, and pending request semantics.

Changes remain experimental until their exact scope has observed verification.
Keep deferred work explicit; a missing check is not a passed check.
