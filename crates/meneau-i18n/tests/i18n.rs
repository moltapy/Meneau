//! Tests for locale parsing, catalog lookup, and plural selection.

use meneau_i18n::{
    Catalog, Locale, LocaleError, Localizer, LocalizerError, PluralCategory, PluralRule,
};

#[test]
fn a_tag_parses_into_its_subtags() {
    let locale = Locale::parse("zh-Hans-CN").expect("a valid tag");
    assert_eq!(locale.language(), "zh");
    assert_eq!(locale.script(), Some("Hans"));
    assert_eq!(locale.region(), Some("CN"));
}

#[test]
fn a_tag_parses_regardless_of_case_and_separator() {
    let hyphen = Locale::parse("pt-BR").expect("a valid tag");
    let underscore = Locale::parse("pt_br").expect("a valid tag");
    let upper = Locale::parse("PT-br").expect("a valid tag");
    assert_eq!(hyphen, underscore);
    assert_eq!(hyphen, upper);
    assert_eq!(hyphen.to_string(), "pt-BR");
}

#[test]
fn an_empty_tag_is_rejected() {
    assert_eq!(Locale::parse(""), Err(LocaleError::Empty));
    assert_eq!(Locale::parse("  "), Err(LocaleError::Empty));
    assert_eq!(Locale::parse("---"), Err(LocaleError::Empty));
}

#[test]
fn a_non_alphabetic_language_is_rejected() {
    assert!(matches!(
        Locale::parse("123"),
        Err(LocaleError::MalformedLanguage(_))
    ));
}

#[test]
fn an_empty_subtag_is_rejected() {
    assert_eq!(
        Locale::parse("en--US"),
        Err(LocaleError::EmptySubtag("en--US".to_string()))
    );
}

#[test]
fn a_trailing_separator_is_dropped() {
    let locale = Locale::parse("en-US-").expect("a valid tag");
    assert_eq!(locale.to_string(), "en-US");
}

#[test]
fn a_repeated_region_is_rejected() {
    assert_eq!(
        Locale::parse("en-US-GB"),
        Err(LocaleError::DuplicateSubtag("region"))
    );
}

#[test]
fn a_numeric_region_is_accepted() {
    let locale = Locale::parse("es-419").expect("a valid tag");
    assert_eq!(locale.region(), Some("419"));
}

#[test]
fn the_fallback_chain_narrows_from_specific_to_bare() {
    let locale = Locale::parse("zh-Hans-CN").expect("a valid tag");
    let chain: Vec<String> = locale.fallback_chain().map(|l| l.to_string()).collect();
    assert_eq!(chain, ["zh-Hans-CN", "zh-Hans", "zh"]);

    let regional = Locale::parse("en-US").expect("a valid tag");
    let chain: Vec<String> = regional.fallback_chain().map(|l| l.to_string()).collect();
    assert_eq!(chain, ["en-US", "en"]);

    let bare = Locale::parse("en").expect("a valid tag");
    let chain: Vec<String> = bare.fallback_chain().map(|l| l.to_string()).collect();
    assert_eq!(chain, ["en"]);
}

#[test]
fn the_direction_follows_the_script_or_the_language() {
    assert_eq!(
        Locale::parse("ar").expect("a valid tag").direction(),
        meneau_core::TextDirection::Rtl
    );
    assert_eq!(
        Locale::parse("he-IL").expect("a valid tag").direction(),
        meneau_core::TextDirection::Rtl
    );
    assert_eq!(
        Locale::parse("en").expect("a valid tag").direction(),
        meneau_core::TextDirection::Ltr
    );
    // The script wins over the language.
    assert_eq!(
        Locale::parse("ar-Latn").expect("a valid tag").direction(),
        meneau_core::TextDirection::Ltr
    );
}

#[test]
fn a_named_placeholder_is_interpolated() {
    let mut catalog = Catalog::new("en");
    catalog.set("greeting", "Hello, {name}!");
    assert_eq!(
        catalog.get("greeting", &[("name", "Ada")]),
        Some("Hello, Ada!".to_string())
    );
}

