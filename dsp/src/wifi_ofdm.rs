//! Wi-Fi beacons sent as 802.11a/g OFDM (every access point in 5 GHz, and 2.4 GHz ones with 802.11b switched
//! off): 64-point OFDM at 20 MS/s, 16-sample guard, 48 data and 4 pilot carriers. The receiver finds the packet
//! and the coarse carrier offset on the short training field (period 16), timing, the fine offset and the channel
//! on the long one, reads the SIGNAL field (rate, length), then the data symbols: equalised, the common phase
//! taken from the pilots, demapped (BPSK to 64-QAM), de-interleaved, depunctured (1/2, 2/3, 3/4), Viterbi
//! (133, 171), descrambled (x^7 + x^4 + 1, seed from the SERVICE field's zeros). The MAC frame is the same as with
//! DSSS (wifi.rs parses it).

use rustfft::num_complex::Complex32;

use crate::constellation::{self, Constellation};
use crate::fm::Mixer;
use crate::wifi::{Frame, bursts, crc32};

const N: usize = 64;
const CP: usize = 16;
const SYM: usize = N + CP;
const FS: f64 = 20e6;

/// Long training sequence L_{-26..26}.
const LTF: [i8; 53] = [
    1, 1, -1, -1, 1, 1, -1, 1, -1, 1, 1, 1, 1, 1, 1, -1, -1, 1, 1, -1, 1, -1, 1, 1, 1, 1, 0, 1, -1, -1, 1, 1, -1, 1, -1,
    1, -1, -1, -1, -1, -1, 1, 1, -1, -1, 1, -1, 1, -1, 1, 1, 1, 1,
];

/// Short training sequence S_{-26..26} (in units of 1 + j, times sqrt(13/6)).
const STF: [i8; 53] = [
    0, 0, 1, 0, 0, 0, -1, 0, 0, 0, 1, 0, 0, 0, -1, 0, 0, 0, -1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, -1, 0, 0, 0, -1, 0, 0, 0,
    1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0,
];

const PILOTS: [i32; 4] = [-21, -7, 7, 21];
const PILOT_VALUES: [f32; 4] = [1.0, 1.0, 1.0, -1.0];

fn bin(k: i32) -> usize {
    k.rem_euclid(N as i32) as usize
}

/// Data carriers in the order the bits go on them.
fn data_carriers() -> Vec<i32> {
    (-26..=26).filter(|k| *k != 0 && !PILOTS.contains(k)).collect()
}

