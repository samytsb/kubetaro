//! The line icons of the app (the tables, the sidebar, the main bar), as inline SVG
//! elements. They use `currentColor`, so CSS gives them their color: no icon carries
//! a color of its own.
//!
//! The frame has its own set, thinner and on the 24 grid: [`frame`].

pub mod frame;

use dioxus::prelude::*;

/// A 16 x 16 icon box of `size` pixels with the given paths.
fn icon(size: u32, body: Element) -> Element {
    rsx! {
        svg {
            class: "icon",
            width: "{size}",
            height: "{size}",
            view_box: "0 0 16 16",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.5",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            {body}
        }
    }
}

/// An ExternalSecret (a key).
pub fn key(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "5.5", cy: "10.5", r: "3" }
            path { d: "M7.7 8.3 13 3m-2 2 1.6 1.6M9.6 6.4l1.2 1.2" }
        },
    )
}

/// A padlock (the protected mark, the protected actions).
pub fn lock(size: u32) -> Element {
    icon(
        size,
        rsx! {
            rect { x: "3.5", y: "7", width: "9", height: "6.5", rx: "1.5" }
            path { d: "M5.5 7V5.2a2.5 2.5 0 0 1 5 0V7" }
        },
    )
}

/// A pencil: its body on the diagonal, the line of its ferrule ("Éditer").
pub fn pencil(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M10.8 2.7a1.5 1.5 0 0 1 2.1 0l.4.4a1.5 1.5 0 0 1 0 2.1L6 12.5l-3.2.7.7-3.2z" }
            path { d: "M9.5 4l2.5 2.5" }
        },
    )
}

/// A trash can: the lid line, its handle, the can with two inner lines ("Supprimer…").
pub fn trash(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M2.5 4.5h11" }
            path { d: "M6.2 4.5V3.2a.9.9 0 0 1 .9-.9h1.8a.9.9 0 0 1 .9.9v1.3" }
            path { d: "M4 4.5l.7 8.3a1.2 1.2 0 0 0 1.2 1.1h4.2a1.2 1.2 0 0 0 1.2-1.1l.7-8.3" }
            path { d: "M6.8 7v4.4" }
            path { d: "M9.2 7v4.4" }
        },
    )
}

/// A chevron pointing down.
pub fn chevron(size: u32) -> Element {
    rsx! {
        span { class: "chev", {icon(size, rsx! { path { d: "m5 6.5 3 3 3-3" } })} }
    }
}

/// A magnifier.
pub fn search(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "7", cy: "7", r: "4.5" }
            path { d: "m10.5 10.5 3 3" }
        },
    )
}

/// A check mark.
pub fn check(size: u32) -> Element {
    icon(size, rsx! { path { d: "m3.5 8.5 3 3 6-7" } })
}

/// A dash: a box with some of its rows checked.
pub fn dash(size: u32) -> Element {
    icon(size, rsx! { path { d: "M4 8h8" } })
}

/// Two arrows in a circle (sync, resync).
pub fn sync(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M3 8a5 5 0 0 1 8.6-3.5L13 6M13 8a5 5 0 0 1-8.6 3.5L3 10" }
            path { d: "M13 3v3h-3M3 13v-3h3" }
        },
    )
}

/// A vertical arrow with a head at each end (the scale of a workload).
pub fn scale(size: u32) -> Element {
    icon(
        size,
        rsx! { path { d: "M8 2.5v11M5 5.5l3-3 3 3M5 10.5l3 3 3-3" } },
    )
}

/// An arrow turning back on itself (the restart of a workload).
pub fn restart(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M3 8a5 5 0 1 0 1.5-3.5L3 6" }
            path { d: "M3 3v3h3" }
        },
    )
}

/// An arrow going back (the rollback of a Deployment).
pub fn undo(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M6 9.3 2.7 6 6 2.7" }
            path { d: "M2.7 6h7a3.65 3.65 0 0 1 0 7.3H7.3" }
        },
    )
}

