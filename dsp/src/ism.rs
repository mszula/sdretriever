//! Input for rtl_433 (433/868 MHz sensors, remotes, meters): a capture brought to 1 MS/s unsigned 8-bit IQ (cu8)
//! with the target at its centre, as rtl_433 reads it with "-r cu8:file -s 1000k". rtl_433 itself (C, GPL-2.0)
//! runs as a separate WebAssembly module in the app. Also a 2-FSK packet synthesiser,
//! for tests and the demo.

use rustfft::num_complex::Complex32;

use crate::filter::{ComplexDecimator, lowpass, resample_poly};
use crate::fm::Mixer;

pub const FS: f64 = 1_000_000.0;

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// An integer step from `fs` to a few MS/s first, then a small rational one to 1 MS/s (see tetra::to_tetra_rate).
fn first_step(fs: f64) -> usize {
    let fsi = fs.round() as u64;
    (1..=(fs / 2e6).floor().max(1.0) as u64)
        .filter(|d| fsi % d == 0)
        .min_by_key(|&d| {
            let f1 = fsi / d;
            let g = gcd(FS as u64, f1);
            ((FS as u64 / g) * (f1 / g), u64::MAX - d)
        })
        .unwrap_or(1) as usize
}

fn finish(x: Vec<Complex32>, fs1: f64) -> Vec<u8> {
    let f1 = fs1.round() as u64;
    let g = gcd(FS as u64, f1);
    let y = if f1 == FS as u64 { x } else { resample_poly(&x, (FS as u64 / g) as usize, (f1 / g) as usize) };
    y.iter()
        .flat_map(|v| [(v.re * 128.0 + 128.0).round().clamp(0.0, 255.0) as u8, (v.im * 128.0 + 128.0).round().clamp(0.0, 255.0) as u8])
        .collect()
}

/// The signal at `offset_hz`, resampled to 1 MS/s, as cu8 (I and Q offset by 128).
pub fn to_cu8(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<u8> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let d = first_step(fs);
    let x = if d >= 2 {
        let mut y = Vec::with_capacity(x.len() / d + 1);
        ComplexDecimator::new(lowpass(8 * d + 1, 450e3, fs), d).process(&x, &mut y);
        y
    } else {
        x
    };
    finish(x, fs / d as f64)
}

/// The same straight from cs8, a piece at a time: a monitor's 4 s at 4 MS/s are 16 million samples, too many to
/// hold as floats twice over.
pub fn cs8_to_cu8(cs8: &[u8], fs: f64, offset_hz: f64) -> Vec<u8> {
    let d = first_step(fs);
    let mut mixer = Mixer::new(offset_hz, fs);
    let mut dec = (d >= 2).then(|| ComplexDecimator::new(lowpass(8 * d + 1, 450e3, fs), d));
    let mut y = Vec::with_capacity(cs8.len() / 2 / d + 1);
    for chunk in cs8.chunks(1 << 21) {
        let mut x = crate::filter::cs8_to_complex(chunk);
        mixer.process(&mut x);
        match &mut dec {
            Some(dc) => dc.process(&x, &mut y),
            None => y.extend_from_slice(&x),
        }
    }
    finish(y, fs / d as f64)
}

/// A 2-FSK (NRZ) packet: preamble 0xAA×6, sync word, payload; most significant bit
/// first; `dev` Hz either side of `offset_hz`, `bit_s` per bit, at `fs`, amplitude `amp` (int8 levels).
pub fn fsk_packet(payload: &[u8], sync: &[u8], fs: f64, offset_hz: f64, dev: f64, bit_s: f64, amp: f32) -> Vec<Complex32> {
    let mut frame = vec![0xAAu8; 6];
    frame.extend_from_slice(sync);
    frame.extend_from_slice(payload);
    let bits: Vec<u8> = frame.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect();
    let spb = bit_s * fs;
    let n = (bits.len() as f64 * spb) as usize + 200;
    let mut ph = 0f64;
    (0..n)
        .map(|i| {
            let b = bits[((i as f64 / spb) as usize).min(bits.len() - 1)];
            ph += 2.0 * std::f64::consts::PI * (offset_hz + if b == 1 { dev } else { -dev }) / fs;
            Complex32::from_polar(amp / 128.0, ph as f32)
        })
        .collect()
}

