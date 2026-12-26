"""Exercise workspace_common, public/workspace version governance, and verify contracts."""
from contextlib import contextmanager
import hashlib
import json
import os
import subprocess
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import docs_guard
import verify
import workspace_common as common


def replace_text(path, before, after):
    original = verify.read
    source = original(path)
    if before not in source:
        raise AssertionError(f"{path} fixture does not contain {before!r}")
    changed = source.replace(before, after)
    return patch.object(verify, "read", lambda p: changed if Path(p) == Path(path) else original(p))


@contextmanager
def with_development_changelog_if_pending():
    """Allow unit tests to pass both before and after Wave 3 adds ## [0.3.1] - Unreleased."""
    original = verify.read
    changelog = original("CHANGELOG.md")
    header = f"## [{verify.WORKSPACE_VERSION}] - Unreleased"
    if header in changelog:
        yield
        return
    marker = f"## [{verify.PUBLIC_VERSION}]"
    patched = changelog.replace(marker, f"{header}\n\n- Active development.\n\n{marker}", 1)
    with patch.object(verify, "read", lambda p: patched if Path(p) == Path("CHANGELOG.md") else original(p)):
        yield


class WorkspaceCommonTests(unittest.TestCase):
    def test_release_order_matches_crates(self):
        self.assertEqual(len(common.CRATES), 14)
        self.assertEqual(common.RELEASE_ORDER, common.CRATES)
        self.assertEqual(common.RELEASE_ORDER[0], "meneau-config")
        self.assertEqual(common.RELEASE_ORDER[-1], "meneau")

    def test_workspace_and_public_versions_are_decoupled(self):
        ws_ver = common.workspace_version()
        self.assertRegex(ws_ver, r"^\d+\.\d+\.\d+$")
        pub = common.public_release()
        common.validate_public_release(pub)
        self.assertEqual(common.public_version(), pub["version"])
        self.assertEqual(pub["tag"], f"v{pub['version']}")
        self.assertEqual(pub["rust_version"], "1.92")
        if pub["commit"] == "HEAD":
            self.assertEqual(pub["version"], ws_ver)
        else:
            tag_commit = subprocess.check_output(["git", "rev-parse", f"{pub['tag']}^{{commit}}"], text=True).strip()
            self.assertEqual(tag_commit, pub["commit"])
        with patch.object(common, "public_release", return_value=pub | {"version": "0.3.0", "tag": "v0.3.0"}):
            self.assertEqual(common.public_version(), "0.3.0")

    def test_validate_public_release_rejects_malformed_records(self):
        valid = common.public_release()
        for bad in [
            valid | {"schema_version": True},
            valid | {"schema_version": 2},
            valid | {"version": "0.3"},
            valid | {"tag": "0.3.0"},
            valid | {"commit": "0" * 40},
            valid | {"commit": "abc123"},
            valid | {"rust_version": ""},
            valid | {"date_released": "2026/12/23"},
        ]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                common.validate_public_release(bad)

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
        self.assertRegex(verify.WORKSPACE_VERSION, r"^\d+\.\d+\.\d+$")
        self.assertRegex(verify.PUBLIC_VERSION, r"^\d+\.\d+\.\d+$")
        self.assertEqual(verify.SIGNOFF, Path(f"docs/verification/{verify.WORKSPACE_VERSION}-gate-signoff.md"))
        self.assertEqual(verify.MATRIX, Path(f"docs/verification/{verify.WORKSPACE_VERSION}-matrix.md"))
        mode = verify.documentation_mode()
        self.assertIn(mode, ("development", "release"))

        # Historical 0.3.0 release records must remain immutable and untouched.
        hist_signoff = verify.record(Path("docs/verification/0.3.0-gate-signoff.md"), "signoff")
        self.assertEqual(hist_signoff["version"], "0.3.0")
        self.assertIs(hist_signoff["release_authorized"], True)
        self.assertEqual(hist_signoff["release_status"], "GO")
        hist_rows = verify.record(Path("docs/verification/0.3.0-matrix.md"), "matrix")
        self.assertEqual(len(hist_rows), 14)

        rows = verify.record(verify.MATRIX, "matrix")
        self.assertEqual(len(rows), 14)
        if mode == "development":
            hist_digests = {r["evidence_digest"] for r in hist_rows if r["evidence_digest"]}
            hist_identities = {r["candidate_identity"] for r in hist_rows if r["candidate_identity"]}
            for row in rows:
                self.assertNotIn(row["evidence_digest"], hist_digests)
                self.assertNotIn(row["candidate_identity"], hist_identities)
            with with_development_changelog_if_pending():
                verify.documentation()
        else:
            signoff = verify.record(verify.SIGNOFF, "signoff")
            self.assertEqual(signoff["version"], verify.WORKSPACE_VERSION)
            self.assertIs(signoff["release_authorized"], True)
            self.assertEqual(signoff["release_status"], "GO")
            self.assertEqual(verify.PUBLIC_VERSION, verify.WORKSPACE_VERSION)
            self.assertTrue(all(
                (r["result"] == "EXPERIMENTAL" and r["platform"] in verify.TIER2_EXPERIMENTAL_PLATFORMS)
                or (r["evidence_digest"] and r["candidate_identity"])
                for r in rows
            ))

        verify.action_pins()
        verify.references()
        paths = verify.markdown_paths()
        for path in (verify.SIGNOFF, verify.MATRIX,
                     Path("docs/verification/0.3.0-gate-signoff.md"),
                     Path("docs/verification/0.3.0-matrix.md"),
                     Path("docs/verification.md")):
            self.assertIn(path, paths)

    def test_resolve_mode_and_fail_closed_documentation_mode(self):
        expected_auto_mode = verify.documentation_mode()
        self.assertEqual(verify.resolve_mode(None), expected_auto_mode)
        self.assertEqual(verify.resolve_mode("candidate"), "development")
        self.assertEqual(verify.resolve_mode("development"), "development")
        self.assertEqual(verify.resolve_mode("release"), "release")
        with patch.object(verify, "record", return_value={
            "version": verify.WORKSPACE_VERSION,
            "release_authorized": False,
            "release_status": "NO-GO",
        }):
            self.assertEqual(verify.documentation_mode(), "development")
            self.assertEqual(verify.resolve_mode(None), "development")
        with patch.object(verify, "record", return_value={
            "version": verify.WORKSPACE_VERSION,
            "release_authorized": True,
            "release_status": "GO",
        }):
            self.assertEqual(verify.documentation_mode(), "release")
            self.assertEqual(verify.resolve_mode(None), "release")
        for bad in [
            {"version": "0.0.0", "release_authorized": False, "release_status": "NO-GO"},
            {"version": verify.WORKSPACE_VERSION, "release_authorized": 1, "release_status": "GO"},
            {"version": verify.WORKSPACE_VERSION, "release_authorized": None, "release_status": "NO-GO"},
            {"version": verify.WORKSPACE_VERSION, "release_authorized": False, "release_status": "GO"},
            {"version": verify.WORKSPACE_VERSION, "release_authorized": True, "release_status": "NO-GO"},
        ]:
            with self.subTest(bad=bad), patch.object(verify, "record", return_value=bad):
                with self.assertRaises(ValueError):
                    verify.documentation_mode()

    def _dev_signoff_markdown(self) -> str:
        gates = {g: "PENDING" for g in "ABCDEFG"}
        table = "\n".join(f"| {g} | PENDING | `python scripts/verify.py` | Development gate {g}. |" for g in "ABCDEFG")
        payload = json.dumps({
            "schema_version": 1,
            "version": verify.WORKSPACE_VERSION,
            "production_fingerprint": None,
            "release_status": "NO-GO",
            "release_authorized": False,
            "gates": gates,
        }, indent=2)
        return (
            f"# {verify.WORKSPACE_VERSION} development gate register\n\n"
            f"Workspace development record (`NO-GO`) for Meneau `{verify.WORKSPACE_VERSION}`.\n\n"
            f"<!-- verification-signoff -->\n```json\n{payload}\n```\n\n"
            "| Gate | State | Command | Scope |\n| --- | --- | --- | --- |\n"
            f"{table}\n"
        )

    def _dev_matrix_markdown(self) -> str:
        dev_rows = [
            dict(row, os_build=None, adapter=None, driver=None, device_type=None,
                 dpi=None, input_method=None, assistive_technology=None,
                 candidate_identity=None, timestamp_utc=None, evidence_digest=None,
                 result="EXPERIMENTAL" if row["platform"] in verify.TIER2_EXPERIMENTAL_PLATFORMS
                 else ("PENDING-CI" if row["check"] == "Cross check" else "PENDING-HARDWARE"))
            for row in verify.record(Path("docs/verification/0.3.0-matrix.md"), "matrix")
        ]
        payload = json.dumps(dev_rows, indent=2)
        return (
            f"# {verify.WORKSPACE_VERSION} development platform matrix\n\n"
            f"Workspace development record (`NO-GO`) for `{verify.WORKSPACE_VERSION}`. "
            "Windows x64, macOS, Windows ARM64, and Linux ARM64 checks are pending while "
            "Linux X11 and Linux Wayland remain EXPERIMENTAL.\n\n"
            f"<!-- verification-matrix -->\n```json\n{payload}\n```\n"
        )

    def test_changelog_development_and_release_contracts(self):
        pub = common.public_release()
        pub_ver = pub["version"]
        pub_date = pub["date_released"]
        dev_signoff = self._dev_signoff_markdown()
        dev_matrix = self._dev_matrix_markdown()
        base = f"## [{pub_ver}] - {pub_date}\n\n- Published {pub_ver} release.\n\n## [0.2.0] - 2026-12-20\n"
        original = verify.read

        def mock_dev_read(changelog_text):
            def _reader(p):
                path = Path(p)
                if path == Path("CHANGELOG.md"):
                    return changelog_text
                if path == verify.SIGNOFF:
                    return dev_signoff
                if path == verify.MATRIX:
                    return dev_matrix
                return original(p)
            return _reader

        with patch.object(verify, "read", mock_dev_read(base)):
            with self.assertRaisesRegex(ValueError, "Unreleased"):
                verify.verify_development_records(pub)
        valid_dev = f"## [{verify.WORKSPACE_VERSION}] - Unreleased\n\n- Added development work.\n\n" + base
        with patch.object(verify, "read", mock_dev_read(valid_dev)):
            data, rows = verify.verify_development_records(pub)
            self.assertEqual(data["release_status"], "NO-GO")
            self.assertEqual(len(rows), 14)

    def test_public_portal_isolation_during_development(self):
        pub = common.public_release()
        pub_ver = pub["version"]
        pub_date = pub["date_released"]
        unreleased_ver = "9.9.9" if verify.WORKSPACE_VERSION == pub_ver else verify.WORKSPACE_VERSION
        with patch.object(verify, "WORKSPACE_VERSION", unreleased_ver):
            for path, before, after in [
                ("README.md", f'meneau = "{pub_ver}"', 'meneau = { path = "../Meneau/crates/meneau" }'),
                ("README.md", f'meneau = "{pub_ver}"', f'meneau = "{unreleased_ver}"'),
                ("README.md", f"`v{pub_ver}`", f"`v{pub_ver}` NO-GO"),
                ("README.zh-CN.md", f"`v{pub_ver}`", f"`v{pub_ver}` 未发布候选版"),
                ("docs/getting-started.md", f'meneau = "{pub_ver}"', 'meneau = { path = "../Meneau/crates/meneau" }'),
                ("CITATION.cff", f'date-released: "{pub_date}"\n', ""),
                ("CITATION.cff", f"version: {pub_ver}", f"version: {unreleased_ver}"),
                ("docs/portal/en.guide", f'meneau = "{pub_ver}"', f'meneau = "{unreleased_ver}"'),
                ("docs/portal/en.guide", f"v{pub_ver}", f"v{pub_ver} NO-GO"),
                ("docs/portal/programs/Cargo.toml", f'version = "{pub_ver}"', 'path = "../Meneau/crates/meneau"'),
            ]:
                with self.subTest(path=path, after=after), replace_text(path, before, after):
                    with self.assertRaises(ValueError):
                        verify.verify_public_portal()

    def test_released_readme_cannot_refer_to_candidate(self):
        source = verify.public_crate_file("meneau", "README.md")
        with patch.object(verify, "public_crate_file", return_value=source.replace(verify.PUBLIC_VERSION, "9.9.9")):
            with self.assertRaisesRegex(ValueError, "stale README"):
                verify.verify_public_portal()

    def test_docs_guard_archive_version_and_registry_blocks(self):
        pub_ver = common.archive_release()["version"]
        unreleased_ver = "9.9.9" if verify.WORKSPACE_VERSION == pub_ver else verify.WORKSPACE_VERSION
        pages = docs_guard.navigation()
        self.assertEqual(len(pages), len(common.DOC_PAGES))
        docs_guard.validate_block("toml", f'[dependencies]\nmeneau = "{pub_ver}"\n', {"software"}, require_version=True)
        docs_guard.validate_block(
            "toml",
            f'[dependencies]\nmeneau = {{ version = "{pub_ver}", default-features = false, features = ["software"] }}\n',
            {"software"},
            require_version=True,
        )
        for bad_toml in [
            '[dependencies]\nmeneau = { features = ["software"] }\n',
            f'[dependencies]\nmeneau = "{unreleased_ver}"\n',
            f'[dependencies]\nmeneau = {{ path = "../Meneau/crates/meneau", version = "{pub_ver}" }}\n',
            f'[dependencies]\nmeneau = {{ git = "https://github.com/moltapy/Meneau", version = "{pub_ver}" }}\n',
            '[dependencies]\nmeneau = { workspace = true }\n',
        ]:
            with self.subTest(bad_toml=bad_toml), self.assertRaises(ValueError):
                docs_guard.validate_block("toml", bad_toml, {"software"}, require_version=True)

    def test_pages_workflow_pins_public_release_commit_for_api_docs(self):
        pages_yml = verify.read(".github/workflows/pages.yml")
        self.assertIn("fetch-depth: 0", pages_yml)
        self.assertIn("node scripts/site-test.cjs --public", pages_yml)
        self.assertIn('git worktree add --detach "$PUBLIC_TREE" "$PUBLIC_COMMIT"', pages_yml)
        self.assertIn('test "$(git rev-parse "${PUBLIC_TAG}^{commit}")" = "$PUBLIC_COMMIT"', pages_yml)
        consumer = 'MENEAU_DOC_SOURCE="$ARCHIVE_TREE" python3 scripts/docs_consumer.py'
        self.assertEqual(pages_yml.count("python3 scripts/docs_consumer.py"), 1)
        self.assertLess(pages_yml.index('cd "$ARCHIVE_TREE"'), pages_yml.index(consumer))
        self.assertIn('cp -R target/portal-0.4 target/pages', pages_yml)
        self.assertIn('for n in wc.PUBLIC_CRATES', pages_yml)
        self.assertEqual(pages_yml.count("if: steps.live.outputs.ready == 'yes'"), 3)
        self.assertIn('cp -R "$PUBLIC_TREE/target/doc" target/pages/api', pages_yml)
        self.assertIn('<span class=\\"version\\">$PUBLIC_VERSION</span>', pages_yml)

    def test_release_order_covers_dispatch_and_dependencies(self):
        with replace_text(".github/workflows/release.yml", "          - meneau-editor", "          - meneau-ui"):
            with self.assertRaisesRegex(ValueError, "workflow crate choices"):
                verify.verify_workspace_contract()
        with patch.object(verify, "RELEASE_ORDER", list(reversed(common.RELEASE_ORDER))):
            with self.assertRaisesRegex(ValueError, "must publish"):
                verify.workspace_dependencies()

    def test_workflow_release_inputs(self):
        ci = verify.read(".github/workflows/ci.yml")
        release = verify.read(".github/workflows/release.yml")
        package, publish = release.split("\n  publish:\n")
        self.assertIn("node scripts/site-test.cjs --public", ci)
        self.assertIn("python3 scripts/verify.py --mode development --examples", ci)
        self.assertIn('python3 scripts/msrv_consumer.py --toolchain "${{ steps.toolchain.outputs.name }}"', ci)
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

    def test_readme_examples_rewrites_to_local_path_in_development_and_candidate(self):
        for mode, expect_path in [("development", True), ("candidate", True), ("release", False)]:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                folder = Path(tmp)
                released = {name: verify.public_crate_file(name, "README.md") for name in common.PUBLIC_CRATES}
                with patch.object(verify, "public_crate_file", side_effect=lambda n, _: released[n]), \
                        patch.object(verify.subprocess, "run") as mocked_run, patch("builtins.print"):
                    verify.readme_examples(folder, mode)
                    expected = len(common.PUBLIC_CRATES)
                    if verify.PUBLIC_VERSION != verify.WORKSPACE_VERSION:
                        expected += len(common.CRATES)
                    self.assertEqual(mocked_run.call_count, expected)
                facade_toml = (folder / "meneau/Cargo.toml").read_text(encoding="utf-8")
                import tomllib

                dep = tomllib.loads(facade_toml)["dependencies"]["meneau"]
                if expect_path:
                    self.assertIn("path", dep)
                    self.assertNotIn("version", dep)
                else:
                    self.assertEqual(dep["version"], verify.WORKSPACE_VERSION)
                    self.assertNotIn("path", dep)

    def test_untracked_nested_guides(self):
        with patch.object(verify.subprocess, "check_output", return_value=b""):
            paths = verify.markdown_paths()
        self.assertIn(verify.SIGNOFF, paths)
        self.assertIn(verify.MATRIX, paths)

    def test_release_rejects_candidate_and_local_installation(self):
        pub_ver = common.public_version()
        with patch.object(verify, "record", return_value={"gates": {"F": "PENDING"}}):
            with self.assertRaisesRegex(ValueError, "A-G"):
                verify.release_documentation()
        local = f'```toml\n[dependencies]\nmeneau = {{ path = "../local", version = "{pub_ver}" }}\n```'
        with patch.object(verify, "read", return_value=local), self.assertRaisesRegex(ValueError, "crates.io"):
            verify.registry_dependencies("README.md", "meneau")
        with patch.object(verify, "read", return_value=f'```toml\n[dependencies]\nmeneau = "{verify.PUBLIC_VERSION}"\n```'):
            verify.registry_dependencies("README.md", "meneau")
        with patch.object(verify, "read", return_value=f'```toml\n[dependencies]\nmeneau = "{verify.WORKSPACE_VERSION}"\n```'):
            verify.registry_dependencies("README.md", "meneau", version=verify.WORKSPACE_VERSION)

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
                      production_fingerprint=fp, schema_version=1, version=verify.WORKSPACE_VERSION)
        rows = completed_rows()
        read = verify.read

        def block(label, data):
            return f"\n<!-- verification-{label} -->\n```json\n{json.dumps(data)}\n```"

        def fixture(path):
            if Path(path) == verify.SIGNOFF:
                return "\n".join(f"| {g} | PASS |" for g in gates) + block("signoff", signed)
            if Path(path) == verify.MATRIX:
                return block("matrix", rows)
            if Path(path) == Path("CHANGELOG.md"):
                return f"## [{verify.WORKSPACE_VERSION}] - 2026-12-30\n\n- Released.\n\n## [0.2.0] - 2026-12-20\n"
            if str(path).endswith("Cargo.toml"):
                return read(path)
            name = Path(path).parent.name if str(path).startswith("crates") else "meneau"
            return f'```toml\n[dependencies]\n{name} = "{verify.WORKSPACE_VERSION}"\n```'

        with tempfile.TemporaryDirectory() as ev_dir:
            bundle(Path(ev_dir), rows)
            with patch.object(verify, "read", side_effect=fixture):
                self.assertEqual(verify.documentation_mode(), "release")
                with patch.object(os, "environ", dict(os.environ, GITHUB_SHA=sha, MENEAU_EVIDENCE_DIR=ev_dir)):
                    checked_release()
                with patch.object(os, "environ", dict(os.environ, GITHUB_SHA="0" * 40, MENEAU_EVIDENCE_DIR=ev_dir)):
                    with self.assertRaisesRegex(ValueError, "commit drift"):
                        checked_release()
            for guide, stale, message in (
                ("migration.md", "尚未发布", "stale development status"),
                ("migration.en.md", "NO-GO", "conflicting status"),
                ("authoring.en.md", "release approval remains pending", "stale development status"),
                ("migration.md", '```toml\n[dependencies]\nmeneau = { path = "../meneau" }\n```', "must use crates.io"),
            ):
                target = f"docs/implementation/{verify.WORKSPACE_VERSION}-{guide}"
                with self.subTest(target=target, message=message), \
                     patch.object(verify, "read", side_effect=lambda p: stale if str(p) == target else fixture(p)), \
                     self.assertRaisesRegex(ValueError, message):
                    verify.release_documentation(expected_sha=sha, evidence_dir=Path(ev_dir))
            # Unreleased marker in CHANGELOG.md must fail in release mode.
            unreleased_cl = f"## [{verify.WORKSPACE_VERSION}] - Unreleased\n\n## [0.2.0] - 2026-12-20\n"
            with patch.object(
                verify,
                "read",
                side_effect=lambda p: unreleased_cl if Path(p) == Path("CHANGELOG.md") else fixture(p),
            ):
                with patch.object(os, "environ", dict(os.environ, GITHUB_SHA=sha, MENEAU_EVIDENCE_DIR=ev_dir)):
                    with self.assertRaisesRegex(ValueError, "Unreleased"):
                        checked_release()
        # Missing external expected_sha / CANDIDATE must be rejected in release mode.
        with patch.object(verify, "read", side_effect=fixture), \
             patch.object(verify, "record", side_effect=[signed, [{"result": "PASS"}]]), \
             patch.object(verify.os, "environ", {}):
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
        manifest = {f"{name}@{verify.WORKSPACE_VERSION}": sha for name in verify.CRATES}
        with patch.object(verify, "published_revision", return_value=sha) as published:
            verify.release_identity("meneau", manifest, sha)
            self.assertEqual(published.call_count, len(verify.CRATES)-1)
            published.return_value = "b" * 40
            with self.assertRaisesRegex(ValueError, "registry SHA"):
                verify.release_identity("meneau-core", manifest, sha)
        manifest[f"meneau@{verify.WORKSPACE_VERSION}"] = "b" * 40
        with self.assertRaisesRegex(ValueError, "workspace SHA"):
            verify.release_identity("meneau-config", manifest, sha)

    def test_no_release_promotion_in_development_mode(self):
        dev_fixture = self._dev_signoff_markdown()
        original = verify.read
        for before, after in [
            ('"release_authorized": false', '"release_authorized": true'),
            ('"release_status": "NO-GO"', '"release_status": "GO"'),
            ('"production_fingerprint": null', '"production_fingerprint": "invented"'),
            ('"schema_version": 1', '"schema_version": 1, "status": "PASS"'),
            ('"F": "PENDING"', '"F": "INVALID"'),
        ]:
            mutated = dev_fixture.replace(before, after)
            self.assertNotEqual(mutated, dev_fixture)
            with self.subTest(before=before), patch.object(
                verify,
                "read",
                lambda p, m=mutated: m if Path(p) == verify.SIGNOFF else original(p),
            ):
                with self.assertRaises(ValueError):
                    verify.signoff()

    def test_stale_or_inconsistent_guides(self):
        pub = common.public_release()
        pub_ver = pub["version"]
        pub_date = pub["date_released"]
        dev_signoff = self._dev_signoff_markdown()
        dev_matrix = self._dev_matrix_markdown()
        dev_changelog = (
            f"## [{verify.WORKSPACE_VERSION}] - Unreleased\n\n- Active development.\n\n"
            f"## [{pub_ver}] - {pub_date}\n\n- Released {pub_ver}.\n"
        )
        original = verify.read
        for path, before, after in [
            ("docs/architecture.md", "Application::run_view", "Application::run"),
            ("docs/migration-0.2.md", "Historical guide", "Current guide"),
            ("README.zh-CN.md", "FrameTraceRecord", "frames"),
            ("README.md", "EXPERIMENTAL", "SUPPORTED"),
            ("README.md", "Linux Wayland", "Linux desktop"),
            ("README.md", "`ui-testing`", "`testing`"),
            ("CITATION.cff", f'date-released: "{pub_date}"', 'date-released: "2020-01-01"'),
            ("crates/meneau/README.md", verify.WORKSPACE_VERSION, "0.2.0"),
            ("docs/RELEASING.md", "1. `meneau-config`", "1. `meneau-ui`"),
        ]:
            source = original(path)
            self.assertIn(before, source)
            changed = source.replace(before, after)

            def _reader(p, target=Path(path), replacement=changed):
                candidate = Path(p)
                if candidate == target:
                    return replacement
                if candidate == verify.SIGNOFF:
                    return dev_signoff
                if candidate == verify.MATRIX:
                    return dev_matrix
                if candidate == Path("CHANGELOG.md"):
                    return dev_changelog
                return original(p)

            with self.subTest(path=path, before=before), patch.object(verify, "read", _reader):
                with self.assertRaises(ValueError):
                    verify.documentation()

    def test_macos_desktop_commands_cover_current_examples(self):
        rows = verify.record(verify.MATRIX, "matrix")
        mac, = [row for row in rows if row["platform"] == "macOS"]
        if verify.documentation_mode() == "release" or mac["result"] in {"PASS", "VERIFIED-HARDWARE"}:
            for example in ("editor", "guarded_editor", "gpu_studio"):
                self.assertIn(f"--example {example}", mac["command"])
            self.assertIn("Metal", mac["backend"])
            self.assertIn("VoiceOver", mac["assistive_technology"])

    def test_archived_macos_desktop_commands_cover_native_checks(self):
        rows = verify.record(Path("docs/verification/0.3.1-matrix.md"), "matrix")
        mac = next(row for row in rows if row["platform"] == "macOS"
                   and row["check"] == "Desktop session")
        commands = [part.strip().split() for part in mac["command"].split("&&")]
        for package, example in [("meneau", "text_field"), ("meneau", "pane_shell"),
                                 ("meneau-window", "native_dialog"), ("meneau", "background_updates")]:
            with self.subTest(example=example):
                self.assertIn(["cargo", "run", "--locked", "--offline", "-p", package,
                               "--example", example], commands)
                self.assertTrue((Path("crates") / package / "examples" / f"{example}.rs").is_file())

    def test_partial_bundle_checks_completed_records_only_before_release(self):
        rows = completed_rows()
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            bundle(folder, rows)
            rows[3].update(result="PENDING")
            verify.validate_matrix(rows, folder, candidate_bundle=True)
            with self.assertRaisesRegex(ValueError, "unresolved"):
                verify.validate_matrix(rows, folder, require_evidence_files=True)
            (folder / "evidence-0.json").write_bytes(b"{}")
            with self.assertRaisesRegex(ValueError, "digest mismatch"):
                verify.validate_matrix(rows, folder, candidate_bundle=True)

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
        # Patch releases may inherit the minor baseline ONLY for interactive manual checks, never automated checks.
        baseline_fp = verify.patch_baseline_fingerprint()
        if baseline_fp:
            rows = completed_rows()
            mac = next(r for r in rows if r["platform"] == "macOS" and r["check"] == "Desktop session")
            mac["candidate_identity"] = baseline_fp
            verify.validate_matrix(rows, evidence_dir=None)
            cpu = next(r for r in rows if r["check"] == "CPU")
            cpu["candidate_identity"] = baseline_fp
            with self.assertRaisesRegex(ValueError, "candidate identities"):
                verify.validate_matrix(rows, evidence_dir=None)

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
        ver = verify.WORKSPACE_VERSION
        with tempfile.TemporaryDirectory() as directory:
            pkg_dir = Path(directory)
            for name in verify.RELEASE_ORDER:
                key = f"{name}-{ver}"
                with tarfile.open(pkg_dir / f"{key}.crate", "w:gz") as tar:
                    files = {
                        f"{key}/Cargo.toml": f'[package]\nname = "{name}"\nversion = "{ver}"\n',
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
            key = f"meneau-{ver}"
            with tarfile.open(pkg_dir / f"{key}.crate", "w:gz") as tar:
                for member, content in {
                    f"{key}/Cargo.toml": f'[package]\nname = "meneau"\nversion = "{ver}"\n',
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
                    f"{key}/Cargo.toml": f'[package]\nname = "meneau"\nversion = "{ver}"\n',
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
                    f"{key}/Cargo.toml": f'[package]\nname = "meneau"\nversion = "{ver}"\n',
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
