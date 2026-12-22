#![cfg(feature = "asset-reload")]

use meneau::assets::{
    AssetChange, AssetKind, AssetRegistry, AssetRevision, AssetWatcher, ReloadError, ReloadOutcome,
};
use meneau::{InputKey, KeyChord, KeyContextStack, Modifiers, ThemePreference};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "meneau-m3-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path.join("source"))
    }
    fn write(&self, text: impl AsRef<[u8]>) {
        fs::write(&self.0, text).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_dir(self.0.parent().unwrap());
    }
}

fn stable(watcher: &mut AssetWatcher) -> AssetChange {
    assert!(watcher.poll_now().unwrap().is_empty());
    let mut changes = watcher.poll_now().unwrap();
    assert_eq!(changes.len(), 1);
    assert!(watcher.poll_now().unwrap().is_empty());
    changes.pop().unwrap()
}

fn applied(registry: &mut AssetRegistry, watcher: &mut AssetWatcher, n: u64) {
    let change = stable(watcher);
    let asset = change.asset();
    assert_eq!(
        registry.apply(change),
        ReloadOutcome::Applied {
            asset,
            revision: AssetRevision(n)
        }
    );
    assert!(registry.diagnostic(asset).is_none());
}

fn rejected(registry: &mut AssetRegistry, watcher: &mut AssetWatcher, error: ReloadError) {
    let change = stable(watcher);
    let asset = change.asset();
    let retained_revision = registry.revision(asset);
    let path = change.path().to_owned();
    assert_eq!(
        registry.apply(change),
        ReloadOutcome::Rejected {
            asset,
            retained_revision,
            error
        }
    );
    assert_eq!(registry.revision(asset), retained_revision);
    let details = registry.diagnostic(asset).unwrap();
    assert_eq!((details.asset, details.error), (asset, error));
    assert_eq!(details.path, path);
    assert!(!details.message.is_empty());
}

#[test]
fn contrast_toml_and_encoding_errors_preserve_the_live_theme() {
    let file = Fixture::new();
    let mut watcher = AssetWatcher::new();
    let theme = watcher.watch(AssetKind::Theme, &file.0);
    let mut registry = AssetRegistry::new();
    file.write("mode = 'light'");
    applied(&mut registry, &mut watcher, 1);
    file.write("mode = 'dark'\n[components.preview]\ntext = '#1e1e1e'");
    rejected(&mut registry, &mut watcher, ReloadError::ContrastViolation);
    file.write("mode = ]");
    rejected(&mut registry, &mut watcher, ReloadError::InvalidToml);
    assert_eq!(registry.diagnostic(theme).unwrap().location, Some((1, 8)));
    file.write([0xff, 0xfe]);
    rejected(&mut registry, &mut watcher, ReloadError::InvalidEncoding);
    assert_eq!(registry.theme(theme).unwrap().mode, ThemePreference::Light);
    file.write("mode = 'dark'");
    applied(&mut registry, &mut watcher, 2);
    assert_eq!(registry.theme(theme).unwrap().mode, ThemePreference::Dark);
}

#[test]
fn keymap_requires_registered_actions_and_unambiguous_bindings() {
    let file = Fixture::new();
    let mut watcher = AssetWatcher::new();
    let id = watcher.watch(AssetKind::Keymap, &file.0);
    let mut registry = AssetRegistry::new();
    registry.register_action("save");
    let valid = "[[bindings]]\nkey = 'ctrl+s'\naction = 'save'\n";
    file.write(valid);
    applied(&mut registry, &mut watcher, 1);
    file.write(valid.replace("save", "missing"));
    rejected(&mut registry, &mut watcher, ReloadError::UnknownAction);
    file.write(valid.repeat(2));
    rejected(&mut registry, &mut watcher, ReloadError::KeyConflict);
    file.write(format!(
        "{valid}[[bindings]]\nkeys = ['ctrl+s', 'ctrl+b']\naction = 'save'"
    ));
    rejected(&mut registry, &mut watcher, ReloadError::KeyConflict);
    let keymap = registry.keymap(id).unwrap();
    let chord = KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL);
    assert_eq!(
        keymap
            .resolve(&KeyContextStack::new(), chord)
            .map(String::as_str),
        Some("save")
    );
}

#[test]
fn invalid_catalog_and_missing_file_keep_translation_until_atomic_replacement() {
    let file = Fixture::new();
    let mut watcher = AssetWatcher::new();
    let id = watcher.watch(AssetKind::Catalog, &file.0);
    let mut registry = AssetRegistry::new();
    let valid = "locale = 'zh-CN'\n[messages]\nhello = '你好，{name}'";
    file.write(valid);
    applied(&mut registry, &mut watcher, 1);
    file.write(valid.replace("zh-CN", "123!"));
    rejected(&mut registry, &mut watcher, ReloadError::InvalidLocale);
    file.write("locale = 'en'\n[messages]\nhello = 0");
    rejected(&mut registry, &mut watcher, ReloadError::InvalidCatalog);
    fs::remove_file(&file.0).unwrap();
    rejected(&mut registry, &mut watcher, ReloadError::Io);
    assert_eq!(
        registry
            .localizer(id)
            .unwrap()
            .get("hello", &[("name", "世界")])
            .as_deref(),
        Some("你好，世界")
    );
    let replacement = file.0.with_extension("tmp");
    fs::write(&replacement, "locale = 'en'\n[messages]\nhello = 'Hi'").unwrap();
    fs::rename(replacement, &file.0).unwrap();
    applied(&mut registry, &mut watcher, 2);
    assert_eq!(
        registry.localizer(id).unwrap().get("hello", &[]).as_deref(),
        Some("Hi")
    );
}

