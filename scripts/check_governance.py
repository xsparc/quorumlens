#!/usr/bin/env python3
"""Validate QuorumLens's repository-local evidence index without executing code.

This is a project-specific implementation of the documented v1 record contract.
A successful result verifies structure and references, not the referenced claims.
"""

from __future__ import annotations

import argparse
import json
import re
import tomllib
from datetime import date, datetime, timezone
from pathlib import Path, PurePosixPath


PRIORITY = [
    "docs/architecture/overview.md",
    "docs/roadmap/implementation-roadmap.md",
    "docs/architecture/decisions/",
    "code-and-tests",
    "supporting-documentation",
]
FIELDS = {
    "objectives": {"id", "statement", "status", "source_refs", "validation_refs"},
    "requirements": {
        "id", "statement", "status", "objective_ids", "roadmap_refs", "design_refs",
        "implementation_refs", "verification_refs", "validation_refs", "risk_refs",
        "deferral_reason", "reconsideration_trigger",
    },
    "work_items": {
        "id", "title", "status", "requirement_ids", "roadmap_refs", "approval_ref",
        "acceptance_refs", "evidence_refs",
    },
    "research_decisions": {
        "id", "finding", "disposition", "source_urls", "observed_on", "reviewed_on",
        "review_due", "decision_ref",
    },
}
STATUSES = {
    "objectives": {"active", "superseded"},
    "requirements": {"planned", "implemented", "deferred", "retired"},
    "work_items": {"proposed", "approved", "in-progress", "verified", "closed", "blocked"},
}


