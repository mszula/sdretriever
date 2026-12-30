//! A receiver for listening by hand: narrow FM, AM, upper and lower sideband, CW. The channel is moved to zero,
//! brought to about 48 kS/s, filtered to the chosen bandwidth and demodulated to audio at half that rate, with
//! automatic gain and a squelch. (Broadcast FM keeps its own path in fm.rs, with stereo pilot, de-emphasis and RDS.)

use rustfft::num_complex::Complex32;

use crate::filter::{ComplexDecimator, RealDecimator, lowpass};
use crate::fm::Mixer;

/// The rate the channel is filtered at (the exact one is `fs` over a whole number).
const IF_TARGET: f64 = 48_000.0;

/// When the speaker stays silent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Squelch {
    Off,
    /// Open while the channel's power density is 6 dB over the band beside it (as the AM listener).
    Auto,
    /// Open while the channel's power is over this many dB full scale.
    Level(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Nfm,
    Am,
    Usb,
    Lsb,
    Cw,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        Some(match s {
            "nfm" => Mode::Nfm,
            "am" => Mode::Am,
            "usb" => Mode::Usb,
            "lsb" => Mode::Lsb,
            "cw" => Mode::Cw,
            _ => return None,
        })
    }
}

/// Pitch in the speaker of a CW station on the dial's frequency, Hz.
const CW_PITCH: f64 = 700.0;

pub struct Receiver {
    mode: Mode,
    mixer: Mixer,
    to_if: Vec<ComplexDecimator>,
    /// Channel filter at the IF rate (complex, around zero after the sideband shift).
    channel: ComplexDecimator,
    /// For USB/LSB/CW: the passband's centre, Hz (positive for USB and CW, negative for LSB).
    shift_hz: f64,
    shift_in: Mixer,
    shift_out: Mixer,
    to_audio: RealDecimator,
    pub if_rate: f64,
    pub audio_rate: f64,
    bandwidth: f64,
    prev: Complex32,
    dc: f32,
    agc: f32,
    squelch: Squelch,
    /// Smoothed power in the channel and in everything the decimation left (±0.42 of the IF rate).
    power: f32,
    wide: f32,
    open: bool,
    /// Samples still muted while the filters and averages settle.
    warmup: usize,
    nfm_scale: f32,
    buf: Vec<Complex32>,
    buf2: Vec<Complex32>,
    audio: Vec<f32>,
}

/// Decimation of `fs` to about 48 kS/s, in stages of at most 10, each with its own anti-alias filter; and the exact rate.
pub(crate) fn to_if(fs: f64) -> (Vec<ComplexDecimator>, f64) {
    let mut d = (fs / IF_TARGET).round().max(1.0) as usize;
    let mut stages = Vec::new();
    let mut rate = fs;
    while d > 1 {
        let k = (2..=10).rev().find(|k| d % k == 0).unwrap_or(d);
        let out = rate / k as f64;
        stages.push(ComplexDecimator::new(lowpass(8 * k + 1, out * 0.42, rate), k));
        rate = out;
        d /= k;
    }
    (stages, rate)
}

impl Receiver {
    /// `offset_hz`: the channel relative to the tuned frequency; `bandwidth_hz`: the channel width (NFM 12.5 kHz,
    /// AM 8 kHz, SSB 2.7 kHz, CW 500 Hz).
    pub fn new(fs: f64, offset_hz: f64, mode: Mode, bandwidth_hz: f64, squelch: Squelch) -> Self {
        let (stages, if_rate) = to_if(fs);
        let bw = bandwidth_hz.clamp(100.0, if_rate * 0.8);
        let shift_hz = match mode {
            Mode::Usb => 300.0 + bw / 2.0,
            Mode::Lsb => -(300.0 + bw / 2.0),
            Mode::Cw => CW_PITCH,
            _ => 0.0,
        };
        // the dial shows where the station is, so what is mixed down to zero is a tone's pitch below it
        let offset_hz = if mode == Mode::Cw { offset_hz - CW_PITCH } else { offset_hz };
        Self {
            mode,
            mixer: Mixer::new(offset_hz, fs),
            to_if: stages,
            channel: ComplexDecimator::new(lowpass(255, bw / 2.0, if_rate), 1),
            shift_hz,
            shift_in: Mixer::new(shift_hz, if_rate),
            shift_out: Mixer::new(-shift_hz, if_rate),
            to_audio: RealDecimator::new(lowpass(63, 5_000.0_f64.min(bw).min(if_rate * 0.22), if_rate), 2),
            if_rate,
            audio_rate: if_rate / 2.0,
            bandwidth: bw,
            prev: Complex32::new(1.0, 0.0),
            dc: 0.0,
            agc: 1e-3,
            squelch,
            power: 0.0,
            wide: 0.0,
            open: false,
            warmup: (if_rate * 0.1) as usize,
            nfm_scale: (1.0 / (2.0 * std::f64::consts::PI * (bw / 2.5).clamp(1_000.0, 10_000.0) / if_rate)) as f32,
            buf: Vec::new(),
            buf2: Vec::new(),
            audio: Vec::new(),
        }
    }

