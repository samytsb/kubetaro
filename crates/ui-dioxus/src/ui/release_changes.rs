//! The page of a change of a Helm release, in the place of the Overview of its detail
//! ([`crate::release_changes`]), what its popup adds, and the band that says how it goes.
//!
//! - **An upgrade** is an editor: its values on the left, where its chart comes from on the
//!   right. "Voir ce qui change" has `helm` simulate it, then the page shows what changes.
//! - **A roll back** shows what changes at once, beside the revisions to choose from.
//! - **What changes** is a list of objects, each unfolding to its fields. A value of a Secret
//!   is masked. An object that goes is struck out, in red.
//! - **While it runs**, the band over the Overview says for how long, with "Arrêter…" where
//!   Helm can be stopped; when it failed, what `helm` answered stays there until "Fermer".
//!
//! The values and what `helm` says are text nodes ([`display_safe`]), never an attribute, a
//! list key or a script.

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::codes::param;
use kd_api::detail::DetailView;
use kd_api::edit::{EditChange, EditChangeKind};
use kd_api::helm::{ReleaseChart, ReleaseRevision};
use kd_api::helm_change::{
    ChangeCounts, ChangeFacts, ChangeGoal, ChangeHook, ChangeProblem, ChangeReview, ChangeStep,
    ChartVersion, HelmProgram, KeptChart, ObjectChange, OperationState, ReleaseOperation,
    UpgradeBase,
};
use kd_api::protected::ProtectedAction;
use kd_catalog::keys;
use kd_catalog::kinds::helm::keys as hkeys;
use kd_catalog::release_changes::keys as words;

use super::protected::{change_items, guarded_class, reason_text, send};
use super::{View, icons};
use crate::actions::ObjectAction;
use crate::keys::focus_region;
use crate::release_changes::{
    Ask, ChangeUi, DraftUi, SourceKind, Wanted, ask, cancel, choose, focused, history, input,
    offers_reload, pick_revision, reload, request, restore, set, start, toggle,
};
use crate::state::{DetailUi, Region};
use crate::text::display_safe;

/// The id of the text field of the values.
pub const VALUES_ID: &str = "helm-values";

/// The id of why the change cannot go on (the accessible description of the field).
const PROBLEM_ID: &str = "helm-change-problem";

/// The id of the command that checks the right a read lacks.
const COMMAND_ID: &str = "helm-change-command";

/// The id of the hidden reason of the main button of the page.
const REASON_ID: &str = "helm-change-reason";

/// What the popup calls the object (never translated, as a Pod is).
const RELEASE: &str = "Release";

/// Between two values, one before and one after.
const ARROW: &str = " → ";

// ------------------------------------------------------------------ the page

/// The change prepared on the page of the release `state`.
pub(super) fn page(
    view: &View,
    state: &DetailUi,
    change: &ChangeUi,
    detail: Option<&DetailView>,
) -> Element {
    let catalog = view.catalog();
    let step = change.view.as_ref().map(|shown| &shown.step);
    let review = match step {
        Some(ChangeStep::Reviewed(review)) => Some(review.as_ref()),
        _ => None,
    };
    let latest = history(detail, &state.key)
        .and_then(|history| history.latest())
        .map(|latest| latest.revision);
    let from = change.asked.map(|(from, _)| from).or(latest).unwrap_or(0);
    let next = from.saturating_add(1).to_string();
    if let Wanted::Rollback { .. } = change.wanted {
        return rollback(view, state, change, detail, review, &next);
    }
    let base = change.draft.base.as_ref();
    match (step, base) {
        (Some(ChangeStep::Editing { problem }), Some(base)) => {
            editor(view, state, change, base, problem.as_ref(), false, from)
        }
        (Some(ChangeStep::Checking), Some(base)) => {
            editor(view, state, change, base, None, true, from)
        }
        (Some(ChangeStep::Reviewed(_) | ChangeStep::Sending), _) => {
            let title = catalog.text_with(words::REVIEW_TITLE, &[("revision", &next)]);
            let back = small_button(
                view,
                catalog.text(words::REVIEW_BACK),
                step == Some(&ChangeStep::Sending),
                |ui| ask(ui, Ask::Back),
            );
            let go = go_button(view, state, change, catalog.text(words::UPGRADE));
            let body = match review {
                Some(review) => review_body(view, state, change, review, None),
                None => status(catalog.text(words::SENDING)),
            };
            rsx! {
                {bar(title, catalog.text(words::REVIEW_NOTE), rsx! {
                    {back}
                    {go}
                })}
                {body}
            }
        }
        _ => {
            let title = catalog.text_with(words::EDIT_TITLE, &[("revision", &next)]);
            let body = match step {
                Some(ChangeStep::Failed(problem)) => problem_block(view, problem, true),
                _ => status(catalog.text(words::READING)),
            };
            rsx! {
                {bar(title, catalog.text(words::EDIT_NOTE), cancel_button(view))}
                {body}
            }
        }
    }
}

/// The title of the page, what to know, and its buttons.
fn bar(title: String, note: String, buttons: Element) -> Element {
    rsx! {
        div { class: "hu-bar",
            div { class: "hu-title",
                h3 { "{title}" }
                p { "{note}" }
            }
            div { class: "hu-acts", {buttons} }
        }
    }
}

/// Two columns, or one on a narrow page, as the Overview.
fn columns(view: &View) -> &'static str {
    if super::detail::two_columns(view) {
        "hu-cols"
    } else {
        "hu-cols one"
    }
}

fn status(text: String) -> Element {
    rsx! {
        div { class: "detail-state", role: "status", "{text}" }
    }
}

fn heading(title: String, note: Element) -> Element {
    rsx! {
        div { class: "hu-h",
            h4 { "{title}" }
            {note}
        }
    }
}

/// A button that only changes the page, and goes away with what it changes.
fn small_button(
    view: &View,
    label: String,
    disabled: bool,
    act: impl Fn(&mut crate::state::UiState) + Copy + 'static,
) -> Element {
    let click_view = view.clone();
    rsx! {
        button {
            class: "btn small",
            r#type: "button",
            disabled: disabled,
            onclick: move |_| {
                click_view
                    .update(move |ui| {
                        act(ui);
                        focus_region(ui, Region::Detail)
                    })
            },
            "{label}"
        }
    }
}

