//! The declared ports of an object in its detail, each with its own forward: the
//! "Ports" section of a Service, a Deployment or a StatefulSet ([`section`]), and the
//! ports of a container of a Pod ([`rows`]).
//!
//! A row reads as kubectl writes a port (`http 80→8080/TCP`), then `nodePort 30080`
//! for a Service port that has one; a port of a Pod template starts with its container.
//! On its right:
//! - a TCP port: "Rediriger…", the port-forward dialog of the host with that remote port
//!   chosen ([`crate::actions::forward_port`]); disabled with the reason of "Redirection
//!   de port…" on the bar ([`crate::actions::block`]), which describes it;
//! - a TCP port whose forward runs: its dot, its local address (a link that opens in
//!   the browser once Active) and "Arrêter" ([`crate::actions::stop_forward`]); while it
//!   reconnects, the sync sign in place of the dot, and since when and why on a second
//!   line;
//! - a UDP or SCTP port: nothing (`kubectl port-forward` carries TCP only).

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::detail::PortView;
use kd_api::port_forward::{ForwardState, PortForward, local_url};
use kd_catalog::keys;

use super::{View, icons};
use crate::actions::ObjectAction;
use crate::port_forward::running_on;
use crate::text::display_safe;

/// A port as kubectl writes it: `http 80→8080/TCP` (the target only when it differs
/// from the port), `8080/TCP` without a name.
pub fn port_text(port: &PortView) -> String {
    let mut text = String::new();
    if let Some(name) = &port.name {
        text.push_str(&display_safe(name));
        text.push(' ');
    }
    let number = port.port.to_string();
    text.push_str(&number);
    if let Some(target) = &port.target_port
        && *target != number
    {
        text.push('→');
        text.push_str(&display_safe(target));
    }
    text.push('/');
    text.push_str(&display_safe(&port.protocol));
    text
}

/// The "Ports" section of the Overview of `key` (a Service, a Deployment or a
/// StatefulSet): one row per declared port. Nothing without a port.
pub fn section(view: &View, key: &ObjectKey, ports: &[PortView]) -> Element {
    if ports.is_empty() {
        return rsx! {};
    }
    let title = view.catalog().text(keys::PORT_FORWARD_PORTS);
    rsx! {
        section { class: "dsec ports-part",
            h3 { "{title}" }
            {rows(view, key, ports)}
        }
    }
}

/// The rows of `ports` of `key`, in order.
pub fn rows(view: &View, key: &ObjectKey, ports: &[PortView]) -> Element {
    let items: Vec<Element> = ports
        .iter()
        .enumerate()
        .map(|(index, port)| row(view, key, index, port))
        .collect();
    rsx! {
        ul { class: "ports", {items.into_iter()} }
    }
}

/// One port: its container (a Pod template), its text, its nodePort, then its action; since
/// when and why its forward was lost, on a second line, while it reconnects.
fn row(view: &View, key: &ObjectKey, index: usize, port: &PortView) -> Element {
    let container = port
        .container
        .as_deref()
        .map(|name| display_safe(name).into_owned());
    let text = port_text(port);
    let node_port = port.node_port.map(|node| format!("nodePort {node}"));
    let forward = port
        .forwardable()
        .then(|| running_on(&view.frame.status.forwards, key, port.port))
        .flatten();
    let action = port.forwardable().then(|| match forward {
        Some(forward) => running(view, port.port, forward),
        None => start(view, key, port.port),
    });
    let lost = forward.and_then(|forward| {
        let why = super::port_forward::lost_reason(view, &forward.state)?;
        Some((super::port_forward::state_word(view, &forward.state), why))
    });
    let line = rsx! {
        if let Some(container) = container {
            span { class: "mono pctr", title: "{container}", "{container}" }
        }
        span { class: "mono pnum", "{text}" }
        if let Some(node_port) = node_port {
            span { class: "mono pnode", "{node_port}" }
        }
        if let Some(action) = action {
            span { class: "pact", {action} }
        }
    };
    match lost {
        Some((word, why)) => rsx! {
            li { key: "{index}", class: "port lost",
                div { class: "pline", {line} }
                p { class: "pwhy",
                    {word}
                    " · {why}"
                }
            }
        },
        None => rsx! {
            li { key: "{index}", class: "port", {line} }
        },
    }
}

