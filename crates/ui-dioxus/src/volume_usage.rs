//! How full the volumes of the claims are (M19 to M25 of `docs/behaviour.md`), without drawing:
//! when the host is asked, for which claims, and what it answered. The numbers of the list are in
//! its rows ([`kd_api::resources::GenericRow::volume`]).
//!
//! The host is asked while the list of the claims or the Overview of one shows ([`wanted`]), and
//! only once the user picked the Prometheus of the context ([`UiState::prometheus`]). It is told
//! when they are gone.

use kd_api::detail::DetailTab;
use kd_api::resources::ResourceId;
use kd_api::usage_history::{PrometheusTarget, UsageHistory, VolumePoint};
use kd_api::volume_usage::{ClaimVolume, VolumeUse, VolumesState};
use kd_api::{Command, Event, Kind, ObjectKey};

use crate::state::{Screen, UiState};

/// The kind of the claims.
pub fn claims() -> ResourceId {
    ResourceId::of("", "persistentvolumeclaims")
}

/// What the screen shows of the claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The Prometheus of the context.
    pub prometheus: PrometheusTarget,
    /// The namespaces of the claims; empty: every one.
    pub namespaces: Vec<String>,
    /// The claim open in the detail.
    pub claim: Option<ObjectKey>,
}

/// What the claims on screen need now. `None`: none shows, or there is no Prometheus.
pub fn wanted(ui: &UiState) -> Option<Asked> {
    let prometheus = ui.prometheus.clone()?;
    let claim = ui
        .detail
        .as_ref()
        .filter(|detail| detail.tab == DetailTab::Overview && detail.due.is_none())
        .map(|detail| &detail.key)
        .filter(|key| key.kind == Kind::Resource(claims()));
    let own = claim.and_then(|key| key.namespace.clone());
    let namespaces = if ui.screen == Screen::Kind(claims()) {
        let mut picked: Vec<String> = ui.namespace.iter().map(str::to_string).collect();
        // A claim opened from elsewhere can be out of the namespaces of the list.
        if let Some(own) = own.filter(|own| !picked.is_empty() && !picked.contains(own)) {
            picked.push(own);
        }
        picked
    } else {
        vec![own?]
    };
    Some(Asked {
        prometheus,
        namespaces,
        claim: claim.cloned(),
    })
}

/// The command to send when the host was last asked for `sent` (with the context generation of
/// the time) and `wanted` shows: nothing while it is the same.
pub fn due(
    sent: Option<&(u64, Asked)>,
    context_gen: u64,
    wanted: Option<&Asked>,
) -> Option<Command> {
    // The host of another context was never asked.
    let sent = sent
        .filter(|(generation, _)| *generation == context_gen)
        .map(|(_, asked)| asked);
    match (sent, wanted) {
        (sent, Some(wanted)) if sent != Some(wanted) => Some(Command::ShowVolumes {
            prometheus: wanted.prometheus.clone(),
            namespaces: wanted.namespaces.clone(),
            claim: wanted.claim.clone(),
        }),
        (Some(_), None) => Some(Command::HideVolumes),
        _ => None,
    }
}

/// The command that names the Prometheus `picked` for the volumes nearly full, which are problems
/// (I3), when the host was last told `sent` (with the context generation of the time). Whatever
/// shows: they are looked for from the start of the session.
pub fn watch_due(
    sent: Option<&(u64, Option<PrometheusTarget>)>,
    context_gen: u64,
    picked: Option<&PrometheusTarget>,
) -> Option<Command> {
    // The host of another context was never told.
    let told = sent
        .filter(|(generation, _)| *generation == context_gen)
        .and_then(|(_, target)| target.as_ref());
    (told != picked).then(|| Command::WatchVolumes {
        prometheus: picked.cloned(),
    })
}

/// What the host said last.
#[derive(Debug, Clone, PartialEq)]
pub struct VolumesData {
    /// Where the read stands.
    pub state: VolumesState,
    /// The claim open in the detail, and what is known of its volume.
    pub claim: Option<ClaimVolume>,
}

impl VolumesData {
    /// What is known of the volume of `key`, `None` before the first answer.
    pub fn volume_of(&self, key: &ObjectKey) -> Option<VolumeUse> {
        let claim = self.claim.as_ref().filter(|claim| claim.key == *key)?;
        claim.volume
    }
}

/// Keeps what `event` says ([`Event::VolumesUpdated`]).
pub fn apply(data: &mut Option<VolumesData>, event: Event) {
    if let Event::VolumesUpdated { state, claim } = event {
        *data = Some(VolumesData {
            state,
            claim: claim.map(|claim| *claim),
        });
    }
}

