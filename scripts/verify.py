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
from workspace_common import (
    CRATES,
    RELEASE_ORDER, PUBLIC_CRATES, public_features, public_crate_file,
    dependency_table,
    production_fingerprint,
    public_version,
    require,
    validate_public_release,
    workspace_version,
)


WORKSPACE_VERSION = workspace_version()
PUBLIC_VERSION = public_version()
VERSION = WORKSPACE_VERSION
SIGNOFF = Path(f"docs/verification/{WORKSPACE_VERSION}-gate-signoff.md")
MATRIX = Path(f"docs/verification/{WORKSPACE_VERSION}-matrix.md")
TARGETS = ("Windows x64", "Windows ARM64", "macOS", "Linux X11", "Linux Wayland", "Linux ARM64")
GATE_STATES = {"PENDING", "PASS", "FAIL", "BLOCKED", "UNVERIFIED", "DEFERRED"}
WIN_CHECKS = {
    "DX12 readback", "CPU", "Native Smoke", "DWM resize", "Tray recovery",
    "Screen reader", "Device removal", "IME", "Cadence",
}
AUTOMATED_MATRIX_CHECKS = {"DX12 readback", "CPU", "Native Smoke", "Cadence", "Cross check"}
TIER2_EXPERIMENTAL_PLATFORMS = {"Linux X11", "Linux Wayland"}
FIELDS = set(
    "platform architecture check os_build backend adapter driver device_type dpi input_method "
    "assistive_technology candidate_identity timestamp_utc command result evidence_digest limitations".split()
)
STALE_API = re.compile(
    r"\b(RenderView|Executor|TestApp|ViewContext|pilot)\b|Application::run\b|"
    r"Application::new\(\)\.run\("
)
PUBLIC_PORTAL_CONFLICT = re.compile(
    r"NO-GO|Gate [A-G] (?:PENDING|DEFERRED|FAIL|BLOCKED)|unreleased candidate|未发布候选版",
    re.I,
)


def read(path):
    return Path(path).read_text(encoding="utf-8")


def cargo(*args):
    return subprocess.check_output(["cargo", *args])


def markdown_paths():
    tracked = subprocess.check_output(["git", "ls-files", "-z", "*.md"]).decode()
    paths = {Path(p) for p in tracked.split("\0") if p and Path(p).is_file()}
    # Scan new guides and verification records before staging.
    paths.update(Path("docs/verification").glob("*.md"))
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
        require(p["version"] == WORKSPACE_VERSION and p["rust_version"] == "1.92", "version or MSRV drift")
        assert p["license"] == "MIT OR Apache-2.0"
        assert p["metadata"]["docs"]["rs"]["all-features"]
    print(f"{len(workspace)} workspace packages, {len(direct)} production dependencies")


def workspace_dependencies():
    """Verify every workspace crate declares explicit registry versions for internal deps."""
    root_manifest = tomllib.loads(read("Cargo.toml"))
    pkg_meta = root_manifest.get("workspace", {}).get("package", {})
    require(pkg_meta.get("version") == WORKSPACE_VERSION and pkg_meta.get("rust-version") == "1.92",
            "workspace Cargo.toml version or rust-version drift")
    workspace = root_manifest["workspace"]["dependencies"]
    for name in CRATES:
        manifest = tomllib.loads(read(f"crates/{name}/Cargo.toml"))
        pkg_version = manifest.get("package", {}).get("version")
        if isinstance(pkg_version, dict):
            require(pkg_version.get("workspace") is True, f"{name}: invalid version inheritance")
        else:
            require(pkg_version == WORKSPACE_VERSION, f"{name}: package version drift")
        for version, package, *_ in dependency_table(manifest, workspace).values():
            if package in CRATES:
                require(version == WORKSPACE_VERSION, f"{name}: registry version drift for {package}")
                require(RELEASE_ORDER.index(package) < RELEASE_ORDER.index(name),
                        f"{name}: must publish {package} first")


def record(path, label):
    blocks = re.findall(rf"<!-- verification-{label} -->\s*```json\n(.*?)\n```", read(path), re.S)
    require(len(blocks) == 1, f"{path}: expected one verification-{label} block")
    return json.loads(blocks[0])


