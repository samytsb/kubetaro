//! Sets of ports: what a rule opens, what a half leaves of it, and what both leave.

use kd_api::talk::{TalkPort, TalkProtocol};

/// The first and the last port.
const EVERY: (u16, u16) = (1, u16::MAX);

/// Ports of the three protocols: for each, ranges in order that do not touch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PortSet([Vec<(u16, u16)>; 3]);

fn at(protocol: TalkProtocol) -> usize {
    match protocol {
        TalkProtocol::Tcp => 0,
        TalkProtocol::Udp => 1,
        TalkProtocol::Sctp => 2,
    }
}

impl PortSet {
    /// No port.
    pub fn none() -> PortSet {
        PortSet::default()
    }

    /// Every port of every protocol.
    pub fn all() -> PortSet {
        PortSet([vec![EVERY], vec![EVERY], vec![EVERY]])
    }

    /// Every port of `protocol`.
    pub fn all_of(protocol: TalkProtocol) -> PortSet {
        PortSet::range(EVERY.0, EVERY.1, protocol)
    }

    /// The ports from `first` to `last`; none when they are the wrong way round.
    pub fn range(first: u16, last: u16, protocol: TalkProtocol) -> PortSet {
        let mut set = PortSet::none();
        let first = first.max(EVERY.0);
        if first <= last
            && let Some(ranges) = set.0.get_mut(at(protocol))
        {
            ranges.push((first, last));
        }
        set
    }

    /// One port.
    pub fn one(port: TalkPort) -> PortSet {
        PortSet::range(port.number, port.number, port.protocol)
    }

    /// Whether there is no port.
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Vec::is_empty)
    }

    /// Whether every port of `other` is in this set.
    pub fn holds(&self, other: &PortSet) -> bool {
        self.and(other) == *other
    }

    /// The ports of one set or the other.
    pub fn or(&self, other: &PortSet) -> PortSet {
        let mut both = self.clone();
        for (ranges, more) in both.0.iter_mut().zip(&other.0) {
            ranges.extend(more);
            ranges.sort_unstable();
            let mut merged: Vec<(u16, u16)> = Vec::with_capacity(ranges.len());
            for (first, last) in ranges.drain(..) {
                match merged.last_mut() {
                    Some(before) if first <= before.1.saturating_add(1) => {
                        before.1 = before.1.max(last);
                    }
                    _ => merged.push((first, last)),
                }
            }
            *ranges = merged;
        }
        both
    }

    /// The ports of both sets.
    pub fn and(&self, other: &PortSet) -> PortSet {
        let mut both = PortSet::none();
        for ((ranges, left), right) in both.0.iter_mut().zip(&self.0).zip(&other.0) {
            // Ranges in order that do not touch give ranges in order that do not touch.
            for (first, last) in left {
                for (start, end) in right {
                    let (from, to) = (*first.max(start), *last.min(end));
                    if from <= to {
                        ranges.push((from, to));
                    }
                }
            }
        }
        both
    }

    /// The ports of this set that are not in `other`.
    pub fn minus(&self, other: &PortSet) -> PortSet {
        let mut left = PortSet::none();
        for ((ranges, own), taken) in left.0.iter_mut().zip(&self.0).zip(&other.0) {
            for (first, last) in own {
                let mut from = u32::from(*first);
                for (start, end) in taken
                    .iter()
                    .filter(|(start, end)| start <= last && end >= first)
                {
                    if from < u32::from(*start) {
                        ranges.push((clamp(from), start - 1));
                    }
                    from = from.max(u32::from(*end) + 1);
                }
                if from <= u32::from(*last) {
                    ranges.push((clamp(from), *last));
                }
            }
        }
        left
    }

    /// The set in words: `5432/TCP`, `30000-32767/TCP`, `UDP` for all of a protocol; nothing
    /// for every port.
    pub fn texts(&self) -> Vec<String> {
        if *self == PortSet::all() {
            return Vec::new();
        }
        TalkProtocol::ALL
            .into_iter()
            .zip(&self.0)
            .flat_map(|(protocol, ranges)| {
                ranges
                    .iter()
                    .map(move |(first, last)| range_text(*first, *last, protocol))
            })
            .collect()
    }
}

