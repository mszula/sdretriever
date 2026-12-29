//! ATSC 1.0's data down to the transport stream: ATSC A/53 Part 2 read backwards. The pilot's phase, followed through
//! the capture, is the carrier's, and the field syncs, 24.2 ms apart, give the symbol clock. Each field has an equaliser
//! of its own, solved by least squares from the 704 symbols of its field sync that never change, near the one of the
//! field before. It takes the signal with both its sides, before the real part, so the echoes come off whatever their
//! phase. The twelve trellis codes take turns symbol by symbol and each goes through Viterbi. The convolutional interleaver
//! is undone, RS (207,187) corrects each packet and the randomizer comes off. `mpeg_ts` reads the packets.
//!
//! The names (the TVCT) come 0.4 s apart at most, so a look of [`FIELDS`] fields has them.

use std::f64::consts::TAU;
use std::sync::OnceLock;

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::atsc::{FIELD, ROLL_OFF, SEGMENT, SYMBOL_RATE, rrc};
use crate::mpeg_ts::{self, Demux, PACKET};
use crate::rs::ReedSolomon;

/// What a look at the data gave.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Data {
    pub fields: u32,
    /// Transport stream packets that RS found right or corrected, and those it could not.
    pub packets: u32,
    pub bad_packets: u32,
    /// How far the levels lie from where they belong after the equaliser, dB.
    pub mer_db: f32,
    pub ts: mpeg_ts::Summary,
}

/// Data segments in a field, the symbols and the bytes of one, and the data symbols of a field for each of the codes.
const SEGMENTS: usize = 312;
const SYMBOLS: usize = SEGMENT - 4;
const BYTES: usize = 207;
const CODES: usize = 12;
const EACH: usize = SEGMENTS * SYMBOLS / CODES;
/// The interleaver's branches, and by how many bytes of the stream each is later than the one before.
const BRANCHES: usize = 52;
const LATER: usize = 4 * BRANCHES;
/// The equaliser's reach, symbols: 2.8 µs before the strongest path and 8.4 µs after it. What undoes an echo comes again at
/// twice and three times its delay, weaker each time, so a strong echo has to be a few times nearer than that. More taps
/// would not help much: 704 known symbols are all there is to solve them from.
const BEFORE: usize = 30;
const AFTER: usize = 90;
const TAPS: usize = BEFORE + 1 + AFTER;
/// A real and an imaginary part for each tap, and the pilot's level.
const UNKNOWN: usize = 2 * TAPS + 1;
/// How strongly an equaliser is held to the one before it, in symbols of the training.
const HOLD: f64 = 60.0;
/// Fields decoded at most, 0.58 s: two or three seconds of work in the browser.
const FIELDS: usize = 24;
/// The mean square of the eight levels ±1, ±3, ±5, ±7.
const POWER: f32 = 21.0;

/// `n` bits of the sequence each bit of which is the sum of those `lags` before it, from the bits it starts with.
fn sequence(lags: &[usize], start: &[u8], n: usize) -> Vec<u8> {
    let mut s = start.to_vec();
    while s.len() < n {
        let k = s.len();
        s.push(lags.iter().fold(0, |a, &l| a ^ s[k - l]));
    }
    s
}

/// The field sync's symbols that a receiver may count on: the segment sync, PN511 and three times PN63, the second of
/// them upside down in every other field.
pub(crate) fn training(flipped: bool) -> Vec<f32> {
    let level = |b: &u8| if *b == 1 { 5.0 } else { -5.0 };
    let pn63: Vec<f32> = sequence(&[5, 6], &[1, 1, 1, 0, 0, 1], 63).iter().map(level).collect();
    let mut t = vec![5.0, -5.0, -5.0, 5.0];
    t.extend(sequence(&[2, 3, 5, 6, 8, 9], &[0, 0, 0, 0, 0, 0, 0, 1, 0], 511).iter().map(level));
    t.extend(&pn63);
    t.extend(pn63.iter().map(|v| if flipped { -v } else { *v }));
    t.extend(&pn63);
    t
}

