//! The programme guide of a multiplex: what its channels show in the coming days.
//!
//! DVB, DTMB and ISDB send it in the event information tables (EN 300 468, 5.2.4): 0x4E is what is on now and next in the
//! multiplex itself and 0x50 to 0x5F its days to come, 0x4F and 0x60 to 0x6F the same of other multiplexes. A table is
//! sent in sections of up to three hours, which come round again every few seconds or minutes, so the guide fills in
//! while the multiplex is received. ATSC (A/65) has a table of three hours for each channel, EIT-0, EIT-1 and on, on PIDs
//! that the master guide table names, with times that count from the GPS epoch.
//!
//! [`Guide`] takes the sections and keeps the times and titles. Descriptions are left out.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

/// The GPS epoch, 6 January 1980, in seconds since 1970.
const GPS_EPOCH: u64 = 315_964_800;

/// Something a channel shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Event {
    /// When it begins, in seconds since 1970.
    pub at: u64,
    /// How long it lasts, in seconds.
    pub for_s: u32,
    pub title: String,
}

/// Whose events they are. ATSC's channels have no original network.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Channel {
    pub original_network_id: Option<u16>,
    pub ts_id: u16,
    pub service: u16,
}

/// What is known of one channel by now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Listing {
    #[serde(flatten)]
    pub channel: Channel,
    /// In the order they begin.
    pub events: Vec<Event>,
}

/// A section's version, and its events with their numbers.
type Section = (u8, Vec<(u16, Event)>);

#[derive(Default)]
pub struct Guide {
    /// By table and section number.
    channels: BTreeMap<Channel, BTreeMap<(u8, u8), Section>>,
    /// Those with something new since the last `take`.
    changed: BTreeSet<Channel>,
    /// ATSC's: the PIDs of its tables and which table each has, the programmes its channels stand for, and by how many
    /// seconds GPS time runs ahead of UTC.
    pids: BTreeMap<u16, u8>,
    sources: BTreeMap<u16, u16>,
    leap: Option<u8>,
}

impl Guide {
    /// Whether ATSC sends a table of the guide on `pid`.
    pub fn wants(&self, pid: u16) -> bool {
        self.pids.contains_key(&pid)
    }

    /// A section of DVB's event information, whole and with its CRC checked; `text` reads the multiplex's character
    /// tables.
    pub fn dvb(&mut self, s: &[u8], text: impl Fn(&[u8]) -> Option<String>) {
        if s.len() < 18 || !(0x4E..=0x6F).contains(&s[0]) {
            return;
        }
        let u16_at = |i: usize| u16::from_be_bytes([s[i], s[i + 1]]);
        let channel = Channel { original_network_id: Some(u16_at(10)), ts_id: u16_at(8), service: u16_at(3) };
        self.keep(channel, (s[0], s[5], s[6]), || {
            let (mut events, mut at) = (Vec::new(), 14);
            let end = s.len() - 4;
            while at + 12 <= end {
                let len = (s[at + 10] as usize & 15) << 8 | s[at + 11] as usize;
                let Some(d) = s[..end].get(at + 12..at + 12 + len) else { break };
                // a time of all ones is not known yet (an event of a near video on demand service)
                let begins = crate::mpeg_ts::mjd_utc(&s[at + 2..at + 7]);
                if let (Some(begins), Some(for_s), Some(title)) = (begins, bcd_s(&s[at + 7..at + 10]), title(d).and_then(&text)) {
                    events.push((u16_at(at), Event { at: begins, for_s, title }));
                }
                at += 12 + len;
            }
            events
        });
    }

    /// The master guide table: where the tables of the guide are.
    pub fn atsc_tables(&mut self, body: &[u8]) {
        let mut pids = BTreeMap::new();
        let (tables, mut at) = (body.get(1..3).map_or(0, |b| u16::from_be_bytes([b[0], b[1]])), 3);
        for _ in 0..tables {
            let Some(t) = body.get(at..at + 11) else { break };
            let kind = u16::from_be_bytes([t[0], t[1]]);
            if (0x0100..=0x017F).contains(&kind) {
                pids.insert((t[2] as u16 & 0x1F) << 8 | t[3] as u16, kind as u8);
            }
            at += 11 + ((t[9] as usize & 15) << 8 | t[10] as usize);
        }
        // every three hours the tables move up by one, and their versions say nothing of what they were before
        if pids != self.pids {
            self.channels.clear();
            self.pids = pids;
        }
    }

