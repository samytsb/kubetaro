//! What the UI adds to the diagnostic report of the host ([`kd_shell::diagnostic`]):
//! the UI stack, the locale and the keyboard layout, read on the UI thread, and the
//! restarts after a crash that led to this process.
//!
//! The report is built when its preview opens and kept as it is: what the user reads
//! is exactly what "Copier le rapport" copies.

use kd_shell::ReportEnv;

/// The UI stack, with the exact version of Dioxus this crate pins (`Cargo.toml`).
pub const UI_STACK: &str = "Dioxus 0.7.10";

/// What the UI knows for the report. On the UI thread (the keyboard layout is read
/// from the text input context of the window).
pub fn report_env() -> ReportEnv {
    ReportEnv {
        ui: UI_STACK.to_string(),
        locale: system::locale(),
        keyboard: system::keyboard_layout(),
        restarts: crate::restart::restart_count(),
    }
}

#[cfg(target_os = "macos")]
mod system {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSTextView;
    use objc2_foundation::NSLocale;

    /// The locale of the user (`fr_FR`): the system setting, not `LANG`, which an app
    /// opened from the Finder does not get.
    pub(super) fn locale() -> Option<String> {
        let identifier = NSLocale::currentLocale().localeIdentifier().to_string();
        (!identifier.is_empty()).then_some(identifier)
    }

    /// The selected keyboard layout (`com.apple.keylayout.French`), from the input
    /// context of a text view that is never shown: the webview has no input context
    /// while no editable field has the focus. `None` off the main thread.
    pub(super) fn keyboard_layout() -> Option<String> {
        let main_thread = MainThreadMarker::new()?;
        let view = NSTextView::new(main_thread);
        let context = view.inputContext()?;
        let source = context.selectedKeyboardInputSource()?.to_string();
        (!source.is_empty()).then_some(source)
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    /// The locale of the environment (`LC_ALL`, then `LC_MESSAGES`, then `LANG`),
    /// without its encoding (`fr_FR.UTF-8` is `fr_FR`).
    pub(super) fn locale() -> Option<String> {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.is_empty())
            .map(|value| value.split('.').next().unwrap_or_default().to_string())
            .filter(|value| !value.is_empty())
    }

    /// Not read on this system.
    pub(super) fn keyboard_layout() -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ui_stack_names_the_pinned_dioxus() {
        let manifest = include_str!("../Cargo.toml");
        let version = UI_STACK.strip_prefix("Dioxus ").expect("Dioxus first");
        assert!(
            manifest.contains(&format!("dioxus = {{ version = \"={version}\"")),
            "UI_STACK does not match the Dioxus pinned in Cargo.toml"
        );
    }

    #[test]
    fn the_env_holds_the_ui_stack() {
        // Off the main thread here: the keyboard layout is not read.
        let env = report_env();
        assert_eq!(env.ui, UI_STACK);
        assert_eq!(env.restarts, 0);
    }
}
