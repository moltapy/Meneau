"""Regression checks for the public API policy, independent of nightly and a display."""

import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import api_compat as api


class Compatibility(unittest.TestCase):
    def test_tiers_are_disjoint_and_new_entries_start_advanced(self):
        self.assertEqual(api.level("widgets::Text"), "stable")
        self.assertEqual(api.level("kernel::Kernel"), "advanced")
        self.assertEqual(api.level("desktop::ipc::Client"), "experimental")
        self.assertEqual(api.level("future::Widget"), "advanced")
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            api.levels({"stable": {"ui": ["Text"]}, "experimental": {"ui": ["Text"]}})

    def test_public_manifest_covers_every_workspace_package(self):
        baseline = json.loads((api.API / "features.json").read_text(encoding="utf-8"))
        self.assertEqual(api.workspace(api.ROOT), baseline)
        self.assertEqual(set(baseline), {p.stem for p in (api.API / "surface").glob("*.txt")})
        for path in (api.API / "surface").glob("*.txt"):
            lines = path.read_text(encoding="utf-8").splitlines()
            self.assertEqual(sorted(set(lines)), lines)
            self.assertIn("pub mod " + path.stem.replace("-", "_"), lines)

    def test_crate_and_feature_removals_cannot_be_hidden_by_a_snapshot(self):
        old = {"app": {"default": [], "window": []}}
        with self.assertRaisesRegex(ValueError, "Removed crates"):
            api.compare_packages(old, {})
        with self.assertRaisesRegex(ValueError, "removed features"):
            api.compare_packages(old, {"app": {"default": []}})
        api.compare_packages(old, {"app": {**old["app"], "extra": []}})

    def test_deprecation_and_enum_rules(self):
        item = dict(crate_id=0, visibility="public", name="Kind", inner={"enum": {}},
                    attrs=[], deprecation=None)
        data = {"index": {"1": item}}
        with self.assertRaisesRegex(ValueError, "non_exhaustive"):
            api.audit_items("demo", data)
        item["attrs"] = ["non_exhaustive"]
        for dep in ({"note": "Use NewKind"}, {"since": "0.4.1", "note": "  "}):
            item["deprecation"] = dep
            with self.assertRaisesRegex(ValueError, "migration note"):
                api.audit_items("demo", data)
        item["deprecation"] = {"since": "0.4.1", "note": "Use NewKind"}
        api.audit_items("demo", data)

    def test_check_never_rewrites_a_failing_baseline(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "app.txt"
            api.record_or_check(path, "pub fn text()\n", True)
            with contextlib.redirect_stderr(io.StringIO()) as report:
                with self.assertRaisesRegex(ValueError, "changed"):
                    api.record_or_check(path, "pub fn label()\n", False)
            self.assertIn("-pub fn text()", report.getvalue())
            self.assertEqual(path.read_text(encoding="utf-8"), "pub fn text()\n")

    def test_ci_cannot_record_new_snapshots(self):
        with patch.object(api.os, "environ", {"CI": "true"}), \
                patch("sys.argv", ["api_compat", "surface", "--record"]), \
                contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as e:
            api.main()
        self.assertEqual(e.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
