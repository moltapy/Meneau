//! Edit examples/assets/reload* while the window is open. The keyboard
//! counter belongs to the view and survives both successful and failed writes.

use meneau::{
    assets::{AssetKind, AssetRegistry, AssetWatcher, ReloadOutcome},
    prelude::*,
};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Display {
    title: Signal<String>,
    shortcut: Signal<String>,
    sample: Signal<Color>,
}

struct Counter {
    display: Display,
    count: u64,
    focus: FocusId,
}

impl View for Counter {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let theme = ui.theme();
        let title = ui.get(&self.display.title).unwrap_or_default();
        let shortcut = ui.get(&self.display.shortcut).unwrap_or_default();
        let sample = ui.get(&self.display.sample).unwrap_or(theme.border);
        div()
            .size_full()
            .flex_col()
            .gap(16.)
            .p(24.)
            .bg(theme.background)
            .track_focus(self.focus)
            .on_key_down_capture(ui.action_with(|model, e: &KeyDownEvent, tx| {
                let chord = KeyChord::new(e.key, e.modifiers);
                if tx
                    .global::<Keymap<String>>()
                    .and_then(|map| map.resolve(&KeyContextStack::new(), chord))
                    .is_some_and(|action| action == "increment")
                {
                    model.count += 1;
                    let _ = tx.prevent_default();
                }
            }))
            .child(text(title).size(23.).bold().color(theme.text))
            .child(div().h(20.).rounded(6.).bg(sample))
            .child(
                text(format!("{} increments", self.count))
                    .size(19.)
                    .color(theme.text),
            )
            .child(text(format!("Press {shortcut} to increment")).color(theme.muted))
            .child(text("Edit examples/assets/reload* to change this view.").color(theme.text))
            .into_node()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/assets");
    let mut watcher = AssetWatcher::new();
    let theme = watcher.watch(AssetKind::Theme, root.join("reload-theme.toml"));
    let keymap = watcher.watch(AssetKind::Keymap, root.join("reload-keymap.toml"));
    let catalog = watcher.watch(AssetKind::Catalog, root.join("reload-en.toml"));
    let shader = watcher.watch(AssetKind::Wgsl, root.join("reload.wgsl"));
    let worker = watcher
        .start(Duration::from_millis(80))
        .map_err(|_| "could not start asset watcher")?;
    let registry = Rc::new(RefCell::new(AssetRegistry::new()));
    registry.borrow_mut().register_action("increment");
    let device_registry = registry.clone();
    let presented = Rc::new(Cell::new(false));
    let observed = presented.clone();
    let ready = Rc::new(Cell::new(false));
    let installed = ready.clone();
    let done = presented.clone();
    let start = Instant::now();

    Application::new()
        .window(WindowSpec::new("Asset reload").with_size(520, 280))
        .on_shader_device(move |_, device, _| {
            for error in device_registry.borrow_mut().set_device(device) {
                eprintln!("{error:?}");
            }
        })
        .on_frame_observed(move |frame| {
            if installed.get() && !frame.scene.commands().is_empty() {
                observed.set(true);
            }
        })
        .on_update(move |app, update| {
            if smoke && (done.get() || start.elapsed() >= Duration::from_secs(15)) {
                update.handle.quit();
                return;
            }
            update.deadline = Some(update.now + Duration::from_millis(80));
            let Some(display) = app.global::<Display>().cloned() else {
                return;
            };
            let mut assets = registry.borrow_mut();
            for change in worker.drain() {
                let kind = change.kind();
                let outcome = assets.apply(change);
                let ReloadOutcome::Applied { asset, .. } = outcome else {
                    if let ReloadOutcome::Rejected { asset, .. } = outcome {
                        eprintln!("{:?}", assets.diagnostic(asset));
                    }
                    continue;
                };
                match kind {
                    AssetKind::Theme => {
                        if let Some(config) = assets.theme(asset) {
                            app.set_global(
                                config.component_theme(SystemColorScheme::Dark, "counter"),
                            );
                        }
                    }
                    AssetKind::Catalog => {
                        if let Some(label) =
                            assets.localizer(asset).and_then(|l| l.get("title", &[]))
                        {
                            display.title.set(label, app);
                        }
                    }
                    AssetKind::Keymap => {
                        if let Some(map) = assets.keymap(asset) {
                            let hint = map.shortcut_hint(
                                &"increment".into(),
                                &KeyContextStack::new(),
                                &KeyConditions::default(),
                            );
                            display
                                .shortcut
                                .set(hint.unwrap_or_else(|| "(unbound)".into()), app);
                            app.set_global(map.clone());
                        }
                    }
                    AssetKind::Wgsl => {
                        if let Some(slot) = assets.shader(asset) {
                            match slot.render(1, 1) {
                                Ok(image) => {
                                    if let Some([r, g, b, a]) = image.pixel(0, 0) {
                                        display.sample.set(Color::rgba(r, g, b, a), app);
                                    }
                                }
                                Err(error) => {
                                    eprintln!("shader readback failed: {error}");
                                    if smoke {
                                        update.handle.quit();
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    _ => continue,
                }
            }
            ready.set(
                [theme, keymap, catalog, shader]
                    .into_iter()
                    .all(|id| assets.revision(id).is_some()),
            );
        })
        .run_view(|window, app| {
            let focus = FocusId::default();
            window.focus(focus);
            let display = Display {
                title: app.signal("Loading…".into()),
                shortcut: app.signal(String::new()),
                sample: app.signal(Color::BLACK),
            };
            app.set_global(display.clone());
            app.new_entity(|_| Counter {
                display,
                count: 0,
                focus,
            })
        })?;
    if smoke && !presented.get() {
        return Err("no frame presented after all four assets loaded".into());
    }
    Ok(())
}
