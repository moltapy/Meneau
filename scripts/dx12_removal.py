"""Exercise DX12 removal on an isolated GPU Studio device on a Windows desktop.

The regular example sends Wake::DeviceLost directly. This probe replaces only
that trigger and waits for the production host to detect real device removal.
No driver reset or adapter-wide operation is performed.
"""
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

from workspace_common import ROOT, require

REMOVE = """    fn lose(&mut self) {
        if self.recovering { return; }
        self.recovering = true;
        use windows::{core::Interface, Win32::Graphics::Direct3D12::ID3D12Device5};
        let dev = &self.device.device;
        dev.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        // SAFETY: retain the wgpu guard while borrowing the DX12 device.
        // RemoveDevice marks this device as lost without releasing the COM object.
        unsafe {
            let native = dev.as_hal::<wgpu::hal::api::Dx12>().unwrap();
            let local: ID3D12Device5 = native.raw_device().cast().unwrap();
            local.GetDeviceRemovedReason().unwrap();
            local.RemoveDevice();
            let reason = local.GetDeviceRemovedReason().unwrap_err().code();
            println!("D3D12 device removed reason={reason:?}");
        }
    }"""


def probe(folder):
    source = ROOT / "crates/meneau/examples/gpu_studio"
    for name in ("mesh.rs", "mesh.wgsl"):
        shutil.copyfile(source / name, folder / name)
    studio = (source / "main.rs").read_text("utf8").replace("#![forbid(unsafe_code)]", "")
    start = studio.index("    fn lose(&mut self)")
    end = studio.index("\n}", start)
    studio = studio[:start] + REMOVE + studio[end:]
    require("Wake::DeviceLost" not in studio, "synthetic loss is not a valid test")
    (folder / "main.rs").write_text(studio, "utf8")
    deps = (ROOT / "Cargo.toml").read_text("utf8").splitlines()
    manifest = """[workspace]
[package]
name = "desktop-loss"
version = "0.1.0"
edition = "2024"
[features]
devtools = []
[[bin]]
name = "desktop-loss"
path = "main.rs"
[dependencies]
meneau = { path = "../../crates/meneau" }
windows = { version = "0.62.2", features = ["Win32_Graphics_Direct3D12"] }
"""
    for dep in ("wgpu", "taffy"):
        manifest += next(line for line in deps if line.startswith(dep + " = ")) + "\n"
    (folder / "Cargo.toml").write_text(manifest, "utf8")
    shutil.copyfile(ROOT / "Cargo.lock", folder / "Cargo.lock")
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    subprocess.run(["cargo", "build", "--offline", "--release", "--target-dir", target,
                    "--manifest-path", folder / "Cargo.toml"], cwd=ROOT, check=True)
    run = subprocess.run([target / "release/desktop-loss.exe", "--profile", "--smoke"],
                         cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         encoding="utf8", timeout=45)
    print(run.stdout)
    run.check_returncode()
    require(re.search(r"Adapter .+ Dx12 (Discrete|Integrated)Gpu", run.stdout), "physical DX12 required")
    require(run.stdout.count("reason=HRESULT(0x887A0005)") == 1, "missing DXGI_ERROR_DEVICE_REMOVED")
    for key in (1, 2):
        require(f"window {key} frame 1 generation 1" in run.stdout
                and re.search(rf"Window {key} generation 2 frames \d+ loss 1 ", run.stdout)
                and re.search(rf"Window {key} frame \d+ viewport \d+ generation 2 CPU ", run.stdout),
                f"missing post-recovery GPU frame for window {key}")


if __name__ == "__main__":
    require(os.name == "nt", "run on a physical Windows desktop")
    (ROOT / "target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target", prefix="dx12-loss-") as tmp:
        probe(Path(tmp))