/// "Annuler": the Overview comes back.
fn cancel_button(view: &View) -> Element {
    let label = view.catalog().text(keys::ACTION_CANCEL);
    let cancel_view = view.clone();
    rsx! {
        button {
            class: "btn small",
            r#type: "button",
            onclick: move |_| cancel_view.update(cancel),
            "{label}"
        }
    }
}

/// Why the change cannot be sent now: the reason of the button of the line of the detail.
fn blocked(view: &View, key: &ObjectKey, wanted: Wanted) -> Option<String> {
    let action = match wanted {
        Wanted::Upgrade => ObjectAction::Upgrade,
        Wanted::Rollback { .. } => ObjectAction::Rollback,
    };
    crate::actions::block(&view.frame, &view.data.protected, key, action)
        .map(|(code, params)| reason_text(view, code, &params))
}

/// The button that asks the host for its popup, once what the change does is known.
fn go_button(view: &View, state: &DetailUi, change: &ChangeUi, label: String) -> Element {
    let sends = change
        .view
        .as_ref()
        .is_some_and(|shown| shown.step == ChangeStep::Sending);
    let known = change
        .view
        .as_ref()
        .is_some_and(|shown| shown.review().is_some());
    let label = if sends {
        view.catalog().text(words::SENDING)
    } else {
        label
    };
    let reason = blocked(view, &state.key, change.wanted).filter(|_| known);
    let class = guarded_class(view, "btn small primary");
    let click_view = view.clone();
    primary(&class, label, !known, reason, move || {
        let command = request(&click_view.state.peek());
        if let Some(command) = command {
            send(&click_view.app.source, &click_view.frame, command);
        }
    })
}

/// The main button of the page, dimmed for the `reason` or while `helm` runs (`waits`). It then
/// does nothing, and keeps the focus.
fn primary(
    class: &str,
    label: String,
    waits: bool,
    reason: Option<String>,
    act: impl Fn() + 'static,
) -> Element {
    let dimmed = waits || reason.is_some();
    let described = reason.as_ref().map(|_| REASON_ID);
    let title = reason.clone();
    rsx! {
        span { class: "dact", title: title,
            button {
                class: "{class}",
                r#type: "button",
                "aria-disabled": if dimmed { "true" },
                "aria-describedby": described,
                onclick: move |_| {
                    if !dimmed {
                        act();
                    }
                },
                "{label}"
            }
            if let Some(reason) = reason {
                span { id: REASON_ID, class: "protected-reason vh", "{reason}" }
            }
        }
    }
}

// ------------------------------------------------------------------ the editor

/// The values and the chart of an upgrade; `checks`: `helm` simulates it.
fn editor(
    view: &View,
    state: &DetailUi,
    change: &ChangeUi,
    base: &UpgradeBase,
    problem: Option<&ChangeProblem>,
    checks: bool,
    from: u32,
) -> Element {
    let catalog = view.catalog();
    let draft = &change.draft;
    let next = from.saturating_add(1).to_string();
    let title = catalog.text_with(words::EDIT_TITLE, &[("revision", &next)]);
    let label = catalog.text(if checks {
        words::CHECKING
    } else {
        words::CHECK
    });
    let reason = blocked(view, &state.key, change.wanted).or_else(|| {
        draft
            .chart()
            .is_none()
            .then(|| catalog.text(words::PROBLEM_BAD_CHART))
    });
    let check_view = view.clone();
    let go = primary("btn small primary", label, checks, reason, move || {
        check_view.update(|ui| {
            ask(ui, Ask::Check);
            Vec::new()
        })
    });
    // While `helm` simulates, "Annuler" stops it and gives the editor back.
    let back = if checks {
        small_button(view, catalog.text(keys::ACTION_CANCEL), false, |ui| {
            ask(ui, Ask::Back)
        })
    } else {
        cancel_button(view)
    };
    let described = problem.map(|_| PROBLEM_ID);
    let problem = problem.map(|problem| problem_block(view, problem, offers_reload(problem)));
    rsx! {
        {bar(title, catalog.text(words::EDIT_NOTE), rsx! {
            {back}
            {go}
        })}
        {problem}
        div { class: columns(view),
            section { class: "hu-main", {values(view, draft, checks, described, from)} }
            section { class: "hu-side",
                {heading(catalog.text(hkeys::CHART), rsx! {})}
                {chart(view, change, base, checks)}
            }
        }
    }
}

/// The values of the user, the whole text: what is not there is not sent.
fn values(
    view: &View,
    draft: &DraftUi,
    checks: bool,
    described: Option<&'static str>,
    from: u32,
) -> Element {
    let catalog = view.catalog();
    let note = catalog.text_with(words::VALUES_NOTE, &[("revision", &from.to_string())]);
    let changed =
        (draft.lines > 0).then(|| catalog.text_count(words::VALUES_LINES, draft.lines, &[]));
    let restore_label = catalog.text(words::VALUES_RESTORE);
    let text = draft.text.as_str().to_string();
    let count = text.split('\n').count();
    let numbers = (1..=count)
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let label = catalog.text(words::VALUES);
    let empty = catalog.text(hkeys::SET_NONE);
    let restore_view = view.clone();
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    let handles = view.handles;
    let mut editor_handle = handles.editor;
    let state_signal = view.state;
    rsx! {
        {heading(label.clone(), rsx! {
            span { "{note}" }
            if let Some(changed) = changed {
                span { class: "hu-r",
                    "{changed}"
                    button {
                        class: "hu-link",
                        r#type: "button",
                        disabled: checks,
                        onclick: move |_| {
                            restore_view
                                .update(|ui| {
                                    restore(ui);
                                    focus_region(ui, Region::Detail)
                                })
                        },
                        "{restore_label}"
                    }
                }
            }
        })}
        div { class: "yaml yaml-edit hu-yaml",
            pre { class: "yaml-gutter", "aria-hidden": "true", "{numbers}" }
            textarea {
                id: VALUES_ID,
                class: "yaml-input",
                "aria-label": "{label}",
                "aria-describedby": described,
                rows: "{count}",
                wrap: "off",
                spellcheck: "false",
                autocomplete: "off",
                "autocapitalize": "off",
                "autocorrect": "off",
                readonly: checks,
                placeholder: "{empty}",
                value: "{text}",
                onmounted: move |event| {
                    let element = event.data();
                    editor_handle.set(Some(element.clone()));
                    if state_signal.peek().focus == Region::Detail {
                        super::take_focus(handles, element);
                    }
                },
                onfocus: move |_| field_focus(&focus_view, true),
                onblur: move |_| field_focus(&blur_view, false),
                oninput: move |event: FormEvent| {
                    let value = event.value();
                    input_view
                        .update(move |ui| {
                            input(ui, value);
                            Vec::new()
                        })
                },
            }
        }
    }
}

