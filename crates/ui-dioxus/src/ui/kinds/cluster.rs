//! The detail hooks of the "Cluster" group (Nodes, Namespaces, Events,
//! CustomResourceDefinitions).
//!
//! [`summary`] draws a part above the generic summary, from the fields and relations
//! kd-core gives (`kinds/cluster.rs`, module `keys`):
//! - Node: the cordon and pressure notes, then the Pods of the node: how many are
//!   healthy, in transition, to watch or failing, and the ones to look at first;
//! - Namespace: the count of the loaded objects of each kind in the namespace;
//! - Event: its type, and a button that opens the involved object;
//! - CustomResourceDefinition: a button that opens the list of its kind, by the name of its
//!   entry of the sidebar.
//!
//! Every text comes from the catalog (`kd_catalog`, file `kinds/cluster.rs`).

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::resources::{RelatedObject, ResourceKind, ResourceSummary};
use kd_catalog::detail::keys as dkeys;

use crate::keys::Effect;
use crate::state::UiState;
use crate::table::StatusTone;
use crate::text::display_safe;
use crate::ui::View;

/// Catalog keys of kd-core (`kinds::cluster::keys`) read here.
const NODE_CORDONED: &str = "kinds.field.node_cordoned";
const NODE_PRESSURE: &str = "kinds.field.node_pressure";
const EVENT_TYPE: &str = "kinds.field.event_type";
const CRD_GROUP: &str = "kinds.field.crd_group";
const CRD_PLURAL: &str = "kinds.field.crd_plural";
const NODE_POD_HEALTHY: &str = "kinds.relation.node_pod_healthy";
const NODE_POD_PROGRESSING: &str = "kinds.relation.node_pod_progressing";
const NODE_POD_WARNING: &str = "kinds.relation.node_pod_warning";
const NODE_POD_FAILING: &str = "kinds.relation.node_pod_failing";
const NODE_POD_UNKNOWN: &str = "kinds.relation.node_pod_unknown";
const NAMESPACE_COUNT: &str = "kinds.relation.namespace_count";
const EVENT_OBJECT: &str = "kinds.relation.event_object";

/// Catalog keys of this part.
const CORDONED_NOTE: &str = "kinds.cluster.node_cordoned";
const PRESSURE_NOTE: &str = "kinds.cluster.node_pressure";
const NODE_PODS: &str = "kinds.cluster.node_pods";
const NODE_NO_PODS: &str = "kinds.cluster.node_no_pods";
const NODE_PODS_ATTENTION: &str = "kinds.cluster.node_pods_attention";
const NAMESPACE_LOADED: &str = "kinds.cluster.namespace_loaded";
const NAMESPACE_LOADED_NOTE: &str = "kinds.cluster.namespace_loaded_note";
const NAMESPACE_NOTHING: &str = "kinds.cluster.namespace_nothing_loaded";
const EVENT_OPEN_OBJECT: &str = "kinds.cluster.event_open_object";
const EVENT_OBJECT_UNKNOWN: &str = "kinds.cluster.event_object_unknown";
const CRD_OPEN_TABLE: &str = "kinds.cluster.crd_open_table";
const CRD_NOT_SERVED: &str = "kinds.cluster.crd_not_served";

/// Most Pods listed under "Pods à regarder d'abord".
const ATTENTION_PODS: usize = 8;

/// The health groups of the Pods of a node: relation label, counted key, tone.
const POD_GROUPS: [(&str, &str, StatusTone); 5] = [
    (
        NODE_POD_FAILING,
        "kinds.cluster.node_pods_failing",
        StatusTone::Critical,
    ),
    (
        NODE_POD_WARNING,
        "kinds.cluster.node_pods_warning",
        StatusTone::Warning,
    ),
    (
        NODE_POD_PROGRESSING,
        "kinds.cluster.node_pods_progressing",
        StatusTone::Progress,
    ),
    (
        NODE_POD_UNKNOWN,
        "kinds.cluster.node_pods_unknown",
        StatusTone::Done,
    ),
    (
        NODE_POD_HEALTHY,
        "kinds.cluster.node_pods_healthy",
        StatusTone::Good,
    ),
];

/// The extra part of the Overview tab of a kind of the group, `None` for none.
pub fn summary(view: &View, kind: &ResourceKind, summary: &ResourceSummary) -> Option<Element> {
    // Nothing to add while the object is not read yet.
    if summary.fields.is_empty() || summary.metadata_only {
        return None;
    }
    match (kind.group.as_str(), kind.plural.as_str()) {
        ("", "nodes") => Some(node_part(view, summary)),
        ("", "namespaces") => Some(namespace_part(view, summary)),
        ("", "events") => Some(event_part(view, summary)),
        ("apiextensions.k8s.io", "customresourcedefinitions") => Some(crd_part(view, summary)),
        _ => None,
    }
}

