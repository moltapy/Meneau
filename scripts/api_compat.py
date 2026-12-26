"""Review the 0.4 surface and run historical applications against today's facade."""

import argparse
import difflib
import hashlib
import json
from itertools import islice
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
API = ROOT / "docs/api/0.4"
POLICY = tomllib.loads((API / "policy.toml").read_text(encoding="utf-8"))
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
WORK = ROOT / "target/api-compat"


def levels(policy):
    result = {}
    for key in ("stable", "experimental"):
        for module, names in policy[key].items():
            for name in names:
                path = f"{module}::{name}"
                if path in result:
                    raise ValueError(f"Duplicate API classification for {path}")
                result[path] = key
    return result


LEVELS = levels(POLICY)


def level(path):
    return LEVELS.get(path, "advanced")


def workspace(root):
    manifest = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]
    if manifest["package"]["rust-version"] != POLICY["msrv"]:
        raise ValueError("The minimum Rust version changed. Review the compatibility policy.")
    result = {}
    for member in manifest["members"]:
        data = tomllib.loads((root / member / "Cargo.toml").read_text(encoding="utf-8"))
        result[data["package"]["name"]] = data.get("features", {})
    return result


def archive(rev, paths, destination):
    if not re.fullmatch("[0-9a-f]{40}", rev):
        raise ValueError("Use a full commit hash for an API reference")
    with tempfile.TemporaryFile() as data:
        subprocess.run(["git", "archive", "--format=zip", rev, "--", *paths],
                       cwd=ROOT, stdout=data, check=True)
        with zipfile.ZipFile(data) as snapshot:
            snapshot.extractall(destination)


def capture(cmd, cwd=ROOT):
    return subprocess.check_output(cmd, cwd=cwd, encoding="utf-8")


def compare(name, old, new):
    if old == new:
        return
    diff = difflib.unified_diff(old.splitlines(), new.splitlines(), "baseline/" + name,
                                "current/" + name, lineterm="")
    print("\n".join(islice(diff, 100)), file=sys.stderr)
    raise ValueError(f"{name} changed. Review the diff before recording an update.")


def record_or_check(path, content, record):
    if record:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8", newline="\n")
    else:
        compare(path.name, path.read_text(encoding="utf-8"), content)


def consumers(record):
    # Use distinct Cargo package IDs so Windows never relinks a test executable
    # just run by another version. The original Rust sources stay byte-for-byte intact.
    with tempfile.TemporaryDirectory(dir=WORK) as directory:
        base = Path(directory)
        for revision in POLICY["clients"]:
            archive(revision, ["docs/portal/programs", "docs/portal/cards.rs"], base / revision)
            old = base / revision / "docs/portal/programs"
            project = base / revision / "client"
            bins = project / "src/bin"
            bins.mkdir(parents=True)
            manifest = (old / "Cargo.toml").read_text(encoding="utf-8")
            path = json.dumps((ROOT / "crates/meneau").as_posix(), ensure_ascii=False)
            manifest = manifest.replace('"../Meneau/crates/meneau"', path)
            manifest = manifest.replace('name = "meneau-lab"', f'name = "meneau-lab-{revision[:7]}"')
            (project / "examples").mkdir()
            shutil.copyfile(old.parent / "cards.rs", project / "examples/cards.rs")
            (project / "Cargo.toml").write_text(manifest, encoding="utf-8")
            shutil.copyfile(ROOT / "Cargo.lock", project / "Cargo.lock")
            programs = sorted(old.glob("*.rs"))
            if not programs or path not in manifest:
                raise ValueError(f"Missing archived application sources at {revision}")
            for source in programs:
                shutil.copyfile(source, bins / source.name)
            env = dict(os.environ, CARGO_TARGET_DIR=str(TARGET))
            print(f"Testing {len(programs)} archived programs at {revision[:7]}", flush=True)
            subprocess.run(["cargo", "test", "--offline", "--bins", "--examples", "--quiet"],
                           cwd=project, env=env, check=True)
        shutil.copyfile(API / "consumer.rs", bins / "contract.rs")
        out = base / "frames"
        out.mkdir()
        subprocess.run(["cargo", "run", "--locked", "--offline", "--bin", "contract",
                        "--", str(out)], cwd=project, env=env, check=True)
        # Only compare pixels on the reference target. Behavior runs everywhere.
        if reference_host():
            for mode in ("light", "dark"):
                digest = hashlib.sha256((out / f"{mode}.rgba").read_bytes()).hexdigest()
                actual = WORK / f"{mode}.png"
                shutil.copyfile(out / actual.name, actual)
                record_or_check(API / f"{mode}.sha256", digest + "\n", record)
                if record:
                    shutil.copyfile(actual, API / actual.name)
            print("Default light and dark frames", "recorded" if record else "verified")


def reference_host():
    return "host: " + POLICY["target"] in capture(["rustc", "-vV"]).splitlines()


def tool(name, pin):
    exe = shutil.which(name)
    if not exe or capture([exe, "--version"]).strip().split()[-1] != POLICY[pin]:
        raise ValueError(f"Install {name} {POLICY[pin]} and add it to PATH")
    return exe