    /// The channel with `source` in the virtual channel table is programme `service`.
    pub fn atsc_source(&mut self, source: u16, service: u16) {
        self.sources.insert(source, service);
    }

    /// The system time table: the time in UTC.
    pub fn atsc_time(&mut self, body: &[u8]) -> Option<u64> {
        let b = body.get(1..6)?;
        self.leap = Some(b[4]);
        Some(utc_of(u32::from_be_bytes([b[0], b[1], b[2], b[3]]), b[4]))
    }

    /// A section of ATSC's event information, on one of its PIDs. It says nothing before the tables that give its
    /// channel and its clock came.
    pub fn atsc(&mut self, pid: u16, ts_id: Option<u16>, s: &[u8]) {
        let source = u16::from_be_bytes([s[3], s[4]]);
        let known = (self.pids.get(&pid), self.sources.get(&source), self.leap, ts_id);
        let (Some(&table), Some(&service), Some(leap), Some(ts_id)) = known else { return };
        let channel = Channel { original_network_id: None, ts_id, service };
        self.keep(channel, (table, s[5], s[6]), || {
            let b = &s[8..s.len() - 4];
            let (mut events, mut at) = (Vec::new(), 2);
            for _ in 0..b.get(1).copied().unwrap_or(0) {
                let Some(e) = b.get(at..at + 10) else { break };
                let begins = u32::from_be_bytes([e[2], e[3], e[4], e[5]]);
                let for_s = (e[6] as u32 & 15) << 16 | (e[7] as u32) << 8 | e[8] as u32;
                let len = e[9] as usize;
                let Some(title) = b.get(at + 10..at + 10 + len) else { break };
                if let Some(title) = strings(title) {
                    // one that goes on past the three hours is in the next table too: when it began tells it
                    events.push(((begins / 60) as u16, Event { at: utc_of(begins, leap), for_s, title }));
                }
                at += 10 + len;
                let Some(d) = b.get(at..at + 2) else { break };
                at += 2 + ((d[0] as usize & 15) << 8 | d[1] as usize);
            }
            events
        });
    }

    /// Keeps a section of `channel`, given by its table, version and number, unless it came round again as it was.
    fn keep(&mut self, channel: Channel, (table, version, number): (u8, u8, u8), read: impl FnOnce() -> Vec<(u16, Event)>) {
        let sections = self.channels.entry(channel).or_default();
        if sections.get(&(table, number)).is_some_and(|s| s.0 == version) {
            return;
        }
        // a new version replaces the whole table
        sections.retain(|k, s| k.0 != table || s.0 == version);
        sections.insert((table, number), (version, read()));
        self.changed.insert(channel);
    }

    /// Everything known of a channel, in the order it begins.
    fn events(&self, channel: &Channel) -> Vec<Event> {
        let mut by_id = BTreeMap::new();
        let Some(sections) = self.channels.get(channel) else { return Vec::new() };
        // what is on now and next comes from the lowest tables, which are changed first when something runs late
        for (_, events) in sections.values().rev() {
            by_id.extend(events.iter().map(|(id, e)| (*id, e)));
        }
        let mut events: Vec<Event> = by_id.into_values().cloned().collect();
        events.sort_by_key(|e| e.at);
        events
    }

    /// The channels with something new since the last call.
    pub fn take(&mut self) -> Vec<Listing> {
        let changed = std::mem::take(&mut self.changed);
        changed.into_iter().map(|channel| Listing { events: self.events(&channel), channel }).filter(|l| !l.events.is_empty()).collect()
    }