fn field_focus(view: &View, on: bool) {
    view.update(move |ui| {
        focused(ui, on);
        Vec::new()
    });
}

/// Where the chart comes from: one of four, with what the chosen one asks.
fn chart(view: &View, change: &ChangeUi, base: &UpgradeBase, checks: bool) -> Element {
    let catalog = view.catalog();
    let draft = &change.draft;
    let name = display_safe(&base.chart.name).into_owned();
    let version = display_safe(&base.chart.version).into_owned();
    let kept_title = catalog.text_with(
        words::CHART_KEPT,
        &[("chart", &name), ("version", &version)],
    );
    let kept_note = match &base.kept {
        KeptChart::Whole => catalog.text(words::CHART_KEPT_NOTE),
        KeptChart::Depends(names) => catalog.text_with(
            words::CHART_DEPENDS,
            &[("names", &listed(names)), ("version", &version)],
        ),
        KeptChart::Unreadable => {
            catalog.text_with(words::CHART_UNREADABLE, &[("version", &version)])
        }
    };
    let chosen = |kind: SourceKind| draft.source == kind;
    let options = [
        (
            SourceKind::Kept,
            kept_title,
            kept_note,
            base.kept == KeptChart::Whole,
            rsx! {},
        ),
        (
            SourceKind::Repository,
            catalog.text(words::CHART_REPOSITORY),
            catalog.text(words::CHART_REPOSITORY_NOTE),
            true,
            versions(view, change, base, checks),
        ),
        (
            SourceKind::Address,
            catalog.text(words::CHART_ADDRESS),
            catalog.text(words::CHART_ADDRESS_NOTE),
            true,
            address(view, draft, checks),
        ),
        (
            SourceKind::Local,
            catalog.text(words::CHART_LOCAL),
            catalog.text(words::CHART_LOCAL_NOTE),
            true,
            local(view, draft, checks),
        ),
    ]
    .map(|(kind, title, note, usable, body)| {
        let on = chosen(kind);
        let class = match (on, usable) {
            (true, _) => "hu-opt on",
            (_, true) => "hu-opt",
            _ => "hu-opt off",
        };
        let click_view = view.clone();
        rsx! {
            div { key: "{kind:?}", class: class,
                button {
                    class: "hu-radio",
                    r#type: "button",
                    role: "radio",
                    "aria-checked": if on { "true" } else { "false" },
                    disabled: checks || !usable,
                    onclick: move |_| {
                        click_view
                            .update(move |ui| {
                                choose(ui, kind);
                                Vec::new()
                            })
                    },
                    i {}
                    span {
                        b { "{title}" }
                        small { "{note}" }
                    }
                }
                if on && kind != SourceKind::Kept {
                    div { class: "hu-sub", {body} }
                }
            }
        }
    });
    let label = catalog.text(hkeys::CHART);
    rsx! {
        div { role: "radiogroup", "aria-label": "{label}", {options.into_iter()} }
    }
}

/// Names joined as a list, cleaned for the screen.
fn listed(names: &[String]) -> String {
    let names: Vec<String> = names
        .iter()
        .map(|name| display_safe(name).into_owned())
        .collect();
    names.join(", ")
}

/// The versions of the chart in the repositories `helm` knows, and "Actualiser".
fn versions(view: &View, change: &ChangeUi, base: &UpgradeBase, checks: bool) -> Element {
    let catalog = view.catalog();
    let versions = &change.versions;
    let found = versions.found.as_deref().unwrap_or_default();
    let name = display_safe(&base.chart.name).into_owned();
    let said = if versions.reads {
        Some(catalog.text(words::VERSIONS_READING))
    } else if let Some(problem) = &versions.problem {
        Some(problem_text(view, problem).0)
    } else if versions.found.is_some() && found.is_empty() {
        Some(catalog.text_with(words::VERSIONS_NONE, &[("chart", &name)]))
    } else {
        None
    };
    // `helm` sorts them by chart, the newest first: the first line of a chart is its latest.
    let mut last: Option<&str> = None;
    let rows: Vec<Element> = found
        .iter()
        .enumerate()
        .map(|(index, version)| {
            let first = last != Some(version.chart.as_str());
            last = Some(version.chart.as_str());
            version_row(view, change, base, version, index, first, checks)
        })
        .collect();
    let index = catalog.text(words::VERSIONS_INDEX);
    let update = catalog.text(words::VERSIONS_UPDATE);
    let update_view = view.clone();
    let busy = checks || versions.reads;
    rsx! {
        if !rows.is_empty() {
            div { class: "hu-vers", {rows.into_iter()} }
        }
        if let Some(said) = said {
            p { class: "hu-idx", role: "status", "{said}" }
        }
        p { class: "hu-idx",
            "{index}"
            button {
                class: "hu-link",
                r#type: "button",
                "aria-disabled": if busy { "true" },
                onclick: move |_| {
                    if !busy {
                        update_view
                            .update(|ui| {
                                ask(ui, Ask::Versions { update: true });
                                Vec::new()
                            });
                    }
                },
                "{update}"
            }
        }
    }
}

/// One version; `first`: the first of its chart, whose repository is named over it.
fn version_row(
    view: &View,
    change: &ChangeUi,
    base: &UpgradeBase,
    version: &ChartVersion,
    index: usize,
    first: bool,
    checks: bool,
) -> Element {
    let catalog = view.catalog();
    let chart = display_safe(&version.chart).into_owned();
    let number = display_safe(&version.version).into_owned();
    let app = version.app_version.as_ref().map(|app| {
        let app = display_safe(app).into_owned();
        catalog.text_with(words::VERSIONS_APP, &[("version", &app)])
    });
    let tag = if version.version == base.chart.version {
        Some(catalog.text(words::VERSIONS_CURRENT))
    } else {
        first.then(|| catalog.text(words::VERSIONS_LATEST))
    };
    let wanted = (version.chart.clone(), version.version.clone());
    let on = change.draft.picked.as_ref() == Some(&wanted);
    let click_view = view.clone();
    rsx! {
        Fragment { key: "{index}",
            if first {
                div { class: "hu-repo mono", "{chart}" }
            }
            button {
                class: "hu-ver",
                r#type: "button",
                "aria-pressed": if on { "true" } else { "false" },
                disabled: checks,
                onclick: move |_| {
                    let wanted = wanted.clone();
                    click_view
                        .update(move |ui| {
                            set(ui, |draft| draft.picked = Some(wanted));
                            Vec::new()
                        })
                },
                span { class: "v", "{number}" }
                span { class: "a",
                    if let Some(app) = app {
                        "{app}"
                    }
                }
                span { class: "t",
                    if let Some(tag) = tag {
                        "{tag}"
                    }
                }
            }
        }
    }
}