#[test]
fn a_positional_placeholder_is_interpolated() {
    let mut catalog = Catalog::new("en");
    catalog.set("ordered", "{0} before {1}");
    assert_eq!(
        catalog.get("ordered", &[("a", "one"), ("b", "two")]),
        Some("one before two".to_string())
    );
}

#[test]
fn an_unknown_placeholder_is_left_in_place() {
    let mut catalog = Catalog::new("en");
    catalog.set("greeting", "Hello, {name}!");
    assert_eq!(
        catalog.get("greeting", &[]),
        Some("Hello, {name}!".to_string())
    );
}

#[test]
fn a_missing_key_is_reported_as_absent() {
    let catalog = Catalog::new("en");
    assert_eq!(catalog.get("missing", &[]), None);
    assert!(!catalog.contains("missing"));
}

#[test]
fn a_plural_message_selects_the_form_of_the_count() {
    let mut catalog = Catalog::new("en");
    catalog.set("files", "one: {count} file\nother: {count} files");
    assert_eq!(
        catalog.get_plural("files", 1, &[]),
        Some("1 file".to_string())
    );
    assert_eq!(
        catalog.get_plural("files", 5, &[]),
        Some("5 files".to_string())
    );
}

#[test]
fn a_plural_message_without_forms_stays_one_message() {
    let mut catalog = Catalog::new("en");
    catalog.set("files", "{count} files");
    assert_eq!(
        catalog.get_plural("files", 3, &[]),
        Some("3 files".to_string())
    );
}

#[test]
fn the_slavic_rule_selects_few_and_many() {
    let rule = PluralRule::Slavic;
    assert_eq!(rule.select(1), PluralCategory::One);
    assert_eq!(rule.select(21), PluralCategory::One);
    assert_eq!(rule.select(2), PluralCategory::Few);
    assert_eq!(rule.select(24), PluralCategory::Few);
    assert_eq!(rule.select(5), PluralCategory::Many);
    assert_eq!(rule.select(11), PluralCategory::Many);
    assert_eq!(rule.select(1_000_000), PluralCategory::Many);
}

#[test]
fn the_arabic_rule_selects_all_six_categories() {
    let rule = PluralRule::Arabic;
    assert_eq!(rule.select(0), PluralCategory::Zero);
    assert_eq!(rule.select(1), PluralCategory::One);
    assert_eq!(rule.select(2), PluralCategory::Two);
    assert_eq!(rule.select(3), PluralCategory::Few);
    assert_eq!(rule.select(11), PluralCategory::Many);
    assert_eq!(rule.select(100), PluralCategory::Other);
}

#[test]
fn the_arabic_rule_counts_on_the_remainder() {
    let rule = PluralRule::Arabic;
    assert_eq!(rule.select(103), PluralCategory::Few);
    assert_eq!(rule.select(111), PluralCategory::Many);
    assert_eq!(rule.select(101), PluralCategory::Other);
}

#[test]
fn the_latvian_rule_separates_zero() {
    let rule = PluralRule::Latvian;
    assert_eq!(rule.select(0), PluralCategory::Zero);
    assert_eq!(rule.select(10), PluralCategory::Zero);
    assert_eq!(rule.select(11), PluralCategory::Zero);
    assert_eq!(rule.select(1), PluralCategory::One);
    assert_eq!(rule.select(21), PluralCategory::One);
    assert_eq!(rule.select(2), PluralCategory::Other);
}

#[test]
fn the_french_rule_counts_zero_as_singular() {
    let rule = PluralRule::for_language("fr");
    assert_eq!(rule.select(0), PluralCategory::One);
    assert_eq!(rule.select(1), PluralCategory::One);
    assert_eq!(rule.select(2), PluralCategory::Other);
}

#[test]
fn an_unknown_language_falls_back_to_other() {
    assert_eq!(
        PluralRule::for_language("zz").select(1),
        PluralCategory::Other
    );
}

