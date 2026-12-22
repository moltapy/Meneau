"""Verify workspace architecture, metadata, links, and documentation (Python 3.11+)."""
import argparse
from datetime import UTC, datetime, timedelta
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from urllib.parse import unquote, urlsplit
from urllib.request import urlopen

from layer_guard import verify as verify_layers
from workspace_common import CRATES, RELEASE_ORDER, dependency_table, production_fingerprint, require


VERSION = "0.3.0"
SIGNOFF = Path(f"docs/verification/{VERSION}-gate-signoff.md")
MATRIX = Path(f"docs/verification/{VERSION}-matrix.md")
TARGETS = ("Windows x64", "Windows ARM64", "macOS", "Linux X11", "Linux Wayland", "Linux ARM64")
GATE_STATES = {"PENDING", "PASS", "FAIL", "BLOCKED", "UNVERIFIED", "DEFERRED"}
WIN_CHECKS = {
    "DX12 readback", "CPU", "Native Smoke", "DWM resize", "Tray recovery",
    "Screen reader", "Device removal", "IME", "Cadence",
}
TIER2_EXPERIMENTAL_PLATFORMS = {"Linux X11", "Linux Wayland"}
FIELDS = set(
    "platform architecture check os_build backend adapter driver device_type dpi input_method "
    "assistive_technology candidate_identity timestamp_utc command result evidence_digest limitations".split()
)


def read(path):
    return Path(path).read_text(encoding="utf-8")


def cargo(*args):
    return subprocess.check_output(["cargo", *args])


def markdown_paths():
    tracked = subprocess.check_output(["git", "ls-files", "-z", "*.md"]).decode()
    paths = {Path(p) for p in tracked.split("\0") if p and Path(p).is_file()}
    # Scan new guides and verification records before staging.
    paths.update(Path("docs").rglob("*.md"))
    paths.update(Path("crates").glob("meneau*/README.md"))
    for name in ("CHANGELOG.md", "CODE_OF_CONDUCT.md", "CONTRIBUTING.md", "SECURITY.md",
                 "README.md", "README.zh-CN.md", ".github/PULL_REQUEST_TEMPLATE.md",
                 "CONTRIBUTING.zh-CN.md", "GOVERNANCE.md", "MAINTAINERS.md",
                 "SUPPORT.md", "THIRD_PARTY_NOTICES.md"):
        candidate = Path(name)
        if candidate.is_file():
            paths.add(candidate)
    return paths


def references():
    paths = markdown_paths()
    local = remote = 0
    for path in sorted(paths):
        for target in re.findall(r"\]\(\s*<?([^\s)>]+)|(?<!\()<(https?://[^\s>]+)>", read(path)):
            target = target[0] or target[1]
            url = urlsplit(target)
            if url.scheme:
                assert url.scheme in ("https", "http", "mailto"), (path, target)
                assert url.hostname if url.scheme != "mailto" else "@" in url.path, (path, target)
                _ = url.port  # urlsplit checks invalid port syntax on access.
                remote += 1
                continue
            assert not url.netloc and not Path(url.path).is_absolute(), (path, target)
            dest = path.parent / unquote(url.path) if url.path else path
            assert dest.exists(), (path, target)
            local += 1
    print(f"{len(paths)} Markdown files, {local} local links, {remote} external URLs (syntax only)")


def action_pins():
    for workflow in Path(".github/workflows").glob("*.yml"):
        for line in read(workflow).splitlines():
            if re.match(r"^\s*(?:- )?uses:", line):
                assert re.search(r"@([0-9a-f]{40}) # \S+$", line), (workflow, line)


def load_metadata():
    # A cold CI runner fetches the locked dependencies before invoking this script.
    return json.loads(cargo("metadata", "--locked", "--offline", "--all-features", "--format-version", "1"))


