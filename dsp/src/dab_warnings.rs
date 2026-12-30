//! Warnings to the public on DAB, as an ensemble signals them beside its stations. The Emergency Warning System (EWS,
//! ETSI TS 104 089, in FIG 0/15) says which sub-channel or which other ensemble reads one, how urgent it is and where it
//! applies, and that an ensemble takes part when there is none. Before it there were alarm announcements (FIG 0/19 and
//! 0/26 of EN 300 401), which say only who reads it. What the warning is about comes as sound and in the station's text.

use std::collections::BTreeMap;

use serde::Serialize;

/// FIBs come 12 in 96 ms, and a warning at least once a second.
const FORGETS_FIBS: u32 = 5 * 125;
/// The FIGs of one warning come one after another, so what is missing after this long was lost.
const SETTLES_FIBS: u32 = 2 * 125;
/// The announcement cluster of alarms.
const ALARMS: u8 = 0xFF;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Warning {
    /// The sub-channel it is read on, None when another ensemble reads it.
    pub subchannel: Option<u8>,
    /// That ensemble's identifier, hex.
    pub ensemble: Option<String>,
    /// "start", "update", "repeat", "critical" or "test"; None for an alarm announcement, and when its beginning was
    /// missed: later on an ensemble says only that it goes on.
    pub stage: Option<&'static str>,
    /// 1 wakes sleeping receivers, 2 doesn't.
    pub level: Option<u8>,
    /// Ties the warnings of one incident together.
    pub incident: Option<u8>,
    /// Where it applies: south, west, north and east in degrees. Empty when it is for everybody who hears the ensemble.
    pub areas: Vec<[f64; 4]>,
    /// All of the areas came, so a place outside of them is not meant.
    pub complete: bool,
}

/// Who reads it: a sub-channel here, or another ensemble.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum By {
    Here(u8),
    Other(u16),
}

#[derive(Default)]
struct Open {
    status: Option<u8>,
    /// Areas by how many FIGs of the set were still to come, and how many there are in all.
    parts: BTreeMap<u8, Vec<[f64; 4]>>,
    of: Option<u8>,
    first: u32,
    last: u32,
}

impl Open {
    fn complete(&self) -> bool {
        self.of.is_some_and(|n| (0..n).all(|k| self.parts.contains_key(&k)))
    }
}

#[derive(Default)]
pub(crate) struct Warnings {
    fibs: u32,
    /// The ensemble takes part in the EWS.
    pub(crate) ews: bool,
    /// It may interrupt every station with an alarm announcement, and says so the way receivers obey.
    alarms: bool,
    organised: bool,
    open: BTreeMap<By, Open>,
    announced: BTreeMap<By, u32>,
}

impl Warnings {
    /// Counts FIBs, good or bad, for the time.
    pub(crate) fn pass(&mut self, fibs: u32) {
        self.fibs += fibs;
        let now = self.fibs;
        self.open.retain(|_, o| now - o.last <= FORGETS_FIBS);
        self.announced.retain(|_, last| now - *last <= FORGETS_FIBS);
    }

    /// A FIG 0's field: its header byte and what follows it.
    pub(crate) fn fig(&mut self, header: u8, b: &[u8]) {
        let (current, other) = (header >> 7 & 1 == 0, header >> 6 & 1 == 1);
        match header & 0x1F {
            0 if b.len() >= 3 => self.alarms = b[2] >> 5 & 1 == 1,
            7 => self.organised = true,
            15 => self.ews(current, other, b),
            // cluster, types of announcement, new flag and sub-channel
            19 => b.chunks_exact(4).filter(|c| c[0] == ALARMS).for_each(|c| self.announce(By::Here(c[3] & 0x3F), c[2] & 1 == 1)),
            // cluster, types, new flag and component, and for an alarm the ensemble
            26 => b.chunks_exact(6).filter(|c| c[0] == ALARMS).for_each(|c| self.announce(By::Other(u16::from_be_bytes([c[4], c[5]])), c[2] & 1 == 1)),
            _ => {}
        }
    }

    fn announce(&mut self, by: By, on: bool) {
        if on {
            self.announced.insert(by, self.fibs);
        } else {
            self.announced.remove(&by);
        }
    }

