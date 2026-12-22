//! The preferred language for application messages.

use meneau_i18n::Locale;

/// Returns the user's preferred locale as a normalized language tag.
pub fn system_locale_tag() -> Option<String> {
    preferred_locale().map(|locale| locale.to_string())
}

#[cfg(windows)]
fn preferred_locale() -> Option<Locale> {
    // LOCALE_NAME_MAX_LENGTH includes the terminating NUL.
    let mut name = [0u16; 85];
    // SAFETY: name is writable for the supplied number of UTF-16 code units.
    let written = unsafe {
        windows_sys::Win32::Globalization::GetUserDefaultLocaleName(
            name.as_mut_ptr(),
            name.len() as i32,
        )
    };
    let len = usize::try_from(written).ok()?.checked_sub(1)?;
    Locale::parse(&String::from_utf16(name.get(..len)?).ok()?).ok()
}

#[cfg(target_os = "macos")]
fn preferred_locale() -> Option<Locale> {
    // SAFETY: Foundation returns a retained immutable array of language
    // identifiers. firstObject handles empty arrays and retains its NSString.
    let first = unsafe { objc2_foundation::NSLocale::preferredLanguages().firstObject() };
    first
        .and_then(|name| Locale::parse(&name.to_string()).ok())
        .or_else(Locale::from_environment)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn preferred_locale() -> Option<Locale> {
    Locale::from_environment()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_tag_is_canonical_when_available() {
        if let Some(tag) = system_locale_tag() {
            assert_eq!(Locale::parse(&tag).map(|l| l.to_string()), Ok(tag));
        }
    }
}