#[test]
fn a_localizer_falls_back_from_a_regional_tag_to_the_language() {
    let mut english = Catalog::new("en");
    english.set("greeting", "Hello!");

    let mut localizer = Localizer::new();
    localizer
        .add_catalog(english)
        .expect("the catalog has a locale");
    localizer.set_locale(Locale::parse("en-GB").expect("a valid tag"));

    assert_eq!(localizer.get("greeting", &[]), Some("Hello!".to_string()));
}

#[test]
fn a_localizer_falls_back_to_the_fallback_locale() {
    let mut english = Catalog::new("en");
    english.set("greeting", "Hello!");

    let mut localizer = Localizer::new();
    localizer
        .add_catalog(english)
        .expect("the catalog has a locale");
    localizer.set_locale(Locale::parse("fr").expect("a valid tag"));
    localizer.set_fallback(Locale::parse("en").expect("a valid tag"));

    assert_eq!(localizer.get("greeting", &[]), Some("Hello!".to_string()));
}

#[test]
fn a_localizer_prefers_the_active_locale_over_the_fallback() {
    let mut english = Catalog::new("en");
    english.set("greeting", "Hello!");
    let mut french = Catalog::new("fr");
    french.set("greeting", "Bonjour !");

    let mut localizer = Localizer::new();
    localizer
        .add_catalog(english)
        .expect("the catalog has a locale");
    localizer
        .add_catalog(french)
        .expect("the catalog has a locale");
    localizer.set_locale(Locale::parse("fr").expect("a valid tag"));

    assert_eq!(
        localizer.get("greeting", &[]),
        Some("Bonjour !".to_string())
    );
}

#[test]
fn a_localizer_without_a_locale_only_serves_a_single_catalog() {
    let mut french = Catalog::new("fr");
    french.set("greeting", "Bonjour !");
    let mut german = Catalog::new("de");
    german.set("greeting", "Hallo!");

    // Two loaded languages and no configured locale: the lookup must not
    // return whichever catalog happened to be registered first.
    let mut localizer = Localizer::new();
    localizer
        .add_catalog(french.clone())
        .expect("the catalog has a locale");
    localizer
        .add_catalog(german)
        .expect("the catalog has a locale");
    assert_eq!(localizer.get("greeting", &[]), None);
    assert_eq!(localizer.get_plural("greeting", 1, &[]), None);

    // The single-catalog application keeps its convenience path.
    let mut single = Localizer::new();
    single
        .add_catalog(french)
        .expect("the catalog has a locale");
    assert_eq!(single.get("greeting", &[]), Some("Bonjour !".to_string()));

    // An empty localizer answers nothing either.
    assert_eq!(Localizer::new().get("greeting", &[]), None);
}

#[test]
fn a_configured_locale_never_leaks_into_another_language() {
    let mut french = Catalog::new("fr");
    french.set("greeting", "Bonjour !");
    let mut german = Catalog::new("de");
    german.set("only_german", "Nur Deutsch");

    let mut localizer = Localizer::new();
    localizer
        .add_catalog(french)
        .expect("the catalog has a locale");
    localizer
        .add_catalog(german)
        .expect("the catalog has a locale");
    localizer.set_locale(Locale::parse("fr").expect("a valid tag"));

    assert_eq!(localizer.get("only_german", &[]), None);
    assert_eq!(
        localizer.get("greeting", &[]),
        Some("Bonjour !".to_string())
    );
}

#[test]
fn a_localizer_reports_the_direction_of_the_active_locale() {
    let mut localizer = Localizer::new();
    localizer.set_locale(Locale::parse("ar").expect("a valid tag"));
    assert_eq!(localizer.direction(), meneau_core::TextDirection::Rtl);

    let empty = Localizer::new();
    assert_eq!(empty.direction(), meneau_core::TextDirection::Ltr);
}

