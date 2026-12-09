//! Templates: catalog sentences with `{name}` placeholders.
//!
//! Rules, kept small on purpose:
//! - `{name}` is replaced by the value of the parameter `name`; a `{` always opens a
//!   placeholder and the catalog never needs a literal brace;
//! - an entry may list several templates, the most precise first: the renderer uses the
//!   first one whose placeholders all have a value. The last template of an entry only
//!   uses the parameters its code always carries, so it always renders (checked by the
//!   tests of [`crate::codes`]);
//! - the typography of the locale is applied to the template text before filling, never
//!   to a value ([`typography`]: French spacing in French, see [`french_spacing`]), so
//!   the locale files are written with plain spaces.

use crate::Locale;

/// The placeholder names of a template, in order of appearance (duplicates kept).
pub fn placeholders(template: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            break;
        };
        names.push(&after_open[..close]);
        rest = &after_open[close + 1..];
    }
    names
}

/// Whether every `{` of the template has its `}` and no placeholder is empty or nested.
pub fn is_well_formed(template: &str) -> bool {
    let mut inside = false;
    let mut name_len = 0;
    for character in template.chars() {
        match (character, inside) {
            ('{', false) => {
                inside = true;
                name_len = 0;
            }
            ('}', true) => {
                if name_len == 0 {
                    return false;
                }
                inside = false;
            }
            ('{', true) | ('}', false) => return false,
            (_, true) => name_len += 1,
            (_, false) => {}
        }
    }
    !inside
}

/// Fills a template with `value_of(name)` for each placeholder, after the typography of
/// `locale`. Returns `None` as soon as a placeholder has no value.
pub fn fill(
    template: &str,
    value_of: &dyn Fn(&str) -> Option<String>,
    locale: Locale,
) -> Option<String> {
    let spaced = typography(template, locale);
    let mut text = String::with_capacity(spaced.len());
    let mut rest = spaced.as_str();
    while let Some(open) = rest.find('{') {
        text.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let close = after_open.find('}')?;
        let value = value_of(&after_open[..close])?;
        text.push_str(&value);
        rest = &after_open[close + 1..];
    }
    text.push_str(rest);
    Some(text)
}

/// Fills a template and replaces each placeholder without a value by `"?"`. Used for the
/// last template of an entry, so that a producer bug never shows a raw `{name}`.
pub fn fill_or_mark(
    template: &str,
    value_of: &dyn Fn(&str) -> Option<String>,
    locale: Locale,
) -> String {
    let marked = |name: &str| value_of(name).or_else(|| Some("?".to_string()));
    fill(template, &marked, locale).unwrap_or_default()
}

/// Renders the first template of `templates` whose placeholders all have a value, or
/// the last one with `"?"` for missing values. An empty list gives an empty string.
pub fn render_first(
    templates: &[impl AsRef<str>],
    value_of: &dyn Fn(&str) -> Option<String>,
    locale: Locale,
) -> String {
    for template in templates {
        if let Some(text) = fill(template.as_ref(), value_of, locale) {
            return text;
        }
    }
    templates
        .last()
        .map(|template| fill_or_mark(template.as_ref(), value_of, locale))
        .unwrap_or_default()
}

/// The typography of `locale` applied to a template text: [`french_spacing`] in
/// French, the text as it is in the other locales.
pub fn typography(text: &str, locale: Locale) -> String {
    if locale.uses_french_spacing() {
        french_spacing(text)
    } else {
        text.to_string()
    }
}

/// French typography: a no-break space (U+00A0) before `:`, `;`, `?` and `!`, and inside
/// guillemets, so that these signs never start a line. Only plain spaces next to these
/// signs are replaced. Applied to French templates only ([`typography`]).
pub fn french_spacing(text: &str) -> String {
    const NBSP: &str = "\u{a0}";
    text.replace(" :", &format!("{NBSP}:"))
        .replace(" ;", &format!("{NBSP};"))
        .replace(" ?", &format!("{NBSP}?"))
        .replace(" !", &format!("{NBSP}!"))
        .replace("« ", &format!("«{NBSP}"))
        .replace(" »", &format!("{NBSP}»"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(name: &str) -> Option<String> {
        match name {
            "key" => Some("password".to_string()),
            "name" => Some("db".to_string()),
            _ => None,
        }
    }

    #[test]
    fn placeholders_are_listed_in_order() {
        assert_eq!(
            placeholders("{key} de {name} ({key})"),
            vec!["key", "name", "key"]
        );
        assert!(placeholders("aucun").is_empty());
    }

    #[test]
    fn malformed_templates_are_detected() {
        assert!(is_well_formed("clé {key} absente"));
        assert!(!is_well_formed("clé {key absente"));
        assert!(!is_well_formed("clé {} absente"));
        assert!(!is_well_formed("clé key} absente"));
        assert!(!is_well_formed("{a{b}}"));
    }

    #[test]
    fn first_template_with_every_value_wins() {
        for locale in Locale::ALL {
            let text = render_first(&["{key} dans {container}", "clé {key}"], &values, locale);
            assert_eq!(text, "clé password");
            let text = render_first(&["conteneur {container}"], &values, locale);
            assert_eq!(text, "conteneur ?");
            let none: [&str; 0] = [];
            assert_eq!(render_first(&none, &values, locale), "");
        }
    }

    #[test]
    fn french_spacing_protects_punctuation() {
        assert_eq!(
            french_spacing("Pourquoi ? « x » : oui"),
            "Pourquoi\u{a0}? «\u{a0}x\u{a0}»\u{a0}: oui"
        );
    }

    #[test]
    fn only_french_templates_get_french_spacing() {
        let template = "Why {key} ? « {name} » : yes";
        for locale in Locale::ALL {
            let filled = fill(template, &values, locale);
            if locale == Locale::Fr {
                assert_eq!(
                    filled.as_deref(),
                    Some("Why password\u{a0}? «\u{a0}db\u{a0}»\u{a0}: yes")
                );
            } else {
                assert_eq!(
                    filled.as_deref(),
                    Some("Why password ? « db » : yes"),
                    "{locale}"
                );
            }
        }
        // A value is never spaced, even in French.
        let spaced_value = |_: &str| Some("a ? b".to_string());
        assert_eq!(
            fill("{key} !", &spaced_value, Locale::Fr).as_deref(),
            Some("a ? b\u{a0}!")
        );
    }
}
