//! Textes en français ou en anglais, selon la langue du système.

use objc2_foundation::NSLocale;
use std::sync::OnceLock;

pub fn t<'a>(fr: &'a str, en: &'a str) -> &'a str {
    static FRENCH: OnceLock<bool> = OnceLock::new();
    let french = *FRENCH.get_or_init(|| {
        NSLocale::preferredLanguages().firstObject().is_some_and(|l| l.to_string().starts_with("fr"))
    });
    if french { fr } else { en }
}
