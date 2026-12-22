//! Plural categories and the rules that select them.
//!
//! The Unicode CLDR defines a small number of plural categories and
//! assigns each language a rule that maps a count onto a category. Meneau
//! implements the rule families that cover the common languages and
//! falls back to [`PluralCategory::Other`] for a language it does not know.
//! This integer cardinal subset approximates some languages. Fractional
//! counts and regional exceptions are outside its scope.
//!
//! The rules follow the CLDR cardinal rules for the families Meneau
//! distinguishes. A language whose CLDR rule names a category Meneau does
//! not model, such as the two form of Hebrew, uses the closest family
//! Meneau has. A rule is selected from the primary language subtag of a
//! locale, so a regional tag inherits the rule of its language.

use std::fmt;

/// The plural category of a count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum PluralCategory {
    /// The count is zero.
    Zero,
    /// The count is one.
    One,
    /// The count is two.
    Two,
    /// The count is a small, non-zero number.
    Few,
    /// The count is a large number.
    Many,
    /// Any other count. Every language defines this category.
    Other,
}

impl PluralCategory {
    /// Returns the category a selector names.
    ///
    /// The selector is matched case-insensitively.
    pub fn parse(selector: &str) -> Option<Self> {
        match selector.trim().to_ascii_lowercase().as_str() {
            "zero" => Some(Self::Zero),
            "one" => Some(Self::One),
            "two" => Some(Self::Two),
            "few" => Some(Self::Few),
            "many" => Some(Self::Many),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    /// Returns the name of this category.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for PluralCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// A rule that maps a count onto a plural category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PluralRule {
    /// One form for one, another for every other count.
    ///
    /// This is the rule of English, German, Dutch, Swedish, and the other
    /// languages whose only distinction is singular against plural.
    OneOther,
    /// One form for zero and one, another for every other count.
    ///
    /// This is the rule of French and Portuguese.
    ZeroOneOther,
    /// The rule of Latvian: zero for counts ending in zero and for the
    /// teens, one for counts ending in one, and other for the rest.
    Latvian,
    /// The rule of the Slavic languages: one for counts ending in one
    /// except eleven, few for counts ending in two to four except
    /// twelve to fourteen, many for the rest.
    Slavic,
    /// One form for every count.
    ///
    /// This is the rule of the languages that do not distinguish a
    /// singular form, such as Japanese, Chinese, and Korean.
    Other,
    /// The rule of Arabic: zero, one, two, few, many, and other.
    Arabic,
    /// The rule of Icelandic: one for counts ending in 1 except 11, other for the rest.
    Icelandic,
    /// The rule of Polish: one for 1, few for counts ending in 2..=4 except 12..=14,
    /// and many for all other integer counts.
    Polish,
    /// The rule of Czech and Slovak: one for 1, few for 2..=4, other for the rest.
    Czech,
}

impl PluralRule {
    /// Returns the rule of a language.
    ///
    /// The language is the primary subtag of a locale tag. A language that
    /// is not in the table uses [`PluralRule::Other`].
    pub fn for_language(language: &str) -> Self {
        match language {
            // Languages with singular strictly for `n == 1`.
            "en" | "de" | "nl" | "sv" | "da" | "nb" | "nn" | "no" | "fi" | "et" | "el" | "he"
            | "it" | "es" | "ca" | "hu" | "tr" | "sw" | "ur" | "az" | "ka" | "eu" | "sq" | "ta"
            | "te" | "ml" | "ne" | "or" | "si" => Self::OneOther,
            // Languages where CLDR assigns both 0 and 1 to `One`.
            "fr" | "pt" | "hi" | "fa" | "bn" | "gu" | "mr" | "kn" | "pa" => Self::ZeroOneOther,
            // Icelandic: `n % 10 == 1 && n % 100 != 11`.
            "is" => Self::Icelandic,
            // Polish: `1 -> One`, `2..=4 (not 12..=14) -> Few`, else `Many`.
            "pl" => Self::Polish,
            // Czech and Slovak: `1 -> One`, `2..=4 -> Few`, else `Other`.
            "cs" | "sk" => Self::Czech,
            // Latvian separates zero.
            "lv" => Self::Latvian,
            // East/South Slavic languages.
            "ru" | "uk" | "be" | "sr" | "hr" | "bs" | "sh" => Self::Slavic,
            // Arabic uses all six categories.
            "ar" => Self::Arabic,
            // Languages without cardinal plural distinctions in CLDR.
            "ja" | "zh" | "ko" | "th" | "vi" | "id" | "ms" | "yue" | "fil" | "my" | "km" | "lo" => {
                Self::Other
            }
            _ => Self::Other,
        }
    }

    /// Returns the category this rule assigns to a count.
    pub fn select(self, count: u64) -> PluralCategory {
        match self {
            Self::OneOther => {
                if count == 1 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
            Self::ZeroOneOther => {
                if count <= 1 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
            Self::Latvian => {
                let remainder = count % 100;
                let last = count % 10;
                if last == 0 || (11..=19).contains(&remainder) {
                    PluralCategory::Zero
                } else if last == 1 && remainder != 11 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
            Self::Slavic => {
                let last_two = count % 100;
                let last = count % 10;
                if last == 1 && last_two != 11 {
                    PluralCategory::One
                } else if (2..=4).contains(&last) && !(12..=14).contains(&last_two) {
                    PluralCategory::Few
                } else if last == 0 || (5..=9).contains(&last) || (11..=14).contains(&last_two) {
                    PluralCategory::Many
                } else {
                    PluralCategory::Other
                }
            }
            Self::Other => PluralCategory::Other,
            Self::Arabic => {
                let remainder = count % 100;
                if count == 0 {
                    PluralCategory::Zero
                } else if count == 1 {
                    PluralCategory::One
                } else if count == 2 {
                    PluralCategory::Two
                } else if (3..=10).contains(&remainder) {
                    PluralCategory::Few
                } else if (11..=99).contains(&remainder) {
                    PluralCategory::Many
                } else {
                    PluralCategory::Other
                }
            }
            Self::Icelandic => {
                if count % 10 == 1 && count % 100 != 11 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
            Self::Polish => {
                let last_two = count % 100;
                let last = count % 10;
                if count == 1 {
                    PluralCategory::One
                } else if (2..=4).contains(&last) && !(12..=14).contains(&last_two) {
                    PluralCategory::Few
                } else {
                    PluralCategory::Many
                }
            }
            Self::Czech => match count {
                1 => PluralCategory::One,
                2..=4 => PluralCategory::Few,
                _ => PluralCategory::Other,
            },
        }
    }
}
