//! What air traffic control and aircraft send each other inside ACARS (ARINC 622): over oceans and deserts, where no
//! radar sees them, aircraft report where they are (ADS-C) and talk to the controller in standard phrases (CPDLC of
//! FANS-1/A, RTCA DO-219). The text of such a message is "/", the address of the ground station, ".", three letters
//! that say what it is, the registration padded to seven, and octets as hexadecimal digits, a CRC at the end.
//!
//! ADS-C is a row of groups, each with a number and a fixed length. CPDLC is a message number, a time and up to five
//! elements, each one of 183 phrases to an aircraft or 129 from it with their blanks filled in, packed without a spare
//! bit (unaligned PER). The phrases stay in English, as both ends see them on their displays.

use serde::Serialize;

/// Where an aircraft is, was or will be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Point {
    pub lat: f64,
    pub lon: f64,
    pub alt_ft: Option<i32>,
    /// In how many seconds it will be there.
    pub in_s: Option<u32>,
}

/// What an aircraft reports of itself, by ADS-C or in a CPDLC position report.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub lat: f64,
    pub lon: f64,
    pub alt_ft: i32,
    /// When it was there, seconds past the hour.
    pub past_hour_s: f64,
    pub emergency: bool,
    pub flight: Option<String>,
    /// The aircraft's 24-bit address.
    pub icao: Option<String>,
    pub track_deg: Option<f32>,
    pub ground_kt: Option<f32>,
    pub climb_fpm: Option<i32>,
    pub mach: Option<f32>,
    pub wind_deg: Option<f32>,
    pub wind_kt: Option<f32>,
    pub temp_c: Option<f32>,
    /// The next two points of its route.
    pub next: Vec<Point>,
}

/// One message of air traffic services.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Atc {
    /// The ground station's address: a place's four letters and what is there.
    pub station: String,
    /// "report", "contract" (what the ground asks to be reported), "adsc" (the rest of ADS-C), "cpdlc".
    pub kind: &'static str,
    pub report: Option<Report>,
    /// CPDLC: the phrases, their blanks filled in.
    pub says: Vec<String>,
}

/// CRC-16 of ARINC 622: from the three letters to the last octet before it, sent inverted.
fn crc(b: impl Iterator<Item = u8>) -> u16 {
    b.fold(0xFFFF, |c, x| (0..8).fold(c ^ (x as u16) << 8, |c, _| if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 }))
}

/// Reads the text of an ACARS message, `down` from an aircraft. Nothing unless its CRC is right.
pub fn parse(text: &str, down: bool) -> Option<Atc> {
    let t = text.as_bytes();
    let (at, what) = t.windows(5).enumerate().find_map(|(i, w)| {
        let name = &w[1..4];
        (w[0] == b'.' && matches!(name, b"ADS" | b"DIS" | b"AT1" | b"CR1" | b"CC1" | b"DR1")).then_some((i, name))
    })?;
    let from = t[..at].iter().rposition(|c| !c.is_ascii_uppercase() && !c.is_ascii_digit()).map_or(0, |i| i + 1);
    let station = &t[from..at];
    if station.len() != 4 && station.len() != 7 {
        return None;
    }
    let signed = t.get(at + 1..at + 11)?;
    let hex: Vec<u8> = t[at + 11..].iter().map_while(|c| (*c as char).to_digit(16).map(|d| d as u8)).collect();
    let octets: Vec<u8> = hex.chunks_exact(2).map(|d| d[0] << 4 | d[1]).collect();
    let (body, sum) = octets.split_at(octets.len().checked_sub(2)?);
    if !crc(signed.iter().chain(body).copied()) != u16::from_be_bytes([sum[0], sum[1]]) {
        return None;
    }
    let station = String::from_utf8_lossy(station).into_owned();
    let (kind, report, says) = match what {
        b"ADS" if down => {
            let report = adsc(body);
            (if report.is_some() { "report" } else { "adsc" }, report, Vec::new())
        }
        b"ADS" => (if matches!(body.first(), Some(7..=9)) { "contract" } else { "adsc" }, None, Vec::new()),
        b"DIS" => ("adsc", None, Vec::new()),
        _ => {
            let (says, report) = cpdlc(body, down).unwrap_or_default();
            ("cpdlc", report, says)
        }
    };
    Some(Atc { station, kind, report, says })
}

/// Bits, the most significant first.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, n: usize) -> Option<u32> {
        if self.at + n > self.b.len() * 8 {
            return None;
        }
        let v = (self.at..self.at + n).fold(0, |v, i| v << 1 | (self.b[i / 8] >> (7 - i % 8) & 1) as u32);
        self.at += n;
        Some(v)
    }
    fn signed(&mut self, n: usize) -> Option<i32> {
        self.take(n).map(|v| (v << (32 - n)) as i32 >> (32 - n))
    }
    fn flag(&mut self) -> Option<bool> {
        self.take(1).map(|v| v == 1)
    }
    /// A fraction of half a turn (180°), in two's complement.
    fn turn(&mut self, n: usize) -> Option<f64> {
        self.signed(n).map(|v| v as f64 * 180.0 / (1u32 << (n - 1)) as f64)
    }
}

// ---------- ADS-C ----------

/// The groups of a report from an aircraft, one after another; nothing where none says where it is.
fn adsc(b: &[u8]) -> Option<Report> {
    let mut r: Option<Report> = None;
    let mut rest = Report::default();
    let mut at = 0;
    while let Some(&tag) = b.get(at) {
        at += 1;
        let long = match tag {
            3 => 1,
            4 => if matches!(b.get(at + 1), Some(1 | 2 | 7)) { 3 } else { 2 },
            5 => not_complied(&b[at..])?,
            6 => 0,
            7 | 9 | 10 | 18 | 19 | 20 => 10,
            12 => 6,
            13 => 17,
            14 | 15 => 5,
            16 => 4,
            17 => 3,
            22 => 8,
            23 => 9,
            _ => break,
        };
        let Some(d) = b.get(at..at + long) else { break };
        at += long;
        let mut d = Bits { b: d, at: 0 };
        group(tag, &mut d, &mut r, &mut rest);
    }
    let r = r?;
    Some(Report { lat: r.lat, lon: r.lon, alt_ft: r.alt_ft, past_hour_s: r.past_hour_s, emergency: r.emergency, ..rest })
}

