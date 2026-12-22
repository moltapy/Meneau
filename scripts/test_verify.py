"""Exercise workspace_common and verify documentation contracts without changing reviewed files."""
import hashlib
import json
import os
import subprocess
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import verify
import workspace_common as common


def replace_text(path, before, after):
    original = verify.read
    source = original(path)
    if before not in source:
        raise AssertionError(f"{path} fixture does not contain {before!r}")
    changed = source.replace(before, after)
    return patch.object(verify, "read", lambda p: changed if Path(p) == Path(path) else original(p))


class WorkspaceCommonTests(unittest.TestCase):
    def test_release_order_matches_crates(self):
        self.assertEqual(len(common.CRATES), 9)
        self.assertEqual(common.RELEASE_ORDER, common.CRATES)
        self.assertEqual(common.RELEASE_ORDER[0], "meneau-config")
        self.assertEqual(common.RELEASE_ORDER[-1], "meneau")

    def test_atomic_and_exclusive(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "nested/data.json"
            common.atomic(target, {"b": 2, "a": 1})
            self.assertIn('"a": 1', target.read_text(encoding="utf-8"))
            with common.exclusive(Path(directory) / "test.lock"):
                self.assertTrue((Path(directory) / "test.lock").is_file())

    def test_dependency_table_rejects_git_dependency(self):
        manifest = {"dependencies": {"foo": {"git": "https://example.invalid/foo.git"}}}
        with self.assertRaisesRegex(ValueError, "non-registry"):
            common.dependency_table(manifest, {})


def completed_rows():
    rows = verify.record(verify.MATRIX, "matrix")
    fp = verify.production_fingerprint()
    for i, row in enumerate(rows):
        row.update({k: "fixture" for k, v in row.items() if v is None})
        row.update(candidate_identity=fp, timestamp_utc="2026-12-22T00:00:00Z",
                   device_type="DiscreteGpu", adapter="physical GPU",
                   result={"DX12 readback": "VERIFIED-HARDWARE", "CPU": "VERIFIED-SOFTWARE",
                           "Cross check": "CI-CHECKED"}.get(row["check"], "PASS"),
                   evidence_digest=hashlib.sha256(str(i).encode()).hexdigest())
        if row["check"] == "Desktop session":
            row["architecture"] = "x64"
    return rows


def bundle(directory, rows, transform=None):
    manifest = {}
    for i, row in enumerate(rows):
        output = (f'DX12_READBACK {{"expected_pixel":[255,0,0,255],"actual_pixel":[255,0,0,255],"readback_passed":true}}\ntest result: ok. 1 passed; 0 failed; check {i} completed'
                  if row["check"] == "DX12 readback" else f"test result: ok. 1 passed; 0 failed; check {i} completed")
        data = dict(row, exit_code=0, output=output,
                    output_sha256=hashlib.sha256(output.encode()).hexdigest())
        del data["evidence_digest"]
        payload = transform(data) if transform else json.dumps(data).encode()
        name = f"evidence-{i}.json"
        (directory / name).write_bytes(payload)
        row["evidence_digest"] = hashlib.sha256(payload).hexdigest()
        manifest[f"{row['platform']}|{row['architecture']}|{row['check']}"] = name
    (directory / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")


def checked_release():
    sha = os.environ.get("GITHUB_SHA") or os.environ.get("CANDIDATE") or subprocess.check_output(
        ["git", "rev-parse", "HEAD"], text=True).strip()
    verify.release_documentation(expected_sha=sha, evidence_dir=Path(os.environ["MENEAU_EVIDENCE_DIR"]))


class DocumentationTests(unittest.TestCase):
    def test_checked_in_contracts(self):
        if verify.documentation_mode() == "release":
            checked_release()
        else:
            verify.documentation()
        paths = verify.markdown_paths()
        for path in (verify.SIGNOFF, verify.MATRIX, Path("docs/verification.md")):
            self.assertIn(path, paths)

    def test_workflow_release_inputs(self):
        ci = verify.read(".github/workflows/ci.yml")
        release = verify.read(".github/workflows/release.yml")
        package, publish = release.split("\n  publish:\n")
        for workflow in (ci, release):
            self.assertIn("vars.MENEAU_EVIDENCE_ARTIFACT_ID", workflow)
            self.assertIn("vars.MENEAU_EVIDENCE_SHA256", workflow)
        for job, sha in [(ci, "${{ github.sha }}"), (package, "$CANDIDATE"), (publish, "$CANDIDATE")]:
            with self.subTest(sha=sha):
                download = job.index('actions/artifacts/$EVIDENCE_ID/zip')
                digest = job.index('sha256sum --check -', download)
                extract = job.index('python3 -m zipfile -e', digest)
                export = job.index('MENEAU_EVIDENCE_DIR=$RUNNER_TEMP/evidence', extract)
                self.assertIn(f'--mode release --expected-sha "{sha}" --evidence-dir "$MENEAU_EVIDENCE_DIR"',
                              job[export:])

    def test_untracked_nested_guides(self):
        with patch.object(verify.subprocess, "check_output", return_value=b""):
            paths = verify.markdown_paths()
        self.assertIn(verify.SIGNOFF, paths)
        self.assertIn(verify.MATRIX, paths)

    def test_release_rejects_candidate_and_local_installation(self):
        with patch.object(verify, "record", return_value={"gates": {"F": "PENDING"}}):
            with self.assertRaisesRegex(ValueError, "A-G"):
                verify.release_documentation()
        local = '```toml\n[dependencies]\nmeneau = { path = "../local", version = "0.3.0" }\n```'
        with patch.object(verify, "read", return_value=local), self.assertRaisesRegex(ValueError, "crates.io"):
            verify.registry_dependencies("README.md", "meneau")
        with patch.object(verify, "read", return_value='```toml\n[dependencies]\nmeneau = "0.3.0"\n```'):
            verify.registry_dependencies("README.md", "meneau")

    def test_release_needs_unanimous_explicit_authority(self):
        gates = dict.fromkeys("ABCDEFG", "PASS")
        table = "\n".join(f"| {g} | PASS |" for g in gates)
        signed = dict(gates=gates, release_authorized=True, release_status="GO")
        verify.release_authority(table, signed)
        for change in ({"release_status": "NO-GO"}, {"release_authorized": 1},
                       {"release_authorized": False}, {"gates": gates | {"E": "DEFERRED"}},
                       {"gates": gates | {"F": "PENDING"}}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify.release_authority(table, signed | change)

    def test_approved_registry_documentation_can_pass(self):
        gates = dict.fromkeys("ABCDEFG", "PASS")
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
        fp = verify.production_fingerprint()
        signed = dict(gates=gates, release_authorized=True, release_status="GO",
                      production_fingerprint=fp, schema_version=1, version=verify.VERSION)
        rows = completed_rows()
        read = verify.read

        def block(label, data):
            return f"\n<!-- verification-{label} -->\n```json\n{json.dumps(data)}\n```"

        def fixture(path):
            if path == verify.SIGNOFF:
                return "\n".join(f"| {g} | PASS |" for g in gates) + block("signoff", signed)
            if path == verify.MATRIX:
                return block("matrix", rows)
            if str(path).endswith("Cargo.toml"):
                return read(path)
            name = Path(path).parent.name if str(path).startswith("crates") else "meneau"
            return f'```toml\n[dependencies]\n{name} = "0.3.0"\n```'

        with tempfile.TemporaryDirectory() as ev_dir:
            bundle(Path(ev_dir), rows)
            with patch.object(verify, "read", side_effect=fixture):
                self.assertEqual(verify.documentation_mode(), "release")
                with patch.dict(os.environ, GITHUB_SHA=sha, MENEAU_EVIDENCE_DIR=ev_dir):
                    checked_release()
                with patch.dict(os.environ, GITHUB_SHA="0" * 40, MENEAU_EVIDENCE_DIR=ev_dir):
                    with self.assertRaisesRegex(ValueError, "commit drift"):
                        checked_release()
        # Missing external expected_sha / CANDIDATE must be rejected in release mode.
        with patch.object(verify, "read", side_effect=fixture), \
             patch.object(verify, "record", side_effect=[signed, [{"result": "PASS"}]]), \
             patch.dict(verify.os.environ, {}, clear=True):
            with self.assertRaisesRegex(ValueError, "expected_sha"):
                verify.release_documentation()
        # Wrong production_fingerprint must be rejected.
        bad_fp = signed | {"production_fingerprint": "0" * 64}
        with patch.object(verify, "read", side_effect=fixture), \
             patch.object(verify, "record", side_effect=[bad_fp, [{"result": "PASS"}]]):
            with self.assertRaisesRegex(ValueError, "production_fingerprint"):
                verify.release_documentation(expected_sha=sha)

    def test_release_revision_is_locked_across_dispatches(self):
        sha = "a" * 40
        manifest = {f"{name}@{verify.VERSION}": sha for name in verify.CRATES}
        with patch.object(verify, "published_revision", return_value=sha) as published:
            verify.release_identity("meneau", manifest, sha)
            self.assertEqual(published.call_count, 8)
            published.return_value = "b" * 40
            with self.assertRaisesRegex(ValueError, "registry SHA"):
                verify.release_identity("meneau-core", manifest, sha)
        manifest["meneau@0.3.0"] = "b" * 40
        with self.assertRaisesRegex(ValueError, "nine-package"):
            verify.release_identity("meneau-config", manifest, sha)

    def test_no_release_promotion_in_candidate_mode(self):
        if verify.documentation_mode() == "release":
            with self.assertRaises(ValueError):
                verify.signoff()
            return
        for before, after in [
            ('"release_authorized": false', '"release_authorized": true'),
            ('"release_status": "NO-GO"', '"release_status": "GO"'),
            ('"production_fingerprint": null', '"production_fingerprint": "invented"'),
            ('"schema_version": 1', '"schema_version": 1, "status": "PASS"'),
            ('"F": "PENDING"', '"F": "INVALID"'),
        ]:
            with self.subTest(before=before), replace_text(verify.SIGNOFF, before, after):
                with self.assertRaises(ValueError):
                    verify.signoff()

    def test_stale_or_inconsistent_guides(self):
        if verify.documentation_mode() == "release":
            with replace_text("README.md", "0.3.0", "0.2.0"), self.assertRaises(ValueError):
                checked_release()
            return
        for path, before, after in [
            ("docs/architecture.md", "Application::run_view", "Application::run"),
            ("docs/migration-0.2.md", "Historical guide", "Current guide"),
            ("README.zh-CN.md", "FrameReport", "frames"),
            ("README.md", "EXPERIMENTAL", "SUPPORTED"),
            ("README.md", "Linux Wayland", "Linux desktop"),
            ("README.md", "`editing`, `testing`", "`editing`"),
            ("CITATION.cff", "version: 0.3.0", 'version: 0.3.0\ndate-released: "2026-12-22"'),
            ("crates/meneau-ui/README.md", "0.3.0", "0.2.0"),
            ("docs/RELEASING.md", "1. `meneau-config`", "1. `meneau-ui`"),
        ]:
            with self.subTest(path=path, before=before), replace_text(path, before, after):
                with self.assertRaises(ValueError):
                    verify.documentation()

    def test_macos_desktop_commands_cover_native_checks(self):
        rows = verify.record(verify.MATRIX, "matrix")
        mac = next(row for row in rows if row["platform"] == "macOS"
                   and row["check"] == "Desktop session")
        commands = [part.strip().split() for part in mac["command"].split("&&")]
        for package, example in [("meneau", "text_field"), ("meneau", "pane_shell"),
                                 ("meneau-window", "native_dialog"), ("meneau", "background_updates")]:
            with self.subTest(example=example):
                self.assertIn(["cargo", "run", "--locked", "--offline", "-p", package,
                               "--example", example], commands)
                self.assertTrue((Path("crates") / package / "examples" / f"{example}.rs").is_file())

    def test_duplicate_or_missing_matrix_fields(self):
        rows = verify.record(verify.MATRIX, "matrix")
        for bad in [rows[1:], rows + [rows[0]]]:
            with self.assertRaises(ValueError):
                verify.validate_matrix(bad)
        del rows[0]["driver"]
        with self.assertRaises(ValueError):
            verify.validate_matrix(rows)

    def test_desktop_requires_real_session(self):
        rows = completed_rows()
        for row in rows:
            if row["check"] != "Desktop session":
                continue
            row.update(result="CI-CHECKED")
            with self.assertRaisesRegex(ValueError, "invalid result"):
                verify.validate_matrix(rows, evidence_dir=None)
            row.update(result="VERIFIED-HARDWARE", adapter="Mesa")
            with self.assertRaisesRegex(ValueError, "physical desktop"):
                verify.validate_matrix(rows, evidence_dir=None)
            row.update(adapter="physical GPU")
        verify.validate_matrix(rows, evidence_dir=None)

    def test_completed_result_requires_current_production_identity(self):
        rows = completed_rows()
        cpu = next(r for r in rows if r["check"] == "CPU")
        valid_digest = "0123456789abcdef" * 4
        cpu.update({k: "fixture" for k, v in cpu.items() if v is None})
        cpu.update(result="VERIFIED-SOFTWARE", evidence_digest=valid_digest, candidate_identity="b" * 64,
                   timestamp_utc="2026-12-22T00:00:00Z")
        with self.assertRaisesRegex(ValueError, "candidate identities"):
            verify.validate_matrix(rows, evidence_dir=None)
        cpu["candidate_identity"] = verify.production_fingerprint()
        verify.validate_matrix(rows, evidence_dir=None)
        # Degenerate all-zero placeholder digest must be rejected.
        cpu["evidence_digest"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "placeholder evidence digest"):
            verify.validate_matrix(rows, evidence_dir=None)
        # Copying one digest across two distinct rows must be rejected.
        dx12 = next(r for r in rows if r["check"] == "DX12 readback")
        cpu["evidence_digest"] = dx12["evidence_digest"]
        with self.assertRaisesRegex(ValueError, "duplicate evidence digest"):
            verify.validate_matrix(rows, evidence_dir=None)
        # Release evidence bundle verification must fail without real files on disk and pass when backed by real files.
        with self.assertRaisesRegex(ValueError, "evidence-dir"):
            verify.validate_matrix(rows, evidence_dir=None, require_evidence_files=True)

    def test_tier2_linux_desktop_experimental_allowed_while_tier1_strict(self):
        rows = completed_rows()
        with tempfile.TemporaryDirectory() as ev_dir:
            directory = Path(ev_dir)
            bundle(directory, rows)
            for row in rows:
                if row["platform"] in {"Linux X11", "Linux Wayland"} and row["check"] == "Desktop session":
                    row.update(result="EXPERIMENTAL", evidence_digest=None, candidate_identity=None,
                               timestamp_utc=None, os_build=None, adapter=None, driver=None,
                               device_type=None, dpi=None, input_method=None, assistive_technology=None)
            verify.validate_matrix(rows, directory, require_evidence_files=True)
            mac = next(r for r in rows if r["platform"] == "macOS" and r["check"] == "Desktop session")
            mac.update(result="EXPERIMENTAL", evidence_digest=None)
            with self.assertRaisesRegex(ValueError, "unresolved release platform check"):
                verify.validate_matrix(rows, directory, require_evidence_files=True)

    def test_bundle_requires_matching_structured_output(self):
        rows = completed_rows()
        with tempfile.TemporaryDirectory() as ev_dir:
            directory = Path(ev_dir)
            bundle(directory, rows)
            verify.validate_matrix(rows, directory, True)
            (directory / "evidence-0.json").write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError, "artifact digest mismatch"):
                verify.validate_matrix(rows, directory, True)
            unrelated = iter(sorted(Path("scripts").glob("*.py")))
            bundle(directory, rows, lambda _: next(unrelated).read_bytes())
            with self.assertRaises(json.JSONDecodeError):
                verify.validate_matrix(rows, directory, True)
            for key in ("platform", "architecture", "check", "candidate_identity", "result",
                        "command", "output", "output_sha256", "exit_code"):
                bundle(directory, rows, lambda data: json.dumps(data | {key: "wrong"}).encode())
                with self.subTest(key=key), self.assertRaises(ValueError):
                    verify.validate_matrix(rows, directory, True)
            # Failing output with valid digest must be rejected.
            bundle(directory, rows, lambda data: json.dumps(
                data | {"output": "FAIL", "output_sha256": hashlib.sha256(b"FAIL").hexdigest()}
            ).encode())
            with self.assertRaisesRegex(ValueError, "failure"):
                verify.validate_matrix(rows, directory, True)
            # Future timestamp and virgl software adapter must be rejected.
            rows = completed_rows()
            rows[0]["timestamp_utc"] = "2099-01-01T00:00:00Z"
            with self.assertRaisesRegex(ValueError, "future timestamp"):
                verify.validate_matrix(rows, evidence_dir=None)
            rows = completed_rows()
            rows[0]["adapter"] = "virgl"
            with self.assertRaisesRegex(ValueError, "physical DX12"):
                verify.validate_matrix(rows, evidence_dir=None)
            # DX12 readback must reject suffix-key spoofing and non-zero failed tests,
            # while accepting standard Cargo "0 failed" summary lines.
            for bad_output, expected_err in [
                ('DX12_READBACK {"previous_readback_passed":true}\ntest result: ok. 1 passed; 0 failed;',
                 "readback_passed"),
                ('DX12_READBACK {"expected_pixel":[255,0,0,255],"actual_pixel":[0,0,0,0],"readback_passed":true}\ntest result: ok. 1 passed; 0 failed;',
                 "pixel mismatch"),
                ('DX12_READBACK {"expected_pixel":[255,0,0,255],"actual_pixel":[255,0,0,255],"readback_passed":true}\ntest result: ok. 0 passed; 0 failed;',
                 "passing Cargo test summary"),
                ('DX12_READBACK {"expected_pixel":[255,0,0,255],"actual_pixel":[255,0,0,255],"readback_passed":true}',
                 "passing Cargo test summary"),
                ('DX12_READBACK {"readback_passed":false}\ntest result: ok. 1 passed; 0 failed;',
                 "indicates failure"),
                ('DX12_READBACK {"readback_passed":true}\ntest result: FAILED. 0 passed; 1 failed;',
                 "indicates failure"),
                ('no json marker here\ntest result: ok. 1 passed; 0 failed;',
                 "DX12_READBACK"),
            ]:
                rows = completed_rows()
                with self.subTest(bad_output=bad_output):
                    bundle(
                        directory,
                        rows,
                        transform=lambda d, out=bad_output: json.dumps(
                            d | {"output": out, "output_sha256": hashlib.sha256(out.encode()).hexdigest()}
                            if d["check"] == "DX12 readback" else d
                        ).encode(),
                    )
                    with self.assertRaisesRegex(ValueError, expected_err):
                        verify.validate_matrix(rows, directory, True)

    def test_reject_missing_evidence_and_non_physical_adapter(self):
        rows = verify.record(verify.MATRIX, "matrix")
        row = next(r for r in rows if r["check"] == "DX12 readback")
        valid_digest = "0123456789abcdef" * 4
        row.update(result="VERIFIED-HARDWARE", evidence_digest=None)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            verify.validate_matrix(rows)
        row.update({k: "fixture" for k, v in row.items() if v is None})
        row.update(device_type="DiscreteGpu", timestamp_utc="2026-12-22T00:00:00Z",
                   adapter="WARP", evidence_digest=valid_digest, candidate_identity="b" * 64)
        with self.assertRaisesRegex(ValueError, "physical DX12"):
            verify.validate_matrix(rows)
        row.update(adapter="fixture", device_type="Cpu")
        with self.assertRaisesRegex(ValueError, "physical DX12"):
            verify.validate_matrix(rows)

    def test_verify_crate_packages_validates_archives(self):
        import io
        import tarfile

        sha = "1234567890abcdef" * 2 + "12345678"
        with tempfile.TemporaryDirectory() as directory:
            pkg_dir = Path(directory)
            for name in verify.RELEASE_ORDER:
                key = f"{name}-{verify.VERSION}"
                with tarfile.open(pkg_dir / f"{key}.crate", "w:gz") as tar:
                    files = {
                        f"{key}/Cargo.toml": f'[package]\nname = "{name}"\nversion = "{verify.VERSION}"\n',
                        f"{key}/src/lib.rs": "// lib\n",
                        f"{key}/README.md": "# readme\n",
                        f"{key}/LICENSE-MIT": "MIT\n",
                        f"{key}/LICENSE-APACHE": "Apache\n",
                        f"{key}/.cargo_vcs_info.json": json.dumps({"git": {"sha1": sha, "dirty": False}}),
                    }
                    for member, content in files.items():
                        raw = content.encode("utf-8")
                        info = tarfile.TarInfo(member)
                        info.size = len(raw)
                        tar.addfile(info, io.BytesIO(raw))
            with patch("builtins.print"):
                verify.verify_crate_packages(pkg_dir, expected_sha=sha)
            for bad_sha, duplicate in [("0" * 40, None), ("abc" * 13 + "a", None),
                                       (sha, ".cargo_vcs_info.json"), (sha, "Cargo.toml")]:
                files[f"{key}/.cargo_vcs_info.json"] = json.dumps({"git": {"sha1": bad_sha}})
                entries = list(files.items())
                if duplicate:
                    entries.append((f"{key}/{duplicate}", files[f"{key}/{duplicate}"]))
                path = pkg_dir / f"{key}.crate"
                with tarfile.open(path, "w:gz") as tar:
                    for member, content in entries:
                        info = tarfile.TarInfo(member)
                        info.size = len(content.encode())
                        tar.addfile(info, io.BytesIO(content.encode()))
                error = "duplicate" if duplicate else "git.sha1"
                with self.assertRaisesRegex(ValueError, error):
                    verify.verify_crate_packages(pkg_dir, crates=[name])
                with patch.object(verify, "urlopen", return_value=io.BytesIO(path.read_bytes())):
                    with self.assertRaisesRegex(ValueError, error):
                        verify.published_revision(name)
            # Dirty package must fail.
            key = f"meneau-{verify.VERSION}"
            with tarfile.open(pkg_dir / f"{key}.crate", "w:gz") as tar:
                for member, content in {
                    f"{key}/Cargo.toml": f'[package]\nname = "meneau"\nversion = "{verify.VERSION}"\n',
                    f"{key}/src/lib.rs": "// lib\n",
                    f"{key}/README.md": "# readme\n",
                    f"{key}/LICENSE-MIT": "MIT\n",
                    f"{key}/LICENSE-APACHE": "Apache\n",
                    f"{key}/.cargo_vcs_info.json": json.dumps({"git": {"sha1": sha, "dirty": True}}),
                }.items():
                    raw = content.encode("utf-8")
                    info = tarfile.TarInfo(member)
                    info.size = len(raw)
                    tar.addfile(info, io.BytesIO(raw))
            with self.assertRaisesRegex(ValueError, "dirty"):
                verify.verify_crate_packages(pkg_dir, expected_sha=sha)
            # Symlink member and empty src/lib.rs must fail.
            with tarfile.open(pkg_dir / f"{key}.crate", "w:gz") as tar:
                for member, content in {
                    f"{key}/Cargo.toml": f'[package]\nname = "meneau"\nversion = "{verify.VERSION}"\n',
                    f"{key}/src/lib.rs": "// lib\n",
                    f"{key}/README.md": "# readme\n",
                    f"{key}/LICENSE-MIT": "MIT\n",
                    f"{key}/LICENSE-APACHE": "Apache\n",
                    f"{key}/.cargo_vcs_info.json": json.dumps({"git": {"sha1": sha, "dirty": False}}),
                }.items():
                    raw = content.encode("utf-8")
                    info = tarfile.TarInfo(member)
                    info.size = len(raw)
                    tar.addfile(info, io.BytesIO(raw))
                link = tarfile.TarInfo(f"{key}/link")
                link.type = tarfile.SYMTYPE
                link.linkname = "README.md"
                tar.addfile(link)
            with self.assertRaisesRegex(ValueError, "disallowed package member"):
                verify.verify_crate_packages(pkg_dir, crates=["meneau"])
            # Empty {} .cargo_vcs_info.json must fail even without explicit expected_sha.
            with tarfile.open(pkg_dir / f"{key}.crate", "w:gz") as tar:
                for member, content in {
                    f"{key}/Cargo.toml": f'[package]\nname = "meneau"\nversion = "{verify.VERSION}"\n',
                    f"{key}/src/lib.rs": "// lib\n",
                    f"{key}/README.md": "# readme\n",
                    f"{key}/LICENSE-MIT": "MIT\n",
                    f"{key}/LICENSE-APACHE": "Apache\n",
                    f"{key}/.cargo_vcs_info.json": "{}",
                }.items():
                    raw = content.encode("utf-8")
                    info = tarfile.TarInfo(member)
                    info.size = len(raw)
                    tar.addfile(info, io.BytesIO(raw))
            with self.assertRaisesRegex(ValueError, "git.sha1"):
                verify.verify_crate_packages(pkg_dir)


if __name__ == "__main__":
    unittest.main()