def licenses(metadata):
    assert re.search(r"(?m)^license:\n  - MIT\n  - Apache-2.0$", read("CITATION.cff"))
    workspace = set(metadata["workspace_members"])
    packages = {p["id"]: p for p in metadata["packages"]}
    notices = read("THIRD_PARTY_NOTICES.md")
    direct = {d["pkg"] for node in metadata["resolve"]["nodes"] if node["id"] in workspace
              for d in node["deps"] if d["pkg"] not in workspace
              and any(k["kind"] is None for k in d["dep_kinds"])}
    for identifier in direct:
        p = packages[identifier]
        row = f"/{p['name']}/{p['version']}) | `{p['version']}` | `{p['license']}` |"
        assert row in notices, row
    require({packages[i]["name"] for i in workspace} == set(CRATES), "workspace membership")
    for identifier in workspace:
        p = packages[identifier]
        require(p["version"] == VERSION and p["rust_version"] == "1.89", "version or MSRV drift")
        assert p["license"] == "MIT OR Apache-2.0"
        assert p["metadata"]["docs"]["rs"]["all-features"]
    print(f"{len(workspace)} workspace packages, {len(direct)} production dependencies")


def workspace_dependencies():
    """Verify every workspace crate declares explicit registry versions for internal deps."""
    workspace = tomllib.loads(read("Cargo.toml"))["workspace"]["dependencies"]
    for name in CRATES:
        manifest = tomllib.loads(read(f"crates/{name}/Cargo.toml"))
        for version, package, *_ in dependency_table(manifest, workspace).values():
            if package in CRATES:
                require(version == VERSION, f"{name}: registry version drift for {package}")


def record(path, label):
    blocks = re.findall(rf"<!-- verification-{label} -->\s*```json\n(.*?)\n```", read(path), re.S)
    require(len(blocks) == 1, f"{path}: expected one verification-{label} block")
    return json.loads(blocks[0])


def release_claims(source, path):
    require(VERSION in source and "NO-GO" in source, f"{path}: missing {VERSION} or NO-GO status")
    require(not re.search(r"(?:public release|公开发布)\s*[:=-]?\s*(?:GO\b|已授权|获准)", source, re.I),
            f"{path}: contradictory release claim")


def signoff():
    source = read(SIGNOFF)
    release_claims(source, SIGNOFF)
    data = record(SIGNOFF, "signoff")
    table = re.findall(r"(?m)^\| ([A-G]) \| ([A-Z_-]+) \|", source)
    require(len(table) == 7 and dict(table) == data["gates"], "gate table drift")
    expected = dict(schema_version=1, version=VERSION, production_fingerprint=None,
                    release_status="NO-GO", release_authorized=False)
    for key, value in expected.items():
        require(key in data and type(data[key]) is type(value) and data[key] == value, f"invalid {key}")
    gates = data["gates"]
    require("status" not in data and set(gates) == set("ABCDEFG"), "invalid gate set or generic verdict")
    for gate, status in gates.items():
        require(status in GATE_STATES, f"invalid gate {gate}")
    return data