/// How long the list of what the aircraft can't report is.
fn not_complied(b: &[u8]) -> Option<usize> {
    (0..*b.get(1)?).try_fold(2, |at, _| {
        let f = *b.get(at + 1)?;
        Some(at + 2 + if f & 0xC0 == 0 { (f & 0x0F).div_ceil(2) as usize } else { 0 })
    })
}

fn group(tag: u8, d: &mut Bits, place: &mut Option<Report>, r: &mut Report) -> Option<()> {
    match tag {
        7 | 9 | 10 | 18 | 19 | 20 => {
            let (lat, lon, alt_ft) = (d.turn(21)?, d.turn(21)?, d.signed(16)? * 4);
            let past_hour_s = d.take(15)? as f64 / 8.0;
            if lat.abs() <= 90.0 {
                *place = Some(Report { lat, lon, alt_ft, past_hour_s, emergency: tag == 9, ..Default::default() });
            }
        }
        12 => {
            let name: Option<String> = (0..8).map(|_| d.take(6).map(|c| if c < 32 { c as u8 + 64 } else { c as u8 } as char)).collect();
            r.flight = Some(name?.trim().to_string()).filter(|n| !n.is_empty());
        }
        13 => {
            for timed in [true, false] {
                let (lat, lon, alt) = (d.turn(21)?, d.turn(21)?, d.signed(16)? * 4);
                let in_s = if timed { Some(d.take(14)?) } else { None };
                // an aircraft without a second point sends zeros
                if lat.abs() <= 90.0 && (lat, lon) != (0.0, 0.0) {
                    r.next.push(Point { lat, lon, alt_ft: Some(alt), in_s });
                }
            }
        }
        14 | 15 => {
            let (bad, way, speed, climb) = (d.flag()?, d.turn(12)?, d.take(13)?, d.signed(12)? * 16);
            if tag == 14 {
                r.track_deg = (!bad).then_some(way.rem_euclid(360.0) as f32);
                r.ground_kt = Some(speed as f32 / 2.0);
            } else {
                r.mach = Some(speed as f32 / 2000.0);
            }
            r.climb_fpm = Some(climb);
        }
        16 => {
            let (speed, bad, way) = (d.take(9)?, d.flag()?, d.turn(9)?);
            r.wind_kt = (!bad).then_some(speed as f32 / 2.0);
            r.wind_deg = (!bad).then_some(way.rem_euclid(360.0) as f32);
            r.temp_c = Some(d.signed(12)? as f32 / 4.0);
        }
        17 => r.icao = Some(format!("{:06x}", d.take(24)?)),
        _ => {}
    }
    Some(())
}

// ---------- CPDLC ----------

