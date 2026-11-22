//! Interface language: catalogues in `locales/*.yml`, switched at runtime.
//!
//! UI strings go through [`t!`]; `en` is both the fallback and the source
//! of truth (the English text in the code becomes the catalogue default).
//! The chosen language is a stored preference (`prefs.lang`); egui's
//! immediate mode picks a new locale up on the very next frame, so
//! switching needs no restart.

pub use rust_i18n::t;

/// Resolve a `prefs::LANGS` key to a locale and make it active. `"auto"`
/// follows `LC_ALL`/`LANG` like every other Linux program: Chinese only
/// when the system says so. Call once after loading preferences, and
/// again when the user picks another language in Settings.
pub fn apply(pref: &str) {
    let locale = match pref {
        "en" | "zh-CN" => pref,
        _ => {
            let zh = ["LC_ALL", "LANG"]
                .iter()
                .filter_map(|key| std::env::var(key).ok())
                .any(|v| v.starts_with("zh"));
            if zh { "zh-CN" } else { "en" }
        }
    };
    rust_i18n::set_locale(locale);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_pref_falls_back_without_panicking() {
        apply("bogus");
        apply("en");
        assert_eq!(&*rust_i18n::locale(), "en");
        apply("zh-CN");
        assert_eq!(&*rust_i18n::locale(), "zh-CN");
    }

    #[test]
    fn both_catalogues_parse() {
        apply("en");
        assert_eq!(&*t!("settings.title"), "Settings");
        apply("zh-CN");
        assert_eq!(&*t!("settings.title"), "设置");
        apply("en");
    }
}