#[test]
fn a_catalog_without_a_locale_is_rejected() {
    let mut localizer = Localizer::new();
    let catalog = Catalog::new("");
    assert!(catalog.locale().is_none());
    assert!(matches!(
        localizer.add_catalog(catalog),
        Err(LocalizerError::CatalogWithoutLocale)
    ));
    assert_eq!(localizer.len(), 0);
}

#[test]
fn bcp47_extensions_and_posix_suffixes_parse_without_corrupting_region() {
    let ext = Locale::parse("en-u-ca-buddhist").expect("bcp47 extension");
    assert_eq!(ext.language(), "en");
    assert_eq!(ext.region(), None);

    let ext_region = Locale::parse("en-US-u-ca-gregory").expect("region + extension");
    assert_eq!(ext_region.language(), "en");
    assert_eq!(ext_region.region(), Some("US"));

    let posix = Locale::parse("en_US.UTF-8").expect("posix utf8");
    assert_eq!(posix.language(), "en");
    assert_eq!(posix.region(), Some("US"));

    let urdu = Locale::parse("ur-PK").expect("urdu");
    assert_eq!(urdu.direction(), meneau_core::TextDirection::Rtl);
}

#[test]
fn cldr_plurals_escaped_braces_and_strict_fallback_work() {
    // Myanmar / Khmer / Lao have no plural forms in CLDR.
    for lang in ["my", "km", "lo"] {
        assert_eq!(
            PluralRule::for_language(lang).select(1),
            PluralCategory::Other
        );
    }
    // Bengali / Hindi / Persian treat 0 and 1 as One.
    for lang in ["bn", "hi", "fa"] {
        assert_eq!(
            PluralRule::for_language(lang).select(0),
            PluralCategory::One
        );
        assert_eq!(
            PluralRule::for_language(lang).select(1),
            PluralCategory::One
        );
        assert_eq!(
            PluralRule::for_language(lang).select(2),
            PluralCategory::Other
        );
    }
    // Icelandic: 1 and 21 are One, 11 is Other.
    let icelandic = PluralRule::for_language("is");
    assert_eq!(icelandic.select(1), PluralCategory::One);
    assert_eq!(icelandic.select(21), PluralCategory::One);
    assert_eq!(icelandic.select(11), PluralCategory::Other);
    // Polish: 1 -> One, 2/22 -> Few, 5/12/21 -> Many.
    let polish = PluralRule::for_language("pl");
    assert_eq!(polish.select(1), PluralCategory::One);
    assert_eq!(polish.select(2), PluralCategory::Few);
    assert_eq!(polish.select(22), PluralCategory::Few);
    assert_eq!(polish.select(12), PluralCategory::Many);
    assert_eq!(polish.select(21), PluralCategory::Many);
    // Czech: 1 -> One, 2..=4 -> Few, 5 -> Other.
    let czech = PluralRule::for_language("cs");
    assert_eq!(czech.select(1), PluralCategory::One);
    assert_eq!(czech.select(3), PluralCategory::Few);
    assert_eq!(czech.select(5), PluralCategory::Other);

    // Escaped braces produce literal `{` and `}`.
    let mut en = Catalog::new("en");
    en.set("tpl", "Use {{name}} for {name}.");
    assert_eq!(
        en.get("tpl", &[("name", "Ada")]),
        Some("Use {name} for Ada.".to_string())
    );

    // Unrelated loaded language (de) must not leak into fr -> en fallback.
    let mut de = Catalog::new("de");
    de.set("only_de", "Nur Deutsch");
    let mut fr = Catalog::new("fr");
    fr.set("hi", "Bonjour");
    let mut localizer = Localizer::new();
    localizer.add_catalog(de).unwrap();
    localizer.add_catalog(en).unwrap();
    localizer.add_catalog(fr).unwrap();
    localizer.set_locale(Locale::parse("fr").unwrap());
    localizer.set_fallback(Locale::parse("en").unwrap());
    assert_eq!(localizer.get("only_de", &[]), None);
}