def release_claims(source, path, version=None):
    expected_version = WORKSPACE_VERSION if version is None else version
    require(expected_version in source and "NO-GO" in source,
            f"{path}: missing {expected_version} or NO-GO status")
    require(not re.search(r"(?:public release|公开发布)\s*[:=-]?\s*(?:GO\b|已授权|获准)", source, re.I),
            f"{path}: contradictory release claim")


def signoff():
    source = read(SIGNOFF)
    release_claims(source, SIGNOFF, version=WORKSPACE_VERSION)
    data = record(SIGNOFF, "signoff")
    table = re.findall(r"(?m)^\| ([A-G]) \| ([A-Z_-]+) \|", source)
    require(len(table) == 7 and dict(table) == data["gates"], "gate table drift")
    expected = dict(schema_version=1, version=WORKSPACE_VERSION, production_fingerprint=None,
                    release_status="NO-GO", release_authorized=False)
    for key, value in expected.items():
        require(key in data and type(data[key]) is type(value) and data[key] == value, f"invalid {key}")
    gates = data["gates"]
    require("status" not in data and set(gates) == set("ABCDEFG"), "invalid gate set or generic verdict")
    for gate, status in gates.items():
        require(status in GATE_STATES, f"invalid gate {gate}")
    return data


def patch_baseline_fingerprint(version=None):
    target = WORKSPACE_VERSION if version is None else version
    parts = target.split(".")
    if len(parts) != 3 or not all(p.isdigit() for p in parts) or int(parts[2]) == 0:
        return None
    base_signoff = Path(f"docs/verification/{parts[0]}.{parts[1]}.0-gate-signoff.md")
    if not base_signoff.is_file():
        return None
    blocks = re.findall(r"<!-- verification-signoff -->\s*```json\n(.*?)\n```",
                        base_signoff.read_text(encoding="utf-8"), re.S)
    if len(blocks) != 1:
        return None
    data = json.loads(blocks[0])
    fp = data.get("production_fingerprint")
    if (data.get("release_authorized") is True and data.get("release_status") == "GO"
            and isinstance(fp, str) and re.fullmatch(r"[0-9a-f]{64}", fp)):
        return fp
    return None


def validate_matrix(rows, evidence_dir=Path("target/verification-evidence") / WORKSPACE_VERSION,
                    require_evidence_files=False, *, candidate_bundle=False):
    expected = {("Windows", "x64", check) for check in WIN_CHECKS}
    expected.update((os_name, "ARM64", "Cross check") for os_name in ("Windows", "Linux"))
    expected.update((os_name, None, "Desktop session") for os_name in ("macOS", "Linux X11", "Linux Wayland"))
    seen = set()
    auto_identities = set()
    manual_identities = set()
    seen_digests = set()
    manifest = None
    if require_evidence_files or candidate_bundle:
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
        if check in AUTOMATED_MATRIX_CHECKS:
            auto_identities.add(row["candidate_identity"])
        else:
            manual_identities.add(row["candidate_identity"])
        ts = datetime.fromisoformat(row["timestamp_utc"])
        require(ts.tzinfo == UTC, f"timestamp must be UTC {key}")
        require(ts <= datetime.now(UTC) + timedelta(minutes=10),
                f"future timestamp rejected {key}")
        if result == "VERIFIED-HARDWARE" or (check == "Desktop session" and result == "PASS"):
            require(row["device_type"] in {"IntegratedGpu", "DiscreteGpu"}
                    and not re.search(r"warp|basic render|software|llvmpipe|softpipe|swiftshader|virgl|^mesa$", row["adapter"], re.I),
                    "physical DX12 device required" if check == "DX12 readback" else "physical desktop required")
        if require_evidence_files or candidate_bundle:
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
            # In development mode, verify local verification log files whenever present on disk.
            log_map = {("Windows", "x64", "DX12 readback"): Path(evidence_dir) / "dx12.log",
                       ("Windows", "x64", "CPU"): Path(evidence_dir) / "cpu.log"}
            log_path = log_map.get(key)
            if log_path is not None and log_path.is_file():
                actual = hashlib.sha256(log_path.read_bytes()).hexdigest()
                require(actual == digest, f"local evidence log digest mismatch for {key}")
    current_fp = production_fingerprint()
    baseline_fp = patch_baseline_fingerprint()
    allowed_manual = {current_fp} | ({baseline_fp} if baseline_fp else set())
    require(not auto_identities or auto_identities == {current_fp}, "stale or mixed candidate identities")
    require(not manual_identities or manual_identities <= allowed_manual, "stale or mixed candidate identities")
    require(seen == expected, f"missing matrix checks {expected - seen}")


