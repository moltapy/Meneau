"""Capture real runtime assets, or audit the archive without launching Rust."""
import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from PIL import Image, ImageDraw, ImageFont, PngImagePlugin
from workspace_common import ROOT, atomic, exclusive, production_fingerprint, require

OUT = ROOT / "target/site-capture"
ASSETS = ROOT / "site/assets"
REPORTS = ["reports/pixel-only.html", "reports/semantic-only.html"]
DIFF = ["diff-baseline.png", "diff-actual.png", "diff-heatmap.png"]
SIZES = {
    "inspector-10k.png": (1152, 680),
    "controlled-document-100k.png": (1080, 640),
    "automation.png": (640, 480),
    **dict.fromkeys(REPORTS + DIFF, (44, 28)),
    "light.png": (1152, 600), "dark.png": (1152, 600), "og-card.png": (1200, 630),
}
MANIFEST = "demo-evidence.json"
COMMANDS = {
    "incremental_inspector": "run -p meneau --features devtools --example incremental_inspector -- --nodes 10000 --capture target/site-capture/inspector",
    "controlled_document": "run -p meneau --example controlled_document -- --capture target/site-capture/document",
    "automation_fixture": "build -p meneau --no-default-features --features automation,ui-testing,ui-editing --example automation_fixture",
    "html_report": "test -p meneau --no-default-features --features ui-testing --test html_report -- --test-threads=1 --show-output",
    "gallery": "run -p meneau-render --no-default-features --features software --example gallery -- target/site-capture/notebook",
}
RPC = [
    ("query_semantic_tree", {}),
    ("find", {"key": "editor"}),
    ("type_ime", {"key": "editor", "text": "中文"}),
    ("click", {"key": "increment"}),
    ("assert_text", {"key": "editor", "expected": "中文"}),
    ("assert_text", {"key": "increment", "expected": "1"}),
    ("assert_frame_report", {"expected": {"full_scene_clones": 0}}),
    ("screenshot_png", {}),
]


def read(path):
    return json.loads(path.read_text(encoding="utf8"))


def sha(path):
    data = path.read_bytes()
    if path.suffix in (".html", ".json"):
        # Text travels through Git checkouts with different EOL policies.
        data = data.replace(b"\r\n", b"\n")
    return hashlib.sha256(data).hexdigest()


