//! Message catalogs and lookup.
//!
//! A [`Catalog`] holds the messages for one locale. A [`crate::Localizer`] holds
//! several catalogs and resolves a key against the active locale and its
//! fallback chain.
//!
//! A message is a plain string with two optional conventions:
//!
//! - `{name}` interpolates a named argument, and `{0}` interpolates a
//!   positional one.
//! - A message may carry several plural forms, written as a form
//!   selector followed by a colon. The selector is one of `zero`, `one`,
//!   `two`, `few`, `many`, or `other`, and `other` is the fallback.
//!
//! ```
//! use meneau_i18n::Catalog;
//!
//! let mut catalog = Catalog::new("en");
//! catalog.set("greeting", "Hello, {name}!");
//! assert_eq!(
//!     catalog.get("greeting", &[("name", "Ada")]),
//!     Some("Hello, Ada!".to_string())
//! );
//! ```

use std::collections::BTreeMap;

use crate::plural::{PluralCategory, PluralRule};

/// The messages of one locale.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// The locale these messages belong to.
    locale: Option<crate::Locale>,
    /// The messages, keyed by their identifier.
    messages: BTreeMap<String, Message>,
}

/// One message and, when it has them, its plural forms.
#[derive(Clone, Debug)]
enum Message {
    /// A single form.
    Single(String),
    /// A form per plural category, with `other` as the fallback.
    Plural {
        forms: BTreeMap<PluralCategory, String>,
        other: String,
    },
}

impl Catalog {
    /// Creates an empty catalog.
    ///
    /// The locale is optional because a catalog may be used before the
    /// application knows which locale it holds. A tag that cannot be
    /// parsed leaves the catalog without a locale, and the localizer
    /// rejects such a catalog.
    pub fn new(locale: &str) -> Self {
        Self {
            locale: crate::Locale::parse(locale).ok(),
            messages: BTreeMap::new(),
        }
    }

    /// Creates an empty catalog for a parsed locale.
    pub fn for_locale(locale: crate::Locale) -> Self {
        Self {
            locale: Some(locale),
            messages: BTreeMap::new(),
        }
    }

    /// Returns the locale of this catalog, when it has one.
    pub fn locale(&self) -> Option<&crate::Locale> {
        self.locale.as_ref()
    }

    /// Sets the message for a key.
    ///
    /// A message that carries plural selectors is split into its forms.
    /// A message without them replaces any previous message for the key.
    pub fn set(&mut self, key: &str, message: &str) {
        self.messages
            .insert(key.to_string(), Message::parse(message));
    }

    /// Removes the message for a key.
    ///
    /// Returns `true` when a message was removed.
    pub fn remove(&mut self, key: &str) -> bool {
        self.messages.remove(key).is_some()
    }

    /// Returns `true` when the catalog holds a message for the key.
    pub fn contains(&self, key: &str) -> bool {
        self.messages.contains_key(key)
    }

    /// Returns the number of messages in the catalog.
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Returns `true` when the catalog holds no messages.
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Returns the keys of every message, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.messages.keys().map(String::as_str)
    }

    /// Looks up a key and interpolates it with the named arguments.
    ///
    /// Returns `None` when the key is absent. A placeholder with no
    /// matching argument is left in the result unchanged, so a missing
    /// translation shows the placeholder rather than an empty gap.
    pub fn get(&self, key: &str, args: &[(&str, &str)]) -> Option<String> {
        let message = self.messages.get(key)?;
        Some(interpolate(message.plain_form(), args))
    }

    /// Looks up a key and interpolates it for a plural count.
    ///
    /// The message is chosen with the plural rule of the catalog's locale.
    /// A message without plural forms ignores the count.
    pub fn get_plural(&self, key: &str, count: u64, args: &[(&str, &str)]) -> Option<String> {
        let message = self.messages.get(key)?;
        let form = match message {
            Message::Single(text) => text.clone(),
            Message::Plural { forms, other } => {
                let category = self.plural_category(count);
                forms
                    .get(&category)
                    .cloned()
                    .unwrap_or_else(|| other.clone())
            }
        };
        let count_text = count.to_string();
        let mut all: Vec<(&str, &str)> = args.to_vec();
        if !all.iter().any(|(name, _)| *name == "count") {
            all.push(("count", count_text.as_str()));
        }
        Some(interpolate(&form, &all))
    }

    /// Returns the plural category the catalog's locale uses for a count.
    ///
    /// A catalog without a locale, or a language whose plural rules are
    /// not in the table, uses [`PluralCategory::Other`].
    pub fn plural_category(&self, count: u64) -> PluralCategory {
        let rule = self
            .locale
            .as_ref()
            .map(|locale| PluralRule::for_language(locale.language()))
            .unwrap_or(PluralRule::Other);
        rule.select(count)
    }
}

impl Message {
    /// Parses a message into a single form or a set of plural forms.
    fn parse(message: &str) -> Self {
        // A message is a plural set when every line starts with a form
        // selector. A message that mixes forms and plain text is treated
        // as a single form, because a partially parsed plural set would
        // silently lose text.
        let lines: Vec<&str> = message.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.len() < 2 {
            return Self::Single(message.to_string());
        }
        let mut forms = BTreeMap::new();
        let mut other = None;
        for line in &lines {
            let Some((selector, text)) = split_form(line) else {
                return Self::Single(message.to_string());
            };
            let Some(category) = PluralCategory::parse(selector) else {
                return Self::Single(message.to_string());
            };
            if category == PluralCategory::Other {
                other = Some(text.to_string());
            } else {
                forms.insert(category, text.to_string());
            }
        }
        let Some(other) = other else {
            return Self::Single(message.to_string());
        };
        Self::Plural { forms, other }
    }

    /// Returns the form to use when no count is known.
    fn plain_form(&self) -> &str {
        match self {
            Self::Single(text) => text,
            Self::Plural { other, .. } => other,
        }
    }
}

/// Splits a line into its form selector and its text.
fn split_form(line: &str) -> Option<(&str, &str)> {
    let (selector, text) = line.split_once(':')?;
    let selector = selector.trim();
    if selector.is_empty() || selector.contains(char::is_whitespace) {
        return None;
    }
    Some((selector, text.trim()))
}

/// Replaces `{name}` and `{0}` placeholders with the matching arguments.
///
/// Doubled braces `{{` and `}}` unescape to literal `{` and `}`. A placeholder
/// with no argument is left untouched. An argument that no placeholder uses is
/// ignored.
fn interpolate(text: &str, args: &[(&str, &str)]) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find(['{', '}']) {
        result.push_str(&rest[..pos]);
        let after = &rest[pos..];
        if let Some(tail) = after.strip_prefix("{{") {
            result.push('{');
            rest = tail;
            continue;
        }
        if let Some(tail) = after.strip_prefix("}}") {
            result.push('}');
            rest = tail;
            continue;
        }
        if let Some(tail) = after.strip_prefix('}') {
            result.push('}');
            rest = tail;
            continue;
        }
        let Some(end) = after.find('}') else {
            result.push_str(after);
            return result;
        };
        let name = &after[1..end];
        let replacement = if let Ok(index) = name.parse::<usize>() {
            args.get(index).map(|(_, value)| *value)
        } else {
            args.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| *value)
        };
        match replacement {
            Some(value) => result.push_str(value),
            None => result.push_str(&after[..=end]),
        }
        rest = &after[end + 1..];
    }
    result.push_str(rest);
    result
}