def check(root: Path, as_of: date | None = None) -> dict:
    root = root.resolve()
    findings: list[dict] = []
    counts: dict[str, int] = {}

    def issue(code: str, record: str, field: str, warning: bool = False) -> None:
        findings.append({"code": code, "record": record, "field": field,
                         "severity": "warning" if warning else "error"})

    def finish() -> dict:
        findings.sort(key=lambda item: (item["record"], item["field"], item["code"]))
        status = "fail" if any(f["severity"] == "error" for f in findings) else (
            "warn" if findings else "pass")
        return {"schema_version": 1, "status": status, "counts": counts,
                "findings": findings}

    try:
        with (root / "docs/governance/project-evidence.toml").open("rb") as source:
            data = tomllib.load(source)
    except (OSError, ValueError):
        issue("registry.unreadable", "registry", "registry")
        return finish()

    if set(data) - ({"schema_version", "project", "authority", "review"} | set(FIELDS)):
        issue("schema.unknown-fields", "registry", "registry")
    if type(data.get("schema_version")) is not int or data.get("schema_version") != 1:
        issue("schema.version", "registry", "schema_version")
    if data.get("project") != "quorumlens":
        issue("project.identity", "registry", "project")
    if data.get("authority") != {"source_priority": PRIORITY, "dhf_is_authoritative": False}:
        issue("authority.contract", "registry", "authority")

    def string(record: dict, field: str, identity: str) -> str:
        value = record.get(field)
        if not isinstance(value, str) or not value.strip():
            issue("schema.string", identity, field)
            return ""
        return value

    def strings(record: dict, field: str, identity: str, required: bool = True) -> list[str]:
        value = record.get(field)
        if not isinstance(value, list) or any(not isinstance(v, str) or not v.strip() for v in value):
            issue("schema.string-array", identity, field)
            return []
        if required and not value:
            issue("traceability.empty", identity, field)
        if len(set(value)) != len(value):
            issue("traceability.duplicate", identity, field)
        return value

    def local(reference: str, identity: str, field: str) -> None:
        # Whole-file references only: no unchecked anchors or symbol assertions.
        path = PurePosixPath(reference)
        if (not reference or reference != path.as_posix() or path.is_absolute()
                or any(c in reference for c in ("\\", ":", "#"))
                or any(p in {".", "..", ".git", ".agents", ".codex"} for p in path.parts)):
            issue("reference.unsafe", identity, field)
            return
        resolved = (root / reference).resolve()
        if not resolved.is_relative_to(root) or not resolved.is_file():
            issue("reference.missing", identity, field)

    def dates(record: dict, keys: list[str], identity: str) -> None:
        parsed: list[date] = []
        for key in keys:
            try:
                value = record.get(key)
                if not isinstance(value, str) or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", value):
                    raise ValueError
                parsed.append(date.fromisoformat(value))
            except ValueError:
                issue("review.invalid-date", identity, key)
        if len(parsed) == len(keys):
            if parsed != sorted(parsed):
                issue("review.date-order", identity, keys[-1])
            if as_of and parsed[-1] < as_of:
                issue("review.overdue", identity, keys[-1], warning=True)

    review = data.get("review")
    if not isinstance(review, dict) or set(review) != {"last_reviewed", "review_due"}:
        issue("review.schema", "registry", "review")
    else:
        dates(review, ["last_reviewed", "review_due"], "review")

    records: dict[str, list[dict]] = {}
    identities: set[str] = set()
    groups: dict[str, set[str]] = {}
    for kind, allowed in FIELDS.items():
        value = data.get(kind)
        if not isinstance(value, list):
            issue("schema.record-array", "registry", kind)
            value = []
        records[kind] = []
        groups[kind] = set()
        for candidate in value:
            if not isinstance(candidate, dict):
                issue("schema.record", "registry", kind)
                continue
            identity = string(candidate, "id", kind)
            if not re.fullmatch(r"[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+", identity):
                issue("record.invalid-id", kind, "id")
                identity = kind
            candidate = dict(candidate)
            candidate["id"] = identity
            if "status" in candidate and not isinstance(candidate["status"], str):
                issue("schema.string", identity, "status")
                candidate["status"] = ""
            if "disposition" in candidate and not isinstance(candidate["disposition"], str):
                issue("schema.string", identity, "disposition")
                candidate["disposition"] = ""
            if identity in identities:
                issue("record.duplicate-id", identity, "id")
            identities.add(identity)
            groups[kind].add(identity)
            if set(candidate) - allowed:
                issue("schema.unknown-fields", identity, kind)
            records[kind].append(candidate)
        counts[kind] = len(records[kind])

    indexed_adrs: set[str] = set()
    requirement_status = {r.get("id"): r.get("status") for r in records["requirements"]}
    for kind, items in records.items():
        for record in items:
            identity = record.get("id", kind)
            if not isinstance(identity, str):
                identity = kind
            status = record.get("status")
            if kind in STATUSES and status not in STATUSES[kind]:
                issue("record.invalid-status", identity, "status")
            string(record, "finding" if kind == "research_decisions" else (
                "title" if kind == "work_items" else "statement"), identity)
            for field, target in (("objective_ids", "objectives"), ("requirement_ids", "requirements")):
                if (kind == "requirements" and field == "objective_ids") or (
                        kind == "work_items" and field == "requirement_ids"):
                    for linked in strings(record, field, identity):
                        if linked not in groups[target]:
                            issue("traceability.unknown-id", identity, field)
                        elif kind == "work_items" and status in {"verified", "closed"}:
                            if requirement_status.get(linked) != "implemented":
                                issue("work.incomplete-requirement", identity, field)
            for field in sorted(FIELDS[kind]):
                if not field.endswith("_refs"):
                    continue
                optional = (kind == "requirements" and status != "implemented"
                            and field not in {"roadmap_refs", "design_refs"}) or (
                            kind == "work_items" and field == "evidence_refs"
                            and status not in {"verified", "closed"})
                for reference in strings(record, field, identity, required=not optional):
                    local(reference, identity, field)
                    if field == "design_refs":
                        indexed_adrs.add(reference)
            if kind == "requirements":
                if status == "deferred":
                    string(record, "deferral_reason", identity)
                    string(record, "reconsideration_trigger", identity)
                elif {"deferral_reason", "reconsideration_trigger"} & set(record):
                    issue("requirement.unexpected-deferral", identity, "status")
            if kind == "work_items":
                approval = record.get("approval_ref")
                needs_approval = status in {"approved", "in-progress", "verified", "closed"}
                if needs_approval and (not isinstance(approval, str) or not re.fullmatch(
                        r"conversation:\d{4}-\d{2}-\d{2}-[a-z0-9-]+|"
                        r"https://github\.com/xsparc/quorumlens/(issues|pull)/[1-9][0-9]*", approval)):
                    issue("work.missing-approval", identity, "approval_ref")
                if not needs_approval and approval is not None:
                    issue("work.unexpected-approval", identity, "approval_ref")
            if kind == "research_decisions":
                if record.get("disposition") not in {"adopted", "monitoring", "rejected"}:
                    issue("research.disposition", identity, "disposition")
                for source in strings(record, "source_urls", identity):
                    if not source.startswith("https://") or any(c.isspace() for c in source):
                        issue("research.source", identity, "source_urls")
                dates(record, ["observed_on", "reviewed_on", "review_due"], identity)
                local(string(record, "decision_ref", identity), identity, "decision_ref")

    for adr in sorted((root / "docs/architecture/decisions").rglob("*.md")):
        try:
            if not adr.resolve().is_relative_to(root):
                issue("reference.unsafe", "registry", "decisions")
                continue
            if re.search(r"(?im)^-?\s*Status:\s*accepted\s*$", adr.read_text(encoding="utf-8")):
                if adr.relative_to(root).as_posix() not in indexed_adrs:
                    issue("adr.unindexed", "registry", "design_refs")
        except (OSError, UnicodeError):
            issue("adr.unreadable", "registry", "decisions")
    return finish()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repository-root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--as-of", help="YYYY-MM-DD or today (UTC in hosted CI)")
    parser.add_argument("--strict", action="store_true", help="also fail on stale review dates")
    args = parser.parse_args()
    try:
        as_of = datetime.now(timezone.utc).date() if args.as_of == "today" else (
            date.fromisoformat(args.as_of) if args.as_of else None)
    except ValueError:
        parser.error("--as-of must be YYYY-MM-DD or today")
    result = check(args.repository_root, as_of)
    print(json.dumps(result, indent=2, sort_keys=True))
    return 1 if result["status"] == "fail" or (args.strict and result["status"] == "warn") else 0


if __name__ == "__main__":
    raise SystemExit(main())