/// The randomizer's bytes for a field: x¹⁶ + x¹³ + x¹² + x¹¹ + x⁷ + x⁶ + x³ + x + 1 from F180, a step a byte.
pub(crate) fn randomizer() -> &'static [u8] {
    static SEQ: OnceLock<Vec<u8>> = OnceLock::new();
    SEQ.get_or_init(|| {
        let mut st = 0xF180u16;
        (0..SEGMENTS * (PACKET - 1))
            .map(|_| {
                let byte = [0, 2, 3, 6, 10, 11, 12, 13].iter().enumerate().fold(0, |a, (i, &b)| a | ((st >> b & 1) as u8) << i);
                st = st << 1 ^ if st & 0x8000 != 0 { 0x38CB } else { 0 };
                byte
            })
            .collect()
    })
}

pub(crate) fn reed_solomon() -> &'static ReedSolomon {
    static RS: OnceLock<ReedSolomon> = OnceLock::new();
    RS.get_or_init(|| ReedSolomon::new(0x11D, 1, 0, BYTES - PACKET + 1))
}

/// Which of the interleaved bytes the `j`th one of code `e` is. The codes take the bytes in the order of their turns,
/// which start four codes further in every segment: a segment is 69 turns, and a byte takes four.
pub(crate) fn byte_at(e: usize, j: usize) -> usize {
    let segment = 4 * (j % (EACH / 4)) / (SYMBOLS / CODES);
    CODES * j + (e + 4 * CODES * SEGMENTS - 4 * segment) % CODES
}

/// The signal of a capture at any time: through the matched filter, its carrier taken off.
struct Front<'a> {
    iq: &'a [Complex32],
    /// The pilot's frequency, in turns: the one the blocks were summed at a sample, and what it was off by a block.
    rough: f64,
    left: f64,
    /// What is still left of the pilot's phase in the middle of each block.
    phases: Vec<f64>,
    pulse: Vec<f32>,
}

/// Samples the pilot is summed over, steps of the pulse's table in a sample, and samples it reaches either way.
const BLOCK: usize = 1024;
const OVER: usize = 64;
const SPAN: usize = 24;

impl<'a> Front<'a> {
    fn new(iq: &'a [Complex32], fs: f64, pilot_hz: f64) -> Self {
        let rough = pilot_hz / fs;
        let mut sums: Vec<Complex64> = iq
            .chunks_exact(BLOCK)
            .enumerate()
            .map(|(b, x)| {
                let step = Complex64::from_polar(1.0, -TAU * rough);
                let mut turn = Complex64::from_polar(1.0, -TAU * (rough * (b * BLOCK) as f64).fract());
                x.iter()
                    .map(|v| {
                        let s = turn * Complex64::new(v.re as f64, v.im as f64);
                        turn *= step;
                        s
                    })
                    .sum()
            })
            .collect();
        // the frequency error that is left comes off before the blocks are put together
        let left = sums.windows(2).map(|w| w[1] * w[0].conj()).sum::<Complex64>().arg() / TAU;
        for (b, s) in sums.iter_mut().enumerate() {
            *s *= Complex64::from_polar(1.0, -TAU * (left * b as f64).fract());
        }
        // over 2.4 ms: long enough to keep the data out of the phase, short enough to follow a radio's oscillator
        const HALF: isize = 8;
        let mut phases: Vec<f64> = Vec::with_capacity(sums.len());
        for b in 0..sums.len() as isize {
            let window = |k: isize| 0.5 + 0.5 * (std::f64::consts::PI * k as f64 / HALF as f64).cos();
            let s: Complex64 = (1 - HALF..HALF).filter_map(|k| Some(sums.get(usize::try_from(b + k).ok()?)? * window(k))).sum();
            let last = phases.last().copied().unwrap_or(s.arg());
            phases.push(last + (s.arg() - last + std::f64::consts::PI).rem_euclid(TAU) - std::f64::consts::PI);
        }
        // the taps for each step between two samples, one step after another
        let time = |step: usize, k: usize| ((k * OVER + step) as f64 / OVER as f64 - SPAN as f64) / fs;
        let pulse = (0..=OVER).flat_map(|step| (0..2 * SPAN).map(move |k| rrc(time(step, k), 2.0 / SYMBOL_RATE, ROLL_OFF) as f32)).collect();
        Front { iq, rough, left, phases, pulse }
    }