/// The points of the curve of a volume, the oldest first: what Prometheus kept, then what is
/// used now (`present`), so that the curve ends on the number written over it. Prometheus answers
/// up to its last whole step, which can be an hour old over a week.
pub fn curve_points(
    history: Option<&UsageHistory>,
    present: Option<VolumePoint>,
) -> Vec<VolumePoint> {
    let mut points = history.map_or_else(Vec::new, |history| history.volume.clone());
    // A number alone is no curve.
    if let Some(last) = points.last().map(|last| last.at) {
        points.extend(present.filter(|present| present.at > last));
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{DetailUi, Region};

    #[test]
    fn the_curve_of_a_volume_ends_on_the_number_told() {
        let at = |at, used| VolumePoint { at, used };
        let history = |points: &[VolumePoint]| UsageHistory {
            volume: points.to_vec(),
            ..UsageHistory::default()
        };
        let kept = history(&[at(10, 1), at(20, 2)]);
        let ends = |present| curve_points(Some(&kept), Some(present)).last().copied();
        assert_eq!(ends(at(25, 3)), Some(at(25, 3)));
        assert_eq!(ends(at(20, 3)), Some(at(20, 2)), "older than the curve");
        assert!(curve_points(Some(&history(&[])), Some(at(25, 3))).is_empty());
        assert!(curve_points(None, Some(at(25, 3))).is_empty());
    }

    fn prometheus() -> PrometheusTarget {
        PrometheusTarget::parse("monitoring/prometheus-operated:9090").expect("a Service")
    }

    fn list() -> UiState {
        let mut ui = UiState {
            prometheus: Some(prometheus()),
            ..UiState::default()
        };
        ui.show_screen(Screen::Kind(claims()));
        ui
    }

    fn open(ui: &mut UiState, kind: Kind, tab: DetailTab) {
        let key = ObjectKey::namespaced(kind, "shop", "data");
        ui.detail = Some(DetailUi::new(key, tab, Region::Table));
    }

    fn asked(ui: &UiState) -> Option<(Vec<String>, bool)> {
        wanted(ui).map(|asked| (asked.namespaces, asked.claim.is_some()))
    }

    #[test]
    fn the_claims_are_asked_for_while_they_show_and_with_a_prometheus_only() {
        let claim = Kind::Resource(claims());
        let shop = || vec!["shop".to_string()];
        assert_eq!(asked(&list()), Some((Vec::new(), false)));
        let none = UiState {
            prometheus: None,
            ..list()
        };
        assert_eq!(asked(&none), None);

        let mut ui = list();
        open(&mut ui, claim, DetailTab::Overview);
        assert_eq!(asked(&ui), Some((Vec::new(), true)), "the list answers");
        ui.namespace.insert("web");
        let both = vec!["web".to_string(), "shop".to_string()];
        assert_eq!(asked(&ui), Some((both, true)));

        // Over the Pods: its own namespace, on its Overview, and for a claim only.
        ui.show_screen(Screen::Pods);
        open(&mut ui, claim, DetailTab::Overview);
        assert_eq!(asked(&ui), Some((shop(), true)));
        open(&mut ui, claim, DetailTab::Yaml);
        assert_eq!(asked(&ui), None);
        open(&mut ui, Kind::Pod, DetailTab::Overview);
        assert_eq!(asked(&ui), None);
    }

    #[test]
    fn the_prometheus_to_watch_is_named_once_and_when_it_changes() {
        let one = prometheus();
        let named = |prometheus| Some(Command::WatchVolumes { prometheus });
        assert_eq!(watch_due(None, 1, None), None, "nothing to say");
        assert_eq!(watch_due(None, 1, Some(&one)), named(Some(one.clone())));
        let sent = (1, Some(one.clone()));
        assert_eq!(watch_due(Some(&sent), 1, Some(&one)), None);
        assert_eq!(watch_due(Some(&sent), 1, None), named(None));
        assert_eq!(watch_due(Some(&sent), 2, None), None, "another host");
        assert_eq!(
            watch_due(Some(&sent), 2, Some(&one)),
            named(Some(one.clone()))
        );
    }

    #[test]
    fn the_host_is_told_once_and_again_after_a_switch() {
        let shown = wanted(&list()).expect("the list");
        let show = due(None, 1, Some(&shown));
        assert!(matches!(show, Some(Command::ShowVolumes { .. })));
        let sent = (1, shown.clone());
        assert_eq!(due(Some(&sent), 1, Some(&shown)), None);
        assert_eq!(due(Some(&sent), 1, None), Some(Command::HideVolumes));
        assert_eq!(due(Some(&sent), 2, None), None, "another host");
        assert_eq!(due(Some(&sent), 2, Some(&shown)), show);
        assert_eq!(due(None, 1, None), None);
    }
}
