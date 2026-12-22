//! Locale tags and negotiation.
//!
//! A [`Locale`] is a parsed BCP 47 language tag. Meneau keeps the three
//! subtags that affect text layout and message lookup — language, script,
//! and region — and ignores the rest, so a tag that carries an encoding,
//! a variant, or a set of extensions still parses into the part that
//! matters.
//!
//! Parsing is deliberately forgiving about case and about the separator
//! between the subtags, because locale strings reach an application from
//! configuration files, HTTP headers, and the operating system, none of
//! which agree on spelling. It is strict about structure: a tag with an
//! empty subtag, a language subtag that is not alphabetic, or a subtag
//! named twice is rejected rather than silently repaired. A trailing
//! separator is dropped instead, because it carries no meaning and is a
//! common typo.

use std::fmt;

/// A parsed language tag.
///
/// The language is always present. The script and the region are optional
/// because a tag may name either, both, or neither.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Locale {
    /// The primary language subtag, lowercased.
    language: String,
    /// The script subtag, titlecased, when the tag carries one.
    script: Option<String>,
    /// The region subtag, uppercased, when the tag carries one.
    region: Option<String>,
}

impl Locale {
    /// Reads the POSIX message locale, skipping empty or invariant tags.
    pub fn from_environment() -> Option<Self> {
        Self::message_locale(|key| std::env::var(key).ok())
    }

    fn message_locale(mut read: impl FnMut(&str) -> Option<String>) -> Option<Self> {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|key| {
                Self::parse(&read(key)?)
                    .ok()
                    .filter(|l| !matches!(l.language(), "c" | "posix"))
            })
    }

    /// Parses a language tag.
    ///
    /// The tag may use `-` or `_` between subtags and may mix case. An
    /// empty tag, a tag whose language subtag is not alphabetic, a tag
    /// with an empty subtag, and a tag that names the same subtag twice
    /// are all rejected.
    ///
    /// # Errors
    ///
    /// Returns [`LocaleError`] when the tag cannot be parsed.
    pub fn parse(tag: &str) -> Result<Self, LocaleError> {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            return Err(LocaleError::Empty);
        }
        // Strip POSIX encoding (`.UTF-8`) and modifier (`@euro`) suffixes so
        // system locale strings such as `en_US.UTF-8` keep their region subtag.
        let without_posix = trimmed.split(['.', '@']).next().unwrap_or(trimmed);
        // A trailing separator is dropped rather than rejected. An empty
        // subtag in the middle of the tag is a malformed tag, and a
        // malformed tag is rejected.
        let trimmed = without_posix.trim_end_matches(['-', '_']);
        if trimmed.is_empty() {
            return Err(LocaleError::Empty);
        }
        let parts: Vec<&str> = trimmed.split(['-', '_']).collect();
        if parts.iter().any(|part| part.is_empty()) {
            return Err(LocaleError::EmptySubtag(tag.to_string()));
        }

        let language = parts[0].to_ascii_lowercase();
        if !language.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err(LocaleError::MalformedLanguage(tag.to_string()));
        }

        let mut script = None;
        let mut region = None;
        for part in parts.iter().skip(1) {
            // Stop at any BCP 47 extension / private-use singleton (`-u-`,
            // `-t-`, `-x-`, etc.) so extension keywords like `-u-ca-buddhist`
            // are never mistaken for region or script subtags.
            if part.len() == 1 && part.chars().all(|c| c.is_ascii_alphanumeric()) {
                break;
            }
            if part.len() == 4 && part.chars().all(|c| c.is_ascii_alphabetic()) {
                if script.is_some() {
                    return Err(LocaleError::DuplicateSubtag("script"));
                }
                script = Some(title_case(part));
                continue;
            }
            if part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()) {
                if region.is_some() {
                    return Err(LocaleError::DuplicateSubtag("region"));
                }
                region = Some(part.to_ascii_uppercase());
                continue;
            }
            if is_numeric_region(part) {
                if region.is_some() {
                    return Err(LocaleError::DuplicateSubtag("region"));
                }
                region = Some(part.to_string());
                continue;
            }
            // A variant subtag. Meneau does not use one, but it does not
            // invalidate the tag either.
        }

        Ok(Self {
            language,
            script,
            region,
        })
    }

    /// Returns the primary language subtag.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// Returns the script subtag, when the tag carries one.
    pub fn script(&self) -> Option<&str> {
        self.script.as_deref()
    }

    /// Returns the region subtag, when the tag carries one.
    pub fn region(&self) -> Option<&str> {
        self.region.as_deref()
    }

    /// Returns the tag without its region subtag.
    ///
    /// This is the form used as the fallback for a regional tag: a catalog
    /// for `en` serves `en-US` when `en-US` itself has no catalog.
    pub fn without_region(&self) -> Locale {
        Locale {
            language: self.language.clone(),
            script: self.script.clone(),
            region: None,
        }
    }

    /// Returns the tag without its script or region subtags.
    pub fn language_only(&self) -> Locale {
        Locale {
            language: self.language.clone(),
            script: None,
            region: None,
        }
    }

    /// Returns the direction that text in this locale is written in.
    ///
    /// The script decides the direction when the tag names one. Otherwise
    /// the language decides it, and a language that is not in the table
    /// falls back to left-to-right.
    ///
    /// The direction feeds the layout: an application passes it to the
    /// root element with
    /// [`Element::direction`](meneau_core::Element::direction), and every
    /// element without a direction of its own follows it.
    pub fn direction(&self) -> meneau_core::TextDirection {
        if let Some(script) = &self.script {
            return script_direction(script);
        }
        language_direction(&self.language)
    }

    /// Returns the fallback chain for this locale, most specific first.
    ///
    /// A regional tag falls back to its language and script, then to the
    /// bare language. The chain never repeats an entry, so a tag without
    /// a script or region yields a single element.
    ///
    /// ```
    /// use meneau_i18n::Locale;
    ///
    /// let locale = Locale::parse("zh-Hans-CN").expect("valid tag");
    /// let chain: Vec<String> = locale.fallback_chain().map(|l| l.to_string()).collect();
    /// assert_eq!(chain, ["zh-Hans-CN", "zh-Hans", "zh"]);
    /// ```
    pub fn fallback_chain(&self) -> impl Iterator<Item = Locale> + '_ {
        let mut chain = vec![self.clone()];
        // A tag without a script and without a region has no narrower
        // form, so both candidates can be the same locale as the tag
        // itself. The chain skips a candidate it already holds.
        for candidate in [self.without_region(), self.language_only()] {
            if !chain.contains(&candidate) {
                chain.push(candidate);
            }
        }
        chain.into_iter()
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.language)?;
        if let Some(script) = &self.script {
            write!(formatter, "-{script}")?;
        }
        if let Some(region) = &self.region {
            write!(formatter, "-{region}")?;
        }
        Ok(())
    }
}