/// The value of a summary field.
fn field<'a>(summary: &'a ResourceSummary, label: &str) -> Option<&'a str> {
    summary
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.as_str())
}

/// The relations with a label.
fn related<'a>(summary: &'a ResourceSummary, label: &str) -> Vec<&'a RelatedObject> {
    summary
        .relations
        .iter()
        .filter(|related| related.label.as_deref() == Some(label))
        .collect()
}

/// A word with its tone, like the conditions.
fn tone_text(tone: StatusTone, text: String) -> Element {
    let class = tone.css_class();
    rsx! {
        span { class: class,
            i {}
            span { "{text}" }
        }
    }
}

/// `Pod shop/web-0`.
fn object_name(related: &RelatedObject) -> String {
    match &related.namespace {
        Some(namespace) => format!(
            "{}/{}",
            display_safe(namespace),
            display_safe(&related.name)
        ),
        None => display_safe(&related.name).into_owned(),
    }
}

/// Opens the drawer of `key` from the drawer, over the list of its kind.
fn open_handler(view: &View, key: ObjectKey) -> impl FnMut(Event<MouseData>) + 'static {
    let click_view = view.clone();
    move |_| super::super::badges::open_in_drawer(&click_view, key.clone())
}

// ------------------------------------------------------------------ nodes

fn node_part(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    let cordoned = field(summary, NODE_CORDONED).map(|_| catalog.text(CORDONED_NOTE));
    let pressure = field(summary, NODE_PRESSURE)
        .map(|conditions| catalog.text_with(PRESSURE_NOTE, &[("conditions", conditions)]));
    let title = catalog.text(NODE_PODS);
    let groups: Vec<Element> = POD_GROUPS
        .iter()
        .filter_map(|(label, counted, tone)| {
            let count = related(summary, label).len() as u64;
            (count > 0).then(|| tone_text(*tone, catalog.text_count(counted, count, &[])))
        })
        .collect();
    let empty = groups.is_empty().then(|| catalog.text(NODE_NO_PODS));
    let attention: Vec<&RelatedObject> = [NODE_POD_FAILING, NODE_POD_WARNING]
        .iter()
        .flat_map(|label| related(summary, label))
        .take(ATTENTION_PODS)
        .collect();
    let attention_title = catalog.text(NODE_PODS_ATTENTION);
    let labels: Vec<String> = attention
        .iter()
        .map(|pod| pod.label.as_deref().map(|label| catalog.text(label)))
        .map(Option::unwrap_or_default)
        .collect();
    let label_width = labels
        .iter()
        .map(|label| crate::table::cell_width(label) + 1.0)
        .fold(0.0, f64::max)
        .ceil();
    let attention_rows: Vec<Element> = attention
        .iter()
        .zip(labels)
        .enumerate()
        .map(|(index, (pod, label))| attention_row(view, index, pod, &label, label_width))
        .collect();
    let show_attention = !attention_rows.is_empty();
    rsx! {
        if let Some(note) = cordoned {
            p { {tone_text(StatusTone::Warning, note)} }
        }
        if let Some(note) = pressure {
            p { {tone_text(StatusTone::Critical, note)} }
        }
        section { class: "dsec node-pods",
            h3 { "{title}" }
            if let Some(empty) = empty {
                p { class: "muted", "{empty}" }
            } else {
                p { class: "node-pod-counts", {groups.into_iter()} }
            }
            if show_attention {
                h3 { "{attention_title}" }
                div { class: "rels", {attention_rows.into_iter()} }
            }
        }
    }
}

/// One Pod to look at: how it is (`label`, in `width` pixels), then its name, as in "Liés".
fn attention_row(
    view: &View,
    index: usize,
    pod: &RelatedObject,
    label: &str,
    width: f64,
) -> Element {
    let name = object_name(pod);
    let object = format!("{} {name}", display_safe(&pod.kind_name));
    let title = view
        .catalog()
        .text_with(dkeys::LINK_TITLE, &[("object", &object)]);
    let room = format!(
        "calc(100% - {}px)",
        width + super::super::detail::RELATED_GAP
    );
    let open_view = view.clone();
    rsx! {
        div { key: "{index}", class: "rel",
            span { class: "kd", width: "{width}px", "{label}" }
            if let Some(key) = pod.key.clone() {
                a {
                    class: "rlink",
                    max_width: "{room}",
                    href: "#",
                    title: "{title}",
                    onclick: move |event: MouseEvent| {
                        event.prevent_default();
                        super::super::badges::open_in_drawer(&open_view, key.clone());
                    },
                    "{name}"
                }
            } else {
                span {
                    class: "rname",
                    max_width: "{room}",
                    title: "{name}",
                    "{name}"
                }
            }
        }
    }
}