/// To an aircraft, in the order of their numbers. What is in brackets is filled in, in the same order as it is packed.
const UP: &str = "UNABLE|STANDBY|REQUEST DEFERRED|ROGER|AFFIRM|NEGATIVE|EXPECT [alt]|EXPECT CLIMB AT [time]|\
EXPECT CLIMB AT [pos]|EXPECT DESCENT AT [time]|EXPECT DESCENT AT [pos]|EXPECT CRUISE CLIMB AT [time]|\
EXPECT CRUISE CLIMB AT [pos]|AT [time] EXPECT CLIMB TO [alt]|AT [pos] EXPECT CLIMB TO [alt]|\
AT [time] EXPECT DESCENT TO [alt]|AT [pos] EXPECT DESCENT TO [alt]|AT [time] EXPECT CRUISE CLIMB TO [alt]|\
AT [pos] EXPECT CRUISE CLIMB TO [alt]|MAINTAIN [alt]|CLIMB TO AND MAINTAIN [alt]|AT [time] CLIMB TO AND MAINTAIN [alt]|\
AT [pos] CLIMB TO AND MAINTAIN [alt]|DESCEND TO AND MAINTAIN [alt]|AT [time] DESCEND TO AND MAINTAIN [alt]|\
AT [pos] DESCEND TO AND MAINTAIN [alt]|CLIMB TO REACH [alt] BY [time]|CLIMB TO REACH [alt] BY [pos]|\
DESCEND TO REACH [alt] BY [time]|DESCEND TO REACH [alt] BY [pos]|MAINTAIN BLOCK [alt] TO [alt]|\
CLIMB TO AND MAINTAIN BLOCK [alt] TO [alt]|DESCEND TO AND MAINTAIN BLOCK [alt] TO [alt]|CRUISE [alt]|\
CRUISE CLIMB TO [alt]|CRUISE CLIMB ABOVE [alt]|EXPEDITE CLIMB TO [alt]|EXPEDITE DESCENT TO [alt]|\
IMMEDIATELY CLIMB TO [alt]|IMMEDIATELY DESCEND TO [alt]|IMMEDIATELY STOP CLIMB AT [alt]|\
IMMEDIATELY STOP DESCENT AT [alt]|EXPECT TO CROSS [pos] AT [alt]|EXPECT TO CROSS [pos] AT OR ABOVE [alt]|\
EXPECT TO CROSS [pos] AT OR BELOW [alt]|EXPECT TO CROSS [pos] AT AND MAINTAIN [alt]|CROSS [pos] AT [alt]|\
CROSS [pos] AT OR ABOVE [alt]|CROSS [pos] AT OR BELOW [alt]|CROSS [pos] AT AND MAINTAIN [alt]|\
CROSS [pos] BETWEEN [alt] AND [alt]|CROSS [pos] AT [time]|CROSS [pos] AT OR BEFORE [time]|CROSS [pos] AT OR AFTER [time]|\
CROSS [pos] BETWEEN [time] AND [time]|CROSS [pos] AT [speed]|CROSS [pos] AT OR LESS THAN [speed]|\
CROSS [pos] AT OR GREATER THAN [speed]|CROSS [pos] AT [time] AT [alt]|CROSS [pos] AT OR BEFORE [time] AT [alt]|\
CROSS [pos] AT OR AFTER [time] AT [alt]|CROSS [pos] AT AND MAINTAIN [alt] AT [speed]|\
AT [time] CROSS [pos] AT AND MAINTAIN [alt]|AT [time] CROSS [pos] AT AND MAINTAIN [alt] AT [speed]|\
OFFSET [off] OF ROUTE|AT [pos] OFFSET [off] OF ROUTE|AT [time] OFFSET [off] OF ROUTE|PROCEED BACK ON ROUTE|\
REJOIN ROUTE BY [pos]|REJOIN ROUTE BY [time]|EXPECT BACK ON ROUTE BY [pos]|EXPECT BACK ON ROUTE BY [time]|\
RESUME OWN NAVIGATION|DEPARTURE CLEARANCE [route]|PROCEED DIRECT TO [pos]|WHEN ABLE PROCEED DIRECT TO [pos]|\
AT [time] PROCEED DIRECT TO [pos]|AT [pos] PROCEED DIRECT TO [pos]|AT [alt] PROCEED DIRECT TO [pos]|\
CLEARED TO [pos] VIA [route]|CLEARED [route]|CLEARED [proc]|CLEARED TO DEVIATE UP TO [off] OF ROUTE|\
AT [pos] CLEARED [route]|AT [pos] CLEARED [proc]|EXPECT [route]|AT [pos] EXPECT [route]|EXPECT DIRECT TO [pos]|\
AT [pos] EXPECT DIRECT TO [pos]|AT [time] EXPECT DIRECT TO [pos]|AT [alt] EXPECT DIRECT TO [pos]|\
HOLD AT [pos] MAINTAIN [alt] INBOUND TRACK [deg] [dir] TURNS [leg]|HOLD AT [pos] AS PUBLISHED MAINTAIN [alt]|\
EXPECT FURTHER CLEARANCE AT [time]|TURN [dir] HEADING [deg]|TURN [dir] GROUND TRACK [deg]|FLY PRESENT HEADING|\
AT [pos] FLY HEADING [deg]|IMMEDIATELY TURN [dir] HEADING [deg]|EXPECT [proc]|AT [time] EXPECT [speed]|\
AT [pos] EXPECT [speed]|AT [alt] EXPECT [speed]|AT [time] EXPECT [speed] TO [speed]|AT [pos] EXPECT [speed] TO [speed]|\
AT [alt] EXPECT [speed] TO [speed]|MAINTAIN [speed]|MAINTAIN PRESENT SPEED|MAINTAIN [speed] OR GREATER|\
MAINTAIN [speed] OR LESS|MAINTAIN [speed] TO [speed]|INCREASE SPEED TO [speed]|INCREASE SPEED TO [speed] OR GREATER|\
REDUCE SPEED TO [speed]|REDUCE SPEED TO [speed] OR LESS|DO NOT EXCEED [speed]|RESUME NORMAL SPEED|CONTACT [unit] [freq]|\
AT [pos] CONTACT [unit] [freq]|AT [time] CONTACT [unit] [freq]|MONITOR [unit] [freq]|AT [pos] MONITOR [unit] [freq]|\
AT [time] MONITOR [unit] [freq]|SQUAWK [code]|STOP SQUAWK|SQUAWK ALTITUDE|STOP ALTITUDE SQUAWK|REPORT BACK ON ROUTE|\
REPORT LEAVING [alt]|REPORT LEVEL [alt]|REPORT PASSING [pos]|REPORT REMAINING FUEL AND SOULS ON BOARD|CONFIRM POSITION|\
CONFIRM ALTITUDE|CONFIRM SPEED|CONFIRM ASSIGNED ALTITUDE|CONFIRM ASSIGNED SPEED|CONFIRM ASSIGNED ROUTE|\
CONFIRM TIME OVER REPORTED WAYPOINT|CONFIRM REPORTED WAYPOINT|CONFIRM NEXT WAYPOINT|CONFIRM NEXT WAYPOINT ETA|\
CONFIRM ENSUING WAYPOINT|CONFIRM REQUEST|CONFIRM SQUAWK|CONFIRM HEADING|CONFIRM GROUND TRACK|REQUEST POSITION REPORT|\
WHEN CAN YOU ACCEPT [alt]|CAN YOU ACCEPT [alt] AT [pos]|CAN YOU ACCEPT [alt] AT [time]|WHEN CAN YOU ACCEPT [speed]|\
WHEN CAN YOU ACCEPT [off] OFFSET|ALTIMETER [qnh]|RADAR SERVICES TERMINATED|RADAR CONTACT [pos]|RADAR CONTACT LOST|\
CHECK STUCK MICROPHONE [freq]|ATIS [atis]|ERROR [error]|NEXT DATA AUTHORITY [place]|END SERVICE|SERVICE UNAVAILABLE|\
[place] [table]|WHEN READY|THEN|DUE TO TRAFFIC|DUE TO AIRSPACE RESTRICTION|DISREGARD|[text]|[text]|CLIMB AT [rate] MINIMUM|\
CLIMB AT [rate] MAXIMUM|DESCEND AT [rate] MINIMUM|DESCEND AT [rate] MAXIMUM|REPORT REACHING [alt]|\
MAINTAIN OWN SEPARATION AND VMC|AT PILOTS DISCRETION|(178)|SQUAWK IDENT|REPORT REACHING BLOCK [alt] TO [alt]|\
REPORT DISTANCE [tofrom] [pos]|CONFIRM ATIS CODE";