def validate_matrix(rows, evidence_dir=Path("target/verification-evidence"), require_evidence_files=False):
    expected = {("Windows", "x64", check) for check in WIN_CHECKS}
    expected.update((os_name, "ARM64", "Cross check") for os_name in ("Windows", "Linux"))
    expected.update((os_name, None, "Desktop session") for os_name in ("macOS", "Linux X11", "Linux Wayland"))
    seen = set()
    identities = set()
    seen_digests = set()
    manifest = None
    if require_evidence_files:
        require(evidence_dir is not None and Path(evidence_dir).is_dir(),
                "release requires an existing --evidence-dir bundle")
        manifest_path = Path(evidence_dir) / "manifest.json"
        require(manifest_path.is_file(), f"missing evidence bundle manifest {manifest_path}")
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        require(isinstance(manifest, dict), "evidence bundle manifest must be a JSON object")
    for row in rows:
        require(FIELDS <= row.keys(), f"matrix fields missing: {FIELDS - row.keys()}")
        platform, arch, check = row["platform"], row["architecture"], row["check"]
        key = (platform, arch if platform in {"Windows", "Linux"} else None, check)
        require(key in expected and key not in seen, f"unknown/duplicate matrix check {key}")
        seen.add(key)
        require(all(row[k] for k in ("backend", "command", "limitations")), f"incomplete protocol {key}")
        result = row["result"]
        allowed = {"PENDING-HARDWARE", "PENDING", "EXPERIMENTAL", "FAIL", "UNVERIFIED", "ERROR"}
        if check == "Cross check":
            allowed = {"PENDING-CI", "CI-CHECKED", "EXPERIMENTAL", "FAIL"}
        elif check == "DX12 readback":
            require(row["backend"] == "DX12", "DX12 backend required")
            allowed |= {"VERIFIED-HARDWARE", "UNVERIFIED_HARDWARE"}
        elif check == "CPU":
            require(row["backend"] == "software", "software backend required")
            allowed.add("VERIFIED-SOFTWARE")
        elif check == "Cadence":
            allowed |= {"PASS", "PASS_WITH_RETRY", "FAIL_BUDGET", "UNVERIFIED_INTERACTIVE_SESSION"}
        elif platform == "Windows":
            allowed.add("PASS")
        else:
            allowed |= {"PASS", "VERIFIED-HARDWARE"}
        require(result in allowed, f"invalid result {result} for {key}")
        if result.startswith("PENDING") or result == "EXPERIMENTAL":
            tier2_ok = (result == "EXPERIMENTAL" and platform in TIER2_EXPERIMENTAL_PLATFORMS
                        and check == "Desktop session")
            require(not require_evidence_files or tier2_ok, f"unresolved release platform check {key}")
            continue
        require(all(row[k] is not None and str(row[k]).strip() for k in FIELDS), f"incomplete record {key}")
        digest = row["evidence_digest"]
        require(re.fullmatch(r"[a-f0-9]{64}", digest) and len(set(digest)) >= 4,
                f"invalid or placeholder evidence digest {key}")
        require(digest not in seen_digests, f"duplicate evidence digest across checks {key}")
        seen_digests.add(digest)
        identities.add(row["candidate_identity"])
        ts = datetime.fromisoformat(row["timestamp_utc"])
        require(ts.tzinfo == UTC, f"timestamp must be UTC {key}")
        require(ts <= datetime.now(UTC) + timedelta(minutes=10),
                f"future timestamp rejected {key}")
        if result == "VERIFIED-HARDWARE" or (check == "Desktop session" and result == "PASS"):
            require(row["device_type"] in {"IntegratedGpu", "DiscreteGpu"}
                    and not re.search(r"warp|basic render|software|llvmpipe|softpipe|swiftshader|virgl|^mesa$", row["adapter"], re.I),
                    "physical DX12 device required" if check == "DX12 readback" else "physical desktop required")
        if require_evidence_files:
            row_id = f"{platform}|{arch or ''}|{check}"
            rel_file = manifest.get(row_id)
            require(isinstance(rel_file, str) and rel_file and not Path(rel_file).is_absolute()
                    and ".." not in Path(rel_file).parts, f"missing or unsafe evidence file entry for {row_id}")
            artifact_path = (Path(evidence_dir) / rel_file).resolve()
            base_dir = Path(evidence_dir).resolve()
            require(artifact_path.is_relative_to(base_dir) and artifact_path.is_file(),
                    f"missing evidence file for {row_id}: {rel_file}")
            payload = artifact_path.read_bytes()
            actual = hashlib.sha256(payload).hexdigest()
            require(actual == digest, f"evidence artifact digest mismatch for {row_id}")
            evidence = json.loads(payload)
            require(isinstance(evidence, dict), f"expected JSON evidence for {row_id}")
            for field in ("platform", "architecture", "check", "candidate_identity", "result", "command"):
                require(evidence.get(field) == row[field], f"evidence {field} mismatch for {row_id}")
            require(evidence.get("exit_code") == 0, f"evidence exit_code must be 0 for {row_id}")
            output = evidence.get("output")
            require(isinstance(output, str) and output.strip()
                    and hashlib.sha256(output.encode("utf-8")).hexdigest() == evidence.get("output_sha256"),
                    f"missing output or invalid output digest for {row_id}")
            require(not re.search(r'(?:^|\b)(?:FAIL|FAILED)(?:\b|$)|test result:\s*FAILED|\b[1-9]\d*\s+failed\b|"readback_passed"\s*:\s*false\b',
                                  output), f"evidence output indicates failure for {row_id}")
            if check == "DX12 readback":
                require("test result: ok." in output and bool(re.search(r"\b[1-9]\d*\s+passed\b", output)),
                        f"DX12 evidence output missing passing Cargo test summary for {row_id}")
                matches = re.findall(r"(?m)^\s*DX12_READBACK\s+(\{.*\})\s*$", output)
                require(len(matches) == 1,
                        f"DX12 evidence output must contain exactly one DX12_READBACK JSON object for {row_id}")
                try:
                    dx12_record = json.loads(matches[0])
                except json.JSONDecodeError as exc:
                    raise ValueError(f"invalid DX12_READBACK JSON for {row_id}: {exc}") from exc
                require(isinstance(dx12_record, dict) and dx12_record.get("readback_passed") is True,
                        f"DX12 evidence output missing readback_passed: true confirmation for {row_id}")
                expected_px = dx12_record.get("expected_pixel")
                actual_px = dx12_record.get("actual_pixel")
                valid_px = lambda px: (isinstance(px, list) and len(px) == 4
                                       and all(type(c) is int and 0 <= c <= 255 for c in px))
                require(valid_px(expected_px) and valid_px(actual_px) and actual_px == expected_px,
                        f"DX12 evidence output pixel mismatch or invalid RGBA array for {row_id}")
        elif evidence_dir is not None:
            # In candidate mode, verify local verification log files whenever present on disk.
            log_map = {("Windows", "x64", "DX12 readback"): Path(evidence_dir) / "dx12.log",
                       ("Windows", "x64", "CPU"): Path(evidence_dir) / "cpu.log"}
            log_path = log_map.get(key)
            if log_path is not None and log_path.is_file():
                actual = hashlib.sha256(log_path.read_bytes()).hexdigest()
                require(actual == digest, f"local evidence log digest mismatch for {key}")
    require(not identities or identities == {production_fingerprint()}, "stale or mixed candidate identities")
    require(seen == expected, f"missing matrix checks {expected - seen}")


