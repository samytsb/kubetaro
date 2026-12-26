//! How full a volume is, in words (M19 to M23 of `docs/behaviour.md`): the amounts, the share and
//! in how long it is full. The list, the detail and the problems say it with these.

use kd_api::volume_usage::{Filled, Forecast, Unmeasured, VolumeLimit, VolumeMeter, VolumeUse};
use kd_catalog::Catalog;
use kd_catalog::volume_fill::keys;

/// From this many hours on, the time left is told in days (M22).
const IN_DAYS_HOURS: u32 = 48;

/// Under this much of the unit of the size, what is used is written in its own unit.
const SEEN: f64 = 0.05;

/// The units of an amount: the size of one, and its name.
type Units = [(u64, &'static str); 5];

const BYTES: Units = [
    (1 << 10, "Ki"),
    (1 << 20, "Mi"),
    (1 << 30, "Gi"),
    (1 << 40, "Ti"),
    (1 << 50, "Pi"),
];

const FILES: Units = [
    (1, ""),
    (1_000, "k"),
    (1_000_000, "M"),
    (1_000_000_000, "G"),
    (1_000_000_000_000, "T"),
];

/// The unit `value` is written in.
fn unit_of(limit: VolumeLimit, value: u64) -> (u64, &'static str) {
    let units = match limit {
        VolumeLimit::Bytes => &BYTES,
        VolumeLimit::Inodes => &FILES,
    };
    let fits = units.iter().rev().find(|(one, _)| value >= *one);
    fits.copied().unwrap_or(units[0])
}

/// `value` counted in `one`: a decimal under a hundred.
fn number(catalog: &Catalog, value: u64, one: u64) -> String {
    let value = value as f64 / one as f64;
    if value < 100.0 {
        catalog.percent_number(value)
    } else {
        catalog.count(value.round() as u64)
    }
}

/// An amount with its unit: "94,2 Gi", "848 k".
pub fn amount(catalog: &Catalog, limit: VolumeLimit, value: u64) -> String {
    let (one, unit) = unit_of(limit, value);
    let number = number(catalog, value, one);
    if unit.is_empty() {
        return number;
    }
    format!("{number}\u{a0}{unit}")
}

/// What is used, of what there is: "94,2 / 100 Gi", "1,2 / 1,3 M inodes".
pub fn amounts(catalog: &Catalog, limit: VolumeLimit, filled: &Filled) -> String {
    let (one, _) = unit_of(limit, filled.total);
    let used = if filled.used > 0 && (filled.used as f64) < one as f64 * SEEN {
        amount(catalog, limit, filled.used)
    } else {
        number(catalog, filled.used, one)
    };
    let text = format!(
        "{used}\u{a0}/\u{a0}{}",
        amount(catalog, limit, filled.total)
    );
    match limit {
        VolumeLimit::Bytes => text,
        VolumeLimit::Inodes => inodes(catalog, &text),
    }
}

/// "{amount} inodes", on one line.
fn inodes(catalog: &Catalog, amount: &str) -> String {
    catalog
        .text_with(keys::INODES_AMOUNT, &[("amount", amount)])
        .replace(' ', "\u{a0}")
}

/// The share used, in whole per cents: "94 %". Rounded, but never to the 90 % from which it is a
/// warning, nor to the 100 % of a volume that has room.
pub fn share(catalog: &Catalog, filled: &Filled) -> String {
    let permille = filled.permille();
    let percent = f64::from(permille) / 10.0;
    // Under one per cent, "0,3 %" says more than "0 %".
    let rounded = if permille < 10 {
        percent
    } else {
        percent.round()
    };
    let most = match (permille, filled.left()) {
        (..kd_api::volume_usage::NEARLY_FULL_PERMILLE, _) => 89.0,
        (_, 0) => 100.0,
        _ => 99.0,
    };
    catalog.percent(rounded.min(most))
}

/// "848 k sur 6,6 M (13 %)".
pub fn of(catalog: &Catalog, limit: VolumeLimit, filled: &Filled) -> String {
    catalog.text_with(
        keys::OF,
        &[
            ("used", &amount(catalog, limit, filled.used)),
            ("total", &amount(catalog, limit, filled.total)),
            ("share", &share(catalog, filled)),
        ],
    )
}

/// "94,2 Gi utilisés sur 100 Gi, reste 5,8 Gi", of the fuller of the bytes and the inodes.
pub fn used(catalog: &Catalog, meter: &VolumeMeter) -> String {
    let bytes = |value| amount(catalog, VolumeLimit::Bytes, value);
    let Some((limit, filled)) = meter.fullest() else {
        return catalog.text_with(keys::USED_ALONE, &[("used", &bytes(meter.used))]);
    };
    let used = amount(catalog, limit, filled.used);
    let used = match limit {
        VolumeLimit::Bytes => used,
        VolumeLimit::Inodes => inodes(catalog, &used),
    };
    catalog.text_with(
        keys::USED_OF,
        &[
            ("used", &used),
            ("total", &amount(catalog, limit, filled.total)),
            ("left", &amount(catalog, limit, filled.left())),
        ],
    )
}

/// "31 heures", "3 jours".
fn duration(catalog: &Catalog, hours: u32) -> String {
    let (key, count) = if hours < IN_DAYS_HOURS {
        // Less than half an hour is not "0 hours".
        (keys::HOURS, hours.max(1))
    } else {
        (keys::DAYS, hours.saturating_add(12) / 24)
    };
    catalog.text_count(key, u64::from(count), &[])
}

/// In how long it is full, in a sentence with its rule: "Plein dans 3 jours environ, au rythme des
/// dernières 24 h", or why there is no date.
pub fn when(catalog: &Catalog, forecast: &Forecast) -> String {
    let at = |key: &str, time| catalog.text_with(key, &[("time", &catalog.time(time))]);
    match forecast {
        Forecast::Full {
            limit: VolumeLimit::Bytes,
        } => catalog.text(keys::FULL),
        Forecast::Full {
            limit: VolumeLimit::Inodes,
        } => catalog.text(keys::FULL_INODES),
        Forecast::In {
            hours,
            limit,
            since,
        } => {
            let key = match limit {
                VolumeLimit::Bytes => keys::WHEN,
                VolumeLimit::Inodes => keys::WHEN_INODES,
            };
            let when = catalog.text_with(key, &[("duration", &duration(catalog, *hours))]);
            let pace = match since {
                Some(since) => at(keys::PACE_SINCE, *since),
                None => catalog.text(keys::PACE),
            };
            format!("{when}, {pace}")
        }
        Forecast::Uneven => catalog.text(keys::UNEVEN),
        Forecast::TooSoon { since: Some(since) } => at(keys::TOO_SOON_SINCE, *since),
        Forecast::TooSoon { since: None } => catalog.text(keys::TOO_SOON),
        Forecast::Later => catalog.text(keys::LATER),
        Forecast::Steady => catalog.text(keys::STEADY),
    }
}

/// In how long it is full, for a column: "≈ 3 jours", "–" without a date.
pub fn soon(catalog: &Catalog, volume: Option<&VolumeUse>) -> String {
    let forecast = volume
        .and_then(VolumeUse::meter)
        .and_then(|meter| meter.forecast);
    match forecast {
        Some(Forecast::Full { .. }) => catalog.text(keys::FULL_SHORT),
        Some(Forecast::In { hours, .. }) => {
            format!("≈ {}", duration(catalog, hours)).replace(' ', "\u{a0}")
        }
        _ => "–".to_string(),
    }
}

/// Why a volume has no number.
pub fn why(catalog: &Catalog, why: Unmeasured) -> String {
    catalog.text(match why {
        Unmeasured::Unbound => keys::NOT_BOUND,
        Unmeasured::Unmounted => keys::NOT_MOUNTED,
        Unmeasured::Block => keys::RAW_BLOCK,
        Unmeasured::Silent => keys::SILENT,
        Unmeasured::Unknown => keys::NOT_KNOWN,
    })
}

/// All that is known of a volume, for its tooltip and for who does not see its bar.
pub fn say(catalog: &Catalog, volume: &VolumeUse) -> String {
    let meter = match volume {
        VolumeUse::Measured(meter) => meter,
        VolumeUse::Unmeasured { why: reason } => return why(catalog, *reason),
    };
    let mut parts = vec![used(catalog, meter)];
    if let Some((_, filled)) = meter.fullest() {
        parts[0] = format!("{}, {}", share(catalog, &filled), parts[0]);
    }
    parts.extend(
        meter
            .forecast
            .as_ref()
            .map(|forecast| when(catalog, forecast)),
    );
    if meter.shared_disk {
        parts.push(catalog.text(keys::SHARED_DISK));
    }
    parts.join(". ")
}

#[cfg(test)]
mod tests {
    use kd_catalog::Locale;

    use super::*;

    const GI: u64 = 1 << 30;

    fn filled(used: u64, total: u64) -> Filled {
        Filled { used, total }
    }

    #[test]
    fn the_amounts_have_the_unit_of_the_size() {
        let french = Catalog::french_utc();
        let bytes = |used, total| {
            amounts(&french, VolumeLimit::Bytes, &filled(used, total)).replace('\u{a0}', " ")
        };
        assert_eq!(bytes(942 * GI / 10, 100 * GI), "94,2 / 100 Gi");
        assert_eq!(bytes(1_384 * GI / 10, 200 * GI), "138 / 200 Gi");
        assert_eq!(bytes(0, 8 * GI), "0 / 8 Gi");
        assert_eq!(bytes(3 << 20, 8 * GI), "3 Mi / 8 Gi", "never a zero");
        let files = amounts(&french, VolumeLimit::Inodes, &filled(1_192_000, 1_310_720));
        assert_eq!(files.replace('\u{a0}', " "), "1,2 / 1,3 M inodes");
        assert_eq!(amount(&french, VolumeLimit::Inodes, 12), "12");
    }

    #[test]
    fn a_share_is_rounded_but_says_neither_a_warning_nor_full_too_early() {
        let english = Catalog::english_utc();
        let share = |used, total| share(&english, &filled(used, total));
        assert_eq!(share(818, 1_000), "82%");
        assert_eq!(share(899, 1_000), "89%");
        assert_eq!(share(900, 1_000), "90%");
        assert_eq!(share(999, 1_000), "99%");
        assert_eq!(share(1_000, 1_000), "100%");
        assert_eq!(share(3, 1_000), "0.3%");
        assert_eq!(share(0, 1_000), "0%");
    }

    #[test]
    fn the_time_left_is_told_in_words_with_its_rule() {
        let french = Catalog::french_utc();
        let limit = VolumeLimit::Bytes;
        let within = |hours, since| {
            when(
                &french,
                &Forecast::In {
                    hours,
                    limit,
                    since,
                },
            )
            .replace('\u{a0}', " ")
        };
        assert_eq!(
            within(72, None),
            "Plein dans 3 jours environ, au rythme des dernières 24 h"
        );
        assert_eq!(
            within(31, Some(14 * 3_600_000)),
            "Plein dans 31 heures environ, au rythme observé depuis le nettoyage de 14:00"
        );
        assert!(within(0, None).starts_with("Plein dans 1 heure environ"));
        assert!(within(48, None).starts_with("Plein dans 2 jours environ"));
        // In every language, each case has a sentence of its own.
        let all = [
            Forecast::Full { limit },
            Forecast::Full {
                limit: VolumeLimit::Inodes,
            },
            Forecast::Uneven,
            Forecast::TooSoon { since: None },
            Forecast::TooSoon { since: Some(0) },
            Forecast::Later,
            Forecast::Steady,
        ];
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            let mut said: Vec<String> = all.iter().map(|one| when(&catalog, one)).collect();
            assert!(
                said.iter().all(|text| !text.contains(['{', '_'])),
                "{said:?}"
            );
            said.sort();
            said.dedup();
            assert_eq!(said.len(), all.len(), "{locale}");
        }
    }

    #[test]
    fn a_tooltip_has_the_numbers_the_time_and_the_disk_behind() {
        let french = Catalog::french_utc();
        let meter = VolumeMeter {
            used: 942 * GI / 10,
            size: Some(100 * GI),
            inodes: None,
            forecast: Some(Forecast::Steady),
            shared_disk: true,
        };
        let text = say(&french, &VolumeUse::Measured(meter)).replace('\u{a0}', " ");
        assert_eq!(
            text,
            "94 %, 94,2 Gi utilisés sur 100 Gi, reste 5,8 Gi. Il ne grandit pas. \
             Mesure le disque entier, partagé avec d'autres volumes"
        );
        // Without an end: neither a share nor a date.
        let endless = VolumeMeter {
            size: None,
            forecast: None,
            shared_disk: false,
            ..meter
        };
        let text = say(&french, &VolumeUse::Measured(endless));
        assert!(!text.contains('%'), "{text}");
        assert_eq!(soon(&french, Some(&VolumeUse::Measured(endless))), "–");
    }
}