/// An address typed, and its version.
fn address(view: &View, draft: &DraftUi, checks: bool) -> Element {
    let catalog = view.catalog();
    let reference = catalog.text(words::ADDRESS_REFERENCE);
    let version = catalog.text(words::ADDRESS_VERSION);
    let latest = catalog.text(words::VERSIONS_LATEST);
    let typed = move |draft: &mut DraftUi, text| draft.reference = text;
    let numbered = move |draft: &mut DraftUi, text| draft.version = text;
    rsx! {
        {field(view, reference, &draft.reference, "oci://", checks, "hu-field", typed)}
        {field(view, version, &draft.version, &latest, checks, "hu-field short", numbered)}
    }
}

fn field(
    view: &View,
    label: String,
    value: &str,
    empty: &str,
    checks: bool,
    class: &'static str,
    take: impl Fn(&mut DraftUi, String) + Copy + 'static,
) -> Element {
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    rsx! {
        label { class: class,
            span { "{label}" }
            input {
                r#type: "text",
                value: "{value}",
                placeholder: "{empty}",
                spellcheck: "false",
                autocomplete: "off",
                "autocapitalize": "off",
                "autocorrect": "off",
                readonly: checks,
                onfocus: move |_| field_focus(&focus_view, true),
                onblur: move |_| field_focus(&blur_view, false),
                oninput: move |event: FormEvent| {
                    let text = event.value();
                    input_view
                        .update(move |ui| {
                            set(ui, |draft| take(draft, text));
                            Vec::new()
                        })
                },
            }
        }
    }
}

/// A folder or an archive of this computer, picked with the panel of the system.
fn local(view: &View, draft: &DraftUi, checks: bool) -> Element {
    let catalog = view.catalog();
    let path = draft
        .path
        .as_ref()
        .map(|path| display_safe(&path.to_string_lossy()).into_owned());
    let folder = catalog.text(words::LOCAL_FOLDER);
    let archive = catalog.text(words::LOCAL_ARCHIVE);
    let folder_view = view.clone();
    let archive_view = view.clone();
    rsx! {
        if let Some(path) = path {
            p { class: "hu-path mono", title: "{path}", "{path}" }
        }
        div { class: "hu-picks",
            button {
                class: "btn small",
                r#type: "button",
                disabled: checks,
                onclick: move |_| pick(&folder_view, true),
                "{folder}"
            }
            button {
                class: "btn small",
                r#type: "button",
                disabled: checks,
                onclick: move |_| pick(&archive_view, false),
                "{archive}"
            }
        }
    }
}

fn pick(view: &View, folder: bool) {
    let title = view.catalog().text(if folder {
        words::LOCAL_FOLDER
    } else {
        words::LOCAL_ARCHIVE
    });
    let view = view.clone();
    spawn(async move {
        let panel = rfd::AsyncFileDialog::new().set_title(title);
        let picked = if folder {
            panel.pick_folder().await
        } else {
            panel.add_filter("Helm", &["tgz", "gz"]).pick_file().await
        };
        if let Some(picked) = picked {
            let path = picked.path().to_path_buf();
            view.update(move |ui| {
                set(ui, |draft| draft.path = Some(path));
                Vec::new()
            });
        }
    });
}

// ------------------------------------------------------------------ what changes

/// The roll back: what changes, beside the revisions to choose from.
fn rollback(
    view: &View,
    state: &DetailUi,
    change: &ChangeUi,
    detail: Option<&DetailView>,
    review: Option<&ChangeReview>,
    next: &str,
) -> Element {
    let catalog = view.catalog();
    let target = match (change.asked, change.wanted) {
        (Some((_, ChangeGoal::Rollback { to })), _) => Some(to),
        (_, Wanted::Rollback { to }) => to,
        _ => None,
    };
    let Some(target) = target else {
        // The history is still read, or it has one revision.
        let known = history(detail, &state.key).is_some();
        let title = catalog.text(kd_catalog::rollout::keys::ACTION);
        let title = title.trim_end_matches('…').to_string();
        let said = catalog.text(if known {
            words::ROLLBACK_ONLY
        } else {
            words::READING
        });
        return rsx! {
            {bar(title, String::new(), cancel_button(view))}
            {status(said)}
        };
    };
    let number = target.to_string();
    let title = catalog.text_with(words::ROLLBACK_TITLE, &[("revision", &number)]);
    let note = catalog.text_with(words::ROLLBACK_NOTE, &[("revision", next)]);
    let label = catalog.text_with(words::ROLLBACK_ASK, &[("revision", &number)]);
    let go = go_button(view, state, change, label);
    let which = revisions(view, state, change, detail, target);
    let body = match (review, change.view.as_ref().map(|shown| &shown.step)) {
        (Some(review), _) => review_body(view, state, change, review, Some(which)),
        (None, step) => {
            let said = match step {
                Some(ChangeStep::Failed(problem)) => problem_block(view, problem, true),
                Some(ChangeStep::Sending) => status(catalog.text(words::SENDING)),
                _ => status(catalog.text(words::ROLLBACK_COMPARING)),
            };
            rsx! {
                div { class: columns(view),
                    section { class: "hu-main", {said} }
                    section { class: "hu-side", {which} }
                }
            }
        }
    };
    rsx! {
        {bar(title, note, rsx! {
            {cancel_button(view)}
            {go}
        })}
        {body}
    }
}