    /// What a channel of ATSC has on at `utc`, and what comes after it.
    pub fn atsc_now(&self, ts_id: u16, service: u16, utc: u64) -> (Option<String>, Option<String>) {
        let events = self.events(&Channel { original_network_id: None, ts_id, service });
        let next = events.iter().find(|e| e.at > utc);
        let now = events.iter().rfind(|e| e.at <= utc && utc < e.at + e.for_s as u64);
        (now.map(|e| e.title.clone()), next.map(|e| e.title.clone()))
    }
}

/// Hours, minutes and seconds in BCD.
fn bcd_s(b: &[u8]) -> Option<u32> {
    let two = |x: u8| (x >> 4 < 10 && x & 15 < 10).then(|| (x >> 4) as u32 * 10 + (x & 15) as u32);
    Some(two(b[0])? * 3600 + two(b[1])? * 60 + two(b[2])?)
}

fn utc_of(gps: u32, leap: u8) -> u64 {
    gps as u64 + GPS_EPOCH - leap as u64
}

/// The title in an event's descriptors: the short event descriptor's.
fn title(d: &[u8]) -> Option<&[u8]> {
    let (_, e) = crate::mpeg_ts::descriptors(d).find(|&(t, _)| t == 0x4D)?;
    e.get(4..4 + *e.get(3)? as usize)
}

/// The first string of ATSC's multiple string structure (A/65, 6.10) that is not compressed.
fn strings(b: &[u8]) -> Option<String> {
    let mut at = 1;
    for _ in 0..*b.first()? {
        let segments = *b.get(at + 3)?;
        at += 4;
        let mut out = String::new();
        for _ in 0..segments {
            let &[compression, mode, len] = b.get(at..at + 3)? else { return None };
            let text = b.get(at + 3..at + 3 + len as usize)?;
            at += 3 + len as usize;
            match (compression, mode) {
                // the mode is the high byte of each letter
                (0, 0..=0x33) => out.extend(text.iter().filter_map(|&c| char::from_u32((mode as u32) << 8 | c as u32))),
                (0, 0x3F) => {
                    let letters = text.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]]));
                    out.push_str(&String::from_utf16_lossy(&letters.collect::<Vec<_>>()));
                }
                _ => {}
            }
        }
        let out = out.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string();
        if !out.is_empty() {
            return Some(out);
        }
    }
    None
}

/// The guide of made-up channels, for the demo and the tests.
pub mod synth {
    use super::Event;
    use crate::mpeg_ts::synth::{desc, section_n, text};

