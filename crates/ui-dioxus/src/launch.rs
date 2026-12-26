//! The desktop window and the launch of the app.
//!
//! - Window: 1440 x 900 by default, never below 1100 x 700. On macOS the
//!   OS title bar is transparent over a full-size content view, so the traffic lights
//!   sit in the top 44 px of the sidebar (Triage), which drags the window like the main
//!   bars. `--window-bounds` also pins its origin (rule R7).
//! - Page: the custom index of [`crate::page`] with its content security policy, and the
//!   `kd://` protocol that serves the stylesheet and the bundled fonts.
//! - Navigation: Dioxus opens `http(s)` links in the system browser and never in the
//!   webview; every other navigation away from the app page is refused here.
//! - No context menu, so no developer tools or reload in any build. No menu bar in the
//!   window either (Windows, Linux).

use std::borrow::Cow;

use dioxus::desktop::wry::http::Response;
use dioxus::desktop::{Config, LogicalPosition, LogicalSize, WindowBuilder};
use dioxus::prelude::LaunchBuilder;
use kd_catalog::Locale;
use kd_shell::settings::PreferencesWriter;
use kd_tokens::FontPlan;
use kd_tokens::room::Light;

use crate::frame::SidebarFold;
use crate::light::of_pref;
use crate::clusters::ClusterNews;
use crate::new_version::VersionNews;
use crate::page::{ASSET_SCHEME, AssetServer, index_html};
use crate::ui::{App, AppContext};

/// The window title (the OS hides it behind the transparent OS title bar).
pub const WINDOW_TITLE: &str = "Kubetaro";

/// Where and how big the window opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowPlacement {
    /// Content width and height, in points.
    pub size: (f64, f64),
    /// Top-left corner of the window, in points from the top-left of the main display;
    /// `None` lets the system place it.
    pub origin: Option<(f64, f64)>,
}

/// Opens the window and runs the app until it closes. Never returns on macOS. The mode
/// (without a saved one, the page asks the system) and the sidebar are those saved in the
/// preferences: known before the first drawing, so that nothing changes colour or width when
/// the window opens. `versions` watches the newer versions of the app, once a context is
/// open and while its switch is on.
pub fn launch(mut context: AppContext, placement: WindowPlacement, versions: Option<VersionNews>) {
    let saved = context
        .preferences
        .as_ref()
        .map(PreferencesWriter::current)
        .unwrap_or_default();
    context.initial.light.chosen = saved.light.map(of_pref);
    context.initial.fold = SidebarFold::of(saved.sidebar);
    context.initial.debug_image = saved.debug_image;
    context.initial.compare.hidden = saved.compare_hidden;
    context.initial.clusters.chosen = saved.clusters;
    context.initial.notifications = crate::notify::supported().then_some(saved.notifications);
    crate::notify::speak(context.catalog.locale());
    context.initial.new_version = versions
        .as_ref()
        .map(VersionNews::state)
        .unwrap_or_default();
    let config = desktop_config(
        placement,
        &kd_tokens::font_plan(),
        context.catalog.locale(),
        context.initial.light.chosen,
    );
    LaunchBuilder::desktop()
        .with_cfg(config)
        .with_context(context)
        .with_context(versions)
        .with_context(Some(ClusterNews::new()))
        .launch(App);
}

/// The Dioxus desktop configuration; the page opens in `language`, on the air of `light`
/// (`None`: the mode of the system) until its first drawing.
pub fn desktop_config(
    placement: WindowPlacement,
    fonts: &FontPlan,
    language: Locale,
    light: Option<Light>,
) -> Config {
    let assets = AssetServer::new(light, fonts);
    let config = Config::new()
        .with_window(window_builder(placement))
        .with_custom_index(index_html(language))
        .with_custom_protocol(ASSET_SCHEME, move |_webview, request| {
            asset_response(&assets, request.uri().path())
        })
        .with_navigation_handler(|_url| false)
        .with_disable_context_menu(true);
    // macOS needs a menu at the top of the screen: ⌘C, ⌘V and ⌘Q are its items. It is the
    // one Dioxus makes, but for its Quit, which asks first while a shell runs. Elsewhere it
    // would be a bar in the window, and the webview knows these keys by itself.
    #[cfg(target_os = "macos")]
    let config = match crate::ui::quit::menu() {
        Some(menu) => config.with_menu(menu),
        None => config,
    };
    #[cfg(not(target_os = "macos"))]
    let config = config.with_menu(None);
    match light.map(Light::air) {
        Some(air) => config.with_background_color((air.r, air.g, air.b, 255)),
        None => config,
    }
}

/// The window: size, position, minimum size and title bar style.
fn window_builder(placement: WindowPlacement) -> WindowBuilder {
    let (width, height) = placement.size;
    let mut builder = WindowBuilder::new()
        .with_title(WINDOW_TITLE)
        .with_inner_size(LogicalSize::new(width, height))
        .with_min_inner_size(LogicalSize::new(
            f64::from(kd_tokens::layout::WINDOW_MIN_WIDTH),
            f64::from(kd_tokens::layout::WINDOW_MIN_HEIGHT),
        ));
    if let Some((x, y)) = placement.origin {
        builder = builder.with_position(LogicalPosition::new(x, y));
    }
    title_bar(builder)
}

/// A transparent title bar over a full-size content view (macOS).
#[cfg(target_os = "macos")]
fn title_bar(builder: WindowBuilder) -> WindowBuilder {
    use dioxus::desktop::tao::platform::macos::WindowBuilderExtMacOS;
    // Triage: the traffic lights sit in the top 44 px of the sidebar, centred in its
    // height, in line with the context switcher under them.
    builder
        .with_titlebar_transparent(true)
        .with_fullsize_content_view(true)
        .with_title_hidden(true)
        .with_traffic_light_inset(LogicalPosition::new(18.0, 15.0))
}

/// Other systems keep their native title bar, which shows the icon of the window (macOS takes
/// the one of the bundle): without one Dioxus would put its own.
#[cfg(not(target_os = "macos"))]
fn title_bar(builder: WindowBuilder) -> WindowBuilder {
    let icon = dioxus::desktop::icon_from_memory(include_bytes!("../assets/icon-128.png"));
    builder.with_window_icon(icon.ok())
}

/// The HTTP answer of the `kd://` protocol for `path`.
fn asset_response(assets: &AssetServer, path: &str) -> Response<Cow<'static, [u8]>> {
    let asset = assets.respond(path);
    Response::builder()
        .status(asset.status)
        .header("Content-Type", asset.content_type)
        // Fonts are fetched in CORS mode from the `dioxus://` page.
        .header("Access-Control-Allow-Origin", "*")
        .header("Cache-Control", "no-store")
        .body(Cow::Owned(asset.body))
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}
