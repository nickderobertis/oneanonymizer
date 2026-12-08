"""The generator's own contract: reproducible exports whose seeds sit where they are recorded."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SMALL = [f"{t}/300" for t in ["code", "yaml_fixture", "fhir", "hl7", "ccda", "x12", "csv", "lab", "notes"]]
EXPORTS = [*SMALL, "mixed/1500", "fixtures"]


def generate(out: Path, exports: list[str]) -> subprocess.CompletedProcess:
    command = [sys.executable, "-I", str(HERE / "generate_hc.py"), "--out", str(out)]
    for export in exports:
        command += ["--export", export]
    return subprocess.run(command, capture_output=True, text=True, check=False)


def tree(root: Path) -> dict[str, str]:
    return {str(p.relative_to(root)): p.read_text(encoding="utf-8") for p in sorted(root.rglob("*")) if p.is_file()}


class GeneratedExports(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.temp = tempfile.TemporaryDirectory()
        cls.out = Path(cls.temp.name) / "all"
        result = generate(cls.out, EXPORTS)
        assert result.returncode == 0, result.stderr

    @classmethod
    def tearDownClass(cls) -> None:
        cls.temp.cleanup()

    def test_an_export_is_the_same_alone_as_among_the_others(self) -> None:
        alone = Path(self.temp.name) / "alone"
        self.assertEqual(generate(alone, ["mixed/1500", "hl7/300"]).returncode, 0)
        everything = tree(self.out)
        for path, text in tree(alone).items():
            self.assertEqual(text, everything[path], path)

    def test_every_seed_sits_at_its_recorded_offsets_and_only_in_the_seeded_variant(self) -> None:
        for name in [*SMALL, "mixed/1500"]:
            export = self.out / name
            seeds = json.loads((export / "export.json").read_text())["seeds"]
            self.assertTrue(seeds, name)
            for seed in seeds:
                text = (export / "seeded" / seed["path"]).read_text(encoding="utf-8")
                written = [text[span["start"]:span["end"]] for span in seed["spans"]]
                self.assertTrue(all(part and part in seed["text"] for part in written), (name, seed, written))
            clean, seeded = tree(export / "clean"), tree(export / "seeded")
            self.assertEqual(sorted(clean), sorted(seeded), name)
            self.assertNotEqual(clean, seeded, name)

    def test_the_realistic_export_is_the_workload_the_scan_budget_states(self) -> None:
        export = self.out / "mixed" / "1500"
        facts = json.loads((export / "export.json").read_text())
        self.assertEqual(facts["clean"], {
            "files": 25, "lines": 1200, "characters": 70272,
            "files_by_type": {"code": 8, "yaml_fixture": 4, "fhir": 6, "hl7": 2, "x12": 1, "csv": 1, "lab": 1, "notes": 2}})
        self.assertEqual(sum(len(text) for text in tree(export / "clean").values()), 70272)
        known = (export / "known-values.txt").read_text().splitlines()
        self.assertEqual(len(known), 40)
        self.assertEqual(len(set(known)), 40)
        reformatted = [seed for seed in facts["seeds"] if "known" in seed]
        self.assertEqual(sorted(seed["known"] for seed in reformatted), sorted(known))
        seeded = "\n".join(tree(export / "seeded").values())
        for seed in reformatted:
            self.assertNotEqual(seed["text"], seed["known"])
            self.assertIn(seed["text"], seeded)

    def test_fixtures_hold_every_fake_and_no_real_value_of_their_replacement_map(self) -> None:
        fixtures = self.out / "fixtures"
        replacement = json.loads((fixtures / "replacement-map.json").read_text())
        content = "\n".join(tree(fixtures / "files").values())
        self.assertTrue(replacement)
        for real, fake in replacement.items():
            self.assertIn(fake, content)
            self.assertNotIn(real.lower(), content.lower())
            self.assertNotIn(real, replacement.values())

    def test_an_unknown_export_is_refused_by_name(self) -> None:
        result = generate(Path(self.temp.name) / "none", ["mixed/9000"])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unknown export ['mixed/9000']", result.stderr)


if __name__ == "__main__":
    unittest.main()
