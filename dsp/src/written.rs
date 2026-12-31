//! Text that is sent as sound, written down while it is listened to: radioteletype, Morse, PSK31, MFSK and the calls of
//! stations that link themselves (ALE), each by its own decoder, all of them at once.

use serde::Serialize;

use crate::{ale, mfsk, morse, psk31, rtty};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Text {
    pub id: u32,
    /// One of KINDS.
    pub kind: &'static str,
    /// Symbols a second. In Morse a symbol is a dot, and 1.2 words a minute make one a second.
    pub baud: f64,
    /// How far apart the tones are, by the usual number; 0 when there is only one.
    pub shift_hz: f64,
    /// Where it is in the sound: the tone, or the middle between two. Stations of ALE are known by where the dial is, so
    /// with them it is how far off that they are.
    pub middle_hz: f64,
    /// `*` for a letter that was not clear.
    pub text: String,
    pub lost: u32,
    /// How long ago it began.
    pub age_s: f64,
    /// More may come.
    pub open: bool,
}

const KINDS: [&str; 5] = ["rtty", "morse", "psk", "ale", "mfsk"];

/// After this long without a letter a text is over unless its kind takes longer, and at this length another one begins.
const OVER_S: f64 = 20.0;
const LONGEST: usize = 6_000;

/// The part of the characters of a text, in any language with these letters, that are this one: roughly, to tell text from
/// chance.
pub fn how_often(c: char, before: Option<char>) -> f64 {
    match c {
        ' ' if before == Some(' ') => 0.01,
        ' ' => 0.17,
        'e' => 0.1,
        'a' | 'i' | 'n' | 'o' | 'r' | 's' | 't' => 0.055,
        'c' | 'd' | 'h' | 'l' | 'm' | 'u' => 0.03,
        'a'..='z' | '\r' | '\n' => 0.01,
        'A'..='Z' | '0'..='9' => 0.006,
        c if c.is_control() || !c.is_ascii() => 0.000_1,
        _ => 0.002,
    }
}

/// A text that is being written.
pub struct Page {
    pub text: Text,
    began: u64,
    last: u64,
    /// The sound up to here is written: a station that is found again was partly read before.
    pub written: u64,
}

impl Page {
    /// Adds a letter that was sent `at`, None for one that was not clear. One that is written already is passed over, and one
    /// that comes more than `pause` samples after the last one begins a new line.
    pub fn put(&mut self, c: Option<char>, at: u64, pause: f64) {
        if at <= self.written {
            return;
        }
        let text = &mut self.text.text;
        let begins = text.is_empty() || (at - self.written) as f64 > pause;
        if begins && c.is_none_or(char::is_whitespace) {
            return;
        }
        if begins && !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        self.written = at;
        match c {
            None => {
                text.push('*');
                self.text.lost += 1;
            }
            // what was typed wrong is taken back
            Some('\u{8}') => {
                text.pop();
            }
            // lines end with one of these, or with both
            Some('\r' | '\n') if !text.ends_with('\n') => text.push('\n'),
            Some(c) if !c.is_control() => text.push(c),
            Some(_) => (),
        }
    }
}

/// The texts of stations that each have a place of their own in the sound. Times are in samples of it.
pub struct Pages {
    kind: &'static str,
    rate: f64,
    /// Two that are closer than this are one station.
    apart_hz: f64,
    pub over_s: f64,
    open: Vec<Page>,
    done: Vec<Text>,
    next_id: u32,
}

impl Pages {
    pub fn new(kind: &'static str, rate: f64, apart_hz: f64) -> Pages {
        Pages { kind, rate, apart_hz, over_s: OVER_S, open: Vec::new(), done: Vec::new(), next_id: 0 }
    }

    pub fn knows(&self, hz: f64) -> bool {
        self.open.iter().any(|p| (p.text.middle_hz - hz).abs() < self.apart_hz)
    }

    /// The text of the station at `hz`, to be added to; a new one when there is none.
    pub fn of(&mut self, hz: f64, baud: f64, now: u64) -> &mut Page {
        let i = self.open.iter().position(|p| (p.text.middle_hz - hz).abs() < self.apart_hz).unwrap_or_else(|| {
            self.next_id += 1;
            let (id, kind, text) = (self.next_id, self.kind, String::new());
            let text = Text { id, kind, baud, shift_hz: 0.0, middle_hz: hz, text, lost: 0, age_s: 0.0, open: true };
            self.open.push(Page { text, began: now, last: now, written: 0 });
            self.open.len() - 1
        });
        let page = &mut self.open[i];
        (page.last, page.text.baud) = (now, baud);
        page
    }

    /// Ends the texts that are long, and those that nothing is added to.
    pub fn tidy(&mut self, now: u64) {
        let long = self.over_s * self.rate;
        self.close(now, |p| p.text.text.len() > LONGEST || (now - p.last) as f64 > long);
    }

    /// Ends all of them.
    pub fn end(&mut self, now: u64) {
        self.close(now, |_| true);
    }