/// From an aircraft. The numbers after the last have no meaning yet.
const DOWN: &str = "WILCO|UNABLE|STANDBY|ROGER|AFFIRM|NEGATIVE|REQUEST [alt]|REQUEST BLOCK [alt] TO [alt]|\
REQUEST CRUISE CLIMB TO [alt]|REQUEST CLIMB TO [alt]|REQUEST DESCENT TO [alt]|AT [pos] REQUEST CLIMB TO [alt]|\
AT [pos] REQUEST DESCENT TO [alt]|AT [time] REQUEST CLIMB TO [alt]|AT [time] REQUEST DESCENT TO [alt]|\
REQUEST OFFSET [off] OF ROUTE|AT [pos] REQUEST OFFSET [off] OF ROUTE|AT [time] REQUEST OFFSET [off] OF ROUTE|\
REQUEST [speed]|REQUEST [speed] TO [speed]|REQUEST VOICE CONTACT|REQUEST VOICE CONTACT [freq]|REQUEST DIRECT TO [pos]|\
REQUEST [proc]|REQUEST [route]|REQUEST CLEARANCE|REQUEST WEATHER DEVIATION TO [pos] VIA [route]|\
REQUEST WEATHER DEVIATION UP TO [off] OF ROUTE|LEAVING [alt]|CLIMBING TO [alt]|DESCENDING TO [alt]|PASSING [pos]|\
PRESENT ALTITUDE [alt]|PRESENT POSITION [pos]|PRESENT SPEED [speed]|PRESENT HEADING [deg]|PRESENT GROUND TRACK [deg]|\
LEVEL [alt]|ASSIGNED ALTITUDE [alt]|ASSIGNED SPEED [speed]|ASSIGNED ROUTE [route]|BACK ON ROUTE|NEXT WAYPOINT [pos]|\
NEXT WAYPOINT ETA [time]|ENSUING WAYPOINT [pos]|REPORTED WAYPOINT [pos]|REPORTED WAYPOINT [time]|SQUAWKING [code]|\
POSITION REPORT [report]|WHEN CAN WE EXPECT [speed]|WHEN CAN WE EXPECT [speed] TO [speed]|\
WHEN CAN WE EXPECT BACK ON ROUTE|WHEN CAN WE EXPECT LOWER ALTITUDE|WHEN CAN WE EXPECT HIGHER ALTITUDE|\
WHEN CAN WE EXPECT CRUISE CLIMB TO [alt]|PAN PAN PAN|MAYDAY MAYDAY MAYDAY|[time] OF FUEL REMAINING AND [souls] SOULS ON BOARD|\
CANCEL EMERGENCY|DIVERTING TO [pos] VIA [route]|OFFSETTING [off] OF ROUTE|DESCENDING TO [alt]|ERROR [error]|\
NOT CURRENT DATA AUTHORITY|CURRENT DATA AUTHORITY [place]|DUE TO WEATHER|DUE TO AIRCRAFT PERFORMANCE|[text]|[text]|\
REQUEST VMC DESCENT|REQUEST HEADING [deg]|REQUEST GROUND TRACK [deg]|REACHING [alt]|VERSION [version]|\
REQUEST TO MAINTAIN OWN SEPARATION AND VMC|AT PILOTS DISCRETION|REACHING BLOCK [alt] TO [alt]|ASSIGNED BLOCK [alt] TO [alt]|\
AT [time] [dist] [tofrom] [pos]|ATIS [atis]|DEVIATING [off] OF ROUTE";

const DIRECTIONS: [&str; 11] =
    ["LEFT", "RIGHT", "EITHER SIDE", "NORTH", "SOUTH", "EAST", "WEST", "NORTH EAST", "NORTH WEST", "SOUTH EAST", "SOUTH WEST"];
const FACILITIES: [&str; 8] = ["CENTER", "APPROACH", "TOWER", "FINAL", "GROUND", "CLEARANCE DELIVERY", "DEPARTURE", "CONTROL"];
const ERRORS: [&str; 11] = [
    "APPLICATION ERROR", "DUPLICATE MESSAGE NUMBER", "UNRECOGNIZED MESSAGE REFERENCE", "END SERVICE WITH PENDING MESSAGES",
    "END SERVICE WITHOUT VALID RESPONSE", "INSUFFICIENT MESSAGE STORAGE", "NO AVAILABLE MESSAGE NUMBER", "COMMANDED TERMINATION",
    "INSUFFICIENT DATA", "UNEXPECTED DATA", "INVALID DATA",
];

/// The phrases of a message, and the report if one of them is that. What can't be read ends it, for nothing marks where
/// the next element begins.
fn cpdlc(b: &[u8], down: bool) -> Option<(Vec<String>, Option<Report>)> {
    let mut d = Bits { b, at: 0 };
    let more = d.flag()?;
    let (answers, timed) = (d.flag()?, d.flag()?);
    d.take(6 + if answers { 6 } else { 0 } + if timed { 17 } else { 0 })?;
    let mut says = Vec::new();
    let mut report = None;
    let mut left = 1;
    while left > 0 {
        let n = d.take(8)? as usize;
        let Some(phrase) = (if down { DOWN } else { UP }).split('|').nth(n) else { break };
        let (said, whole) = fill(phrase, &mut d, &mut report);
        says.push(said);
        if !whole {
            break;
        }
        left -= 1;
        if says.len() == 1 && more {
            left = d.take(2)? + 1;
        }
    }
    Some((says, report))
}

/// A phrase with its blanks filled in from the bits; false where one of them couldn't be, and the text has "…".
fn fill(phrase: &str, d: &mut Bits, report: &mut Option<Report>) -> (String, bool) {
    let mut out = String::new();
    let mut rest = phrase;
    while let Some((before, after)) = rest.split_once('[') {
        out += before;
        let (what, after) = after.split_once(']').unwrap_or((after, ""));
        match value(what, d, report) {
            Some(v) => out += &v,
            None => return (out + "…", false),
        }
        rest = after;
    }
    (out + rest, true)
}