    /// The pilot's phase at sample `n`: block b was summed about its middle, sample b·BLOCK + (BLOCK − 1)/2.
    fn phase(&self, n: f64) -> f64 {
        let blocks = (n - (BLOCK as f64 - 1.0) / 2.0) / BLOCK as f64;
        let last = self.phases.len() - 1;
        let b = blocks.clamp(0.0, last as f64);
        let (i, f) = (b as usize, b.fract());
        let slow = self.phases[i] + f * (self.phases[(i + 1).min(last)] - self.phases[i]);
        TAU * ((self.rough * n).fract() + (self.left * blocks).fract()) + slow
    }

    /// The signal at `count` times from `from` on, `step` samples apart, its real and imaginary parts apart.
    fn take(&self, from: f64, step: f64, count: usize) -> [Vec<f32>; 2] {
        let mut out = [Vec::with_capacity(count), Vec::with_capacity(count)];
        // the pilot's phase is a line over a few dozen symbols
        const RUN: usize = 64;
        for first in (0..count).step_by(RUN) {
            let run = RUN.min(count - first);
            let (a, b) = (from + first as f64 * step, from + (first + run) as f64 * step);
            let (pa, pb) = (self.phase(a), self.phase(b));
            let turns = (self.rough + self.left / BLOCK as f64) * (b - a) * TAU;
            let each = (turns + (pb - pa - turns + std::f64::consts::PI).rem_euclid(TAU) - std::f64::consts::PI) / run as f64;
            let mut turn = Complex32::from_polar(1.0, -(pa.rem_euclid(TAU)) as f32);
            let by = Complex32::from_polar(1.0, -(each % TAU) as f32);
            for k in first..first + run {
                let n = from + k as f64 * step;
                let c = n.floor();
                let f = ((c + 1.0 - n) * OVER as f64).round() as usize;
                let taps = &self.pulse[f * 2 * SPAN..(f + 1) * 2 * SPAN];
                let v = match usize::try_from(c as isize + 1 - SPAN as isize).ok().and_then(|i| self.iq.get(i..i + 2 * SPAN)) {
                    Some(x) => filtered(x, taps) * turn,
                    None => Complex32::default(),
                };
                turn *= by;
                out[0].push(v.re);
                out[1].push(v.im);
            }
        }
        out
    }
}

/// Samples times the pulse, summed.
fn filtered(x: &[Complex32], taps: &[f32]) -> Complex32 {
    let mut acc = [0f32; 8];
    for (x, w) in x.chunks_exact(4).zip(taps.chunks_exact(4)) {
        for i in 0..4 {
            acc[2 * i] += x[i].re * w[i];
            acc[2 * i + 1] += x[i].im * w[i];
        }
    }
    Complex32::new(acc[0] + acc[2] + acc[4] + acc[6], acc[1] + acc[3] + acc[5] + acc[7])
}

/// Where the field sync begins within `reach` symbols of sample `about`, and how well it fits (−1…1): the middle PN63 left
/// out, since it changes.
fn field_sync(front: &Front, sps: f64, about: f64, reach: usize, training: &[f32]) -> Option<(f64, f64)> {
    let known = 4 + 511 + 63;
    let t = &training[..known];
    let mean = t.iter().sum::<f32>() / known as f32;
    let power = t.iter().map(|v| (v - mean).powi(2)).sum::<f32>() as f64;
    // half symbols from `reach` before to `reach` after
    let [x, _] = front.take(about - reach as f64 * sps, sps / 2.0, 2 * (2 * reach + known));
    let fit = |h: usize| -> f64 {
        let (mut sum, mut square, mut dot) = (0f64, 0f64, 0f64);
        for (v, t) in x[h..].iter().step_by(2).zip(t) {
            sum += *v as f64;
            square += (*v as f64).powi(2);
            dot += (*v * (t - mean)) as f64;
        }
        dot / ((square - sum * sum / known as f64) * power).max(1e-30).sqrt()
    };
    let fits: Vec<f64> = (0..4 * reach).map(fit).collect();
    let (h, &best) = fits.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let (l, r) = (*fits.get(h.wrapping_sub(1))?, *fits.get(h + 1)?);
    let between = if l - 2.0 * best + r < 0.0 { 0.5 * (l - r) / (l - 2.0 * best + r) } else { 0.0 };
    Some((about + ((h as f64 + between) / 2.0 - reach as f64) * sps, best))
}