/// An arrow going up in a circle (the upgrade of a Helm release).
pub fn upgrade(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "8", cy: "8", r: "6.2" }
            path { d: "M8 11V5.2M5.5 7.6 8 5.1l2.5 2.5" }
        },
    )
}

/// An arrow pointing up (an edge read from the lower object to the upper one).
pub fn arrow_up(size: u32) -> Element {
    icon(size, rsx! { path { d: "M8 13V3m-4 4 4-4 4 4" } })
}

/// An arrow pointing down (an edge from the upper object to the lower one).
pub fn arrow_down(size: u32) -> Element {
    icon(size, rsx! { path { d: "M8 3v10m-4-4 4 4 4-4" } })
}

/// A cross (the close button of the chain drawer).
pub fn close(size: u32) -> Element {
    icon(size, rsx! { path { d: "m4.5 4.5 7 7m0-7-7 7" } })
}

/// A chevron pointing right (folded), turned down by CSS when open.
pub fn chevron_right(size: u32) -> Element {
    rsx! {
        span { class: "chev-r", {icon(size, rsx! { path { d: "m6.5 5 3 3-3 3" } })} }
    }
}

/// An arrow entering a bracket ("Redirection de port…").
pub fn forward(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M9.5 2.5h2.5a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5H9.5" }
            path { d: "M2.5 8h7.5m-2.5-2.5L10 8l-2.5 2.5" }
        },
    )
}

/// A rounded square (stop a port-forward).
pub fn stop(size: u32) -> Element {
    icon(
        size,
        rsx! {
            rect { x: "4", y: "4", width: "8", height: "8", rx: "1.5" }
        },
    )
}

/// A drawing pin ("Épingler"): its body is the first path, filled by CSS once pinned.
pub fn pin(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M6 2.5h4M6.5 2.5h3v3.8l2 2.2v1.3h-7V8.5l2-2.2z" }
            path { d: "M8 9.8v3.7" }
        },
    )
}

/// An arrow leaving a box ("Ouvrir dans le navigateur").
pub fn external(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M12.5 9v3a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 12V5A1.5 1.5 0 0 1 4 3.5h3" }
            path { d: "M9.5 2.5h4v4M13.5 2.5 7.5 8.5" }
        },
    )
}

/// Two sheets ("Copier la chaîne").
pub fn copy(size: u32) -> Element {
    icon(
        size,
        rsx! {
            rect { x: "5.5", y: "5.5", width: "8", height: "8", rx: "1.5" }
            path { d: "M10.5 3.5v-.5A1.5 1.5 0 0 0 9 1.5H4A1.5 1.5 0 0 0 2.5 3v5A1.5 1.5 0 0 0 4 9.5h.5" }
        },
    )
}

/// A terminal (exec, "Terminal s").
pub fn terminal(size: u32) -> Element {
    icon(
        size,
        rsx! {
            rect { x: "1.5", y: "2.5", width: "13", height: "11", rx: "2" }
            path { d: "m4.5 6 2 2-2 2M8.5 10.5h3" }
        },
    )
}

/// Two sliders (configuration).
pub fn config(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M3 4.5h6.2M12.2 4.5H13M3 11.5h1.4M7.4 11.5H13" }
            circle { cx: "10.7", cy: "4.5", r: "1.5" }
            circle { cx: "5.9", cy: "11.5", r: "1.5" }
        },
    )
}

/// Three stacked layers (custom resources).
pub fn layers(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M8 2.2 14 5.2 8 8.2 2 5.2Z" }
            path { d: "M2 8.1 8 11.1l6-3M2 11 8 14l6-3" }
        },
    )
}

/// Argo CD: a branch merging back (GitOps), for its sidebar entry.
pub fn argo(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "4.5", cy: "3.5", r: "1.6" }
            circle { cx: "4.5", cy: "12.5", r: "1.6" }
            circle { cx: "11.5", cy: "6", r: "1.6" }
            path { d: "M4.5 5.1v5.8" }
            path { d: "M11.5 7.6c0 2.6-2.2 3.4-5.4 4.2" }
        },
    )
}

