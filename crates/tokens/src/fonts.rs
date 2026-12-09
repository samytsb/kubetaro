//! Font files and the shared fallback rule.
//!
//! The app uses the system fonts first (Triage): SF Pro Text for the UI and SF Mono for
//! names, hosts, numbers and raw messages ([`CSS_UI_SYSTEM`], [`CSS_MONO_SYSTEM`]).
//! Off macOS, where they do not exist, the bundled Inter Tight and JetBrains Mono take
//! over: both are variable fonts (one file with a `wght` axis), vendored under
//! `crates/tokens/assets/fonts/` (names in [`EXPECTED_FONT_FILES`]). When a bundled file
//! is missing, its role ends on the generic families ([`CSS_UI_FALLBACK`],
//! [`CSS_MONO_FALLBACK`]). [`font_plan`] applies that rule in one place.

use std::path::{Path, PathBuf};

use crate::typography::FontRole;

/// Family name of the UI font.
pub const INTER_TIGHT: &str = "Inter Tight";
/// Family name of the mono font.
pub const JETBRAINS_MONO: &str = "JetBrains Mono";

/// The system UI font, first in the UI family: WebKit resolves `-apple-system` to SF Pro
/// (Text at 13 px), Chromium on macOS `BlinkMacSystemFont`. None of them exists off
/// macOS, so the bundled Inter Tight comes next.
pub const CSS_UI_SYSTEM: &str = "-apple-system, \"SF Pro Text\", BlinkMacSystemFont";
/// The generic end of the UI family, after the bundled font.
pub const CSS_UI_FALLBACK: &str = "system-ui, sans-serif";
/// The system mono font, first in the mono family (`ui-monospace` is SF Mono in
/// WebKit).
pub const CSS_MONO_SYSTEM: &str = "\"SF Mono\", ui-monospace";
/// The generic end of the mono family, after the bundled font.
pub const CSS_MONO_FALLBACK: &str = "Menlo, monospace";

/// One font file the design expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontFileSpec {
    /// File name inside the fonts directory.
    pub file_name: &'static str,
    /// Family the file belongs to.
    pub family: &'static str,
    /// Lightest weight the file holds (its only weight for a static file).
    pub weight: u16,
    /// Heaviest weight the file holds: above [`FontFileSpec::weight`] for a variable
    /// file (`wght` axis).
    pub weight_max: u16,
    /// UI or mono.
    pub role: FontRole,
}

impl FontFileSpec {
    /// True when the file draws the regular weight (400).
    pub fn has_regular(&self) -> bool {
        self.weight <= 400 && 400 <= self.weight_max
    }

    /// The CSS `font-weight` descriptor: `400`, or a range `100 900` for a variable
    /// file.
    pub fn css_weight(&self) -> String {
        if self.weight_max > self.weight {
            format!("{} {}", self.weight, self.weight_max)
        } else {
            self.weight.to_string()
        }
    }
}

/// The font files looked for in [`fonts_dir`]: one variable file per family.
pub const EXPECTED_FONT_FILES: [FontFileSpec; 2] = [
    FontFileSpec {
        file_name: "InterTight-Variable.ttf",
        family: INTER_TIGHT,
        weight: 100,
        weight_max: 900,
        role: FontRole::Ui,
    },
    FontFileSpec {
        file_name: "JetBrainsMono-Variable.ttf",
        family: JETBRAINS_MONO,
        weight: 100,
        weight_max: 800,
        role: FontRole::Mono,
    },
];

/// A font file found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFile {
    /// What the file is.
    pub spec: FontFileSpec,
    /// Where it is.
    pub path: PathBuf,
}

/// The directory that holds the bundled fonts: `crates/tokens/assets/fonts/`.
pub fn fonts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("fonts")
}

/// The expected font files present in [`fonts_dir`]; empty when none is there.
pub fn available_font_files() -> Vec<FontFile> {
    available_font_files_in(&fonts_dir())
}

/// The expected font files present in `dir`; empty when the directory or the files
/// are missing.
pub fn available_font_files_in(dir: &Path) -> Vec<FontFile> {
    EXPECTED_FONT_FILES
        .iter()
        .map(|spec| FontFile {
            spec: *spec,
            path: dir.join(spec.file_name),
        })
        .filter(|file| file.path.is_file())
        .collect()
}

/// What the UI loads and which font families it asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontPlan {
    /// Files served as `@font-face` rules ([`FontPlan::css_font_faces`]). Only files
    /// of a bundled family.
    pub files: Vec<FontFile>,
    /// True when Inter Tight is bundled.
    pub ui_bundled: bool,
    /// True when JetBrains Mono is bundled.
    pub mono_bundled: bool,
}