def platform_claims(source, path):
    release_claims(source, path)
    text = " ".join(source.split())
    require(any("EXPERIMENTAL" in sentence and all(name in sentence for name in TARGETS)
                for sentence in re.split(r"[.。]", text)), f"{path}: unverified platform claims")
    prose = " ".join(source.partition("<!-- verification-matrix -->")[0].split())
    require(not re.search(r"(macOS|Linux|ARM64)[^.\n。]*(?:VERIFIED-HARDWARE|fully supported|正式支持|已验证)",
                          prose, re.I), f"{path}: unverified hardware claim")


def matrix():
    platform_claims(read(MATRIX), MATRIX)
    rows = record(MATRIX, "matrix")
    validate_matrix(rows)
    return rows


def portal(path):
    source = read(path)
    platform_claims(source, path)
    candidate = "未发布候选版" if "zh-CN" in str(path) else "unreleased candidate"
    for token in (f"{VERSION} {candidate}", "1.89", 'path = "../Meneau/crates/meneau"', "run_view", "ui.action",
                  "Signal", "Memo", "FrameReport", "TestSession", "EditRequest", "10,000", "100,000",
                  "F12", "HTML", "devtools", "automation", "asset-reload", "ui-testing"):
        require(token in source, f"{path}: missing {token}")
    for name in CRATES:
        manifest = tomllib.loads(read(f"crates/{name}/Cargo.toml"))
        features = manifest["features"]
        row, = [line for line in source.splitlines() if line.startswith(f"| [`{name}`]")]
        defaults, options = (set(re.findall(r"`([^`]+)`", cell)) for cell in row.split("|")[3:5])
        require(defaults == set(features["default"]) and options == set(features) - {"default"} - defaults,
                f"{path}: feature drift for {name}")


def documentation_mode():
    # CI must still run the full release checks if the signoff claims authority.
    return "release" if record(SIGNOFF, "signoff").get("release_authorized") is True else "candidate"


