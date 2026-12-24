"""Verify fresh unlocked external MSRV consumer resolution outside the Meneau workspace."""
import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from workspace_common import ROOT, require


MAX_MSRV = (1, 89, 0)
ORDERED_FLOAT_CEILING = (5, 5, 0)
FORBIDDEN_CARGO_FLAGS = frozenset({"--locked", "--offline", "--frozen", "--ignore-rust-version"})


@dataclass(frozen=True)
class ConsumerProfile:
    slug: str
    edition: str
    resolver: str
    rust_version: str | None
    crate: str
    default_features: bool
    features: tuple[str, ...]
    expects_gpu: bool


PROFILES: tuple[ConsumerProfile, ...] = (
    ConsumerProfile(
        slug="ed2024-default",
        edition="2024",
        resolver="3",
        rust_version="1.89",
        crate="meneau",
        default_features=True,
        features=(),
        expects_gpu=True,
    ),
    ConsumerProfile(
        slug="ed2024-all-features",
        edition="2024",
        resolver="3",
        rust_version="1.89",
        crate="meneau",
        default_features=True,
        features=("devtools", "ui-testing", "automation", "asset-reload", "software"),
        expects_gpu=True,
    ),
    ConsumerProfile(
        slug="ed2024-minimal",
        edition="2024",
        resolver="3",
        rust_version="1.89",
        crate="meneau",
        default_features=False,
        features=(),
        expects_gpu=False,
    ),
    ConsumerProfile(
        slug="ed2024-software",
        edition="2024",
        resolver="3",
        rust_version="1.89",
        crate="meneau",
        default_features=False,
        features=("software",),
        expects_gpu=False,
    ),
    ConsumerProfile(
        slug="ed2021-resolver2",
        edition="2021",
        resolver="2",
        rust_version=None,
        crate="meneau",
        default_features=True,
        features=(),
        expects_gpu=True,
    ),
    ConsumerProfile(
        slug="ed2021-msrv",
        edition="2021",
        resolver="2",
        rust_version="1.89",
        crate="meneau",
        default_features=True,
        features=(),
        expects_gpu=True,
    ),
    ConsumerProfile(
        slug="ed2024-render-gpu",
        edition="2024",
        resolver="3",
        rust_version="1.89",
        crate="meneau-render",
        default_features=False,
        features=("gpu",),
        expects_gpu=True,
    ),
    ConsumerProfile(
        slug="ed2024-window",
        edition="2024",
        resolver="3",
        rust_version="1.89",
        crate="meneau-window",
        default_features=True,
        features=(),
        expects_gpu=True,
    ),
)
PROFILE_BY_SLUG = {profile.slug: profile for profile in PROFILES}


def parse_semver_tuple(raw: str) -> tuple[int, int, int]:
    match = re.match(r"^\s*(\d+)(?:\.(\d+))?(?:\.(\d+))?(?:[-+].*)?\s*$", str(raw))
    require(match is not None, f"invalid version string {raw!r}")
    major = int(match.group(1))
    minor = int(match.group(2) or 0)
    patch = int(match.group(3) or 0)
    return major, minor, patch


def resolve_toolchain(explicit: str | None = None, env: dict | None = None) -> str | None:
    source_env = os.environ if env is None else env
    raw = explicit if explicit is not None else source_env.get("RUSTUP_TOOLCHAIN")
    if raw is None:
        return "1.89"
    cleaned = raw.strip().lstrip("+")
    return cleaned or None


def assert_no_forbidden_flags(cmd: list[str]) -> None:
    for arg in cmd:
        flag = arg.split("=", 1)[0]
        require(flag not in FORBIDDEN_CARGO_FLAGS,
                f"forbidden flag {flag!r} in fresh MSRV consumer command: {cmd}")


def tool_cmd(binary: str, toolchain: str | None, *args: str) -> list[str]:
    cmd = [binary, f"+{toolchain}", *args] if toolchain else [binary, *args]
    if binary == "cargo":
        assert_no_forbidden_flags(cmd)
    return cmd