/// The equaliser that turns the symbols around each of the `training` ones, the first of them at [`BEFORE`] of `x`, into it
/// with the least error, near `before`.
fn solve(normal: &Normal, x: &[Vec<f32>; 2], training: &[f32], before: &[f64], hold: f64) -> Option<Vec<f64>> {
    let mut b: Vec<f64> = before.iter().map(|w| w * hold).collect();
    for (part, x) in x.iter().enumerate() {
        for i in 0..TAPS {
            b[part * TAPS + i] += dot(&x[i..i + training.len()], training) as f64;
        }
    }
    b[UNKNOWN - 1] += training.iter().sum::<f32>() as f64;
    let l = &normal.0;
    for i in 0..UNKNOWN {
        let s: f64 = l[i * UNKNOWN..][..i].iter().zip(&b).map(|(p, q)| p * q).sum();
        b[i] = (b[i] - s) / l[i * UNKNOWN + i];
    }
    for i in (0..UNKNOWN).rev() {
        b[i] /= l[i * UNKNOWN + i];
        let v = b[i];
        b[..i].iter_mut().zip(&l[i * UNKNOWN..]).for_each(|(b, l)| *b -= l * v);
    }
    Some(b)
}

/// The least squares' matrix for a stretch of known symbols, as the triangle of Cholesky's method.
struct Normal(Vec<f64>);

impl Normal {
    /// `x` around `known` symbols. The matrix is made of sums of products of the signal with itself, and each differs from
    /// the one up and to the left of it by a product at either end.
    fn new(x: &[Vec<f32>; 2], known: usize, hold: f64) -> Option<Normal> {
        let n = UNKNOWN;
        let mut a = vec![0f64; n * n];
        for p in 0..2 {
            for q in 0..=p {
                let (u, v) = (&x[p], &x[q]);
                let product = |i: usize, j: usize, k: usize| u[i + k] as f64 * v[j + k] as f64;
                let mut set = |i: usize, j: usize, value: f64| a[(p * TAPS + i) * n + q * TAPS + j] = value;
                // down each diagonal from the first row or the first column
                for d in 0..TAPS {
                    let mut down = |mut i: usize, mut j: usize| {
                        let mut s = dot(&u[i..i + known], &v[j..j + known]) as f64;
                        loop {
                            set(i, j, s);
                            if i.max(j) + 1 == TAPS {
                                break;
                            }
                            s += product(i, j, known) - product(i, j, 0);
                            (i, j) = (i + 1, j + 1);
                        }
                    };
                    down(d, 0);
                    if p != q && d > 0 {
                        down(0, d);
                    }
                }
            }
            for i in 0..TAPS {
                a[(n - 1) * n + p * TAPS + i] = x[p][i..i + known].iter().map(|v| *v as f64).sum();
            }
        }
        a[n * n - 1] = known as f64;
        for i in 0..n {
            a[i * n + i] += hold;
            let (head, tail) = a.split_at_mut(i * n);
            for j in 0..i {
                let other = &head[j * n..(j + 1) * n];
                tail[j] = (tail[j] - dot_double(&tail[..j], &other[..j])) / other[j];
            }
            let d = tail[i] - dot_double(&tail[..i], &tail[..i]);
            if d <= 0.0 {
                return None;
            }
            tail[i] = d.sqrt();
        }
        Some(Normal(a))
    }
}

/// The level that an equaliser makes of the symbol at `k`.
fn level(x: &[Vec<f32>; 2], k: usize, taps: &[f32]) -> f32 {
    let around = k - BEFORE..k + AFTER + 1;
    dot(&x[0][around.clone()], &taps[..TAPS]) + dot(&x[1][around], &taps[TAPS..2 * TAPS]) + taps[2 * TAPS]
}

