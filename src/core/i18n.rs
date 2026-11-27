//! Gettext `.po` translation loading and lookup.

use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

include!(concat!(env!("OUT_DIR"), "/locales_generated.rs"));

#[derive(Clone, Debug)]
pub struct Translator {
    pub locale: String,
    strings: HashMap<String, String>,
}

impl Default for Translator {
    fn default() -> Self {
        Self { locale: "en-US".into(), strings: HashMap::new() }
    }
}

impl Translator {
    pub fn load(locale: &str) -> Self {
        let locale = normalize_locale(locale).unwrap_or_else(|| "en-US".into());
        let strings = LOCALES
            .iter()
            .find(|(name, _)| *name == locale)
            .map(|(_, source)| parse_po(source))
            .unwrap_or_default();
        Self { locale, strings }
    }

    pub fn t<'a>(&'a self, message: &'a str) -> &'a str {
        self.strings.get(message).map(String::as_str).unwrap_or(message)
    }

    pub fn translate(&self, message: &str) -> String {
        self.t(message).to_string()
    }
}

pub fn available_locales() -> Vec<&'static str> {
    let mut locales: Vec<_> = LOCALES.iter().map(|(name, _)| *name).collect();
    locales.sort_unstable();
    locales
}

fn normalize_locale(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let value = value.split('.').next().unwrap_or(value);
    let value = value.replace('_', "-");
    if let Some(exact) = LOCALES.iter().find(|(name, _)| name.eq_ignore_ascii_case(&value)) {
        return Some(exact.0.to_string());
    }
    let language = value.split('-').next().unwrap_or(&value);
    LOCALES
        .iter()
        .find(|(name, _)| name.split('-').next() == Some(language))
        .map(|(name, _)| name.to_string())
}

/// Locale picked from configuration, then the environment.
pub fn detect_locale(configured: Option<&str>) -> String {
    if let Some(configured) = configured {
        if let Some(locale) = normalize_locale(configured) {
            return locale;
        }
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var) {
            if let Some(locale) = normalize_locale(&value) {
                return locale;
            }
        }
    }
    "en-US".into()
}

fn unquote(line: &str) -> String {
    let line = line.trim();
    let line = line.strip_prefix('"').unwrap_or(line);
    let line = line.strip_suffix('"').unwrap_or(line);
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn parse_po(source: &str) -> HashMap<String, String> {
    let mut result = HashMap::new();
    let mut msgid = String::new();
    let mut msgstr = String::new();
    let mut mode = "";
    let mut fuzzy = false;

    let flush = |msgid: &mut String, msgstr: &mut String, fuzzy: &mut bool, map: &mut HashMap<String, String>| {
        if !*fuzzy && !msgid.is_empty() && !msgstr.is_empty() {
            map.insert(std::mem::take(msgid), std::mem::take(msgstr));
        } else {
            msgid.clear();
            msgstr.clear();
        }
        *fuzzy = false;
    };

    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() {
            flush(&mut msgid, &mut msgstr, &mut fuzzy, &mut result);
            mode = "";
            continue;
        }
        if line.starts_with("#~") {
            continue;
        }
        if line.starts_with("#,") {
            fuzzy = line.contains("fuzzy");
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("msgid ") {
            if !msgid.is_empty() {
                flush(&mut msgid, &mut msgstr, &mut fuzzy, &mut result);
            }
            msgid = unquote(rest);
            mode = "id";
        } else if let Some(rest) = line.strip_prefix("msgid_plural ") {
            // Plurals are not modelled; keep the singular id.
            let _ = rest;
            mode = "plural";
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            msgstr = unquote(rest);
            mode = "str";
        } else if line.starts_with("msgstr[") {
            if let Some(rest) = line.splitn(2, ' ').nth(1) {
                msgstr = unquote(rest);
                mode = "str";
            }
        } else if line.starts_with('"') {
            let value = unquote(line);
            match mode {
                "id" => msgid.push_str(&value),
                "str" => msgstr.push_str(&value),
                _ => {}
            }
        }
    }
    flush(&mut msgid, &mut msgstr, &mut fuzzy, &mut result);
    result.remove("");
    result
}

static EN: LazyLock<Translator> = LazyLock::new(|| Translator::load("en-US"));
static CURRENT: LazyLock<RwLock<Translator>> =
    LazyLock::new(|| RwLock::new(Translator::load("en-US")));

pub fn fallback() -> &'static Translator {
    &EN
}

/// Switch the UI language used by all screens.
pub fn set_locale(locale: &str) {
    if let Ok(mut current) = CURRENT.write() {
        *current = Translator::load(locale);
    }
}

/// Translate a message using the active UI language.
pub fn t(message: &str) -> String {
    CURRENT
        .read()
        .map(|translator| translator.translate(message))
        .unwrap_or_else(|_| message.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_po_entries() {
        let source = r#"
msgid ""
msgstr "Content-Type: text/plain"

#, fuzzy
msgid "Skip me"
msgstr "Fuzzy"

msgid "New tab"
msgstr "Neuer Tab"

msgid "multi"
msgstr "line "
"continued"
"#;
        let map = parse_po(source);
        assert_eq!(map.get("New tab").map(String::as_str), Some("Neuer Tab"));
        assert_eq!(map.get("multi").map(String::as_str), Some("line continued"));
        assert!(!map.contains_key("Skip me"));
        assert!(!map.contains_key(""));
    }

    #[test]
    fn normalizes_locales() {
        assert_eq!(normalize_locale("de_DE.UTF-8").as_deref(), Some("de-DE"));
        assert_eq!(normalize_locale("ja").as_deref(), Some("ja-JP"));
        assert_eq!(normalize_locale("nope"), None);
    }

    #[test]
    fn translator_falls_back_to_source() {
        let translator = Translator::default();
        assert_eq!(translator.t("Whatever"), "Whatever");
    }
}