fn value(what: &str, d: &mut Bits, report: &mut Option<Report>) -> Option<String> {
    Some(match what {
        "alt" => altitude(d)?.0,
        "time" => time(d)?.0,
        "pos" => position(d)?.0,
        "speed" => match (d.take(3)?, d) {
            (0, d) => format!("{} KT", (d.take(5)? + 7) * 10),
            (1, d) => format!("{} KM/H", (d.take(7)? + 10) * 10),
            (2, d) => format!("{} KT TRUE", (d.take(6)? + 7) * 10),
            (3, d) => format!("{} KM/H TRUE", (d.take(7)? + 10) * 10),
            (4, d) => format!("{} KT GROUND SPEED", (d.take(6)? + 7) * 10),
            (5, d) => format!("{} KM/H GROUND SPEED", (d.take(8)? + 10) * 10),
            (6, d) => format!("M.{}", d.take(5)? + 61),
            (_, d) => format!("M{:.2}", (d.take(9)? + 93) as f32 / 100.0),
        },
        "off" => {
            let far = if d.flag()? { format!("{} KM", d.take(8)? + 1) } else { format!("{} NM", d.take(7)? + 1) };
            format!("{far} {}", DIRECTIONS.get(d.take(4)? as usize)?)
        }
        "dir" => DIRECTIONS.get(d.take(4)? as usize)?.to_string(),
        "deg" => degrees(d)?.0,
        "dist" => distance(d)?,
        "rate" => climb(d)?.0,
        "proc" => {
            let onward = d.flag()?;
            let kind = ["ARRIVAL", "APPROACH", "DEPARTURE"].get(d.take(2)? as usize)?;
            let name = short(d, 3)?;
            let via = if onward { format!(".{}", short(d, 3)?) } else { String::new() };
            format!("{name}{via} {kind}")
        }
        "unit" => {
            let name = if d.flag()? { let n = d.take(4)? + 3; letters(d, n)? } else { letters(d, 4)? };
            format!("{name} {}", FACILITIES[d.take(3)? as usize])
        }
        "freq" => match d.take(2)? {
            0 => format!("{} KHZ", d.take(15)? + 2850),
            1 => format!("{:.3} MHZ", (d.take(15)? + 117_000) as f64 / 1e3),
            2 => format!("{:.3} MHZ", (d.take(18)? + 225_000) as f64 / 1e3),
            // the number of a telephone in a satellite's network
            _ => {
                let number: Option<String> = (0..12).map(|_| d.take(4).map(|c| if c == 0 { ' ' } else { (b'0' + c as u8 - 1) as char })).collect();
                format!("SATCOM {}", number?.trim())
            }
        },
        "code" => format!("{:04o}", d.take(12)?),
        "atis" => letters(d, 1)?,
        "error" => ERRORS.get(d.take(5)? as usize).unwrap_or(&"RESERVED").to_string(),
        "place" => letters(d, 4)?,
        "table" => if d.flag()? { "LABEL B" } else { "LABEL A" }.to_string(),
        "text" => { let n = d.take(8)? + 1; letters(d, n)? }
        "qnh" => if d.flag()? { format!("{:.1} HPA", (d.take(13)? + 7500) as f32 / 10.0) } else { format!("{:.2} INHG", (d.take(10)? + 2200) as f32 / 100.0) },
        "souls" => (d.take(10)? + 1).to_string(),
        "version" => d.take(4)?.to_string(),
        "tofrom" => if d.flag()? { "FROM" } else { "TO" }.to_string(),
        "report" => position_report(d, report)?,
        // a route is a list of forty kinds of things, and nothing after it could be read
        _ => return None,
    })
}

fn letters(d: &mut Bits, n: u32) -> Option<String> {
    (0..n).map(|_| d.take(7).map(|c| if (0x20..0x7F).contains(&c) { c as u8 as char } else { ' ' })).collect()
}

/// A name whose length comes first, less one, in `bits`.
fn short(d: &mut Bits, bits: usize) -> Option<String> {
    let n = d.take(bits)? + 1;
    letters(d, n)
}

/// As it is said, and in feet.
fn altitude(d: &mut Bits) -> Option<(String, i32)> {
    let feet = |m: u32| (m as f64 / 0.3048).round() as i32;
    let flight = |v: u32, low: &str| (format!("{v} FT{low}"), v as i32);
    let metres = |v: u32, low: &str| (format!("{v} M{low}"), feet(v));
    Some(match d.take(3)? {
        0 => flight(d.take(12)? * 10, ""),
        1 => metres(d.take(14)?, ""),
        2 => flight(d.take(12)? * 10, " QFE"),
        3 => metres(d.take(13)?, " QFE"),
        4 => flight(d.take(18)?, " GNSS"),
        5 => metres(d.take(16)?, " GNSS"),
        6 => { let v = d.take(10)? + 30; (format!("FL{v:03}"), v as i32 * 100) }
        _ => { let v = (d.take(11)? + 100) * 10; (format!("{v} M STANDARD"), feet(v)) }
    })
}

/// As it is said, and in seconds past the hour.
fn time(d: &mut Bits) -> Option<(String, f64)> {
    let (h, m) = (d.take(5)?, d.take(6)?);
    Some((format!("{h:02}{m:02}Z"), m as f64 * 60.0))
}

fn degrees(d: &mut Bits) -> Option<(String, f32)> {
    let true_north = d.flag()?;
    let v = d.take(9)? + 1;
    Some((format!("{v:03}°{}", if true_north { " TRUE" } else { "" }), v as f32))
}

fn distance(d: &mut Bits) -> Option<String> {
    Some(if d.flag()? { format!("{} KM", d.take(10)? + 1) } else { format!("{:.1} NM", d.take(14)? as f32 / 10.0) })
}

/// Feet a minute besides the words.
fn climb(d: &mut Bits) -> Option<(String, i32)> {
    Some(if d.flag()? {
        let v = d.take(8)? * 10;
        (format!("{v} M/MIN"), (v as f64 / 0.3048).round() as i32)
    } else {
        let v = d.take(6)? * 100;
        (format!("{v} FT/MIN"), v as i32)
    })
}