/// The bits of a trellis code out of its levels. A symbol is three bits, 4·z2 + 2·z1 + z0 of the eight levels. The second is
/// data; z0 is what the coder's memory holds: z0 = z0 two symbols ago + z1 one symbol ago. The first is data added to the
/// first of the symbol before, which leaves it free: each branch takes the nearer of its two levels.
fn viterbi(y: &[f32]) -> Vec<u8> {
    // the state is (a, z0): next z0 = a + z1, next a = z0
    let mut cost = [0f32; 4];
    let mut from: Vec<[u8; 4]> = Vec::with_capacity(y.len());
    for &v in y {
        // for the pairs (z1, z0): the nearer level's cost and its z2
        let near: [(f32, u8); 4] = std::array::from_fn(|i| {
            let (low, high) = (v - (2.0 * i as f32 - 7.0), v - (2.0 * i as f32 + 1.0));
            if low * low < high * high { (low * low, 0) } else { (high * high, 1) }
        });
        let mut next = [f32::MAX; 4];
        let mut how = [0u8; 4];
        for state in 0..4usize {
            let (a, z0) = (state >> 1, state & 1);
            for z1 in 0..2usize {
                let (c, z2) = near[z1 << 1 | z0];
                let to = z0 << 1 | (a ^ z1);
                if cost[state] + c < next[to] {
                    next[to] = cost[state] + c;
                    how[to] = (state as u8) << 2 | z2 << 1 | z1 as u8;
                }
            }
        }
        let least = next.iter().copied().fold(f32::MAX, f32::min);
        cost = next.map(|c| c - least);
        from.push(how);
    }
    let mut state = (0..4).min_by(|&a, &b| cost[a].total_cmp(&cost[b])).unwrap_or(0);
    let mut bits = vec![0u8; y.len()];
    for (bit, how) in bits.iter_mut().zip(&from).rev() {
        *bit = how[state] & 3;
        state = (how[state] >> 2) as usize;
    }
    // z2 back to data
    let mut last = 0;
    for b in &mut bits {
        let z2 = *b >> 1;
        *b = (z2 ^ last) << 1 | (*b & 1);
        last = z2;
    }
    bits
}

/// The data of an 8VSB signal at the centre of a capture at `fs`, its pilot at `pilot_hz` and a field sync somewhere within
/// 800 symbols after sample `sync`.
pub(crate) fn read(iq: &[Complex32], fs: f64, pilot_hz: f64, sync: usize) -> Option<Data> {
    let (mut demux, mut packets, mut bad) = (Demux::new(), 0u32, 0u32);
    let (fields, mer_db) = decode(iq, fs, pilot_hz, sync, FIELDS, &mut |_, p| match p {
        Some(p) => {
            packets += 1;
            demux.push(&p);
        }
        None => bad += 1,
    })?;
    // noise makes no word that Reed-Solomon takes, and the tables have a CRC of their own
    (packets > 20).then(|| Data { fields, packets, bad_packets: bad, mer_db, ts: demux.summary() })
}