def rustdoc(root, target, profile):
    env = dict(os.environ, CARGO_TARGET_DIR=str(target),
               RUSTDOCFLAGS="-Z unstable-options --output-format json")
    flags = {"full": ["--all-features"], "default": [], "minimal": ["--no-default-features"]}
    subprocess.run(["cargo", "+" + POLICY["toolchain"], "doc", "--no-deps", "--lib",
                    "--workspace", "--locked", "--offline", *flags[profile]], cwd=root,
                   env=env, check=True)
    return target / "doc"


def audit_items(package, data):
    # Trait members may have inherited visibility. Private items are absent from
    # rustdoc's public JSON. Skip synthesized entries for external dependencies.
    for item in data["index"].values():
        if item["crate_id"] != 0:
            continue
        name = f"{package}::{item['name']}"
        if item["visibility"] == "public" and "enum" in item["inner"]:
            if "non_exhaustive" not in item["attrs"]:
                raise ValueError(f"Public enum needs non_exhaustive: {name}")
        dep = item["deprecation"]
        if dep is not None:
            if not re.fullmatch(r"\d+\.\d+\.\d+", dep.get("since") or "") or not (dep.get("note") or "").strip():
                raise ValueError(f"Deprecation requires since and migration note: {name}")


def inventory(doc, packages, record):
    exe = tool("cargo-public-api", "public_api")
    directory = API / "surface"
    names = {name + ".txt" for name in packages}
    if not record and names != {p.name for p in directory.glob("*.txt")}:
        raise ValueError("Public crate list changed")
    for package in sorted(packages):
        path = doc / (package.replace("-", "_") + ".json")
        audit_items(package, json.loads(path.read_text(encoding="utf-8")))
        output = capture([exe, "--rustdoc-json", str(path), "--color=never", "-ss"])
        if not output.startswith("pub mod "):
            raise ValueError(f"Unexpected API listing for {package}")
        # Shared re-exports can repeat identical signatures. Keep each distinct line.
        content = "\n".join(sorted(set(output.splitlines()))) + "\n"
        record_or_check(directory / f"{package}.txt", content, record)
        print(f"{package:22} {len(set(output.splitlines())):5} surface entries")
    record_or_check(API / "features.json", json.dumps(packages, indent=2, sort_keys=True)
                    + "\n", record)


def compare_packages(previous, current):
    removed = previous.keys() - current.keys()
    if removed:
        raise ValueError(f"Removed crates: {sorted(removed)}")
    for name, old in previous.items():
        removed = old.keys() - current[name].keys()
        if removed:
            raise ValueError(f"{name} removed features: {sorted(removed)}")


def semver_command(exe, original, current):
    return [exe, "semver-checks", "--release-type", "patch", "--baseline-rustdoc",
            str(original), "--current-rustdoc", str(current)]


def detector_test(exe, original, broken):
    """Prove that a missing method fails this exact version of the detector."""
    data = json.loads(original.read_text(encoding="utf-8"))
    method, = [item for item in data["index"].values()
               if item["crate_id"] == 0 and item["name"] == "title"
               and "function" in item["inner"] and item["visibility"] == "public"]
    method["name"] = "removed_title"
    broken.write_text(json.dumps(data), encoding="utf-8")
    run = subprocess.run(semver_command(exe, original, broken), capture_output=True)
    output = run.stdout + run.stderr
    if not run.returncode or b"inherent_method_missing" not in output or b"title" not in output:
        raise ValueError("SemVer check failed its Text::title removal test")
    print("Detector rejected the synthetic Text::title removal")


def semver(current, profiles, fetch):
    exe = tool("cargo-semver-checks", "semver_checks")
    with tempfile.TemporaryDirectory(dir=WORK) as directory:
        base = Path(directory)
        archive(POLICY["baseline"], ["Cargo.toml", "Cargo.lock", "crates"], base)
        if fetch:
            subprocess.run(["cargo", "+" + POLICY["toolchain"], "fetch", "--locked"],
                           cwd=base, check=True)
        previous = workspace(base)
        compare_packages(previous, current)
        for profile in profiles:
            old = rustdoc(base, WORK / "old", profile)
            new = rustdoc(ROOT, WORK / "new", profile)
            for package in sorted(previous):
                filename = package.replace("-", "_") + ".json"
                audit_items(package, json.loads((new / filename).read_text(encoding="utf-8")))
                print(f"Checking {profile} {package}", flush=True)
                subprocess.run(semver_command(exe, old / filename, new / filename), check=True)
            if profile == "full":
                detector_test(exe, old / "meneau_widgets.json", base / "removed_method.json")
            print(f"{len(previous)} {profile} crates passed against {POLICY['baseline'][:7]}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("check", choices=["surface", "semver", "consumers"])
    parser.add_argument("--fetch", action="store_true", help="Cache dependencies for the pinned baseline")
    parser.add_argument("--record", action="store_true", help="Replace reviewed reference snapshots")
    args = parser.parse_args()
    if args.record and (os.environ.get("CI") or args.check == "semver" or not reference_host()):
        parser.error("Snapshots can only be recorded locally on the reference host")
    WORK.mkdir(parents=True, exist_ok=True)
    packages = workspace(ROOT)
    if args.check == "consumers":
        consumers(args.record)
    elif args.check == "semver":
        semver(packages, ["minimal", "default", "full"], args.fetch)
    elif reference_host():
        inventory(rustdoc(ROOT, WORK / "new", "full"), packages, args.record)
    else:
        parser.error("The readable inventory is pinned to " + POLICY["target"])


if __name__ == "__main__":
    main()