/// cert-manager: a certificate with its seal, for its sidebar entry.
pub fn certificate(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M9 12.5H3.5a1 1 0 0 1-1-1v-8a1 1 0 0 1 1-1h9a1 1 0 0 1 1 1V7" }
            path { d: "M5 5.5h6M5 8h3" }
            circle { cx: "11.5", cy: "10", r: "2" }
            path { d: "m10.4 11.7-.6 2.8 1.7-.9 1.7.9-.6-2.8" }
        },
    )
}

/// Three dots: a menu of more actions ("⋯").
pub fn more(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "3.5", cy: "8", r: "0.6" }
            circle { cx: "8", cy: "8", r: "0.6" }
            circle { cx: "12.5", cy: "8", r: "0.6" }
        },
    )
}

/// "⋮": the menu of a row of a list.
pub fn more_vertical(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "8", cy: "3.5", r: "0.6" }
            circle { cx: "8", cy: "8", r: "0.6" }
            circle { cx: "8", cy: "12.5", r: "0.6" }
        },
    )
}

/// A 24 x 24 icon box (the line icons of the palette and the sheet, drawn as in the
/// Triage mockup), stroked as thick as the 16 x 16 ones at the same size. Most of these
/// shapes are Lucide icons (ISC License; some derived from Feather, MIT License): see
/// `LICENSE-Lucide.txt` next to this file and NOTICE.
fn icon24(size: u32, body: Element) -> Element {
    rsx! {
        svg {
            class: "icon",
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "2.25",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            {body}
        }
    }
}

/// A box: a Pod.
pub fn pod(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z" }
            path { d: "m3.3 7 8.7 5 8.7-5" }
            path { d: "M12 22V12" }
        },
    )
}

/// Two arrows in a circle: an ExternalSecret (it syncs).
pub fn sync_object(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M3 12a9 9 0 0 1 15.7-6L21 8" }
            path { d: "M21 3v5h-5" }
            path { d: "M21 12a9 9 0 0 1-15.7 6L3 16" }
            path { d: "M8 16H3v5" }
        },
    )
}

/// A database: a SecretStore.
pub fn database(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            ellipse { cx: "12", cy: "5", rx: "9", ry: "3" }
            path { d: "M3 5v14a9 3 0 0 0 18 0V5" }
            path { d: "M3 12a9 3 0 0 0 18 0" }
        },
    )
}

/// A keyboard: the shortcuts sheet.
pub fn keyboard(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            rect { width: "20", height: "14", x: "2", y: "5", rx: "2" }
            path { d: "M6 9h.01M10 9h.01M14 9h.01M18 9h.01M7 12.5h.01M11 12.5h.01M15 12.5h.01M7.5 16h9" }
        },
    )
}

/// An eye: show the values of a Secret.
pub fn eye(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M2.06 12.35a1 1 0 0 1 0-.7 10.75 10.75 0 0 1 19.88 0 1 1 0 0 1 0 .7 10.75 10.75 0 0 1-19.88 0" }
            circle { cx: "12", cy: "12", r: "3" }
        },
    )
}

/// An eye that is struck: something the user hides.
pub fn eye_off(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M10.7 5.1a10.7 10.7 0 0 1 11.2 6.6 1 1 0 0 1 0 .7 10.700 10.700 0 0 1-1.400 2.500" }
            path { d: "M14.100 14.200a3 3 0 0 1-4.200-4.300" }
            path { d: "M17.500 17.500a10.750 10.750 0 0 1-15.400-5.200 1 1 0 0 1 0-.700 10.700 10.700 0 0 1 4.400-5.100" }
            path { d: "m2 2 20 20" }
        },
    )
}

/// A pulse line: "Pourquoi ça échoue ?".
pub fn activity(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M22 12h-4l-3 8.5L9 3.5 6 12H2" }
        },
    )
}

/// An arrow out of a tray: a file to send.
pub fn upload(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M12 3v12M7 8l5-5 5 5" }
            path { d: "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" }
        },
    )
}