    fn ews(&mut self, current: bool, other: bool, b: &[u8]) {
        self.ews = true;
        let (by, rest) = match b {
            // nothing to warn of
            [] => return,
            [a, c, rest @ ..] if other => (By::Other(u16::from_be_bytes([*a, *c])), rest),
            [id, rest @ ..] if !other => {
                let by = By::Here(id & 0x3F);
                match id >> 6 {
                    // about to begin: for the other ensembles
                    0 => return,
                    3 => {
                        self.open.remove(&by);
                        return;
                    }
                    1 => (by, rest),
                    _ => (by, &[][..]),
                }
            }
            _ => return,
        };
        let now = self.fibs;
        let o = self.open.entry(by).or_insert_with(|| Open { first: now, ..Default::default() });
        o.last = now;
        let [status, codes @ ..] = rest else { return };
        // without the flag for the last one of all warnings
        if o.status != Some(status & 0x7F) {
            *o = Open { status: Some(status & 0x7F), first: now, last: now, ..Default::default() };
        }
        let left = codes.first().map_or(0, |c| c >> 6);
        if current {
            o.of = Some(left + 1);
        }
        if let Some(areas) = areas(codes) {
            o.parts.insert(left, areas);
        }
    }

    /// Every warning heard, whole or not: for a capture, which has nothing more to come.
    pub(crate) fn list(&self) -> Vec<Warning> {
        self.those(|_| true)
    }

    /// Leaves out what is still coming in: for a stream, which would say too early whom a warning is for.
    pub(crate) fn settled(&self) -> Vec<Warning> {
        self.those(|o| o.complete() || self.fibs - o.first > SETTLES_FIBS)
    }

    fn those(&self, wanted: impl Fn(&Open) -> bool) -> Vec<Warning> {
        let who = |by: By| match by {
            By::Here(sub) => Warning { subchannel: Some(sub), ..Default::default() },
            By::Other(eid) => Warning { ensemble: Some(format!("{eid:04X}")), ..Default::default() },
        };
        let mut all: Vec<Warning> = self
            .open
            .iter()
            .filter(|(_, o)| wanted(o))
            .map(|(&by, o)| Warning {
                stage: o.status.map(|s| ["start", "update", "repeat", "critical", "start", "update", "repeat", "test"][(s >> 4 & 7) as usize]),
                level: o.status.map(|s| s >> 4 & 7).filter(|s| *s < 7).map(|s| 1 + s / 4),
                incident: o.status.filter(|s| s >> 4 & 7 < 7).map(|s| s & 0xF),
                areas: o.parts.values().flatten().copied().collect(),
                complete: o.complete(),
                ..who(by)
            })
            .collect();
        // receivers are to pass over alarms of an ensemble that doesn't say it has them
        if self.alarms && self.organised {
            all.extend(self.announced.keys().filter(|by| !self.open.contains_key(by)).map(|&by| who(by)));
        }
        all
    }
}

/// The areas of a set of location codes (annexes E and F); None when they make no sense.
fn areas(mut b: &[u8]) -> Option<Vec<[f64; 4]>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let (zone, form) = (b[0] & 0x3F, *b.get(1)?);
        let (coded, more) = (form >> 7 == 1, (form >> 4 & 7) as usize);
        let bytes = more.div_ceil(2);
        if more + coded as usize > 5 || b.len() < 2 + bytes + 2 * coded as usize {
            return None;
        }
        let others = b[2..2 + bytes].iter().flat_map(|x| [x >> 4, x & 0xF]).take(more);
        let mut at = Area::of(zone, form & 0xF)?;
        for d in others {
            at = at.part(d);
        }
        if coded {
            let flags = u16::from_be_bytes([b[2 + bytes], b[3 + bytes]]);
            out.extend((0..16u8).filter(|i| flags >> i & 1 == 1).map(|i| at.part(i).degrees()));
        } else {
            out.push(at.degrees());
        }
        b = &b[2 + bytes + 2 * coded as usize..];
    }
    Some(out)
}

/// A rectangle by its north-west corner, degrees south of the north pole and east of Greenwich, and its size.
#[derive(Clone, Copy)]
struct Area {
    south: f64,
    east: f64,
    high: f64,
    wide: f64,
}