/// `port` is never past the last one here.
fn clamp(port: u32) -> u16 {
    u16::try_from(port).unwrap_or(u16::MAX)
}

/// A range of ports in words.
pub fn range_text(first: u16, last: u16, protocol: TalkProtocol) -> String {
    let protocol = protocol.as_str();
    if (first, last) == EVERY {
        protocol.to_string()
    } else if first == last {
        format!("{first}/{protocol}")
    } else {
        format!("{first}-{last}/{protocol}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: TalkProtocol = TalkProtocol::Tcp;
    const UDP: TalkProtocol = TalkProtocol::Udp;

    fn tcp(ranges: &[(u16, u16)]) -> PortSet {
        ranges.iter().fold(PortSet::none(), |set, (first, last)| {
            set.or(&PortSet::range(*first, *last, TCP))
        })
    }

    #[test]
    fn ranges_that_touch_are_one() {
        assert_eq!(
            tcp(&[(80, 80), (443, 443), (81, 90), (85, 88)]),
            tcp(&[(80, 90), (443, 443)])
        );
        assert_eq!(tcp(&[(1, 100), (101, 65535)]), PortSet::all_of(TCP));
        assert_eq!(tcp(&[(65535, 65535), (1, 65535)]), PortSet::all_of(TCP));
    }

    #[test]
    fn what_two_sets_share() {
        let left = tcp(&[(80, 90), (443, 443)]);
        assert_eq!(left.and(&tcp(&[(85, 500)])), tcp(&[(85, 90), (443, 443)]));
        assert!(left.and(&tcp(&[(8080, 8080)])).is_empty());
        assert!(left.and(&PortSet::all_of(UDP)).is_empty());
        assert_eq!(left.and(&PortSet::all()), left);
    }

    #[test]
    fn what_is_taken_out_of_a_set() {
        let left = tcp(&[(80, 90), (443, 443)]);
        assert_eq!(
            left.minus(&tcp(&[(82, 85)])),
            tcp(&[(80, 81), (86, 90), (443, 443)])
        );
        assert_eq!(left.minus(&tcp(&[(1, 80), (90, 500)])), tcp(&[(81, 89)]));
        assert_eq!(left.minus(&PortSet::all_of(UDP)), left);
        assert!(left.minus(&PortSet::all()).is_empty());
        let but_last = PortSet::all_of(TCP).minus(&tcp(&[(65535, 65535)]));
        assert_eq!(but_last, tcp(&[(1, 65534)]));
        assert_eq!(but_last.minus(&tcp(&[(1, 1)])), tcp(&[(2, 65534)]));
        assert_eq!(
            left.minus(&tcp(&[(81, 81), (83, 83)])),
            tcp(&[(80, 80), (82, 82), (84, 90), (443, 443)])
        );
    }

    #[test]
    fn a_set_holds_another() {
        assert!(PortSet::all().holds(&tcp(&[(80, 90)])));
        assert!(tcp(&[(1, 65535)]).holds(&PortSet::all_of(TCP)));
        assert!(!PortSet::all_of(TCP).holds(&PortSet::all()));
        assert!(!tcp(&[(80, 90)]).holds(&tcp(&[(90, 91)])));
    }

    #[test]
    fn a_range_the_wrong_way_round_is_empty() {
        assert!(PortSet::range(90, 80, TCP).is_empty());
        assert!(PortSet::range(0, 0, TCP).is_empty());
    }

    #[test]
    fn the_words_of_a_set() {
        assert_eq!(PortSet::all().texts(), Vec::<String>::new());
        let some = tcp(&[(80, 80), (30000, 32767)]).or(&PortSet::all_of(UDP));
        assert_eq!(some.texts(), ["80/TCP", "30000-32767/TCP", "UDP"]);
    }
}
