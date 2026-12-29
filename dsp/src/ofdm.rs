//! OFDM receiver pieces shared by the DVB-T and ISDB-T decoders: symbol timing, guard interval and fractional
//! frequency error from the cyclic prefix (with the drift of the receiver's clock), demodulation of every symbol,
//! and the carriers that send one bit a symbol by differential BPSK (TPS, TMCC), found without the tables of where
//! they are: the product of a carrier with its value one symbol earlier stays on one axis only on such carriers and
//! on the continual pilots (it is random on data, and a scattered pilot moves on), and the signalling carriers are
//! the ones whose sign changes, all in the same pattern. An integer frequency error then does not matter.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

/// Where the symbols are.
#[derive(Clone, Debug)]
pub(crate) struct Timing {
    /// FFT size and guard interval, samples.
    pub n: usize,
    pub g: usize,
    /// Start of the first symbol's prefix and samples per symbol, the clock's drift included.
    pub start: f64,
    pub period: f64,
    /// Frequency error, in carrier spacings (−0.5…0.5; whole spacings are not seen).
    pub cfo: f64,
    /// How well the prefixes match the ends of their symbols (0…1).
    pub quality: f32,
}

fn sliding_c(p: &[Complex32], w: usize) -> Vec<Complex32> {
    if p.len() < w || w == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(p.len() - w + 1);
    // in f64: millions of additions and subtractions in f32 drift
    let (mut re, mut im) = (0f64, 0f64);
    for v in &p[..w] {
        re += v.re as f64;
        im += v.im as f64;
    }
    out.push(Complex32::new(re as f32, im as f32));
    for i in w..p.len() {
        re += (p[i].re - p[i - w].re) as f64;
        im += (p[i].im - p[i - w].im) as f64;
        out.push(Complex32::new(re as f32, im as f32));
    }
    out
}

fn sliding_r(p: &[f32], w: usize) -> Vec<f32> {
    if p.len() < w || w == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(p.len() - w + 1);
    let mut s: f64 = p[..w].iter().map(|&v| v as f64).sum();
    out.push(s as f32);
    for i in w..p.len() {
        s += (p[i] - p[i - w]) as f64;
        out.push(s as f32);
    }
    out
}

/// Correlation of every prefix with its symbol's end, `n` apart over `g` samples, and the energy there.
fn prefix_products(x: &[Complex32], n: usize, g: usize) -> (Vec<Complex32>, Vec<f32>) {
    if x.len() <= n {
        return (Vec::new(), Vec::new());
    }
    let m = x.len() - n;
    let p: Vec<Complex32> = (0..m).map(|i| x[i] * x[i + n].conj()).collect();
    let e: Vec<f32> = (0..m).map(|i| 0.5 * (x[i].norm_sqr() + x[i + n].norm_sqr())).collect();
    (sliding_c(&p, g), sliding_r(&e, g))
}

