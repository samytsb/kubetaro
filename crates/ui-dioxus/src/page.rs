//! The HTML page of the webview, its content security policy, the stylesheet and the
//! `kd://` asset protocol.
//!
//! # Content security policy
//!
//! The page is served by Dioxus on its own `dioxus://` scheme. Every resource of this
//! crate (the stylesheet and the bundled fonts) is served on a second custom scheme,
//! `kd://`, by [`AssetServer`]; nothing is inline except what Dioxus itself injects. The
//! script of the header is the exception: it is answered on the origin of the page, at
//! `/fx/header.js` ([`crate::fx`]), so the policy has no word for it. The index names no
//! script: it is added once its layer is there.
//!
//! The policy is as strict as Dioxus 0.7 desktop allows (README, "Desktop transport"):
//! - `default-src 'self'`: nothing from the network;
//! - `style-src kd:` and `font-src kd:`: no inline style element or style attribute
//!   (Dioxus sets style properties through the CSSOM, which CSP does not restrict);
//! - `script-src 'self' 'unsafe-inline' 'unsafe-eval'`: Dioxus injects its interpreter
//!   as an inline module script that carries the per-launch socket key, so it cannot be
//!   hashed; and it runs every element query (focus, scroll, size) through the
//!   `AsyncFunction` constructor, which CSP treats as eval. Without `'unsafe-eval'`,
//!   WebKit refuses the query ("Refused to evaluate a string as JavaScript") and the
//!   keyboard cannot move the focus or scroll a row into view (checked by hand in a
//!   running app);
//! - `connect-src 'self' ws://127.0.0.1:*`: Dioxus sends DOM edits over a local
//!   WebSocket and events over synchronous requests to `dioxus://index.html/__events`.
//!   A stricter `connect-src 'none'` would stop the UI from rendering at all;
//! - no objects, frames, workers, base URI or form target.
//!
//! WebView2 (Windows) loads no scheme of an app: wry answers `kd://localhost/` there under
//! `http://kd.localhost/` (and the page under `http://dioxus.index.html/`), before any
//! network. That one origin takes the place of `kd:` in the policy; the rest is the same.

use std::path::PathBuf;

use kd_catalog::Locale;
use kd_tokens::fonts::{EMBEDDED_FONTS, css_embedded_font_faces};
use kd_tokens::room::Light;
use kd_tokens::{FontFile, FontPlan};

/// The scheme of the asset protocol of this crate.
pub const ASSET_SCHEME: &str = "kd";

/// The origin the page loads its assets from.
#[cfg(not(windows))]
pub const ASSET_ORIGIN: &str = "kd://app";

/// The origin the page loads its assets from: how wry writes `kd://localhost` for WebView2. A
/// name in `.localhost` never leaves the machine.
#[cfg(windows)]
pub const ASSET_ORIGIN: &str = "http://kd.localhost";

/// What the policy calls [`ASSET_ORIGIN`]: its scheme, or the origin itself on Windows, where
/// the scheme would be all of `http:`.
#[cfg(not(windows))]
macro_rules! asset_source {
    () => {
        "kd:"
    };
}
#[cfg(windows)]
macro_rules! asset_source {
    () => {
        "http://kd.localhost"
    };
}

/// Path of the stylesheet on the asset protocol.
pub const STYLESHEET_PATH: &str = "/app.css";

/// Prefix of the font paths on the asset protocol.
pub const FONTS_PREFIX: &str = "/fonts/";

/// The id of the element Dioxus renders into.
pub const ROOT_ID: &str = "main";

/// The content security policy of the page (see the module documentation).
pub const CONTENT_SECURITY_POLICY: &str = concat!(
    "default-src 'self'; ",
    "script-src 'self' 'unsafe-inline' 'unsafe-eval'; ",
    "style-src ",
    asset_source!(),
    "; font-src ",
    asset_source!(),
    "; img-src 'self' data:; ",
    "connect-src 'self' ws://127.0.0.1:*; ",
    "object-src 'none'; ",
    "frame-src 'none'; ",
    "worker-src 'none'; ",
    "base-uri 'none'; ",
    "form-action 'none'",
);