/// Degrees of latitude or longitude, and as they are said.
fn angle(d: &mut Bits, bits: usize, sides: [char; 2]) -> Option<(String, f64)> {
    let fine = d.flag()?;
    let deg = d.take(bits)?;
    let tenths = if fine { d.take(10)? } else { 0 };
    let side = d.take(1)? as usize;
    let v = deg as f64 + tenths as f64 / 600.0;
    let w = bits - 5;
    let said = if fine { format!("{deg:0w$}{:04.1}{}", tenths as f32 / 10.0, sides[side]) } else { format!("{deg:0w$}{}", sides[side]) };
    Some((said, if side == 1 { -v } else { v }))
}

fn coordinates(d: &mut Bits) -> Option<(String, [f64; 2])> {
    let (lat, y) = angle(d, 7, ['N', 'S'])?;
    let (lon, x) = angle(d, 8, ['E', 'W'])?;
    Some((lat + &lon, [y, x]))
}

/// A place by its name, and by its latitude and longitude where it is given that way.
fn position(d: &mut Bits) -> Option<(String, Option<[f64; 2]>)> {
    Some(match d.take(3)? {
        0 => (short(d, 3)?, None),
        1 => (short(d, 2)?, None),
        2 => (letters(d, 4)?, None),
        3 => coordinates(d).map(|(s, p)| (s, Some(p)))?,
        4 => {
            let placed = d.flag()?;
            let name = short(d, 3)?;
            if placed {
                coordinates(d)?;
            }
            let bearing = degrees(d)?.0;
            (format!("{} {bearing} FROM {name}", distance(d)?), None)
        }
        _ => return None,
    })
}

/// Where the aircraft is and goes, in one element; into `report` too when it gives its place by coordinates.
fn position_report(d: &mut Bits, report: &mut Option<Report>) -> Option<String> {
    let has: Vec<bool> = (0..19).map(|_| d.flag()).collect::<Option<_>>()?;
    let mut has = has.into_iter();
    let mut r = Report::default();
    let (here, at) = position(d)?;
    let (when, past_hour_s) = time(d)?;
    let (high, alt_ft) = altitude(d)?;
    let mut said = vec![format!("{here} {when} {high}")];
    let mut next = || has.next().unwrap_or(false);
    if next() {
        let (name, p) = position(d)?;
        r.next.extend(p.map(|p| Point { lat: p[0], lon: p[1], ..Default::default() }));
        said.push(format!("NEXT {name}"));
    }
    if next() {
        *said.last_mut()? += &format!(" {}", time(d)?.0);
    }
    if next() {
        let (name, p) = position(d)?;
        r.next.extend(p.map(|p| Point { lat: p[0], lon: p[1], ..Default::default() }));
        said.push(format!("THEN {name}"));
    }
    if next() {
        said.push(format!("DESTINATION {}", time(d)?.0));
    }
    if next() {
        said.push(format!("FUEL {:02}H{:02}", d.take(5)?, d.take(6)?));
    }
    if next() {
        let c = if d.flag()? { (d.take(8)? as f32 - 105.0 - 32.0) / 1.8 } else { d.take(7)? as f32 - 80.0 };
        r.temp_c = Some(c.round());
        said.push(format!("{c:.0}°C"));
    }
    if next() {
        let way = d.take(9)? + 1;
        let (speed, unit) = if d.flag()? { (d.take(9)?, "KM/H") } else { (d.take(8)?, "KT") };
        r.wind_deg = Some(way as f32);
        r.wind_kt = Some(if unit == "KT" { speed as f32 } else { speed as f32 / 1.852 });
        said.push(format!("WIND {way:03}°/{speed} {unit}"));
    }
    if next() {
        said.push(format!("TURBULENCE {}", ["LIGHT", "MODERATE", "SEVERE"].get(d.take(2)? as usize)?));
    }
    if next() {
        said.push(format!("ICING {}", ["TRACE", "LIGHT", "MODERATE", "SEVERE"][d.take(2)? as usize]));
    }
    if next() {
        said.push(value("speed", d, report)?);
    }
    if next() {
        let kt = (d.take(6)? + 7) * 10;
        r.ground_kt = Some(kt as f32);
        said.push(format!("{kt} KT GROUND SPEED"));
    }
    if next() {
        let down = d.flag()?;
        let (rate, fpm) = climb(d)?;
        r.climb_fpm = Some(if down { -fpm } else { fpm });
        said.push(format!("{} {rate}", if down { "DESCENDING" } else { "CLIMBING" }));
    }
    if next() {
        let (track, deg) = degrees(d)?;
        r.track_deg = Some(deg);
        said.push(format!("TRACK {track}"));
    }
    if next() {
        said.push(format!("HEADING {}", degrees(d)?.0));
    }
    if next() {
        said.push(format!("{} OFF ROUTE", distance(d)?));
    }
    if next() {
        said.push(value("text", d, report)?);
    }
    if next() {
        said.push(format!("REPORTED {}", position(d)?.0));
    }
    if next() {
        said.push(time(d)?.0);
    }
    if next() {
        said.push(altitude(d)?.0);
    }
    if let Some([lat, lon]) = at {
        *report = Some(Report { lat, lon, alt_ft, past_hour_s, ..r });
    }
    Some(said.join(", "))
}

// ---------- synthetic ----------

/// Fields of a synthetic message, packed as `Bits` reads them.
#[derive(Default)]
pub struct Pack(Vec<bool>);

impl Pack {
    pub fn put(mut self, v: i64, n: usize) -> Self {
        self.0.extend((0..n).rev().map(|i| v >> i & 1 == 1));
        self
    }
    /// Half a turn is 180°.
    fn turn(self, deg: f64, n: usize) -> Self {
        self.put((deg / 180.0 * (1u32 << (n - 1)) as f64).round() as i64, n)
    }
    pub fn text(self, s: &str) -> Self {
        s.bytes().fold(self, |p, c| p.put(c as i64, 7))
    }
    pub fn octets(self) -> Vec<u8> {
        self.0.chunks(8).map(|c| c.iter().enumerate().fold(0, |v, (i, &b)| v | (b as u8) << (7 - i))).collect()
    }
}