/// "Vers quelle révision ?": the history, the latest one aside.
fn revisions(
    view: &View,
    state: &DetailUi,
    change: &ChangeUi,
    detail: Option<&DetailView>,
    target: u32,
) -> Element {
    let catalog = view.catalog();
    let known = history(detail, &state.key);
    let latest = known
        .and_then(|history| history.latest())
        .map_or(0, |latest| latest.revision);
    let sends = change
        .view
        .as_ref()
        .is_some_and(|shown| shown.step == ChangeStep::Sending);
    let rows: Vec<Element> = known
        .map(|history| history.history.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|revision| {
            let current = revision.revision == latest;
            revision_row(view, revision, current, revision.revision == target, sends)
        })
        .collect();
    let more = known
        .filter(|history| history.more > 0)
        .map(|history| catalog.text_count(hkeys::HISTORY_MORE, u64::from(history.more), &[]));
    rsx! {
        {heading(catalog.text(words::ROLLBACK_WHICH), rsx! {})}
        div { class: "helm-revs", {rows.into_iter()} }
        if let Some(more) = more {
            p { class: "rel-more", "{more}" }
        }
    }
}

fn revision_row(
    view: &View,
    revision: &ReleaseRevision,
    current: bool,
    on: bool,
    sends: bool,
) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let number = revision.revision;
    let tone = super::helm::revision_tone(revision);
    let status = display_safe(&revision.status).into_owned();
    let (age, at) = match revision.updated_at {
        _ if current => (catalog.text(words::VERSIONS_CURRENT), String::new()),
        Some(at) => (catalog.date_cell(at, now), catalog.date_time(at, now)),
        None => (String::new(), String::new()),
    };
    let word = catalog.text(hkeys::REVISION);
    let click_view = view.clone();
    rsx! {
        button {
            key: "{number}",
            class: "helm-rev",
            r#type: "button",
            "aria-label": "{word} {number}, {status}",
            "aria-pressed": if on { "true" } else { "false" },
            disabled: current || sends,
            onclick: move |_| {
                click_view
                    .update(move |ui| {
                        pick_revision(ui, number);
                        Vec::new()
                    })
            },
            span { class: "n", "{number}" }
            span { class: "{tone}", i {} span { "{status}" } }
            span { class: "at", title: "{at}", "{age}" }
        }
    }
}

/// What the change does: its objects, its chart, its values and what the chart runs.
/// `which`: the revisions to choose from, for a roll back, whose values then go under the
/// objects.
fn review_body(
    view: &View,
    state: &DetailUi,
    change: &ChangeUi,
    review: &ChangeReview,
    which: Option<Element>,
) -> Element {
    let catalog = view.catalog();
    let namespace = state.key.namespace.as_deref().unwrap_or_default();
    let counts = review.counts();
    let rows: Vec<Element> = review
        .objects
        .iter()
        .enumerate()
        .map(|(index, object)| object_row(view, object, index, change, namespace))
        .collect();
    let more = (review.more_objects > 0)
        .then(|| catalog.text_count(hkeys::OBJECTS_MORE, u64::from(review.more_objects), &[]));
    let same = (review.same_objects > 0 && !counts.is_empty())
        .then(|| catalog.text_count(words::OBJECTS_SAME, u64::from(review.same_objects), &[]));
    let flux = review.flux.then(|| catalog.text(words::FLUX));
    let changed =
        u64::try_from(review.values.len()).unwrap_or(u64::MAX) + u64::from(review.more_values);
    let values = |gap: bool| {
        let title = catalog.text(words::VALUES);
        let none = (changed == 0).then(|| catalog.text(words::VALUES_NONE));
        rsx! {
            div { class: if gap { "hu-part hu-gap" } else { "hu-part" },
                {heading(title, rsx! {})}
                if let Some(none) = none {
                    p { class: "hu-same", "{none}" }
                } else {
                    div { class: "edit-changes",
                        {change_items(view, &review.values, review.more_values)}
                    }
                }
            }
        }
    };
    let rolls_back = which.is_some();
    let hooks = (!review.hooks.is_empty()).then(|| hooks(view, &review.hooks, rolls_back));
    let objects_word = catalog.text(hkeys::TAB_OBJECTS);
    rsx! {
        if let Some(flux) = flux {
            p { class: "hu-flux", role: "note", "{flux}" }
        }
        div { class: columns(view),
            section { class: "hu-main",
                {heading(objects_word, rsx! {
                    span { {counts_text(view, counts)} }
                })}
                div { class: "hu-objs", {rows.into_iter()} }
                if let Some(more) = more {
                    p { class: "hu-same", "{more}" }
                }
                if let Some(same) = same {
                    p { class: "hu-same", "{same}" }
                }
                if rolls_back {
                    {values(true)}
                }
            }
            section { class: "hu-side",
                if let Some(which) = which {
                    div { class: "hu-part", {which} }
                }
                div { class: "hu-part",
                    {heading(catalog.text(hkeys::CHART), rsx! {})}
                    {chart_facts(view, &review.chart_before, &review.chart_after)}
                }
                if !rolls_back {
                    {values(false)}
                }
                {hooks}
            }
        }
    }
}

/// "3 modifiés, 1 ajouté, 1 supprimé", the last one in red.
fn counts_text(view: &View, counts: ChangeCounts) -> Element {
    let catalog = view.catalog();
    if counts.is_empty() {
        let none = catalog.text(words::OBJECTS_NONE);
        return rsx! { "{none}" };
    }
    let parts: Vec<(usize, String, bool)> = [
        (words::OBJECTS_CHANGED, counts.changed, false),
        (words::OBJECTS_ADDED, counts.added, false),
        (words::OBJECTS_REMOVED, counts.removed, true),
        (hkeys::OBJECTS_MORE, counts.more, false),
    ]
    .into_iter()
    .filter(|(_, count, _)| *count > 0)
    .enumerate()
    .map(|(index, (key, count, hot))| (index, catalog.text_count(key, u64::from(count), &[]), hot))
    .collect();
    rsx! {
        for (index , text , hot) in parts {
            if index > 0 {
                ", "
            }
            if hot {
                b { class: "hu-hot", "{text}" }
            } else {
                "{text}"
            }
        }
    }
}