    /// A channel's day from midnight, its time: how many minutes each thing lasts, and what it is called, by turns from one
    /// day to the next. The minutes come to a whole day; a channel with no plan sends no guide.
    pub type Plan = &'static [(u32, &'static [&'static str])];

    pub const GENERAL: Plan = &[
        (90, &["Late film: The Lighthouse", "Late film: Two Tickets North", "Late film: The Clockmaker"]),
        (270, &["Music at night"]),
        (240, &["Morning show"]),
        (60, &["The Garden Next Door", "Repair Shop on Wheels"]),
        (90, &["Kitchen on the River"]),
        (30, &["News at half past twelve"]),
        (120, &["Village Doctor", "The Old Harbour"]),
        (60, &["Quiz of the Day"]),
        (90, &["Distant Railways", "Life on the Coast", "Bridges of the World"]),
        (60, &["Two Doors Down"]),
        (45, &["Regional magazine"]),
        (30, &["Evening news"]),
        (15, &["Weather"]),
        (120, &["Film: A Summer Without Rain", "Film: The Last Ferry", "Film: Seven Letters", "Film: Mountain Road"]),
        (60, &["The Week in Talk", "Unsolved", "Stand-up Night"]),
        (60, &["Late news", "Culture tonight"]),
    ];

    pub const NATURE: Plan = &[
        (360, &["Forest live"]),
        (180, &["Animals at Dawn", "Birds of the Marsh"]),
        (180, &["Under the Ice", "Rivers from Above", "The Secret Meadow"]),
        (180, &["Nature"]),
        (180, &["Volcanoes", "Deserts", "Coral"]),
        (120, &["Wild Cities"]),
        (120, &["Planet of Insects", "The Long Migration"]),
        (120, &["Stars over the Desert", "Deep Sea"]),
    ];

    pub const SPORT: Plan = &[
        (420, &["Highlights"]),
        (120, &["Cycling", "Running", "Rowing"]),
        (180, &["Tennis", "Volleyball"]),
        (180, &["Football", "Handball", "Basketball"]),
        (120, &["Swimming", "Athletics"]),
        (120, &["Ski jumping", "Speed skating"]),
        (30, &["Sports news"]),
        (150, &["Football live", "Ice hockey live", "Boxing"]),
        (120, &["The Second Half"]),
    ];

    pub const CHILDREN: Plan = &[
        (360, &["Good night, moon music"]),
        (180, &["Cartoons"]),
        (120, &["The Paper Boat", "Captain Pebble"]),
        (180, &["Build It Yourself", "Why Is the Sky Blue?"]),
        (240, &["Cartoons"]),
        (60, &["Story time"]),
        (120, &["Family film: The Kite", "Family film: The Snow Fox"]),
        (180, &["Music videos"]),
    ];

    /// What a channel shows from `from` until `to` (seconds since 1970), where the clocks are `offset_min` ahead of UTC.
    pub fn events(plan: Plan, offset_min: i32, from: u64, to: u64) -> Vec<Event> {
        let offset = offset_min as i64 * 60;
        let mut out = Vec::new();
        if plan.is_empty() {
            return out;
        }
        for day in (from as i64 + offset).div_euclid(86_400)..=(to as i64 + offset).div_euclid(86_400) {
            let mut at = (day * 86_400 - offset) as u64;
            for &(minutes, titles) in plan {
                let e = Event { at, for_s: minutes * 60, title: titles[day as usize % titles.len()].into() };
                at += e.for_s as u64;
                if at > from && e.at < to {
                    out.push(e);
                }
            }
        }
        out
    }

    /// A date and a time of day as DVB writes them, or with `for_s` of a length of time only the latter.
    pub fn time(utc: u64) -> [u8; 5] {
        let mjd = (utc / 86_400 + 40_587) as u16;
        let [h, m, s] = length((utc % 86_400) as u32);
        [(mjd >> 8) as u8, mjd as u8, h, m, s]
    }

    fn length(s: u32) -> [u8; 3] {
        let bcd = |v: u32| ((v / 10) << 4 | v % 10) as u8;
        [bcd(s / 3600), bcd(s / 60 % 60), bcd(s % 60)]
    }

    /// An event as DVB's tables have it.
    fn event(e: &Event) -> Vec<u8> {
        let title = text(&e.title);
        let d = desc(0x4D, &[&b"eng"[..], &[title.len() as u8], &title, &[0]].concat());
        // one of its own for each five minutes of half a year
        let id = (e.at / 300) as u16;
        let [a, b, c] = length(e.for_s);
        [&id.to_be_bytes()[..], &time(e.at), &[a, b, c, 0x80 | (d.len() >> 8) as u8, d.len() as u8], &d].concat()
    }

    /// A section with `list` of the channel `ids`: its original network, transport stream and service.
    pub fn section(table: u8, ids: (u16, u16, u16), number: u8, list: &[Event]) -> Vec<u8> {
        let (network, ts, service) = ids;
        let head = [&ts.to_be_bytes()[..], &network.to_be_bytes(), &[number, table]].concat();
        section_n(table, service, number, &[head, list.iter().flat_map(event).collect()].concat())
    }

    /// The four days from `utc`'s on as the sections of table 0x50, one for each three hours.
    pub fn schedule(plan: Plan, offset_min: i32, ids: (u16, u16, u16), utc: u64) -> Vec<Vec<u8>> {
        let midnight = utc / 86_400 * 86_400;
        let part = |i: u64| {
            let from = midnight + i * 10_800;
            let begun = events(plan, offset_min, from, from + 10_800).into_iter().filter(|e| e.at >= from);
            section(0x50, ids, i as u8 * 8, &begun.collect::<Vec<_>>())
        };
        if plan.is_empty() { Vec::new() } else { (0..32).map(part).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpeg_ts::synth::{packetize, section};
    use crate::mpeg_ts::Demux;

    /// 22 December 2026, 12:34:56.
    const NOW: u64 = 1_797_942_896;
    const IDS: (u16, u16, u16) = (0x3E80, 0x0F01, 0x0101);

    fn event(at: u64, minutes: u32, title: &str) -> Event {
        Event { at, for_s: minutes * 60, title: title.into() }
    }

    fn ascii(b: &[u8]) -> Option<String> {
        String::from_utf8(b.to_vec()).ok()
    }

    #[test]
    fn days_to_come_are_put_in_order() {
        let mut g = Guide::default();
        let mut sections = synth::schedule(synth::GENERAL, 60, IDS, NOW);
        sections.reverse();
        // a section with nothing in it is still one
        for s in &sections {
            g.dvb(s, ascii);
        }
        let all = g.take();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].channel, Channel { original_network_id: Some(0x3E80), ts_id: 0x0F01, service: 0x0101 });
        let events = &all[0].events;
        assert_eq!(events.len(), 4 * synth::GENERAL.len());
        assert!(events.windows(2).all(|w| w[0].at + w[0].for_s as u64 == w[1].at));
        let news: Vec<u64> = events.iter().filter(|e| e.title == "Evening news").map(|e| e.at % 86_400).collect();
        // seven in the evening, an hour ahead of UTC
        assert_eq!(news, [(19 * 60 + 15 - 60) * 60; 4]);
        // the same sections again are nothing new
        sections.iter().for_each(|s| g.dvb(s, ascii));
        assert!(g.take().is_empty());
    }

    #[test]
    fn other_multiplexes_have_their_own_channels() {
        let mut g = Guide::default();
        g.dvb(&synth::section(0x60, (1, 2, 3), 0, &[event(NOW, 30, "There")]), ascii);
        g.dvb(&synth::section(0x50, (1, 1, 3), 0, &[event(NOW, 30, "Here")]), ascii);
        let titles: Vec<_> = g.take().iter().map(|l| (l.channel.ts_id, l.events[0].title.clone())).collect();
        assert_eq!(titles, [(1, "Here".to_string()), (2, "There".to_string())]);
    }

    #[test]
    fn what_is_on_now_corrects_the_schedule_and_a_new_version_replaces_it() {
        let mut g = Guide::default();
        let film = event(NOW / 300 * 300, 90, "Film");
        g.dvb(&synth::section(0x50, IDS, 32, &[film.clone(), event(film.at + 5400, 30, "News")]), ascii);
        // it runs on for half an hour
        let mut late = synth::section(0x4E, IDS, 0, &[event(film.at, 120, "Film")]);
        g.dvb(&late, ascii);
        let l = g.take();
        assert_eq!(l[0].events, [event(film.at, 120, "Film"), event(film.at + 5400, 30, "News")]);
        // the next version: something else after all
        late = synth::section(0x50, IDS, 0, &[event(film.at + 7200, 30, "Late news")]);
        late[5] = 0xC3;
        g.dvb(&late, ascii);
        let titles: Vec<_> = g.take()[0].events.iter().map(|e| e.title.clone()).collect();
        assert_eq!(titles, ["Film", "Late news"]);
    }

    #[test]
    fn events_without_a_time_or_a_title_are_left_out() {
        let mut g = Guide::default();
        let mut s = synth::section(0x50, IDS, 0, &[event(NOW, 30, "One"), event(NOW + 1800, 30, "Two")]);
        s[16..21].fill(0xFF);
        g.dvb(&s, |b| ascii(b).filter(|t| t != "Two"));
        assert!(g.take().is_empty());
        // and a section cut short is no reason to stumble
        for n in 0..s.len() {
            g.dvb(&s[..n], ascii);
        }
    }

    /// ATSC's multiple string structure with one string.
    fn string(compression: u8, mode: u8, b: &[u8]) -> Vec<u8> {
        [&[1, b'e', b'n', b'g', 1, compression, mode, b.len() as u8][..], b].concat()
    }

    #[test]
    fn atsc_says_what_is_on_by_its_own_tables() {
        let leap = 18;
        let gps = |utc: u64| (utc - GPS_EPOCH + leap as u64) as u32;
        let eit = |list: &[(u64, u32, Vec<u8>)]| {
            let mut b = vec![0, list.len() as u8];
            for (i, (at, for_s, title)) in list.iter().enumerate() {
                b.extend([0xC0, i as u8 + 1]);
                b.extend(gps(*at).to_be_bytes());
                b.extend([0xC0 | (for_s >> 16) as u8, (for_s >> 8) as u8, *for_s as u8, title.len() as u8]);
                b.extend(title);
                b.extend([0xF0, 0]);
            }
            section(0xCB, 7, &b)
        };
        let mgt = |first: u16| {
            let table = |kind: u16| [&(0x0100 + kind).to_be_bytes()[..], &(0xFD00 + first + kind).to_be_bytes(), &[0xE0, 0, 0, 0, 0, 0xF0, 0]].concat();
            section(0xC7, 0, &[vec![0, 0, 2], table(0), table(1), vec![0xF0, 0]].concat())
        };
        let mut channel = [0u8; 32];
        channel[..8].copy_from_slice(&[0, b'D', 0, b'E', 0, b'M', 0, b'O']);
        // 7.1, programme 3, digital television, source 7
        (channel[14], channel[15], channel[16]) = (0xF0, 7 << 2, 1);
        (channel[25], channel[27], channel[29]) = (3, 0xC2, 7);
        let tvct = section(0xC8, 0x0BB8, &[&[0, 1][..], &channel, &[0xFC, 0]].concat());
        let stt = section(0xCD, 0, &[&[0][..], &gps(NOW).to_be_bytes(), &[leap, 0, 0]].concat());
        let pat = section(0x00, 0x0BB8, &[0, 3, 0xE0, 0x30]);
        let at = NOW / 3600 * 3600;
        let wide: Vec<u8> = "Čas".encode_utf16().flat_map(u16::to_be_bytes).collect();
        let first = eit(&[(at, 3600, string(0, 0, b"Late show")), (at + 3600, 1800, string(0, 0x3F, &wide)), (at + 5400, 60, string(2, 0xFF, &[1, 2]))]);
        let second = eit(&[(at + 7200, 5400, string(0, 0x04, &[0x1C, 0x38, 0x40]))]);

        let mut d = Demux::new();
        let mut cc = [0u8; 4];
        let mut send = |d: &mut Demux, pid: u16, i: usize, s: &[u8]| packetize(pid, &[s.to_vec()], &mut cc[i]).iter().for_each(|p| d.push(p));
        send(&mut d, 0x1D00, 0, &first);
        for s in [&pat, &tvct, &stt, &mgt(0)] {
            send(&mut d, if s[0] == 0 { 0 } else { 0x1FFB }, if s[0] == 0 { 1 } else { 2 }, s);
        }
        assert!(d.guide.take().is_empty());
        send(&mut d, 0x1D00, 0, &first);
        send(&mut d, 0x1D01, 3, &second);
        let l = d.guide.take();
        assert_eq!(l[0].channel, Channel { original_network_id: None, ts_id: 0x0BB8, service: 3 });
        assert_eq!(l[0].events, [event(at, 60, "Late show"), event(at + 3600, 30, "Čas"), event(at + 7200, 90, "Мир")]);
        let s = d.summary();
        assert_eq!((s.utc, s.services[0].now.as_deref(), s.services[0].next.as_deref()), (Some(NOW), Some("Late show"), Some("Čas")));
        // three hours later the second table is the first one, on the PID it had, and the old first one's is no more
        send(&mut d, 0x1FFB, 2, &mgt(1));
        send(&mut d, 0x1D00, 0, &first);
        send(&mut d, 0x1D01, 3, &second);
        assert_eq!(d.guide.take()[0].events.len(), 1);
    }
}