impl Area {
    /// A zone's part by its first digit. The caps around the poles are cut in their own way.
    fn of(zone: u8, digit: u8) -> Option<Area> {
        let cap = |edge: f64, pole: f64| match digit {
            0 => Area { south: edge.min(pole), east: 0.0, high: 18.0, wide: 360.0 },
            1..=10 => Area { south: edge, east: 36.0 * (digit - 1) as f64, high: 9.0, wide: 36.0 },
            _ => Area { south: pole, east: 72.0 * (digit - 11) as f64, high: 9.0, wide: 72.0 },
        };
        match zone {
            0 => Some(cap(9.0, 0.0)),
            1..=40 => {
                let (row, column) = ((zone - 1) / 10, (zone - 1) % 10);
                Some(Area { south: 18.0 + 36.0 * row as f64, east: 36.0 * column as f64, high: 36.0, wide: 36.0 }.part(digit))
            }
            41 => Some(cap(162.0, 171.0)),
            _ => None,
        }
    }

    /// One of its 16 parts, counted eastwards and then southwards.
    fn part(self, digit: u8) -> Area {
        let (high, wide) = (self.high / 4.0, self.wide / 4.0);
        Area { south: self.south + high * (digit >> 2) as f64, east: self.east + wide * (digit & 3) as f64, high, wide }
    }

    /// South, west, north, east.
    fn degrees(self) -> [f64; 4] {
        let west = if self.east >= 180.0 && self.wide < 360.0 { self.east - 360.0 } else { self.east };
        [90.0 - self.south - self.high, west, 90.0 - self.south, west + self.wide]
    }
}

