//! The texts of the notifications the system itself sends, in the product's
//! languages (`notice_text/<locale>.toml`). A sender words a notification in
//! the language of its recipient's account when it sends it; what is stored
//! is the text, so a later change of the language leaves it as it is.

use crate::{get_buckyos_api_runtime, SystemConfigClient};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

/// The language of an account that has not chosen one (it never opened the
/// Desktop), and of a text a language lacks.
pub const DEFAULT_LOCALE: &str = "en";

const TEXTS: [(&str, &str); 10] = [
    (DEFAULT_LOCALE, include_str!("notice_text/en.toml")),
    ("zh-CN", include_str!("notice_text/zh-CN.toml")),
    ("zh-TW", include_str!("notice_text/zh-TW.toml")),
    ("ja", include_str!("notice_text/ja.toml")),
    ("ko", include_str!("notice_text/ko.toml")),
    ("fr", include_str!("notice_text/fr.toml")),
    ("de", include_str!("notice_text/de.toml")),
    ("es", include_str!("notice_text/es.toml")),
    ("ru", include_str!("notice_text/ru.toml")),
    ("ar", include_str!("notice_text/ar.toml")),
];

static TABLES: LazyLock<HashMap<&'static str, toml::Table>> = LazyLock::new(|| {
    TEXTS
        .iter()
        .map(|(locale, text)| (*locale, toml::from_str(text).unwrap_or_default()))
        .collect()
});

/// The product language of a BCP 47 tag (`ja-JP`, `zh-Hant-HK`), as
/// `matchSupportedLocale` of `src/apps/shared/locale.ts` has it.
pub fn supported_locale(tag: &str) -> Option<&'static str> {
    let tag = tag.trim().replace('_', "-").to_lowercase();
    let find = |wanted: &str| {
        TEXTS
            .iter()
            .map(|(locale, _)| *locale)
            .find(|locale| locale.eq_ignore_ascii_case(wanted))
    };
    let mut parts = tag.split('-');
    let language = parts.next()?;
    if language != "zh" {
        return find(language);
    }
    let chinese = |part: &str| match part {
        "cn" | "sg" | "my" | "hans" => Some("zh-CN"),
        "tw" | "hk" | "mo" | "hant" => Some("zh-TW"),
        _ => None,
    };
    Some(parts.take(2).find_map(chinese).unwrap_or("zh-CN"))
}

/// The account's appearance: the desktop state all its devices share.
pub fn user_appearance_key(user_id: &str) -> String {
    format!("users/{user_id}/desktop/default/appearance")
}

fn locale_of_appearance(appearance: &str) -> Option<&'static str> {
    let appearance: Value = serde_json::from_str(appearance).ok()?;
    supported_locale(appearance["locale"].as_str()?)
}

impl SystemConfigClient {
    /// The language the account uses the Desktop in; [`DEFAULT_LOCALE`]
    /// when there is none or it cannot be read.
    pub async fn get_user_locale(&self, user_id: &str) -> &'static str {
        match self.get(&user_appearance_key(user_id)).await {
            Ok(value) => locale_of_appearance(&value.value),
            Err(_) => None,
        }
        .unwrap_or(DEFAULT_LOCALE)
    }
}

/// [`SystemConfigClient::get_user_locale`] with this process's identity.
pub async fn user_locale(user_id: &str) -> &'static str {
    let Ok(runtime) = get_buckyos_api_runtime() else {
        return DEFAULT_LOCALE;
    };
    match runtime.get_system_config_client().await {
        Ok(client) => client.get_user_locale(user_id).await,
        Err(_) => DEFAULT_LOCALE,
    }
}