/// Pilot polarity p_0..p_126: the scrambler from all ones, 0 → +1, 1 → -1.
fn pilot_polarity() -> Vec<f32> {
    let mut reg = 0x7Fu8;
    (0..127)
        .map(|_| {
            let b = (reg >> 6 ^ reg >> 3) & 1;
            reg = ((reg << 1) | b) & 0x7F;
            if b == 0 { 1.0 } else { -1.0 }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rate {
    mbps: f32,
    bpsc: usize,
    /// Coding rate as (kept bits per punctured block, input bits per block): 1/2 → (2, 1), 2/3 → (3, 2), 3/4 → (4, 3).
    punct: (usize, usize),
}

impl Rate {
    fn cbps(&self) -> usize {
        48 * self.bpsc
    }
    fn dbps(&self) -> usize {
        self.cbps() * self.punct.1 / self.punct.0
    }
}

/// The SIGNAL field's RATE bits (R1..R4, R1 first) as a number with R1 the most significant.
fn rate_of(code: u8) -> Option<Rate> {
    let (mbps, bpsc, punct) = match code {
        0b1101 => (6.0, 1, (2, 1)),
        0b1111 => (9.0, 1, (4, 3)),
        0b0101 => (12.0, 2, (2, 1)),
        0b0111 => (18.0, 2, (4, 3)),
        0b1001 => (24.0, 4, (2, 1)),
        0b1011 => (36.0, 4, (4, 3)),
        0b0001 => (48.0, 6, (3, 2)),
        0b0011 => (54.0, 6, (4, 3)),
        _ => return None,
    };
    Some(Rate { mbps, bpsc, punct })
}

fn code_of(mbps: f32) -> u8 {
    [(6.0, 0b1101), (9.0, 0b1111), (12.0, 0b0101), (18.0, 0b0111), (24.0, 0b1001), (36.0, 0b1011), (48.0, 0b0001), (54.0, 0b0011)]
        .iter()
        .find(|(m, _)| *m == mbps)
        .map(|(_, c)| *c)
        .expect("a legacy OFDM rate")
}

/// Which mother-code bits (pairs A, B) are sent for a puncturing pattern, over one block.
fn keep_pattern(punct: (usize, usize)) -> &'static [bool] {
    match punct {
        (2, 1) => &[true, true],
        (3, 2) => &[true, true, true, false],
        _ => &[true, true, true, false, false, true],
    }
}

/// Interleaver: coded bit k goes to position j (17.3.5.7).
fn interleaver(cbps: usize, bpsc: usize) -> Vec<usize> {
    let s = (bpsc / 2).max(1);
    (0..cbps)
        .map(|k| {
            let i = (cbps / 16) * (k % 16) + k / 16;
            s * (i / s) + (i + cbps - (16 * i / cbps)) % s
        })
        .collect()
}

fn conv_step(state: usize, a: usize) -> [u8; 2] {
    let bit = |d: usize| if d == 0 { a } else { state >> (d - 1) & 1 };
    let x0 = bit(0) ^ bit(2) ^ bit(3) ^ bit(5) ^ bit(6);
    let x1 = bit(0) ^ bit(1) ^ bit(2) ^ bit(3) ^ bit(6);
    [x0 as u8, x1 as u8]
}

/// Soft Viterbi for the rate 1/2 code: `soft` pairs, +1 for a 0 bit, -1 for a 1, 0 unknown. Ends in the best state
/// (pad bits follow the tail).
fn viterbi(soft: &[f32], bits: usize) -> Vec<u8> {
    let outs: Vec<[[f32; 2]; 2]> = (0..64).map(|s| [0, 1].map(|a| conv_step(s, a).map(|x| 1.0 - 2.0 * x as f32))).collect();
    let mut metric = [f32::MIN; 64];
    metric[0] = 0.0;
    let mut decisions = vec![[0u8; 64]; bits];
    for t in 0..bits {
        let (r0, r1) = (soft[2 * t], soft[2 * t + 1]);
        let mut next = [f32::MIN; 64];
        for s in 0..64 {
            if metric[s] == f32::MIN {
                continue;
            }
            for a in 0..2 {
                let o = outs[s][a];
                let m = metric[s] + r0 * o[0] + r1 * o[1];
                let ns = ((s << 1) | a) & 63;
                if m > next[ns] {
                    next[ns] = m;
                    decisions[t][ns] = (s >> 5) as u8;
                }
            }
        }
        metric = next;
    }
    let mut s = (0..64).max_by(|&a, &b| metric[a].total_cmp(&metric[b])).unwrap_or(0);
    let mut out = vec![0u8; bits];
    for t in (0..bits).rev() {
        out[t] = (s & 1) as u8;
        s = (s >> 1) | ((decisions[t][s] as usize) << 5);
    }
    out
}

/// Soft bits of one equalised constellation point (+ for a 0 bit), weighted by the carrier's reliability.
fn demap(v: Complex32, bpsc: usize, w: f32, out: &mut Vec<f32>) {
    let axis = |x: f32, n: usize, out: &mut Vec<f32>| match n {
        1 => out.push(-x * w),
        2 => {
            out.push(-x * w);
            out.push((x.abs() - 2.0) * w);
        }
        _ => {
            out.push(-x * w);
            out.push((x.abs() - 4.0) * w);
            out.push(((x.abs() - 4.0).abs() - 2.0) * w);
        }
    };
    match bpsc {
        1 => out.push(-v.re * w),
        2 => {
            let k = std::f32::consts::SQRT_2;
            out.push(-v.re * k * w);
            out.push(-v.im * k * w);
        }
        4 => {
            let k = 10f32.sqrt();
            axis(v.re * k, 2, out);
            axis(v.im * k, 2, out);
        }
        _ => {
            let k = 42f32.sqrt();
            axis(v.re * k, 3, out);
            axis(v.im * k, 3, out);
        }
    }
}

fn ltf_symbol() -> Vec<Complex32> {
    let mut f = vec![Complex32::new(0.0, 0.0); N];
    for (i, &l) in LTF.iter().enumerate() {
        f[bin(i as i32 - 26)] = Complex32::new(l as f32, 0.0);
    }
    rustfft::FftPlanner::<f32>::new().plan_fft_inverse(N).process(&mut f);
    f.iter().map(|v| v / (52f32).sqrt()).collect()
}

/// Whether the 80 samples from `n` look like the short training field: repeating every 16 samples but not every 8.
/// Its carriers sit every 4th; at a lag of 8 half of them turn by π and cancel the rest. A tone or a Bluetooth burst
/// repeats at any short lag and fails the second test.
fn is_stf(x: &[Complex32], n: usize) -> bool {
    let corr = |lag: usize| -> (f32, f32) {
        let mut c = Complex32::new(0.0, 0.0);
        let mut p = 0f32;
        for k in 0..64 {
            c += x[n + k] * x[n + k + lag].conj();
            p += x[n + k + lag].norm_sqr();
        }
        (c.norm(), p)
    };
    let ((c16, p16), (c8, p8)) = (corr(16), corr(8));
    c16 > 0.8 * p16 && c8 < 0.4 * p8
}

/// The equalised data carriers of the packets whose FCS held, by how many bits a carrier takes: BPSK, QPSK, 16-QAM
/// and 64-QAM; each with its carrier, 0 the lowest (k = -26), `spacing_hz` apart.
#[derive(Debug, Default)]
pub struct Points {
    cells: [Vec<(Complex32, u32)>; 4],
    spacing_hz: f64,
}

impl Points {
    /// A packet's points, 48 data carriers a symbol in the order of `data_carriers`.
    fn add(&mut self, bpsc: usize, p: &[Complex32]) {
        let i = [1, 2, 4, 6].iter().position(|&b| b == bpsc).unwrap_or(0);
        let ks = data_carriers();
        let p: Vec<(Complex32, u32)> = p.iter().enumerate().map(|(j, &v)| (v, (ks[j % ks.len()] + 26) as u32)).collect();
        constellation::keep(&mut self.cells[i], &p, 20_000);
    }

    /// The richest modulation of ten symbols or more (beacons go at the lowest rate, data at the highest the link
    /// holds), or failing that the one heard most.
    pub fn constellation(&self) -> Option<Constellation> {
        let enough = |i: usize| self.cells[i].len() >= 10 * 48;
        let i = (0..4).rev().find(|&i| enough(i)).or_else(|| (0..4).max_by_key(|&i| self.cells[i].len()))?;
        let (name, ideal) = match i {
            0 => ("bpsk", constellation::phases(2, 0.0)),
            1 => ("qpsk", constellation::square(4)),
            2 => ("qam16", constellation::square(16)),
            _ => ("qam64", constellation::square(64)),
        };
        constellation::measure_carriers(name, &self.cells[i], 53, self.spacing_hz, &ideal)
    }
}

/// One packet from the samples of a burst: the PSDU bytes (FCS checked), the rate, the bits each carrier took and
/// where the data carriers lay, or why not.
fn decode_packet(x: &[Complex32]) -> Result<(Vec<u8>, f32, usize, Vec<Complex32>), String> {
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(N);
    if x.len() < 600 {
        return Err("too short".into());
    }
    // short training: the stretch where the signal repeats every 16 samples
    let ac = |n: usize| -> (Complex32, f32) {
        let mut c = Complex32::new(0.0, 0.0);
        let mut p = 0f32;
        for k in 0..64 {
            c += x[n + k] * x[n + k + 16].conj();
            p += x[n + k + 16].norm_sqr();
        }
        (c, p)
    };
    let search = (x.len() - 600).min(400);
    let stf = (0..search).step_by(4).find(|&n| is_stf(x, n));
    let Some(stf) = stf else { return Err("no short training field".into()) };
    let (c, _) = ac(stf + 32);
    let coarse = -(c.arg() as f64) * FS / (2.0 * std::f64::consts::PI * 16.0);
    let mut y = x[stf..].to_vec();
    Mixer::new(coarse, FS).process(&mut y);
    // long training: two copies of the known 64-sample symbol
    let ltf = ltf_symbol();
    let xc = |n: usize| -> f32 { (0..N).map(|k| y[n + k] * ltf[k].conj()).sum::<Complex32>().norm() };
    let hi = (y.len() - 4 * SYM).min(320);
    let best = (60..hi).max_by(|&a, &b| xc(a).total_cmp(&xc(b))).ok_or("no long training field")?;
    let first = if best >= 64 && xc(best - 64) > 0.6 * xc(best) { best - 64 } else { best };
    let fine_c: Complex32 = (0..N).map(|k| y[first + k] * y[first + 64 + k].conj()).sum();
    let fine = -(fine_c.arg() as f64) * FS / (2.0 * std::f64::consts::PI * 64.0);
    let mut z = y[first..].to_vec();
    Mixer::new(fine, FS).process(&mut z);
    let spectrum = |p: usize| -> Option<Vec<Complex32>> {
        let mut b = z.get(p..p + N)?.to_vec();
        fft.process(&mut b);
        Some(b)
    };
    // channel from the two long symbols
    let (l1, l2) = (spectrum(0).ok_or("short")?, spectrum(N).ok_or("short")?);
    let mut h = vec![Complex32::new(0.0, 0.0); N];
    for (i, &l) in LTF.iter().enumerate() {
        if l != 0 {
            let k = bin(i as i32 - 26);
            h[k] = (l1[k] + l2[k]) * 0.5 / l as f32;
        }
    }
    let noise: f32 = LTF
        .iter()
        .enumerate()
        .filter(|(_, l)| **l != 0)
        .map(|(i, _)| {
            let k = bin(i as i32 - 26);
            (l1[k] - l2[k]).norm_sqr() / 2.0
        })
        .sum::<f32>()
        / 52.0;
    let carriers = data_carriers();
    let polarity = pilot_polarity();
    // one OFDM symbol after the long training (m = 0 is SIGNAL): equalised data carriers and their weights
    let symbol = |m: usize| -> Option<Vec<(Complex32, f32)>> {
        let f = spectrum(2 * N + m * SYM + CP)?;
        let eq = |k: i32| f[bin(k)] / h[bin(k)];
        let pol = polarity[m % 127];
        let cpe: Complex32 = PILOTS.iter().zip(&PILOT_VALUES).map(|(&k, &v)| eq(k) * (v * pol) * h[bin(k)].norm_sqr()).sum();
        let rot = Complex32::from_polar(1.0, -cpe.arg());
        Some(carriers.iter().map(|&k| (eq(k) * rot, h[bin(k)].norm_sqr() / noise.max(1e-12))).collect())
    };
    // SIGNAL: BPSK, rate 1/2, 24 bits
    let sig = symbol(0).ok_or("no SIGNAL")?;
    let deint = interleaver(48, 1);
    let mut soft = vec![0f32; 48];
    for (k, &j) in deint.iter().enumerate() {
        soft[k] = -sig[j].0.re * sig[j].1.sqrt();
    }
    let sbits = viterbi(&soft, 24);
    let code = sbits[..4].iter().fold(0u8, |v, &b| v << 1 | b);
    let length = sbits[5..17].iter().enumerate().fold(0usize, |v, (i, &b)| v | (b as usize) << i);
    if sbits[..18].iter().fold(0, |p, &b| p ^ b) != 0 || sbits[18..].iter().any(|&b| b != 0) {
        return Err("SIGNAL parity".into());
    }
    let rate = rate_of(code).ok_or_else(|| format!("rate code {code:04b}"))?;
    if !(14..=4095).contains(&length) {
        return Err(format!("length {length}"));
    }
    let nsym = (16 + 8 * length + 6).div_ceil(rate.dbps());
    let deint = interleaver(rate.cbps(), rate.bpsc);
    let keep = keep_pattern(rate.punct);
    let mut mother = Vec::with_capacity(nsym * rate.dbps() * 2);
    let mut coded = Vec::with_capacity(nsym * rate.cbps());
    let mut points = Vec::with_capacity(nsym * 48);
    for m in 1..=nsym {
        let s = symbol(m).ok_or_else(|| format!("burst ends at symbol {m} of {nsym}"))?;
        let mut raw = Vec::with_capacity(rate.cbps());
        for &(v, w) in &s {
            demap(v, rate.bpsc, w.sqrt(), &mut raw);
            points.push(v);
        }
        let mut sym = vec![0f32; rate.cbps()];
        for (k, &j) in deint.iter().enumerate() {
            sym[k] = raw[j];
        }
        coded.extend(sym);
    }
    // depuncture back to pairs
    let mut it = coded.iter();
    while mother.len() < nsym * rate.dbps() * 2 {
        for &k in keep {
            mother.push(if k { *it.next().unwrap_or(&0.0) } else { 0.0 });
        }
    }
    mother.truncate(nsym * rate.dbps() * 2);
    let bits = viterbi(&mother, nsym * rate.dbps());
    // descramble: the SERVICE field's first 7 bits are zeros, so they are the scrambler's sequence
    let mut seq = bits[..7].to_vec();
    for k in 7..bits.len() {
        let b = seq[k - 7] ^ seq[k - 4];
        seq.push(b);
    }
    let data: Vec<u8> = bits.iter().zip(&seq).map(|(a, b)| a ^ b).collect();
    let psdu: Vec<u8> = data[16..16 + 8 * length].chunks_exact(8).map(|c| c.iter().enumerate().fold(0u8, |v, (i, &b)| v | b << i)).collect();
    let (body, fcs) = psdu.split_at(psdu.len() - 4);
    if crc32(body) != u32::from_le_bytes([fcs[0], fcs[1], fcs[2], fcs[3]]) {
        return Err(format!("FCS ({length} bytes at {} Mb/s)", rate.mbps));
    }
    Ok((psdu, rate.mbps, rate.bpsc, points))
}

/// OFDM frames with a good FCS in a 20 MS/s capture, the channel `offset_hz` from its centre, and how many bursts
/// had a short training field (OFDM packets, decoded or not). At 10 MS/s it reads 802.11p, the same packets at half
/// the clock in 10 MHz channels (v2x.rs), sample for sample as 802.11a at 20, at half the rate.
pub fn decode(iq: &[Complex32], fs: f64, offset_hz: f64) -> (Vec<Frame>, u32) {
    let (frames, packets, _) = decode_with_points(iq, fs, offset_hz);
    (frames, packets)
}

/// As `decode`, and where the data carriers of the frames lay.
pub fn decode_with_points(iq: &[Complex32], fs: f64, offset_hz: f64) -> (Vec<Frame>, u32, Points) {
    let mut points = Points::default();
    if (fs - FS).abs() > 1.0 && (fs - FS / 2.0).abs() > 1.0 {
        return (Vec::new(), 0, points);
    }
    let clock = (fs / FS) as f32;
    points.spacing_hz = 312.5e3 * clock as f64;
    let mut x = iq.to_vec();
    if offset_hz != 0.0 {
        Mixer::new(offset_hz, fs).process(&mut x);
    }
    let mut frames = Vec::new();
    let mut packets = 0;
    for (s, e) in bursts(&x, 40) {
        let b = &x[s..e];
        match decode_packet(b) {
            Ok((bytes, rate, bpsc, p)) => {
                packets += 1;
                points.add(bpsc, &p);
                let power = b.iter().map(|v| v.norm_sqr()).sum::<f32>() / b.len() as f32;
                frames.push(Frame { bytes, rate_mbps: rate * clock, level_db: 10.0 * power.max(1e-12).log10(), at_us: s as f64 / fs * 1e6 });
            }
            Err(e) if e != "no short training field" && e != "too short" => packets += 1,
            Err(_) => {}
        }
    }
    (frames, packets, points)
}

/// What became of each burst (for the example).
pub fn explain(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<(f64, f64, String)> {
    let mut x = iq.to_vec();
    if offset_hz != 0.0 {
        Mixer::new(offset_hz, fs).process(&mut x);
    }
    bursts(&x, 40)
        .into_iter()
        .map(|(s, e)| {
            let what = match decode_packet(&x[s..e]) {
                Ok((b, r, _, _)) => format!("good: {} bytes at {r} Mb/s, frame control {:02x}", b.len(), b[0]),
                Err(e) => e,
            };
            (s as f64 / fs * 1e6, (e - s) as f64 / fs * 1e6, what)
        })
        .collect()
}

// ---------- transmitter (tests and the demo) ----------

/// One packet: preamble, SIGNAL, data at `mbps` (6–54), scrambler seed `seed` (1–127). Power about 1.
pub fn modulate(psdu: &[u8], mbps: f32, seed: u8) -> Vec<Complex32> {
    let ifft = rustfft::FftPlanner::<f32>::new().plan_fft_inverse(N);
    let to_time = |f: &mut Vec<Complex32>| {
        ifft.process(f);
        for v in f.iter_mut() {
            *v /= (52f32).sqrt();
        }
    };
    let mut out = Vec::new();
    // short training: ten periods of 16
    let mut s = vec![Complex32::new(0.0, 0.0); N];
    for (i, &v) in STF.iter().enumerate() {
        s[bin(i as i32 - 26)] = Complex32::new(1.0, 1.0) * v as f32 * (13f32 / 6.0).sqrt();
    }
    to_time(&mut s);
    out.extend((0..160).map(|n| s[n % N]));
    // long training: 32-sample guard, two symbols
    let l = ltf_symbol();
    out.extend((0..32).map(|n| l[N - 32 + n]));
    out.extend_from_slice(&l);
    out.extend_from_slice(&l);
    let rate = rate_of(code_of(mbps)).unwrap();
    let carriers = data_carriers();
    let polarity = pilot_polarity();
    let push_symbol = |bits: &[u8], bpsc: usize, m: usize, out: &mut Vec<Complex32>| {
        let mut f = vec![Complex32::new(0.0, 0.0); N];
        for (c, chunk) in carriers.iter().zip(bits.chunks_exact(bpsc)) {
            let level = |b: &[u8]| -> f32 {
                match b.len() {
                    1 => 2.0 * b[0] as f32 - 1.0,
                    2 => [-3.0, -1.0, 3.0, 1.0][(b[0] * 2 + b[1]) as usize],
                    _ => [-7.0, -5.0, -1.0, -3.0, 7.0, 5.0, 1.0, 3.0][(b[0] * 4 + b[1] * 2 + b[2]) as usize],
                }
            };
            f[bin(*c)] = match bpsc {
                1 => Complex32::new(level(chunk), 0.0),
                2 => Complex32::new(level(&chunk[..1]), level(&chunk[1..])) / std::f32::consts::SQRT_2,
                4 => Complex32::new(level(&chunk[..2]), level(&chunk[2..])) / 10f32.sqrt(),
                _ => Complex32::new(level(&chunk[..3]), level(&chunk[3..])) / 42f32.sqrt(),
            };
        }
        for (&k, &v) in PILOTS.iter().zip(&PILOT_VALUES) {
            f[bin(k)] = Complex32::new(v * polarity[m % 127], 0.0);
        }
        to_time(&mut f);
        out.extend_from_slice(&f[N - CP..]);
        out.extend_from_slice(&f);
    };
    let encode = |bits: &[u8], keep: &[bool]| -> Vec<u8> {
        let mut st = 0usize;
        let mut mother = Vec::with_capacity(bits.len() * 2);
        for &b in bits {
            mother.extend(conv_step(st, b as usize));
            st = ((st << 1) | b as usize) & 63;
        }
        mother.iter().enumerate().filter(|(i, _)| keep[i % keep.len()]).map(|(_, &b)| b).collect()
    };
    let interleave = |coded: &[u8], cbps: usize, bpsc: usize| -> Vec<u8> {
        let map = interleaver(cbps, bpsc);
        let mut t = vec![0u8; cbps];
        for (k, &j) in map.iter().enumerate() {
            t[j] = coded[k];
        }
        t
    };
    // SIGNAL
    let code = code_of(mbps);
    let length = psdu.len();
    let mut sig: Vec<u8> = (0..4).rev().map(|i| code >> i & 1).collect();
    sig.push(0);
    sig.extend((0..12).map(|i| (length >> i & 1) as u8));
    let parity = sig.iter().fold(0, |p, &b| p ^ b);
    sig.push(parity);
    sig.extend([0; 6]);
    let coded = encode(&sig, &[true, true]);
    push_symbol(&interleave(&coded, 48, 1), 1, 0, &mut out);
    // DATA: SERVICE, PSDU, tail, pad; scrambled, the tail put back to zeros
    let nsym = (16 + 8 * length + 6).div_ceil(rate.dbps());
    let mut data = vec![0u8; 16];
    data.extend(psdu.iter().flat_map(|&b| (0..8).map(move |i| b >> i & 1)));
    let tail_at = data.len();
    data.resize(nsym * rate.dbps(), 0);
    let mut reg = seed & 0x7F;
    for b in data.iter_mut() {
        let s = (reg >> 6 ^ reg >> 3) & 1;
        reg = ((reg << 1) | s) & 0x7F;
        *b ^= s;
    }
    for b in &mut data[tail_at..tail_at + 6] {
        *b = 0;
    }
    let coded = encode(&data, keep_pattern(rate.punct));
    for (m, chunk) in coded.chunks_exact(rate.cbps()).enumerate() {
        push_symbol(&interleave(chunk, rate.cbps(), rate.bpsc), rate.bpsc, m + 1, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wifi::{beacon, demo_aps, network_of};

    fn channel(x: &[Complex32], cfo: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        let mut st = seed | 1;
        let mut u = || {
            st ^= st << 13;
            st ^= st >> 7;
            st ^= st << 17;
            (st >> 11) as f32 / (1u64 << 53) as f32 - 0.5
        };
        let mut out = vec![Complex32::new(0.0, 0.0); 2000];
        out.extend_from_slice(x);
        out.extend(vec![Complex32::new(0.0, 0.0); 2000]);
        // a mild two-path channel, the carrier offset and noise
        let mut y: Vec<Complex32> = (0..out.len()).map(|i| out[i] * 0.3 + if i >= 3 { out[i - 3] * Complex32::new(0.06, 0.04) } else { Complex32::new(0.0, 0.0) }).collect();
        for (i, v) in y.iter_mut().enumerate() {
            *v = *v * Complex32::from_polar(1.0, (2.0 * std::f64::consts::PI * cfo * i as f64 / FS) as f32) + Complex32::new(u(), u()) * noise;
        }
        y
    }

    #[test]
    fn interleaver_is_a_permutation() {
        for (cbps, bpsc) in [(48, 1), (96, 2), (192, 4), (288, 6)] {
            let mut m = interleaver(cbps, bpsc);
            m.sort();
            assert_eq!(m, (0..cbps).collect::<Vec<_>>());
        }
    }

    #[test]
    fn pilot_polarity_starts_as_the_standard_lists_it() {
        // 1, 1, 1, 1, -1, -1, -1, 1, -1, -1, -1, -1, 1, 1, -1, 1
        let p: Vec<i8> = pilot_polarity()[..16].iter().map(|&v| v as i8).collect();
        assert_eq!(p, [1, 1, 1, 1, -1, -1, -1, 1, -1, -1, -1, -1, 1, 1, -1, 1]);
    }

    #[test]
    fn decodes_a_beacon_at_every_rate() {
        let ap = &demo_aps(36)[0];
        let psdu = beacon(ap, 1, 0);
        for (i, mbps) in [6.0, 9.0, 12.0, 18.0, 24.0, 36.0, 48.0, 54.0].into_iter().enumerate() {
            let x = channel(&modulate(&psdu, mbps, 0x5D), 37_000.0, 0.004, i as u64 + 1);
            let (frames, packets) = decode(&x, FS, 0.0);
            assert_eq!(packets, 1, "{mbps} Mb/s: {:?}", explain(&x, FS, 0.0));
            assert_eq!(frames.len(), 1, "{mbps} Mb/s: {:?}", explain(&x, FS, 0.0));
            assert_eq!(frames[0].bytes, psdu);
            assert_eq!(frames[0].rate_mbps, mbps);
            let n = network_of(&frames[0]).unwrap();
            assert_eq!(n.ssid.as_deref(), Some("Dom pod lipą"));
        }
    }

    #[test]
    fn the_richest_modulation_heard_is_drawn() {
        let ap = &demo_aps(36)[0];
        let gap = vec![Complex32::new(0.0, 0.0); 400];
        let capture = |rates: &[f32], noise: f32| {
            let mut x = Vec::new();
            for (i, &mbps) in rates.iter().enumerate() {
                x.extend(modulate(&beacon(ap, i as u16 + 1, 0), mbps, 0x5D));
                x.extend(&gap);
            }
            let (frames, _, points) = decode_with_points(&channel(&x, 37_000.0, noise, 7), FS, 0.0);
            assert_eq!(frames.len(), rates.len());
            points.constellation().expect("constellation")
        };
        // about 32 dB in each carrier, and 27
        let rates = [6.0, 54.0, 54.0, 6.0, 54.0, 54.0, 54.0, 54.0];
        let (clean, noisy) = (capture(&rates, 0.02), capture(&rates, 0.04));
        assert_eq!((clean.modulation, clean.ideal.len()), ("qam64", 128));
        // carrier by carrier: nothing in the middle one or on the pilots
        let m = clean.carriers.as_ref().expect("carriers");
        assert_eq!((m.per_group, m.mer_db.len(), m.spacing_hz), (1, 53, 312.5e3));
        let empty: Vec<usize> = (0..53).filter(|&k| m.mer_db[k].is_none()).collect();
        assert_eq!(empty, [5, 19, 26, 33, 47]);
        assert!(clean.mer_db > 27.0 && (21.0..clean.mer_db - 3.0).contains(&noisy.mer_db), "{} {}", clean.mer_db, noisy.mer_db);
        // beacons alone
        let b = capture(&[6.0; 4], 0.02);
        assert_eq!((b.modulation, b.ideal.len()), ("bpsk", 4));
        assert!(b.mer_db > 27.0, "{}", b.mer_db);
    }

    #[test]
    fn weak_six_megabit_beacon_still_decodes() {
        let ap = &demo_aps(36)[1];
        let x = channel(&modulate(&beacon(ap, 2, 0), 6.0, 0x11, ), -120_000.0, 0.05, 9);
        let (frames, _) = decode(&x, FS, 0.0);
        assert_eq!(frames.len(), 1, "{:?}", explain(&x, FS, 0.0));
    }
}