def clean_cargo_env(target_dir: Path, toolchain: str | None, base_env: dict | None = None) -> dict[str, str]:
    env = dict(os.environ if base_env is None else base_env)
    for inherited in ("CARGO", "RUSTC", "RUSTDOC", "CARGO_BUILD_TARGET_DIR"):
        env.pop(inherited, None)
    env["CARGO_TARGET_DIR"] = str(target_dir.resolve())
    if toolchain:
        env["RUSTUP_TOOLCHAIN"] = toolchain
    else:
        env.pop("RUSTUP_TOOLCHAIN", None)
    return env


def ensure_outside_workspace(path: Path, workspace_root: Path = ROOT) -> Path:
    resolved = Path(path).resolve()
    ws = Path(workspace_root).resolve()
    require(not resolved.is_relative_to(ws) and not ws.is_relative_to(resolved),
            f"MSRV consumer directory {resolved} must reside outside workspace {ws}")
    for ancestor in (resolved, *resolved.parents):
        require(not (ancestor / "Cargo.toml").exists(),
                f"ancestor {ancestor} contains Cargo.toml and would leak workspace inheritance")
        require(not (ancestor / "Cargo.lock").exists(),
                f"ancestor {ancestor} contains Cargo.lock and would contaminate fresh resolution")
    return resolved


def consumer_package_name(profile: ConsumerProfile) -> str:
    return f"meneau-msrv-consumer-{profile.slug}"


def render_consumer_manifest(profile: ConsumerProfile, workspace_root: Path = ROOT) -> str:
    crate_path = (Path(workspace_root).resolve() / "crates" / profile.crate).as_posix()
    rust_ver_line = f'rust-version = {json.dumps(profile.rust_version)}\n' if profile.rust_version else ""
    dep_fields = [f"path = {json.dumps(crate_path)}"]
    if not profile.default_features:
        dep_fields.append("default-features = false")
    if profile.features:
        dep_fields.append(f"features = {json.dumps(list(profile.features))}")
    dep_inline = "{ " + ", ".join(dep_fields) + " }"
    return (
        f"[package]\n"
        f"name = {json.dumps(consumer_package_name(profile))}\n"
        f'version = "0.0.0"\n'
        f"edition = {json.dumps(profile.edition)}\n"
        f"{rust_ver_line}\n"
        f"[workspace]\n"
        f"resolver = {json.dumps(profile.resolver)}\n\n"
        f"[dependencies]\n"
        f"{profile.crate} = {dep_inline}\n"
    )


def prepare_consumer(base_dir: Path, profile: ConsumerProfile, workspace_root: Path = ROOT) -> Path:
    ensure_outside_workspace(base_dir, workspace_root)
    case_dir = Path(base_dir).resolve() / profile.slug
    require(not case_dir.exists(), f"consumer directory already exists: {case_dir}")
    src_dir = case_dir / "src"
    src_dir.mkdir(parents=True, exist_ok=False)
    manifest_path = case_dir / "Cargo.toml"
    manifest_path.write_text(render_consumer_manifest(profile, workspace_root), encoding="utf-8")
    crate_ident = profile.crate.replace("-", "_")
    (src_dir / "main.rs").write_text(f"use {crate_ident} as _;\n\nfn main() {{}}\n", encoding="utf-8")
    require(not (case_dir / "Cargo.lock").exists(), "fresh consumer must not start with Cargo.lock")
    require(not (case_dir / ".cargo").exists(), "fresh consumer must not inherit local .cargo config")
    return case_dir


def inspect_rustc(toolchain: str | None, env: dict[str, str], cwd: Path) -> tuple[str, tuple[int, int, int]]:
    output = subprocess.check_output(
        tool_cmd("rustc", toolchain, "-vV"),
        cwd=cwd,
        env=env,
        text=True,
    )
    host_match = re.search(r"(?m)^host:\s*(\S+)\s*$", output)
    release_match = re.search(r"(?m)^release:\s*(\S+)\s*$", output)
    require(host_match is not None and release_match is not None,
            f"unable to parse rustc -vV output:\n{output}")
    host = host_match.group(1)
    release = parse_semver_tuple(release_match.group(1))
    if toolchain and toolchain.startswith("1.89"):
        require((release[0], release[1]) == (1, 89),
                f"expected Rust 1.89.x toolchain for {toolchain!r}, got {release_match.group(1)}")
    return host, release


