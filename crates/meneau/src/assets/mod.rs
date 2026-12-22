//! Watch explicitly registered development files and apply changes on the UI
//! thread. The worker only owns file paths and a coalescing queue. Drain it
//! from an update transaction, then invalidate subscribers to applied IDs.
//!
//! A catalog uses a TOML `locale` string and a `[messages]` table of strings.
//! Themes and keymaps use their normal configuration schemas. Register allowed
//! action names before loading keymaps. WGSL uses `vs_main` and `fs_main` with
//! no bound resources and is available only with a GPU device.

mod catalog;
mod registry;
mod reload;
mod watcher;

pub use registry::AssetRegistry;
pub use reload::{AssetId, AssetKind, AssetRevision, ReloadDiagnostic, ReloadError, ReloadOutcome};
pub use watcher::{AssetChange, AssetWatcher, WatchHandle};
