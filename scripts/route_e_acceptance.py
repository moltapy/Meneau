"""Run RFC-0406 probes locally. A missing reference display never counts as a pass."""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
TESTS = {
    1: ("hover_and_retried_damage_match_full_reference",),
    2: ("scroll_and_blink_counters", "caret_and_region_positions"),
    3: ("bounded_notifier", "route_selection_and_viewport_updates"),
    4: ("scroll_and_blink_counters", "single_line_and_atomic_bulk_replacement"),
    5: ("synchronized_regions_do_not_project_other_documents", "concurrent_views_and_undo_keep_the_same_text_in_view"),
    6: ("virtual_table_is_bounded",),
    7: ("preview_lifetime_does_not_replace_main_nodes", "pending_rollback_and_transfer"),
    8: ("keyed_reorder_and_remount",),
    9: ("lifetimes_and_receipts",),
    10: ("hover_and_retried_damage_match_full_reference", "hover_focus_and_intervening_damage"),
    11: ("viewport_composition_and_recovery",),
}
FRAME = re.compile(
    r"Window (\d+) samples (\d+) P50 (\d+) P95 (\d+) P99 (\d+) max (\d+) us, "
    r"steady view calls (\d+), prepares (\d+)"
)


def run(*args):
    print("cargo", *args, flush=True)
    result = subprocess.run(["cargo", *args], cwd=ROOT, stdout=subprocess.PIPE,
                            text=True, encoding="utf-8", errors="replace", timeout=1200)
    print(result.stdout, end="")
    result.check_returncode()
    return result.stdout


def cadence(log, reference):
    frames = {}
    refresh = {key: int(rate or 0) for key, rate in re.findall(
        r"Window (\d+) refresh (?:Some\((\d+)\)|None) mHz", log)}
    for row in FRAME.findall(log):
        frames[row[0]] = dict(zip(
            ("samples", "p50_us", "p95_us", "p99_us", "max_us", "steady_view_calls", "prepares"),
            map(int, row[1:]), strict=True))
        frames[row[0]]["refresh_millihertz"] = refresh.get(row[0], 0)
    adapter = next((line[8:] for line in log.splitlines() if line.startswith("Adapter ")), "")
    valid = set(frames) == {"1", "2"} and all(f["samples"] >= 240 for f in frames.values())
    matched = bool(reference and reference == adapter and
                   adapter.endswith(("DiscreteGpu", "IntegratedGpu")))
    qualified = valid and matched and all(f["refresh_millihertz"] >= 120000 for f in frames.values())
    within = valid and all(f["p99_us"] <= 8330 for f in frames.values())
    return {"adapter": adapter, "windows": frames, "reference_matched": matched,
            "qualified_display_run": qualified, "within_budget": within,
            "zero_projection": valid and all(f["steady_view_calls"] == 0 for f in frames.values())}


def phase4_entry(checks):
    """The development exception never changes a measurement or the release result."""
    if set(checks) != {str(i) for i in range(1, 13)} or any(
            checks[str(i)] is not True for i in range(1, 12)):
        return "BLOCKED"
    if checks["12"] is True:
        return "PASS"
    return "CONDITIONAL" if checks["12"] is False else "BLOCKED"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-adapter", help="Exact predesignated adapter, backend and device type")
    parser.add_argument("--positions", help="Optional physical desktop positions: x1,y1;x2,y2")
    parser.add_argument("--output", type=Path, default=ROOT / "target/route-e-acceptance.json")
    parser.add_argument("--development", action="store_true",
                        help="Exit by Phase 4 entry status only. The full report stays strict.")
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    report = {"started_utc": datetime.now(timezone.utc).isoformat(),
              "revision": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
              "status": "INCOMPLETE", "phase4_entry": "BLOCKED"}
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    base = ("test", "--locked", "--color", "never")
    log = run(*base, "-p", "meneau-kernel", "-p", "meneau-window", "-p", "meneau-editor", "--lib", "--tests")
    log += run(*base, "-p", "meneau", "--test", "route_e", "--example", "editor",
               "--example", "workbench", "--example", "gpu_studio", "--", "--include-ignored", "--show-output")
    passed = {name.rsplit("::", 1)[-1] for name in re.findall(r"^test (\S+) \.\.\. ok$", log, re.M)}
    checks = {str(k): all(test in passed for test in names) for k, names in TESTS.items()}

    def native(example, *flags):
        return run("run", "--locked", "--release", "-p", "meneau", "--example", example, "--", *flags)

    workbench = native("workbench", "--smoke")
    checks["7"] &= all(f"Presented WindowKey({k})" in workbench for k in (1, 2))
    tray = native("workbench", "--tray-smoke")
    checks["9"] &= "Tray live with zero windows" in tray and "Reopened main window" in tray
    short = native("editor", "--smoke")
    long_line = native("editor", "--smoke", "--long")
    checks["4"] &= short.count("100000 logical lines") == 2 and long_line.count("1 logical lines, 1 reads") == 2
    recovery = native("gpu_studio", "--smoke")
    checks["11"] &= all(re.search(rf"Window {k} generation 2 frames \d+ loss 1 ", recovery)
                        is not None for k in (1, 2))
    flags = ["--measure"]
    if args.positions is not None:
        flags.append(f"--positions={args.positions}")
        report["requested_positions"] = args.positions
    perf = cadence(native("gpu_studio", *flags), args.reference_adapter)
    checks["3"] &= perf["zero_projection"]
    checks["12"] = perf["qualified_display_run"] and perf["within_budget"]
    report.update(checks=checks, cadence=perf, phase4_entry=phase4_entry(checks),
                  status="PASS" if all(checks.values()) else "NO-GO")
    summary = json.dumps(report, indent=2)
    args.output.write_text(summary + "\n", encoding="utf-8")
    print(summary)
    if args.development:
        return 0 if report["phase4_entry"] in ("PASS", "CONDITIONAL") else 1
    return 0 if all(checks.values()) else 1


if __name__ == "__main__":
    sys.exit(main())