def validate_tree_output(tree_text: str, profile: ConsumerProfile) -> list[str]:
    ordered_versions = []
    for line in tree_text.splitlines():
        tokens = line.strip().split()
        if len(tokens) >= 2 and tokens[0] == "ordered-float" and tokens[1].startswith("v"):
            raw_ver = tokens[1][1:]
            require(parse_semver_tuple(raw_ver) < ORDERED_FLOAT_CEILING,
                    f"{profile.slug}: cargo tree resolved ordered-float {raw_ver} (>= 5.5.0)")
            ordered_versions.append(raw_ver)
    if profile.expects_gpu:
        require(len(ordered_versions) > 0,
                f"{profile.slug}: expected ordered-float in active GPU cargo tree")
    return sorted(set(ordered_versions))


def validate_resolved_metadata(
    metadata: dict,
    consumer_name: str,
    *,
    max_msrv: tuple[int, int, int] = MAX_MSRV,
    expect_ordered_float: bool = False,
) -> dict:
    packages = {pkg["id"]: pkg for pkg in metadata.get("packages", [])}
    nodes = {node["id"]: node for node in metadata.get("resolve", {}).get("nodes", [])}
    roots = [pkg_id for pkg_id, pkg in packages.items() if pkg.get("name") == consumer_name]
    require(len(roots) == 1 and roots[0] in nodes,
            f"missing consumer root {consumer_name!r} in resolved metadata")

    reachable = set()
    todo = [roots[0]]
    while todo:
        current = todo.pop()
        if current in reachable:
            continue
        reachable.add(current)
        node = nodes.get(current)
        require(node is not None, f"missing resolve node {current}")
        for dep in node.get("deps", []):
            dep_kinds = dep.get("dep_kinds", [])
            if dep_kinds and all(item.get("kind") == "dev" for item in dep_kinds):
                continue
            todo.append(dep["pkg"])

    ordered_float_versions = set()
    for pkg_id in sorted(reachable):
        pkg = packages[pkg_id]
        name = pkg["name"]
        version = pkg["version"]
        rust_ver = pkg.get("rust_version")
        if rust_ver:
            parsed_rv = parse_semver_tuple(rust_ver)
            require(parsed_rv <= max_msrv,
                    f"{consumer_name}: {name} {version} declares rust-version {rust_ver} > "
                    f"{max_msrv[0]}.{max_msrv[1]}.{max_msrv[2]}")
        if name == "ordered-float":
            parsed_ver = parse_semver_tuple(version)
            require(parsed_ver < ORDERED_FLOAT_CEILING,
                    f"{consumer_name}: ordered-float resolved to {version} (>= 5.5.0 breaks Rust 1.89)")
            ordered_float_versions.add(version)

    if expect_ordered_float:
        require(len(ordered_float_versions) > 0,
                f"{consumer_name}: expected ordered-float < 5.5 in active GPU dependency graph")

    return {
        "consumer": consumer_name,
        "packages": len(reachable),
        "ordered_float": sorted(ordered_float_versions),
    }


def select_profiles(selection: str) -> list[ConsumerProfile]:
    if selection == "all":
        return list(PROFILES)
    names = [part.strip() for part in selection.split(",") if part.strip()]
    require(len(names) > 0, "no consumer profiles selected")
    unknown = [name for name in names if name not in PROFILE_BY_SLUG]
    require(not unknown, f"unknown consumer profiles: {unknown}")
    return [PROFILE_BY_SLUG[name] for name in names]