/// One object that changes, folded or not. An added or a removed one has nothing to unfold.
fn object_row(
    view: &View,
    change: &ObjectChange,
    index: usize,
    page: &ChangeUi,
    namespace: &str,
) -> Element {
    let catalog = view.catalog();
    let object = &change.object;
    let kind = display_safe(&object.kind).into_owned();
    let version = display_safe(&object.api_version).into_owned();
    let name = match object.namespace.as_deref() {
        Some(other) if other != namespace => {
            format!("{}/{}", display_safe(other), display_safe(&object.name))
        }
        _ => display_safe(&object.name).into_owned(),
    };
    let (class, word) = match change.kind {
        EditChangeKind::Added => ("add", words::OBJECT_ADDED),
        EditChangeKind::Removed => ("del", words::OBJECT_REMOVED),
        EditChangeKind::Changed => ("mod", words::OBJECT_CHANGED),
    };
    let word = catalog.text(word);
    let unfolds = !change.fields.is_empty();
    let open = unfolds && page.open.contains(&index);
    let count = fields_text(view, change);
    let click_view = view.clone();
    let line = rsx! {
        if unfolds {
            {icons::chevron_right(13)}
        } else {
            i {}
        }
        span { class: "kd", title: "{version}", "{kind}" }
        span { class: "nm mono", title: "{name}", "{name}" }
        span { class: "n", "{count}" }
        span { class: "w", "{word}" }
    };
    rsx! {
        div { key: "{index}", class: if open { "hu-obj {class} open" } else { "hu-obj {class}" },
            if unfolds {
                button {
                    class: "hu-row",
                    r#type: "button",
                    "aria-expanded": if open { "true" } else { "false" },
                    onclick: move |_| {
                        click_view
                            .update(move |ui| {
                                toggle(ui, index);
                                Vec::new()
                            })
                    },
                    {line}
                }
            } else {
                div { class: "hu-row", {line} }
            }
            if open {
                div { class: "edit-changes",
                    {change_items(view, &change.fields, change.more_fields)}
                }
            }
        }
    }
}

/// "3 champs", or "1 valeur masquée" when nothing else changes in a Secret.
fn fields_text(view: &View, change: &ObjectChange) -> String {
    let catalog = view.catalog();
    let count = u64::try_from(change.field_count()).unwrap_or(u64::MAX);
    if change.kind != EditChangeKind::Changed {
        return String::new();
    }
    if count == 0 {
        return catalog.text(words::FIELDS_UNREAD);
    }
    let masked = |field: &EditChange| field.masked;
    let key = if change.more_fields == 0 && change.fields.iter().all(masked) {
        words::FIELDS_MASKED
    } else {
        words::FIELDS
    };
    catalog.text_count(key, count, &[])
}

/// The version of the chart and the one of its application, before and after.
fn chart_facts(view: &View, before: &ReleaseChart, after: &ReleaseChart) -> Element {
    let catalog = view.catalog();
    let version = |chart: &ReleaseChart| {
        let version = display_safe(&chart.version).into_owned();
        if before.name == after.name {
            version
        } else {
            format!("{} {version}", display_safe(&chart.name))
        }
    };
    let empty = catalog.text(keys::TABLE_CELL_EMPTY);
    let application = |chart: &ReleaseChart| {
        chart.app_version.as_deref().map_or_else(
            || empty.clone(),
            |version| display_safe(version).into_owned(),
        )
    };
    let rows = [
        (words::CHART_VERSION, version(before), version(after)),
        (
            words::CHART_APPLICATION,
            application(before),
            application(after),
        ),
    ]
    .map(|(key, before, after)| (catalog.text(key), before, after));
    rsx! {
        dl { class: "okv",
            for (label , before , after) in rows {
                div { key: "{label}", class: "okv-row",
                    dt { "{label}" }
                    dd { class: "mono",
                        if before == after {
                            "{after}"
                        } else {
                            "{before}{ARROW}"
                            b { "{after}" }
                        }
                    }
                }
            }
        }
    }
}

