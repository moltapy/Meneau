use meneau::i18n::{Catalog, Locale, Localizer};

fn main() {
    let mut english = Catalog::new("en");
    english.set("files", "one: {count} file\nother: {count} files");
    english.set("undo", "Undo");
    let mut chinese = Catalog::new("zh");
    chinese.set("files", "{count} 个文件");
    let mut messages = Localizer::new();
    messages.add_catalog(english).unwrap();
    messages.add_catalog(chinese).unwrap();
    messages.set_fallback(Locale::parse("en").unwrap());
    messages.set_locale(Locale::parse("zh-CN").unwrap());
    let files = messages.get_plural("files", 2, &[]).unwrap();
    assert_eq!(files, "2 个文件");
    assert_eq!(messages.get("undo", &[]).as_deref(), Some("Undo"));
    println!("{files}");
    messages.set_locale(Locale::parse("en").unwrap());
    assert_eq!(messages.get_plural("files", 1, &[]).unwrap(), "1 file");
    assert_eq!(messages.get_plural("files", 2, &[]).unwrap(), "2 files");
}

#[test]
fn language_fallback_and_plural_forms() {
    main()
}
