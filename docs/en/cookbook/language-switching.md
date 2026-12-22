# Switching Languages

Change a button label between English and Simplified Chinese without opening another window. Preserve the count across language changes. The locale belongs in the model, the translated label in the view.

<!-- anchor: switch -->
## Bind the active locale

Use the default desktop features. `Catalog`, `Locale` and `Localizer` are in `meneau::prelude`. Register the messages once and bind an activation that changes the locale and notifies this view.

<!-- example: recipe-language; profile: desktop -->
```rust
use meneau::prelude::*;

struct Language {
    messages: Localizer,
    switches: u32,
}

impl View for Language {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let label = self.messages.get("switch", &[]).unwrap_or_else(|| "Language".into());
        button(format!("{} ({})", label, self.switches), ui.theme())
            .on_activate(ui.action(|model, tx| {
                let current = model.messages.locale().map(Locale::language);
                let next = if current == Some("en") { "zh-CN" } else { "en" };
                model.messages.set_locale(Locale::parse(next).unwrap());
                model.switches += 1;
                tx.notify();
            }))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    let mut messages = Localizer::new();
    for (tag, label) in [("en", "Switch language"), ("zh-CN", "切换语言")] {
        let mut catalog = Catalog::new(tag);
        catalog.set("switch", label);
        messages.add_catalog(catalog).unwrap();
    }
    messages.set_locale(Locale::parse("en").unwrap());
    messages.set_fallback(Locale::parse("en").unwrap());
    Application::new().run_view(move |_, app| {
        app.new_entity(|_| Language { messages, switches: 0 })
    })
}
```

<!-- anchor: check -->
## Verify both the label and fallback

1. Run `cargo run`. Expect `Switch language (0)`, then `切换语言 (1)` and `Switch language (2)` on successive clicks.
2. Skip `catalog.set` for Chinese and restart. The first click should retain the English message and increment the count.
3. Restore the message. Test with a font that contains Chinese glyphs and check a narrow window for clipping.

<!-- anchor: shared -->
## Share the preference across windows

For several roots, share a locale signal and read it in every view that resolves messages. Use `tx.set` when the preference changes and choose the matching catalog for each build. See [shared window state](../guide/windows-tasks.md) and [fallback resolution](../../../crates/meneau-i18n/src/localizer.rs).

> [!WARNING]
> Caching translated strings at startup leaves stale text after a switch. Keep stable keys, refresh derived strings and handle missing messages explicitly.
