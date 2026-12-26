//! What keeps the letters of somebody who types fast.
//!
//! Each field is drawn by the program (`value: "{text}"`), and a drawing reaches the page after
//! the key that caused it, sometimes after the next ones. The script of this module leaves out a
//! text that is older than what the field holds; for that it needs to know how many changes the
//! program had read when it drew, which [`count`] says.

use dioxus::prelude::*;

/// The script, run once when the page is there. A constant: nothing of the cluster is in it.
pub const SCRIPT: &str = include_str!("../../assets/fx/typed.js");

/// Counts the changes of the fields for the script: the element that says the number, and what
/// the root calls at each `input` event that reaches it.
pub fn count() -> (Element, impl FnMut() + Copy + 'static) {
    let mut read = use_signal(|| 0_u64);
    (rsx! { Count { read } }, move || read += 1)
}

/// The number, drawn alone: a key does not draw the whole page again for it.
#[component]
fn Count(read: ReadSignal<u64>) -> Element {
    // A test has no window.
    let window = try_consume_context::<dioxus::desktop::DesktopContext>().is_some();
    rsx! {
        span {
            id: "typed",
            hidden: true,
            "data-count": "{read}",
            onmounted: move |_| {
                if window {
                    let _ = dioxus::desktop::window().webview.evaluate_script(SCRIPT);
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::rc::Rc;

    use dioxus::core::{Event, Mutation};
    use dioxus::html::{
        PlatformEventData, SerializedFormData, SerializedHtmlEventConverter, set_event_converter,
    };

    use super::*;

    #[test]
    fn the_script_makes_no_code_and_talks_to_nobody() {
        for banned in crate::fx::BANNED {
            assert!(!SCRIPT.contains(banned), "{banned}");
        }
        assert!(SCRIPT.contains("getElementById(\"typed\")"));
    }

    /// A field whose text is a state of the program, under a root that counts.
    #[component]
    fn Page() -> Element {
        let (typed, mut on_typed) = count();
        let mut text = use_signal(String::new);
        rsx! {
            div { oninput: move |_| on_typed(),
                input { value: "{text}", oninput: move |event| text.set(event.value()) }
                {typed}
            }
        }
    }

    #[test]
    fn a_text_is_drawn_with_the_number_of_changes_it_holds() {
        set_event_converter(Box::new(SerializedHtmlEventConverter));
        let mut dom = VirtualDom::new(Page);
        let listeners: Vec<_> = dom
            .rebuild_to_vec()
            .edits
            .iter()
            .filter_map(|edit| match edit {
                Mutation::NewEventListener { name, id } if name == "input" => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(listeners.len(), 2, "the root and the field");
        let mut said = vec![dioxus_ssr::render(&dom)];
        for text in ["a", "ap"] {
            let form = SerializedFormData::new(String::from(text), Vec::new());
            let data: Rc<dyn Any> = Rc::new(PlatformEventData::new(Box::new(form)));
            dom.runtime()
                .handle_event("input", Event::new(data, true), listeners[1]);
            dom.process_events();
            dom.render_immediate_to_vec();
            said.push(dioxus_ssr::render(&dom));
        }
        for (page, (text, count)) in said.iter().zip([("", 0), ("a", 1), ("ap", 2)]) {
            assert!(page.contains(&format!("value=\"{text}\"")), "{page}");
            assert!(page.contains(&format!("data-count=\"{count}\"")), "{page}");
        }
    }
}