/// A folder of a container.
pub fn folder(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" }
        },
    )
}

/// A file of a container.
pub fn file(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z" }
            path { d: "M14 2v4a2 2 0 0 0 2 2h4" }
        },
    )
}

/// Lines of text: the logs.
pub fn file_text(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z" }
            path { d: "M14 2v4a2 2 0 0 0 2 2h4" }
            path { d: "M10 9H8M16 13H8M16 17H8" }
        },
    )
}

/// A sheet with a plus ("Créer depuis un YAML…").
pub fn file_plus(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            path { d: "M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z" }
            path { d: "M14 2v4a2 2 0 0 0 2 2h4" }
            path { d: "M12 18v-6M9 15h6" }
        },
    )
}

/// A clipboard: the diagnostic report.
pub fn clipboard(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            rect { width: "8", height: "4", x: "8", y: "2", rx: "1" }
            path { d: "M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2" }
        },
    )
}

/// A circle with an exclamation mark: the cause banner of the drawer.
pub fn alert_circle(size: u32) -> Element {
    icon24(
        size,
        rsx! {
            circle { cx: "12", cy: "12", r: "9" }
            path { d: "M12 8v4.5M12 16h.01" }
        },
    )
}

/// Two bars: the "Paused" state of the log stream.
pub fn pause(size: u32) -> Element {
    icon(size, rsx! { path { d: "M6 4v8M10 4v8" } })
}

/// A triangle pointing right ("Reprendre…": a CronJob runs on its schedule again).
pub fn play(size: u32) -> Element {
    icon(size, rsx! { path { d: "M5.5 3.5v9l7-4.5z" } })
}

/// A circle crossed out ("Cordonner…": no new Pod on the Node).
pub fn ban(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "8", cy: "8", r: "5.5" }
            path { d: "m4.2 11.8 7.6-7.6" }
        },
    )
}

/// A shield, and its check ("Changer le mode").
pub fn shield(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M8 1.9 13 3.7v4.1c0 3-2.1 5.3-5 6.3-2.9-1-5-3.3-5-6.3V3.7z" }
            path { d: "m5.8 7.9 1.6 1.6 2.9-3" }
        },
    )
}

/// A plus ("Nouvelle règle…").
pub fn plus(size: u32) -> Element {
    icon(size, rsx! { path { d: "M8 3.2v9.6M3.2 8h9.6" } })
}

/// A lightning bolt ("Déclencher…": a Job now, outside the schedule).
pub fn zap(size: u32) -> Element {
    icon(size, rsx! { path { d: "M9 2 3.5 9H8l-1 5 5.5-7H8z" } })
}

/// Two points, each with a line towards the other ("Actualiser…": Argo CD compares the
/// cluster with the source again).
pub fn compare(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "4", cy: "4", r: "1.75" }
            circle { cx: "12", cy: "12", r: "1.75" }
            path { d: "M8.7 4h2A1.3 1.3 0 0 1 12 5.3v4.9M7.3 12h-2A1.3 1.3 0 0 1 4 10.7V5.8" }
        },
    )
}

/// A stamp ("Renouveler…": the issuer signs a new certificate).
pub fn stamp(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M9.3 8.7V5.8c0-1 .7-1.1.7-2.4a2 2 0 0 0-4 0c0 1.3.7 1.4.7 2.4v2.9" }
            path { d: "M13.3 10.3a1.6 1.6 0 0 0-1.6-1.6H4.3a1.6 1.6 0 0 0-1.6 1.6v1a.7.7 0 0 0 .7.7h9.2a.7.7 0 0 0 .7-.7z" }
            path { d: "M3.3 14.5h9.4" }
        },
    )
}

/// An arrow into a tray: download the log lines.
pub fn download(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M8 2.5v7.5m-3-3 3 3 3-3M3 12.5h10" }
        },
    )
}

/// A clock: the time of each log line ("Timestamps" of the logs).
pub fn clock(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "8", cy: "8", r: "5.75" }
            path { d: "M8 4.9V8l2.1 1.3" }
        },
    )
}

