# Record real native client histories

Status: accepted for draft implementation, 10 December 2026.
Authorized by the complete portfolio development sweep started 9 December.

The current service returns previous values and the v2 checker can verify them,
but users must hand-author histories or use a fixed crash demo. Add a bounded
native client recorder that executes an explicit workload against a trusted
loopback endpoint and writes the observed v2 history for `check` and `isolate`.

A workload contains schema version 1 and ordered phases of concurrent put/get
actions. Each phase has 1–4 actions; there are at most eight actions overall and
at most 16 KiB of serialized workload. Phases wait for all client responses or
timeouts before starting the next phase. Each action is submitted exactly once;
there is no redirect, retry, cluster initialization or hidden workload expansion.
The ordinary protocol retains its five-second request deadline.

A shared monotonic logical event counter records invocation and observed response
boundaries. Successful writes retain their actual previous values. A timed-out,
disconnected or otherwise ambiguous write has outcome unknown and no completion
boundary: it may still take effect after later phases start. Only documented
pre-admission errors prove rejection. Failed reads are rejected observations and
cannot change the state. Malformed/unrepresentable successful responses fail the
recording rather than becoming invented values.

Validate the workload/address and reserve a new output file before sending any
request. Existing destinations cause no workload execution. After all observations
are collected, validate and serialize within the checker's 256 KiB limit, write
and flush. An interrupted or failed recording may leave an empty/incomplete
reservation; it is not a valid history or proof that no writes occurred.

Recording success means observations were saved, not that the history passed.
The existing checker starts from an empty map. Use fresh synthetic keys known to
be absent and include all clients touching those keys; pre-existing state or
unrecorded clients can explain an apparent violation. No latency benchmark,
failure injection, durability guarantee, authentication, deployment or physical
power-loss claim is added.

Acceptance: real three-node native execution produces a checkable history with
concurrent writes and subsequent reads; phase boundaries preserve known order.
Protocol fixtures exercise lost responses, explicit rejection and unknown writes
that later take effect. Invalid/oversized workloads and existing outputs send no
requests. Native and simulation feature suites, strict lint, demo, process crash
tests and governance gates remain required.