/// The hand-written stylesheet of the app (layout and components). Colors, sizes and
/// durations are `var(--...)` from [`kd_tokens::css_root`] and
/// [`kd_tokens::room::css_room`].
/// The Overview has its own file (`assets/overview.css`), appended, then the lists
/// (`assets/lists.css`: the saved-view tabs, the filter row, the table, the drawer),
/// then the Issues screen (`assets/issues.css`: its rows, the healthy strip, the pane),
/// then the page of what changed (`assets/changes.css`) and the one of the access rights
/// (`assets/access.css`), the one of what the workloads ask for (`assets/sizing.css`), how full
/// the volumes are (`assets/volumes.css`), the
/// finalizers of an object that does not go away (`assets/deletion.css`), the road of a
/// scale-up (`assets/scaling.css`),
/// the page before an upgrade (`assets/upgrade.css`), the one of who can talk to whom
/// (`assets/talk.css`), the page "Compare" (`assets/compare.css`), the page of the scans and
/// its tab in a detail (`assets/scans.css`), the page "Compliance" and a rule opened
/// (`assets/compliance.css`), the page "All my clusters" (`assets/clusters.css`),
/// then the assistant panel and its settings dialog (`assets/assistant.css`), then the
/// panel of the shells (`assets/shell.css`), then the files of a container
/// (`assets/files.css`), the popup of a debug container (`assets/debug.css`), then the change
/// of a Helm release (`assets/helm.css`), the two tabs of an Argo CD Application
/// (`assets/argo.css`), a Rollout and an ApplicationSet (`assets/rollouts.css`), then what is
/// not in a panel: the frame of the window (`assets/frame.css`: its layers, the sidebar,
/// the main bar) and what lies over it (`assets/overlays.css`: dialogs, palette, sheet,
/// menus, toasts), the incident report last (`assets/incident.css`).
pub const APP_CSS: &str = concat!(
    include_str!("../assets/app.css"),
    include_str!("../assets/overview.css"),
    include_str!("../assets/lists.css"),
    include_str!("../assets/issues.css"),
    include_str!("../assets/changes.css"),
    include_str!("../assets/access.css"),
    include_str!("../assets/sizing.css"),
    include_str!("../assets/volumes.css"),
    include_str!("../assets/deletion.css"),
    include_str!("../assets/scaling.css"),
    include_str!("../assets/upgrade.css"),
    include_str!("../assets/talk.css"),
    include_str!("../assets/compare.css"),
    include_str!("../assets/scans.css"),
    include_str!("../assets/compliance.css"),
    include_str!("../assets/clusters.css"),
    include_str!("../assets/assistant.css"),
    include_str!("../assets/shell.css"),
    include_str!("../assets/files.css"),
    include_str!("../assets/debug.css"),
    include_str!("../assets/helm.css"),
    include_str!("../assets/argo.css"),
    include_str!("../assets/rollouts.css"),
    include_str!("../assets/frame.css"),
    include_str!("../assets/overlays.css"),
    include_str!("../assets/incident.css"),
);

/// The index page given to Dioxus, in the language the window opens in (the root
/// element of the app carries the language of each render). Dioxus inserts its
/// interpreter before `</body>`.
pub fn index_html(language: Locale) -> String {
    let lang = language.code();
    format!(
        "<!DOCTYPE html>\n<html lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta http-equiv=\"Content-Security-Policy\" content=\"{CONTENT_SECURITY_POLICY}\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\
<title>kd-dioxus</title>\n\
<link rel=\"stylesheet\" href=\"{ASSET_ORIGIN}{STYLESHEET_PATH}\">\n\
</head>\n<body>\n<div id=\"{ROOT_ID}\"></div>\n</body>\n</html>\n"
    )
}

/// The full stylesheet: the `@font-face` rules of the bundled fonts, the tokens as CSS custom
/// properties (with the reduce-motion rule), the ground of the window until the first drawing
/// (the mode it opens in, or the one of the system: `None`), then [`APP_CSS`].
pub fn stylesheet(light: Option<Light>, fonts: &FontPlan) -> String {
    let mut css = fonts.css_font_faces(font_url);
    css.push_str(&css_embedded_font_faces(|font| {
        font_file_url(font.file_name)
    }));
    css.push_str(&kd_tokens::css_root_with_fonts(fonts));
    css.push_str(&kd_tokens::room::css_room());
    css.push_str(&kd_tokens::room::css_ground(light));
    css.push_str(APP_CSS);
    css
}

/// The `kd://` URL of a bundled font file.
fn font_url(file: &FontFile) -> String {
    font_file_url(file.spec.file_name)
}

/// The `kd://` URL of the font served under `file_name`.
fn font_file_url(file_name: &str) -> String {
    format!("{ASSET_ORIGIN}{FONTS_PREFIX}{file_name}")
}

/// One answer of the asset protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// HTTP status.
    pub status: u16,
    /// `Content-Type` header.
    pub content_type: &'static str,
    /// The body.
    pub body: Vec<u8>,
}

impl Asset {
    fn not_found() -> Asset {
        Asset {
            status: 404,
            content_type: "text/plain",
            body: Vec::new(),
        }
    }
}

/// Serves the stylesheet and the bundled fonts on `kd://app/`.
///
/// Only the files of the font plan can be read, by exact file name: a request can never
/// reach another file of the disk. The two fonts of the frame and the Overview are answered
/// from memory ([`EMBEDDED_FONTS`]).
#[derive(Debug, Clone)]
pub struct AssetServer {
    stylesheet: String,
    fonts: Vec<(&'static str, PathBuf)>,
}

impl AssetServer {
    /// A server for the stylesheet of a window that opens in `light`, and the fonts of
    /// `fonts`.
    pub fn new(light: Option<Light>, fonts: &FontPlan) -> AssetServer {
        AssetServer {
            stylesheet: stylesheet(light, fonts),
            fonts: fonts
                .files
                .iter()
                .map(|file| (file.spec.file_name, file.path.clone()))
                .collect(),
        }
    }

