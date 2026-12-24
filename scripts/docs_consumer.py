"""Compile complete Markdown programs as independent, feature-scoped facade consumers."""
from collections import defaultdict
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from docs_guard import PROFILES, ROOT, sources


def group_examples(examples):
    # Keep all source locations for diagnostics even when translations share a binary.
    groups = defaultdict(lambda: defaultdict(list))
    for example in examples:
        groups[example.profile][example.code].append(example)
    return groups


def prepare(folder, profile, programs):
    root = Path(os.environ.get("MENEAU_DOC_SOURCE", ROOT))
    default, features = PROFILES[profile]
    manifest = folder / "Cargo.toml"
    bins = folder / "src/bin"
    bins.mkdir(parents=True)
    manifest.write_text(f"""[package]
name = "docs-{profile}"
version = "0.0.0"
edition = "2024"

[workspace]

[dependencies.meneau]
path = {json.dumps((root / 'crates/meneau').as_posix())}
default-features = {json.dumps(default)}
features = {json.dumps(features)}
""", encoding="utf8")
    manifest.with_name("Cargo.lock").write_bytes((root / "Cargo.lock").read_bytes())
    locations = {}
    for number, (code, origins) in enumerate(programs.items()):
        # Translations can have the same example ID but distinct string literals.
        name = f"ex{number}_" + origins[0].name.replace("-", "_")
        (bins / (name + ".rs")).write_text(code, encoding="utf8")
        locations[name] = origins
    return manifest, locations


def check_group(folder, profile, programs, target):
    manifest, locations = prepare(folder, profile, programs)
    result = subprocess.run(
        ["cargo", "check", "--offline", "--bins", "--keep-going", "--manifest-path", str(manifest),
         "--message-format=json", "--quiet"],
        cwd=ROOT, env={**os.environ, "CARGO_TARGET_DIR": str(target)},
        stdout=subprocess.PIPE, encoding="utf8",
    )
    checked = set()
    for line in result.stdout.splitlines():
        event = json.loads(line)
        name = event.get("target", {}).get("name")
        if event["reason"] == "compiler-artifact" and "bin" in event["target"]["kind"]:
            checked.add(name)
        if event["reason"] != "compiler-message":
            continue
        diagnostic = event["message"]
        offset = next((s["line_start"] - 1 for s in diagnostic["spans"] if s["is_primary"]), 0)
        for origin in locations.get(name, []):
            print(f"{origin.path.relative_to(ROOT)}:{origin.line + offset} [{profile}/{origin.name}]",
                  file=sys.stderr)
        print(diagnostic["rendered"], file=sys.stderr)
    missing = locations.keys() - checked
    if result.returncode or missing:
        print(f"{profile}: failed or unchecked binaries: {sorted(missing)}", file=sys.stderr)
        return False
    print(f"{profile}: {len(locations)} binaries checked", flush=True)
    return True


def compile_examples(examples):
    groups = group_examples(examples)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    base = target / "docs-consumers"
    base.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=base) as tmp:
        failures = [profile for profile, programs in sorted(groups.items())
                    if not check_group(Path(tmp) / profile, profile, programs, target)]
    if failures:
        raise SystemExit(f"Rust documentation consumers failed: {', '.join(failures)}")
    print(f"{len(examples)} marked Rust examples, {sum(map(len, groups.values()))} unique binaries, "
          f"{len(groups)} feature profiles")


if __name__ == "__main__":
    compile_examples([x for page in sources().values() for x in page.examples])
