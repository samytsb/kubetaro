//! The layer of the picture of the header, behind the top bar and the headline of the
//! Overview (O8, O10 of `docs/behaviour.md`).
//!
//! It is one empty element, there as long as the window so that the picture comes in once
//! per launch, and seen on the Overview only. Our script ([`crate::fx`]) puts its canvas in
//! it. It is told whether the layer is shown, and nothing of the cluster. Without the script
//! the layer is the plain ground of the header, and the page is whole.

use std::borrow::Cow;

use dioxus::desktop::wry::http::Response;
use dioxus::desktop::{DesktopContext, use_asset_handler};
use dioxus::prelude::*;

use super::View;
use crate::fx::{self, Answer};

/// The layer, for the render of `view`.
pub fn render(view: &View) -> Element {
    let shown = crate::overview::in_sight(&view.ui, &view.frame);
    // A headless render has no window, so no page to give a script to.
    let window = try_consume_context::<DesktopContext>().is_some();
    rsx! {
        // Never a child of ours in it: the script puts its canvas there.
        div {
            id: "header-fx",
            class: "header-fx",
            "aria-hidden": "true",
            "data-shown": "{shown}",
        }
        if window {
            HeaderScript {}
        }
    }
}

/// The answer to `/fx/header.js`, and the script, loaded once the layer is in the page. No
/// property: it is drawn once.
#[component]
fn HeaderScript() -> Element {
    use_asset_handler(fx::HANDLER, |request, responder| {
        let uri = request.uri();
        // From memory: the thread of the window waits for nothing.
        responder.respond(response(fx::answer(
            uri.path(),
            uri.query().unwrap_or_default(),
        )));
    });
    rsx! {
        span {
            hidden: true,
            onmounted: move |_| {
                // Without it there is no picture, and nothing else is missing.
                let _ = dioxus::desktop::window().webview.evaluate_script(fx::LOADER);
            },
        }
    }
}

/// The HTTP answer.
fn response(answer: Answer) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(answer.status)
        .header("Content-Type", answer.content_type)
        .header("Cache-Control", "no-store")
        .body(Cow::Borrowed(answer.body))
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}
