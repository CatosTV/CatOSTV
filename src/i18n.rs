//! Interface language: catalogues in `locales/*.yml`, switched at runtime.
//!
//! UI strings go through [`t!`]; `en` is both the fallback and the source
//! of truth (the English text in the code becomes the catalogue default).
//! The chosen language is a stored preference (`prefs.lang`); egui's
//! immediate mode picks a new locale up on the very next frame, so
//! switching needs no restart.

pub use rust_i18n::t;

/// Translate a whole English sentence used as the key (source-as-key:
/// no catalogue entry falls back to the key itself, so untranslated
/// text renders as it always did). Owned return suits display sites.
pub fn tr(text: &str) -> String {
    t!(text).to_string()
}

/// Apply the interface preference. Auto follows the system's message locale.
pub fn apply(pref: &str) {
    rust_i18n::set_locale(resolve_locale(pref, |key| std::env::var(key).ok()));
}

fn resolve_locale(pref: &str, read_var: impl Fn(&str) -> Option<String>) -> &'static str {
    match pref {
        "en" => "en",
        "zh-CN" => "zh-CN",
        _ => {
            let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .filter_map(read_var)
                .find(|v| !v.is_empty())
                .unwrap_or_default();
            if locale.split(['_', '-', '.', '@']).next() == Some("zh") {
                "zh-CN"
            } else {
                "en"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_choice_and_message_locale_precedence() {
        let vars = |key: &str| match key {
            "LC_ALL" => Some("C".into()),
            "LC_MESSAGES" => Some("zh_CN.UTF-8".into()),
            "LANG" => Some("en_US.UTF-8".into()),
            _ => None,
        };
        assert_eq!(resolve_locale("auto", vars), "en");
        assert_eq!(resolve_locale("zh-CN", vars), "zh-CN");
        let no_override = |key: &str| if key == "LC_ALL" { None } else { vars(key) };
        assert_eq!(resolve_locale("auto", no_override), "zh-CN");
        assert_eq!(resolve_locale("en", no_override), "en");
        assert_eq!(resolve_locale("bogus", |_| None), "en");
    }

    #[test]
    fn source_as_key_round_trip() {
        // Untranslated keys fall back to the key itself in either locale.
        assert_eq!(
            t!("Some sentence never catalogued", locale = "en"),
            "Some sentence never catalogued"
        );
        assert_eq!(t!("Theme", locale = "zh-CN"), "主题");
        assert_eq!(t!("Off", locale = "zh-CN"), "关");
        assert_eq!(t!("简体中文", locale = "zh-CN"), "简体中文");
    }

    #[test]
    fn both_catalogues_parse() {
        assert_eq!(t!("settings.title", locale = "en"), "Settings");
        assert_eq!(t!("settings.title", locale = "zh-CN"), "设置");
    }
}
