//! Text that is sent as sound, written down while it is listened to: radioteletype, Morse and more, each by its own
//! decoder, all of them at once.

use serde::Serialize;

use crate::{morse, rtty};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Text {
    pub id: u32,
    /// "rtty" or "morse".
    pub kind: &'static str,
    /// Symbols a second. In Morse a symbol is a dot, and 1.2 words a minute make one a second.
    pub baud: f64,
    /// How far apart the tones are, by the usual number; 0 when there is only one.
    pub shift_hz: f64,
    /// Where it is in the sound: the tone, or the middle between two.
    pub middle_hz: f64,
    /// `*` for a letter that was not clear.
    pub text: String,
    pub lost: u32,
    /// How long ago it began.
    pub age_s: f64,
    /// More may come.
    pub open: bool,
}

/// All that may be written in one sound.
pub struct Writer {
    rtty: rtty::Decoder,
    morse: morse::Decoder,
}

impl Writer {
    pub fn new(fs: f64) -> Writer {
        Writer { rtty: rtty::Decoder::new(fs), morse: morse::Decoder::new(fs) }
    }

    pub fn push(&mut self, sound: &[f32]) {
        self.rtty.push(sound);
        self.morse.push(sound);
    }

    /// The texts that have ended since the last call, and with `coming` those that are coming in, as they stand.
    pub fn take(&mut self, coming: bool) -> Vec<Text> {
        let ended = std::iter::from_fn(|| self.rtty.take()).collect::<Vec<_>>().into_iter().chain(self.morse.take());
        let mut out: Vec<Text> = ended.collect();
        if coming {
            out.extend(self.rtty.text());
            out.extend(self.morse.texts());
        }
        // each decoder counts its own
        out.iter_mut().for_each(|t| t.id = 4 * t.id + u32::from(t.kind == "morse"));
        out
    }

    /// The listening is over: so are the texts.
    pub fn end(&mut self) {
        self.rtty.end();
        self.morse.end();
    }
}
