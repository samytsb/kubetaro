//! The locale files: one flat JSON object per language (`locales/<code>.json`),
//! embedded in the binary and parsed once.
//!
//! A value is a text (a UI key, with its `{name}` placeholders) or a non-empty list of
//! templates, the most precise first (the `code.<code>.message`, `.action` and `.label`
//! entries of [`crate::codes`]). English is the source of truth: a key missing from
//! another file reads in English, and a key missing from English reads as the key
//! itself (the lookups of [`crate::Catalog`]). The tests of `tests/locales.rs` hold
//! every file to the key set and the placeholders of `en.json`.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde_json::Value;

use crate::Locale;

/// One entry of a locale file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A text.
    Text(String),
    /// A non-empty list of templates, the most precise first.
    Templates(Vec<String>),
}

impl Entry {
    /// Every template of the entry: the text alone, or the list.
    pub fn templates(&self) -> &[String] {
        match self {
            Entry::Text(text) => std::slice::from_ref(text),
            Entry::Templates(templates) => templates,
        }
    }
}

/// The entries of one locale file, by key.
pub type Table = HashMap<String, Entry>;

/// The source of the locale file of `locale`.
pub fn source(locale: Locale) -> &'static str {
    match locale {
        Locale::En => include_str!("../locales/en.json"),
        Locale::Fr => include_str!("../locales/fr.json"),
        Locale::Es => include_str!("../locales/es.json"),
        Locale::De => include_str!("../locales/de.json"),
        Locale::Pt => include_str!("../locales/pt.json"),
    }
}

/// Parses a locale file: a flat JSON object whose values are strings or non-empty
/// arrays of strings. The error names the first value of another shape.
pub fn parse(source: &str) -> Result<Table, String> {
    let value: Value = serde_json::from_str(source).map_err(|error| error.to_string())?;
    let Value::Object(object) = value else {
        return Err("the file is not a JSON object".to_string());
    };
    let mut table = Table::with_capacity(object.len());
    for (key, value) in object {
        let entry = match value {
            Value::String(text) => Entry::Text(text),
            Value::Array(items) if !items.is_empty() => {
                let mut templates = Vec::with_capacity(items.len());
                for item in items {
                    let Value::String(template) = item else {
                        return Err(format!("{key}: a template is not a string"));
                    };
                    templates.push(template);
                }
                Entry::Templates(templates)
            }
            Value::Array(_) => return Err(format!("{key}: empty list")),
            _ => return Err(format!("{key}: neither a string nor a list of strings")),
        };
        table.insert(key, entry);
    }
    Ok(table)
}

/// The parsed files, in the order of [`Locale::ALL`]. A file that does not parse gives
/// an empty table (its keys read in English); the tests reject such a file.
static TABLES: LazyLock<[Table; Locale::ALL.len()]> =
    LazyLock::new(|| Locale::ALL.map(|locale| parse(source(locale)).unwrap_or_default()));

/// The entries of the file of `locale`, without the English fallback.
pub fn table(locale: Locale) -> &'static Table {
    &TABLES[locale.index()]
}

/// The text of `key` in `locale`, else in English; `None` when neither file has it as
/// a text.
pub fn text(locale: Locale, key: &str) -> Option<&'static str> {
    let own = |locale: Locale| match table(locale).get(key) {
        Some(Entry::Text(text)) => Some(text.as_str()),
        _ => None,
    };
    own(locale).or_else(|| own(Locale::En))
}

/// The templates of `key` in `locale`, else in English; `None` when neither file has
/// it as a list.
pub fn templates(locale: Locale, key: &str) -> Option<&'static [String]> {
    let own = |locale: Locale| match table(locale).get(key) {
        Some(Entry::Templates(templates)) => Some(templates.as_slice()),
        _ => None,
    };
    own(locale).or_else(|| own(Locale::En))
}