/// The reason a language tag could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LocaleError {
    /// The tag was empty or contained only separators.
    #[error("the locale tag is empty")]
    Empty,
    /// The primary language subtag was not alphabetic.
    #[error("the locale language subtag is malformed: {0}")]
    MalformedLanguage(String),
    /// The tag carried a subtag that was empty.
    #[error("the locale tag has an empty subtag: {0}")]
    EmptySubtag(String),
    /// The tag named the same subtag twice.
    #[error("the locale tag names the {0} subtag twice")]
    DuplicateSubtag(&'static str),
}

fn title_case(part: &str) -> String {
    let mut characters = part.chars();
    let first = characters
        .next()
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or_default();
    let rest: String = characters.map(|c| c.to_ascii_lowercase()).collect();
    format!("{first}{rest}")
}

fn is_numeric_region(part: &str) -> bool {
    part.len() == 3 && part.chars().all(|c| c.is_ascii_digit())
}

fn script_direction(script: &str) -> meneau_core::TextDirection {
    const RTL_SCRIPTS: [&str; 5] = ["Arab", "Hebr", "Syrc", "Thaa", "Nkoo"];
    if RTL_SCRIPTS.contains(&script) {
        meneau_core::TextDirection::Rtl
    } else {
        meneau_core::TextDirection::Ltr
    }
}

fn language_direction(language: &str) -> meneau_core::TextDirection {
    const RTL_LANGUAGES: [&str; 8] = ["ar", "he", "fa", "ur", "yi", "ps", "sd", "ug"];
    if RTL_LANGUAGES.contains(&language) {
        meneau_core::TextDirection::Rtl
    } else {
        meneau_core::TextDirection::Ltr
    }
}

#[test]
fn posix_precedence_and_suffixes() {
    let read = |all: &str, messages: &str| {
        Locale::message_locale(|key| {
            Some(
                match key {
                    "LC_ALL" => all,
                    "LC_MESSAGES" => messages,
                    _ => "ja_JP.UTF-8",
                }
                .to_owned(),
            )
        })
        .map(|l| l.to_string())
    };
    assert_eq!(read("en_US.UTF-8", "fr_CA").as_deref(), Some("en-US"));
    assert_eq!(read("C.UTF-8", "fr_CA@euro").as_deref(), Some("fr-CA"));
    assert_eq!(read("", "POSIX").as_deref(), Some("ja-JP"));
}