/// The text of a message to or from `reg`, its CRC added.
pub fn wrap(station: &str, what: &str, reg: &str, body: &[u8]) -> String {
    let reg = format!("{reg:.>7}");
    let sum = !crc(what.bytes().chain(reg.bytes()).chain(body.iter().copied()));
    let hex: String = body.iter().copied().chain(sum.to_be_bytes()).map(|b| format!("{b:02X}")).collect();
    format!("/{station}.{what}{reg}{hex}")
}

/// The octets of an ADS-C report that says all of `r`.
pub fn adsc_report(r: &Report) -> Vec<u8> {
    let place = |p: Pack, lat: f64, lon: f64, alt_ft: i32| p.turn(lat, 21).turn(lon, 21).put(alt_ft as i64 / 4, 16);
    let mut b = vec![if r.emergency { 9 } else { 7 }];
    b.extend(place(Pack::default(), r.lat, r.lon, r.alt_ft).put((r.past_hour_s * 8.0) as i64, 15).put(0x7F, 7).octets());
    if let [one, two] = r.next[..] {
        b.push(13);
        let p = place(Pack::default(), one.lat, one.lon, one.alt_ft.unwrap_or(0)).put(one.in_s.unwrap_or(0) as i64, 14);
        b.extend(place(p, two.lat, two.lon, two.alt_ft.unwrap_or(0)).octets());
    }
    if let (Some(track), Some(kt)) = (r.track_deg, r.ground_kt) {
        b.push(14);
        b.extend(Pack::default().put(0, 1).turn(track as f64, 12).put((kt * 2.0) as i64, 13).put(r.climb_fpm.unwrap_or(0) as i64 / 16, 12).octets());
    }
    if let (Some(deg), Some(kt), Some(c)) = (r.wind_deg, r.wind_kt, r.temp_c) {
        b.push(16);
        b.extend(Pack::default().put((kt * 2.0) as i64, 9).put(0, 1).turn(deg as f64, 9).put((c * 4.0) as i64, 12).octets());
    }
    if let Some(icao) = r.icao.as_ref().and_then(|a| u32::from_str_radix(a, 16).ok()) {
        b.push(17);
        b.extend(&icao.to_be_bytes()[1..]);
    }
    if let Some(flight) = &r.flight {
        b.push(12);
        b.extend(format!("{flight:<8}").bytes().fold(Pack::default(), |p, c| p.put((c & 0x3F) as i64, 6)).octets());
    }
    b
}

/// The opening of a CPDLC message number `n` sent at `hms`, `more` elements after the first.
pub fn cpdlc_start(n: i64, hms: [i64; 3], more: bool) -> Pack {
    Pack::default().put(more as i64, 1).put(0, 1).put(1, 1).put(n, 6).put(hms[0], 5).put(hms[1], 6).put(hms[2], 6)
}

