# Verifying Meneau 0.4.0

The [gate register](verification/0.4.0-gate-signoff.md) records the release decision.
The [platform matrix](verification/0.4.0-matrix.md) separates live desktop checks, CPU rendering and cross builds.
The [release procedure](RELEASING.md) describes the artifact digest and per-package provenance checks.

## Reproduce the checks

Use Rust 1.92+, Python 3.11+ and Node.js. Run these commands in a clean workspace.

```sh
cargo fetch --locked
cargo test --workspace --all-targets --locked
python scripts/build_portal.py
python scripts/verify.py --mode release --expected-sha <COMMIT_SHA> --evidence-dir <EVIDENCE_DIR>
```

On the Windows reference machine, use `python scripts/dwm_resize.py` to sample the edges of two live DX12 windows.
Run `python scripts/dx12_removal.py` to mark only the test process's device as removed. Each window must present with the replacement device.
The probe does not restart the system graphics driver.
The cadence command in the matrix binds the designated adapter and display positions.

For earlier results, see the [0.3.1 gate register](verification/0.3.1-gate-signoff.md).