/// FFT size and guard (as 1/`den` of it) of the strongest OFDM signal in `x`, from its first `probe` samples, then
/// its timing over all of it: the prefix correlation, folded every symbol, peaks where the symbols start; block by
/// block that peak moves as the receiver's clock runs fast or slow, and a line through the blocks gives the period.
pub(crate) fn timing(x: &[Complex32], sizes: &[usize], dens: &[usize], probe: usize) -> Option<Timing> {
    let probe = probe.min(x.len());
    let mut best: Option<(f32, usize, usize, usize, Complex32)> = None;
    for &n in sizes {
        for &den in dens {
            let g = n / den;
            let l = n + g;
            if probe < 4 * l + n {
                continue;
            }
            let (c, en) = prefix_products(&x[..probe], n, g);
            let r = c.len() / l;
            let mut fold = vec![Complex32::default(); l];
            let mut fe = vec![0f32; l];
            for k in 0..r {
                for d in 0..l {
                    fold[d] += c[k * l + d];
                    fe[d] += en[k * l + d];
                }
            }
            let (d, q) = (0..l).map(|d| (d, fold[d].norm() / fe[d].max(1e-20))).max_by(|a, b| a.1.total_cmp(&b.1))?;
            if best.is_none_or(|b| q > b.0) {
                best = Some((q, n, g, d, fold[d]));
            }
        }
    }
    let (quality, n, g, d0, f) = best?;
    let l = n + g;
    // block by block over the whole capture
    let (c, _) = prefix_products(x, n, g);
    let symbols = c.len() / l;
    let per = (symbols / 12).clamp(4, 32);
    let mut pts: Vec<(f64, f64)> = Vec::new();
    let mut prev = 0f64;
    let mut b = 0;
    while (b + 1) * per <= symbols {
        // offsets around d0 within ± half a symbol, the fold of this block's symbols
        let half = (l / 2) as i64;
        let at = |off: i64| -> f32 {
            let mut acc = Complex32::default();
            for r in b * per..(b + 1) * per {
                let p = (d0 + r * l) as i64 + off;
                if p >= 0 && (p as usize) < c.len() {
                    acc += c[p as usize];
                }
            }
            acc.norm()
        };
        let centre = prev.round() as i64;
        let (best_off, best_v) = (centre - half..centre + half).map(|o| (o, at(o))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        let (a, z) = (at(best_off - 1), at(best_off + 1));
        let den = a - 2.0 * best_v + z;
        let frac = if den.abs() > 1e-12 { (0.5 * (a - z) / den).clamp(-0.5, 0.5) } else { 0.0 };
        let off = best_off as f64 + frac as f64;
        prev = off;
        pts.push((((b * per) as f64 + per as f64 / 2.0 - 0.5), off));
        b += 1;
    }
    let (slope, intercept) = if pts.len() >= 2 {
        let k = pts.len() as f64;
        let mx = pts.iter().map(|p| p.0).sum::<f64>() / k;
        let my = pts.iter().map(|p| p.1).sum::<f64>() / k;
        let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
        let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
        let s = if sxx > 0.0 { sxy / sxx } else { 0.0 };
        (s, my - s * mx)
    } else {
        (0.0, pts.first().map_or(0.0, |p| p.1))
    };
    let period = l as f64 + slope;
    let mut start = d0 as f64 + intercept;
    while start < 0.0 {
        start += period;
    }
    let cfo = -(f.arg() as f64) / (2.0 * std::f64::consts::PI);
    Some(Timing { n, g, start, period, cfo, quality })
}

/// The phasors that start at `from` and turn by `step` each time. They are worked out anew every 32, so that no error
/// piles up.
fn turning(from: f64, step: f64) -> impl Iterator<Item = Complex32> {
    let at: [Complex32; 32] = std::array::from_fn(|k| Complex32::from_polar(1.0, (step * k as f64) as f32));
    (0..).flat_map(move |b| {
        let first = Complex32::from_polar(1.0, ((from + step * (32 * b) as f64) % std::f64::consts::TAU) as f32);
        at.map(|v| v * first)
    })
}

/// Every whole symbol's carriers in FFT order (bin 0 is the centre), the frequency error and the clock's drift taken
/// out: the window starts a quarter of the guard early and every bin gets its timing phase back. A clock that is off also
/// makes a symbol longer or shorter than the FFT, and its carriers then leak into each other, 20 dB down at the edges of
/// 8K with 20 ppm. The samples are moved to where they belong along their slope, which the FFT gives exactly.
pub(crate) fn demodulate(x: &[Complex32], t: &Timing) -> Vec<Vec<Complex32>> {
    let n = t.n;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let back = (t.g / 4).max(1) as f64;
    let w = -2.0 * std::f64::consts::PI * t.cfo / n as f64;
    let scale = 1.0 / (n as f32).sqrt();
    let mut out = Vec::new();
    let mut buf = vec![Complex32::default(); n];
    let stretch = t.period / (n + t.g) as f64 - 1.0;
    let ifft = (stretch.abs() * n as f64 > 0.01).then(|| FftPlanner::<f32>::new().plan_fft_inverse(n));
    let mut slope = vec![Complex32::default(); n];
    for r in 0.. {
        let tr = t.start + r as f64 * t.period;
        let i = tr.floor();
        let w0 = i as i64 + t.g as i64 - back as i64;
        if w0 < 0 {
            continue;
        }
        let w0 = w0 as usize;
        if w0 + n > x.len() {
            break;
        }
        for ((v, x), t) in buf.iter_mut().zip(&x[w0..]).zip(turning((w * w0 as f64) % std::f64::consts::TAU, w)) {
            *v = x * t * scale;
        }
        fft.process(&mut buf);
        if let Some(ifft) = &ifft {
            let by = std::f32::consts::TAU / n as f32 * stretch as f32 / n as f32;
            for (b, (d, v)) in slope.iter_mut().zip(&buf).enumerate() {
                let k = if b < n / 2 { b as f32 } else { b as f32 - n as f32 };
                *d = Complex32::new(-v.im, v.re) * (k * by);
            }
            ifft.process(&mut slope);
            for (m, d) in slope.iter_mut().enumerate() {
                *d *= m as f32 - n as f32 / 2.0;
            }
            fft.process(&mut slope);
            buf.iter_mut().zip(&slope).for_each(|(v, d)| *v += d);
        }
        let tau = tr - i + back;
        let step = 2.0 * std::f64::consts::PI * tau / n as f64;
        let mut sym = Vec::with_capacity(n);
        sym.extend(buf[..n / 2].iter().zip(turning(0.0, step)).map(|(v, t)| v * t));
        sym.extend(buf[n / 2..].iter().zip(turning(-step * (n / 2) as f64, step)).map(|(v, t)| v * t));
        out.push(sym);
    }
    out
}

/// A carrier that sends one bit a symbol: its soft differential bits (positive: same phase as the symbol before,
/// negative: turned over), one for each symbol after the first.
#[derive(Clone, Debug)]
pub(crate) struct Binary {
    /// Its bin in the symbols.
    pub bin: usize,
    pub z: Vec<f32>,
    /// Never changes: a continual pilot (or a channel sending only ones).
    pub constant: bool,
}

/// The carriers whose symbol-to-symbol product stays on one axis.
pub(crate) fn binary_carriers(sym: &[Vec<Complex32>]) -> Vec<Binary> {
    let r = sym.len();
    if r < 8 {
        return Vec::new();
    }
    let n = sym[0].len();
    let mut out = Vec::new();
    for bin in 0..n {
        let d: Vec<Complex32> = (1..r).map(|i| sym[i][bin] * sym[i - 1][bin].conj()).collect();
        let mut q = Complex32::default();
        let mut mag = 0f32;
        for v in &d {
            let a = v.norm();
            if a > 0.0 {
                q += (v / a) * (v / a);
                mag += a;
            }
        }
        if q.norm() < 0.45 * d.len() as f32 || mag <= 0.0 {
            continue;
        }
        let rot = Complex32::from_polar(1.0, -q.arg() / 2.0);
        let mean = mag / d.len() as f32;
        let z: Vec<f32> = d.iter().map(|v| (v * rot).re / mean).collect();
        let pos = z.iter().filter(|&&v| v > 0.0).count();
        let constant = pos.max(z.len() - pos) as f32 >= 0.9 * z.len() as f32;
        out.push(Binary { bin, z, constant });
    }
    out
}

/// The changing carriers grouped by the sign pattern they share, biggest group first: (how many, their soft bits
/// summed with their signs lined up). The sign of a whole group is not known.
pub(crate) fn groups(cs: &[Binary]) -> Vec<(usize, Vec<f32>)> {
    let mut left: Vec<&Binary> = cs.iter().filter(|c| !c.constant).collect();
    left.sort_by(|a, b| b.z.iter().map(|v| v.abs()).sum::<f32>().total_cmp(&a.z.iter().map(|v| v.abs()).sum::<f32>()));
    let corr = |a: &[f32], b: &[f32]| {
        let ab: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
        let aa: f32 = a.iter().map(|x| x * x).sum();
        let bb: f32 = b.iter().map(|x| x * x).sum();
        ab / (aa * bb).sqrt().max(1e-20)
    };
    let mut out = Vec::new();
    while let Some(seed) = left.first().copied() {
        let mut sum = seed.z.clone();
        let mut members = vec![0usize];
        for pass in 0..2 {
            let reference = if pass == 0 { seed.z.clone() } else { sum.clone() };
            for (i, c) in left.iter().enumerate().skip(1) {
                if members.contains(&i) {
                    continue;
                }
                let k = corr(&reference, &c.z);
                if k.abs() > 0.5 {
                    for (s, v) in sum.iter_mut().zip(&c.z) {
                        *s += k.signum() * v;
                    }
                    members.push(i);
                }
            }
        }
        out.push((members.len(), sum));
        let mut keep = Vec::new();
        for (i, c) in left.into_iter().enumerate() {
            if !members.contains(&i) {
                keep.push(c);
            }
        }
        left = keep;
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

/// Remainder of `bits` (first bit the highest power) divided by a generator of degree `deg` given by its
/// coefficients below the top one, as a bit mask (bit i = x^i).
pub(crate) fn remainder(bits: &[u8], gen_low: u128, deg: usize) -> u128 {
    let mut r: u128 = 0;
    let top = 1u128 << deg;
    for &b in bits {
        r = (r << 1) | b as u128;
        if r & top != 0 {
            r ^= top | gen_low;
        }
    }
    r & (top - 1)
}

/// Systematic parity bits of `info` for the generator (`remainder` of info·x^deg), highest first.
pub(crate) fn parity(info: &[u8], gen_low: u128, deg: usize) -> Vec<u8> {
    let mut v = info.to_vec();
    v.extend(std::iter::repeat_n(0, deg));
    let r = remainder(&v, gen_low, deg);
    (0..deg).rev().map(|i| (r >> i & 1) as u8).collect()
}

/// Positions where `pattern` (or its complement, if `both`) starts in `bits` with at most `errors` wrong bits.
pub(crate) fn find_word(bits: &[u8], pattern: &[u8], errors: usize) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    if bits.len() < pattern.len() {
        return out;
    }
    for i in 0..=bits.len() - pattern.len() {
        let wrong = bits[i..i + pattern.len()].iter().zip(pattern).filter(|(a, b)| a != b).count();
        if wrong <= errors {
            out.push((i, false));
        } else if pattern.len() - wrong <= errors {
            out.push((i, true));
        }
    }
    out
}

/// Pieces of the test and demo transmitters.
pub(crate) mod synth {
    use super::*;

    /// The receiver's clock `ppm` fast: `x` read at times m·(1 + ppm·1e-6) by a windowed sinc (16 taps).
    pub(crate) fn drift(x: &[Complex32], ppm: f64) -> Vec<Complex32> {
        let k = 1.0 + ppm * 1e-6;
        let len = ((x.len() as f64 - 16.0) / k) as usize;
        let mut out = Vec::with_capacity(len);
        for m in 0..len {
            let t = m as f64 * k;
            let c = t.floor() as i64;
            let mut acc = Complex32::default();
            for j in c - 7..=c + 8 {
                if j < 0 || j as usize >= x.len() {
                    continue;
                }
                let u = t - j as f64;
                let sinc = if u.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * u).sin() / (std::f64::consts::PI * u) };
                let win = 0.5 + 0.5 * (std::f64::consts::PI * u / 8.5).cos();
                acc += x[j as usize] * (sinc * win) as f32;
            }
            out.push(acc);
        }
        out
    }

    pub(crate) struct Rng(pub(crate) u64);
    impl Rng {
        pub(crate) fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
        pub(crate) fn gauss(&mut self) -> f32 {
            ((-2.0 * self.next().ln()).sqrt() * (2.0 * std::f64::consts::PI * self.next()).cos()) as f32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parity_and_remainder_agree() {
        let info: Vec<u8> = (0..53).map(|i| ((i * 7 + 3) % 5 == 0) as u8).collect();
        let p = parity(&info, 0x377, 14);
        let mut word = info.clone();
        word.extend(&p);
        assert_eq!(remainder(&word, 0x377, 14), 0);
        word[10] ^= 1;
        assert_ne!(remainder(&word, 0x377, 14), 0);
    }

    #[test]
    fn a_word_and_its_complement_are_found() {
        let w = [0u8, 0, 1, 1, 0, 1, 0, 1];
        let mut bits = vec![1u8, 1, 0];
        bits.extend(w);
        bits.extend(w.iter().map(|b| 1 - b));
        let found = find_word(&bits, &w, 0);
        assert!(found.contains(&(3, false)) && found.contains(&(11, true)), "{found:?}");
    }
}
