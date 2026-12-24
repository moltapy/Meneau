"""Measure workspace costs in a disposable source copy. Requires psutil."""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import time

import psutil

ROOT = Path(__file__).resolve().parents[1]


def measure(root, *args):
    env = {**os.environ, "CARGO_TARGET_DIR": str(root / "target"), "CARGO_INCREMENTAL": "1"}
    env.pop("CARGO_PROFILE_DEV_DEBUG", None)
    start = time.perf_counter()
    child = subprocess.Popen(["cargo", *args, "--locked"], cwd=root, env=env)
    process = psutil.Process(child.pid)
    peak = 0
    while child.poll() is None:
        try:
            group = [process, *process.children(recursive=True)]
        except psutil.NoSuchProcess:
            break
        rss = 0
        for p in group:
            try:
                rss += p.memory_info().rss
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                continue
        peak = max(peak, rss)
        time.sleep(0.05)
    if child.wait():
        raise subprocess.CalledProcessError(child.returncode, child.args)
    return {"seconds": round(time.perf_counter() - start, 3), "peak_tree_rss_bytes": peak}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/build-budget.json")
    parser.add_argument("--baseline", type=Path)
    args = parser.parse_args()
    result = {"os": platform.system(), "machine": platform.machine(),
              "rustc": subprocess.check_output(["rustc", "-V"], text=True).strip()}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output.parent) as temp:
        root = Path(temp).resolve()
        for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
            shutil.copyfile(ROOT / name, root / name)
        shutil.copytree(ROOT / "crates", root / "crates", ignore=shutil.ignore_patterns("meneau-ui"))
        for profile, flags in (("debug", []), ("release", ["--release"])):
            result[profile] = measure(root, "build", "--workspace", *flags)
        for example in ("minimal", "workbench"):
            measure(root, "build", "-p", "meneau", "--release", "--example", example)
            binary = example + (".exe" if os.name == "nt" else "")
            result[example] = {"bytes": (root / "target/release/examples" / binary).stat().st_size}
        cmd = ("build", "-p", "meneau", "--example", "workbench")
        measure(root, *cmd)
        path = root / "crates/meneau/examples/workbench.rs"
        source = path.read_text(encoding="utf-8")
        if '"Workbench"' not in source:
            raise ValueError("missing benchmark title")
        path.write_text(source.replace('"Workbench"', '"Workbench (edited)"', 1), encoding="utf-8")
        result["incremental"] = measure(root, *cmd)
        result["check"] = measure(root, "check", "--workspace")
    if args.baseline:
        old = json.loads(args.baseline.read_text(encoding="utf-8"))
        result["delta_percent"] = {
            name: {k: round(100 * (v / old[name][k] - 1), 2) for k, v in entry.items() if old[name][k]}
            for name, entry in result.items() if isinstance(entry, dict)
        }
    report = json.dumps(result, indent=2)
    args.output.write_text(report + "\n", encoding="utf-8")
    print(report)


if __name__ == "__main__":
    main()