def run_consumer_suite(
    *,
    toolchain: str | None = None,
    metadata_only: bool = False,
    profiles: list[ConsumerProfile] | None = None,
    workspace_root: Path = ROOT,
) -> list[dict]:
    selected = list(PROFILES) if profiles is None else list(profiles)
    require(len(selected) > 0, "at least one consumer profile is required")
    ws_lock = (Path(workspace_root) / "Cargo.lock").read_bytes()

    with tempfile.TemporaryDirectory(prefix="meneau-msrv-consumer-") as raw_tmp:
        temp_root = ensure_outside_workspace(Path(raw_tmp), workspace_root)
        target_dir = temp_root / "target"
        env = clean_cargo_env(target_dir, toolchain)
        host_triple, rustc_ver = inspect_rustc(toolchain, env, temp_root)
        results = []

        for profile in selected:
            case_dir = prepare_consumer(temp_root, profile, workspace_root)
            manifest_path = str(case_dir / "Cargo.toml")
            lock_path = case_dir / "Cargo.lock"
            require(not lock_path.exists(), f"{profile.slug}: Cargo.lock existed before fresh resolution")

            if not metadata_only:
                subprocess.run(
                    tool_cmd("cargo", toolchain, "check", "--manifest-path", manifest_path),
                    cwd=case_dir,
                    env=env,
                    check=True,
                )

            tree_out = subprocess.check_output(
                tool_cmd(
                    "cargo",
                    toolchain,
                    "tree",
                    "--manifest-path",
                    manifest_path,
                    "--target",
                    host_triple,
                    "-e",
                    "normal,build",
                    "--prefix",
                    "none",
                    "--color",
                    "never",
                ),
                cwd=case_dir,
                env=env,
                text=True,
            )
            tree_ordered = validate_tree_output(tree_out, profile)

            meta_out = subprocess.check_output(
                tool_cmd(
                    "cargo",
                    toolchain,
                    "metadata",
                    "--format-version",
                    "1",
                    "--filter-platform",
                    host_triple,
                    "--manifest-path",
                    manifest_path,
                ),
                cwd=case_dir,
                env=env,
                text=True,
            )
            require(lock_path.is_file(), f"{profile.slug}: Cargo did not generate a fresh Cargo.lock")
            require(lock_path.read_bytes() != ws_lock,
                    f"{profile.slug}: consumer Cargo.lock unexpectedly matches workspace Cargo.lock")

            summary = validate_resolved_metadata(
                json.loads(meta_out),
                consumer_package_name(profile),
                max_msrv=MAX_MSRV,
                expect_ordered_float=profile.expects_gpu,
            )
            require(summary["ordered_float"] == tree_ordered,
                    f"{profile.slug}: cargo tree / metadata ordered-float mismatch")
            summary["profile"] = profile.slug
            summary["edition"] = profile.edition
            summary["resolver"] = profile.resolver
            summary["host"] = host_triple
            summary["rustc"] = ".".join(map(str, rustc_ver))
            results.append(summary)
            of_note = f", ordered-float={summary['ordered_float']}" if summary["ordered_float"] else ""
            mode_note = "metadata+tree" if metadata_only else "check+tree+metadata"
            print(
                f"MSRV consumer [{profile.slug}] (edition {profile.edition}, resolver {profile.resolver}, "
                f"{mode_note}): {summary['packages']} active packages OK{of_note}",
                flush=True,
            )
        return results


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--toolchain",
        default=None,
        help="rustup toolchain name (defaults to $RUSTUP_TOOLCHAIN or 1.89)",
    )
    parser.add_argument(
        "--metadata-only",
        action="store_true",
        help="verify fresh unlocked dependency resolution, tree, and MSRV ceilings without full compilation",
    )
    parser.add_argument(
        "--profiles",
        default="all",
        help=f"comma-separated consumer profiles or 'all' ({', '.join(PROFILE_BY_SLUG)})",
    )
    args = parser.parse_args(argv)
    toolchain = resolve_toolchain(args.toolchain)
    selected = select_profiles(args.profiles)
    results = run_consumer_suite(
        toolchain=toolchain,
        metadata_only=args.metadata_only,
        profiles=selected,
    )
    print(f"Verified {len(results)} fresh unlocked MSRV consumer profiles outside {ROOT}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