/// Lines of text whose second line wraps back under the first ("Wrap" of the logs).
pub fn wrap_text(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M2.5 4h11M2.5 8h9a2 2 0 0 1 0 4H8m1.5-1.5L8 12l1.5 1.5M2.5 12h3" }
        },
    )
}

/// A warning triangle: a Warning Event.
pub fn alert_triangle(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M7.1 2.6 1.9 11.7a1 1 0 0 0 .9 1.5h10.4a1 1 0 0 0 .9-1.5L8.9 2.6a1 1 0 0 0-1.8 0Z" }
            path { d: "M8 6.2v3M8 11.2h.01" }
        },
    )
}

/// A circle with a check mark: a Normal Event.
pub fn check_circle(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "8", cy: "8", r: "6" }
            path { d: "m5.6 8.1 1.7 1.7 3.2-3.4" }
        },
    )
}

/// A speech bubble (the assistant panel).
pub fn chat(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M3.5 3h9A1.5 1.5 0 0 1 14 4.5v5.5a1.5 1.5 0 0 1-1.5 1.5H8l-3 2.5v-2.5H3.5A1.5 1.5 0 0 1 2 10V4.5A1.5 1.5 0 0 1 3.5 3Z" }
        },
    )
}

/// A speech bubble with a plus ("Nouvelle conversation").
pub fn new(size: u32) -> Element {
    icon(
        size,
        rsx! {
            path { d: "M3.5 3h9A1.5 1.5 0 0 1 14 4.5v5.5a1.5 1.5 0 0 1-1.5 1.5H8l-3 2.5v-2.5H3.5A1.5 1.5 0 0 1 2 10V4.5A1.5 1.5 0 0 1 3.5 3Z" }
            path { d: "M8 5.2v3.6M6.2 7h3.6" }
        },
    )
}

/// An arrow pointing up ("Envoyer" of the assistant).
pub fn send(size: u32) -> Element {
    icon(size, rsx! { path { d: "M8 13V3.5M4 7.5l4-4 4 4" } })
}

/// A gear (the settings of the assistant).
pub fn gear(size: u32) -> Element {
    icon(
        size,
        rsx! {
            circle { cx: "8", cy: "8", r: "2" }
            path { d: "M8 1.8v1.7M8 12.5v1.7M14.2 8h-1.7M3.5 8H1.8M12.4 3.6l-1.2 1.2M4.8 11.2l-1.2 1.2M12.4 12.4l-1.2-1.2M4.8 4.8 3.6 3.6" }
            circle { cx: "8", cy: "8", r: "4.4" }
        },
    )
}

/// An arrow leaving a corner (the notice of where the assistant sends its data).
pub fn arrow_out(size: u32) -> Element {
    icon(size, rsx! { path { d: "M5.5 10.5 11 5M6.5 4.5H11.5V9.5" } })
}

/// An arrow to the left: back to the list.
pub fn arrow_left(size: u32) -> Element {
    icon(size, rsx! { path { d: "M12.5 8h-9M7 4 3 8l4 4" } })
}

/// An arrow to the right: from an object to the one it stops.
pub fn arrow_right(size: u32) -> Element {
    icon(size, rsx! { path { d: "M3.5 8h9M9 4l4 4-4 4" } })
}

/// Two arrows pointing out to opposite corners ("⤢": the panel of the shells takes more room).
pub fn expand(size: u32) -> Element {
    icon(
        size,
        rsx! { path { d: "M9.5 2.5h4v4M13.5 2.5 9 7M6.5 13.5h-4v-4M2.5 13.5 7 9" } },
    )
}

/// Two arrows pointing in from opposite corners (the panel of the shells goes back).
pub fn collapse(size: u32) -> Element {
    icon(
        size,
        rsx! { path { d: "M13.5 2.5 9 7M9 3.5V7h3.5M2.5 13.5 7 9M7 12.5V9H3.5" } },
    )
}