/// The Fine Offset WH24/WH65B weather station packet (11.8 °C,
/// 78 %, id 191), 868 MHz parameters: ±34 kHz, 58.1 µs per bit, sync 0x2DD4.
pub const WH65B: [u8; 17] = [0x24, 0xbf, 0x0a, 0xe2, 0x06, 0x4e, 0x08, 0x02, 0x00, 0x4a, 0x00, 0x01, 0x00, 0x00, 0x00, 0x8f, 0x07];

/// `seconds` of capture at `fs` with the weather station `offset_hz` from the centre, transmitting every 16 s
/// (its real interval) from `t0` on, over Gaussian noise.
pub fn synth_station(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u64) -> Vec<u8> {
    let n = (fs * seconds) as usize;
    let mut st = seed ^ 0x433;
    let mut gauss = move || {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let u = ((st >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let v = (st >> 11) as f64 / (1u64 << 53) as f64;
        ((-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
    };
    let mut x: Vec<Complex32> = (0..n).map(|_| Complex32::new(3.0 * gauss(), 3.0 * gauss()) / 128.0).collect();
    let packet = fsk_packet(&WH65B, &[0x2D, 0xD4], fs, offset_hz, 34e3, 58.1e-6, 60.0);
    let every = 16.0;
    let mut k = (t0 / every).ceil();
    while k * every < t0 + seconds {
        let start = ((k * every - t0) * fs) as usize;
        for (i, v) in packet.iter().enumerate() {
            if start + i < n {
                x[start + i] += *v;
            }
        }
        k += 1.0;
    }
    x.iter().flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

/// The code of the demo's gate remote: a 20-bit address and a 4-bit button, as EV1527-style chips send it.
pub const REMOTE_CODE: u32 = 0x5C2E91;

/// One press of a fixed-code OOK remote (EV1527-style pulse width coding, 350 µs unit): per bit a long
/// (1050 µs) or short (350 µs) pulse with the complementary gap, most significant bit first, a short pulse and a
/// 31-unit gap after each of the 8 repetitions. Amplitude `amp` in int8 levels, `offset_hz` off the centre.
pub fn ook_remote(code: u32, bits: u32, fs: f64, offset_hz: f64, amp: f32) -> Vec<Complex32> {
    let unit = 350e-6;
    let mut on_off: Vec<(bool, f64)> = Vec::new();
    for _ in 0..8 {
        for i in (0..bits).rev() {
            let one = code >> i & 1 == 1;
            on_off.push((true, if one { 3.0 } else { 1.0 }));
            on_off.push((false, if one { 1.0 } else { 3.0 }));
        }
        on_off.push((true, 1.0));
        on_off.push((false, 31.0));
    }
    let mut x = Vec::new();
    let mut ph = 0f64;
    for (on, units) in on_off {
        for _ in 0..(units * unit * fs).round() as usize {
            ph += 2.0 * std::f64::consts::PI * offset_hz / fs;
            x.push(if on { Complex32::from_polar(amp / 128.0, ph as f32) } else { Complex32::default() });
        }
    }
    x
}

/// `seconds` of capture at `fs` with the demo's gate remote `offset_hz` from the centre, pressed every 9 s from
/// `t0` on, over Gaussian noise.
pub fn synth_remote(fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u64) -> Vec<u8> {
    let n = (fs * seconds) as usize;
    let mut st = seed ^ 0x1527;
    let mut gauss = move || {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let u = ((st >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let v = (st >> 11) as f64 / (1u64 << 53) as f64;
        ((-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
    };
    let mut x: Vec<Complex32> = (0..n).map(|_| Complex32::new(3.0 * gauss(), 3.0 * gauss()) / 128.0).collect();
    let press = ook_remote(REMOTE_CODE, 24, fs, offset_hz, 50.0);
    let every = 9.0;
    let mut k = (t0 / every).ceil();
    while k * every < t0 + seconds {
        let start = ((k * every - t0) * fs) as usize;
        for (i, v) in press.iter().enumerate() {
            if start + i < n {
                x[start + i] += *v;
            }
        }
        k += 1.0;
    }
    x.iter().flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    #[test]
    fn remote_press_has_the_code_in_its_pulse_widths() {
        let fs = 1e6;
        let x = ook_remote(REMOTE_CODE, 24, fs, 0.0, 50.0);
        // 8 × (24 bits of 4 units + sync of 32 units) at 350 µs
        assert_eq!(x.len(), (8.0 * (24.0 * 4.0 + 32.0) * 350e-6 * fs) as usize);
        // pulse lengths of the first repetition: long = 1, short = 0, then the short sync pulse
        let mut pulses = Vec::new();
        let mut run = 0;
        for v in &x {
            if v.norm() > 0.1 {
                run += 1;
            } else if run > 0 {
                pulses.push(run);
                run = 0;
            }
        }
        let code = pulses[..24].iter().fold(0u32, |a, &p| a << 1 | (p > 700) as u32);
        assert_eq!(code, REMOTE_CODE);
        assert_eq!(pulses[24], 350);
    }

    #[test]
    fn remote_is_pressed_every_9_s() {
        let fs = 1e6;
        let x = cs8_to_complex(&synth_remote(fs, 100e3, 8.5, 2.0, 1));
        let p: Vec<f32> = x.chunks((fs * 0.1) as usize).map(|c| c.iter().map(|v| v.norm_sqr()).sum::<f32>()).collect();
        let loud: Vec<usize> = (0..p.len()).filter(|&i| p[i] > 10.0 * p[0]).collect();
        // the press at 9 s starts 0.5 s in and lasts 8 × 44.8 ms
        assert!(!loud.is_empty() && loud.iter().all(|&i| (5..=8).contains(&i)), "{loud:?}");
    }

    #[test]
    fn cu8_is_one_megasample_with_the_target_at_dc() {
        // a tone 120 kHz off a 4.56 MS/s capture's target ends up at 0 Hz (±1 kHz) in 1 MS/s cu8
        let fs = 4.56e6;
        let n = (fs * 0.2) as usize;
        let iq: Vec<Complex32> = (0..n).map(|i| Complex32::from_polar(0.4, (2.0 * std::f64::consts::PI * 250e3 * i as f64 / fs) as f32)).collect();
        let cu8 = to_cu8(&iq, fs, 250e3);
        let len = cu8.len() / 2;
        assert!((len as f64 - 0.2e6).abs() < 2000.0, "{len}");
        let y: Vec<Complex32> = cu8.chunks_exact(2).map(|c| Complex32::new(c[0] as f32 - 128.0, c[1] as f32 - 128.0)).collect();
        let rot: Complex32 = y[2000..len - 2000].windows(2).map(|w| w[1] * w[0].conj()).sum();
        let f = rot.arg() as f64 * FS / (2.0 * std::f64::consts::PI);
        assert!(f.abs() < 1000.0, "{f}");
    }

    #[test]
    fn cu8_from_cs8_in_pieces_matches() {
        let fs = 4e6;
        let cs8 = synth_station(fs, 300e3, 15.9, 0.6, 2);
        let a = to_cu8(&cs8_to_complex(&cs8), fs, 300e3);
        let b = cs8_to_cu8(&cs8, fs, 300e3);
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 1));
    }

    #[test]
    fn station_packets_arrive_every_16_s() {
        let fs = 2e6;
        let x = cs8_to_complex(&synth_station(fs, 300e3, 10.0, 8.0, 1));
        // one packet at t = 16 s, i.e. 6 s into this capture
        let p: Vec<f32> = x.chunks((fs * 0.05) as usize).map(|c| c.iter().map(|v| v.norm_sqr()).sum::<f32>()).collect();
        let loud: Vec<usize> = (0..p.len()).filter(|&i| p[i] > 10.0 * p[0]).collect();
        assert!(!loud.is_empty() && loud.iter().all(|&i| (119..=121).contains(&i)), "{loud:?}");
    }
}