def canonical_metrics_sha(metrics_obj):
    raw = json.dumps(metrics_obj, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


def save_png_with_metrics(image, path, metrics_obj):
    info = PngImagePlugin.PngInfo()
    info.add_text("meneau-metrics-sha256", canonical_metrics_sha(metrics_obj))
    image.save(path, format="PNG", pnginfo=info)


def source():
    inputs = ["scripts/gallery.py", "crates/meneau-render/examples/gallery.rs",
              "crates/meneau/tests/html_report.rs"]
    inputs.extend("crates/meneau/examples/" + name + ".rs" for name in
                  ("controlled_document", "incremental_inspector", "automation_fixture", "support/capture"))
    production = production_fingerprint()
    digest = hashlib.sha256(production.encode())
    for name in inputs:
        digest.update(name.encode() + b"\0" + (ROOT / name).read_bytes().replace(b"\r\n", b"\n"))
    return production, digest.hexdigest()


def command(example):
    verb, *args = COMMANDS[example].split()
    return ["cargo", verb, "--locked", "--offline", *args]


def run(args, **kwargs):
    return subprocess.run(args, cwd=ROOT, timeout=600, check=True, **kwargs)


def automation(path):
    run(command("automation_fixture"))
    target = ROOT / os.environ.get("CARGO_TARGET_DIR", "target")
    exe = target / "debug/examples" / ("automation_fixture.exe" if os.name == "nt" else "automation_fixture")
    for args in ([], ["--unbound"]):
        require(json.loads(run([exe, *args], capture_output=True).stdout) == {"bound": False},
                "unexpected automation binding")
    requests = [dict(jsonrpc="2.0", id=i, method=m, params=p) for i, (m, p) in enumerate(RPC, 1)]
    data = "".join(json.dumps(req) + "\n" for req in requests).encode()
    lines = run([exe, "--stdio"], input=data, capture_output=True).stdout.splitlines()
    results = []
    for request, line in zip(requests, lines, strict=True):
        reply = json.loads(line)
        require(reply.get("id") == request["id"] and "result" in reply and "error" not in reply,
                "fixture RPC failed " + request["method"])
        results.append(reply["result"])
    nodes = results[0]["nodes"]
    require({"editor", "increment"} <= {n["key"] for n in nodes}, "missing semantic targets")
    require(all(v["committed"] is True for v in results[2:4]), "uncommitted input")
    require(results[4:6] == [True, True], "text assertion failed")
    metrics = dict(methods=[m for m, _ in RPC], nodes=len(nodes), frame_report=results[6],
                   transport="--stdio", bound_by_default=False)
    raw_png = base64.b64decode(results[7]["png"], validate=True)
    with Image.open(io.BytesIO(raw_png), formats=["PNG"]) as image:
        save_png_with_metrics(image, path, metrics)
    return metrics


def report(path):
    text = path.read_text(encoding="utf8")
    require(not re.search(r"<(?:script|iframe|link|object|embed)|https?:|@import|url\s*\(|\son\w+\s*=", text, re.I),
            "active or external report content")
    for marker in ("FrameReport", "SceneCommand diff", "A11yTree diff", "DPI", "maximum channel error",
                   "Pixel diff heatmap", "default-src 'none'"):
        require(marker in text, "missing report section " + marker)
    images = re.findall(r'src="data:image/png;base64,([^"]+)"', text)
    require(len(images) == 3 and text.count("src=") == 3, "expected three inline PNGs")
    raw = [base64.b64decode(data, validate=True) for data in images]
    pixels = []
    for data in raw:
        with Image.open(io.BytesIO(data), formats=["PNG"]) as image:
            require(image.size == (44, 28), "wrong report dimensions")
            pixels.append(image.convert("RGBA").tobytes())
    changed = sum(pixels[0][i:i+4] != pixels[1][i:i+4] for i in range(0, len(pixels[0]), 4))
    semantic = int(path.name.endswith("semantic-only.html"))
    require(changed == (0 if semantic else 1232) and f"{changed} changed pixels" in text
            and f"{semantic} semantic changes" in text, "report differences do not match fixture")
    if semantic:
        require("&lt;script&gt;&amp;{{heat}}" in text, "missing escaped semantic difference")
    return raw, dict(changed_pixels=changed, semantic_changes=semantic)


def capture(out, smoke):
    (out / "reports").mkdir(parents=True, exist_ok=True)
    metrics = {}
    for example, folder, stem, filename in [
        ("incremental_inspector", "inspector", "inspector", "inspector-10k.png"),
        ("controlled_document", "document", "controlled-document", "controlled-document-100k.png"),
    ]:
        metadata = OUT / folder / (stem + ".json")
        ppm = OUT / folder / (stem + ".ppm")
        metadata.unlink(missing_ok=True)
        ppm.unlink(missing_ok=True)
        run(command(example))
        metrics[filename] = read(metadata)
        with Image.open(ppm, formats=["PPM"]) as image:
            save_png_with_metrics(image, out / filename, metrics[filename])
    metrics["automation.png"] = automation(out / "automation.png")
    reports = OUT / "reports"
    reports.mkdir(exist_ok=True)
    for i, filename in enumerate(REPORTS, 1):
        (reports / f"0{i}-{Path(filename).name}").unlink(missing_ok=True)
    run(command("html_report"), env={**os.environ, "MENEAU_M3_REPORT_DIR": str(reports)})
    for i, filename in enumerate(REPORTS, 1):
        shutil.copyfile(reports / f"0{i}-{Path(filename).name}", out / filename)
        raw, metrics[filename] = report(out / filename)
        if i == 1:
            for name, image in zip(DIFF, raw, strict=True):
                (out / name).write_bytes(image)
                metrics[name] = metrics[filename]
    if not smoke:
        for theme in ("dark", "light"):
            (OUT / "notebook" / f"{theme}.ppm").unlink(missing_ok=True)
        run(command("gallery"))
        for theme in ("dark", "light"):
            with Image.open(OUT / "notebook" / f"{theme}.ppm", formats=["PPM"]) as image:
                image.save(out / f"{theme}.png")
            metrics[f"{theme}.png"] = dict(theme=theme)
        card(out)
        metrics["og-card.png"] = dict(inputs=[sha(out / name) for name in ("light.png", "dark.png")])
    return metrics


def card(out):
    image = Image.new("RGB", (1200, 630), "#0d1627")
    draw = ImageDraw.Draw(image)
    font = "segoeuib.ttf" if Path("C:/Windows/Fonts/segoeuib.ttf").exists() else "DejaVuSans-Bold.ttf"
    for pos, size, label, color in [
        ((65, 61), 78, "Meneau", "#f4f6fa"), ((69, 174), 32, "Rust desktop UI", "#7dd3fc"),
        ((69, 247), 25, "Controlled documents", "#cbd5e1"),
        ((69, 290), 25, "Frame inspection", "#cbd5e1"),
        ((69, 505), 23, "0.3.0 candidate", "#94a3b8"),
    ]:
        draw.text(pos, label, font=ImageFont.truetype(font, size), fill=color)
    for name, x, y in [("light", 490, 58), ("dark", 405, 228)]:
        draw.rounded_rectangle((x-3, y-3, x+651, y+341), 6, fill="#456384")
        with Image.open(out / f"{name}.png") as frame:
            image.paste(frame.resize((648, 338), Image.Resampling.LANCZOS), (x, y))
    image.save(out / "og-card.png")


def verify_metrics(directory, metrics):
    inspector = metrics["inspector-10k.png"]
    frame = inspector["frame_report"]
    a, b = inspector["selected_frames"]
    trace = inspector["trace"]
    require(inspector["layout_nodes"] == 10000 and inspector["history_len"] == 30
            and a + 1 == b and b - 30 < inspector["fallback_frame"] < a
            and inspector["fallback"] == "LayoutChanged" and inspector["damage"].startswith("Partial(")
            and inspector["command_diff_count"] > 0 and inspector["semantic_diff_count"] == 0
            and trace["source"].startswith("Signal ") and trace["memos"][0].startswith("Memo ")
            and len(trace["paint_slot"]) == 3 and frame["paint_slots_changed"] == 1
            and frame["fallback"] is None and all(frame[key] == 0 for key in (
                "layout_passes", "nodes_laid_out", "views_rebuilt", "scene_bytes_copied", "full_scene_clones")),
            "incomplete Inspector evidence")
    doc = metrics["controlled-document-100k.png"]
    require((doc["lines"], doc["views"], doc["revision"]) == (100000, 2, 5)
            and 0 < doc["initial_lines_read"] <= 1024
            and doc["initial_lines_read"] <= doc["lines_read"] < doc["lines"]
            and all(doc[k] is True for k in ("crlf", "ime", "undo_redo", "stale_rejected", "formatted")),
            "invalid document projection")
    rpc = metrics["automation.png"]
    require(rpc["methods"] == [m for m, _ in RPC] and rpc["nodes"] > 0
            and rpc["bound_by_default"] is False and rpc["transport"] == "--stdio"
            and rpc["frame_report"]["full_scene_clones"] == 0,
            "invalid fixture evidence")
    for name in ("inspector-10k.png", "controlled-document-100k.png", "automation.png"):
        with Image.open(directory / name, formats=["PNG"]) as image:
            embedded = image.info.get("meneau-metrics-sha256")
        require(embedded == canonical_metrics_sha(metrics[name]),
                f"metrics digest mismatch against embedded PNG metadata for {name}")
    for name in REPORTS:
        images, expected = report(directory / name)
        require(metrics[name] == expected, "report metrics mismatch")
        if name == REPORTS[0]:
            for diff, data in zip(DIFF, images, strict=True):
                require((directory / diff).read_bytes() == data and metrics[diff] == expected,
                        "extracted report PNG mismatch " + diff)
    if "og-card.png" in metrics:
        require(metrics["og-card.png"]["inputs"] == [sha(directory / f) for f in ("light.png", "dark.png")],
                "incorrect card inputs")
        for theme in ("dark", "light"):
            require(metrics[theme + ".png"] == {"theme": theme}, "wrong gallery theme")


def manifest(directory, metrics, smoke):
    production, fingerprint = source()
    verify_metrics(directory, metrics)
    entries = []
    for name, size in SIZES.items():
        if smoke and name in ("dark.png", "light.png", "og-card.png"):
            continue
        example = {"inspector-10k.png": "incremental_inspector",
                   "controlled-document-100k.png": "controlled_document",
                   "automation.png": "automation_fixture"}.get(name, "gallery")
        if name in DIFF + REPORTS:
            example = "html_report"
        args = command(example)
        features = [] if "--no-default-features" in args else ["default"]
        if "--features" in args:
            features += args[args.index("--features")+1].split(",")
        path = directory / name
        if name not in REPORTS:
            with Image.open(path, formats=["PNG"]) as image:
                require(image.size == size, "wrong size " + name)
                image.load()
                if name not in DIFF:
                    require(any(lo < hi for lo, hi in image.convert("RGB").getextrema()), "blank " + name)
        entries.append(dict(asset_path=("target/site-capture/smoke/" if smoke else "site/assets/") + name,
                            source_example=example, source_fingerprint=fingerprint,
                            command=args, feature_set=features,
                            renderer=("Pillow" if name == "og-card.png" else
                                      "TestSession/CpuRenderer" if example in ("automation_fixture", "html_report")
                                      else "CpuRenderer"),
                            width=size[0], height=size[1], sha256=sha(path), runtime_metrics=metrics[name]))
    return dict(schema_version=1, smoke=smoke, production_fingerprint=production, assets=entries)


def check(directory, smoke):
    require((directory / MANIFEST).is_file(), "missing demo-evidence.json")
    archive = read(directory / MANIFEST)
    prefix = directory.relative_to(ROOT).as_posix() + "/"
    metrics = {entry["asset_path"].removeprefix(prefix): entry["runtime_metrics"]
               for entry in archive["assets"]}
    require(archive == manifest(directory, metrics, smoke), "source, asset or command mismatch")
    print("Smoke only" if smoke else "Archive verified", len(metrics), "assets, 2 reports, 6 embedded PNGs")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--smoke", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()
    if args.check:
        check(ASSETS, False)
        return
    with exclusive():
        generate(args.smoke)


def generate(smoke):
    OUT.mkdir(parents=True, exist_ok=True)
    initial = source()
    if smoke:
        out = OUT / "smoke"
        metrics = capture(out, True)
        require(initial == source(), "capture inputs changed")
        atomic(out / MANIFEST, manifest(out, metrics, True))
        check(out, True)
        return
    with tempfile.TemporaryDirectory(dir=OUT) as tmp:
        out = Path(tmp)
        metrics = capture(out, False)
        require(initial == source(), "capture inputs changed")
        archive = manifest(out, metrics, False)
        for name in SIZES:
            (ASSETS / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(out / name, ASSETS / name)
        atomic(ASSETS / MANIFEST, archive)
    check(ASSETS, False)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        sys.exit(f"gallery: {error}")
