# Export a directly checkable failing history

Status: accepted
Date: 2026-12-08

## Scope and acceptance

Add optional `isolate PATH --output HISTORY` to export only an already-proven failing whole-key projection. Serialize within the existing 256 KiB input bound, create the destination exclusively, flush it, and preserve the existing stdout record and verdict exit codes.

Rechecking the exported file must fail under the same specification. Preserve every operation of the selected key, including pending writes. Existing destinations, source paths and directories are never overwritten. Passing or invalid inputs create no file; unavailable destinations emit no success record.

## Rationale and alternative

Recheck a proven failing projection directly without manually extracting nested JSON. The alternative is manual JSON inspection/extraction, which leaves format mistakes undetected. This bounded extension follows the existing offline workflow without changing runtime, service or storage behavior.

See [the direction brief](../../governance/isolation-export-direction.json) for current primary-source review. The maintainer requested milestone selection, implementation and a draft PR; merge and release remain separate decisions.

## Limits

The export contains original keys, values and operation IDs: review it before sharing. It does not minimize individual operations, replay a workload, authenticate a history, or prove physical durability. New Unix files request mode 0600; Windows uses directory ACLs. A write/flush failure can leave a partial new file; remove it only after inspecting the failure, then retry to a new destination.
