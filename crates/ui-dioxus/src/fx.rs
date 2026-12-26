//! The script that draws the picture of the header, and the answers the page gets under
//! `/fx/` (O8, O10 of `docs/behaviour.md`).
//!
//! The page asks its own origin for the script, so the content security policy has no word
//! for it ([`crate::page`]). The answer is a constant of the app: no file is ever read, and
//! nothing of the cluster is in it. The script is sent nothing and sends nothing back: it
//! finds its layer ([`crate::ui::header`]) in the page.

/// The name of the asset handler: the first part of the paths it answers.
pub const HANDLER: &str = "fx";

/// The one script: its name in `/fx/`, its text.
pub const SCRIPT: (&str, &str) = ("header.js", include_str!("../assets/fx/header.js"));

/// The text that adds the script to the page, run once the layer is there. A constant:
/// nothing of the cluster is in it.
pub const LOADER: &str = "(() => { const script = document.createElement('script'); \
script.src = '/fx/header.js'; document.head.append(script); })()";

/// One answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    /// HTTP status.
    pub status: u16,
    /// `Content-Type` header.
    pub content_type: &'static str,
    /// The body.
    pub body: &'static [u8],
}

/// The answer to `path` and `query`: the script for its own path without a query, a 404 for
/// anything else.
pub fn answer(path: &str, query: &str) -> Answer {
    let (name, text) = SCRIPT;
    if path.strip_prefix("/fx/") == Some(name) && query.is_empty() {
        return Answer {
            status: 200,
            content_type: "text/javascript; charset=utf-8",
            body: text.as_bytes(),
        };
    }
    Answer {
        status: 404,
        content_type: "text/plain",
        body: &[],
    }
}

/// What a script of the page never says: no code made from a text, no markup, nobody to talk to.
#[cfg(test)]
pub(crate) const BANNED: [&str; 13] = [
    "eval(",
    "new Function",
    "innerHTML",
    "outerHTML",
    "insertAdjacentHTML",
    "document.write",
    "http:",
    "https:",
    "localStorage",
    "fetch(",
    "postMessage",
    "WebSocket",
    "XMLHttpRequest",
];

#[cfg(test)]
mod tests {
    use super::*;
    use kd_tokens::room::{size, time};

    #[test]
    fn the_script_makes_no_code_or_markup_and_talks_to_nobody() {
        let (name, text) = SCRIPT;
        for banned in BANNED {
            assert!(!text.contains(banned), "{banned} in {name}");
            assert!(!LOADER.contains(banned), "{banned} in the loader");
        }
    }

    #[test]
    fn the_handler_answers_the_script_and_nothing_else() {
        let script = answer("/fx/header.js", "");
        assert_eq!(script.status, 200);
        assert_eq!(script.content_type, "text/javascript; charset=utf-8");
        assert_eq!(script.body, SCRIPT.1.as_bytes());
        assert!(LOADER.contains("'/fx/header.js'"));
        for path in [
            "",
            "/",
            "/fx",
            "/fx/",
            "/fx/other.js",
            "/fx/HEADER.js",
            "/fx/header.js/",
            "/fx/../header.js",
            "/fx/%2e%2e/header.js",
            "/fx//etc/passwd",
            "/header.js",
            "/etc/passwd",
        ] {
            assert_eq!(answer(path, "").status, 404, "{path}");
        }
        assert_eq!(answer("/fx/header.js", "v=1").status, 404);
    }

    /// The layer hides the picture on every other screen, and a child that says `visible` is
    /// drawn in a hidden parent: the picture stood over the lists. So the script hides its
    /// canvas or lets it follow the layer, and nothing else.
    #[test]
    fn the_canvas_follows_the_layer_out_of_sight() {
        let said: Vec<&str> = SCRIPT.1.split("visibility: '").skip(1).collect();
        assert!(!said.is_empty(), "the script hides its canvas somewhere");
        for value in said {
            assert!(
                value.starts_with("hidden'") || value.starts_with("inherit'"),
                "visibility: '{}",
                value.lines().next().unwrap_or_default()
            );
        }
        assert!(
            include_str!("../assets/overview.css")
                .contains(".header-fx[data-shown=\"false\"] { visibility: hidden; }")
        );
    }

    /// The script holds numbers of its own, those of the design: where the title is safe,
    /// from which the page lays out the headline, and the time of a change of light, which
    /// the ground of the frame takes too.
    #[test]
    fn the_script_has_the_numbers_of_the_design() {
        let line = format!(
            "band.clear = r.height < 210 ? {} : {};",
            size::FX_CLEAR_SMALL,
            size::FX_CLEAR
        );
        assert!(SCRIPT.1.contains(&line), "{line}");
        const { assert!(size::BAND_SMALL < 210.0 && size::BAND >= 210.0) };
        let fade = format!("FADE = {};", time::LIGHT);
        assert!(SCRIPT.1.contains(&fade), "{fade}");
    }
}
