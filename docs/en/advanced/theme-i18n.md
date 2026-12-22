# Themes and Localization

Use stable names for both color roles and message keys. The counter asks for a border and a title. A theme decides the color and a catalog decides the words. Neither needs to know the current count.

<!-- anchor: tokens -->
## Scope a theme override to a component

Enable `theme-config`, included by default. Start with the [sample theme](../../../crates/meneau/examples/assets/reload-theme.toml). A component patch overrides only named tokens. Resolve the component by its exact name when building the view.

```toml
mode = "dark"

[components.counter]
border = "#6983b7"
```

<!-- example: advanced-theme; profile: desktop -->
```rust
use meneau::prelude::*;

fn main() {
    let config = ThemeConfig::from_toml(r##"
mode = "dark"
[components.counter]
border = "#6983b7"
"##).unwrap();
    let theme = config.component_theme_checked(SystemColorScheme::Dark, "counter").unwrap();
    assert_eq!(theme.border, Color::rgb(105, 131, 183));

    let mut messages = Localizer::new();
    messages.add_catalog(Catalog::new("en")).unwrap().set("title", "Count");
    messages.set_locale(Locale::parse("zh-CN").unwrap());
    messages.set_fallback(Locale::parse("en").unwrap());
    assert_eq!(messages.get("title", &[]).as_deref(), Some("Count"));
}
```

`ThemeConfig::from_toml` validates the configuration. For interactive edits use `ThemePatch::apply_checked` and retain the previous palette if validation fails. Check the role pair and mode in the diagnostic before changing the base palette. See [theme configuration](../../../crates/meneau-theme/src/config.rs).

<!-- anchor: fallback -->
## Resolve a missing translation

`Catalog`, `Locale` and `Localizer` also work without defaults. Lookups try the active locale and its parents, then the configured fallback chain. `get_plural` uses the plural rule of the catalog supplying the message. With multiple catalogs, explicitly select a language. A missing message yields `None`, so provide a readable final label.

> [!TIP]
> Switch locales in a narrow window. Check wrapping, clipping and direction. For a core element tree, pass `localizer.direction()` to the root’s `direction` builder. Try the [live switch recipe](../cookbook/language-switching.md).
