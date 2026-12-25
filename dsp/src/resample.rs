//! Sample rates for radios that have only the few their firmware lists (Airspy): float IQ streamed in at one of those,
//! IQ out at the rate a decoder or a capture asked for. A polyphase filter by the exact ratio of the two, so a stream
//! of any length neither drifts nor loses a sample, and the pieces it comes in make no difference.

use crate::filter::kaiser;

/// Flat, and free of what folds back, up to this fraction of the lower of the two rates on each side of the centre.
/// The filter falls from there to as far past half the rate, so only the edges beyond it are spoiled.
pub const PASS: f64 = 0.45;
/// How far down everything is that would fold into the band or appear beside it, dB.
const STOP_DB: f64 = 80.0;
/// Taps come in fours: a SIMD register of them.
const LANES: usize = 4;

pub struct Resampler {
    /// Output samples per `down` input samples.
    up: usize,
    down: usize,
    taps: usize,
    /// A row of `taps` for each of the `up` places an output sample can fall between two input ones, in the order of
    /// the samples they meet.
    rows: Vec<f32>,
    /// Input samples still needed, I and Q apart.
    i: Vec<f32>,
    q: Vec<f32>,
    /// The next output sample: the first input sample its filter meets, and its row.
    at: usize,
    row: usize,
}

/// The most rows a filter gets. The radios' rates need a few hundred at most, but a recording may come at any rate.
const MAX_UP: u64 = 10_000;