/// The packets of at most `most` fields, None for those that RS could not put right, each with the sample its data begins
/// at. How many fields there were and how far their levels lay from where they belong comes back.
pub(crate) fn decode(iq: &[Complex32], fs: f64, pilot_hz: f64, sync: usize, most: usize, sink: &mut dyn FnMut(f64, Option<[u8; PACKET]>)) -> Option<(u32, f32)> {
    let sps = fs / SYMBOL_RATE;
    let long = FIELD as f64 * sps;
    if (iq.len() as f64) < 2.0 * long + 1000.0 * sps {
        return None;
    }
    // a sync that the capture cut at its start is whole a field later
    let sync = if (sync as f64) < SEGMENT as f64 * sps { sync as f64 + long } else { sync as f64 };
    let front = Front::new(iq, fs, pilot_hz);
    let trainings = [training(false), training(true)];
    // the fields one after another, each looked for where the last two say
    let (first, fit) = field_sync(&front, sps, sync, 800, &trainings[0])?;
    if fit < 0.4 {
        return None;
    }
    let mut starts = vec![first];
    let mut pace = long;
    let end = iq.len() as f64 - SPAN as f64;
    while starts.len() < most && starts[starts.len() - 1] + pace + 720.0 * sps < end {
        let last = starts[starts.len() - 1];
        let (at, fit) = field_sync(&front, sps, last + pace, if starts.len() == 1 { 24 } else { 4 }, &trainings[0])?;
        // a field sync lost in a fade is where it should be
        let at = if fit > 0.3 { at } else { last + pace };
        pace = (at - first) / starts.len() as f64;
        starts.push(at);
    }
    // a line through them is the symbol clock
    let n = starts.len() as f64;
    let (mt, ms) = ((n - 1.0) / 2.0, starts.iter().sum::<f64>() / n);
    let (mut across, mut along) = (0f64, 0f64);
    for (i, s) in starts.iter().enumerate() {
        across += (i as f64 - mt) * (s - ms);
        along += (i as f64 - mt).powi(2);
    }
    let slope = across / along;
    let symbol = slope / FIELD as f64;
    let first = ms - slope * mt;

    let mut codes: Vec<Vec<f32>> = (0..CODES).map(|_| Vec::with_capacity(starts.len() * EACH)).collect();
    let mut before = vec![0f64; UNKNOWN];
    let mut due = 0;
    let (mut error, mut counted, mut fields) = (0f64, 0u64, 0u32);
    // the first field's equaliser has none before it to be near to, so it gets the second one's, solved ahead of time
    let mut ahead = starts.len() > 1;
    let mut f = ahead as usize;
    while f < starts.len() {
        let start = first + f as f64 * slope;
        // the last field counts as far as it goes, in whole segments
        let whole = (((end - start) / symbol) as usize).saturating_sub(AFTER + 1).min(FIELD) / SEGMENT;
        if whole < 2 {
            break;
        }
        let mut x = front.take(start - BEFORE as f64 * symbol, symbol, BEFORE + whole * SEGMENT + AFTER);
        let power = (x.iter().flatten().map(|v| v * v).sum::<f32>() / x[0].len() as f32).max(1e-30).sqrt();
        x.iter_mut().flatten().for_each(|v| *v /= power);
        let hold = if before[0] == 0.0 { 2.0 } else { HOLD };
        let normal = Normal::new(&x, trainings[0].len(), hold)?;
        // the middle PN63 turns over in every field: both ways are tried in the first, and then when the one due is not it
        let mut best: Option<(f64, usize, Vec<f32>, Vec<f64>)> = None;
        for way in [due, 1 - due] {
            if let Some(w) = solve(&normal, &x, &trainings[way], &before, hold) {
                let taps: Vec<f32> = w.iter().map(|&v| v as f32).collect();
                let e = trainings[way].iter().enumerate().map(|(k, t)| (level(&x, BEFORE + k, &taps) - t).powi(2) as f64).sum();
                if best.as_ref().is_none_or(|b| e < b.0) {
                    best = Some((e, way, taps, w));
                }
            }
            // upside down, 63 symbols would be off by 10
            if !ahead && f > 0 && best.as_ref().is_some_and(|b| b.0 < 0.25 * 63.0 * 100.0) {
                break;
            }
        }
        let (_, way, taps, w) = best?;
        before = w;
        due = 1 - way;
        if ahead {
            (ahead, f) = (false, 0);
            continue;
        }
        for segment in 1..whole {
            for k in 0..SYMBOLS {
                let y = level(&x, BEFORE + segment * SEGMENT + 4 + k, &taps);
                codes[(k + 4 * (segment - 1)) % CODES].push(y);
                let level = (((y + 7.0) / 2.0).round().clamp(0.0, 7.0)) * 2.0 - 7.0;
                error += ((y - level) as f64).powi(2);
                counted += 1;
            }
        }
        fields += 1;
        f += 1;
    }
    let mer_db = 10.0 * (POWER as f64 * counted as f64 / error.max(1e-9)).log10();

    let bits: Vec<Vec<u8>> = codes.iter().map(|y| viterbi(y)).collect();
    let whole = bits.iter().map(|b| b.len() / 4).min().unwrap_or(0);
    let mut bytes = vec![0u8; whole * CODES];
    for (e, b) in bits.iter().enumerate() {
        for (j, b) in b.chunks_exact(4).take(whole).enumerate() {
            bytes[byte_at(e, j)] = b.iter().fold(0, |a, b| a << 2 | b);
        }
    }
    let mut packet = [0u8; BYTES];
    'packets: for p in 0.. {
        for (i, v) in packet.iter_mut().enumerate() {
            let m = p * BYTES + i;
            let Some(&b) = bytes.get(m + m % BRANCHES * LATER) else { break 'packets };
            *v = b;
        }
        // the first byte is not delayed: the packet begins with the segment of its number
        let at = first + ((p / SEGMENTS * (SEGMENTS + 1) + 1 + p % SEGMENTS) * SEGMENT) as f64 * symbol;
        if reed_solomon().correct(&mut packet).is_none() {
            sink(at, None);
            continue;
        }
        let mut ts = [0x47u8; PACKET];
        let from = p % SEGMENTS * (PACKET - 1);
        for ((t, v), r) in ts[1..].iter_mut().zip(&packet).zip(&randomizer()[from..]) {
            *t = v ^ r;
        }
        sink(at, Some(ts));
    }
    Some((fields, mer_db as f32))
}

