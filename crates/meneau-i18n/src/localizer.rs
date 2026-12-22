//! The localizer, which resolves a key against the active locale.
//!
//! A [`Localizer`] holds one catalog per locale and one active locale. A
//! lookup walks the fallback chain of the active locale, then the fallback
//! chain of the fallback locale. It never leaks into an unrelated loaded
//! language: without a configured locale only a localizer that holds exactly
//! one catalog answers, because then that catalog is the only language the
//! application can mean.

use crate::catalog::Catalog;
use crate::locale::Locale;

/// Resolves message keys against the active locale.
#[derive(Clone, Debug, Default)]
pub struct Localizer {
    /// The catalogs, keyed by the locale they belong to.
    catalogs: Vec<Catalog>,
    /// The locale a lookup starts from.
    active: Option<Locale>,
    /// The locale used when the active locale has no message for a key.
    fallback: Option<Locale>,
}

impl Localizer {
    /// Creates an empty localizer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a catalog and returns it, so a caller can fill it in place.
    ///
    /// A catalog without a locale is rejected, because the localizer
    /// needs one to match a request against it.
    ///
    /// # Errors
    ///
    /// Returns [`LocalizerError`] when the catalog has no locale.
    pub fn add_catalog(&mut self, catalog: Catalog) -> Result<&mut Catalog, LocalizerError> {
        if catalog.locale().is_none() {
            return Err(LocalizerError::CatalogWithoutLocale);
        }
        self.catalogs.push(catalog);
        Ok(self
            .catalogs
            .last_mut()
            .expect("the catalog was just pushed"))
    }

    /// Sets the locale a lookup starts from.
    ///
    /// A locale with no catalog is still accepted: the lookup then falls
    /// through to the fallback locale and to any other catalog.
    pub fn set_locale(&mut self, locale: Locale) {
        self.active = Some(locale);
    }

    /// Sets the locale used when the active locale has no message.
    pub fn set_fallback(&mut self, locale: Locale) {
        self.fallback = Some(locale);
    }

    /// Returns the active locale.
    pub fn locale(&self) -> Option<&Locale> {
        self.active.as_ref()
    }

    /// Returns the direction of the active locale.
    ///
    /// A localizer without an active locale lays out left to right.
    ///
    /// The direction feeds the layout: an application passes it to the
    /// root element with
    /// [`Element::direction`](meneau_core::Element::direction), and every
    /// element without a direction of its own follows it.
    pub fn direction(&self) -> meneau_core::TextDirection {
        self.active
            .as_ref()
            .map(Locale::direction)
            .unwrap_or_default()
    }

    /// Returns the number of registered catalogs.
    pub fn len(&self) -> usize {
        self.catalogs.len()
    }

    /// Returns `true` when no catalog is registered.
    pub fn is_empty(&self) -> bool {
        self.catalogs.is_empty()
    }

    /// Looks up a key and interpolates it with the named arguments.
    ///
    /// Returns `None` when no catalog holds the key, and when no locale is
    /// configured and more than one catalog is registered: a lookup without a
    /// language must not guess between registered languages.
    pub fn get(&self, key: &str, args: &[(&str, &str)]) -> Option<String> {
        self.resolve(|catalog| catalog.get(key, args))
    }

    /// Looks up a key and interpolates it for a plural count.
    ///
    /// Like [`Localizer::get`], returns `None` when the key is missing and
    /// when no locale is configured but several catalogs are registered.
    ///
    /// The plural rule of the catalog that supplied the message decides
    /// the form, so a message found in a fallback catalog uses that
    /// catalog's rule rather than the active locale's.
    pub fn get_plural(&self, key: &str, count: u64, args: &[(&str, &str)]) -> Option<String> {
        self.resolve(|catalog| catalog.get_plural(key, count, args))
    }

    /// Walks the candidate locales and returns the first message found.
    fn resolve(&self, lookup: impl Fn(&Catalog) -> Option<String>) -> Option<String> {
        let candidates = self.candidates();
        if !candidates.is_empty() {
            for locale in candidates {
                for catalog in &self.catalogs {
                    if catalog.locale() == Some(&locale)
                        && let Some(message) = lookup(catalog)
                    {
                        return Some(message);
                    }
                }
            }
            // Do not leak unrelated loaded languages when an active or fallback
            // locale has been configured.
            return None;
        }
        // When neither the active nor the fallback locale is configured there
        // is no language to look up. A single-catalog application is the one
        // case with a defensible answer: the only registered catalog is the
        // language the application means. With two or more catalogs a lookup
        // would silently pick whichever was registered first, so return
        // `None` and let the caller configure a locale.
        if self.catalogs.len() != 1 {
            return None;
        }
        let catalog = self.catalogs.first()?;
        lookup(catalog)
    }

    /// Returns the locales a lookup visits, most specific first.
    fn candidates(&self) -> Vec<Locale> {
        let mut candidates = Vec::new();
        if let Some(active) = &self.active {
            candidates.extend(active.fallback_chain());
        }
        if let Some(fallback) = &self.fallback {
            for locale in fallback.fallback_chain() {
                if !candidates.contains(&locale) {
                    candidates.push(locale);
                }
            }
        }
        candidates
    }
}

/// The reason a localizer could not be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LocalizerError {
    /// A catalog was added without a locale, so no request could match it.
    #[error("a catalog was added without a locale")]
    CatalogWithoutLocale,
}
