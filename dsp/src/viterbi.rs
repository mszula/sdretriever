//! The convolutional code that DVB-T (EN 300 744) and CCSDS's satellites (131.0) share: rate ½, K = 7, the polynomials
//! 171 and 133 octal. This decoder runs on for as long as the stream does; `voice::viterbi` takes any code, but whole
//! messages only, and is slower.

/// The outputs of the code, G1 = 171 (X) and G2 = 133 (Y) octal, bit i the input i bits ago.
pub(crate) const GX: u32 = 0x4F;
pub(crate) const GY: u32 = 0x6D;

/// A Viterbi decoder for the mother code that runs on: it starts from no known state and hands over its bits as the
/// paths merge. Both polynomials have the newest bit and the oldest, so the four branches between a pair of states and the
/// pair that follows it differ in sign alone, and all 32 such pairs go through the same steps side by side.
pub(crate) struct Viterbi {
    metric: [i16; 64],
    /// For each step not yet handed over and each state: whether it came from the predecessor whose oldest bit was 1.
    decisions: Vec<[u8; 64]>,
    /// ±1 for the X and Y bits of the even register values below 64.
    signs: [[i16; 32]; 2],
}

/// Steps of a soft bit in a log-likelihood ratio of one, and the most of them.
const SOFT: f32 = 4.0;
const MOST: f32 = 100.0;

impl Viterbi {
    pub fn new() -> Viterbi {
        let signs = [GX, GY].map(|g| std::array::from_fn(|i| 1 - 2 * ((2 * i as u32 & g).count_ones() & 1) as i16));
        Viterbi { metric: [0; 64], decisions: Vec::new(), signs }
    }

    /// One bit in: the LLRs (positive for 0) of its X and Y, zero where they were punctured.
    #[inline(always)]
    pub fn step(&mut self, lx: f32, ly: f32) {
        let soft = |l: f32| (l * SOFT).clamp(-MOST, MOST) as i16;
        let (lx, ly) = (soft(lx), soft(ly));
        // the register is the state's six bits and the new one: from states i and i + 32 to 2i and 2i + 1
        let (old, new) = self.metric.split_at(32);
        let (mut even, mut odd, mut from_even, mut from_odd) = ([0i16; 32], [0i16; 32], [0u8; 32], [0u8; 32]);
        for i in 0..32 {
            let b = lx * self.signs[0][i] + ly * self.signs[1][i];
            let (a, c) = (old[i] + b, new[i] - b);
            even[i] = a.max(c);
            from_even[i] = (c > a) as u8;
            let (a, c) = (old[i] - b, new[i] + b);
            odd[i] = a.max(c);
            from_odd[i] = (c > a) as u8;
        }
        let mut d = [0u8; 64];
        for i in 0..32 {
            (self.metric[2 * i], self.metric[2 * i + 1]) = (even[i], odd[i]);
            (d[2 * i], d[2 * i + 1]) = (from_even[i], from_odd[i]);
        }
        // the metrics lie within a dozen steps of each other: only the climb has to be kept in range
        if self.decisions.len() % 32 == 31 {
            let top = self.metric.iter().copied().fold(i16::MIN, i16::max);
            self.metric.iter_mut().for_each(|m| *m -= top);
        }
        self.decisions.push(d);
    }

    /// The bits of every step but the last `keep`, traced back from the best state.
    pub fn release(&mut self, keep: usize, out: &mut Vec<u8>) {
        let len = self.decisions.len();
        if len <= keep {
            return;
        }
        let mut t = (0..64).max_by_key(|&t| self.metric[t]).unwrap_or(0);
        let first = out.len();
        out.resize(first + len, 0);
        for (bit, d) in out[first..].iter_mut().zip(&self.decisions).rev() {
            *bit = (t & 1) as u8;
            t = t >> 1 | (d[t] as usize) << 5;
        }
        out.truncate(first + len - keep);
        self.decisions.drain(..len - keep);
    }
}
