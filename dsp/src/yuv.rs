//! Decoded pictures: what the video decoders give and the player shows. Television is mostly interlaced: the two fields of
//! a frame were taken one after the other, so whatever moves is torn into combs on a screen that shows whole frames.
//! `deinterlaced` keeps the lines of both fields where nothing moves and fills in from one of them where it does.

use std::collections::VecDeque;
use std::sync::Arc;

/// One frame in 4:2:0: `y` is `width` × `height`, `u` and `v` half of that either way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl Frame {
    /// A black one; both sides are even.
    pub fn new(width: usize, height: usize) -> Frame {
        let colour = vec![128; width * height / 4];
        Frame { width, height, y: vec![16; width * height], u: colour.clone(), v: colour }
    }

    /// One out of planes end to end, Y, U and V, or with `pairs` Y and then U and V in turn; both sides are even.
    pub fn of(planes: &[u8], width: usize, height: usize, pairs: bool) -> Option<Frame> {
        let (y, colour) = planes.get(..width * height * 3 / 2)?.split_at(width * height);
        let (u, v) = if pairs {
            colour.chunks_exact(2).map(|c| (c[0], c[1])).unzip()
        } else {
            let (u, v) = colour.split_at(colour.len() / 2);
            (u.to_vec(), v.to_vec())
        };
        (width % 2 == 0 && height % 2 == 0).then(|| Frame { width, height, y: y.to_vec(), u, v })
    }

    /// Its planes and how long their lines are.
    fn planes(&self) -> [(&[u8], usize); 3] {
        [(&self.y, self.width), (&self.u, self.width / 2), (&self.v, self.width / 2)]
    }
}

/// A picture to show.
#[derive(Clone, Debug)]
pub struct Shown {
    pub frame: Arc<Frame>,
    /// The part of the frame that is the picture, from its upper left corner.
    pub width: usize,
    pub height: usize,
    /// The shape of the picture on the screen, width to height.
    pub aspect: (u32, u32),
    pub pts_us: Option<i64>,
    pub duration_us: i64,
    pub interlaced: bool,
    pub top_first: bool,
}

/// How much a line may differ from the same one a frame away where nothing moves.
const STILL: u8 = 10;

/// `cur` as the moment its first field was taken: the lines of the second field stay where the frames next to it say that
/// nothing moves, and are made out of the lines above and below where something does.
pub fn deinterlaced(prev: Option<&Frame>, cur: &Frame, next: Option<&Frame>, top_first: bool) -> Frame {
    let near: Vec<&Frame> = [prev, next].into_iter().flatten().filter(|f| (f.width, f.height) == (cur.width, cur.height)).collect();
    let mut out = cur.clone();
    let dst = [&mut out.y, &mut out.u, &mut out.v];
    let mut moved = vec![0u8; cur.width];
    for (i, (dst, (src, w))) in dst.into_iter().zip(cur.planes()).enumerate() {
        let near: Vec<&[u8]> = near.iter().map(|f| f.planes()[i].0).collect();
        weave(dst, src, &near, w, top_first as usize, &mut moved[..w]);
    }
    out
}

/// One plane of `deinterlaced`: the lines in question are every other one from `first` on.
fn weave(out: &mut [u8], cur: &[u8], near: &[&[u8]], w: usize, first: usize, moved: &mut [u8]) {
    let h = cur.len() / w;
    for y in (first..h).step_by(2) {
        let (above, below) = (if y == 0 { 1 } else { y - 1 }, if y + 1 < h { y + 1 } else { y - 1 });
        // the most that this line or one next to it changed from a frame to the other
        moved.fill(if near.is_empty() { 255 } else { 0 });
        for other in near {
            for l in [above, y, below] {
                let l = l * w..(l + 1) * w;
                for ((m, a), b) in moved.iter_mut().zip(&cur[l.clone()]).zip(&other[l]) {
                    *m = (*m).max(a.abs_diff(*b));
                }
            }
        }
        let line = |y: usize| &cur[y * w..][..w];
        let (a, b, c, m, dst) = (line(above), line(below), line(y), &moved[..w], &mut out[y * w..][..w]);
        for x in 0..w {
            let between = ((a[x] as u16 + b[x] as u16 + 1) >> 1) as u8;
            // a sample that does not stick out from those above and below is as good as one made of them
            let fits = (c[x] >= a[x].min(b[x])) & (c[x] <= a[x].max(b[x]));
            dst[x] = if (m[x] <= STILL) | fits { c[x] } else { between };
        }
    }
}