// ------------------------------------------------------------------ namespaces

fn namespace_part(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(NAMESPACE_LOADED);
    let note = catalog.text(NAMESPACE_LOADED_NOTE);
    let counts: Vec<(String, String)> = related(summary, NAMESPACE_COUNT)
        .into_iter()
        .map(|related| {
            let count = related.name.parse::<u64>().map_or_else(
                |_| display_safe(&related.name).into_owned(),
                |count| catalog.count(count),
            );
            (display_safe(&related.kind_name).into_owned(), count)
        })
        .collect();
    let empty = counts.is_empty().then(|| catalog.text(NAMESPACE_NOTHING));
    rsx! {
        section { class: "dsec namespace-counts",
            h3 { "{title}" }
            if let Some(empty) = empty {
                p { class: "muted", "{empty}" }
            } else {
                dl { class: "kv",
                    for (index , (kind , count)) in counts.into_iter().enumerate() {
                        div { key: "{index}", class: "kv-row",
                            dt { "{kind}" }
                            dd { class: "mono", "{count}" }
                        }
                    }
                }
            }
            p { class: "muted", "{note}" }
        }
    }
}

// ------------------------------------------------------------------ events

fn event_part(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    let event_type = field(summary, EVENT_TYPE).map(|event_type| {
        let tone = match event_type {
            "Warning" => StatusTone::Warning,
            "Normal" => StatusTone::Good,
            _ => StatusTone::Done,
        };
        tone_text(tone, display_safe(event_type).into_owned())
    });
    let object = related(summary, EVENT_OBJECT).into_iter().next().cloned();
    let open = catalog.text(EVENT_OPEN_OBJECT);
    let unknown = catalog.text(EVENT_OBJECT_UNKNOWN);
    let button = object.as_ref().and_then(|object| {
        let key = object.key.clone()?;
        let kind_name = display_safe(&object.kind_name).into_owned();
        let name = object_name(object);
        let onclick = open_handler(view, key);
        Some(rsx! {
            button { class: "btn", r#type: "button", onclick: onclick,
                "{open}"
                span { class: "kind-name", " {kind_name} " }
                code { "{name}" }
            }
        })
    });
    let unknown = (object.is_some() && button.is_none()).then_some(unknown);
    rsx! {
        section { class: "dsec event-object",
            if let Some(event_type) = event_type {
                p { {event_type} }
            }
            if let Some(button) = button {
                p { {button} }
            }
            if let Some(unknown) = unknown {
                p { class: "muted", "{unknown}" }
            }
        }
    }
}

// ------------------------------------------------------------------ CRDs

fn crd_part(view: &View, summary: &ResourceSummary) -> Element {
    let catalog = view.catalog();
    let (Some(group), Some(plural)) = (field(summary, CRD_GROUP), field(summary, CRD_PLURAL))
    else {
        return rsx! {};
    };
    let served = view
        .frame
        .kinds
        .kinds
        .iter()
        .find(|kind| kind.group == group && kind.plural == plural);
    let Some(served) = served else {
        let note = catalog.text(CRD_NOT_SERVED);
        return rsx! {
            section { class: "dsec crd-table",
                p { class: "muted", "{note}" }
            }
        };
    };
    let entry = super::Entry {
        screen: super::entry_screen(served),
        kind: Some(served),
    };
    let name = crate::ui::sidebar::entry_label(view, &entry);
    let label = catalog.text_with(CRD_OPEN_TABLE, &[("kind", display_safe(&name).as_ref())]);
    let click_view = view.clone();
    let served = served.clone();
    rsx! {
        section { class: "dsec crd-table",
            p {
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| click_view.update(|ui| open_table(ui, &served)),
                    "{label}"
                }
            }
        }
    }
}

/// Goes from a CustomResourceDefinition to the list of the kind it defines: the one its entry
/// of the sidebar opens.
pub(super) fn open_table(ui: &mut UiState, served: &ResourceKind) -> Vec<Effect> {
    let screen = super::entry_screen(served);
    let mut effects = crate::keys::close_detail(ui);
    effects.extend(crate::keys::show_screen(ui, screen));
    ui.sidebar_cursor = screen.into();
    effects
}
