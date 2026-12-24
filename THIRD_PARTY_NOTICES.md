# Core dependency and prior art summary

Meneau is an independently developed Rust UI framework inspired by GPUI, MyGo and modern reactive UI systems. This summary covers direct production dependencies across targets and features in the development lockfile. For redistribution, also review the resolved transitive dependencies and any bundled assets.

`python scripts/verify.py` checks the table against all-feature Cargo metadata from the [lockfile](Cargo.lock), including target-specific production dependencies. Cargo supplies the versions and declared SPDX expressions below. `cargo-deny` checks license and dependency policies in [deny.toml](deny.toml). `cargo-audit` checks RustSec vulnerability advisories.

| Crate | Locked version | License |
| --- | --- | --- |
| [accesskit](https://docs.rs/crate/accesskit/0.25.2) | `0.25.2` | `MIT OR Apache-2.0` |
| [accesskit_winit](https://docs.rs/crate/accesskit_winit/0.34.3) | `0.34.3` | `Apache-2.0` |
| [arboard](https://docs.rs/crate/arboard/3.7.0) | `3.7.0` | `MIT OR Apache-2.0` |
| [base64](https://docs.rs/crate/base64/0.22.1) | `0.22.1` | `MIT OR Apache-2.0` |
| [bitflags](https://docs.rs/crate/bitflags/2.13.2) | `2.13.2` | `MIT OR Apache-2.0` |
| [bytemuck](https://docs.rs/crate/bytemuck/1.25.2) | `1.25.2` | `Zlib OR Apache-2.0 OR MIT` |
| [color](https://docs.rs/crate/color/0.3.3) | `0.3.3` | `Apache-2.0 OR MIT` |
| [concurrent-queue](https://docs.rs/crate/concurrent-queue/2.5.0) | `2.5.0` | `Apache-2.0 OR MIT` |
| [cosmic-text](https://docs.rs/crate/cosmic-text/0.19.0) | `0.19.0` | `MIT OR Apache-2.0` |
| [epaint_default_fonts](https://docs.rs/crate/epaint_default_fonts/0.32.3) | `0.32.3` | `(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0` |
| [fontdb](https://docs.rs/crate/fontdb/0.23.0) | `0.23.0` | `MIT` |
| [kurbo](https://docs.rs/crate/kurbo/0.13.2) | `0.13.2` | `Apache-2.0 OR MIT` |
| [objc2](https://docs.rs/crate/objc2/0.5.3) | `0.5.3` | `MIT` |
| [objc2-app-kit](https://docs.rs/crate/objc2-app-kit/0.2.2) | `0.2.2` | `MIT` |
| [objc2-foundation](https://docs.rs/crate/objc2-foundation/0.2.2) | `0.2.2` | `MIT` |
| [ordered-float](https://docs.rs/crate/ordered-float/5.4.0) | `5.4.0` | `MIT` |
| [peniko](https://docs.rs/crate/peniko/0.6.1) | `0.6.1` | `Apache-2.0 OR MIT` |
| [png](https://docs.rs/crate/png/0.18.1) | `0.18.1` | `MIT OR Apache-2.0` |
| [pollster](https://docs.rs/crate/pollster/1.0.3) | `1.0.3` | `MIT OR Apache-2.0` |
| [pulldown-cmark](https://docs.rs/crate/pulldown-cmark/0.13.6) | `0.13.6` | `MIT` |
| [raw-window-handle](https://docs.rs/crate/raw-window-handle/0.6.2) | `0.6.2` | `MIT OR Apache-2.0 OR Zlib` |
| [rfd](https://docs.rs/crate/rfd/0.18.0) | `0.18.0` | `MIT` |
| [serde](https://docs.rs/crate/serde/1.0.230) | `1.0.230` | `MIT OR Apache-2.0` |
| [serde_json](https://docs.rs/crate/serde_json/1.0.157) | `1.0.157` | `MIT OR Apache-2.0` |
| [slotmap](https://docs.rs/crate/slotmap/1.1.1) | `1.1.1` | `Zlib` |
| [smallvec](https://docs.rs/crate/smallvec/1.16.6) | `1.16.6` | `MIT OR Apache-2.0` |
| [softbuffer](https://docs.rs/crate/softbuffer/0.4.8) | `0.4.8` | `MIT OR Apache-2.0` |
| [swash](https://docs.rs/crate/swash/0.2.11) | `0.2.11` | `Apache-2.0 OR MIT` |
| [taffy](https://docs.rs/crate/taffy/0.17.0) | `0.17.0` | `MIT` |
| [thiserror](https://docs.rs/crate/thiserror/2.0.21) | `2.0.21` | `MIT OR Apache-2.0` |
| [tokio](https://docs.rs/crate/tokio/1.54.1) | `1.54.1` | `MIT` |
| [toml](https://docs.rs/crate/toml/1.2.2+spec-1.1.0) | `1.2.2+spec-1.1.0` | `MIT OR Apache-2.0` |
| [tracing](https://docs.rs/crate/tracing/0.1.44) | `0.1.44` | `MIT` |
| [ttf-parser](https://docs.rs/crate/ttf-parser/0.25.1) | `0.25.1` | `MIT OR Apache-2.0` |
| [ui-events](https://docs.rs/crate/ui-events/0.3.0) | `0.3.0` | `Apache-2.0 OR MIT` |
| [unicode-script](https://docs.rs/crate/unicode-script/0.5.9) | `0.5.9` | `MIT OR Apache-2.0` |
| [unicode-segmentation](https://docs.rs/crate/unicode-segmentation/1.13.3) | `1.13.3` | `MIT OR Apache-2.0` |
| [vello_cpu](https://docs.rs/crate/vello_cpu/0.5.0) | `0.5.0` | `Apache-2.0 OR MIT` |
| [wgpu](https://docs.rs/crate/wgpu/31.0.1) | `31.0.1` | `MIT OR Apache-2.0` |
| [windows-sys](https://docs.rs/crate/windows-sys/0.61.2) | `0.61.2` | `MIT OR Apache-2.0` |
| [winit](https://docs.rs/crate/winit/0.30.13) | `0.30.13` | `Apache-2.0` |

## Architectural influences

- [GPUI](https://gpui.rs) informed entity handles, context leases, action dispatch, fluent builders and three-phase elements.
- [MyGo](https://mygo.run), SolidJS and Leptos informed signal and memo bindings. Direct paint slots can skip parent rendering. Text and dimensions rebuild layout.
- CSS and WAI-ARIA informed layout, focus handling and semantic roles.

See the [design comparison](docs/comparison.md) and [original architecture decision](docs/adr/0001-architecture-foundation.md).