/// The right of a TCP port whose `forward` runs: its state, its address and "Arrêter".
fn running(view: &View, port: u16, forward: &PortForward) -> Element {
    let catalog = view.catalog();
    let id = forward.id;
    let sign = super::port_forward::state_sign(&forward.state, 12);
    let address = format!("127.0.0.1:{}", forward.local_port);
    let url = local_url(forward.local_port);
    let open = catalog.text(keys::PORT_FORWARD_OPEN);
    let stop = catalog.text(keys::PORT_FORWARD_STOP);
    let stop_label =
        catalog.text_with(keys::PORT_FORWARD_STOP_PORT, &[("port", &port.to_string())]);
    let active = forward.state == ForwardState::Active;
    let stop_view = view.clone();
    rsx! {
        {sign}
        if active {
            a {
                class: "mono purl",
                href: "{url}",
                rel: "noreferrer",
                title: "{open}",
                "{address}"
                {icons::external(12)}
            }
        } else {
            span { class: "mono purl", "{address}" }
        }
        button {
            class: "btn small",
            r#type: "button",
            "aria-label": "{stop_label}",
            onclick: move |_| stop_view.update(move |ui| crate::actions::stop_forward(ui, id)),
            {icons::stop(14)}
            "{stop}"
        }
    }
}

/// The right of a TCP port without a forward: "Rediriger…".
fn start(view: &View, key: &ObjectKey, port: u16) -> Element {
    let catalog = view.catalog();
    let number = port.to_string();
    let label = catalog.text(keys::PORT_FORWARD_FORWARD);
    let name = catalog.text_with(keys::PORT_FORWARD_FORWARD_PORT, &[("port", &number)]);
    let reason = crate::actions::block(
        &view.frame,
        &view.data.protected,
        key,
        ObjectAction::PortForward,
    )
    .map(|(code, params)| super::protected::reason_text(view, code, &params));
    let disabled = reason.is_some();
    // The bar's "Redirection de port…" is disabled with the same reason, written in its
    // hidden description: the port buttons point to it.
    let described = reason
        .as_ref()
        .map(|_| super::actions::DETAIL_FORWARD_REASON_ID);
    let class = super::protected::guarded_class(view, "btn small");
    let click_view = view.clone();
    let target = key.clone();
    rsx! {
        span { class: "dact", title: reason,
            button {
                class: "{class}",
                r#type: "button",
                "aria-disabled": if disabled { "true" },
                "aria-label": "{name}",
                "aria-describedby": described,
                onclick: move |_| {
                    if disabled {
                        return;
                    }
                    let key = target.clone();
                    click_view.update(move |ui| crate::actions::forward_port(ui, &key, port))
                },
                {icons::forward(14)}
                "{label}"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(name: Option<&str>, port: u16, target: Option<&str>, protocol: &str) -> PortView {
        PortView {
            name: name.map(str::to_string),
            port,
            target_port: target.map(str::to_string),
            protocol: protocol.to_string(),
            node_port: None,
            container: None,
        }
    }

    #[test]
    fn a_port_reads_as_kubectl_writes_it() {
        assert_eq!(
            port_text(&port(Some("http"), 80, Some("8080"), "TCP")),
            "http 80→8080/TCP"
        );
        assert_eq!(port_text(&port(None, 53, Some("53"), "UDP")), "53/UDP");
        assert_eq!(
            port_text(&port(Some("grpc"), 9000, Some("grpc"), "TCP")),
            "grpc 9000→grpc/TCP"
        );
        assert_eq!(port_text(&port(None, 8080, None, "TCP")), "8080/TCP");
    }
}