/// `to`/`from` in lowest terms. The rates are whole numbers of hertz or simple fractions of one (GSM's 13/6 MHz). Where
/// that takes more than MAX_UP rows, the nearest ratio that does not: it is off by 50 millionths at the worst, as much as
/// the clock of a cheap radio.
fn ratio(from: f64, to: f64) -> (usize, usize) {
    fn gcd(a: u64, b: u64) -> u64 {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let whole = |x: f64| (x - x.round()).abs() < 1e-3;
    let d = (1..=100).map(f64::from).find(|d| whole(from * d) && whole(to * d)).unwrap_or(1.0);
    let (a, b) = ((from * d).round().max(1.0) as u64, (to * d).round().max(1.0) as u64);
    let g = gcd(a, b);
    let (up, down) = (b / g, a / g);
    if up <= MAX_UP {
        return (up as usize, down as usize);
    }
    // the convergents of its continued fraction, and the one between the last two that still fits
    let off = |r: (u64, u64)| (r.0 as f64 / r.1 as f64 - up as f64 / down as f64).abs();
    let (mut n, mut m) = (up, down);
    let (mut last, mut best) = ((0, 1), (1, 0));
    loop {
        let k = (n / m).min((MAX_UP - last.0).checked_div(best.0).unwrap_or(u64::MAX));
        let next = (k * best.0 + last.0, k * best.1 + last.1);
        if k < n / m {
            let r = if off(next) < off(best) { next } else { best };
            return (r.0 as usize, r.1 as usize);
        }
        (last, best) = (best, next);
        (n, m) = (m, n % m);
    }
}

impl Resampler {
    pub fn new(from: f64, to: f64) -> Self {
        let low = from.min(to);
        Self::falling(from, to, PASS * low, (1.0 - PASS) * low)
    }

    /// Flat up to `pass_hz` from the centre and gone from `stop_hz` on. The further apart the two, the shorter the
    /// filter.
    pub fn falling(from: f64, to: f64, pass_hz: f64, stop_hz: f64) -> Self {
        let (up, down) = ratio(from, to);
        if up == down {
            return Self { up, down, taps: 0, rows: Vec::new(), i: Vec::new(), q: Vec::new(), at: 0, row: 0 };
        }
        // Kaiser's formula for the length
        let taps = ((STOP_DB - 7.95) / 14.36 * from / (stop_hz - pass_hz)).ceil() as usize;
        let taps = taps.next_multiple_of(LANES);
        let n = up * taps;
        let win = kaiser(n, 0.1102 * (STOP_DB - 8.7));
        let fc = 0.5 * (pass_hz + stop_hz) / (from * up as f64); // cycles a sample at the rate between, `up` times the input's
        let h: Vec<f64> = (0..n)
            .map(|k| {
                let t = k as f64 - (n - 1) as f64 / 2.0;
                let sinc = if t == 0.0 { 2.0 * fc } else { (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t) };
                sinc * win[k]
            })
            .collect();
        let scale = up as f64 / h.iter().sum::<f64>();
        let rows = (0..n).map(|k| (h[k / taps + (taps - 1 - k % taps) * up] * scale) as f32).collect();
        // silence before the first sample
        Self { up, down, taps, rows, i: vec![0.0; taps - 1], q: vec![0.0; taps - 1], at: 0, row: 0 }
    }

    /// Resamples `iq` (interleaved) onto the end of `out`.
    pub fn push(&mut self, iq: &[f32], out: &mut Vec<f32>) {
        if self.up == self.down {
            return out.extend_from_slice(iq);
        }
        self.i.extend(iq.chunks_exact(2).map(|s| s[0]));
        self.q.extend(iq.chunks_exact(2).map(|s| s[1]));
        out.reserve(iq.len() * self.up / self.down + 2);
        while self.at + self.taps <= self.i.len() {
            let h = &self.rows[self.row * self.taps..][..self.taps];
            out.push(dot(h, &self.i[self.at..][..self.taps]));
            out.push(dot(h, &self.q[self.at..][..self.taps]));
            self.row += self.down;
            self.at += self.row / self.up;
            self.row %= self.up;
        }
        let done = self.at.min(self.i.len());
        self.i.drain(..done);
        self.q.drain(..done);
        self.at -= done;
    }
}

/// The compiler makes SIMD of it only when the sums are kept apart like this.
fn dot(h: &[f32], x: &[f32]) -> f32 {
    let mut sum = [0f32; LANES];
    for (h, x) in h.chunks_exact(LANES).zip(x.chunks_exact(LANES)) {
        for k in 0..LANES {
            sum[k] += h[k] * x[k];
        }
    }
    sum.iter().sum()
}

/// Floats times `scale` as an RTL-SDR gives its samples: u8 around 127.5, ±1 at the ends.
pub fn to_u8(x: &[f32], scale: f32) -> Vec<u8> {
    // the cast stops at 0 and 255
    x.iter().map(|v| (v * scale * 127.5 + 128.0) as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const GSM: f64 = 13e6 / 6.0;
    /// Airspy R2 at 2.5 and Mini at 3 MS/s to every rate the app asks for, their fast rates to one, and HF+'s.
    const PAIRS: [(f64, f64); 18] = [
        (2.5e6, 2.0e6),
        (2.5e6, 2.048e6),
        (2.5e6, GSM),
        (2.5e6, 2.28e6),
        (2.5e6, 2.4e6),
        (3e6, 2.0e6),
        (3e6, 2.048e6),
        (3e6, GSM),
        (3e6, 2.28e6),
        (3e6, 2.4e6),
        (10e6, 2.4e6),
        (6e6, 2.28e6),
        (768e3, 912e3),
        (768e3, 500e3),
        (768e3, 456e3),
        (912e3, 500e3),
        (912e3, 456e3),
        (650e3, 456e3),
    ];

    fn tone(hz: f64, fs: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|k| (2.0 * PI * (hz * k as f64 / fs).fract()).sin_cos())
            .flat_map(|(s, c)| [c as f32, s as f32])
            .collect()
    }

    fn run(from: f64, to: f64, x: &[f32]) -> Vec<f32> {
        let mut y = Vec::new();
        Resampler::new(from, to).push(x, &mut y);
        y
    }

    fn power(y: &[f32]) -> f64 {
        y.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / (y.len() / 2) as f64
    }

    /// What of `y` is a tone at `hz`, and what is anything else, in dB.
    fn split(y: &[f32], hz: f64, fs: f64) -> (f64, f64) {
        let n = y.len() / 2;
        let (mut re, mut im) = (0.0, 0.0);
        for (k, s) in y.chunks_exact(2).enumerate() {
            let (sin, cos) = (2.0 * PI * (hz * k as f64 / fs).fract()).sin_cos();
            re += s[0] as f64 * cos + s[1] as f64 * sin;
            im += s[1] as f64 * cos - s[0] as f64 * sin;
        }
        let p = (re * re + im * im) / (n * n) as f64;
        (10.0 * p.log10(), 10.0 * (power(y) - p).max(1e-20).log10())
    }

    #[test]
    fn ratios_are_exact() {
        assert_eq!(ratio(2.5e6, 2.4e6), (24, 25));
        assert_eq!(ratio(2.5e6, 2.048e6), (512, 625));
        assert_eq!(ratio(2.5e6, GSM), (13, 15));
        assert_eq!(ratio(3e6, GSM), (13, 18));
        assert_eq!(ratio(768e3, 912e3), (19, 16));
        assert_eq!(ratio(3e6, 3e6), (1, 1));
    }

    #[test]
    fn rates_without_a_simple_ratio_get_one_close_to_it() {
        for (from, to) in [(2_399_999.0, 2.28e6), (2_083_333.0, 2.048e6), (1_234_567.0, 2.28e6), (19_999_999.0, 2e6), (1_999_901.0, 2e6)] {
            let (up, down) = ratio(from, to);
            assert!(up as u64 <= MAX_UP, "{from} to {to}: {up} rows");
            let off = (up as f64 / down as f64 * from / to - 1.0) * 1e6;
            assert!(off.abs() < 50.0, "{from} to {to}: {off} ppm");
        }
    }

    #[test]
    fn a_tone_in_the_band_comes_through_flat_and_clean() {
        for (from, to) in PAIRS {
            let edge = PASS * from.min(to);
            for part in [-1.0, -0.8, -0.35, 0.0, 0.1, 0.6, 0.95, 1.0] {
                let hz = part * edge;
                let y = run(from, to, &tone(hz, from, 60_000));
                let (own, rest) = split(&y[400..y.len() - 400], hz, to);
                assert!(own.abs() < 0.01, "{from} to {to}, {hz} Hz: {own} dB");
                assert!(rest < -75.0, "{from} to {to}, {hz} Hz: {rest} dB beside it");
            }
        }
    }

    #[test]
    fn nothing_from_outside_folds_into_the_band() {
        for (from, to) in PAIRS {
            for k in 0..20 {
                // from where the filter has fallen all the way to the edge of what comes in
                let lo = (1.0 - PASS) * to;
                let hz = lo + (from / 2.0 - lo) * k as f64 / 19.0;
                if hz < lo || hz > from / 2.0 {
                    continue; // a higher rate than the input's takes all of it in
                }
                for hz in [hz, -hz] {
                    let y = run(from, to, &tone(hz, from, 20_000));
                    let db = 10.0 * power(&y[400..y.len() - 400]).max(1e-20).log10();
                    assert!(db < -78.0, "{from} to {to}, {hz} Hz: {db} dB left");
                }
            }
        }
    }

    #[test]
    fn a_long_stream_does_not_drift() {
        for (from, to) in [(2.5e6, 2.048e6), (3e6, GSM), (768e3, 912e3)] {
            let (seconds, hz) = (20.0, 101_234.5);
            let mut r = Resampler::new(from, to);
            let n = (from * seconds) as usize;
            let (mut y, mut samples, mut last) = (Vec::new(), 0u64, Vec::new());
            for start in (0..n).step_by(65_536) {
                let len = 65_536.min(n - start);
                let x: Vec<f32> = (start..start + len)
                    .map(|k| (2.0 * PI * (hz * k as f64 / from).fract()).sin_cos())
                    .flat_map(|(s, c)| [c as f32, s as f32])
                    .collect();
                y.clear();
                r.push(&x, &mut y);
                samples += y.len() as u64 / 2;
                last.clone_from(&y);
            }
            assert!((samples as f64 - to * seconds).abs() < 1.5, "{from} to {to}: {samples} samples in {seconds} s");
            // the phase of the last piece against the phase of the first
            let phase = |y: &[f32], first: f64| {
                let (mut re, mut im) = (0.0, 0.0);
                for (k, s) in y.chunks_exact(2).enumerate().skip(200) {
                    let (sin, cos) = (2.0 * PI * (hz * (first + k as f64) / to).fract()).sin_cos();
                    re += s[0] as f64 * cos + s[1] as f64 * sin;
                    im += s[1] as f64 * cos - s[0] as f64 * sin;
                }
                im.atan2(re)
            };
            let begin = phase(&run(from, to, &tone(hz, from, 65_536)), 0.0);
            let end = phase(&last, samples as f64 - (last.len() / 2) as f64);
            let off = (end - begin + 3.0 * PI).rem_euclid(2.0 * PI) - PI;
            assert!(off.abs() < 1e-3, "{from} to {to}: {off} rad after {seconds} s");
        }
    }

    #[test]
    fn the_pieces_a_stream_comes_in_make_no_difference() {
        let x: Vec<f32> = (0..60_000u32).map(|k| (k.wrapping_mul(2_654_435_761) >> 16) as f32 / 32_768.0 - 1.0).collect();
        for (from, to) in PAIRS {
            let whole = run(from, to, &x);
            for piece in [2, 14, 98, 1000, 8192, 30_002] {
                let mut r = Resampler::new(from, to);
                let mut y = Vec::new();
                x.chunks(piece).for_each(|c| r.push(c, &mut y));
                assert!(whole == y, "{from} to {to} in pieces of {piece}");
            }
        }
    }

    #[test]
    fn the_same_rate_goes_through_untouched() {
        let x = tone(1e3, 912e3, 100);
        assert_eq!(run(912e3, 912e3, &x), x);
    }

    #[test]
    fn floats_become_an_rtl_sdrs_bytes() {
        // steps of 1/127.5 around 127.5, none of them favoured, and a stop at both ends
        assert_eq!(to_u8(&[0.001, -0.001, 1.0 / 127.5 + 0.001, 0.999, -0.999, 1.5, -1.5], 1.0), [128, 127, 129, 255, 0, 255, 0]);
        assert_eq!(to_u8(&[0.1, -0.1], 5.0), [191, 64]);
    }
}