    /// The stylesheet this server answers with.
    pub fn stylesheet(&self) -> &str {
        &self.stylesheet
    }

    /// The answer to a request for `path` (the path part of the URL).
    pub fn respond(&self, path: &str) -> Asset {
        if path == STYLESHEET_PATH {
            return Asset {
                status: 200,
                content_type: "text/css; charset=utf-8",
                body: self.stylesheet.as_bytes().to_vec(),
            };
        }
        let Some(file_name) = path.strip_prefix(FONTS_PREFIX) else {
            return Asset::not_found();
        };
        if let Some(font) = EMBEDDED_FONTS
            .iter()
            .find(|font| font.file_name == file_name)
        {
            return Asset {
                status: 200,
                content_type: "font/ttf",
                body: font.bytes.to_vec(),
            };
        }
        let Some((_, font_path)) = self.fonts.iter().find(|(name, _)| *name == file_name) else {
            return Asset::not_found();
        };
        match std::fs::read(font_path) {
            Ok(body) => Asset {
                status: 200,
                content_type: "font/ttf",
                body,
            },
            Err(_) => Asset::not_found(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where styles and fonts may come from.
    const SOURCE: &str = if cfg!(windows) {
        "http://kd.localhost"
    } else {
        "kd:"
    };

    #[test]
    fn the_policy_never_allows_inline_styles_or_remote_hosts() {
        assert!(CONTENT_SECURITY_POLICY.starts_with("default-src 'self';"));
        let without_ours = CONTENT_SECURITY_POLICY.replace(SOURCE, "");
        assert!(!without_ours.contains("http:"));
        assert!(!without_ours.contains("https:"));
        let directive = |name: &str| {
            CONTENT_SECURITY_POLICY
                .split(';')
                .map(str::trim)
                .find(|directive| directive.starts_with(name))
                .unwrap_or_default()
                .to_string()
        };
        // Only scripts get the relaxations Dioxus needs; styles and fonts come from kd://.
        assert_eq!(directive("style-src"), format!("style-src {SOURCE}"));
        assert_eq!(directive("font-src"), format!("font-src {SOURCE}"));
        assert_eq!(
            directive("connect-src"),
            "connect-src 'self' ws://127.0.0.1:*"
        );
        assert_eq!(directive("object-src"), "object-src 'none'");
        assert_eq!(
            CONTENT_SECURITY_POLICY.matches("unsafe").count(),
            2,
            "only script-src may be relaxed"
        );
    }

    /// Every word of it was tried in the real window: a character more or less can stop
    /// every click, or open the page.
    #[test]
    fn the_policy_is_this_one_to_the_byte() {
        assert_eq!(
            CONTENT_SECURITY_POLICY,
            format!(
                "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; \
                 style-src {SOURCE}; font-src {SOURCE}; img-src 'self' data:; \
                 connect-src 'self' ws://127.0.0.1:*; object-src 'none'; frame-src 'none'; \
                 worker-src 'none'; base-uri 'none'; form-action 'none'"
            )
        );
        assert!(ASSET_ORIGIN.starts_with(SOURCE));
    }

    #[test]
    fn the_index_has_the_policy_the_stylesheet_and_the_root() {
        let index = index_html(Locale::En);
        assert!(index.contains("<html lang=\"en\">"));
        assert!(index_html(Locale::De).contains("<html lang=\"de\">"));
        assert!(index.contains("http-equiv=\"Content-Security-Policy\""));
        assert!(index.contains(&format!("href=\"{ASSET_ORIGIN}/app.css\"")));
        assert!(index.contains("<div id=\"main\"></div>"));
        assert!(index.contains("</body>"));
        assert!(!index.contains("<style"));
        assert!(!index.contains("<script"));
    }

    #[test]
    fn only_the_stylesheet_and_planned_fonts_are_served() {
        let plan = kd_tokens::font_plan();
        let server = AssetServer::new(None, &plan);
        let css = server.respond("/app.css");
        assert_eq!(css.status, 200);
        assert!(String::from_utf8_lossy(&css.body).contains("--row-h: 34px;"));
        assert_eq!(server.respond("/fonts/../../Cargo.toml").status, 404);
        assert_eq!(server.respond("/etc/passwd").status, 404);
        for file in &plan.files {
            let font = server.respond(&format!("/fonts/{}", file.spec.file_name));
            assert_eq!(font.status, 200);
            assert!(!font.body.is_empty());
        }
        // The two fonts of the frame come from memory, at the address of the stylesheet.
        for font in &EMBEDDED_FONTS {
            let served = server.respond(&format!("/fonts/{}", font.file_name));
            assert_eq!((served.status, served.content_type), (200, "font/ttf"));
            assert_eq!(served.body, font.bytes);
            let url = format!("url(\"{ASSET_ORIGIN}/fonts/{}\")", font.file_name);
            assert!(server.stylesheet().contains(&url), "{url}");
        }
        let css = server.stylesheet();
        let (old, new) = (css.find(":root {"), css.find("@property --r-air"));
        assert!(
            old.is_some() && old < new,
            "the new tokens come after the old ones"
        );
    }
}
