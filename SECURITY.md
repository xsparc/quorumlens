# Security

QuorumLens is experimental software intended for trusted local workloads with
synthetic data. Do not expose its peer or client ports to untrusted networks or
use it as the sole copy of important data. Its loopback boundary does not provide
authentication against other local processes.

See the [threat model](docs/security/threat-model.md) and
[verification limits](docs/governance/verification-and-validation.md).

For a suspected vulnerability, use GitHub's private vulnerability reporting
option if enabled for this repository. Otherwise open an issue requesting a
private reporting channel without including exploit details, credentials, private
data, or sensitive logs. A release-support policy will be defined before the
first supported release; no release is currently supported for production use.