/// What a made-up flight tells air traffic control, for the demos: by turns where it is and a request. Label and text.
pub fn demo(turn: i64, reg: &str, flight: &str, lat: f64, lon: f64) -> (&'static str, String) {
    if turn % 2 == 1 {
        // REQUEST CLIMB TO [alt], DUE TO AIRCRAFT PERFORMANCE
        let p = cpdlc_start(turn % 64, [10, turn % 60, 0], true).put(9, 8).put(6, 3).put(380 - 30, 10).put(0, 2).put(66, 8);
        return ("BA", wrap("XXXCAYA", "AT1", reg, &p.octets()));
    }
    let on = Report {
        lat,
        lon,
        alt_ft: 36_000,
        past_hour_s: (turn % 60) as f64 * 60.0,
        flight: Some(flight.into()),
        track_deg: Some(272.0),
        ground_kt: Some(452.0),
        wind_deg: Some(290.0),
        wind_kt: Some(88.0),
        temp_c: Some(-54.0),
        next: vec![Point { lat, lon: lon - 10.0, alt_ft: Some(36_000), in_s: Some(1800) }, Point { lat, lon: lon - 20.0, alt_ft: Some(36_000), in_s: None }],
        ..Default::default()
    };
    ("B6", wrap("XXXCAYA", "ADS", reg, &adsc_report(&on)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flying() -> Report {
        Report {
            lat: 52.41,
            lon: -24.08,
            alt_ft: 36_000,
            past_hour_s: 1234.5,
            emergency: false,
            flight: Some("XX0815".into()),
            icao: Some("abc001".into()),
            track_deg: Some(271.3),
            ground_kt: Some(452.0),
            climb_fpm: Some(-320),
            mach: None,
            wind_deg: Some(290.4),
            wind_kt: Some(88.5),
            temp_c: Some(-54.25),
            next: vec![
                Point { lat: 53.0, lon: -30.0, alt_ft: Some(36_000), in_s: Some(1830) },
                Point { lat: 53.5, lon: -40.0, alt_ft: Some(38_000), in_s: None },
            ],
        }
    }

    #[test]
    fn a_report_of_a_position_with_everything_in_it() {
        let sent = flying();
        let text = wrap("XXXCAYA", "ADS", "EI-XYZ", &adsc_report(&sent));
        assert!(text.starts_with("/XXXCAYA.ADS.EI-XYZ07"), "{text}");
        let got = parse(&text, true).unwrap();
        assert_eq!((got.station.as_str(), got.kind), ("XXXCAYA", "report"));
        let r = got.report.unwrap();
        assert!((r.lat - sent.lat).abs() < 1e-4 && (r.lon - sent.lon).abs() < 1e-4);
        assert_eq!((r.alt_ft, r.past_hour_s, r.climb_fpm), (36_000, 1234.5, Some(-320)));
        assert_eq!((r.flight.as_deref(), r.icao.as_deref()), (Some("XX0815"), Some("abc001")));
        assert!((r.track_deg.unwrap() - 271.3).abs() < 0.05 && (r.wind_deg.unwrap() - 290.4).abs() < 0.4);
        assert_eq!((r.ground_kt, r.wind_kt, r.temp_c), (Some(452.0), Some(88.5), Some(-54.25)));
        assert_eq!(r.next.len(), 2);
        assert_eq!((r.next[0].in_s, r.next[1].in_s, r.next[1].alt_ft), (Some(1830), None, Some(38_000)));
        assert!((r.next[1].lon + 40.0).abs() < 1e-3);
        // as the media advisory of label H1 puts it: a sublabel before it
        assert_eq!(parse(&format!("#M1B/B6 {}", &text[1..]), true).unwrap().report.unwrap().lat, r.lat);
    }

    #[test]
    fn groups_that_say_no_place_are_stepped_over() {
        // an acknowledgement, a refusal with its reason, a list of what isn't there, then the report
        let mut b = vec![3, 1, 4, 2, 1, 9, 5, 3, 2, 22, 0x03, 0x12, 0x30, 23, 0x80];
        b.extend(adsc_report(&flying()));
        assert!(parse(&wrap("XXXX", "ADS", "G-ABCD", &b), true).unwrap().report.is_some());
        let only = parse(&wrap("XXXX", "ADS", "G-ABCD", &[3, 1]), true).unwrap();
        assert_eq!((only.kind, only.report), ("adsc", None));
        let asked = parse(&wrap("XXXX", "ADS", "G-ABCD", &[7, 1, 11, 0x8F]), false).unwrap();
        assert_eq!(asked.kind, "contract");
    }

    #[test]
    fn a_wrong_digit_or_another_aircraft_is_nothing() {
        let text = wrap("XXXCAYA", "ADS", "EI-XYZ", &adsc_report(&flying()));
        for i in 21..text.len() {
            let mut t = text.clone().into_bytes();
            t[i] = if t[i] == b'0' { b'1' } else { b'0' };
            assert!(parse(std::str::from_utf8(&t).unwrap(), true).is_none(), "digit {i}");
        }
        assert!(parse(&text.replace("EI-XYZ", "EI-XYY"), true).is_none());
        for other in ["", "#DFB/PER/FUEL 9.8 ETA 1932", "/XXXCAYA.ADS", "/XXXCAYA.ADS.EI-XYZ", "A.ADS.EI-XYZ0700"] {
            assert!(parse(other, true).is_none(), "{other}");
        }
    }

    #[test]
    fn the_controller_fills_in_the_blanks() {
        let says = |p: Pack| parse(&wrap("XXXCAYA", "AT1", "EI-XYZ", &p.octets()), false).unwrap().says;
        // AT [pos] CONTACT [unit] [freq]
        let p = cpdlc_start(3, [20, 7, 21], false).put(118, 8).put(0, 3).put(4, 3).text("ABCDE").put(1, 1).put(3, 4).text("NOWHER").put(7, 3);
        assert_eq!(says(p.put(1, 2).put(128_100 - 117_000, 15)), ["AT ABCDE CONTACT NOWHER CONTROL 128.100 MHZ"]);
        // CLIMB TO REACH [alt] BY [time], REPORT LEVEL [alt], and words of their own
        let p = cpdlc_start(4, [9, 0, 0], true).put(26, 8).put(6, 3).put(380 - 30, 10).put(9, 5).put(41, 6).put(1, 2);
        let p = p.put(129, 8).put(6, 3).put(380 - 30, 10).put(169, 8).put(9, 8).text("DUE TO WX!");
        assert_eq!(says(p), ["CLIMB TO REACH FL380 BY 0941Z", "REPORT LEVEL FL380", "DUE TO WX!"]);
        // CLEARED TO DEVIATE UP TO [off] OF ROUTE, SQUAWK [code]
        let p = cpdlc_start(5, [9, 1, 0], true).put(82, 8).put(0, 1).put(19, 7).put(0, 4).put(0, 2).put(123, 8).put(0o2215, 12);
        assert_eq!(says(p), ["CLEARED TO DEVIATE UP TO 20 NM LEFT OF ROUTE", "SQUAWK 2215"]);
        // a route ends what can be read
        let p = cpdlc_start(6, [9, 2, 0], true).put(79, 8).put(2, 3).text("XXXX").put(12345, 40);
        assert_eq!(says(p), ["CLEARED TO XXXX VIA …"]);
    }

    #[test]
    fn a_position_report_in_words_is_a_report_too() {
        let place = |p: Pack, lat: i64, lon: i64| p.put(3, 3).put(1, 1).put(lat, 7).put(300, 10).put(0, 1).put(0, 1).put(lon, 8).put(1, 1);
        // of the nineteen that may be missing: next and its time, the one after, temperature, wind
        let p = cpdlc_start(7, [14, 21, 0], false).put(48, 8).put(0b1110011 << 12, 19);
        let p = place(p, 52, 20).put(14, 5).put(20, 6).put(6, 3).put(360 - 30, 10);
        let p = place(place(p, 53, 30).put(15, 5).put(2, 6), 54, 40);
        let p = p.put(0, 1).put(80 - 54, 7).put(289, 9).put(0, 1).put(85, 8);
        let got = parse(&wrap("XXXX", "AT1", "G-ABCD", &p.octets()), true).unwrap();
        assert_eq!(got.says, ["POSITION REPORT 5230.0N020W 1420Z FL360, NEXT 5330.0N030W 1502Z, THEN 5430.0N040W, -54°C, WIND 290°/85 KT"]);
        let r = got.report.unwrap();
        assert_eq!((r.lat, r.lon, r.alt_ft, r.past_hour_s), (52.5, -20.0, 36_000, 1200.0));
        assert_eq!((r.next.len(), r.temp_c, r.wind_kt), (2, Some(-54.0), Some(85.0)));
    }

    #[test]
    fn every_phrase_has_its_number() {
        assert_eq!((UP.split('|').count(), DOWN.split('|').count()), (183, 81));
        assert_eq!((UP.split('|').nth(100), UP.split('|').nth(160)), (Some("AT [time] EXPECT [speed]"), Some("NEXT DATA AUTHORITY [place]")));
        assert_eq!((DOWN.split('|').nth(48), DOWN.split('|').nth(67)), (Some("POSITION REPORT [report]"), Some("[text]")));
    }
}
