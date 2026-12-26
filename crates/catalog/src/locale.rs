//! The languages of the catalog and their rules.
//!
//! The texts of a language live in its locale file (`locales/<code>.json`); the rules
//! that are not words live here, in Rust, so that a translator never has to encode
//! them: the plural rule, the number and date formats, French typography and French
//! elision. Kubernetes words (kinds, statuses), kubectl ages and 24 h times are the same
//! in every language.

/// A language of the catalog. English is the default and the fallback of every other
/// language: a key missing from a locale file reads in English.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Locale {
    /// English.
    #[default]
    En,
    /// French.
    Fr,
    /// Spanish.
    Es,
    /// German.
    De,
    /// Portuguese, as spoken in Brazil (CLDR `pt`).
    Pt,
}

/// The plural form of a count, the suffix of a counted key (`<key>.one`, `<key>.other`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluralForm {
    /// The singular: `<key>.one`.
    One,
    /// Every other count: `<key>.other`.
    Other,
}

impl PluralForm {
    /// The suffix of the counted key: `"one"` or `"other"`.
    pub fn suffix(self) -> &'static str {
        match self {
            PluralForm::One => "one",
            PluralForm::Other => "other",
        }
    }
}

impl Locale {
    /// Every locale, English first.
    pub const ALL: [Locale; 5] = [Locale::En, Locale::Fr, Locale::Es, Locale::De, Locale::Pt];

    /// The language code, also the name of the locale file: `"en"`, `"fr"`, `"es"`,
    /// `"de"`, `"pt"`.
    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Fr => "fr",
            Locale::Es => "es",
            Locale::De => "de",
            Locale::Pt => "pt",
        }
    }

    /// The name of the language in the language itself, for a language selector. Never
    /// translated: a user who does not read the current language still finds theirs.
    pub fn native_name(self) -> &'static str {
        match self {
            Locale::En => "English",
            Locale::Fr => "Français",
            Locale::Es => "Español",
            Locale::De => "Deutsch",
            Locale::Pt => "Português",
        }
    }

    /// The locale of a language tag or a POSIX locale name: `"fr"`, `"fr-FR"`,
    /// `"fr_FR.UTF-8"`, `"pt-BR"`, in any case. `None` for another language (and for
    /// `"C"` or `"POSIX"`).
    pub fn from_code(code: &str) -> Option<Locale> {
        let language = code
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        Locale::ALL
            .into_iter()
            .find(|locale| locale.code() == language)
    }

    /// The position of the locale in [`Locale::ALL`].
    pub(crate) fn index(self) -> usize {
        match self {
            Locale::En => 0,
            Locale::Fr => 1,
            Locale::Es => 2,
            Locale::De => 3,
            Locale::Pt => 4,
        }
    }

    /// The plural form of `count` (CLDR cardinal rules for whole numbers): `One` for 1
    /// in English, German and Spanish, for 0 and 1 in French and Brazilian Portuguese;
    /// `Other` otherwise.
    pub fn plural_form(self, count: u64) -> PluralForm {
        let one = match self {
            Locale::En | Locale::De | Locale::Es => count == 1,
            Locale::Fr | Locale::Pt => count <= 1,
        };
        if one {
            PluralForm::One
        } else {
            PluralForm::Other
        }
    }

    /// [`Locale::plural_form`] of `shown`, a number as it is written, often with a decimal
    /// ("1.5"): `One` for 1 alone in English, German and Spanish, under 2 in French and
    /// Brazilian Portuguese.
    pub fn plural_form_of(self, shown: f64) -> PluralForm {
        let one = match self {
            Locale::En | Locale::De | Locale::Es => shown == 1.0,
            Locale::Fr | Locale::Pt => shown < 2.0,
        };
        if one {
            PluralForm::One
        } else {
            PluralForm::Other
        }
    }

    /// The thousands separator: `,` in English, a no-break space in French (U+00A0, so
    /// that "50 000" never wraps; U+202F is not in every UI font), `.` in German,
    /// Spanish and Portuguese.
    pub fn thousands_separator(self) -> char {
        match self {
            Locale::En => ',',
            Locale::Fr => '\u{a0}',
            Locale::Es | Locale::De | Locale::Pt => '.',
        }
    }

    /// The decimal separator: `.` in English, `,` in the other languages.
    pub fn decimal_separator(self) -> char {
        match self {
            Locale::En => '.',
            Locale::Fr | Locale::Es | Locale::De | Locale::Pt => ',',
        }
    }

    /// The fewest digits a number needs before it is grouped: 4 (`1,234`), except in
    /// Spanish, where CLDR leaves 4-digit numbers whole (`1234`, `12.345`).
    pub fn grouping_min_digits(self) -> usize {
        match self {
            Locale::Es => 5,
            Locale::En | Locale::Fr | Locale::De | Locale::Pt => 4,
        }
    }

    /// The `strftime` pattern of a day of this year: `"%b %-d"` (`Nov 13`) in English,
    /// `"%d.%m."` (`13.11.`) in German, `"%d/%m"` (`13/11`) otherwise.
    pub fn day_month_pattern(self) -> &'static str {
        match self {
            Locale::En => "%b %-d",
            Locale::De => "%d.%m.",
            Locale::Fr | Locale::Es | Locale::Pt => "%d/%m",
        }
    }

    /// The `strftime` pattern of a day of another year: `"%b %-d, %Y"`
    /// (`Nov 13, 2025`) in English, `"%d.%m.%Y"` in German, `"%d/%m/%Y"` otherwise.
    pub fn day_month_year_pattern(self) -> &'static str {
        match self {
            Locale::En => "%b %-d, %Y",
            Locale::De => "%d.%m.%Y",
            Locale::Fr | Locale::Es | Locale::Pt => "%d/%m/%Y",
        }
    }

    /// Whether the catalog applies French typography to its templates: a no-break space
    /// before `:`, `;`, `?`, `!` and inside guillemets
    /// ([`crate::template::french_spacing`]).
    pub fn uses_french_spacing(self) -> bool {
        self == Locale::Fr
    }

    /// Whether a noun keeps its capital inside a sentence.
    pub fn keeps_noun_capitals(self) -> bool {
        self == Locale::De
    }

    /// Whether "Ouvrir le {kind}" elides its article before a vowel ("Ouvrir
    /// l'ExternalSecret", [`crate::Catalog::open_kind`]).
    pub fn elides_before_vowel(self) -> bool {
        self == Locale::Fr
    }
}

impl std::fmt::Display for Locale {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_tags_round_trip() {
        for locale in Locale::ALL {
            assert_eq!(Locale::from_code(locale.code()), Some(locale));
            assert_eq!(Locale::ALL[locale.index()], locale);
        }
        assert_eq!(Locale::from_code("fr-FR"), Some(Locale::Fr));
        assert_eq!(Locale::from_code("fr_FR.UTF-8"), Some(Locale::Fr));
        assert_eq!(Locale::from_code("pt-BR"), Some(Locale::Pt));
        assert_eq!(Locale::from_code("DE_de"), Some(Locale::De));
        assert_eq!(Locale::from_code("En"), Some(Locale::En));
        assert_eq!(Locale::from_code("it-IT"), None);
        assert_eq!(Locale::from_code("C"), None);
        assert_eq!(Locale::from_code(""), None);
        assert_eq!(Locale::default(), Locale::En);
        assert_eq!(Locale::Pt.native_name(), "Português");
    }
}
