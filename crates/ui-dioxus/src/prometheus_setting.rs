//! "Prometheus history…" (M7 of `docs/behaviour.md`), without drawing: the Service whose
//! Prometheus gives the past of the CPU and memory in the context that is open.
//!
//! The setting opens from the "⋯" menu, from the palette and from the word over the charts.
//! Opening it lists the Services once ([`Command::FindPrometheus`]); the user picks one that
//! looks like a Prometheus, or writes another. The choice is kept for the context, in
//! `preferences.toml` ([`Effect::SavePrometheus`]). Until then no Prometheus is asked. The
//! drawing is [`crate::ui::prometheus_setting`].

use kd_api::Command;
use kd_api::usage_history::{PrometheusSearch, PrometheusTarget};
use kd_api::view::TableId;

use crate::keys::{Effect, FocusTarget};
use crate::state::UiState;

/// What the user did in the open setting.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrometheusDraft {
    /// The text written, or the Service picked. `None`: nothing yet.
    pub text: Option<String>,
    /// "Use" was pressed on a text that is not a Service and its port.
    pub invalid: bool,
}

/// Opens the setting and lists the Services.
pub fn open(ui: &mut UiState) -> Vec<Effect> {
    ui.more_menu = false;
    ui.prometheus_setting = Some(PrometheusDraft::default());
    vec![Effect::Send {
        // Not a command of a list: it carries the generation of the Pods, as the
        // subscriptions do.
        table: TableId::Pods,
        command: Command::FindPrometheus,
    }]
}

/// Closes the setting: nothing changes.
pub fn close(ui: &mut UiState) -> Vec<Effect> {
    ui.prometheus_setting = None;
    vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
}

/// What the field holds: what the user wrote, else the Service in use, else the most likely
/// of those found.
pub fn text(ui: &UiState, search: Option<&PrometheusSearch>) -> String {
    let written = ui
        .prometheus_setting
        .as_ref()
        .and_then(|draft| draft.text.clone());
    written.unwrap_or_else(|| {
        let found = match search {
            Some(PrometheusSearch::Found { targets }) => targets.first(),
            _ => None,
        };
        ui.prometheus
            .as_ref()
            .or(found)
            .map(PrometheusTarget::to_string)
            .unwrap_or_default()
    })
}

/// The user writes in the field, or picks a Service.
pub fn write(ui: &mut UiState, text: String) {
    if let Some(draft) = ui.prometheus_setting.as_mut() {
        draft.text = Some(text);
        draft.invalid = false;
    }
}

/// "Use": the Service of the field, for the context. A text that is not one stays, and says
/// so.
pub fn save(ui: &mut UiState, search: Option<&PrometheusSearch>) -> Vec<Effect> {
    let text = text(ui, search);
    let Some(target) = PrometheusTarget::parse(&text) else {
        if let Some(draft) = ui.prometheus_setting.as_mut() {
            draft.invalid = true;
        }
        return Vec::new();
    };
    keep(ui, Some(target))
}

/// "Turn off": the charts are again those of metrics-server alone.
pub fn turn_off(ui: &mut UiState) -> Vec<Effect> {
    keep(ui, None)
}

fn keep(ui: &mut UiState, target: Option<PrometheusTarget>) -> Vec<Effect> {
    ui.prometheus.clone_from(&target);
    let mut effects = vec![Effect::SavePrometheus(target)];
    effects.extend(close(ui));
    effects
}

/// The Prometheus kept for `context` in the preferences.
pub fn saved(
    preferences: Option<&kd_shell::settings::PreferencesWriter>,
    context: &str,
) -> Option<PrometheusTarget> {
    preferences?.prometheus(context)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(text: &str) -> PrometheusTarget {
        PrometheusTarget::parse(text).expect("a Service and its port")
    }

    fn found(targets: &[&str]) -> PrometheusSearch {
        PrometheusSearch::Found {
            targets: targets.iter().map(|text| target(text)).collect(),
        }
    }

    #[test]
    fn the_most_likely_service_is_proposed_and_nothing_is_kept_before_use() {
        let mut ui = UiState::default();
        let effects = open(&mut ui);
        assert!(matches!(
            effects[..],
            [Effect::Send {
                command: Command::FindPrometheus,
                ..
            }]
        ));
        assert_eq!(text(&ui, None), "");
        assert_eq!(text(&ui, Some(&PrometheusSearch::Searching)), "");
        let search = found(&["monitoring/prometheus-operated:9090", "vm/vmsingle:8428"]);
        assert_eq!(
            text(&ui, Some(&search)),
            "monitoring/prometheus-operated:9090"
        );
        assert_eq!(ui.prometheus, None, "proposed, not used");

        close(&mut ui);
        assert_eq!((ui.prometheus, ui.prometheus_setting), (None, None));
    }

    #[test]
    fn what_the_user_writes_wins_and_is_kept_once_it_is_a_service() {
        let mut ui = UiState::default();
        open(&mut ui);
        let search = found(&["monitoring/prometheus-operated:9090"]);
        write(&mut ui, "http://prometheus.example.com".to_string());
        assert_eq!(save(&mut ui, Some(&search)), []);
        let draft = ui.prometheus_setting.clone().expect("still open");
        assert!(draft.invalid);
        assert_eq!(ui.prometheus, None);

        write(&mut ui, " vm/vmsingle:8428 ".to_string());
        assert!(!ui.prometheus_setting.as_ref().expect("open").invalid);
        let effects = save(&mut ui, Some(&search));
        let vm = target("vm/vmsingle:8428");
        assert_eq!(effects[0], Effect::SavePrometheus(Some(vm.clone())));
        assert_eq!(ui.prometheus, Some(vm));
        assert_eq!(ui.prometheus_setting, None);
    }

    #[test]
    fn the_one_in_use_shows_first_and_can_be_turned_off() {
        let mut ui = UiState {
            prometheus: Some(target("vm/vmsingle:8428")),
            ..UiState::default()
        };
        open(&mut ui);
        let search = found(&["monitoring/prometheus-operated:9090"]);
        assert_eq!(text(&ui, Some(&search)), "vm/vmsingle:8428");
        assert_eq!(turn_off(&mut ui)[0], Effect::SavePrometheus(None));
        assert_eq!((ui.prometheus, ui.prometheus_setting), (None, None));
    }
}
