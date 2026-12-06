"""Negative contract checks for the project-local evidence validator."""

import shutil
import tempfile
import unittest
from datetime import date
from pathlib import Path

from check_governance import check


class GovernanceContractTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        source = Path(__file__).resolve().parents[1]
        shutil.copytree(source / "docs", self.root / "docs")
        # The current registry may link code. Copy only explicitly listed files.
        import tomllib
        self.registry = self.root / "docs/governance/project-evidence.toml"
        data = tomllib.loads(self.registry.read_text(encoding="utf-8"))
        for kind in ("objectives", "requirements", "work_items", "research_decisions"):
            for record in data[kind]:
                for field, values in record.items():
                    if field.endswith("_refs"):
                        for value in values:
                            path = source / value
                            if path.is_file() and path.resolve().is_relative_to(source) and not (self.root / value).exists():
                                (self.root / value).parent.mkdir(parents=True, exist_ok=True)
                                shutil.copyfile(path, self.root / value)

    def change(self, before, after):
        text = self.registry.read_text(encoding="utf-8")
        self.assertIn(before, text)
        self.registry.write_text(text.replace(before, after, 1), encoding="utf-8")

    def test_valid_and_stale_are_distinct(self):
        self.assertEqual("pass", check(self.root, date(2026, 12, 7))["status"])
        self.assertEqual("warn", check(self.root, date(2100, 1, 1))["status"])

    def test_path_escape_rejected(self):
        self.change('source_refs = ["docs/architecture/overview.md"]', 'source_refs = ["../outside.md"]')
        codes = {item["code"] for item in check(self.root)["findings"]}
        self.assertIn("reference.unsafe", codes)

    def test_unknown_link_rejected(self):
        self.change('objective_ids = ["OBJ-EXPLAIN-DURABILITY"]', 'objective_ids = ["OBJ-MISSING-LINK"]')
        self.assertEqual("fail", check(self.root)["status"])

    def test_unindexed_accepted_decision_rejected(self):
        (self.root / "docs/architecture/decisions/9999-unindexed.md").write_text(
            "# Decision\n\n- Status: accepted\n", encoding="utf-8")
        codes = {item["code"] for item in check(self.root)["findings"]}
        self.assertIn("adr.unindexed", codes)

    def test_invalid_toml_returns_failure(self):
        self.registry.write_text("not toml = [", encoding="utf-8")
        self.assertEqual("fail", check(self.root)["status"])


if __name__ == "__main__":
    unittest.main()