def documentation():
    data, rows = signoff(), matrix()
    workspace_dependencies()
    platform_claims(read("docs/verification.md"), "docs/verification.md")
    portal("README.md")
    portal("README.zh-CN.md")
    citation = read("CITATION.cff")
    require(re.search(r"(?m)^version: 0\.3\.0$", citation) and "date-released:" not in citation,
            "citation must match the unreleased candidate")
    require("## 0.3.0 candidate (unreleased)" in read("CHANGELOG.md"), "changelog status")
    require("Historical guide" in read("docs/migration-0.2.md"), "historical guide missing scope")
    for path in ["README.md", "README.zh-CN.md", "docs/README.md", "docs/architecture.md",
                 "docs/getting-started.md", "docs/comparison.md", "docs/roadmap.md",
                 "docs/RELEASING.md", "SECURITY.md", "CONTRIBUTING.md", "CONTRIBUTING.zh-CN.md"]:
        source = read(path)
        require(VERSION in source, f"{path}: candidate version missing")
        require(not re.search(r"\b(RenderView|Executor|TestApp|ViewContext|pilot)\b|Application::run\b|"
                              r"Application::new\(\)\.run\(",
                              source), f"{path}: stale API")
    for name in CRATES:
        source = read(f"crates/{name}/README.md")
        require("0.3.0 unreleased candidate" in source and "1.89" in source, f"{name}: stale README")
        deps = tomllib.loads(re.search(r"```toml\n(.*?)```", source, re.S)[1])["dependencies"]
        require(set(deps) == {name} and deps[name]["path"] == f"../Meneau/crates/{name}", f"{name}: path")
        for feature in tomllib.loads(read(f"crates/{name}/Cargo.toml"))["features"]:
            require(feature == "default" or f"`{feature}`" in source, f"{name}: missing {feature}")
    release_claims(read("docs/RELEASING.md"), "docs/RELEASING.md")
    release_claims(read("CHANGELOG.md").split("## [0.2.0]")[0], "CHANGELOG.md")
    order = re.findall(r"(?m)^\d+\. `(meneau(?:-\w+)?)`$", read("docs/RELEASING.md"))
    require(order == RELEASE_ORDER, "release order")
    print(f"{len(rows)} platform checks, release status {data['release_status']}")


def registry_dependencies(path, expected):
    names = set()
    for block in re.findall(r"```toml\n(.*?)```", read(path), re.S):
        for name, dep in tomllib.loads(block).get("dependencies", {}).items():
            spec = {"version": dep} if isinstance(dep, str) else dep
            package = spec.get("package", name)
            if package in CRATES:
                require(spec.get("version") == VERSION and
                        not {"path", "git", "registry", "workspace"} & spec.keys(),
                        f"{path}: {package} must use crates.io {VERSION}")
                names.add(package)
    require(expected in names, f"{path}: missing registry example for {expected}")


def release_authority(source, data):
    table = re.findall(r"(?m)^\| ([A-G]) \| ([A-Z_-]+) \|", source)
    gates = dict.fromkeys("ABCDEFG", "PASS")
    require(data.get("gates") == gates and len(table) == 7 and dict(table) == gates,
            "release requires Gate A-G PASS")
    require(data.get("release_authorized") is True and data.get("release_status") == "GO",
            "public release is not authorized")


def release_documentation(evidence_dir=None, expected_sha=None):
    data = record(SIGNOFF, "signoff")
    release_authority(read(SIGNOFF), data)
    require(data.get("schema_version") == 1 and data.get("version") == VERSION, "wrong release record")
    # Tracked signoff binds the immutable production_fingerprint (never a self-referential commit SHA).
    require(data.get("production_fingerprint") == production_fingerprint(),
            "release signoff production_fingerprint drift")
    sha = expected_sha or os.environ.get("CANDIDATE")
    require(isinstance(sha, str) and re.fullmatch(r"[0-9a-f]{40}", sha),
            "release requires an external 40-char expected_sha / CANDIDATE")
    require(sha == subprocess.check_output(
        ["git", "rev-parse", "HEAD"], text=True).strip(), "release commit drift")
    workspace_dependencies()
    for path in [SIGNOFF, MATRIX, "docs/RELEASING.md", "docs/verification.md",
                 "README.md", "README.zh-CN.md", "docs/getting-started.md", "site/index.html",
                 "site/app.js", "CHANGELOG.md", *(f"crates/{name}/README.md" for name in CRATES)]:
        text = read(path).partition("## [0.2.0]")[0]
        require(not re.search(r"NO-GO|Gate [A-G] (?:PENDING|DEFERRED|FAIL|BLOCKED)|"
                              r"unreleased candidate|未发布候选版", text, re.I), f"{path}: conflicting status")
        require("../Meneau/crates/" not in text, f"{path}: local consumer path")
    for path in ["README.md", "README.zh-CN.md", "docs/getting-started.md"]:
        registry_dependencies(path, "meneau")
    for name in CRATES:
        registry_dependencies(f"crates/{name}/README.md", name)
    rows = record(MATRIX, "matrix")
    validate_matrix(rows, evidence_dir=evidence_dir, require_evidence_files=True)
    require(all(
        row["result"] in {"PASS", "PASS_WITH_RETRY", "VERIFIED-HARDWARE",
                          "VERIFIED-SOFTWARE", "CI-CHECKED"}
        or (row["result"] == "EXPERIMENTAL"
            and row["platform"] in TIER2_EXPERIMENTAL_PLATFORMS
            and row["check"] == "Desktop session")
        for row in rows),
            "unresolved release platform checks")
    print(f"{len(rows)} platform checks, Gate A-G PASS, GO")


