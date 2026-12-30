//! Ordered statistics decoding: the word of a short linear code that is nearest to what was heard, among those that differ
//! from it in few of its surest bits. For FT8 and WSPR, whose words are so short that this comes close to trying them all.

/// A word of up to 192 bits, and as many as 64 bits that go with it: the message it comes from.
pub type Row = [u64; 4];

pub fn has(r: &Row, bit: usize) -> bool {
    r[bit / 64] >> (bit % 64) & 1 == 1
}

pub fn set(r: &mut Row, bit: usize) {
    r[bit / 64] |= 1 << (bit % 64);
}

pub fn flip(a: &mut Row, b: &Row) {
    a.iter_mut().zip(b).for_each(|(a, b)| *a ^= b);
}

struct Search<'a> {
    rows: &'a [Row],
    /// How sure the bit is that each row has alone, and every bit.
    lead: Vec<f32>,
    sure: &'a [f32],
    nearest: Row,
    far: f32,
}

impl Search<'_> {
    /// `differ` is where a word is not what was heard. It is `cost` far at least, by the bits that were flipped to get there.
    fn look(&mut self, differ: &Row, cost: f32, below: usize, flips: usize) {
        let mut sum = 0.0;
        'word: for (i, &part) in differ[..3].iter().enumerate() {
            let mut left = part;
            while left != 0 {
                sum += self.sure[64 * i + left.trailing_zeros() as usize];
                if sum >= self.far {
                    break 'word;
                }
                left &= left - 1;
            }
        }
        if sum < self.far {
            (self.far, self.nearest) = (sum, *differ);
        }
        if flips == 0 {
            return;
        }
        // the least sure first: the others cost more
        for i in (0..below).rev() {
            let cost = cost + self.lead[i];
            if cost >= self.far {
                break;
            }
            let mut d = *differ;
            flip(&mut d, &self.rows[i]);
            self.look(&d, cost, i, flips - 1);
        }
    }
}

/// `soft` is how sure each bit is, positive for 0, and `rows` generate the code. The word and what comes with it, and
/// which part of all sureness speaks against it; none that is as far as `limit`.
pub fn nearest(soft: &[f32], mut rows: Vec<Row>, flips: usize, limit: f32) -> Option<(Row, f32)> {
    let n = soft.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_unstable_by(|&a, &b| soft[b].abs().total_cmp(&soft[a].abs()));
    // the columns in that order
    let turned = |r: &Row| {
        let mut t = [0, 0, 0, r[3]];
        order.iter().enumerate().filter(|&(_, &k)| has(r, k)).for_each(|(at, _)| t[at / 64] |= 1 << (at % 64));
        t
    };
    rows.iter_mut().for_each(|r| *r = turned(r));
    // each row alone in one of the surest places that don't depend on one another
    let mut lead = Vec::new();
    for at in 0..n {
        let k = lead.len();
        let Some(found) = (k..rows.len()).find(|&i| has(&rows[i], at)) else { continue };
        rows.swap(k, found);
        let pivot = rows[k];
        rows.iter_mut().enumerate().filter(|(i, r)| *i != k && has(r, at)).for_each(|(_, r)| flip(r, &pivot));
        lead.push(at);
        if lead.len() == rows.len() {
            break;
        }
    }
    let sure: Vec<f32> = order.iter().map(|&k| soft[k].abs()).collect();
    let mut heard = Row::default();
    order.iter().enumerate().filter(|&(_, &k)| soft[k] < 0.0).for_each(|(at, _)| heard[at / 64] |= 1 << (at % 64));
    // only the places where a word differs from what was heard count, so those are kept
    let mut differ = heard;
    rows.iter().zip(&lead).filter(|&(_, &at)| has(&heard, at)).for_each(|(r, _)| flip(&mut differ, r));
    let all: f32 = sure.iter().sum::<f32>().max(f32::MIN_POSITIVE);
    let mut s = Search { rows: &rows, lead: lead.iter().map(|&at| sure[at]).collect(), sure: &sure, nearest: differ, far: limit * all };
    s.look(&differ, 0.0, rows.len(), flips);
    if s.far >= limit * all {
        return None;
    }
    let (mut w, far) = (s.nearest, s.far);
    flip(&mut w, &heard);
    let mut back = [0, 0, 0, w[3]];
    order.iter().enumerate().filter(|&(at, _)| has(&w, at)).for_each(|(_, &k)| back[k / 64] |= 1 << (k % 64));
    Some((back, far / all))
}
