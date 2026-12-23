//! Traffic messages in RDS (TMC, ISO 14819-1 "Alert-C", group 8A): what happens on the roads a station covers. A
//! message is a code of an event (ISO 14819-2 has some 1500) and a code of a place. The places' names are in each
//! country's own table, which is licensed, and a paid service encrypts their codes; so a place only tells one event
//! from another here, and what comes out is how many jams, closed roads or roadworks there are.
//!
//! The standard has a message counted when it came twice, and it is sent two or three times in a row.

use serde::Serialize;

/// Events of one kind the station tells of now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Traffic {
    /// "jam", "incident" (accidents, broken-down vehicles), "closed", "lanes", "roadworks", "hazard", "surface" (ice,
    /// oil...), "weather", "event", "transport" (public), "vehicle" (dangerous or very large), "signals" (out of order)
    /// or "other"
    pub kind: &'static str,
    pub count: u32,
}

/// The kind of an event by its code. The list goes by hundreds, but for the first one, which was filled up later, and
/// the last. None for forecasts of traffic and for what a service says of itself.
fn kind(event: u16) -> Option<&'static str> {
    Some(match event {
        11 | 12 | 2028 => "incident",
        16 | 41 | 42 | 51 | 2029 => "lanes",
        20..=28 => "closed",
        52 | 53 => "roadworks",
        61..=64 | 1712 | 2030 => "hazard",
        1 | 2 | 70..=76 | 91 | 101..=199 | 1584 => "jam",
        200..=399 => "incident",
        400..=499 => "closed",
        500..=699 => "lanes",
        700..=899 => "roadworks",
        900..=999 => "hazard",
        1000..=1099 => "surface",
        1100..=1448 | 2032 => "weather",
        1449..=1599 | 2033 => "event",
        1600..=1699 | 1720 | 1721 | 1780..=1790 | 2021 | 2022 | 2034 | 2035 => "transport",
        1700..=1779 => "vehicle",
        1800..=1850 => "signals",
        1851..=1882 | 1971..=2013 | 2042..=2046 => "other",
        _ => return None,
    })
}

/// Events that say another one is over: cancelled, cleared, reopened, back to normal.
const OVER: [u16; 115] = [
    36, 37, 40, 88, 89, 124, 126, 127, 128, 141, 333, 334, 395, 396, 399, 466, 467, 468, 624, 625, 630, 631, 632, 633,
    634, 635, 636, 657, 658, 659, 660, 662, 663, 672, 673, 680, 800, 801, 854, 898, 970, 971, 1024, 1025, 1065, 1069,
    1070, 1071, 1072, 1082, 1126, 1127, 1138, 1139, 1140, 1141, 1180, 1213, 1214, 1215, 1216, 1217, 1218, 1219, 1256,
    1313, 1314, 1339, 1345, 1346, 1358, 1492, 1493, 1496, 1584, 1585, 1587, 1588, 1591, 1619, 1620, 1648, 1660, 1690,
    1691, 1702, 1703, 1711, 1712, 1762, 1763, 1769, 1770, 1771, 1833, 1834, 1835, 1836, 1837, 1839, 1842, 1852, 1857,
    1862, 1873, 1874, 1882, 1985, 2028, 2029, 2030, 2032, 2033, 2034, 2035,
];

/// Messages kept, in case one never ends.
const MOST: usize = 500;

/// The messages of one station.
#[derive(Clone, Debug, Default)]
pub struct Reader {
    /// Place, direction and kind of what goes on.
    now: Vec<(u16, bool, &'static str)>,
}

impl Reader {
    /// The 8A groups of one piece of the signal, blocks B, C and D. Pieces may overlap, so what came twice is looked
    /// for only within one.
    pub fn add(&mut self, groups: &[(u16, u16, u16)]) {
        let mut before: Vec<(u16, u16, u16)> = Vec::new();
        for &(b, c, d) in groups {
            // tuning information; the keys of an encrypted service; the later groups of a longer message
            if b & 0x10 != 0 || b & 0x1F == 0 || (b & 8 == 0 && c >> 15 == 0) || d == 0 {
                continue;
            }
            let g = (b & 0x1F, c, d);
            if !before.contains(&g) {
                before.push(g);
                continue;
            }
            let (event, back) = (c & 0x7FF, c >> 14 & 1 == 1);
            let Some(what) = kind(event) else { continue };
            if OVER.contains(&event) {
                let same = |k: &str| k == what || matches!((k, what), ("closed", "lanes") | ("lanes", "closed"));
                self.now.retain(|&(at, dir, k)| (at, dir) != (d, back) || !same(k));
            } else if !self.now.contains(&(d, back, what)) {
                self.now.push((d, back, what));
                if self.now.len() > MOST {
                    self.now.remove(0);
                }
            }
        }
    }

    /// The most common kind first.
    pub fn traffic(&self) -> Vec<Traffic> {
        let mut out: Vec<Traffic> = Vec::new();
        for (_, _, kind) in &self.now {
            match out.iter_mut().find(|t| t.kind == *kind) {
                Some(t) => t.count += 1,
                None => out.push(Traffic { kind, count: 1 }),
            }
        }
        out.sort_by_key(|t| std::cmp::Reverse(t.count));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_over_was_of_a_kind() {
        assert!(OVER.is_sorted() && OVER.iter().all(|&e| kind(e).is_some() || e < 100));
    }

    #[test]
    fn events_come_twice_and_end() {
        // single-group messages: no diversion, an extent of 2
        let one = |event: u16, back: bool, at: u16| (8 << 12 | 8, (back as u16) << 14 | 2 << 11 | event, at);
        let mut r = Reader::default();
        let counts = |r: &Reader| r.traffic().iter().map(|t| (t.kind, t.count)).collect::<Vec<_>>();
        r.add(&[one(701, false, 1000), one(101, false, 1001)]);
        // heard once each, and once more in the next piece, which may be the same signal
        r.add(&[one(701, false, 1000)]);
        assert_eq!(counts(&r), []);
        let twice = |g: (u16, u16, u16)| [g, g];
        r.add(&[twice(one(701, false, 1000)), twice(one(701, true, 1000)), twice(one(401, false, 1002)), twice(one(701, false, 1000))].concat());
        assert_eq!(counts(&r), [("roadworks", 2), ("closed", 1)]);
        // the first group of a longer message; its second, tuning information and a service's keys say nothing
        let first = (8 << 12 | 3, 1 << 15 | 201, 1003);
        r.add(&[twice(first), twice((8 << 12 | 3, 1 << 14 | 77, 1003)), twice((8 << 12 | 0x14, 201, 1004)), twice((8 << 12, 1 << 15 | 201, 1005))].concat());
        assert_eq!(counts(&r), [("roadworks", 2), ("closed", 1), ("incident", 1)]);
        // no message at all, and a forecast
        r.add(&[twice(one(2047, false, 1006)), twice(one(80, false, 1007))].concat());
        assert_eq!(r.traffic().len(), 3);
        // roadworks cleared one way, the road open again
        r.add(&[twice(one(800, true, 1000)), twice(one(467, false, 1002)), twice(one(800, false, 1003))].concat());
        assert_eq!(counts(&r), [("roadworks", 1), ("incident", 1)]);
    }
}
