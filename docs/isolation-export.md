# Export a directly checkable failing history

Recheck a proven failing projection directly without manually extracting nested JSON.

```sh
quorumlens isolate examples/isolation-history.json --output isolated.json
quorumlens check isolated.json
```

Add optional `isolate PATH --output HISTORY` to export only an already-proven failing whole-key projection. Serialize within the existing 256 KiB input bound, create the destination exclusively, flush it, and preserve the existing stdout record and verdict exit codes.

Exit 0 means the original passed, 1 means it failed, and 2 means unknown or an error. A failure verdict is expected when exporting a counterexample. No file is created when no proven projection is available.

The export contains original keys, values and operation IDs: review it before sharing. It does not minimize individual operations, replay a workload, authenticate a history, or prove physical durability. New Unix files request mode 0600; Windows uses directory ACLs. A write/flush failure can leave a partial new file; remove it only after inspecting the failure, then retry to a new destination.