    fn close(&mut self, now: u64, is_over: impl Fn(&Page) -> bool) {
        let over: Vec<Page> = self.open.extract_if(.., |p| is_over(p)).collect();
        let ended: Vec<Text> = over.iter().map(|p| Text { open: false, ..self.stands(p, now) }).collect();
        self.done.extend(ended);
    }

    /// A text as it stands.
    fn stands(&self, p: &Page, now: u64) -> Text {
        Text { age_s: (now - p.began) as f64 / self.rate, ..p.text.clone() }
    }

    /// The texts that have ended.
    pub fn take(&mut self) -> Vec<Text> {
        std::mem::take(&mut self.done)
    }

    /// Those that are coming in, as they stand.
    pub fn texts(&self, now: u64) -> Vec<Text> {
        self.open.iter().map(|p| self.stands(p, now)).collect()
    }
}

/// All that may be written in one sound.
pub struct Writer {
    /// What is only sent with a sideband of its own.
    sideband: Option<Sideband>,
    mfsk: mfsk::Decoder,
}

struct Sideband {
    rtty: rtty::Decoder,
    morse: morse::Decoder,
    psk: psk31::Decoder,
    ale: ale::Decoder,
}

impl Writer {
    pub fn new(fs: f64) -> Writer {
        let sideband = Sideband { rtty: rtty::Decoder::new(fs), morse: morse::Decoder::new(fs), psk: psk31::Decoder::new(fs), ale: ale::Decoder::new(fs) };
        Writer { sideband: Some(sideband), ..Writer::of_a_broadcast(fs) }
    }

    /// For the sound of a broadcast in AM: only MFSK is sent there, and music has too much that looks like Morse.
    pub fn of_a_broadcast(fs: f64) -> Writer {
        Writer { sideband: None, mfsk: mfsk::Decoder::new(fs) }
    }

    pub fn push(&mut self, sound: &[f32]) {
        self.mfsk.push(sound);
        if let Some(s) = &mut self.sideband {
            s.rtty.push(sound);
            s.morse.push(sound);
            s.psk.push(sound);
            s.ale.push(sound);
        }
    }

    /// The texts that have ended since the last call, and with `coming` those that are coming in, as they stand.
    pub fn take(&mut self, coming: bool) -> Vec<Text> {
        let mut out = self.mfsk.take();
        if coming {
            out.extend(self.mfsk.texts());
        }
        if let Some(s) = &mut self.sideband {
            out.extend(std::iter::from_fn(|| s.rtty.take()));
            out.extend(s.morse.take());
            out.extend(s.psk.take());
            out.extend(s.ale.take());
            if coming {
                out.extend(s.rtty.text());
                out.extend(s.morse.texts());
                out.extend(s.psk.texts());
                out.extend(s.ale.texts());
            }
        }
        // each decoder counts its own
        for t in &mut out {
            let kind = KINDS.iter().position(|k| *k == t.kind).expect("a kind of text");
            t.id = KINDS.len() as u32 * t.id + kind as u32;
        }
        out
    }

    /// The pictures that came between the letters, the last few, and what one of them looks like (RGBA).
    pub fn pictures(&self) -> Vec<mfsk::Picture> {
        self.mfsk.pictures()
    }

    pub fn picture(&self, id: u32) -> Option<Vec<u8>> {
        self.mfsk.picture(id)
    }

    /// The listening is over: so are the texts and the pictures.
    pub fn end(&mut self) {
        self.mfsk.end();
        if let Some(s) = &mut self.sideband {
            s.rtty.end();
            s.morse.end();
            s.psk.end();
            s.ale.end();
        }
    }
}

/// Sounds that nobody writes with, for the tests of every decoder.
#[cfg(test)]
pub(crate) mod sounds {
    use crate::ofdm::synth::Rng;
    use std::f64::consts::TAU;