def unique_members(archive, root_prefix=None):
    seen = set()
    for entry in archive:
        path = Path(entry.name)
        require(not path.anchor and ".." not in path.parts and len(path.parts) > 0,
                f"unsafe package path {entry.name}")
        if root_prefix is not None:
            require(path.parts[0] == root_prefix, f"package member outside root {entry.name}")
        require(entry.isfile() or entry.isdir(), f"disallowed package member type {entry.name}")
        require(path not in seen, f"duplicate package path {entry.name}")
        seen.add(path)
        if entry.isfile():
            yield entry


def package_revision(archive, entry, name):
    require(entry is not None and entry.size <= 4096, f"{name}: missing .cargo_vcs_info.json")
    git = json.load(archive.extractfile(entry)).get("git", {})
    require(not git.get("dirty"), f"{name}: dirty packaged archive")
    sha = git.get("sha1")
    require(isinstance(sha, str) and re.fullmatch(r"[0-9a-f]{40}", sha) and len(set(sha)) >= 4,
            f"{name}: missing or invalid .cargo_vcs_info.json git.sha1")
    return sha


def published_revision(name):
    # Never extract registry files to disk. Cargo records the source commit in each package.
    key = f"{name}-{VERSION}"
    with urlopen(f"https://static.crates.io/crates/{name}/{key}.crate", timeout=30) as response, \
            tarfile.open(fileobj=response, mode="r|gz") as archive:
        revision = None
        for entry in unique_members(archive):
            if entry.name == f"{key}/.cargo_vcs_info.json":
                revision = package_revision(archive, entry, name)
        if revision is not None:
            return revision
    raise ValueError(f"{name}: missing package provenance")


def release_identity(crate, manifest, sha):
    require(re.fullmatch("[0-9a-f]{40}", sha) and
            manifest == {f"{name}@{VERSION}": sha for name in CRATES}, "nine-package SHA drift")
    for name in RELEASE_ORDER[:RELEASE_ORDER.index(crate)]:
        require(published_revision(name) == sha, f"{name}: registry SHA drift")


def verify_crate_packages(package_dir: Path, expected_sha: str | None = None, crates=None):
    """Verify packaged .crate tarballs contain clean VCS provenance, manifests, and required files."""
    targets = list(crates) if crates is not None else list(RELEASE_ORDER)
    require(len(targets) > 0, "no crates selected for package verification")
    if expected_sha is not None:
        require(isinstance(expected_sha, str) and re.fullmatch(r"[0-9a-f]{40}", expected_sha),
                "expected_sha must be a 40-char lowercase hex SHA")
    seen_shas = set()
    checked = 0
    for name in targets:
        key = f"{name}-{VERSION}"
        archive_path = Path(package_dir) / f"{key}.crate"
        require(archive_path.is_file(), f"missing package archive {archive_path}")
        with tarfile.open(archive_path, mode="r:gz") as archive:
            members = {entry.name: entry for entry in unique_members(archive, root_prefix=key)}
            for required in (f"{key}/Cargo.toml", f"{key}/src/lib.rs", f"{key}/README.md",
                             f"{key}/LICENSE-MIT", f"{key}/LICENSE-APACHE"):
                require(required in members and members[required].size > 0,
                        f"{name}: missing or empty packaged file {required}")
            manifest = tomllib.loads(archive.extractfile(members[f"{key}/Cargo.toml"]).read().decode("utf-8"))
            require(manifest.get("package", {}).get("name") == name
                    and manifest.get("package", {}).get("version") == VERSION,
                    f"{name}: packaged Cargo.toml version/name drift")
            vcs = members.get(f"{key}/.cargo_vcs_info.json")
            sha1 = package_revision(archive, vcs, name)
            seen_shas.add(sha1)
            if expected_sha is not None:
                require(sha1 == expected_sha, f"{name}: packaged SHA drift")
        checked += 1
    require(len(seen_shas) == 1, f"mixed package SHAs across archives: {sorted(seen_shas)}")
    print(f"Verified {checked} packaged .crate archives in {package_dir}")