/// Pictures on their way to the screen: those of interlaced video wait for the one after them, and are deinterlaced.
#[derive(Default)]
pub struct Screen {
    before: Option<Arc<Frame>>,
    waiting: Option<Shown>,
    ready: VecDeque<Shown>,
}

impl Screen {
    pub fn push(&mut self, s: Shown) {
        self.go_on(Some(&s.frame));
        self.waiting = Some(s);
        if self.waiting.as_ref().is_some_and(|w| !w.interlaced) {
            self.go_on(None);
        }
    }

    /// The next picture to show, whole and with nothing left to do.
    pub fn take(&mut self) -> Option<Shown> {
        self.ready.pop_front()
    }

    /// Nothing comes after what came so far.
    pub fn flush(&mut self) {
        self.go_on(None);
        self.before = None;
    }

    fn go_on(&mut self, next: Option<&Frame>) {
        let Some(mut s) = self.waiting.take() else { return };
        let as_it_came = s.frame.clone();
        if s.interlaced {
            s.frame = Arc::new(deinterlaced(self.before.as_deref(), &s.frame, next, s.top_first));
        }
        self.before = Some(as_it_came);
        self.ready.push_back(s);
    }
}

impl Shown {
    /// The part of the frame that is the picture, one plane after the other.
    pub fn planes(&self) -> Vec<u8> {
        let (w, h) = (self.width.next_multiple_of(2), self.height.next_multiple_of(2));
        let mut out = Vec::with_capacity(w * h * 3 / 2);
        for (i, (p, stride)) in self.frame.planes().into_iter().enumerate() {
            let (w, h) = if i == 0 { (w, h) } else { (w / 2, h / 2) };
            p.chunks_exact(stride).take(h).for_each(|l| out.extend_from_slice(&l[..w]));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(v: u8, interlaced: bool) -> Shown {
        let mut f = Frame::new(32, 16);
        f.y.iter_mut().enumerate().for_each(|(i, s)| *s = if i / 32 % 2 == 0 { v } else { v + 40 });
        Shown { frame: Arc::new(f), width: 18, height: 10, aspect: (4, 3), pts_us: Some(v as i64), duration_us: 40_000, interlaced, top_first: true }
    }

    #[test]
    fn interlaced_pictures_wait_for_the_next_one_only() {
        let mut s = Screen::default();
        s.push(shown(10, true));
        assert!(s.take().is_none());
        s.push(shown(60, true));
        let first = s.take().unwrap();
        // everything changed: the second field is made out of the first
        assert!(first.pts_us == Some(10) && first.frame.y.iter().all(|v| *v == 10));
        assert!(s.take().is_none());
        // the one before was the same and the next one is as well: what stands still keeps its lines
        s.push(shown(60, true));
        s.push(shown(60, false));
        let rest: Vec<Shown> = std::iter::from_fn(|| s.take()).collect();
        assert_eq!(rest.len(), 3);
        assert_eq!(*rest[1].frame, *shown(60, true).frame);
        assert_eq!(*rest[2].frame, *shown(60, false).frame);
    }

    #[test]
    fn only_the_picture_itself_is_handed_on() {
        let p = shown(1, false).planes();
        assert_eq!(p.len(), 18 * 10 * 3 / 2);
        assert_eq!((p[17], p[18], p[36]), (1, 41, 1));
        assert!(p[180..].iter().all(|v| *v == 128));
    }
}