/// A FIG 0/15 to make: `id` as it goes on the air (phase and sub-channel, or the other ensemble), `rest` its status and
/// location codes.
pub(crate) fn fig15(current: bool, other: bool, id: &[u8], rest: &[u8]) -> Vec<u8> {
    let mut f = vec![(1 + id.len() + rest.len()) as u8, (!current as u8) << 7 | (other as u8) << 6 | 15];
    f.extend_from_slice(id);
    f.extend_from_slice(rest);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: &[f64; 4], b: [f64; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    fn put(w: &mut Warnings, f: &[u8]) {
        assert_eq!(f[0] as usize, f.len() - 1);
        w.fig(f[1], &f[2..]);
    }

    #[test]
    fn areas_as_in_the_standards_examples() {
        // annex C: Cardiff in four codes, 17 areas of about 4 km by 2.5 km within Z10:B62
        let codes = [
            [0x0A, 0xBB, 0x62, 0x40, 0xCC, 0x00].as_slice(),
            &[0x0A, 0xBB, 0x62, 0x50, 0xF7, 0x30],
            &[0x0A, 0x4B, 0x62, 0x83],
            &[0x0A, 0xBB, 0x62, 0x90, 0x00, 0x07],
        ]
        .concat();
        let a = areas(&codes).unwrap();
        assert_eq!((codes.len(), a.len()), (22, 4 + 9 + 1 + 3));
        // Z10:B6 is said to go from (49.5, -4.5) to (51.75, -2.25), and its part 2 is in the top row, third of four
        let (south, west) = (51.75 - 2.25 / 4.0, -4.5 + 2.25 / 2.0);
        assert!(a.iter().all(|r| r[0] >= south - 1e-9 && r[2] <= 51.75 + 1e-9 && r[1] >= west - 1e-9 && r[3] <= west + 2.25 / 4.0 + 1e-9), "{a:?}");
        assert!(a.iter().any(|r| r[0] < 51.4816 && r[2] > 51.4816 && r[1] < -3.1791 && r[3] > -3.1791), "{a:?}");
        // whole parts of zones: 10 is north-west of Greenwich, 11 south of it, 40 the last one before the pole
        assert!(near(&areas(&[0x0A, 0x0B]).unwrap()[0], [45.0, -9.0, 54.0, 0.0]));
        assert!(near(&areas(&[0x0B, 0x00]).unwrap()[0], [27.0, 0.0, 36.0, 9.0]));
        assert!(near(&areas(&[0x28, 0x0F]).unwrap()[0], [-72.0, -9.0, -63.0, 0.0]));
        // Svalbard's museum, Z0:152FF1 in annex A, is within its first five digits
        let r = areas(&[0x00, 0x41, 0x52, 0xFF]).unwrap()[0];
        assert!(r[0] < 78.23 && r[2] > 78.2 && r[1] < 15.7 && r[3] > 15.6, "{r:?}");
        assert!(near(&areas(&[0x29, 0x00]).unwrap()[0], [-90.0, 0.0, -72.0, 360.0]));
        assert!(near(&areas(&[0x29, 0x0B]).unwrap()[0], [-90.0, 0.0, -81.0, 72.0]));
        // cut short, a digit too many, no such zone
        for bad in [&[0x0A][..], &[0x0A, 0x4B, 0x62], &[0x0A, 0xDB, 0x62, 0x40, 0x10, 0, 1], &[0x2A, 0x0B]] {
            assert_eq!(areas(bad), None, "{bad:02X?}");
        }
    }

    #[test]
    fn a_warning_from_its_beginning_to_its_end() {
        let mut w = Warnings::default();
        put(&mut w, &fig15(false, false, &[], &[]));
        assert!(w.ews && w.list().is_empty());
        // on sub-channel 3 in five seconds, which is for others to know
        put(&mut w, &fig15(true, false, &[0x03, 0x3F], &[0x80]));
        assert!(w.list().is_empty());
        // its area takes two FIGs
        put(&mut w, &fig15(true, false, &[0x43], &[0x05, 0x40 | 0x0A, 0x0B]));
        assert_eq!((w.list()[0].areas.len(), w.list()[0].complete, w.settled().len()), (1, false, 0));
        put(&mut w, &fig15(false, false, &[0x43], &[0x85, 0x0A, 0x0A]));
        let [on] = &w.settled()[..] else { panic!("{:?}", w.list()) };
        assert_eq!((on.subchannel, on.stage, on.level, on.incident, on.areas.len(), on.complete), (Some(3), Some("start"), Some(1), Some(5), 2, true));
        // it goes on, and what it said at first still holds
        w.pass(400);
        put(&mut w, &fig15(false, false, &[0x83], &[]));
        w.pass(400);
        assert_eq!(w.list()[0].stage, Some("start"));
        put(&mut w, &fig15(false, false, &[0xC3], &[]));
        assert!(w.list().is_empty());
        // one that nobody ends is forgotten
        put(&mut w, &fig15(false, false, &[0x83], &[]));
        assert_eq!((w.list()[0].stage, w.list()[0].complete, w.settled().len()), (None, false, 0));
        // its beginning isn't coming any more
        w.pass(SETTLES_FIBS + 1);
        put(&mut w, &fig15(false, false, &[0x83], &[]));
        assert_eq!(w.settled().len(), 1);
        w.pass(FORGETS_FIBS + 1);
        assert!(w.list().is_empty() && w.ews);
    }

    #[test]
    fn another_ensembles_warning_and_a_test() {
        let mut w = Warnings::default();
        put(&mut w, &fig15(true, true, &[0x10, 0xC5], &[0x30 | 2]));
        put(&mut w, &fig15(true, false, &[0x44], &[0x80 | 0x70]));
        let l = w.list();
        assert_eq!((l[0].subchannel, l[0].stage, l[0].level), (Some(4), Some("test"), None));
        assert_eq!((l[1].ensemble.as_deref(), l[1].stage, l[1].level, l[1].incident), (Some("10C5"), Some("critical"), Some(1), Some(2)));
        // for everybody who hears it: no codes, and nothing more to come
        assert!(l[1].areas.is_empty());
        // the next one of the same incident is another warning
        put(&mut w, &fig15(true, true, &[0x10, 0xC5], &[0x60 | 2, 0x0A, 0x0B]));
        assert_eq!((w.list()[1].stage, w.list()[1].level, w.list()[1].areas.len()), (Some("repeat"), Some(2), 1));
    }

    #[test]
    fn alarm_announcements_where_the_ensemble_has_them() {
        let mut w = Warnings::default();
        let (alarm, traffic) = ([5, 19, 0xFF, 0x00, 0x01, 0x80 | 7], [5, 19, 0x02, 0x00, 0x02, 9]);
        put(&mut w, &alarm);
        put(&mut w, &traffic);
        assert!(w.list().is_empty(), "nobody said that this ensemble has alarms");
        put(&mut w, &[5, 0, 0x10, 0x01, 0x20, 0x00]);
        put(&mut w, &[3, 7, 0x00, 0x01]);
        put(&mut w, &[7, 26, 0xFF, 0x00, 0x01, 0x00, 0x10, 0xC6]);
        let l = w.list();
        assert_eq!((l.len(), l[0].subchannel, l[0].stage, l[1].ensemble.as_deref()), (2, Some(7), None, Some("10C6")));
        assert!(!w.ews);
        // all types off: it ended
        put(&mut w, &[5, 19, 0xFF, 0x00, 0x00, 7]);
        assert_eq!(w.list().len(), 1);
    }
}
