//! Locale negotiation and message catalogs for Meneau.
//!
//! This crate turns a locale tag and a set of translated messages into the
//! text an application shows. It holds no windowing, GPU, or text-shaping
//! code.
//!
//! # Model
//!
//! - A [`Locale`] is a parsed language tag. Meneau keeps the language,
//!   the script, and the region, because those three decide both message
//!   lookup and the direction text is written in.
//! - A [`Catalog`] holds the messages of one locale. A message is a
//!   string with optional `{name}` placeholders and optional plural
//!   forms.
//! - A [`Localizer`] holds several catalogs and resolves a key against
//!   the active locale, its fallback chain, and the fallback locale.
//!
//! # Example
//!
//! ```
//! use meneau_i18n::{Catalog, Locale, Localizer};
//!
//! let mut english = Catalog::new("en");
//! english.set("files", "one: {count} file\nother: {count} files");
//!
//! let mut french = Catalog::new("fr");
//! french.set("files", "one: {count} fichier\nother: {count} fichiers");
//!
//! let mut localizer = Localizer::new();
//! localizer.add_catalog(english).expect("the catalog has a locale");
//! localizer.add_catalog(french).expect("the catalog has a locale");
//! localizer.set_locale(Locale::parse("fr-CA").expect("a valid tag"));
//!
//! assert_eq!(
//!     localizer.get_plural("files", 2, &[]),
//!     Some("2 fichiers".to_string())
//! );
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod catalog;
mod locale;
mod localizer;
mod plural;

pub use catalog::Catalog;
pub use locale::{Locale, LocaleError};
pub use localizer::{Localizer, LocalizerError};
pub use plural::{PluralCategory, PluralRule};

/// Commonly used Meneau internationalization types.
pub mod prelude {
    pub use crate::{
        Catalog, Locale, LocaleError, Localizer, LocalizerError, PluralCategory, PluralRule,
    };
}