def platform_claims(source, path, version=None):
    release_claims(source, path, version=version)
    text = " ".join(source.split())
    require(any("EXPERIMENTAL" in sentence and all(name in sentence for name in TARGETS)
                for sentence in re.split(r"[.。]", text)), f"{path}: unverified platform claims")
    prose = " ".join(source.partition("<!-- verification-matrix -->")[0].split())
    require(not re.search(r"(macOS|Linux|ARM64)[^.\n。]*(?:VERIFIED-HARDWARE|fully supported|正式支持|已验证)",
                          prose, re.I), f"{path}: unverified hardware claim")


def matrix():
    platform_claims(read(MATRIX), MATRIX, version=WORKSPACE_VERSION)
    rows = record(MATRIX, "matrix")
    validate_matrix(rows)
    return rows


def registry_dependencies(path, expected, version=None, *, source=None):
    target_version = PUBLIC_VERSION if version is None else version
    names = set()
    for block in re.findall(r"```toml\n(.*?)```", read(path) if source is None else source, re.S):
        for name, dep in tomllib.loads(block).get("dependencies", {}).items():
            spec = {"version": dep} if isinstance(dep, str) else dep
            package = spec.get("package", name)
            if package in (PUBLIC_CRATES if target_version == PUBLIC_VERSION else CRATES):
                require(spec.get("version") == target_version and
                        not {"path", "git", "registry", "workspace"} & spec.keys(),
                        f"{path}: {package} must use crates.io {target_version}")
                names.add(package)
    require(expected in names, f"{path}: missing registry example for {expected}")


def portal(path, expected_version=None):
    target_version = PUBLIC_VERSION if expected_version is None else expected_version
    source = read(path)
    require(not PUBLIC_PORTAL_CONFLICT.search(source), f"{path}: conflicting status")
    require("../Meneau/crates/" not in source, f"{path}: local consumer path")
    for token in (f"v{target_version}", "1.92", "EXPERIMENTAL", *TARGETS, "SingleWindow", "AppProjection",
                  "WidgetExt", "DesktopProgram", "ControlledEditor", "FrameTraceRecord",
                  "devtools", "asset-reload", "ui-testing"):
        require(token in source, f"{path}: missing {token}")
    require(not re.search(r"Linux (?:X11|Wayland)[^.\n。]*(?:VERIFIED-HARDWARE|fully supported|正式支持)",
                          source, re.I), f"{path}: unverified Linux hardware claim")
    registry_dependencies(path, "meneau", version=target_version)
    for name in PUBLIC_CRATES:
        features = public_features(name)
        row, = [line for line in source.splitlines() if line.startswith(f"| [`{name}`]")]
        defaults, options = (set(re.findall(r"`([^`]+)`", cell)) for cell in row.split("|")[3:5])
        require(defaults == set(features.get("default", [])) and options == set(features) - {"default"} - defaults,
                f"{path}: feature drift for {name}")


def documentation_mode():
    # CI must still run the full release checks if the signoff claims authority.
    data = record(SIGNOFF, "signoff")
    require(data.get("version") == WORKSPACE_VERSION, "signoff version drift")
    if data.get("release_authorized") is True:
        require(data.get("release_status") == "GO", "authorized signoff must have release_status GO")
        return "release"
    require(data.get("release_authorized") is False, "invalid release authorization")
    require(data.get("release_status") == "NO-GO", "unauthorized signoff must have release_status NO-GO")
    return "development"


