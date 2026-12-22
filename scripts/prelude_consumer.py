"""Exercise the facade prelude from five independent offline workspaces."""
import hashlib
import json
import os
from pathlib import Path
import subprocess


ROOT = Path(__file__).resolve().parents[1]
CONSUMERS = ROOT / "target/consumers/prelude"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target/consumers/compiled")).resolve()


def consumer(name, defaults, features):
    folder = CONSUMERS / name
    # The local editing flag selects the two extra tests. The default consumer
    # relies on the facade's own defaults to expose both editing types.
    editing = defaults or "ui-editing" in features
    manifest = f"""[workspace]
[package]
name = "prelude-{name}"
version = "0.0.0"
edition = "2024"

[dependencies.meneau]
path = "../../../../crates/meneau"
default-features = {json.dumps(defaults)}
features = {json.dumps([f for f in features if f != 'ui-editing'])}

[features]
default = {json.dumps(["ui-editing"] if editing else [])}
ui-editing = ["meneau/{'default' if defaults else 'ui-editing'}"]

[[test]]
name = "prelude_baseline"
path = "../../../../crates/meneau/tests/prelude_baseline.rs"

[[test]]
name = "prelude_allowlist"
path = "../../../../crates/meneau/tests/prelude_allowlist.rs"
"""
    env = seed_consumer(folder, manifest)
    subprocess.run(["cargo", "test", "--locked", "--offline",
                    "--test", "prelude_baseline", "--test", "prelude_allowlist"],
                   cwd=folder, env=env, check=True)


def seed_consumer(folder, manifest):
    """Create a locked standalone workspace using the reviewed dependency versions."""
    folder.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "CARGO_TARGET_DIR": str(TARGET)}
    seed = (ROOT / "Cargo.lock").read_bytes()
    digest = hashlib.sha256(seed + manifest.encode()).hexdigest()
    stamp = folder / "seed.sha256"
    lock = folder / "Cargo.lock"
    (folder / "Cargo.toml").write_bytes(manifest.encode())
    if not lock.exists() or not stamp.exists() or stamp.read_text() != digest:
        lock.write_bytes(seed)
        subprocess.run(["cargo", "metadata", "--offline", "--format-version", "1"],
                       cwd=folder, env=env, stdout=subprocess.DEVNULL, check=True)
        stamp.write_text(digest, encoding="ascii")
    return env


CONTROL = """use meneau::prelude::*;
pub struct Counter(u32);
impl View for Counter {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div().on_activate(ui.action(|model, tx| {
            model.0 += 1;
            tx.notify();
        })).into_node()
    }
}
pub fn draw(painter: &mut Painter<'_>) {
    painter.fill_rect(Rect::new(0., 0., 1., 1.), Color::WHITE);
}
"""


def negative_probes():
    # TestApp must stay out of the prelude even when testing is enabled.
    folder = CONSUMERS / "compile-fail"
    src = folder / "src/lib.rs"
    src.parent.mkdir(parents=True, exist_ok=True)
    src.write_text(CONTROL, encoding="utf-8")
    env = seed_consumer(folder, """[workspace]
[package]
name = "prelude-negative"
edition = "2024"
version = "0.0.0"
[dependencies.meneau]
path = "../../../../crates/meneau"
default-features = false
features = ["ui-testing"]
""")
    command = ["cargo", "check", "--lib", "--offline", "--locked"]
    subprocess.run(command, cwd=folder, env=env, check=True)
    probes = [
        ("E0594", "self.0", CONTROL.replace("div()", "self.0 += 1; div()")),
        ("E0521", "ui", CONTROL.replace("|model, tx| {", "move |model, tx| { ui.viewport();")),
        ("E0599", "app_mut", CONTROL.replace("div()", "let _: &mut AppContext = ui.app_mut(); div()")),
        ("E0616", "app", CONTROL.replace("div()", "let _: &mut AppContext = ui.app; div()")),
        ("E0599", "scene_mut", CONTROL.replace("painter.fill_rect", "let _: &mut Scene = painter.scene_mut(); painter.fill_rect")),
        ("E0308", "Scene", CONTROL.replace("painter.fill_rect", "let _: &mut Scene = painter; painter.fill_rect")),
    ]
    for name in ("App", "Executor", "TestApp", "TextArea", "TextField", "Application"):
        probes.append(("E0432", name, CONTROL + f"use meneau::prelude::{name};\n"))

    try:
        for code, term, source in probes:
            src.write_text(source, encoding="utf-8")
            result = subprocess.run([*command, "--message-format=json"], cwd=folder,
                                    env=env, capture_output=True)
            messages = (json.loads(line) for line in result.stdout.splitlines())
            errors = [msg["message"] for msg in messages
                      if msg["reason"] == "compiler-message" and msg["message"]["level"] == "error"
                      and msg["target"]["name"] == "prelude_negative"]
            if result.returncode != 101 or not errors or not all(
                (error.get("code") or {}).get("code") == code
                and (term in error["message"] or any(
                    term in (span["label"] or "") for span in error["spans"]
                ))
                for error in errors
            ):
                details = "".join(error["rendered"] for error in errors)
                raise RuntimeError(f"expected {code} for {term}, got {details}\n{result.stderr.decode()}")
            print(f"rejected {term} ({code})")
    finally:
        src.write_text(CONTROL, encoding="utf-8")


def main():
    consumer("default", True, [])
    consumer("no-default", False, [])
    consumer("software", False, ["software"])
    consumer("editing", False, ["ui-editing"])
    consumer("software-editing", False, ["software", "ui-editing"])
    negative_probes()
    print("5 external prelude consumers and all compile-fail probes passed")


if __name__ == "__main__":
    main()