/// The text `key` (`<table>.<name>`) in `locale`, `{name}` replaced.
pub fn notice_text(locale: &str, key: &str, vars: &[(&str, &str)]) -> String {
    let find = |locale: &str| -> Option<&'static str> {
        let (table, name) = key.split_once('.')?;
        TABLES.get(locale)?.get(table)?.get(name)?.as_str()
    };
    let template = supported_locale(locale)
        .and_then(find)
        .or_else(|| find(DEFAULT_LOCALE))
        .unwrap_or(key);
    fill_text(template, vars)
}

/// Sentences of one message: a space between them, none after full-width punctuation.
pub fn join_sentences(sentences: &[String]) -> String {
    let mut text = String::new();
    for sentence in sentences {
        if !text.is_empty() && !text.ends_with(['。', '）']) {
            text.push(' ');
        }
        text.push_str(sentence);
    }
    text
}

/// `{name}` of a template replaced in one pass: a value is never read as a
/// template, and an unknown name stays as written.
pub fn fill_text(template: &str, vars: &[(&str, &str)]) -> String {
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let known = rest.find('}').and_then(|end| {
            let (_, value) = vars.iter().find(|(name, _)| *name == &rest[1..end])?;
            Some((end, value))
        });
        match known {
            Some((end, value)) => {
                text.push_str(value);
                rest = &rest[end + 1..];
            }
            None => {
                text.push('{');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn names(text: &str) -> BTreeSet<&str> {
        text.split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}').map(|(name, _)| name))
            .collect()
    }

    fn texts(source: &str) -> BTreeMap<String, String> {
        let tables: toml::Table = toml::from_str(source).unwrap();
        tables
            .iter()
            .flat_map(|(table, texts)| {
                texts.as_table().unwrap().iter().map(move |(name, text)| {
                    (format!("{table}.{name}"), text.as_str().unwrap().to_string())
                })
            })
            .collect()
    }

    #[test]
    fn every_language_has_every_text_with_its_variables() {
        let english = texts(TEXTS[0].1);
        for (locale, source) in TEXTS {
            let texts = texts(source);
            assert_eq!(texts.keys().collect::<Vec<_>>(), english.keys().collect::<Vec<_>>(), "{locale}");
            for (key, text) in &texts {
                assert!(!text.trim().is_empty(), "{locale} {key}");
                assert_eq!(names(text), names(&english[key]), "{locale} {key}");
            }
        }
    }

    #[test]
    fn a_text_is_in_the_language_asked_for_or_in_english() {
        let vars = [("name", "Bob"), ("url", "https://x/{name}")];
        assert_eq!(notice_text("zh-CN", "homestation.mention", &vars), "Bob 提到了你");
        assert_eq!(notice_text("en", "homestation.mention", &vars), "Bob mentioned you");
        assert_eq!(notice_text("pt", "homestation.mention", &vars), "Bob mentioned you");
        assert_eq!(notice_text("en", "notify.open", &vars), "Open: https://x/{name}");
        assert_eq!(fill_text("{a} {b {name}", &vars), "{a} {b Bob");
        assert_eq!(join_sentences(&["A.".into(), "B.".into()]), "A. B.");
        assert_eq!(join_sentences(&["甲。".into(), "乙。".into()]), "甲。乙。");
    }

    #[test]
    fn tags_and_stored_appearances_give_a_product_language() {
        for (tag, locale) in [
            ("en-US", Some("en")),
            ("zh", Some("zh-CN")),
            ("zh-Hans-TW", Some("zh-CN")),
            ("zh-Hant-HK", Some("zh-TW")),
            ("zh_TW", Some("zh-TW")),
            ("JA-jp", Some("ja")),
            ("pt-BR", None),
            ("", None),
        ] {
            assert_eq!(supported_locale(tag), locale, "{tag}");
        }
        assert_eq!(locale_of_appearance(r#"{"theme":"dark","locale":"ko"}"#), Some("ko"));
        for none in ["null", "{}", r#"{"locale":null}"#, r#"{"locale":"xx"}"#, "not json"] {
            assert_eq!(locale_of_appearance(none), None, "{none}");
        }
    }
}