def verify_workspace_contract():
    workspace_dependencies()
    for name in CRATES:
        path = f"crates/{name}/README.md"
        source = read(path)
        require(f"**{WORKSPACE_VERSION}**" in source and "Rust 1.92" in source, f"{name}: stale workspace README")
        registry_dependencies(path, name, version=WORKSPACE_VERSION)
    require("Historical guide" in read("docs/migration-0.2.md"), "historical guide missing scope")
    for path in ["README.md", "README.zh-CN.md", "docs/README.md", "docs/architecture.md",
                 "docs/getting-started.md", "docs/comparison.md", "docs/roadmap.md",
                 "docs/RELEASING.md", "SECURITY.md", "CONTRIBUTING.md", "CONTRIBUTING.zh-CN.md"]:
        source = read(path)
        require(PUBLIC_VERSION in source or WORKSPACE_VERSION in source,
                f"{path}: neither public nor workspace version mentioned")
        require(not STALE_API.search(source), f"{path}: stale API")
    order = re.findall(r"(?m)^\d+\. `(meneau(?:-\w+)?)`$", read("docs/RELEASING.md"))
    require(order == RELEASE_ORDER, "release order")
    dispatch = read(".github/workflows/release.yml").partition("        options:\n")[2].partition("      commit_sha:")[0]
    require(re.findall(r"(?m)^          - (\S+)$", dispatch) == RELEASE_ORDER, "release workflow crate choices")


def verify_public_portal():
    pub = validate_public_release(json.loads(read("scripts/public_release.json")))
    pub_ver = pub["version"]
    require(pub["rust_version"] == "1.92", "public_release.json rust_version drift")
    portal_paths = [
        "README.md",
        "README.zh-CN.md",
        "docs/getting-started.md",
        "CITATION.cff",
        "docs/portal/zh.guide",
        "docs/portal/en.guide",
        "docs/portal/programs/Cargo.toml",
    ]
    for path in portal_paths:
        text = read(path)
        require(not PUBLIC_PORTAL_CONFLICT.search(text), f"{path}: conflicting candidate/NO-GO status")
        require("../Meneau/crates/" not in text, f"{path}: local consumer path")
        if WORKSPACE_VERSION != pub_ver:
            require(WORKSPACE_VERSION not in text,
                    f"{path}: unreleased workspace version {WORKSPACE_VERSION} leaked into public portal")
    portal("README.md", expected_version=pub_ver)
    portal("README.zh-CN.md", expected_version=pub_ver)
    registry_dependencies("docs/getting-started.md", "meneau", version=pub_ver)
    citation = read("CITATION.cff")
    require(re.search(rf"(?m)^version:\s*{re.escape(pub_ver)}$", citation),
            f"CITATION.cff must match public release version {pub_ver}")
    require(re.search(rf'(?m)^date-released:\s*"{re.escape(pub["date_released"])}"$', citation),
            f"CITATION.cff must preserve public release date {pub['date_released']}")
    for lang in ("zh", "en"):
        path = f"docs/portal/{lang}.guide"
        source = read(path)
        for token in (pub["tag"], pub["rust_version"], f'meneau = "{pub_ver}"', "@manifest", "# migration "):
            require(token in source, f"{path}: missing {token}")
    starter = tomllib.loads(read("docs/portal/programs/Cargo.toml"))
    dependency = starter["dependencies"]["meneau"]
    require(dependency.get("version") == pub_ver and not {"path", "git", "registry"} & dependency.keys(),
            "starter must use the public registry version")
    for name in PUBLIC_CRATES:
        crate_readme_path = f"crates/{name}/README.md"
        source = public_crate_file(name, "README.md")
        require(not PUBLIC_PORTAL_CONFLICT.search(source) and "../Meneau/crates/" not in source,
                f"{name}: conflicting public README")
        if WORKSPACE_VERSION != pub_ver:
            require(WORKSPACE_VERSION not in source, f"{name}: candidate leaked into public README")
        require(f"**{pub_ver}**" in source and pub["rust_version"] in source, f"{name}: stale README")
        registry_dependencies(crate_readme_path, name, version=pub_ver, source=source)
        for feature in public_features(name):
            require(feature == "default" or f"`{feature}`" in source, f"{name}: missing {feature}")
    return pub


def verify_development_records(pub=None):
    data, rows = signoff(), matrix()
    if pub is None:
        pub = validate_public_release(json.loads(read("scripts/public_release.json")))
    changelog = read("CHANGELOG.md")
    require(re.search(rf"(?m)^## \[{re.escape(WORKSPACE_VERSION)}\] - Unreleased$", changelog),
            f"CHANGELOG.md: missing ## [{WORKSPACE_VERSION}] - Unreleased")
    require(re.search(rf"(?m)^## \[{re.escape(pub['version'])}\] - {re.escape(pub['date_released'])}$", changelog),
            f"CHANGELOG.md: missing historical public release ## [{pub['version']}] - {pub['date_released']}")
    return data, rows