/// In lanes, so that the compiler adds them up several at a time.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a8, b8) = (a.chunks_exact(8), b.chunks_exact(8));
    let rest: f32 = a8.remainder().iter().zip(b8.remainder()).map(|(x, y)| x * y).sum();
    let mut acc = [0f32; 8];
    for (x, y) in a8.zip(b8) {
        for i in 0..8 {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f32>() + rest
}

fn dot_double(a: &[f64], b: &[f64]) -> f64 {
    let (a4, b4) = (a.chunks_exact(4), b.chunks_exact(4));
    let rest: f64 = a4.remainder().iter().zip(b4.remainder()).map(|(x, y)| x * y).sum();
    let mut acc = [0f64; 4];
    for (x, y) in a4.zip(b4) {
        for i in 0..4 {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f64>() + rest
}

/// The other way: a transport stream's packets as the levels of 8VSB's data symbols.
pub mod synth {
    use super::*;
    use crate::mpeg_ts::synth::{es, packetize, pmt, section};

    /// The levels of whole fields of `packets`, which are sent over and over.
    pub fn levels(packets: &[Vec<u8>], fields: usize) -> Vec<f64> {
        let mut data = Vec::with_capacity(fields * SEGMENTS * BYTES);
        for p in 0..fields * SEGMENTS {
            let from = p % SEGMENTS * (PACKET - 1);
            let mut d: Vec<u8> = packets[p % packets.len()][1..].iter().zip(&randomizer()[from..]).map(|(v, r)| v ^ r).collect();
            d.extend(reed_solomon().parity(&d));
            data.extend(d);
        }
        // branch by branch later and later; what is not there yet is sent as zeros
        let mut bytes = vec![0u8; data.len()];
        for (m, d) in data.iter().enumerate() {
            if let Some(b) = bytes.get_mut(m + m % BRANCHES * LATER) {
                *b = *d;
            }
        }
        let mut codes: Vec<std::vec::IntoIter<f64>> = (0..CODES)
            .map(|e| {
                let (mut a, mut z0, mut z2) = (0u8, 0u8, 0u8);
                let mut out = Vec::with_capacity(fields * EACH);
                for j in 0..fields * EACH / 4 {
                    let byte = bytes[byte_at(e, j)];
                    for shift in [6, 4, 2, 0] {
                        let (x2, x1) = (byte >> shift >> 1 & 1, byte >> shift & 1);
                        z2 ^= x2;
                        out.push(2.0 * (4 * z2 + 2 * x1 + z0) as f64 - 7.0);
                        (a, z0) = (z0, a ^ x1);
                    }
                }
                out.into_iter()
            })
            .collect();
        (0..fields * SEGMENTS)
            .flat_map(|s| (0..SYMBOLS).map(move |k| (k + 4 * s) % CODES))
            .map(|e| codes[e].next().unwrap_or(0.0))
            .collect()
    }

    /// A made-up station: a television channel, a radio one and a channel that is hidden, their tables every 40 packets
    /// and the rest what stands for a picture. Null packets alone would look the same in every field.
    pub fn station() -> Vec<Vec<u8>> {
        let channel = |name: &str, minor: u16, program: u16, kind: u8, flags: u8| -> Vec<u8> {
            let mut c: Vec<u8> = name.encode_utf16().chain(std::iter::repeat(0)).take(7).flat_map(u16::to_be_bytes).collect();
            let major = 97u16;
            c.extend([0xF0 | (major >> 6) as u8, (major << 2) as u8 | (minor >> 8) as u8, minor as u8, 0x04, 0, 0, 0, 0, 0x7A, 0x01]);
            c.extend(program.to_be_bytes());
            c.extend([0x0D | flags, 0xC0 | kind, 0, minor as u8, 0xFC, 0]);
            c
        };
        let channels = [channel("DEMO-HD", 1, 3, 2, 0), channel("DEMO-FM", 2, 4, 3, 0), channel("TEST", 9, 5, 2, 0x10)].concat();
        let tables = [
            (0x0000, section(0x00, 0x7A01, &[0, 3, 0xE0, 0x30, 0, 4, 0xE0, 0x40])),
            (0x0030, section(0x02, 3, &pmt(&[], &[es(0x02, 0x31, &[]), es(0x81, 0x34, &[])]))),
            (0x0040, section(0x02, 4, &pmt(&[], &[es(0x81, 0x44, &[])]))),
            (0x1FFB, section(0xC8, 0x7A01, &[&[0, 3][..], &channels].concat())),
        ];
        let mut out = Vec::new();
        let mut counts = [0u8; 4];
        let mut rng = crate::ofdm::synth::Rng(0x7A01);
        // sixteen times, so that the continuity counters come round
        for turn in 0..16 {
            for ((pid, sec), cc) in tables.iter().zip(&mut counts) {
                out.extend(packetize(*pid, std::slice::from_ref(sec), cc));
            }
            while out.len() < 40 * (turn + 1) {
                let mut picture = vec![0x47, 0x00, 0x31, 0x10];
                picture.extend((4..PACKET).map(|_| (rng.next() * 256.0) as u8));
                out.push(picture);
            }
        }
        out
    }

    /// `seconds` of the station in a capture at `fs` (see [`crate::atsc::synth::drifting`]).
    pub fn signal(fs: f64, seconds: f64, freq_err_hz: f64, ppm: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        let fields = (seconds * SYMBOL_RATE / FIELD as f64).ceil() as usize + 1;
        let mut levels = levels(&station(), fields).into_iter();
        crate::atsc::synth::carrying(&mut || levels.next().unwrap_or(1.0), fs, seconds, freq_err_hz, ppm, noise, seed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atsc::report_with_data;

    const FS: f64 = 48e6 / 7.0;

    fn check(x: &[Complex32], what: &str) -> Data {
        let d = report_with_data(x, FS).unwrap_or_else(|| panic!("{what}: no ATSC")).data.unwrap_or_else(|| panic!("{what}: no data"));
        let said: Vec<_> = d.ts.services.iter().map(|s| (s.lcn, s.minor, s.name.as_deref(), s.kind, s.streams.clone())).collect();
        assert_eq!(
            said,
            [
                (Some(97), Some(1), Some("DEMO-HD"), Some(1), vec!["MPEG-2", "AC-3"]),
                (Some(97), Some(2), Some("DEMO-FM"), Some(2), vec!["AC-3"]),
            ],
            "{what}: {d:?}"
        );
        d
    }

    #[test]
    fn names_through_noise_an_error_and_drift() {
        for (cfo, ppm) in [(0.0, 0.0), (-2_300.0, 40.0), (3_900.0, -40.0)] {
            let d = check(&synth::signal(FS, 0.25, cfo, ppm, 0.05, 7), &format!("{cfo} Hz, {ppm} ppm"));
            assert_eq!(d.bad_packets, 0, "{d:?}");
            assert!(d.fields >= 9 && d.mer_db > 18.0, "{d:?}");
        }
    }

    /// A strong echo 1.3 µs late and a weaker one 5.8 µs late: no level is near its place before the equaliser.
    #[test]
    fn names_through_echoes() {
        let mut x = synth::signal(FS, 0.25, 700.0, 5.0, 0.0, 8);
        for i in (40..x.len()).rev() {
            x[i] = x[i] + x[i - 9] * Complex32::new(0.35, -0.3) + x[i - 40] * Complex32::new(-0.05, 0.09);
        }
        let x = crate::dvbt::synth::received(&x, FS, 0.0, 0.0, 0.03, 9);
        let d = check(&x, "echoes");
        assert_eq!(d.bad_packets, 0, "{d:?}");
    }

    #[test]
    fn data_that_is_no_stream_gives_nothing() {
        let r = report_with_data(&crate::atsc::synth::signal(FS, 0.2, 900.0, 0.05, 3), FS).expect("ATSC");
        assert!(r.data.is_none(), "{:?}", r.data);
    }

    #[test]
    fn the_codes_share_every_byte_of_a_field_once() {
        let mut seen = vec![false; SEGMENTS * BYTES];
        for e in 0..CODES {
            for j in 0..EACH / 4 {
                assert!(!std::mem::replace(&mut seen[byte_at(e, j)], true), "code {e}, byte {j}");
            }
        }
        assert!(seen.iter().all(|&s| s));
        // A/53 Part 2, table D.2: where the first symbols of segments 1 to 3 belong
        for (segment, code, byte) in [(1usize, 4, 208), (2, 8, 412), (3, 0, 616)] {
            assert_eq!(byte_at(code, 69 * segment / 4), byte);
        }
    }
}