    pub fn others(fs: f64) -> Vec<(String, Vec<f32>)> {
        const SECONDS: f64 = 40.0;
        let mut g = Rng(9);
        let n = (SECONDS * fs) as usize;
        let sine = |hz: f64, i: usize| (TAU * hz * i as f64 / fs).sin() as f32;
        let voice = |t: f64| {
            let (pitch, mouth) = (130.0 + 25.0 * (TAU * 0.7 * t).sin(), 700.0 + 400.0 * (TAU * 1.9 * t).sin());
            let part = |k: i32| (TAU * pitch * k as f64 * t).sin() / (1.0 + ((k as f64 * pitch - mouth) / 200.0).powi(2));
            (1..20).map(part).sum::<f64>() * (TAU * 2.6 * t).sin().max(0.0)
        };
        let mut out = vec![
            ("noise".to_string(), (0..n).map(|_| 0.2 * g.gauss()).collect()),
            ("a carrier".to_string(), (0..n).map(|i| 0.2 * sine(800.0, i) + 0.02 * g.gauss()).collect()),
            ("a voice".to_string(), (0..n).map(|i| 0.2 * voice(i as f64 / fs) as f32 + 0.01 * g.gauss()).collect()),
        ];
        for each_s in [0.01, 0.016, 0.02, 0.032, 0.06, 0.15] {
            let keys: Vec<bool> = (0..(SECONDS / each_s) as usize + 1).map(|_| g.gauss() > 0.0).collect();
            let on = |i: usize| keys[(i as f64 / fs / each_s) as usize];
            let one = (0..n).map(|i| if on(i) { 0.3 * sine(700.0, i) } else { 0.0 } + 0.01 * g.gauss()).collect();
            out.push((format!("a tone that comes and goes, {each_s} s"), one));
            for apart in [31.25, 85.0, 170.0] {
                let mut turned = 0.0;
                let two = (0..n).map(|i| {
                    turned += TAU * (1_500.0 + if on(i) { 0.5 } else { -0.5 } * apart) / fs;
                    0.3 * turned.sin() as f32 + 0.02 * g.gauss()
                });
                out.push((format!("two tones {apart} Hz apart, {each_s} s"), two.collect()));
            }
        }
        for baud in [31.25, 62.5] {
            let mut data = crate::psk31::Sender::of((0..4_000).map(|_| g.gauss() > 0.0).collect(), baud, fs);
            let one = data.next(n).into_iter().enumerate().map(|(i, v)| 0.3 * v * sine(1_100.0, i) + 0.02 * g.gauss());
            out.push((format!("a phase that turns by chance, {baud} Bd"), one.collect()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::Rng;
    use std::f64::consts::TAU;

    const FS: f64 = 24_000.0;

    #[test]
    fn everybody_is_read_once_by_the_right_decoder() {
        let n = (50.0 * FS) as usize;
        let mut g = Rng(4);
        let mut x: Vec<f32> = (0..n).map(|_| 0.01 * g.gauss()).collect();
        let mut teletype = rtty::Sender::new("CQ CQ DE Q0TEST Q0TEST\nNAME IS MAX, WX SUNNY\n", 45.45, 2_210.0, 2_040.0, FS);
        let mut add = |hz: f64, strength: Vec<f32>| {
            x.iter_mut().zip(strength).enumerate().for_each(|(i, (x, s))| *x += 0.1 * s * (TAU * hz * i as f64 / FS).sin() as f32);
        };
        add(600.0, morse::Sender::new("CQ CQ DE Q1TEST Q1TEST K ", 20.0, FS, 0.0, || 0.0).next(n));
        add(900.0, psk31::Sender::new("CQ CQ de Q2TEST Q2TEST pse k\r\n", 31.25, FS).next(n));
        add(1_300.0, psk31::Sender::new("CQ CQ de Q3TEST Q3TEST pse k\r\n", 62.5, FS).next(n));
        x.iter_mut().zip(teletype.next(n)).for_each(|(x, phase)| *x += 0.1 * phase.sin() as f32);
        // stations that link themselves take the whole sideband, so they come after the others
        let mut link = ale::Sender::new(&["Q4TEST>Q5TEST", "Q5TEST>Q4TEST"], 6, 1.5, FS);
        x.extend(link.next(20 * FS as usize, 0.0).iter().map(|p| p.map_or(0.0, |p| 0.1 * p.sin() as f32) + 0.01 * g.gauss()));
        // and so does MFSK, which has a text to itself
        let mut tones = mfsk::Sender::new(1_700.0, FS).pause(3.0).say(mfsk::mode_of("MFSK32").unwrap(), "CQ CQ de Q6TEST Q6TEST pse k").pause(3.0);
        x.extend(tones.next((tones.seconds() * FS) as usize).iter().map(|p| p.map_or(0.0, |p| 0.1 * p.sin() as f32) + 0.01 * g.gauss()));
        let mut writer = Writer::new(FS);
        x.chunks(4_800).for_each(|part| writer.push(part));
        writer.end();
        let mut got = writer.take(true);
        got.sort_by(|a, b| a.middle_hz.total_cmp(&b.middle_hz));
        let short: Vec<_> = got.iter().map(|t| (t.kind, t.middle_hz.round(), t.open)).collect();
        assert_eq!(short, [("ale", 0.0, false), ("morse", 600.0, false), ("psk", 900.0, false), ("psk", 1_300.0, false), ("mfsk", 1_700.0, false), ("rtty", 2_125.0, false)], "{got:?}");
        for (t, call) in got.iter().zip(["TO Q5TEST, THIS IS Q4TEST\nTO Q4TEST, THIS IS Q5TEST", "Q1TEST Q1TEST", "Q2TEST Q2TEST", "Q3TEST Q3TEST", "Q6TEST Q6TEST", "Q0TEST Q0TEST"]) {
            assert!(t.text.contains(call), "{t:?}");
        }
        assert!(got.iter().all(|t| got.iter().filter(|o| o.id == t.id).count() == 1));
    }
}