/// What the chart runs around the change.
fn hooks(view: &View, hooks: &[ChangeHook], rolls_back: bool) -> Element {
    let catalog = view.catalog();
    let rows: Vec<(usize, String, String, String)> = hooks
        .iter()
        .enumerate()
        .map(|(index, hook)| {
            let when = catalog.text(match (hook.before, rolls_back) {
                (true, false) => words::HOOKS_BEFORE_UPGRADE,
                (false, false) => words::HOOKS_AFTER_UPGRADE,
                (true, true) => words::HOOKS_BEFORE_ROLLBACK,
                (false, true) => words::HOOKS_AFTER_ROLLBACK,
            });
            let kind = display_safe(&hook.kind).into_owned();
            (index, kind, display_safe(&hook.name).into_owned(), when)
        })
        .collect();
    rsx! {
        div { class: "hu-part",
            {heading(catalog.text(words::HOOKS), rsx! {})}
            for (index , kind , name , when) in rows {
                div { key: "{index}", class: "hu-hook",
                    span { class: "kd", "{kind}" }
                    span { class: "mono", "{name}" }
                    small { "{when}" }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ why it cannot

/// Why a change cannot go on, in one sentence, and what `helm` said.
fn problem_text(view: &View, problem: &ChangeProblem) -> (String, Option<String>) {
    let catalog = view.catalog();
    let text = |key: &str| catalog.text(key);
    let sentence = match problem {
        ChangeProblem::NoHelm => text(words::PROBLEM_NO_HELM),
        ChangeProblem::OldHelm(version) => {
            let version = display_safe(version).into_owned();
            catalog.text_with(words::PROBLEM_OLD_HELM, &[("version", &version)])
        }
        ChangeProblem::HelmUnusable => text(words::PROBLEM_UNUSABLE),
        ChangeProblem::TimedOut => text(words::PROBLEM_TIMED_OUT),
        ChangeProblem::Offline => text(words::PROBLEM_OFFLINE),
        ChangeProblem::ContextMoved => text(words::PROBLEM_CONTEXT_MOVED),
        ChangeProblem::BadName => text(words::PROBLEM_BAD_NAME),
        ChangeProblem::Changed => text(words::PROBLEM_CHANGED),
        ChangeProblem::Pending => text(words::PROBLEM_PENDING),
        ChangeProblem::Unread { code, params } => reason_text(view, *code, params),
        ChangeProblem::SecondDocument(line) => {
            let line = catalog.count(u64::from(*line));
            catalog.text_with(words::PROBLEM_SECOND_DOCUMENT, &[("line", &line)])
        }
        ChangeProblem::ValuesTooLarge => text(words::PROBLEM_VALUES_TOO_LARGE),
        ChangeProblem::Incomplete(names) => {
            catalog.text_with(words::PROBLEM_INCOMPLETE, &[("names", &listed(names))])
        }
        ChangeProblem::BadChart => text(words::PROBLEM_BAD_CHART),
        ChangeProblem::PasswordInAddress => text(words::PROBLEM_PASSWORD_IN_ADDRESS),
        ChangeProblem::Disk => text(words::PROBLEM_DISK),
        ChangeProblem::Said(Some(said)) => {
            let said = display_safe(said.expose()).into_owned();
            return (text(words::PROBLEM_SAID), Some(said));
        }
        ChangeProblem::Said(None) => text(words::PROBLEM_SILENT),
        ChangeProblem::BadAnswer => text(words::PROBLEM_BAD_ANSWER),
    };
    (sentence, None)
}

/// Why, over the page, the command that checks a right that lacks, and "Recharger" when a new
/// read helps.
fn problem_block(view: &View, problem: &ChangeProblem, reloads: bool) -> Element {
    let (sentence, said) = problem_text(view, problem);
    let command = match problem {
        ChangeProblem::Unread { params, .. } => params.get(param::COMMAND),
        _ => None,
    };
    let command = command.map(|command| display_safe(command).into_owned());
    let reload_button = reloads.then(|| {
        super::reload_button(view, |ui| {
            reload(ui);
            focus_region(ui, Region::Detail)
        })
    });
    rsx! {
        div { class: "edit-problem hu-problem", role: "alert",
            // The id is on the sentence: WebKitGTK reads nothing of an element with that role.
            p { id: PROBLEM_ID, class: "fail-title", "{sentence}" }
            if let Some(said) = said {
                pre { class: "hu-said selectable", "{said}" }
            }
            if let Some(command) = command {
                p { class: "check-line", {super::banner::can_i(view, COMMAND_ID, command)} }
            }
            if let Some(reload_button) = reload_button {
                div { class: "edit-problem-actions", {reload_button} }
            }
        }
    }
}

// ------------------------------------------------------------------ the Overview

/// Over the Overview of a release: the change that runs, or how the last one ended.
pub(super) fn band(view: &View, key: &ObjectKey, latest: u32) -> Element {
    let Some(operation) = view.app.source.releases().operation(key) else {
        return rsx! {};
    };
    if operation.runs() {
        return running(view, &operation);
    }
    match &operation.state {
        OperationState::Failed { problem, reverted } => {
            ended(view, &operation, Some(problem), *reverted, latest)
        }
        OperationState::Stopped => ended(view, &operation, None, false, latest),
        _ => rsx! {},
    }
}

/// Without `helm`, what is missing to change the release.
pub(super) fn no_helm(view: &View) -> Element {
    if view.frame.helm != HelmProgram::Missing {
        return rsx! {};
    }
    let text = view.catalog().text(words::NO_HELM);
    rsx! {
        p { class: "muted helm-hint hu-nohelm", role: "note", "{text}" }
    }
}

fn running(view: &View, operation: &ReleaseOperation) -> Element {
    let catalog = view.catalog();
    let revision = operation.to.to_string();
    let title = match operation.goal {
        ChangeGoal::Upgrade => catalog.text_with(words::RUN_UPGRADE, &[("revision", &revision)]),
        ChangeGoal::Rollback { to } => {
            catalog.text_with(words::RUN_ROLLBACK, &[("to", &to.to_string())])
        }
    };
    let asked = operation.can_stop()
        && view
            .ui
            .detail
            .as_ref()
            .is_some_and(|detail| detail.release.stop_asked == Some(operation.id));
    let note = if asked {
        catalog.text_with(words::RUN_STOP_NOTE, &[("revision", &revision)])
    } else if operation.state == OperationState::Stopping {
        catalog.text(words::RUN_STOPPING)
    } else {
        let time = catalog.age(operation.started_at, view.frame.now);
        catalog.text_with(words::RUN_NOTE, &[("time", &time)])
    };
    let id = operation.id;
    let ask_to_stop = move |on: bool| {
        move |ui: &mut crate::state::UiState| {
            if let Some(detail) = ui.detail.as_mut() {
                detail.release.stop_asked = on.then_some(id);
            }
        }
    };
    let buttons = if asked {
        let label = catalog.text(words::RUN_STOP_YES);
        let source = view.app.source.clone();
        let release = operation.release.clone();
        let stop_view = view.clone();
        rsx! {
            {small_button(view, catalog.text(words::RUN_STOP_NO), false, ask_to_stop(false))}
            button {
                class: "btn small danger",
                r#type: "button",
                onclick: move |_| {
                    source.releases().stop(&release);
                    stop_view.update(|ui| focus_region(ui, Region::Detail));
                },
                "{label}"
            }
        }
    } else if operation.can_stop() {
        small_button(
            view,
            catalog.text(words::RUN_STOP),
            false,
            ask_to_stop(true),
        )
    } else {
        rsx! {}
    };
    rsx! {
        div { class: "hu-run", role: "status",
            i { class: "hu-ring" }
            div { class: "hu-by",
                b { "{title}" }
                p { "{note}" }
            }
            {buttons}
        }
    }
}

/// The last change failed or was stopped: why, "Revenir à la révision 14…" and "Fermer".
fn ended(
    view: &View,
    operation: &ReleaseOperation,
    problem: Option<&ChangeProblem>,
    reverted: bool,
    latest: u32,
) -> Element {
    let catalog = view.catalog();
    let revision = operation.to.to_string();
    let from = operation.from.to_string();
    let title = match (problem, operation.goal) {
        (None, _) => catalog.text_with(words::END_STOPPED, &[("revision", &revision)]),
        (_, ChangeGoal::Upgrade) => {
            catalog.text_with(words::END_UPGRADE_FAILED, &[("revision", &revision)])
        }
        (_, ChangeGoal::Rollback { to }) => {
            catalog.text_with(words::END_ROLLBACK_FAILED, &[("to", &to.to_string())])
        }
    };
    let (why, said) = match problem {
        Some(problem) => match problem_text(view, problem) {
            (_, Some(said)) => (Some(catalog.text(words::END_SAID)), Some(said)),
            (sentence, None) => (Some(sentence), None),
        },
        None => (Some(catalog.text(words::END_HALF)), None),
    };
    let back_again = reverted.then(|| catalog.text_with(words::END_REVERTED, &[("from", &from)]));
    // Helm wrote its revision: the one before can come back.
    let back = (latest > operation.from && !reverted).then(|| {
        let label = catalog.text_with(words::ROLLBACK_ASK, &[("revision", &from)]);
        let click_view = view.clone();
        let release = operation.release.clone();
        let to = Some(operation.from);
        rsx! {
            button {
                class: "btn small",
                r#type: "button",
                onclick: move |_| {
                    let release = release.clone();
                    click_view
                        .update(move |ui| {
                            let table = ui.active_table();
                            start(ui, table, release, Wanted::Rollback { to })
                        })
                },
                "{label}"
            }
        }
    });
    let close = catalog.text(keys::ACTION_CLOSE);
    let source = view.app.source.clone();
    let close_view = view.clone();
    let id = operation.id;
    rsx! {
        div { class: "banner critical inline hu-fail", role: "alert",
            div { class: "banner-body",
                p { class: "banner-title", "{title}" }
                if let Some(back_again) = back_again {
                    p { class: "banner-detail", "{back_again}" }
                }
                if let Some(why) = why {
                    p { class: "banner-detail", "{why}" }
                }
                if let Some(said) = said {
                    pre { class: "hu-said selectable", "{said}" }
                }
            }
            div { class: "banner-actions",
                {back}
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| {
                        source.releases().close(id);
                        close_view.update(|ui| focus_region(ui, Region::Detail));
                    },
                    "{close}"
                }
            }
        }
    }
}

// ------------------------------------------------------------------ the popup

/// Whether `action` changes a release, and the number of the change its popup reads.
fn change_of(action: &ProtectedAction) -> Option<u64> {
    match action {
        ProtectedAction::UpgradeRelease { change, .. }
        | ProtectedAction::RollBackRelease { change, .. } => Some(*change),
        _ => None,
    }
}

fn facts(view: &View, action: &ProtectedAction) -> Option<ChangeFacts> {
    view.app.source.releases().prepared(change_of(action)?)
}

/// Whether the popup shows a change that is no longer the one prepared: its button is off.
pub(super) fn gone(view: &View, action: &ProtectedAction) -> bool {
    change_of(action).is_some() && facts(view, action).is_none()
}

/// The word of the recap for the object of `action`, when it is a release.
pub(super) fn popup_kind(action: &ProtectedAction) -> Option<&'static str> {
    change_of(action).map(|_| RELEASE)
}

/// "Mettre à jour la release checkout-api", or "Revenir à la révision 12 de la release …".
pub(super) fn popup_title(view: &View, action: &ProtectedAction) -> Option<String> {
    let catalog = view.catalog();
    match action {
        ProtectedAction::UpgradeRelease { release, .. } => {
            let name = display_safe(&release.name).into_owned();
            Some(catalog.text_with(words::POPUP_UPGRADE, &[("name", &name)]))
        }
        ProtectedAction::RollBackRelease {
            release, revision, ..
        } => {
            let name = display_safe(&release.name).into_owned();
            let revision = revision.to_string();
            let values = [("name", name.as_str()), ("revision", revision.as_str())];
            Some(catalog.text_with(words::POPUP_ROLLBACK, &values))
        }
        _ => None,
    }
}

/// The rows of the recap: the revision, the chart and the objects.
pub(super) fn recap_rows(view: &View, action: &ProtectedAction) -> Element {
    let Some(facts) = facts(view, action) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let named = |chart: &ReleaseChart| {
        format!(
            "{} {}",
            display_safe(&chart.name),
            display_safe(&chart.version)
        )
    };
    let before = named(&facts.chart_before);
    let after = if facts.chart_before.name == facts.chart_after.name {
        display_safe(&facts.chart_after.version).into_owned()
    } else {
        named(&facts.chart_after)
    };
    let same_chart = facts.chart_before == facts.chart_after;
    let [revision, chart, objects] =
        [hkeys::REVISION, hkeys::CHART, hkeys::TAB_OBJECTS].map(|key| catalog.text(key));
    let (from, to) = (facts.from, facts.to);
    rsx! {
        div { class: "recap-row",
            dt { "{revision}" }
            dd { class: "replicas",
                code { class: "before", "{from}" }
                span { class: "arrow", "{ARROW}" }
                code { class: "after", "{to}" }
            }
        }
        div { class: "recap-row",
            dt { "{chart}" }
            dd { class: "replicas",
                code { class: "before", "{before}" }
                if !same_chart {
                    span { class: "arrow", "{ARROW}" }
                    code { class: "after", "{after}" }
                }
            }
        }
        div { class: "recap-row",
            dt { "{objects}" }
            dd { {counts_text(view, facts.counts)} }
        }
    }
}

/// Flux that will put its own version back, in the warning well; then what the chart runs.
pub(super) fn popup_note(view: &View, action: &ProtectedAction) -> Element {
    let Some(facts) = facts(view, action) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let flux = facts.flux.then(|| catalog.text(words::FLUX));
    let runs = [(true, words::POPUP_BEFORE), (false, words::POPUP_AFTER)].map(|(before, key)| {
        let names: Vec<String> = facts
            .hooks
            .iter()
            .filter(|hook| hook.before == before)
            .map(|hook| format!("{} {}", display_safe(&hook.kind), display_safe(&hook.name)))
            .collect();
        (!names.is_empty()).then(|| catalog.text_with(key, &[("names", &names.join(", "))]))
    });
    let any = runs.iter().any(Option::is_some);
    rsx! {
        if let Some(flux) = flux {
            div { class: "write-notes", role: "note",
                p { "{flux}" }
            }
        }
        if any {
            div { class: "write-notes plain",
                for line in runs.into_iter().flatten() {
                    p { key: "{line}", "{line}" }
                }
            }
        }
    }
}

/// "Revenir à la révision 14 si la mise à jour échoue": the box of the popup of an upgrade.
pub(super) fn popup_option(view: &View, action: &ProtectedAction) -> Element {
    let (ProtectedAction::UpgradeRelease { revert, .. }, Some(facts)) =
        (action, facts(view, action))
    else {
        return rsx! {};
    };
    let label = view.catalog().text_with(
        words::POPUP_REVERT,
        &[("revision", &facts.from.to_string())],
    );
    super::operate::option_button(view, label, *revert)
}
