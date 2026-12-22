use super::{ReloadError, reload::Failure};
use meneau_i18n::{Catalog, Locale, Localizer};

pub(super) fn parse(source: &str) -> Result<Localizer, Failure> {
    let table: toml::Table = toml::from_str(source).map_err(|e| Failure::toml(&e))?;
    let tag = table
        .get("locale")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| Failure::new(ReloadError::InvalidLocale, "expected locale string"))?;
    let locale = Locale::parse(tag).map_err(|e| Failure::new(ReloadError::InvalidLocale, e))?;
    let messages = table
        .get("messages")
        .and_then(toml::Value::as_table)
        .filter(|messages| !messages.is_empty() && table.len() == 2)
        .ok_or_else(|| {
            Failure::new(
                ReloadError::InvalidCatalog,
                "expected only locale and a nonempty [messages] table",
            )
        })?;
    let mut catalog = Catalog::for_locale(locale.clone());
    for (key, value) in messages {
        let text = value
            .as_str()
            .filter(|text| !text.trim().is_empty() && !key.is_empty() && key == key.trim())
            .ok_or_else(|| {
                Failure::new(
                    ReloadError::InvalidCatalog,
                    format!("invalid message entry {key:?}"),
                )
            })?;
        catalog.set(key, text);
    }
    let mut localizer = Localizer::new();
    localizer
        .add_catalog(catalog)
        .map_err(|e| Failure::new(ReloadError::InvalidCatalog, e))?;
    localizer.set_locale(locale);
    Ok(localizer)
}