    pub fn set_squelch(&mut self, squelch: Squelch) {
        self.squelch = squelch;
    }

    /// Whether the squelch let the last audio through.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Channel power, dBFS (smoothed).
    pub fn power_db(&self) -> f32 {
        10.0 * self.power.max(1e-12).log10()
    }

    /// The last samples at the IF rate before the channel filter (±0.42 of that rate; in the sideband modes shifted
    /// by the passband's centre), for a decoder that needs a wider channel than the one listened to.
    pub fn if_samples(&self) -> &[Complex32] {
        &self.buf
    }

    /// What 1 of NFM's audio is, in Hz of the carrier's swing.
    pub fn nfm_hz(&self) -> f64 {
        self.if_rate / (2.0 * std::f64::consts::PI * self.nfm_scale as f64)
    }

    /// IQ in, audio at 24 kHz out.
    pub fn process(&mut self, iq: &[Complex32]) -> Vec<f32> {
        self.buf.clear();
        self.buf.extend_from_slice(iq);
        self.mixer.process(&mut self.buf);
        for st in self.to_if.iter_mut() {
            self.buf2.clear();
            st.process(&self.buf, &mut self.buf2);
            std::mem::swap(&mut self.buf, &mut self.buf2);
        }
        // power of all that is left (for the automatic squelch), before the sideband shift
        let k_sq = 1.0 - (-1.0 / (0.02 * self.if_rate as f32)).exp();
        let wide: Vec<f32> = self.buf.iter().map(|v| v.norm_sqr()).collect();
        // the sideband (or CW's tone) to zero, the channel filter around it, then back
        if self.shift_hz != 0.0 {
            self.shift_in.process(&mut self.buf);
        }
        self.buf2.clear();
        self.channel.process(&self.buf, &mut self.buf2);
        if self.shift_hz != 0.0 {
            self.shift_out.process(&mut self.buf2);
        }
        let k_dc = 1.0 - (-1.0 / (0.02 * self.if_rate as f32)).exp();
        // the channel's share of the ±0.42·IF the decimation keeps; the rest is the band beside it
        let (bw_in, bw_beside) = (self.bandwidth as f32, (0.84 * self.if_rate - self.bandwidth).max(1e3) as f32);
        self.audio.clear();
        let mut gate = Vec::with_capacity(self.buf2.len());
        for (&v, &w) in self.buf2.iter().zip(&wide) {
            let p = v.norm_sqr();
            self.power += k_sq * (p - self.power);
            self.wide += k_sq * (w - self.wide);
            let open = if self.warmup > 0 {
                self.warmup -= 1;
                false
            } else {
                match self.squelch {
                    Squelch::Off => true,
                    Squelch::Auto => self.power / bw_in > 4.0 * (self.wide - self.power).max(0.0) / bw_beside,
                    Squelch::Level(t) => self.power_db() >= t,
                }
            };
            gate.push(open);
            let s = match self.mode {
                Mode::Nfm => {
                    let d = (v * self.prev.conj()).arg() * self.nfm_scale;
                    self.prev = v;
                    d
                }
                Mode::Am => {
                    let e = v.norm();
                    self.dc += k_dc * (e - self.dc);
                    e - self.dc
                }
                // only one sideband is left in the channel, so the real part is the audio
                Mode::Usb | Mode::Lsb | Mode::Cw => v.re,
            };
            self.audio.push(s);
        }
        let mut out = Vec::with_capacity(self.audio.len() / 2 + 1);
        self.to_audio.process(&self.audio, &mut out);
        // automatic gain: fast attack, slow release (NFM's level is set by deviation and needs none)
        let rate = self.audio_rate as f32;
        let (attack, release) = (1.0 - (-1.0 / (0.005 * rate)).exp(), 1.0 - (-1.0 / (0.8 * rate)).exp());
        for (i, s) in out.iter_mut().enumerate() {
            let open = gate.get(2 * i).copied().unwrap_or(self.open);
            if self.mode != Mode::Nfm && open {
                let a = s.abs();
                self.agc += if a > self.agc { attack } else { release } * (a - self.agc);
                *s *= 0.3 / self.agc.max(1e-6);
            }
            *s = if open { s.clamp(-1.0, 1.0) } else { 0.0 };
        }
        self.open = gate.last().copied().unwrap_or(self.open);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_rms(audio: &[f32], f: f64, rate: f64) -> f32 {
        // amplitude of one frequency by correlation
        let (mut c, mut s) = (0f64, 0f64);
        for (i, &v) in audio.iter().enumerate() {
            let ph = 2.0 * std::f64::consts::PI * f * i as f64 / rate;
            c += v as f64 * ph.cos();
            s += v as f64 * ph.sin();
        }
        ((c * c + s * s).sqrt() / audio.len() as f64) as f32
    }

    fn noise(n: usize, level: f32, seed: u64) -> Vec<Complex32> {
        let mut st = seed;
        let mut u = || {
            st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((st >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        (0..n).map(|_| Complex32::new(u(), u()) * level).collect()
    }

    const FS: f64 = 2.28e6; // what the app listens at: not a multiple of 48 kHz

    #[test]
    fn usb_hears_the_upper_sideband_only() {
        // a carrier-less tone 1 kHz above the dial (USB) and another 1.5 kHz below it (what LSB would hear)
        let dial = 100e3;
        let x: Vec<Complex32> = (0..(FS * 0.5) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                Complex32::from_polar(0.2, (2.0 * std::f64::consts::PI * (dial + 1000.0) * t) as f32)
                    + Complex32::from_polar(0.2, (2.0 * std::f64::consts::PI * (dial - 1500.0) * t) as f32)
            })
            .collect();
        let mut usb = Receiver::new(FS, dial, Mode::Usb, 2700.0, Squelch::Off);
        let a = usb.process(&x);
        let a = &a[a.len() / 2..];
        assert!(tone_rms(a, 1000.0, usb.audio_rate) > 5.0 * tone_rms(a, 1500.0, usb.audio_rate));
        let mut lsb = Receiver::new(FS, dial, Mode::Lsb, 2700.0, Squelch::Off);
        let b = lsb.process(&x);
        let b = &b[b.len() / 2..];
        assert!(tone_rms(b, 1500.0, lsb.audio_rate) > 5.0 * tone_rms(b, 1000.0, lsb.audio_rate));
    }

    #[test]
    fn nfm_recovers_its_tone() {
        let (off, dev, tone) = (-200e3, 3000.0, 800.0);
        let mut ph = 0f64;
        let x: Vec<Complex32> = (0..(FS * 0.5) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                let f = off + dev * (2.0 * std::f64::consts::PI * tone * t).sin();
                ph += 2.0 * std::f64::consts::PI * f / FS;
                Complex32::from_polar(0.3, ph as f32)
            })
            .collect();
        let mut r = Receiver::new(FS, off, Mode::Nfm, 12_500.0, Squelch::Auto);
        let a = r.process(&x);
        assert!(r.is_open());
        let a = &a[a.len() / 2..];
        assert!(tone_rms(a, tone, r.audio_rate) > 0.05, "{}", tone_rms(a, tone, r.audio_rate));
    }

    #[test]
    fn squelch_mutes_noise() {
        let x = noise((FS * 0.3) as usize, 0.01, 1);
        let mut level = Receiver::new(FS, 0.0, Mode::Am, 8000.0, Squelch::Level(-40.0));
        assert!(level.process(&x).iter().all(|v| *v == 0.0), "power {}", level.power_db());
        let mut auto = Receiver::new(FS, 0.0, Mode::Nfm, 12_500.0, Squelch::Auto);
        let a = auto.process(&x);
        let open = a.iter().filter(|v| **v != 0.0).count() as f32 / a.len() as f32;
        assert!(open < 0.02, "open {open}");
    }

    #[test]
    fn auto_squelch_opens_on_a_carrier() {
        let mut x = noise((FS * 0.3) as usize, 0.01, 2);
        for (i, v) in x.iter_mut().enumerate() {
            *v += Complex32::from_polar(0.02, (2.0 * std::f64::consts::PI * 50e3 * i as f64 / FS) as f32);
        }
        let mut r = Receiver::new(FS, 50e3, Mode::Am, 8000.0, Squelch::Auto);
        r.process(&x);
        assert!(r.is_open(), "power {}", r.power_db());
    }

    #[test]
    fn keyed_am_voice_comes_and_goes() {
        // the AM analysis's synthetic voice: carrier on 0–1 s and 2–3 s
        let x = crate::filter::cs8_to_complex(&crate::am::synth_capture(FS, 300e3, 3.0, 1.0, 1.0, 2.0, 3));
        let mut r = Receiver::new(FS, 300e3, Mode::Am, 8000.0, Squelch::Auto);
        let mut audio = Vec::new();
        for c in x.chunks(262_144 / 2) {
            audio.extend(r.process(c));
        }
        let rms = |s: &[f32]| (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
        let n = r.audio_rate as usize;
        // 2.2–2.8 s: carrier on, speech audible; 1.3–1.9 s: carrier off, muted
        assert!(rms(&audio[n * 22 / 10..n * 28 / 10]) > 0.05);
        assert!(rms(&audio[n * 13 / 10..n * 19 / 10]) < 0.01);
    }
}