def examples(mode="candidate"):
    # Each package sees only its advertised direct dependencies and features.
    base = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "doc-consumers"
    base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=base) as folder:
        readme_examples(Path(folder), mode)
    subprocess.run([sys.executable, "scripts/docs_consumer.py"], check=True)


def readme_examples(folder, mode):
    guide = read("docs/getting-started.md")
    blocks = re.findall(r"```rust\n(.*?)```", guide, re.S)
    assert len(blocks) == 4
    assert blocks[-1] == read("crates/meneau-render/examples/render_cpu.rs")
    cases = [(name, read(f"crates/{name}/README.md")) for name in CRATES]
    for name, source in cases:
        block, = re.findall(r"```rust\n(.*?)```", source, re.S)
        assert "fn main()" in block
        deps = tomllib.loads(re.search(r"```toml\n(.*?)```", source, re.S)[1])["dependencies"]
        flags = deps[name]
        if isinstance(flags, str):
            flags = {"version": flags}
        dependency = (f'path = {json.dumps(Path("crates", name).resolve().as_posix())}' if mode == "candidate"
                      else f'version = "{VERSION}"')
        manifest = folder / name / "Cargo.toml"
        src = manifest.parent / "src/bin"
        src.mkdir(parents=True, exist_ok=True)
        manifest.write_text(f'''[package]
name = "consumer-{name}"
version = "0.0.0"
edition = "2024"
autobins = false
[workspace]
[dependencies.{name}]
{dependency}
default-features = {json.dumps(flags.get("default-features", True))}
features = {json.dumps(flags.get("features", []))}
[[bin]]
name = "snippet"
path = "src/bin/snippet.rs"
''', encoding="utf-8")
        (src / "snippet.rs").write_text(block, encoding="utf-8")
        if name == "meneau":
            assert blocks[0] == block
            for sample, code in zip(["counter", "task"], blocks[1:3]):
                with manifest.open("a", encoding="utf-8") as f:
                    f.write(f'[[bin]]\nname = "{sample}"\npath = "src/bin/{sample}.rs"\n')
                (src / f"{sample}.rs").write_text(code, encoding="utf-8")
        # Seed the resolution with the reviewed workspace versions.
        manifest.with_name("Cargo.lock").write_bytes(Path("Cargo.lock").read_bytes())
        subprocess.run(["cargo", "check", "--offline", "--bins", "--manifest-path", str(manifest)],
                       env={**os.environ, "CARGO_TARGET_DIR": os.environ.get("CARGO_TARGET_DIR", str(Path("target").resolve()))}, check=True)
    print("9 README consumers and two additional desktop programs compiled")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--examples", action="store_true", help="also compile standalone consumers")
    parser.add_argument("--mode", choices=("candidate", "release"), default="candidate")
    parser.add_argument("--publish-crate", choices=CRATES, help="verify protected manifest and predecessors")
    parser.add_argument("--check-packages", type=Path, help="verify packaged .crate archives in directory")
    parser.add_argument("--crate", choices=CRATES, help="single crate to verify with --check-packages")
    parser.add_argument("--expected-sha", help="expected 40-char commit SHA for release or package checks")
    parser.add_argument("--evidence-dir", type=Path, help="directory containing verified platform evidence bundle")
    args = parser.parse_args()
    require(__debug__, "run without Python optimization so all checks execute")
    if args.check_packages is not None:
        sha = args.expected_sha or subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
        verify_crate_packages(args.check_packages, expected_sha=sha,
                              crates=[args.crate] if args.crate else None)
        sys.exit(0)
    if args.mode == "release":
        release_documentation(evidence_dir=args.evidence_dir, expected_sha=args.expected_sha)
        if args.publish_crate:
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
            require(head == (args.expected_sha or os.environ.get("CANDIDATE")), "checkout drift")
            release_identity(args.publish_crate, json.loads(os.environ["RELEASE_MANIFEST"]), head)
    else:
        require(not args.publish_crate, "publication requires release mode")
        documentation()
    metadata = load_metadata()
    verify_layers(metadata, Path.cwd())
    references()
    action_pins()
    licenses(metadata)
    subprocess.run([sys.executable, "scripts/prelude_guard.py"], check=True)
    subprocess.run([sys.executable, "scripts/build_docs.py", "--check"], check=True)
    subprocess.run([sys.executable, "scripts/docs_guard.py"], check=True)
    if args.examples:
        examples(args.mode)