impl FontPlan {
    /// The CSS `font-family` value for a role: the system font, the bundled font when
    /// there is one, then the generic families.
    pub fn css_family(&self, role: FontRole) -> String {
        match role {
            FontRole::Ui if self.ui_bundled => {
                format!("{CSS_UI_SYSTEM}, \"{INTER_TIGHT}\", {CSS_UI_FALLBACK}")
            }
            FontRole::Ui => format!("{CSS_UI_SYSTEM}, {CSS_UI_FALLBACK}"),
            FontRole::Mono if self.mono_bundled => {
                format!("{CSS_MONO_SYSTEM}, \"{JETBRAINS_MONO}\", {CSS_MONO_FALLBACK}")
            }
            FontRole::Mono => format!("{CSS_MONO_SYSTEM}, {CSS_MONO_FALLBACK}"),
        }
    }

    /// `@font-face` rules for the bundled files. `url_of` turns a file into the URL
    /// the webview can load (for example a custom protocol or a `data:` URL).
    pub fn css_font_faces(&self, url_of: impl Fn(&FontFile) -> String) -> String {
        let mut css = String::new();
        for file in &self.files {
            css.push_str(&format!(
                "@font-face {{ font-family: \"{}\"; font-weight: {}; font-style: normal; \
                 font-display: block; src: url(\"{}\") format(\"truetype\"); }}\n",
                file.spec.family,
                file.spec.css_weight(),
                url_of(file)
            ));
        }
        css
    }
}

/// The font plan for [`fonts_dir`].
pub fn font_plan() -> FontPlan {
    font_plan_from(available_font_files())
}

/// The font plan for the files present in `dir`.
pub fn font_plan_in(dir: &Path) -> FontPlan {
    font_plan_from(available_font_files_in(dir))
}

/// Applies the rule: a family is bundled when a file of it draws the regular weight.
fn font_plan_from(found: Vec<FontFile>) -> FontPlan {
    let has_regular = |family: &str| {
        found
            .iter()
            .any(|file| file.spec.family == family && file.spec.has_regular())
    };
    let ui_bundled = has_regular(INTER_TIGHT);
    let mono_bundled = has_regular(JETBRAINS_MONO);
    let files = found
        .into_iter()
        .filter(|file| match file.spec.role {
            FontRole::Ui => ui_bundled,
            FontRole::Mono => mono_bundled,
        })
        .collect();
    FontPlan {
        files,
        ui_bundled,
        mono_bundled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A fresh empty directory under the system temp dir, removed when dropped (even when
    /// the test fails).
    fn scratch_dir(name: &str) -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix(&format!("kd-tokens-{name}-"))
            .tempdir()
            .expect("create scratch dir")
    }

    #[test]
    fn missing_directory_means_system_fonts() {
        let plan = font_plan_in(Path::new("/nonexistent/kd-tokens/fonts"));
        assert!(plan.files.is_empty());
        assert!(!plan.ui_bundled && !plan.mono_bundled);
        assert_eq!(
            plan.css_family(FontRole::Ui),
            "-apple-system, \"SF Pro Text\", BlinkMacSystemFont, system-ui, sans-serif"
        );
        assert_eq!(
            plan.css_family(FontRole::Mono),
            "\"SF Mono\", ui-monospace, Menlo, monospace"
        );
        assert!(plan.css_font_faces(|_| String::new()).is_empty());
    }

    #[test]
    fn a_variable_file_bundles_its_family_with_a_weight_range() {
        let tmp = scratch_dir("bundled");
        let dir = tmp.path();
        fs::write(dir.join("InterTight-Variable.ttf"), b"x").expect("write");
        let plan = font_plan_in(dir);
        assert!(plan.ui_bundled);
        assert!(!plan.mono_bundled);
        assert_eq!(plan.files.len(), 1);
        // The system font first, the bundled one as its fallback.
        assert_eq!(
            plan.css_family(FontRole::Ui),
            format!("{CSS_UI_SYSTEM}, \"Inter Tight\", {CSS_UI_FALLBACK}")
        );
        assert_eq!(
            plan.css_family(FontRole::Mono),
            format!("{CSS_MONO_SYSTEM}, {CSS_MONO_FALLBACK}")
        );
        let faces = plan.css_font_faces(|file| format!("kd://fonts/{}", file.spec.file_name));
        assert_eq!(faces.matches("@font-face").count(), 1);
        assert!(faces.contains("font-weight: 100 900;"));
        assert!(faces.contains("kd://fonts/InterTight-Variable.ttf"));
    }

    #[test]
    fn the_vendored_fonts_are_found() {
        let plan = font_plan();
        assert!(plan.ui_bundled && plan.mono_bundled, "{plan:?}");
        assert!(
            plan.css_family(FontRole::Mono)
                .starts_with("\"SF Mono\", ui-monospace, \"JetBrains Mono\""),
            "{plan:?}"
        );
        assert!(
            plan.css_family(FontRole::Ui)
                .starts_with("-apple-system, \"SF Pro Text\", BlinkMacSystemFont, \"Inter Tight\""),
            "{plan:?}"
        );
    }

    #[test]
    fn fonts_dir_is_inside_the_crate() {
        assert!(fonts_dir().ends_with("assets/fonts"));
    }
}