#[test]
fn exact_content_detects_equal_size_and_mtime_and_rejects_superseded_work() {
    let file = Fixture::new();
    let mut watcher = AssetWatcher::new();
    let id = watcher.watch(AssetKind::Catalog, &file.0);
    let mut registry = AssetRegistry::new();
    let valid = "locale = 'en'\n[messages]\nversion = 'one'";
    file.write(valid);
    let time = fs::metadata(&file.0).unwrap().modified().unwrap();
    let old = stable(&mut watcher);
    file.write(valid.replace("one", "two"));
    fs::File::options()
        .write(true)
        .open(&file.0)
        .unwrap()
        .set_modified(time)
        .unwrap();
    let current = stable(&mut watcher);
    assert_eq!(
        registry.apply(old),
        ReloadOutcome::Rejected {
            asset: id,
            retained_revision: None,
            error: ReloadError::StaleCandidate
        }
    );
    assert_eq!(
        registry.apply(current.clone()),
        ReloadOutcome::Applied {
            asset: id,
            revision: AssetRevision(1)
        }
    );
    assert_eq!(
        registry.apply(current),
        ReloadOutcome::Rejected {
            asset: id,
            retained_revision: Some(AssetRevision(1)),
            error: ReloadError::StaleCandidate
        }
    );
    file.write("unfinished");
    assert!(watcher.poll_now().unwrap().is_empty());
    file.write(valid);
    applied(&mut registry, &mut watcher, 2);
    file.write(valid);
    assert!(watcher.poll_now().unwrap().is_empty());
    assert!(watcher.poll_now().unwrap().is_empty());
}

#[test]
fn shader_needs_an_explicit_device() {
    let file = Fixture::new();
    let mut watcher = AssetWatcher::new();
    watcher.watch(AssetKind::Wgsl, &file.0);
    file.write("shader");
    rejected(
        &mut AssetRegistry::new(),
        &mut watcher,
        ReloadError::UnsupportedBackend,
    );
}

#[test]
fn background_watch_coalesces_and_drop_interrupts_a_long_sleep() {
    let file = Fixture::new();
    file.write("mode = 'light'");
    let mut watcher = AssetWatcher::new();
    let id = watcher.watch(AssetKind::Theme, &file.0);
    let handle = watcher.start(Duration::from_millis(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut registry = AssetRegistry::new();
    for value in ["light", "dark"] {
        file.write(format!("mode = '{value}'"));
        loop {
            assert!(Instant::now() < deadline, "watcher timeout");
            let changes = handle.drain();
            assert!(changes.len() <= 1);
            if changes
                .into_iter()
                .any(|c| matches!(registry.apply(c), ReloadOutcome::Applied { .. }))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(registry.theme(id).unwrap().mode, ThemePreference::Dark);
    drop(handle);
    let handle = AssetWatcher::new().start(Duration::from_secs(30)).unwrap();
    let start = Instant::now();
    drop(handle);
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[cfg(feature = "render")]
#[test]
fn recovery_installs_only_the_latest_shader_and_preserves_last_good_on_error() {
    const RED: &str = r#"
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(corners[i], 0, 1);
}
@fragment fn fs_main() -> @location(0) vec4f { return vec4f(1, 0, 0, 1); }
"#;

    let gpu = meneau_render::Renderer::new(9, 7).unwrap();
    let mut registry = AssetRegistry::new();
    let mut watcher = AssetWatcher::new();
    let file = Fixture::new();
    let id = watcher.watch(AssetKind::Wgsl, &file.0);
    file.write("superseded");
    rejected(&mut registry, &mut watcher, ReloadError::UnsupportedBackend);
    file.write(RED);
    rejected(&mut registry, &mut watcher, ReloadError::UnsupportedBackend);
    assert!(registry.set_device(Some(gpu.shader_device(1))).is_empty());
    assert_eq!(registry.revision(id), Some(AssetRevision(1)));
    assert!(registry.diagnostic(id).is_none());
    registry.set_device(None);
    file.write(RED.replace("1, 0, 0, 1", "0, 1, 0, 1"));
    rejected(&mut registry, &mut watcher, ReloadError::UnsupportedBackend);
    assert!(registry.set_device(Some(gpu.shader_device(2))).is_empty());
    registry.set_device(None);
    file.write("not WGSL");
    rejected(&mut registry, &mut watcher, ReloadError::UnsupportedBackend);
    let errors = registry.set_device(Some(gpu.shader_device(3)));
    assert_eq!(errors[0].error, ReloadError::ShaderValidation);
    assert_eq!(registry.revision(id), Some(AssetRevision(2)));
    assert_eq!(
        registry
            .shader(id)
            .unwrap()
            .render(9, 7)
            .unwrap()
            .pixel(4, 3),
        Some([0, 255, 0, 255])
    );
}