def documentation():
    verify_workspace_contract()
    pub = verify_public_portal()
    data, rows = verify_development_records(pub)
    print(f"{len(rows)} platform checks, workspace {WORKSPACE_VERSION} ({data['release_status']}), "
          f"public portal {pub['version']}")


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
    require(data.get("schema_version") == 1 and data.get("version") == WORKSPACE_VERSION, "wrong release record")
    # Tracked signoff binds the immutable production_fingerprint (never a self-referential commit SHA).
    require(data.get("production_fingerprint") == production_fingerprint(),
            "release signoff production_fingerprint drift")
    sha = expected_sha or os.environ.get("CANDIDATE")
    require(isinstance(sha, str) and re.fullmatch(r"[0-9a-f]{40}", sha),
            "release requires an external 40-char expected_sha / CANDIDATE")
    require(sha == subprocess.check_output(
        ["git", "rev-parse", "HEAD"], text=True).strip(), "release commit drift")
    workspace_dependencies()
    migration_guides = [f"docs/implementation/{WORKSPACE_VERSION}-migration{lang}.md"
                        for lang in ("", ".en")]
    authoring_guides = [f"docs/implementation/{WORKSPACE_VERSION}-authoring{lang}.md"
                        for lang in ("", ".en")]
    for path in [SIGNOFF, MATRIX, "docs/RELEASING.md", "docs/verification.md",
                 "docs/README.md", "docs/portal/README.md", *migration_guides, *authoring_guides,
                 "README.md", "README.zh-CN.md", "docs/getting-started.md", "docs/portal/zh.guide",
                 "docs/portal/en.guide", "docs/portal/programs/Cargo.toml", "CHANGELOG.md", *(f"crates/{name}/README.md" for name in CRATES)]:
        text = read(path).partition("## [0.2.0]")[0]
        require(not PUBLIC_PORTAL_CONFLICT.search(text), f"{path}: conflicting status")
        require("Unreleased" not in text, f"{path}: Unreleased marker forbidden in release mode")
        if path in authoring_guides or path in migration_guides:
            require(not re.search(r"development branch|remains? pending|开发分支|仍待平台验证|尚未发布", text, re.I),
                    f"{path}: stale development status")
        require("../Meneau/crates/" not in text, f"{path}: local consumer path")
    changelog = read("CHANGELOG.md").partition("## [0.2.0]")[0]
    require(re.search(rf"(?m)^## \[{re.escape(WORKSPACE_VERSION)}\] - \d{{4}}-\d{{2}}-\d{{2}}$", changelog),
            f"CHANGELOG.md: missing dated release entry for {WORKSPACE_VERSION}")
    for path in ["README.md", "README.zh-CN.md", "docs/getting-started.md", *migration_guides]:
        registry_dependencies(path, "meneau", version=WORKSPACE_VERSION)
    for name in CRATES:
        registry_dependencies(f"crates/{name}/README.md", name, version=WORKSPACE_VERSION)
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
    key = f"{name}-{WORKSPACE_VERSION}"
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
            manifest == {f"{name}@{WORKSPACE_VERSION}": sha for name in CRATES}, "workspace SHA drift")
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
        key = f"{name}-{WORKSPACE_VERSION}"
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
                    and manifest.get("package", {}).get("version") == WORKSPACE_VERSION,
                    f"{name}: packaged Cargo.toml version/name drift")
            vcs = members.get(f"{key}/.cargo_vcs_info.json")
            sha1 = package_revision(archive, vcs, name)
            seen_shas.add(sha1)
            if expected_sha is not None:
                require(sha1 == expected_sha, f"{name}: packaged SHA drift")
        checked += 1
    require(len(seen_shas) == 1, f"mixed package SHAs across archives: {sorted(seen_shas)}")
    print(f"Verified {checked} packaged .crate archives in {package_dir}")


