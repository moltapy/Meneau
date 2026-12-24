# Core dependency and prior art summary

Meneau is an independently developed Rust UI framework inspired by GPUI, MyGo and modern reactive UI systems. This summary covers direct production dependencies across targets and features in the 0.3.0 unreleased candidate lockfile. For redistribution, also review the resolved transitive dependencies and any bundled assets.

`python scripts/verify.py` checks the table against all-feature Cargo metadata from the [lockfile](Cargo.lock), including target-specific production dependencies. Cargo supplies the versions and declared SPDX expressions below. `cargo-deny` checks license and dependency policies in [deny.toml](deny.toml). `cargo-audit` checks RustSec vulnerability advisories.

| Crate | Locked version | License |
| --- | --- | --- |
| [accesskit](https://docs.rs/crate/accesskit/0.25.2) | `0.25.2` | `MIT OR Apache-2.0` |
| [accesskit_winit](https://docs.rs/crate/accesskit_winit/0.34.2) | `0.34.2` | `Apache-2.0` |
| [arboard](https://docs.rs/crate/arboard/3.7.0) | `3.7.0` | `MIT OR Apache-2.0` |
| [bytemuck](https://docs.rs/crate/bytemuck/1.25.2) | `1.25.2` | `Zlib OR Apache-2.0 OR MIT` |
| [cosmic-text](https://docs.rs/crate/cosmic-text/0.19.0) | `0.19.0` | `MIT OR Apache-2.0` |
| [fontdb](https://docs.rs/crate/fontdb/0.23.0) | `0.23.0` | `MIT` |
| [getrandom](https://docs.rs/crate/getrandom/0.3.4) | `0.3.4` | `MIT OR Apache-2.0` |
| [objc2](https://docs.rs/crate/objc2/0.5.3) | `0.5.3` | `MIT` |
| [objc2-app-kit](https://docs.rs/crate/objc2-app-kit/0.2.2) | `0.2.2` | `MIT` |
| [objc2-foundation](https://docs.rs/crate/objc2-foundation/0.2.2) | `0.2.2` | `MIT` |
| [ordered-float](https://docs.rs/crate/ordered-float/5.4.0) | `5.4.0` | `MIT` |
| [png](https://docs.rs/crate/png/0.18.1) | `0.18.1` | `MIT OR Apache-2.0` |
| [pollster](https://docs.rs/crate/pollster/1.0.3) | `1.0.3` | `MIT OR Apache-2.0` |
| [raw-window-handle](https://docs.rs/crate/raw-window-handle/0.6.2) | `0.6.2` | `MIT OR Apache-2.0 OR Zlib` |
| [rfd](https://docs.rs/crate/rfd/0.16.1) | `0.16.1` | `MIT` |
| [serde](https://docs.rs/crate/serde/1.0.230) | `1.0.230` | `MIT OR Apache-2.0` |
| [serde_json](https://docs.rs/crate/serde_json/1.0.157) | `1.0.157` | `MIT OR Apache-2.0` |
| [swash](https://docs.rs/crate/swash/0.2.10) | `0.2.10` | `Apache-2.0 OR MIT` |
| [taffy](https://docs.rs/crate/taffy/0.15.1) | `0.15.1` | `MIT` |
| [thiserror](https://docs.rs/crate/thiserror/2.0.21) | `2.0.21` | `MIT OR Apache-2.0` |
| [toml](https://docs.rs/crate/toml/1.2.2+spec-1.1.0) | `1.2.2+spec-1.1.0` | `MIT OR Apache-2.0` |
| [tracing](https://docs.rs/crate/tracing/0.1.44) | `0.1.44` | `MIT` |
| [unicode-script](https://docs.rs/crate/unicode-script/0.5.9) | `0.5.9` | `MIT OR Apache-2.0` |
| [unicode-segmentation](https://docs.rs/crate/unicode-segmentation/1.13.3) | `1.13.3` | `MIT OR Apache-2.0` |
| [wgpu](https://docs.rs/crate/wgpu/30.0.2) | `30.0.2` | `MIT OR Apache-2.0` |
| [windows-sys](https://docs.rs/crate/windows-sys/0.61.2) | `0.61.2` | `MIT OR Apache-2.0` |
| [winit](https://docs.rs/crate/winit/0.30.13) | `0.30.13` | `Apache-2.0` |
| [zeno](https://docs.rs/crate/zeno/0.3.3) | `0.3.3` | `Apache-2.0 OR MIT` |

## Architectural influences

- [GPUI](https://gpui.rs) informed entity handles, context leases, action dispatch, fluent builders and three-phase elements.
- [MyGo](https://mygo.run), SolidJS and Leptos informed signal and memo bindings. Direct paint slots can skip parent rendering. Text and dimensions rebuild layout.
- CSS and WAI-ARIA informed layout, focus handling and semantic roles.

See the [design comparison](docs/comparison.md) and [original architecture decision](docs/adr/0001-architecture-foundation.md).
