"""Unit and fresh-resolution tests for scripts/msrv_consumer.py."""
from pathlib import Path
import subprocess
import tempfile
import tomllib
import unittest

import msrv_consumer as msrv


def has_rust_189() -> bool:
    try:
        out = subprocess.check_output(["rustc", "+1.89", "-vV"], text=True, stderr=subprocess.DEVNULL)
        return "release: 1.89." in out
    except (OSError, subprocess.CalledProcessError):
        return False


class MsrvConsumerUnitTests(unittest.TestCase):
    def test_parse_semver_and_resolve_toolchain(self):
        self.assertEqual(msrv.parse_semver_tuple("1.89"), (1, 89, 0))
        self.assertEqual(msrv.parse_semver_tuple("1.89.0"), (1, 89, 0))
        self.assertEqual(msrv.parse_semver_tuple("5.4.1-alpha.1"), (5, 4, 1))
        with self.assertRaises(ValueError):
            msrv.parse_semver_tuple("not-a-version")
        self.assertEqual(msrv.resolve_toolchain(None, {}), "1.89")
        self.assertEqual(msrv.resolve_toolchain(None, {"RUSTUP_TOOLCHAIN": "1.89.0-x86_64-unknown-linux-gnu"}),
                         "1.89.0-x86_64-unknown-linux-gnu")
        self.assertEqual(msrv.resolve_toolchain("+1.89.0", {"RUSTUP_TOOLCHAIN": "stable"}), "1.89.0")

    def test_forbidden_flags_and_clean_env(self):
        for flag in ("--locked", "--offline", "--frozen", "--ignore-rust-version", "--ignore-rust-version=yes"):
            with self.subTest(flag=flag), self.assertRaisesRegex(ValueError, "forbidden flag"):
                msrv.tool_cmd("cargo", "1.89", "check", flag)
        cmd = msrv.tool_cmd("cargo", "1.89", "check", "--manifest-path", "/tmp/Cargo.toml")
        self.assertEqual(cmd[:3], ["cargo", "+1.89", "check"])

        with tempfile.TemporaryDirectory(prefix="meneau-msrv-env-") as tmp:
            env = msrv.clean_cargo_env(
                Path(tmp) / "target",
                "1.89.0",
                base_env={"CARGO": "/custom/cargo", "RUSTC": "/custom/rustc", "PATH": "/usr/bin"},
            )
            self.assertNotIn("CARGO", env)
            self.assertNotIn("RUSTC", env)
            self.assertEqual(env["RUSTUP_TOOLCHAIN"], "1.89.0")
            self.assertEqual(env["CARGO_TARGET_DIR"], str((Path(tmp) / "target").resolve()))

    def test_ensure_outside_workspace_rejects_inside_or_contaminated_ancestors(self):
        for inside in (msrv.ROOT, msrv.ROOT / "target/msrv-consumer"):
            with self.subTest(inside=inside), self.assertRaisesRegex(ValueError, "outside workspace"):
                msrv.ensure_outside_workspace(inside)

        with tempfile.TemporaryDirectory(prefix="meneau-msrv-ancestor-") as tmp:
            parent = Path(tmp)
            child = parent / "nested/consumer"
            child.mkdir(parents=True)
            self.assertEqual(msrv.ensure_outside_workspace(child), child.resolve())
            (parent / "Cargo.lock").write_text("# lock\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Cargo.lock"):
                msrv.ensure_outside_workspace(child)
            (parent / "Cargo.lock").unlink()
            (parent / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Cargo.toml"):
                msrv.ensure_outside_workspace(child)

    def test_prepare_consumer_creates_unlocked_manifests_for_2024_and_2021(self):
        with tempfile.TemporaryDirectory(prefix="meneau-msrv-prep-") as tmp:
            base = Path(tmp)
            ed2024 = msrv.prepare_consumer(base, msrv.PROFILE_BY_SLUG["ed2024-default"])
            ed2021 = msrv.prepare_consumer(base, msrv.PROFILE_BY_SLUG["ed2021-resolver2"])
            self.assertFalse((ed2024 / "Cargo.lock").exists())
            self.assertFalse((ed2021 / "Cargo.lock").exists())
            self.assertFalse((ed2024 / ".cargo").exists())

            m2024 = tomllib.loads((ed2024 / "Cargo.toml").read_text(encoding="utf-8"))
            self.assertEqual(m2024["package"]["edition"], "2024")
            self.assertEqual(m2024["package"]["rust-version"], "1.89")
            self.assertEqual(m2024["workspace"]["resolver"], "3")
            self.assertTrue(Path(m2024["dependencies"]["meneau"]["path"]).is_dir())

            m2021 = tomllib.loads((ed2021 / "Cargo.toml").read_text(encoding="utf-8"))
            self.assertEqual(m2021["package"]["edition"], "2021")
            self.assertNotIn("rust-version", m2021["package"])
            self.assertEqual(m2021["workspace"]["resolver"], "2")

    def test_validate_resolved_metadata_and_tree_enforces_ceilings(self):
        def make_graph(of_version="5.4.0", dep_msrv="1.89", dev_only_future=False):
            packages = [
                {"id": "root", "name": "meneau-msrv-consumer-ed2024-default", "version": "0.0.0", "rust_version": "1.89"},
                {"id": "meneau", "name": "meneau", "version": "0.3.1", "rust_version": "1.89"},
                {"id": "dep", "name": "some-dep", "version": "1.0.0", "rust_version": dep_msrv},
            ]
            deps = [
                {"pkg": "meneau", "dep_kinds": [{"kind": None}]},
                {"pkg": "dep", "dep_kinds": [{"kind": None}]},
            ]
            nodes = [
                {"id": "root", "deps": [{"pkg": "meneau", "dep_kinds": [{"kind": None}]}]},
                {"id": "meneau", "deps": deps},
                {"id": "dep", "deps": []},
            ]
            if of_version is not None:
                packages.append({"id": "of", "name": "ordered-float", "version": of_version, "rust_version": "1.60"})
                deps.append({"pkg": "of", "dep_kinds": [{"kind": None}]})
                nodes.append({"id": "of", "deps": []})
            if dev_only_future:
                packages.append({"id": "devfuture", "name": "dev-only", "version": "1.0.0", "rust_version": "1.95"})
                deps.append({"pkg": "devfuture", "dep_kinds": [{"kind": "dev"}]})
                nodes.append({"id": "devfuture", "deps": []})
            return {"packages": packages, "resolve": {"nodes": nodes}}

        summary = msrv.validate_resolved_metadata(
            make_graph(of_version="5.4.1", dep_msrv="1.89.0", dev_only_future=True),
            "meneau-msrv-consumer-ed2024-default",
            expect_ordered_float=True,
        )
        self.assertEqual(summary["ordered_float"], ["5.4.1"])
        self.assertEqual(summary["packages"], 4)

        with self.assertRaisesRegex(ValueError, "5.5.0"):
            msrv.validate_resolved_metadata(
                make_graph(of_version="5.5.0"),
                "meneau-msrv-consumer-ed2024-default",
                expect_ordered_float=True,
            )
        with self.assertRaisesRegex(ValueError, "rust-version 1.90"):
            msrv.validate_resolved_metadata(
                make_graph(of_version="5.4.0", dep_msrv="1.90"),
                "meneau-msrv-consumer-ed2024-default",
                expect_ordered_float=True,
            )
        with self.assertRaisesRegex(ValueError, "expected ordered-float"):
            msrv.validate_resolved_metadata(
                make_graph(of_version=None),
                "meneau-msrv-consumer-ed2024-default",
                expect_ordered_float=True,
            )

        gpu_profile = msrv.PROFILE_BY_SLUG["ed2024-default"]
        self.assertEqual(msrv.validate_tree_output("meneau v0.3.1\nordered-float v5.4.0\n", gpu_profile), ["5.4.0"])
        with self.assertRaisesRegex(ValueError, "5.5.0"):
            msrv.validate_tree_output("meneau v0.3.1\nordered-float v5.5.0\n", gpu_profile)

    @unittest.skipUnless(has_rust_189(), "Rust 1.89 toolchain not installed")
    def test_live_fresh_resolution_edition2024_and_edition2021_under_rust_189(self):
        results = msrv.run_consumer_suite(
            toolchain="1.89",
            metadata_only=True,
            profiles=[
                msrv.PROFILE_BY_SLUG["ed2024-default"],
                msrv.PROFILE_BY_SLUG["ed2021-resolver2"],
            ],
        )
        self.assertEqual(len(results), 2)
        for item in results:
            self.assertTrue(item["rustc"].startswith("1.89."))
            self.assertEqual(len(item["ordered_float"]), 1)
            self.assertLess(msrv.parse_semver_tuple(item["ordered_float"][0]), (5, 5, 0))


if __name__ == "__main__":
    unittest.main()