def examples(mode="development"):
    # Each package sees only its advertised direct dependencies and features.
    base = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "doc-consumers"
    base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=base) as folder:
        source = Path.cwd()
        if PUBLIC_VERSION != WORKSPACE_VERSION:
            source = Path(folder).resolve() / "published"
            import io
            revision = validate_public_release(json.loads(read("scripts/public_release.json")))["commit"]
            archive = subprocess.check_output(
                ["git", "archive", revision, "Cargo.toml", "Cargo.lock", "crates"])
            with tarfile.open(fileobj=io.BytesIO(archive)) as tree:
                tree.extractall(source, filter="data")
            subprocess.run(["cargo", "fetch", "--locked"], cwd=source, check=True)
        readme_examples(Path(folder), mode, source)
        subprocess.run([sys.executable, "scripts/build_portal.py"], check=True)


def readme_examples(folder, mode, source_root=Path.cwd()):
    guide = read("docs/getting-started.md")
    blocks = re.findall(r"```rust\n(.*?)```", guide, re.S)
    assert len(blocks) == 4
    assert blocks[-1] == read("crates/meneau-render/examples/render_cpu.rs")
    cases = [(name, public_crate_file(name, "README.md")) for name in PUBLIC_CRATES]
    compile_readmes(folder, mode, source_root, cases, blocks)
    if PUBLIC_VERSION != WORKSPACE_VERSION:
        cases = [(name, read(f"crates/{name}/README.md")) for name in CRATES]
        compile_readmes(folder / "workspace", "candidate", Path.cwd(), cases)


def compile_readmes(folder, mode, source_root, cases, blocks=None):
    for name, source in cases:
        block, = re.findall(r"```rust\n(.*?)```", source, re.S)
        assert "fn main()" in block
        deps = tomllib.loads(re.search(r"```toml\n(.*?)```", source, re.S)[1])["dependencies"]
        flags = deps[name]
        if isinstance(flags, str):
            flags = {"version": flags}
        dependency = (f'path = {json.dumps((source_root / "crates" / name).resolve().as_posix())}'
                      if mode in ("development", "candidate")
                      else f'version = "{WORKSPACE_VERSION}"')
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
        if name == "meneau" and blocks:
            assert blocks[0] == block
            for sample, code in zip(["counter", "task"], blocks[1:3]):
                with manifest.open("a", encoding="utf-8") as f:
                    f.write(f'[[bin]]\nname = "{sample}"\npath = "src/bin/{sample}.rs"\n')
                (src / f"{sample}.rs").write_text(code, encoding="utf-8")
        # Seed the resolution with the reviewed workspace versions.
        manifest.with_name("Cargo.lock").write_bytes((source_root / "Cargo.lock").read_bytes())
        subprocess.run(["cargo", "check", "--offline", "--bins", "--manifest-path", str(manifest)],
                       env={**os.environ, "CARGO_TARGET_DIR": os.environ.get("CARGO_TARGET_DIR", str(Path("target").resolve()))}, check=True)
    print(f"{len(cases)} README consumers compiled")


def resolve_mode(raw_mode: str | None) -> str:
    if raw_mode is None:
        return documentation_mode()
    if raw_mode == "candidate":
        return "development"
    return raw_mode


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--examples", action="store_true", help="also compile standalone consumers")
    parser.add_argument("--mode", choices=("development", "candidate", "release"), default=None)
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
    mode = resolve_mode(args.mode)
    if mode == "release":
        release_documentation(evidence_dir=args.evidence_dir, expected_sha=args.expected_sha)
        if args.publish_crate:
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
            require(head == (args.expected_sha or os.environ.get("CANDIDATE")), "checkout drift")
            release_identity(args.publish_crate, json.loads(os.environ["RELEASE_MANIFEST"]), head)
    else:
        require(not args.publish_crate, "publication requires release mode")
        documentation()
        if args.evidence_dir is not None:
            validate_matrix(record(MATRIX, "matrix"), args.evidence_dir, candidate_bundle=True)
            print("Completed candidate evidence verified. Pending checks still block release.")
    if mode == "release":
        verify_workspace_contract()
        verify_public_portal()
    metadata = load_metadata()
    verify_layers(metadata, Path.cwd())
    references()
    action_pins()
    licenses(metadata)
    subprocess.run([sys.executable, "scripts/prelude_guard.py"], check=True)
    subprocess.run([sys.executable, "scripts/build_docs.py", "--check"], check=True)
    subprocess.run([sys.executable, "scripts/docs_guard.py"], check=True)
    if args.examples:
        examples(mode)
