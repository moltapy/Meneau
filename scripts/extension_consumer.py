"""Build the extension fixtures using only Meneau as an external dependency."""
import json
import subprocess

from prelude_consumer import ROOT, seed_consumer


def consumer(name, defaults, features):
    folder = ROOT / "target/consumers/extensions" / name
    manifest = f"""[workspace]
[package]
name = "extension-consumer"
version = "0.0.0"
edition = "2024"

[dependencies.meneau]
path = "../../../../crates/meneau"
default-features = {json.dumps(defaults)}

[features]
default = {json.dumps(features)}
software = ["meneau/software"]
ui-editing = ["meneau/ui-editing"]
window = ["meneau/window"]

[[test]]
name = "extension_consumer"
path = "../../../../crates/meneau/tests/extension_consumer.rs"

[[example]]
name = "extensions"
path = "../../../../crates/meneau/examples/extensions.rs"

[[example]]
name = "readonly_preview"
path = "../../../../crates/meneau/examples/readonly_preview.rs"
required-features = ["window"]
"""
    env = seed_consumer(folder, manifest)
    print(f"Testing {name}", flush=True)
    subprocess.run(["cargo", "test", "--locked", "--offline", "--all-targets"],
                   cwd=folder, env=env, check=True)


def main():
    consumer("no-default", False, [])
    consumer("software", False, ["software"])
    consumer("software-editing", False, ["software", "ui-editing"])
    consumer("default", True, ["window", "ui-editing"])


if __name__ == "__main__":
    main()
