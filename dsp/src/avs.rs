//! AVS video (GB/T 20090.2, the Jizhun profile) and AVS+ (GY/T 257.1, the Broadcasting profile): China's own coding, which
//! most of its DTMB stations send next to MPEG-2 and H.264. No browser decodes it. A picture is macroblocks of 16 × 16,
//! predicted from what is around them or from one or two pictures near in time with a quarter of a sample's precision,
//! corrected by an integer transform of 8 × 8, and smoothed over the edges of its blocks. AVS codes the levels and runs of
//! the transform in codes that change as the block goes on, AVS+ everything in an arithmetic one.
//!
//! A port of FFmpeg's decoder (libavcodec/cavs*.c, © 2006 Stefan Gehrer, LGPL 2.1 or later), with its tables. Weighted
//! prediction is left out, as it is there.

use std::borrow::Cow;
use std::sync::Arc;

use crate::mpeg2::{average, Bits, Row, Unit, Units, RATES, ZIGZAG};
use crate::yuv::{Frame, Shown};

// ---------- tables ----------

/// How the levels and runs of a block are coded, until a level greater than `most` leads on to the next such table.
struct RunLevels {
    /// The code that ends the block.
    end: usize,
    /// Level, run and how many tables to go on; the codes before and after `end` are these with either sign.
    pairs: [(i8, u8, u8); 29],
    /// What an escaped level is greater by, for each run from one on; by one after them.
    more: &'static [u8],
    order: usize,
    most: i32,
}

/// The first code that gives a run only; its level follows.
const ESCAPE: usize = 59;

const INTRA: [RunLevels; 7] = [
    RunLevels {
        end: 58,
        pairs: [
            (1, 1, 1), (1, 2, 1), (1, 3, 1), (1, 4, 1), (1, 5, 1), (1, 6, 1), (1, 7, 1), (1, 8, 1), (1, 9, 1), (1, 10, 1), (1, 11, 1), (2, 1, 2),
            (1, 12, 1), (1, 13, 1), (1, 14, 1), (1, 15, 1), (2, 2, 2), (1, 16, 1), (1, 17, 1), (3, 1, 3), (1, 18, 1), (1, 19, 1), (2, 3, 2), (1, 20, 1),
            (1, 21, 1), (2, 4, 2), (1, 22, 1), (2, 5, 2), (1, 23, 1),
        ],
        more: &[4, 3, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
        order: 2,
        most: 0,
    },
    RunLevels {
        end: 8,
        pairs: [
            (1, 1, 0), (1, 2, 0), (2, 1, 1), (1, 3, 0), (1, 4, 0), (1, 5, 0), (1, 6, 0), (3, 1, 2), (2, 2, 1), (1, 7, 0), (1, 8, 0), (1, 9, 0),
            (2, 3, 1), (4, 1, 2), (1, 10, 0), (1, 11, 0), (2, 4, 1), (3, 2, 2), (1, 12, 0), (2, 5, 1), (5, 1, 3), (1, 13, 0), (2, 6, 1), (1, 14, 0),
            (2, 7, 1), (2, 8, 1), (3, 3, 2), (6, 1, 3), (1, 15, 0),
        ],
        more: &[7, 4, 4, 3, 3, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2],
        order: 2,
        most: 1,
    },
    RunLevels {
        end: 8,
        pairs: [
            (1, 1, 0), (2, 1, 0), (1, 2, 0), (3, 1, 1), (1, 3, 0), (2, 2, 0), (4, 1, 1), (1, 4, 0), (5, 1, 2), (1, 5, 0), (3, 2, 1), (2, 3, 0),
            (1, 6, 0), (6, 1, 2), (2, 4, 0), (1, 7, 0), (4, 2, 1), (7, 1, 2), (3, 3, 1), (2, 5, 0), (1, 8, 0), (2, 6, 0), (8, 1, 3), (1, 9, 0),
            (5, 2, 2), (3, 4, 1), (2, 7, 0), (9, 1, 3), (1, 10, 0),
        ],
        more: &[10, 6, 4, 4, 3, 3, 3, 2, 2, 2],
        order: 2,
        most: 2,
    },
    RunLevels {
        end: 8,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (1, 2, 0), (4, 1, 0), (5, 1, 1), (2, 2, 0), (1, 3, 0), (6, 1, 1), (3, 2, 0), (7, 1, 1), (1, 4, 0),
            (8, 1, 2), (2, 3, 0), (4, 2, 0), (1, 5, 0), (9, 1, 2), (5, 2, 1), (2, 4, 0), (10, 1, 2), (3, 3, 0), (1, 6, 0), (11, 1, 3), (6, 2, 1),
            (1, 7, 0), (2, 5, 0), (3, 4, 0), (12, 1, 3), (4, 3, 0),
        ],
        more: &[13, 7, 5, 4, 3, 2, 2],
        order: 2,
        most: 4,
    },
    RunLevels {
        end: 6,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0), (5, 1, 0), (6, 1, 0), (1, 2, 0), (7, 1, 0), (8, 1, 1), (2, 2, 0), (9, 1, 1), (10, 1, 1),
            (1, 3, 0), (3, 2, 0), (11, 1, 2), (4, 2, 0), (12, 1, 2), (13, 1, 2), (5, 2, 0), (1, 4, 0), (2, 3, 0), (14, 1, 2), (6, 2, 0), (15, 1, 2),
            (16, 1, 2), (3, 3, 0), (1, 5, 0), (7, 2, 0), (17, 1, 2),
        ],
        more: &[18, 8, 4, 2, 2],
        order: 2,
        most: 7,
    },
    RunLevels {
        end: 0,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0), (5, 1, 0), (6, 1, 0), (7, 1, 0), (8, 1, 0), (9, 1, 0), (10, 1, 0), (1, 2, 0), (11, 1, 1),
            (12, 1, 1), (13, 1, 1), (2, 2, 0), (14, 1, 1), (15, 1, 1), (3, 2, 0), (16, 1, 1), (1, 3, 0), (17, 1, 1), (4, 2, 0), (18, 1, 1), (5, 2, 0),
            (19, 1, 1), (20, 1, 1), (6, 2, 0), (21, 1, 1), (2, 3, 0),
        ],
        more: &[22, 7, 3],
        order: 2,
        most: 10,
    },
    RunLevels {
        end: 0,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0), (5, 1, 0), (6, 1, 0), (7, 1, 0), (8, 1, 0), (9, 1, 0), (10, 1, 0), (11, 1, 0), (12, 1, 0),
            (13, 1, 0), (14, 1, 0), (15, 1, 0), (16, 1, 0), (1, 2, 0), (17, 1, 0), (18, 1, 0), (19, 1, 0), (20, 1, 0), (21, 1, 0), (2, 2, 0), (22, 1, 0),
            (23, 1, 0), (24, 1, 0), (25, 1, 0), (3, 2, 0), (26, 1, 0),
        ],
        more: &[27, 4],
        order: 2,
        most: i32::MAX,
    },
];
const INTER: [RunLevels; 7] = [
    RunLevels {
        end: 58,
        pairs: [
            (1, 1, 1), (1, 2, 1), (1, 3, 1), (1, 4, 1), (1, 5, 1), (1, 6, 1), (1, 7, 1), (1, 8, 1), (1, 9, 1), (1, 10, 1), (1, 11, 1), (1, 12, 1),
            (1, 13, 1), (2, 1, 2), (1, 14, 1), (1, 15, 1), (1, 16, 1), (1, 17, 1), (1, 18, 1), (1, 19, 1), (3, 1, 3), (1, 20, 1), (1, 21, 1), (2, 2, 2),
            (1, 22, 1), (1, 23, 1), (1, 24, 1), (1, 25, 1), (1, 26, 1),
        ],
        more: &[4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
        order: 3,
        most: 0,
    },
    RunLevels {
        end: 2,
        pairs: [
            (1, 1, 0), (1, 2, 0), (1, 3, 0), (1, 4, 0), (1, 5, 0), (1, 6, 0), (2, 1, 1), (1, 7, 0), (1, 8, 0), (1, 9, 0), (1, 10, 0), (2, 2, 1),
            (1, 11, 0), (1, 12, 0), (3, 1, 2), (1, 13, 0), (1, 14, 0), (2, 3, 1), (1, 15, 0), (2, 4, 1), (1, 16, 0), (2, 5, 1), (1, 17, 0), (4, 1, 3),
            (2, 6, 1), (1, 18, 0), (1, 19, 0), (2, 7, 1), (3, 2, 2),
        ],
        more: &[5, 4, 3, 3, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
        order: 2,
        most: 1,
    },
    RunLevels {
        end: 2,
        pairs: [
            (1, 1, 0), (1, 2, 0), (2, 1, 0), (1, 3, 0), (1, 4, 0), (3, 1, 1), (2, 2, 0), (1, 5, 0), (1, 6, 0), (1, 7, 0), (2, 3, 0), (4, 1, 2),
            (1, 8, 0), (3, 2, 1), (2, 4, 0), (1, 9, 0), (1, 10, 0), (5, 1, 2), (2, 5, 0), (1, 11, 0), (2, 6, 0), (1, 12, 0), (3, 3, 1), (6, 1, 2),
            (4, 2, 2), (1, 13, 0), (2, 7, 0), (3, 4, 1), (1, 14, 0),
        ],
        more: &[7, 5, 4, 4, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2],
        order: 2,
        most: 2,
    },
    RunLevels {
        end: 2,
        pairs: [
            (1, 1, 0), (2, 1, 0), (1, 2, 0), (3, 1, 0), (1, 3, 0), (2, 2, 0), (4, 1, 1), (1, 4, 0), (5, 1, 1), (1, 5, 0), (3, 2, 0), (2, 3, 0),
            (1, 6, 0), (6, 1, 1), (2, 4, 0), (1, 7, 0), (4, 2, 1), (7, 1, 2), (3, 3, 0), (1, 8, 0), (2, 5, 0), (8, 1, 2), (1, 9, 0), (3, 4, 0),
            (2, 6, 0), (5, 2, 1), (1, 10, 0), (9, 1, 2), (4, 3, 1),
        ],
        more: &[10, 6, 5, 4, 3, 3, 2, 2, 2, 2],
        order: 2,
        most: 3,
    },
    RunLevels {
        end: 2,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (1, 2, 0), (4, 1, 0), (5, 1, 0), (2, 2, 0), (1, 3, 0), (6, 1, 0), (3, 2, 0), (7, 1, 1), (1, 4, 0),
            (8, 1, 1), (2, 3, 0), (4, 2, 0), (1, 5, 0), (9, 1, 1), (5, 2, 0), (2, 4, 0), (1, 6, 0), (10, 1, 2), (3, 3, 0), (11, 1, 2), (1, 7, 0),
            (6, 2, 0), (3, 4, 0), (2, 5, 0), (12, 1, 2), (4, 3, 0),
        ],
        more: &[13, 7, 5, 4, 3, 2, 2],
        order: 2,
        most: 6,
    },
    RunLevels {
        end: 0,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0), (5, 1, 0), (1, 2, 0), (6, 1, 0), (7, 1, 0), (8, 1, 0), (2, 2, 0), (9, 1, 0), (1, 3, 0),
            (10, 1, 1), (3, 2, 0), (11, 1, 1), (4, 2, 0), (12, 1, 1), (1, 4, 0), (2, 3, 0), (13, 1, 1), (5, 2, 0), (14, 1, 1), (6, 2, 0), (1, 5, 0),
            (15, 1, 1), (3, 3, 0), (16, 1, 1), (2, 4, 0), (7, 2, 0),
        ],
        more: &[17, 8, 4, 3, 2],
        order: 2,
        most: 9,
    },
    RunLevels {
        end: 0,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0), (5, 1, 0), (6, 1, 0), (7, 1, 0), (1, 2, 0), (8, 1, 0), (9, 1, 0), (10, 1, 0), (11, 1, 0),
            (12, 1, 0), (2, 2, 0), (13, 1, 0), (1, 3, 0), (14, 1, 0), (15, 1, 0), (3, 2, 0), (16, 1, 0), (17, 1, 0), (18, 1, 0), (4, 2, 0), (19, 1, 0),
            (20, 1, 0), (2, 3, 0), (1, 4, 0), (5, 2, 0), (21, 1, 0),
        ],
        more: &[22, 6, 3, 2],
        order: 2,
        most: i32::MAX,
    },
];
const CHROMA: [RunLevels; 5] = [
    RunLevels {
        end: 58,
        pairs: [
            (1, 1, 1), (1, 2, 1), (1, 3, 1), (1, 4, 1), (1, 5, 1), (1, 6, 1), (1, 7, 1), (2, 1, 2), (1, 8, 1), (1, 9, 1), (1, 10, 1), (1, 11, 1),
            (1, 12, 1), (1, 13, 1), (1, 14, 1), (1, 15, 1), (3, 1, 3), (1, 16, 1), (1, 17, 1), (1, 18, 1), (1, 19, 1), (1, 20, 1), (1, 21, 1), (1, 22, 1),
            (2, 2, 2), (1, 23, 1), (1, 24, 1), (1, 25, 1), (4, 1, 3),
        ],
        more: &[5, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
        order: 2,
        most: 0,
    },
    RunLevels {
        end: 0,
        pairs: [
            (1, 1, 0), (1, 2, 0), (2, 1, 1), (1, 3, 0), (1, 4, 0), (1, 5, 0), (1, 6, 0), (3, 1, 2), (1, 7, 0), (1, 8, 0), (2, 2, 1), (1, 9, 0),
            (1, 10, 0), (1, 11, 0), (4, 1, 2), (1, 12, 0), (1, 13, 0), (1, 14, 0), (2, 3, 1), (1, 15, 0), (2, 4, 1), (5, 1, 3), (3, 2, 2), (1, 16, 0),
            (1, 17, 0), (1, 18, 0), (2, 5, 1), (1, 19, 0), (1, 20, 0),
        ],
        more: &[6, 4, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2],
        order: 0,
        most: 1,
    },
    RunLevels {
        end: 2,
        pairs: [
            (1, 1, 0), (2, 1, 0), (1, 2, 0), (3, 1, 1), (1, 3, 0), (4, 1, 1), (2, 2, 0), (1, 4, 0), (5, 1, 2), (1, 5, 0), (3, 2, 1), (2, 3, 0),
            (1, 6, 0), (6, 1, 2), (1, 7, 0), (2, 4, 0), (7, 1, 2), (1, 8, 0), (4, 2, 1), (1, 9, 0), (3, 3, 1), (2, 5, 0), (2, 6, 0), (8, 1, 2),
            (1, 10, 0), (1, 11, 0), (9, 1, 2), (5, 2, 2), (3, 4, 1),
        ],
        more: &[10, 6, 4, 4, 3, 3, 2, 2, 2, 2, 2],
        order: 1,
        most: 2,
    },
    RunLevels {
        end: 0,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0), (1, 2, 0), (5, 1, 1), (2, 2, 0), (6, 1, 1), (1, 3, 0), (7, 1, 1), (3, 2, 0), (8, 1, 1),
            (1, 4, 0), (2, 3, 0), (9, 1, 1), (4, 2, 0), (1, 5, 0), (10, 1, 1), (3, 3, 0), (5, 2, 1), (2, 4, 0), (11, 1, 1), (1, 6, 0), (12, 1, 1),
            (1, 7, 0), (6, 2, 1), (13, 1, 1), (2, 5, 0), (1, 8, 0),
        ],
        more: &[14, 7, 4, 3, 3, 2, 2, 2],
        order: 1,
        most: 4,
    },
    RunLevels {
        end: 0,
        pairs: [
            (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0), (5, 1, 0), (6, 1, 0), (7, 1, 0), (8, 1, 0), (1, 2, 0), (9, 1, 0), (10, 1, 0), (11, 1, 0),
            (2, 2, 0), (12, 1, 0), (13, 1, 0), (3, 2, 0), (14, 1, 0), (1, 3, 0), (15, 1, 0), (4, 2, 0), (16, 1, 0), (17, 1, 0), (5, 2, 0), (1, 4, 0),
            (2, 3, 0), (18, 1, 0), (6, 2, 0), (19, 1, 0), (1, 5, 0),
        ],
        more: &[20, 7, 3, 2, 2],
        order: 0,
        most: i32::MAX,
    },
];

/// Which of the six blocks have coefficients, for each code: in intra macroblocks and in others.
const CODED: [[u8; 2]; 64] = [
    [63, 0], [15, 15], [31, 63], [47, 31], [0, 16], [14, 32], [13, 47], [11, 13], [7, 14], [5, 11], [10, 12], [8, 5], [12, 10], [61, 7], [4, 48], [55,
    3], [1, 2], [2, 8], [59, 4], [3, 1], [62, 61], [9, 55], [6, 59], [29, 62], [45, 29], [51, 27], [23, 23], [39, 19], [27, 30], [46, 28], [53, 9],
    [30, 6], [43, 60], [37, 21], [60, 44], [16, 26], [21, 51], [28, 35], [19, 18], [35, 20], [42, 24], [26, 53], [44, 17], [32, 37], [58, 39], [24,
    45], [20, 58], [17, 43], [18, 42], [48, 46], [22, 36], [33, 33], [25, 34], [49, 40], [40, 52], [36, 49], [34, 50], [50, 56], [52, 25], [54, 22],
    [41, 54], [56, 57], [38, 41], [57, 38],
];
/// What a level is multiplied by for each quantiser: `SCALE` over a power of two.
const SHIFT: [u8; 64] = [
    14, 14, 14, 14, 14, 14, 14, 14, 13, 13, 13, 13, 13, 13, 13, 13, 13, 12, 12, 12, 12, 12, 12, 12, 11, 11, 11, 11, 11, 11, 11, 11, 11, 10, 10, 10,
    10, 10, 10, 10, 10, 9, 9, 9, 9, 9, 9, 9, 9, 8, 8, 8, 8, 8, 8, 8, 7, 7, 7, 7, 7, 7, 7, 7,
];
const SCALE: [u16; 64] = [
    32768, 36061, 38968, 42495, 46341, 50535, 55437, 60424, 32932, 35734, 38968, 42495, 46177, 50535, 55109, 59933, 65535, 35734, 38968, 42577, 46341,
    50617, 55027, 60097, 32809, 35734, 38968, 42454, 46382, 50576, 55109, 60056, 65535, 35734, 38968, 42495, 46320, 50515, 55109, 60076, 65535, 35744,
    38968, 42495, 46341, 50535, 55099, 60087, 65535, 35734, 38973, 42500, 46341, 50535, 55109, 60097, 32771, 35734, 38965, 42497, 46341, 50535, 55109,
    60099,
];
/// The thresholds of the smoothing.
const ALPHA: [u8; 64] = [
    0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 2, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 18, 20, 22, 24, 26, 28, 30, 33, 33, 35, 35, 36,
    37, 37, 39, 39, 42, 44, 46, 48, 50, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64,
];
const BETA: [u8; 64] = [
    0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 10, 10, 11, 11, 12, 13,
    14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 23, 24, 24, 25, 25, 26, 27,
];
const CLIP: [u8; 64] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 5,
    5, 5, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 9, 9, 9,
];
/// The order in which the coefficients of a field come, as places in rows of eight.
const FIELD_SCAN: [u8; 64] = [
    0, 8, 16, 1, 24, 32, 9, 17, 40, 48, 25, 2, 10, 56, 33, 18, 3, 41, 49, 26, 11, 19, 4, 57, 34, 12, 42, 27, 20, 50, 35, 28, 5, 13, 58, 43, 36, 21, 6,
    29, 51, 44, 14, 22, 37, 59, 52, 30, 45, 60, 38, 53, 46, 61, 54, 7, 62, 15, 23, 31, 39, 47, 55, 63,
];
/// The quantiser of the colours.
const CHROMA_QP: [u8; 64] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38,
    39, 40, 41, 42, 42, 43, 43, 44, 44, 45, 45, 46, 46, 47, 47, 48, 48, 48, 49, 49, 49, 50, 50, 50, 51,
];
/// How each kind of macroblock is divided, in the bits of `FORWARD` and those after it.
const PARTS: [u8; 30] = [
    0, 0, 0, 64, 128, 192, 192, 192, 0, 0, 0, 67, 131, 76, 140, 73, 137, 70, 134, 99, 163, 102, 166, 83, 147, 89, 153, 115, 179, 192,
];

/// The weights of coefficients (9.2): six values, and which of them each coefficient takes in one of four models. The last
/// of either is reserved, and taken as others do.
const WEIGHTS: [[u8; 6]; 4] = [[128, 98, 106, 116, 116, 128], [135, 143, 143, 160, 160, 213], [128, 98, 106, 116, 116, 128], [128; 6]];
const WEIGHTED: [[u32; 8]; 4] = [
    [0x00044455, 0x00333355, 0x03221155, 0x43221555, 0x43115555, 0x43155555, 0x55555555, 0x55555555],
    [0x00044455, 0x00444455, 0x03222155, 0x33221555, 0x33215555, 0x33155555, 0x55555555, 0x55555555],
    [0x00044355, 0x00443255, 0x04432155, 0x44321555, 0x43215555, 0x32155555, 0x55555555, 0x55555555],
    [0x00032155, 0x00432155, 0x04432155, 0x33332555, 0x22225555, 0x11155555, 0x55555555, 0x55555555],
];

// ---------- headers ----------

#[derive(Clone, PartialEq)]
struct Sequence {
    width: usize,
    height: usize,
    /// In macroblocks.
    across: usize,
    down: usize,
    progressive: bool,
    /// AVS+, whose headers say more.
    plus: bool,
    aspect: u8,
    rate: (u32, u32),
    /// No B pictures: each is shown as it comes.
    low_delay: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    I,
    P,
    B,
}

#[derive(Clone)]
struct Picture {
    kind: Kind,
    /// Coded as two fields, one after the other, and not as a frame.
    fields: bool,
    progressive: bool,
    top_first: bool,
    /// When it is shown, in fields.
    at: i32,
    /// The quantiser if it is the same for all.
    fixed: Option<usize>,
    qp: usize,
    /// References are not named, the nearest is meant.
    nearest: bool,
    /// Skipped macroblocks come as their count.
    runs: bool,
    /// What the smoothing's thresholds are shifted by, if there is any.
    smooth: Option<(i32, i32)>,
    /// The fields of AVS+ predict from the nearest one of the same kind.
    enhanced: bool,
    /// What the quantisers of the colours differ by.
    colours: [i32; 2],
    weights: Option<Box<[u8; 64]>>,
    arithmetic: bool,
}

impl Picture {
    fn read(d: &[u8], intra: bool, seq: &Sequence, newer: &mut bool) -> Option<Picture> {
        let mut b = Bits::new(d);
        b.skip(if seq.plus { 24 } else { 16 });
        let kind = match intra {
            true => Kind::I,
            false => [Kind::I, Kind::P, Kind::B, Kind::I][b.take(2) as usize],
        };
        if intra {
            if b.flag() {
                b.skip(24);
            }
            // streams of 2006 have no marker here: a frame of a progressive sequence and no first field tell them
            let v = b.look();
            *newer |= seq.plus || seq.low_delay || v >> 23 & 1 == 0 || v >> 21 & 3 != 0;
            b.skip(*newer as usize);
        } else if kind == Kind::I {
            return None;
        }
        let at = 2 * b.take(8) as i32;
        if seq.low_delay {
            ue(&mut b)?;
        }
        let progressive = b.flag();
        let fields = !progressive && !b.flag();
        if fields && seq.progressive {
            return None;
        }
        b.skip((fields && !intra) as usize);
        let top_first = b.flag();
        b.skip(1);
        let (fixed, qp) = (b.flag(), b.take(6) as usize);
        let (mut nearest, mut runs, mut enhanced) = (false, false, false);
        if intra {
            runs = fields && b.flag();
            b.skip(4);
        } else {
            nearest = if kind == Kind::B && !fields { true } else { b.flag() };
            enhanced = b.take(4) >> 2 & 1 == 1 && seq.plus && fields;
            runs |= b.flag();
        }
        let mut smooth = (!b.flag()).then_some((0, 0));
        if smooth.is_some() && b.flag() {
            smooth = Some((se(&mut b)?, se(&mut b)?));
        }
        let (mut colours, mut weights) = ([0; 2], None);
        if seq.plus && b.flag() {
            b.skip(1);
            if !b.flag() {
                colours = [se(&mut b)?, se(&mut b)?];
            }
            let (parameters, model) = (b.take(2) as usize, b.take(2) as usize);
            let mut values = WEIGHTS[parameters];
            if matches!(parameters, 1 | 2) {
                for v in &mut values {
                    *v = (*v as i32 + se(&mut b)?).try_into().ok()?;
                }
            }
            weights = Some(Box::new(std::array::from_fn(|i| values[(WEIGHTED[model][i / 8] >> (4 * (7 - i % 8)) & 15) as usize])));
        }
        let arithmetic = seq.plus && b.flag();
        let fixed = fixed.then_some(qp);
        (!b.over()).then_some(Picture { kind, fields, progressive, top_first, at, fixed, qp, nearest, runs, smooth, enhanced, colours, weights, arithmetic })
    }

    /// The quantiser of a plane's blocks.
    fn colour(&self, qp: usize, plane: usize) -> usize {
        CHROMA_QP[(qp as i32 + self.colours[plane - 1]).clamp(0, 63) as usize] as usize
    }
}

/// An unsigned Exp-Golomb code.
#[inline]
fn ue(b: &mut Bits) -> Option<usize> {
    let v = b.look();
    let n = v.leading_zeros() as usize;
    if n > 15 {
        return None;
    }
    b.skip(2 * n + 1);
    Some((v >> (31 - 2 * n)) as usize - 1)
}

/// A signed one.
#[inline]
fn se(b: &mut Bits) -> Option<i32> {
    let v = ue(b)? as i32;
    Some(if v & 1 == 1 { (v + 1) >> 1 } else { -(v >> 1) })
}

/// A unit without what was put into it to look like no start code: after two zero bytes 2 stands for its upper six bits.
fn plain(d: &[u8]) -> Cow<'_, [u8]> {
    if !d.windows(3).any(|w| w == [0, 0, 2]) {
        return Cow::Borrowed(d);
    }
    let (mut out, mut held, mut bits) = (Vec::with_capacity(d.len()), 0u32, 0);
    let mut zeros = 0;
    for &x in d {
        let n = if zeros >= 2 && x == 2 { 6 } else { 8 };
        zeros = if x == 0 { zeros + 1 } else { 0 };
        held = held << n | x as u32 >> (8 - n);
        bits += n;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    if bits > 0 {
        out.push((held << (8 - bits)) as u8);
    }
    Cow::Owned(out)
}

// ---------- pictures ----------

/// The frame being made.
struct Making {
    frame: Frame,
    picture: Picture,
    pts_us: Option<i64>,
}

/// A frame done and when it is to be shown.
struct Done {
    frame: Arc<Frame>,
    pts_us: Option<i64>,
    progressive: bool,
    top_first: bool,
}

/// How the latest reference picture's blocks moved, which some of a B picture's follow.
#[derive(Clone, Copy, Default)]
struct Moved {
    intra: bool,
    blocks: [Vector; 4],
}

#[derive(Default)]
pub struct Decoder {
    units: Units,
    seq: Option<Sequence>,
    /// Not one of the first streams, which lacked a bit.
    newer: bool,
    making: Option<Making>,
    /// The two reference pictures, the later one first, and when they are shown.
    refs: [Option<(Arc<Frame>, i32)>; 2],
    moved: Vec<Moved>,
    above: Above,
    /// The later reference picture until it is its turn.
    waiting: Option<Done>,
    /// When the picture that begins next is shown, as far as a packet said it.
    pts_us: Option<i64>,
    next_us: Option<i64>,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder::default()
    }

    /// The contents of a PES packet: the pictures that are ready to be shown.
    pub fn push(&mut self, data: &[u8], pts_us: Option<i64>, out: &mut Vec<Shown>) {
        for u in self.units.push(data, pts_us) {
            self.unit(&u, out);
        }
    }

    /// What is left when the stream ends.
    pub fn flush(&mut self, out: &mut Vec<Shown>) {
        if let Some(u) = self.units.rest() {
            self.unit(&u, out);
        }
        self.finish(out);
        if let Some(d) = self.waiting.take() {
            self.show(d, out);
        }
    }

    /// The stream was interrupted: nothing decoded before holds.
    pub fn reset(&mut self) {
        *self = Decoder { seq: self.seq.take(), newer: self.newer, ..Decoder::default() };
    }

    fn unit(&mut self, u: &Unit, out: &mut Vec<Shown>) {
        let (code, body) = (u.data[0], &u.data[1..]);
        self.pts_us = u.pts_us.or(self.pts_us);
        match code {
            0x00..=0xAF => self.slice(code as usize, &plain(body)),
            0xB0 => {
                self.finish(out);
                self.sequence(body);
            }
            0xB1 => self.finish(out),
            0xB3 | 0xB6 => {
                self.finish(out);
                self.start(&plain(body), code == 0xB3);
            }
            _ => {}
        }
    }

    fn sequence(&mut self, d: &[u8]) {
        let mut b = Bits::new(d);
        let profile = b.take(8);
        b.skip(8);
        let progressive = b.flag();
        let (width, height) = (b.take(14) as usize, b.take(14) as usize);
        let chroma = b.take(2);
        b.skip(3);
        let (aspect, rate) = (b.take(4) as u8, b.take(4) as usize);
        b.skip(18 + 1 + 12);
        let low_delay = b.flag();
        let whole = matches!(profile, 0x20 | 0x48) && !b.over() && chroma == 1 && (1..=4096).contains(&width) && (1..=2304).contains(&height);
        let seq = whole.then(|| Sequence {
            width,
            height,
            across: width.div_ceil(16),
            progressive,
            plus: profile == 0x48,
            down: if progressive { height.div_ceil(16) } else { 2 * height.div_ceil(32) },
            aspect,
            rate: RATES.get(rate).copied().unwrap_or(RATES[0]),
            low_delay,
        });
        if seq != self.seq {
            // another picture size: the pictures so far predict nothing any more
            self.refs = [None, None];
            let (w, h) = seq.as_ref().map_or((0, 0), |s| (s.across, s.down));
            self.moved = vec![Moved { intra: true, ..Moved::default() }; w * h];
            self.above = Above::new(w);
            self.seq = seq;
        }
    }

    fn start(&mut self, d: &[u8], intra: bool) {
        let pts_us = self.pts_us.take();
        let Some(seq) = &self.seq else { return };
        let Some(picture) = Picture::read(d, intra, seq, &mut self.newer) else { return };
        if self.refs.iter().flatten().count() < picture.kind as usize {
            return;
        }
        // what does not come stays as it was
        let frame = self.refs[0].as_ref().map_or_else(|| Frame::new(seq.across * 16, seq.down * 16), |f| (*f.0).clone());
        self.making = Some(Making { frame, picture, pts_us });
    }

    /// The frame at hand is complete, as far as it came.
    fn finish(&mut self, out: &mut Vec<Shown>) {
        let Some(Making { frame, picture: p, pts_us }) = self.making.take() else { return };
        let frame = Arc::new(frame);
        let done = Done { frame: frame.clone(), pts_us, progressive: p.progressive, top_first: p.top_first };
        if p.kind == Kind::B || self.seq.as_ref().is_some_and(|s| s.low_delay) {
            self.show(done, out);
        } else if let Some(d) = self.waiting.replace(done) {
            self.show(d, out);
        }
        if p.kind != Kind::B {
            self.refs = [Some((frame, p.at)), self.refs[0].take()];
        }
    }

    fn show(&mut self, d: Done, out: &mut Vec<Shown>) {
        let Some(s) = &self.seq else { return };
        let duration_us = 1_000_000 * s.rate.1 as i64 / s.rate.0 as i64;
        let pts_us = d.pts_us.or(self.next_us);
        self.next_us = pts_us.map(|t| t + duration_us);
        let aspect = match s.aspect {
            2 => (4, 3),
            3 => (16, 9),
            4 => (221, 100),
            _ => (s.width as u32, s.height as u32),
        };
        let (width, height) = (s.width, s.height);
        out.push(Shown { frame: d.frame, width, height, aspect, pts_us, duration_us, interlaced: !d.progressive, top_first: d.top_first });
    }

    fn slice(&mut self, number: usize, d: &[u8]) {
        let (Some(m), Some(seq)) = (&mut self.making, &self.seq) else { return };
        let mut b = Bits::new(d);
        let row = if seq.height > 2800 { (b.take(3) as usize) << 7 | number } else { number };
        // the bit that ends the slice is the last one set
        let Some(last) = d.iter().rposition(|x| *x != 0) else { return };
        let refs = [&self.refs[0], &self.refs[1]].map(|r| r.as_ref().map(|(f, at)| (&**f, *at)));
        let mut s = Slice {
            end: last * 8 + 7 - d[last].trailing_zeros() as usize,
            b,
            lists: [References::new(&m.picture, 0, refs), References::new(&m.picture, 1, refs)],
            p: &m.picture,
            seq,
            refs: refs.map(|r| r.map(|r| r.0)),
            cur: &mut m.frame,
            moved: &mut self.moved,
            above: &mut self.above,
            left: Left::default(),
            at: Place::default(),
            fixed: m.picture.fixed.is_some(),
            qp: m.picture.qp,
            coded: 0,
            default: if self.newer { -1 } else { 2 },
            code: None,
            corrected: 0,
            mvd: [[0; 2]; 24],
            mv: [NOWHERE; 24],
            pred: [0; 384],
        };
        s.decode(row);
    }
}

// ---------- references ----------

/// What a block refers to: the later reference picture, the one before it, or the first field of the picture at hand.
#[derive(Clone, Copy)]
enum Whose {
    Later,
    Earlier,
    This,
}

/// The pictures or fields that the blocks of a frame or of one field may be predicted from (9.4.5).
struct References {
    of: [(Whose, usize); 4],
    /// How far away they are, in fields.
    distance: [i32; 4],
    /// 512 over it.
    inverse: [i32; 4],
    /// Where the forward and the backward ones begin.
    base: [usize; 2],
    /// When the two reference pictures are shown.
    at: [i32; 2],
}

impl References {
    fn new(p: &Picture, field: usize, refs: [Option<(&Frame, i32)>; 2]) -> References {
        use Whose::*;
        let at = refs.map(|r| r.map_or(0, |r| r.1));
        let (first, second) = (!p.top_first as usize, p.top_first as usize);
        let (now, [later, earlier], f) = (p.at, at, field as i32);
        let before = (Earlier, 0, now - earlier);
        let (of, base) = match (p.kind, p.fields) {
            (Kind::B, false) => ([(Later, 0, later - now), before, before, before], [1, 0]),
            (_, false) => ([(Later, 0, now - later), before, before, before], [0, 0]),
            (Kind::I, _) => ([(This, first, 1); 4], [0, 0]),
            (Kind::P, _) if field == 0 => (
                [(Later, second, now - later - 1), (Later, first, now - later), (Earlier, second, now - earlier - 1), (Earlier, first, now - earlier)],
                [0, 0],
            ),
            (Kind::P, _) => ([(This, first, 1), (Later, second, now - later), (Later, first, now - later + 1), (Earlier, second, now - earlier)], [0, 0]),
            (Kind::B, _) => (
                [
                    (Later, first, later - now - f),
                    (Later, second, later + 1 - now - f),
                    (Earlier, second, now + f - earlier - 1),
                    (Earlier, first, now + f - earlier),
                ],
                [2, 0],
            ),
        };
        let distance = of.map(|r| r.2 & 511);
        References { of: of.map(|r| (r.0, r.1)), distance, inverse: distance.map(|d| if d > 0 { 512 / d } else { 0 }), base, at }
    }
}

// ---------- slices ----------

/// Quarters of a sample to the right and down, the reference and how far away it is.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Vector {
    x: i16,
    y: i16,
    distance: i16,
    /// Below zero there is none.
    to: i16,
    /// The number that the reference was named by, if it was.
    named: i16,
}

const fn none(to: i16) -> Vector {
    Vector { x: 0, y: 0, distance: 1, to, named: 0 }
}

/// Not in the picture or not decoded yet.
const NOWHERE: Vector = none(-1);
const INTRA_BLOCK: Vector = none(-2);
/// Not predicted from this direction.
const OTHER_WAY: Vector = none(-3);

// where the vectors are in `Slice::mv`: what is left, above and around the four of the macroblock at hand
//    D3 B2 B3 C2
//    A1 X0 X1  -
//    A3 X2 X3  -
// and the same for the backward ones
const A1: usize = 4;
const B2: usize = 1;
const B3: usize = 2;
const C2: usize = 3;
const X: [usize; 4] = [5, 6, 9, 10];
const BACK: usize = 12;

/// How a vector is predicted (9.9.1).
#[derive(Clone, Copy, PartialEq)]
enum Guess {
    Median,
    Left,
    Top,
    TopRight,
    /// A skipped macroblock: nothing is added, and it stands still where a neighbour does.
    Still,
    /// The same without standing still.
    Alone,
}

/// How many blocks across and down a vector is for.
type Size = (usize, usize);

const WHOLE: Size = (2, 2);
const WIDE: Size = (2, 1);
const TALL: Size = (1, 2);
const BLOCK: Size = (1, 1);

/// The kinds of macroblocks; after the B ones up to `B_BLOCKS` come the ones in two halves, as `PARTS` says.
const P_SKIP: usize = 1;
const P_BLOCKS: usize = 5;
const B_SKIP: usize = 6;
const B_DIRECT: usize = 7;
const B_BLOCKS: usize = 29;
/// Which half is predicted forward, backward and both ways alike, and which edges are within.
const FORWARD: [u8; 2] = [1, 2];
const BACKWARD: [u8; 2] = [4, 8];
const BOTH: [u8; 2] = [16, 32];
const ACROSS: u8 = 64;
const DOWN: u8 = 128;

/// What is kept of the row of macroblocks above, before it was smoothed.
#[derive(Default)]
struct Above {
    planes: [Vec<u8>; 3],
    qp: Vec<usize>,
    modes: Vec<i8>,
    mv: [Vec<Vector>; 2],
    told: Vec<Told>,
}

/// What the arithmetic code goes by in the macroblocks to the left and above.
#[derive(Clone, Copy, Default)]
struct Told {
    /// Neither skipped nor following another picture.
    own: bool,
    /// The colours are not predicted in the usual way.
    colour: bool,
    coded: u8,
}

impl Above {
    fn new(across: usize) -> Above {
        let planes = [vec![0; across * 16], vec![0; across * 8], vec![0; across * 8]];
        Above { planes, qp: vec![0; across], modes: vec![0; across * 2], mv: [(); 2].map(|_| vec![NOWHERE; across * 2 + 1]), told: vec![Told::default(); across] }
    }
}

/// And of the macroblock to the left: its last column, and the sample above that.
#[derive(Default)]
struct Left {
    planes: [[u8; 16]; 3],
    corner: [u8; 3],
    qp: usize,
    modes: [i8; 2],
    told: Told,
}

/// Where the macroblock at hand is.
#[derive(Default, Clone, Copy)]
struct Place {
    x: usize,
    /// The row within the frame or the field, which one it is, and the first row of the field in it.
    row: usize,
    field: usize,
    /// How far apart its lines are, in lines of the frame, and on which the first one is.
    every: usize,
    first: usize,
    /// What there is around it: left, above, above to the right.
    left: bool,
    above: bool,
    right: bool,
}

struct Slice<'a> {
    b: Bits<'a>,
    end: usize,
    p: &'a Picture,
    seq: &'a Sequence,
    refs: [Option<&'a Frame>; 2],
    /// For the frame or the first field, and for the second field.
    lists: [References; 2],
    cur: &'a mut Frame,
    moved: &'a mut [Moved],
    above: &'a mut Above,
    left: Left,
    at: Place,
    fixed: bool,
    qp: usize,
    /// Which of the four blocks and of the two of colour have coefficients.
    coded: u8,
    /// What a macroblock without intra modes counts as when the ones next to it guess theirs.
    default: i8,
    mv: [Vector; 24],
    /// The arithmetic decoder of AVS+, and what it goes by besides: the last correction of the quantiser and those of the
    /// vectors, in their places.
    code: Option<Box<Arithmetic>>,
    corrected: i32,
    mvd: [[i16; 2]; 24],
    pred: [u8; 384],
}

impl Slice<'_> {
    fn decode(&mut self, from: usize) -> Option<()> {
        let half = if self.p.fields { self.seq.down / 2 } else { self.seq.down };
        if from >= self.seq.down {
            return None;
        }
        if self.p.fixed.is_none() {
            (self.fixed, self.qp) = (self.b.flag(), self.b.take(6) as usize);
        }
        if (self.p.kind != Kind::I || from >= half) && self.b.flag() {
            // weighted prediction, which nobody was seen to send
            return None;
        }
        if self.p.arithmetic {
            self.b.at = self.b.at.next_multiple_of(8);
            self.code = Some(Box::new(Arithmetic::new(&mut self.b)));
        }
        let mut skipped = None;
        for y in from..self.seq.down {
            let (field, row) = (y / half, y % half);
            let first = if self.p.fields { field ^ !self.p.top_first as usize } else { 0 };
            self.at = Place { x: 0, row, field, every: 1 + self.p.fields as usize, first, left: false, above: y > from && row > 0, right: false };
            self.left.modes = [-1; 2];
            (0..24).step_by(4).for_each(|i| (self.mv[i], self.mvd[i]) = (NOWHERE, [0; 2]));
            for x in 0..self.seq.across {
                self.at.x = x;
                self.at.left = x > 0;
                self.at.right = self.at.above && x + 1 < self.seq.across;
                if self.macroblock(y * self.seq.across + x, &mut skipped)? {
                    return Some(());
                }
            }
        }
        Some(())
    }

    /// Whether the slice ends with it.
    fn macroblock(&mut self, index: usize, skipped: &mut Option<usize>) -> Option<bool> {
        let x = self.at.x;
        for (b, above) in self.above.mv.iter().enumerate() {
            let mv = &mut self.mv[b * BACK..];
            mv[B2..=B3].copy_from_slice(if self.at.above { &above[2 * x..2 * x + 2] } else { &[NOWHERE; 2] });
            mv[C2] = if self.at.right { above[2 * x + 2] } else { NOWHERE };
            if !(self.at.above && self.at.left) {
                mv[0] = NOWHERE;
            }
            X.iter().for_each(|i| self.mvd[b * BACK + i] = [0; 2]);
        }
        let mut skip = false;
        if self.p.kind == Kind::I && self.at.field == 0 {
            self.intra(None, index)?;
        } else {
            let (first, last) = if self.p.kind == Kind::B { (B_SKIP, B_BLOCKS) } else { (P_SKIP, P_BLOCKS) };
            let run = match skipped.take() {
                _ if !self.p.runs => 0,
                Some(n) => n,
                None => self.run()?,
            };
            skip = run > 0;
            let kind = if skip {
                *skipped = Some(run - 1);
                first
            } else {
                first + self.kind()?
            };
            if kind > last {
                self.intra(Some(kind - last - 1), index)?;
            } else {
                self.inter(kind, index)?;
            }
        }
        // what the next ones refer to
        (0..24).step_by(4).for_each(|i| (self.mv[i], self.mvd[i]) = (self.mv[i + 2], self.mvd[i + 2]));
        for (b, above) in self.above.mv.iter_mut().enumerate() {
            above[2 * x..2 * x + 2].copy_from_slice(&self.mv[b * BACK + X[2]..][..2]);
        }
        let run_over = skipped.is_none_or(|n| n == 0);
        match &mut self.code {
            Some(c) if self.b.at < self.end + 64 => Some((!skip || run_over) && c.last(&mut self.b)),
            None if !self.b.over() => Some(x + 1 == self.seq.across && run_over && self.b.at >= self.end),
            _ => None,
        }
    }

    /// Where the macroblock begins in a plane and how far apart its lines are there.
    fn place(&self, plane: usize) -> (usize, usize) {
        let (width, size) = if plane == 0 { (self.cur.width, 16) } else { (self.cur.width / 2, 8) };
        ((self.at.row * size * self.at.every + self.at.first) * width + self.at.x * size, width * self.at.every)
    }

    // ---------- intra ----------

    fn intra(&mut self, code: Option<usize>, index: usize) -> Option<()> {
        let x = self.at.x;
        let mut above = if self.at.above { [self.above.modes[2 * x], self.above.modes[2 * x + 1]] } else { [-1; 2] };
        let mut modes = [0i8; 4];
        for (i, mode) in modes.iter_mut().enumerate() {
            // the lower one of what is to the left and above, or the average of both sides
            let near = self.left.modes[i / 2].min(above[i % 2]);
            let guess = if near < 0 { 2 } else { near };
            *mode = match &mut self.code {
                Some(c) => c.mode(&mut self.b, guess),
                None if self.b.flag() => guess,
                None => {
                    let m = self.b.take(2) as i8;
                    m + (m >= guess) as i8
                }
            };
            (self.left.modes[i / 2], above[i % 2]) = (*mode, *mode);
        }
        self.above.modes[2 * x..2 * x + 2].copy_from_slice(&above);
        let mut told = Told { own: true, ..Told::default() };
        let around = self.told();
        let mut colour = match &mut self.code {
            Some(c) => c.colour_mode(&mut self.b, around.iter().filter(|t| t.colour).count()),
            None => ue(&mut self.b).filter(|m| *m <= 6)? as i8,
        };
        told.colour = colour != 0;
        // other ways where there is nothing to the left or above
        let instead = |table: &[i8], mode: &mut i8| {
            *mode = table[*mode as usize].max(0);
        };
        if !self.at.left {
            [0, 2].iter().for_each(|&i| instead(&[0, -1, 6, -1, -1, 7, 6, 7], &mut modes[i]));
            instead(&[5, -1, 2, -1, 6, 5, 6], &mut colour);
        }
        if !self.at.above {
            [0, 1].iter().for_each(|&i| instead(&[-1, 1, 5, -1, -1, 5, 7, 7], &mut modes[i]));
            instead(&[4, 1, -1, -1, 4, 6, 6], &mut colour);
        }
        self.coded = match (&mut self.code, code) {
            (Some(c), _) => c.coded(&mut self.b, around),
            (None, Some(c)) => CODED.get(c)?[0],
            (None, None) => CODED.get(ue(&mut self.b)?)?[0],
        };
        told.coded = self.coded;
        (self.left.told, self.above.told[x]) = (told, told);
        self.quantiser()?;
        for (i, mode) in modes.into_iter().enumerate() {
            let (top, left) = self.around(i);
            let (at, stride) = self.place(0);
            let at = at + (i / 2) * 8 * stride + (i % 2) * 8;
            let ways = [Way::Down, Way::Across, Way::Both, Way::DownLeft, Way::DownRight, Way::Left, Way::Top, Way::Flat];
            ways[mode as usize].fill(&mut self.cur.y[at..], stride, &top, &left);
            if self.coded >> i & 1 == 1 {
                self.residual(&INTRA, 1, self.qp, 0, at)?;
            }
        }
        for plane in 1..3 {
            let (at, stride) = self.place(plane);
            let (mut top, mut left) = ([0u8; 10], [0u8; 10]);
            let row = &self.above.planes[plane];
            top[1..9].copy_from_slice(&row[x * 8..][..8]);
            top[9] = if self.at.right { row[x * 8 + 8] } else { top[8] };
            left[1..9].copy_from_slice(&self.left.planes[plane][..8]);
            left[9] = left[8];
            let corner = (self.at.left && self.at.above).then_some(self.left.corner[plane]);
            (top[0], left[0]) = (corner.unwrap_or(top[1]), corner.unwrap_or(left[1]));
            let ways = [Way::Both, Way::Across, Way::Down, Way::Plane, Way::Left, Way::Top, Way::Flat];
            ways[colour as usize].fill(&mut planes(self.cur)[plane][at..], stride, &top, &left);
        }
        self.colours()?;
        for b in [0, BACK] {
            X.iter().for_each(|i| self.mv[b + i] = INTRA_BLOCK);
        }
        self.smooth(0);
        if self.p.kind != Kind::B {
            self.moved[index].intra = true;
        }
        Some(())
    }

    /// The samples above block `i` and to its left, from the corner on.
    fn around(&self, i: usize) -> ([u8; 18], [u8; 18]) {
        let (mut top, mut left) = ([0u8; 18], [0u8; 18]);
        let (at, stride) = self.place(0);
        let (y, x) = (&self.cur.y[at..], self.at.x * 16);
        let (row, column) = (&self.above.planes[0], &self.left.planes[0]);
        let corner;
        match i {
            0 => {
                top[1..17].copy_from_slice(&row[x..x + 16]);
                left[1..17].copy_from_slice(column);
                corner = (self.at.left && self.at.above).then_some(self.left.corner[0]);
            }
            1 => {
                top[1..9].copy_from_slice(&row[x + 8..x + 16]);
                (1..9).for_each(|k| left[k] = y[(k - 1) * stride + 7]);
                if self.at.right {
                    top[9..17].copy_from_slice(&row[x + 16..x + 24]);
                }
                corner = self.at.above.then(|| row[x + 7]);
            }
            2 => {
                top[1..17].copy_from_slice(&y[7 * stride..][..16]);
                left[1..9].copy_from_slice(&column[8..]);
                corner = self.at.left.then_some(column[7]);
            }
            _ => {
                top[1..9].copy_from_slice(&y[7 * stride + 8..][..8]);
                (1..9).for_each(|k| left[k] = y[(k + 7) * stride + 7]);
                corner = Some(y[7 * stride + 7]);
            }
        }
        if i == 3 || i == 1 && !self.at.right {
            let last = top[8];
            top[9..].fill(last);
        }
        if i > 0 {
            let last = left[8];
            left[9..].fill(last);
        }
        (top[17], left[17]) = (top[16], left[16]);
        (top[0], left[0]) = (corner.unwrap_or(top[1]), corner.unwrap_or(left[1]));
        (top, left)
    }

    // ---------- coefficients ----------

    /// What the arithmetic code goes by: what is to the left and above, or as if everything was coded there.
    fn told(&self) -> [Told; 2] {
        let none = Told { coded: 63, ..Told::default() };
        [if self.at.left { self.left.told } else { none }, if self.at.above { self.above.told[self.at.x] } else { none }]
    }

    /// The count of skipped macroblocks that comes.
    fn run(&mut self) -> Option<usize> {
        match &mut self.code {
            Some(c) => c.unary(&mut self.b, [0, 1, 2, 3], self.seq.across * self.seq.down),
            None => ue(&mut self.b),
        }
    }

    /// The kind of the macroblock, counted from the skipped one on.
    fn kind(&mut self) -> Option<usize> {
        let runs = self.p.runs as usize;
        let around = self.told();
        Some(match &mut self.code {
            None => ue(&mut self.b)? + runs,
            Some(c) if self.p.kind == Kind::B => match c.bit(&mut self.b, 9 + around.iter().filter(|t| t.own).count()) {
                false => runs,
                true => 1 + runs + c.unary(&mut self.b, [12, 13, 14, 15, 16, 17, 18], 23 - runs)?,
            },
            // the intra ones come first
            Some(c) => match c.unary(&mut self.b, [4, 5, 6, 7, 8], 5 - runs)? {
                0 => 5,
                n => n - 1 + runs,
            },
        })
    }

    fn quantiser(&mut self) -> Option<()> {
        let was = std::mem::take(&mut self.corrected);
        if self.coded != 0 && !self.fixed {
            self.corrected = match &mut self.code {
                Some(c) => {
                    let n = c.unary(&mut self.b, [54 + (was != 0) as usize, 56, 57], 64)? as i32;
                    if n & 1 == 1 { (n + 1) / 2 } else { -((n + 1) / 2) }
                }
                None => se(&mut self.b)?,
            };
            self.qp = (self.qp as i32 + self.corrected) as usize & 63;
        }
        Some(())
    }

    fn colours(&mut self) -> Option<()> {
        for plane in 1..3 {
            if self.coded >> (3 + plane) & 1 == 1 {
                self.residual(&CHROMA, 0, self.p.colour(self.qp, plane), plane, self.place(plane).0)?;
            }
        }
        Some(())
    }

    /// The levels of a block and how far each is from the one after it, the last one first, and how many there are.
    fn levels(&mut self, tables: &[RunLevels], order: usize) -> Option<([(i32, usize); 64], usize)> {
        let (mut levels, mut n, mut table) = ([(0i32, 0usize); 64], 0, 0);
        loop {
            let t = &tables[table];
            let c = golomb(&mut self.b, t.order)?;
            let (level, run);
            if c >= ESCAPE {
                run = ((c - ESCAPE) >> 1) + 1;
                let more = t.more.get(run - 1).copied().unwrap_or(1) as i32;
                let size = golomb(&mut self.b, order)? as i32 + more;
                while size > tables[table].most {
                    table += 1;
                }
                level = if (c - ESCAPE) & 1 == 0 { -size } else { size };
            } else if c == t.end {
                return Some((levels, n));
            } else {
                let i = c - (c > t.end) as usize;
                let (size, r, on) = t.pairs[i >> 1];
                run = r as usize;
                level = if i & 1 == 1 { -size as i32 } else { size as i32 };
                table += on as usize;
            }
            *levels.get_mut(n)? = (level, run);
            n += 1;
        }
    }

    /// Adds the block that comes to the samples at `at`.
    fn residual(&mut self, tables: &[RunLevels], order: usize, qp: usize, plane: usize, at: usize) -> Option<()> {
        let (levels, n) = match &mut self.code {
            Some(c) => c.levels(&mut self.b, self.p.fields, plane > 0)?,
            None => self.levels(tables, order)?,
        };
        // the last one that came is the first of the block
        let scan = if self.p.fields { &FIELD_SCAN } else { &ZIGZAG };
        let (scale, shift) = (SCALE[qp] as i32, SHIFT[qp]);
        let mut x = [[0i32; 8]; 8];
        let mut place = 0;
        for &(level, run) in levels[..n].iter().rev() {
            place += run;
            let i = *scan.get(place - 1)? as usize;
            let level = match &self.p.weights {
                Some(w) => ((level as i64 * w[i] as i64 >> 3) * scale as i64) >> 4,
                None => level as i64 * scale as i64,
            };
            x[i >> 3][i & 7] = ((level + (1 << (shift - 1))) >> shift) as i16 as i32;
        }
        if n == 1 && place == 1 {
            x = [[(x[0][0].clamp(-4096, 4095) + 8) >> 4; 8]; 8];
        } else {
            inverse(&mut x);
        }
        let stride = self.place(plane).1;
        let samples = &mut planes(self.cur)[plane][at..];
        for (line, x) in samples.chunks_mut(stride).zip(&x) {
            line[..8].iter_mut().zip(x).for_each(|(s, x)| *s = (*s as i32 + x).clamp(0, 255) as u8);
        }
        Some(())
    }

    // ---------- motion ----------

    fn inter(&mut self, kind: usize, index: usize) -> Option<()> {
        if self.p.kind == Kind::B {
            self.both_ways(kind, index)?;
        } else {
            self.forward(kind)?;
            self.moved[index] = Moved { intra: false, blocks: X.map(|i| self.mv[i]) };
        }
        self.predict(PARTS[kind] != 0);
        self.left.modes = [self.default; 2];
        self.above.modes[2 * self.at.x..][..2].fill(self.default);
        let around = self.told();
        self.coded = match &mut self.code {
            _ if kind == P_SKIP || kind == B_SKIP => 0,
            Some(c) => c.coded(&mut self.b, around),
            None => CODED.get(ue(&mut self.b)?)?[1],
        };
        let told = Told { own: kind != B_SKIP && kind != B_DIRECT, colour: false, coded: self.coded };
        (self.left.told, self.above.told[self.at.x]) = (told, told);
        self.quantiser()?;
        if self.coded != 0 {
            let (at, stride) = self.place(0);
            for i in 0..4 {
                if self.coded >> i & 1 == 1 {
                    self.residual(&INTER, 0, self.qp, 0, at + (i / 2) * 8 * stride + (i % 2) * 8)?;
                }
            }
            self.colours()?;
        }
        self.smooth(kind);
        Some(())
    }

    /// The reference that the block at `at` names, as a place in the list.
    fn reference(&mut self, at: usize) -> Option<usize> {
        let base = self.lists[self.at.field].base[at / BACK];
        let several = self.p.kind == Kind::P && self.p.fields;
        let named = match self.p.kind {
            Kind::P => true,
            Kind::B => self.p.fields,
            Kind::I => false,
        };
        let n = match &mut self.code {
            _ if self.p.nearest || !named => 0,
            Some(c) => c.reference(&mut self.b, [at - 1, at - 4].map(|i| self.mv[i].named > 0), self.p.kind == Kind::B, if several { 3 } else { 1 })?,
            None => self.b.take(1 + several as usize) as usize,
        };
        (self.mv[at].to, self.mv[at].named) = ((base + n) as i16, n as i16);
        Some(base + n)
    }

    /// The references of the blocks at `at`, those of them that are `there`.
    fn references<const N: usize>(&mut self, at: [usize; N], there: [bool; N]) -> Option<[usize; N]> {
        let mut out = [0; N];
        for i in (0..N).filter(|i| there[*i]) {
            out[i] = self.reference(at[i])?;
        }
        Some(out)
    }

    fn forward(&mut self, kind: usize) -> Option<()> {
        use Guess::*;
        match kind {
            P_SKIP => self.vector(X[0], C2, Still, WHOLE, self.p.enhanced as usize),
            2 => {
                let r = self.reference(X[0])?;
                self.vector(X[0], C2, Median, WHOLE, r)
            }
            3 => {
                let r = self.references([X[0], X[2]], [true; 2])?;
                self.vector(X[0], C2, Top, WIDE, r[0])?;
                self.vector(X[2], A1, Left, WIDE, r[1])
            }
            4 => {
                let r = self.references([X[0], X[1]], [true; 2])?;
                self.vector(X[0], B3, Left, TALL, r[0])?;
                self.vector(X[1], C2, TopRight, TALL, r[1])
            }
            _ => {
                let r = self.references(X, [true; 4])?;
                (0..4).try_for_each(|i| self.vector(X[i], X[i] - 3, Median, BLOCK, r[i]))
            }
        }
    }

    fn both_ways(&mut self, kind: usize, index: usize) -> Option<()> {
        use Guess::*;
        X.iter().for_each(|i| (self.mv[*i], self.mv[*i + BACK]) = (OTHER_WAY, OTHER_WAY));
        // the second field of AVS+ goes by the first one of the later picture
        let index = index - if self.p.enhanced { self.at.field * self.seq.across * self.seq.down / 2 } else { 0 };
        let still = self.moved[index].intra;
        let base = self.lists[self.at.field].base;
        match kind {
            B_SKIP | B_DIRECT if still => {
                self.vector(X[0], C2, Alone, WHOLE, base[0])?;
                self.vector(X[0] + BACK, C2 + BACK, Alone, WHOLE, base[1])?;
            }
            B_SKIP | B_DIRECT => (0..4).for_each(|i| self.follow(i, index)),
            8 | 10 => {
                let r = self.reference(X[0])?;
                self.vector(X[0], C2, Median, WHOLE, r)?;
                if kind == 10 {
                    self.mirror(X[0], WHOLE);
                }
            }
            9 => {
                let r = self.reference(X[0] + BACK)?;
                self.vector(X[0] + BACK, C2 + BACK, Median, WHOLE, r)?;
            }
            B_BLOCKS => {
                let how = [(); 4].map(|_| match &mut self.code {
                    Some(c) => c.part(&mut self.b),
                    None => self.b.take(2) as u8,
                });
                let forward = self.references(X, how.map(|h| h == 1 || h == 3))?;
                let backward = self.references(X.map(|i| i + BACK), how.map(|h| h == 2))?;
                // where the other picture's macroblock did not move, all such blocks go like the first of them
                let mut like: Option<[Vector; 2]> = None;
                for i in 0..4 {
                    match how[i] {
                        0 if still => {
                            let vectors = match like {
                                Some(v) => v,
                                None => {
                                    let kept = [self.mv[X[0]], self.mv[X[0] + BACK]];
                                    self.vector(X[0], C2, Alone, BLOCK, base[0])?;
                                    self.vector(X[0] + BACK, C2 + BACK, Alone, BLOCK, base[1])?;
                                    let v = [self.mv[X[0]], self.mv[X[0] + BACK]];
                                    [self.mv[X[0]], self.mv[X[0] + BACK]] = kept;
                                    v
                                }
                            };
                            [self.mv[X[i]], self.mv[X[i] + BACK]] = vectors;
                            like = Some(vectors);
                        }
                        0 => self.follow(i, index),
                        1 | 3 => {
                            self.vector(X[i], X[i] - 3, Median, BLOCK, forward[i])?;
                            if how[i] == 3 {
                                self.mirror(X[i], BLOCK);
                            }
                        }
                        _ => {}
                    }
                }
                for i in (0..4).filter(|i| how[*i] == 2) {
                    self.vector(X[i] + BACK, X[i] + BACK - 3, Median, BLOCK, backward[i])?;
                }
            }
            _ => {
                let parts = PARTS[kind];
                // two halves, one above the other or side by side
                let (halves, size) = if kind & 1 == 1 { ([(X[0], C2, Top), (X[2], A1, Left)], WIDE) } else { ([(X[0], B3, Left), (X[1], C2, TopRight)], TALL) };
                let forward = self.references(halves.map(|h| h.0), FORWARD.map(|f| parts & f != 0))?;
                let backward = self.references(halves.map(|h| h.0 + BACK), BACKWARD.map(|f| parts & f != 0))?;
                for (i, (at, right, guess)) in halves.into_iter().enumerate() {
                    if parts & FORWARD[i] != 0 {
                        self.vector(at, right, guess, size, forward[i])?;
                    }
                    if parts & BOTH[i] != 0 {
                        self.mirror(at, size);
                    }
                }
                for (i, (at, right, guess)) in halves.into_iter().enumerate() {
                    if parts & BACKWARD[i] != 0 {
                        self.vector(at + BACK, right + BACK, guess, size, backward[i])?;
                    }
                }
            }
        }
        Some(())
    }

    fn spread(&mut self, at: usize, size: Size) {
        let v = self.mv[at];
        for y in 0..size.1 {
            self.mv[at + 4 * y..][..size.0].fill(v);
        }
    }

    /// Predicts the vector at `at` from those around it, `right` being the one above to the right, and corrects it.
    fn vector(&mut self, at: usize, right: usize, guess: Guess, size: Size, to: usize) -> Option<()> {
        let (a, b, mut c) = (self.mv[at - 1], self.mv[at - 4], self.mv[right]);
        if c.to == NOWHERE.to || at % BACK == X[3] {
            c = self.mv[at - 5];
        }
        let list = &self.lists[self.at.field];
        let to = to as i16;
        let coded = !matches!(guess, Guess::Still | Guess::Alone);
        let mut v = Vector { x: 0, y: 0, distance: list.distance[to as usize] as i16, to, named: if coded { self.mv[at].named } else { 0 } };
        let stands = |n: &Vector| n.to == NOWHERE.to || (n.x, n.y, n.to) == (0, 0, to);
        let found = match (a.to >= 0, b.to >= 0, c.to >= 0) {
            _ if guess == Guess::Still && (stands(&a) || stands(&b)) => Some(NOWHERE),
            (true, false, false) => Some(a),
            (false, true, false) => Some(b),
            (false, false, true) => Some(c),
            _ if guess == Guess::Left && a.to == to => Some(a),
            _ if guess == Guess::Top && b.to == to => Some(b),
            _ if guess == Guess::TopRight && c.to == to => Some(c),
            _ => None,
        };
        let found = found.unwrap_or_else(|| {
            // each as long as it would be to this reference, and the one in the middle of the three
            let [a, b, c] = [a, b, c].map(|n| {
                let by = v.distance as i64 * list.inverse[n.to.max(0) as usize] as i64;
                [n.x, n.y].map(|x| ((x as i64 * by + 256 - (x < 0) as i64) >> 9) as i16)
            });
            let apart = |a: [i16; 2], b: [i16; 2]| (a[0] as i32 - b[0] as i32).abs() + (a[1] as i32 - b[1] as i32).abs();
            let (ab, bc, ca) = (apart(a, b), apart(b, c), apart(c, a));
            let middle = ab.max(bc).min(ab.min(bc).max(ca));
            let [x, y] = if middle == ab {
                c
            } else if middle == bc {
                a
            } else {
                b
            };
            Vector { x, y, ..NOWHERE }
        });
        (v.x, v.y) = (found.x, found.y);
        if coded {
            let [x, y] = match &mut self.code {
                Some(c) => {
                    let near = self.mvd[at - 1];
                    let d = [c.difference(&mut self.b, 36, near[0])?, c.difference(&mut self.b, 42, near[1])?];
                    for y in 0..size.1 {
                        self.mvd[at + 4 * y..][..size.0].fill(d.map(|d| d as i16));
                    }
                    d
                }
                None => [se(&mut self.b)?, se(&mut self.b)?],
            };
            (v.x, v.y) = ((v.x as i32 + x).try_into().ok()?, (v.y as i32 + y).try_into().ok()?);
        }
        self.mv[at] = v;
        self.spread(at, size);
        Some(())
    }

    /// The backward vector of a block that moves on the way it came.
    fn mirror(&mut self, at: usize, size: Size) {
        let (v, list) = (self.mv[at], &self.lists[self.at.field]);
        let to = if self.p.fields { list.base[1] + 1 - (v.to as usize - list.base[0]) } else { list.base[1] };
        let distance = list.distance[to];
        let by = distance * list.inverse[v.to as usize];
        let turned = |x: i16| -((x as i32 * by + 256) >> 9) as i16;
        self.mv[at + BACK] = Vector { x: turned(v.x), y: turned(v.y), distance: distance as i16, to: to as i16, named: 0 };
        self.spread(at + BACK, size);
    }

    /// Block `i` moves as the one at its place in the later reference picture did.
    fn follow(&mut self, i: usize, index: usize) {
        let (there, list) = (self.moved[index].blocks[i], &self.lists[self.at.field]);
        let (mut to, mut y, mut shifts) = (list.base, there.y as i32, [0; 2]);
        if self.p.fields {
            let (enhanced, field) = (self.p.enhanced, self.at.field);
            let shown = (list.at[0] + if enhanced { 0 } else { field as i32 } - there.distance as i32) & 511;
            if !(enhanced && field == 1) {
                to[0] += (shown != (list.at[1] + 1) & 511) as usize;
            }
            if enhanced {
                // lines of the two kinds of fields are half a line apart
                let bottom = !self.p.top_first as i32;
                let (now, [before, after]) = (field as i32 ^ bottom, to.map(|t| list.of[t].1 as i32));
                y += 2 * ((shown & 1 ^ bottom) - after);
                shifts = [2 * (before - now), 2 * (after - now)];
            } else {
                to[1] += field;
            }
        }
        let one = 16384 / (there.distance as i64).max(1);
        let part = |x: i32, distance: i32| {
            let size = (one * (x as i64).abs() * distance as i64 + one - 1) >> 14;
            if x < 0 { -size } else { size }
        };
        for (b, to) in to.into_iter().enumerate() {
            let distance = list.distance[to];
            let sign = if b == 0 { 1 } else { -1 };
            let (x, y) = (sign * part(there.x as i32, distance), sign * part(y, distance) - shifts[b] as i64);
            self.mv[X[i] + b * BACK] = Vector { x: x as i16, y: y as i16, distance: distance as i16, to: to as i16, named: 0 };
        }
    }

    /// Writes what the vectors say into the frame.
    fn predict(&mut self, split: bool) {
        let list = &self.lists[self.at.field];
        let (width, height) = (self.seq.across * 16, self.seq.down * 16 / self.at.every);
        for (i, at) in X.into_iter().enumerate().take(if split { 4 } else { 1 }) {
            let (px, py) = ((i % 2) * 8, (i / 2) * 8);
            let mut second = false;
            for v in [self.mv[at], self.mv[at + BACK]].into_iter().filter(|v| v.to >= 0) {
                let (from, line) = list.of[v.to as usize];
                // right after the first picture there is no earlier one
                let frame = match from {
                    Whose::This => &*self.cur,
                    Whose::Later => self.refs[0].unwrap_or(self.cur),
                    Whose::Earlier => self.refs[1].or(self.refs[0]).unwrap_or(self.cur),
                };
                let (x, y) = ((self.at.x * 16 + px) as i32 * 4 + v.x as i32, (self.at.row * 16 + py) as i32 * 4 + v.y as i32);
                let y_plane = Plane { d: &frame.y[line * width..], stride: width * self.at.every, width, height };
                let dst = &mut self.pred[py * 16 + px..];
                if split {
                    quarters::<8>(dst, y_plane, (x, y), second);
                } else {
                    quarters::<16>(dst, y_plane, (x, y), second);
                }
                for (k, p) in [&frame.u, &frame.v].into_iter().enumerate() {
                    let p = Plane { d: &p[line * width / 2..], stride: width / 2 * self.at.every, width: width / 2, height: height / 2 };
                    let dst = &mut self.pred[256 + k * 64 + py * 4 + px / 2..];
                    if split {
                        eighths::<4>(dst, p, (x, y), second);
                    } else {
                        eighths::<8>(dst, p, (x, y), second);
                    }
                }
                second = true;
            }
        }
        for plane in 0..3 {
            let (at, stride) = self.place(plane);
            let (pred, size) = [(&self.pred[..256], 16), (&self.pred[256..320], 8), (&self.pred[320..], 8)][plane];
            planes(self.cur)[plane][at..].chunks_mut(stride).zip(pred.chunks_exact(size)).for_each(|(d, p)| d[..size].copy_from_slice(p));
        }
    }

    // ---------- smoothing ----------

    /// Keeps the macroblock's last lines for those next to it and smooths its edges.
    fn smooth(&mut self, kind: usize) {
        let x = self.at.x;
        let places = [self.place(0), self.place(1), self.place(2)];
        for (i, (p, (at, stride))) in planes(self.cur).into_iter().zip(places).enumerate() {
            let size = if i == 0 { 16 } else { 8 };
            let row = &mut self.above.planes[i][x * size..][..size];
            self.left.corner[i] = row[size - 1];
            row.copy_from_slice(&p[at + (size - 1) * stride..][..size]);
            (0..size).for_each(|y| self.left.planes[i][y] = p[at + y * stride + size - 1]);
        }
        let around = [self.at.left.then_some(self.left.qp), self.at.above.then_some(self.above.qp[x])];
        (self.left.qp, self.above.qp[x]) = (self.qp, self.qp);
        let Some(offsets) = self.p.smooth else { return };
        // how much each edge needs: left, above, and down and across the middle
        let mut edges = [[2u8; 2]; 4];
        if kind != 0 {
            let both = kind >= B_SKIP;
            let differ = |a: usize, b: usize| edge(&self.mv, a, b, both);
            let parts = PARTS[kind];
            edges = [[differ(X[0] - 1, X[0]), differ(X[2] - 1, X[2])], [differ(B2, X[0]), differ(B3, X[1])], [0; 2], [0; 2]];
            if parts & DOWN != 0 {
                edges[2] = [differ(X[0], X[1]), differ(X[2], X[3])];
            }
            if parts & ACROSS != 0 {
                edges[3] = [differ(X[0], X[2]), differ(X[1], X[3])];
            }
        }
        let limits = |qp: usize| {
            let (a, b) = ((qp as i32 + offsets.0).clamp(0, 63) as usize, (qp as i32 + offsets.1).clamp(0, 63) as usize);
            [ALPHA[a] as i32, BETA[b] as i32, CLIP[a] as i32]
        };
        // the order is part of the standard: down the left and the middle, then across the middle and the top
        for (way, near) in around.into_iter().enumerate() {
            if let Some(near) = near {
                let colour = |plane: usize| limits((self.p.colour(self.qp, plane) + self.p.colour(near, plane) + 1) >> 1);
                let most = [limits((self.qp + near + 1) >> 1), colour(1), colour(2)];
                for (i, (p, (at, stride))) in planes(self.cur).into_iter().zip(places).enumerate() {
                    let (over, along) = if way == 0 { (1, stride) } else { (stride, 1) };
                    filter(p, at, over, along, edges[way], most[i], i == 0);
                }
            }
            if way == 0 {
                let (at, stride) = places[0];
                filter(&mut self.cur.y, at + 8, 1, stride, edges[2], limits(self.qp), true);
                filter(&mut self.cur.y, at + 8 * stride, stride, 1, edges[3], limits(self.qp), true);
            }
        }
    }
}

fn planes(f: &mut Frame) -> [&mut Vec<u8>; 3] {
    [&mut f.y, &mut f.u, &mut f.v]
}

/// An Exp-Golomb code of `order` more bits.
#[inline]
fn golomb(b: &mut Bits, order: usize) -> Option<usize> {
    Some(ue(b)? << order | b.take(order) as usize)
}

/// How much the edge between two blocks needs to be smoothed: not at all, some or a lot.
fn edge(mv: &[Vector; 24], a: usize, b: usize, both: bool) -> u8 {
    if mv[a].to == INTRA_BLOCK.to || mv[b].to == INTRA_BLOCK.to {
        return 2;
    }
    let differ = |a: Vector, b: Vector| a.to != b.to || (a.x as i32 - b.x as i32).abs() >= 4 || (a.y as i32 - b.y as i32).abs() >= 4;
    (differ(mv[a], mv[b]) || both && differ(mv[a + BACK], mv[b + BACK])) as u8
}

/// Smooths an edge of a macroblock's side: the samples before `at` and from it on are `over` apart, the next ones `along`
/// it, and the two halves of the edge need as much as `how` says.
fn filter(p: &mut [u8], at: usize, over: usize, along: usize, how: [u8; 2], [alpha, beta, most]: [i32; 3], luma: bool) {
    let half = if luma { 8 } else { 4 };
    for i in (0..2 * half).filter(|i| how[i / half] > 0) {
        let q = at + i * along;
        let [p2, p1, p0, q0, q1, q2] = [q - 3 * over, q - 2 * over, q - over, q, q + over, q + 2 * over].map(|i| p[i] as i32);
        if (p0 - q0).abs() >= alpha || (p1 - p0).abs() >= beta || (q1 - q0).abs() >= beta {
            continue;
        }
        let mut put = |i: usize, v: i32| p[i] = v.clamp(0, 255) as u8;
        let flat = [(p2 - p0).abs() < beta, (q2 - q0).abs() < beta];
        if how[i / half] == 2 {
            let (s, close) = (p0 + q0 + 2, (p0 - q0).abs() < (alpha >> 2) + 2);
            for (flat, x0, x1, i0, i1) in [(flat[0], p0, p1, q - over, q.wrapping_sub(2 * over)), (flat[1], q0, q1, q, q + over)] {
                if flat && close {
                    put(i0, (x1 + x0 + s) >> 2);
                    if luma {
                        put(i1, (2 * x1 + s) >> 2);
                    }
                } else {
                    put(i0, (2 * x1 + s) >> 2);
                }
            }
        } else {
            let by = (((q0 - p0) * 3 + p1 - q1 + 4) >> 3).clamp(-most, most);
            let (p0, q0) = ((p0 + by).clamp(0, 255), (q0 - by).clamp(0, 255));
            put(q - over, p0);
            put(q, q0);
            if luma && flat[0] {
                put(q - 2 * over, p1 + (((p0 - p1) * 3 + p2 - q0 + 4) >> 3).clamp(-most, most));
            }
            if luma && flat[1] {
                put(q + over, q1 - (((q1 - q0) * 3 + p0 - q2 + 4) >> 3).clamp(-most, most));
            }
        }
    }
}

// ---------- the arithmetic code ----------

/// How probable a bit's likelier value is.
#[derive(Clone, Copy)]
struct Model {
    likely: bool,
    /// How sure it is by now, up to three.
    settled: u8,
    /// Minus the logarithm of the other value's probability, more or less.
    cost: u16,
}

/// The arithmetic decoder of AVS+ (8.4). Its range and value are kept as powers of two and what is over them.
struct Arithmetic {
    range: (i32, i32),
    value: (i32, i32),
    models: [Model; 323],
}

/// The greatest cost: both values are as probable.
const EVEN: u16 = 1023;

/// The part of a range that the likelier value of a bit takes, and how much is left for the other.
#[inline]
fn split(range: (i32, i32), cost: u16) -> ((i32, i32), i32) {
    let less = cost as i32 >> 2;
    if range.1 < less {
        ((range.0 + 1, range.1 - less + 256), range.1 + less)
    } else {
        ((range.0, range.1 - less), less)
    }
}

impl Arithmetic {
    fn new(b: &mut Bits) -> Arithmetic {
        let mut a = Arithmetic { range: (0, 255), value: (0, b.take(9) as i32), models: [Model { likely: false, settled: 0, cost: EVEN }; 323] };
        a.renew(b);
        a
    }

    fn renew(&mut self, b: &mut Bits) {
        while self.value.1 < 256 && !b.over() {
            self.value = (self.value.0 + 1, self.value.1 << 1 | b.flag() as i32);
        }
        self.value.1 &= 255;
    }

    /// The next bit, whose likelier value costs that much less.
    #[inline]
    fn next(&mut self, b: &mut Bits, likely: bool, cost: u16) -> bool {
        let (to, mut rest) = split(self.range, cost);
        if to.0 < self.value.0 || to.0 == self.value.0 && self.value.1 < to.1 {
            self.range = to;
            return likely;
        }
        self.value.1 = if to.0 == self.value.0 { self.value.1 } else { 256 + (self.value.1 << 1 | b.flag() as i32) } - to.1;
        while rest < 256 {
            rest <<= 1;
            self.value.1 = self.value.1 << 1 | b.flag() as i32;
        }
        self.range = (0, rest & 255);
        self.value.0 = 0;
        self.renew(b);
        !likely
    }

    fn learn(&mut self, model: usize, bit: bool) {
        let m = &mut self.models[model];
        let speed = [3, 3, 4, 5][m.settled as usize];
        if bit == m.likely {
            m.settled = m.settled.max(1);
            m.cost -= (m.cost >> speed) + (m.cost >> (speed + 2));
        } else {
            m.settled = (m.settled + 1).min(3);
            m.cost += [197, 95, 46][speed - 3];
            if m.cost > EVEN {
                (m.cost, m.likely) = (2 * EVEN + 1 - m.cost, !m.likely);
            }
        }
    }

    fn bit(&mut self, b: &mut Bits, model: usize) -> bool {
        let m = self.models[model];
        let bit = self.next(b, m.likely, m.cost);
        self.learn(model, bit);
        bit
    }

    /// A bit that two models tell of.
    fn bit_of_two(&mut self, b: &mut Bits, models: [usize; 2]) -> bool {
        let [m, n] = models.map(|m| self.models[m]);
        let (likely, cost) = if m.likely == n.likely {
            (m.likely, (m.cost + n.cost) / 2)
        } else {
            (if m.cost < n.cost { m.likely } else { n.likely }, EVEN - (m.cost.abs_diff(n.cost) >> 1))
        };
        let bit = self.next(b, likely, cost);
        models.into_iter().for_each(|m| self.learn(m, bit));
        bit
    }

    /// A bit as likely as not.
    fn even(&mut self, b: &mut Bits) -> bool {
        self.next(b, false, EVEN)
    }

    /// Whether the slice ends here.
    fn last(&mut self, b: &mut Bits) -> bool {
        self.next(b, false, 4)
    }

    /// How many zeros come before a one, by a model for each place and the last one for those after; fewer than `most`.
    fn unary<const N: usize>(&mut self, b: &mut Bits, models: [usize; N], most: usize) -> Option<usize> {
        (0..=most).find(|n| self.bit(b, models[(*n).min(N - 1)]))
    }

    /// How a part of a B macroblock is predicted.
    fn part(&mut self, b: &mut Bits) -> u8 {
        let high = self.bit(b, 19);
        (high as u8) << 1 | self.bit(b, 20 + high as usize) as u8
    }

    /// The mode of a block predicted from around it, where `guess` is the likeliest.
    fn mode(&mut self, b: &mut Bits, guess: i8) -> i8 {
        match (0..4).find(|i| self.bit(b, 22 + i)) {
            Some(0) => guess,
            n => {
                let n = n.unwrap_or(0) as i8;
                n + (n >= guess) as i8
            }
        }
    }

    fn colour_mode(&mut self, b: &mut Bits, unusual: usize) -> i8 {
        if !self.bit(b, 26 + unusual) {
            0
        } else if !self.bit(b, 29) {
            1
        } else {
            2 + self.bit(b, 29) as i8
        }
    }

    /// The number of a reference; `near`: whether those to the left and above have others than the first.
    fn reference(&mut self, b: &mut Bits, near: [bool; 2], one: bool, most: usize) -> Option<usize> {
        if self.bit(b, 30 + near[0] as usize + 2 * near[1] as usize) {
            Some(0)
        } else if one || self.bit(b, 34) {
            Some(1)
        } else {
            (2..=most).find(|_| self.bit(b, 35))
        }
    }

    /// What one side of a vector differs from its prediction by; `near` is that of the block to the left.
    fn difference(&mut self, b: &mut Bits, models: usize, near: i16) -> Option<i32> {
        let near = match near.unsigned_abs() {
            0..2 => 0,
            2..16 => 1,
            _ => 2,
        };
        let size = if !self.bit(b, models + near) {
            return Some(0);
        } else if !self.bit(b, models + 3) {
            1
        } else if !self.bit(b, models + 4) {
            2
        } else {
            let even = self.bit(b, models + 5) as i32;
            let n = (0..=11).find(|_| self.even(b))?;
            let v = (0..n).fold(0, |v, _| v << 1 | self.even(b) as i32);
            3 + 2 * ((1 << n) - 1 + v) + even
        };
        let v = if self.even(b) { -size } else { size };
        (-4096..4096).contains(&v).then_some(v)
    }

    /// Which blocks have coefficients, by those of them that have none around.
    fn coded(&mut self, b: &mut Bits, [left, above]: [Told; 2]) -> u8 {
        let mut coded = 0;
        for i in 0..4 {
            let a = if i % 2 == 0 { left.coded >> (i + 1) } else { coded >> (i - 1) };
            let c = if i < 2 { above.coded >> (i + 2) } else { coded >> (i - 2) };
            coded |= (self.bit(b, 48 + (!a & 1) as usize + 2 * (!c & 1) as usize) as u8) << i;
        }
        if self.bit(b, 52) {
            coded |= if self.bit(b, 53) { 3 << 4 } else { 1 << (4 + self.bit(b, 53) as u8) };
        }
        coded
    }

    /// The levels and runs of a block, as `Slice::levels` gives them.
    fn levels(&mut self, b: &mut Bits, fields: bool, colour: bool) -> Option<([(i32, usize); 64], usize)> {
        let base = 58 + 66 * (colour as usize + 2 * fields as usize);
        let (mut levels, mut n) = ([(0i32, 0usize); 64], 0);
        let (mut most, mut place) = (0, 0usize);
        loop {
            // the greater a level so far, the greater the next ones
            let i = [0, 1, 2, 3, 3, 4][most.min(5)];
            let (level, run) = (base + (3 * i).max(1) - 1, base + 46 + 4 * i);
            let size = if most == 0 {
                1 + self.unary(b, [level, level + 1], 2047)?
            } else if self.bit_of_two(b, [level, base + 14 + place / 2]) {
                return Some((levels, n));
            } else {
                1 + self.unary(b, [level + 1, level + 2], 2047)?
            };
            let minus = self.even(b);
            let run = run + if size > 1 { 2 } else { 0 };
            let run = 1 + self.unary(b, [run, run + 1], 64)?;
            *levels.get_mut(n)? = (if minus { -(size as i32) } else { size as i32 }, run);
            n += 1;
            most = most.max(size);
            place = (place + run).min(63);
        }
    }
}

// ---------- samples ----------

/// How a block is made out of the samples above it and to its left.
#[derive(Clone, Copy)]
enum Way {
    /// The samples above, downwards.
    Down,
    /// Those to the left.
    Across,
    /// The average of both sides, smoothed; and only of one.
    Both,
    Left,
    Top,
    DownLeft,
    DownRight,
    Plane,
    Flat,
}

impl Way {
    /// `top` and `left` both begin with the sample at the corner.
    fn fill(self, dst: &mut [u8], stride: usize, top: &[u8], left: &[u8]) {
        let soft = |s: &[u8], i: usize| (s[i - 1] as i32 + 2 * s[i] as i32 + s[i + 1] as i32 + 2) >> 2;
        let mut each = |f: &dyn Fn(usize, usize) -> i32| {
            for (y, line) in dst.chunks_mut(stride).take(8).enumerate() {
                line[..8].iter_mut().enumerate().for_each(|(x, s)| *s = f(x, y).clamp(0, 255) as u8);
            }
        };
        match self {
            Way::Down => each(&|x, _| top[x + 1] as i32),
            Way::Across => each(&|_, y| left[y + 1] as i32),
            Way::Both => each(&|x, y| (soft(top, x + 1) + soft(left, y + 1)) >> 1),
            Way::Left => each(&|_, y| soft(left, y + 1)),
            Way::Top => each(&|x, _| soft(top, x + 1)),
            Way::DownLeft => each(&|x, y| (soft(top, x + y + 2) + soft(left, x + y + 2)) >> 1),
            Way::DownRight => each(&|x, y| match x.cmp(&y) {
                std::cmp::Ordering::Equal => (left[1] as i32 + 2 * top[0] as i32 + top[1] as i32 + 2) >> 2,
                std::cmp::Ordering::Greater => soft(top, x - y),
                std::cmp::Ordering::Less => soft(left, y - x),
            }),
            Way::Plane => {
                let slope = |s: &[u8]| ((0..4).map(|i| (i as i32 + 1) * (s[5 + i] as i32 - s[3 - i] as i32)).sum::<i32>() * 17 + 16) >> 5;
                let (middle, h, v) = ((top[8] as i32 + left[8] as i32) << 4, slope(top), slope(left));
                each(&|x, y| (middle + (x as i32 - 3) * h + (y as i32 - 3) * v + 16) >> 5);
            }
            Way::Flat => each(&|_, _| 128),
        }
    }
}

/// A plane of a frame or of one of its fields.
#[derive(Clone, Copy)]
struct Plane<'a> {
    d: &'a [u8],
    stride: usize,
    width: usize,
    height: usize,
}

impl<'a> Plane<'a> {
    /// The samples from `x`, `y` on, `size` of them either way, and how far apart their lines are. `room` holds them where
    /// they are not all in the picture: there its edge goes on.
    fn from(self, x: i32, y: i32, size: usize, room: &'a mut [u8; 21 * 21]) -> (&'a [u8], usize) {
        if x >= 0 && y >= 0 && x as usize + size <= self.width && y as usize + size <= self.height {
            return (&self.d[y as usize * self.stride + x as usize..], self.stride);
        }
        for (i, line) in room.chunks_mut(21).take(size).enumerate() {
            let from = &self.d[(y + i as i32).clamp(0, self.height as i32 - 1) as usize * self.stride..][..self.width];
            line[..size].iter_mut().enumerate().for_each(|(k, s)| *s = from[(x + k as i32).clamp(0, self.width as i32 - 1) as usize]);
        }
        (&room[..], 21)
    }
}

/// The filters for a quarter, a half and three quarters of a sample, and by how many bits each amplifies.
const TAPS: [([i32; 6], u32); 4] = [([0, 0, 1, 0, 0, 0], 0), ([-1, -2, 96, 42, -7, 0], 7), ([0, -1, 5, 5, -1, 0], 3), ([0, -7, 42, 96, -2, -1], 7)];

/// Predicts a block of N × N from a place given in quarters of a sample, averaged with what is there already if it is the
/// `second` prediction. The lines of `dst` are 16 apart.
fn quarters<const N: usize>(dst: &mut [u8], p: Plane, (x, y): (i32, i32), second: bool) {
    let mut room = [0; 21 * 21];
    let (s, stride) = p.from((x >> 2) - 2, (y >> 2) - 2, N + 5, &mut room);
    let (fx, fy) = ((x & 3) as usize, (y & 3) as usize);
    let line = |y: usize| s[y * stride..].first_chunk::<21>().map_or_else(|| short(&s[y * stride..]), |l| *l);
    let mut put = |y: usize, v: [i32; N], shift: u32| {
        let d = &mut dst[y * 16..][..N];
        let round = (1 << shift) >> 1;
        for (d, v) in d.iter_mut().zip(v) {
            let v = ((v + round) >> shift).clamp(0, 255) as u8;
            *d = if second { average(*d, v) } else { v };
        }
    };
    let across = |l: &[u8; 21], t: &[i32; 6]| -> [i32; N] { std::array::from_fn(|i| (0..6).map(|k| t[k] * l[i + k] as i32).sum()) };
    if fy == 0 {
        let (t, shift) = &TAPS[fx];
        (0..N).for_each(|y| put(y, across(&line(y + 2), t), *shift));
        return;
    }
    // to a quarter both ways the half ones lead, and the nearest sample counts as much as they do
    let corner = fx & 1 == 1 && fy & 1 == 1;
    let ((h, a), (v, b)) = if corner { (TAPS[2], TAPS[2]) } else { (TAPS[fx], TAPS[fy]) };
    let mut rows = [[0i32; N]; 21];
    for (y, row) in rows.iter_mut().enumerate().take(N + 5) {
        let l = line(y);
        *row = if fx == 0 { std::array::from_fn(|i| l[i + 2] as i32) } else { across(&l, &h) };
    }
    for y in 0..N {
        let mut sum: [i32; N] = std::array::from_fn(|i| (0..6).map(|k| v[k] * rows[y + k][i]).sum());
        if corner {
            let l = line(y + 2 + fy / 2);
            (0..N).for_each(|i| sum[i] += 64 * l[i + 2 + fx / 2] as i32);
        }
        put(y, sum, a + b + corner as u32);
    }
}

/// The last lines of a plane, where less than what is copied at once is left.
fn short(s: &[u8]) -> [u8; 21] {
    let mut l = [0; 21];
    l[..s.len()].copy_from_slice(s);
    l
}

/// The same for the colours, from a place in eighths of a sample; the lines of `dst` are 8 apart.
fn eighths<const N: usize>(dst: &mut [u8], p: Plane, (x, y): (i32, i32), second: bool) {
    let mut room = [0; 21 * 21];
    let (s, stride) = p.from(x >> 3, y >> 3, N + 1, &mut room);
    let (fx, fy) = (x & 7, y & 7);
    for y in 0..N {
        let (a, b) = (&s[y * stride..][..N + 1], &s[(y + 1) * stride..][..N + 1]);
        let d = &mut dst[y * 8..][..N];
        for i in 0..N {
            let [a0, a1, b0, b1] = [a[i], a[i + 1], b[i], b[i + 1]].map(|v| v as i32);
            let v = (((8 - fy) * ((8 - fx) * a0 + fx * a1) + fy * ((8 - fx) * b0 + fx * b1) + 32) >> 6) as u8;
            d[i] = if second { average(d[i], v) } else { v };
        }
    }
}

// ---------- the transform ----------

/// One pass of the inverse transform down the columns.
#[inline(always)]
fn pass(x: &[Row; 8], round: i32) -> [Row; 8] {
    let mut out = [[0i32; 8]; 8];
    for i in 0..8 {
        let v: [i32; 8] = std::array::from_fn(|k| x[k][i]);
        let (a, b, c, d) = (3 * v[1] - 2 * v[7], 3 * v[3] + 2 * v[5], 2 * v[3] - 3 * v[5], 2 * v[1] + 3 * v[7]);
        let odd = [2 * (a + b + d) + b, 2 * (a - b + c) + a, 2 * (d - c - b) + d, 2 * (a - c - d) - c];
        let (e, f) = (4 * v[2] - 10 * v[6], 4 * v[6] + 10 * v[2]);
        let (g, h) = (8 * (v[0] - v[4]) + round, 8 * (v[0] + v[4]) + round);
        let even = [h + f, g + e, g - e, h - f];
        for k in 0..4 {
            out[k][i] = even[k] + odd[k];
            out[7 - k][i] = even[k] - odd[k];
        }
    }
    out
}

/// The block whose coefficients are in `x`: its samples by lines.
fn inverse(x: &mut [Row; 8]) {
    let turned = |x: &[Row; 8]| -> [Row; 8] { std::array::from_fn(|i| std::array::from_fn(|k| x[k][i])) };
    let y = pass(&turned(x), 4).map(|r| r.map(|v| v.clamp(-32768, 32767) >> 3));
    *x = pass(&turned(&y), 64).map(|r| r.map(|v| v >> 7));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the bits of a stream, and once `code` is there, in the arithmetic code of AVS+.
    #[derive(Default)]
    struct Writer {
        bits: Vec<bool>,
        code: Option<Coder>,
    }

    /// The other side of `Arithmetic`: the lower end of the range, whose bits begin at `from` in the writer's.
    struct Coder {
        a: Arithmetic,
        from: usize,
        /// By how many bits the range got narrower.
        at: usize,
    }

    impl Writer {
        fn put(&mut self, n: usize, v: usize) {
            self.bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
        }

        fn golomb(&mut self, order: usize, v: usize) {
            let v = v + (1 << order);
            let n = v.ilog2() as usize;
            self.put(n - order, 0);
            self.put(n + 1, v);
        }

        fn signed(&mut self, v: i32) {
            self.golomb(0, if v > 0 { 2 * v as usize - 1 } else { 2 * v.unsigned_abs() as usize });
        }

        fn begin(&mut self) {
            while self.bits.len() % 8 > 0 {
                self.bits.push(true);
            }
            let a = Arithmetic { range: (0, 255), value: (0, 0), models: [Model { likely: false, settled: 0, cost: EVEN }; 323] };
            self.code = Some(Coder { a, from: self.bits.len(), at: 0 });
        }

        fn next(&mut self, likely: bool, cost: u16, bit: bool) {
            let c = self.code.as_mut().unwrap();
            let (to, rest) = split(c.a.range, cost);
            if bit == likely {
                c.a.range = to;
                return;
            }
            // the lower part is the likelier value's: go over it, and carry
            let last = c.from + c.at + to.0 as usize + 8;
            if self.bits.len() <= last {
                self.bits.resize(last + 1, false);
            }
            for i in (0..9).filter(|i| (256 + to.1) >> i & 1 == 1) {
                let mut k = last - i as usize;
                while self.bits[k] {
                    self.bits[k] = false;
                    k -= 1;
                }
                self.bits[k] = true;
            }
            let up = rest.leading_zeros() as i32 - 23;
            c.at += (to.0 + up) as usize;
            c.a.range = (0, rest << up & 255);
        }

        fn bit(&mut self, model: usize, bit: bool) {
            let c = self.code.as_mut().unwrap();
            let m = c.a.models[model];
            c.a.learn(model, bit);
            self.next(m.likely, m.cost, bit);
        }

        fn unary(&mut self, models: &[usize], n: usize) {
            (0..=n).for_each(|i| self.bit(models[i.min(models.len() - 1)], i == n));
        }

        /// A unit of the stream: nothing in it may look like a start code.
        fn unit(mut self, code: u8) -> Vec<u8> {
            if self.code.is_some() {
                self.put(16, 0);
            }
            self.bits.push(true);
            let (mut out, mut i) = (vec![0, 0, 1, code], 0);
            while i < self.bits.len() {
                let take = |n: usize| (0..n).fold(0u8, |v, k| v << 1 | self.bits.get(i + k).is_some_and(|b| *b) as u8);
                let pretend = out.len() > 5 && out.ends_with(&[0, 0]) && take(6) == 0;
                (out, i) = if pretend { ([out, vec![2]].concat(), i + 6) } else { ([out.clone(), vec![take(8)]].concat(), i + 8) };
            }
            out
        }
    }

    const ACROSS: usize = 5;
    const DOWN: usize = 3;

    /// The level of a block of the picture that is sent: far from those next to it, or the same.
    fn level(plane: usize, x: usize, y: usize) -> i32 {
        [20, 80, 80, 150, 210, 60, 110][(x * 3 + y * 5 + plane * 2) % 7]
    }

    fn sequence(plus: bool) -> Vec<u8> {
        let mut w = Writer::default();
        w.put(16, if plus { 0x4810 } else { 0x2010 });
        w.put(1, 1);
        w.put(14, ACROSS * 16);
        w.put(14, DOWN * 16 - 8);
        w.put(5, 0b01001);
        w.put(8, 3 << 4 | 3);
        w.put(18 + 1 + 12, 1 << 12);
        w.put(24, 0);
        w.unit(0xB0)
    }

    fn picture(plus: bool, kind: Kind, at: usize) -> Vec<u8> {
        let mut w = Writer::default();
        w.put(if plus { 24 } else { 16 }, 0xFFFF);
        match kind {
            Kind::I => w.put(2, 0b01),
            _ => w.put(2, kind as usize),
        }
        w.put(8, at);
        w.put(3, 0b110);
        w.put(7, 1 << 6);
        match kind {
            Kind::I => w.put(4, 0),
            Kind::P => w.put(6, 0b100001),
            Kind::B => w.put(5, 1),
        }
        w.put(1, 1);
        if plus {
            w.put(2, 0b01);
        }
        w.unit(if kind == Kind::I { 0xB3 } else { 0xB6 })
    }

    /// A picture of flat blocks: each goes on from the one to its left or above, and says how much it differs.
    fn intra(plus: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for row in 0..DOWN {
            let mut w = Writer::default();
            if plus {
                w.begin();
            }
            let mut before = 63;
            for x in 0..ACROSS {
                // which way each block goes and the level that it finds there
                let block = |i: usize| (2 * x + i % 2, 2 * row + i / 2);
                let found = |plane: usize, x: usize, y: usize, top: bool| match (x, top) {
                    (0, true) => 128,
                    (0, false) => level(plane, x, y - 1),
                    _ => level(plane, x - 1, y),
                };
                let mut coded = 0u8;
                let mut differ = [0; 6];
                for i in 0..6 {
                    let (px, py) = if i < 4 { block(i) } else { (x, row) };
                    let plane = i.saturating_sub(3);
                    differ[i] = level(plane, px, py) - found(plane, px, py, if i < 4 { i < 2 } else { true });
                    coded |= ((differ[i] != 0) as u8) << i;
                }
                // to the right of something, across; under something, down; and at the corner as the decoder would
                for i in 0..4 {
                    let mode: usize = if x > 0 || i % 2 == 1 { 1 } else { [2, 0][i / 2] };
                    let guess = match (x, i) {
                        (0, 0) => 2,
                        (0, 1) => 2,
                        (0, 2) => 2,
                        (0, 3) => 0,
                        (_, 0 | 1) => 2,
                        _ => 1,
                    };
                    let other = mode - (mode > guess) as usize;
                    match (plus, mode == guess) {
                        (true, false) if other == 0 => (22..26).for_each(|m| w.bit(m, false)),
                        (true, same) => w.unary(&[22, 23, 24, 25], if same { 0 } else { other }),
                        (false, true) => w.put(1, 1),
                        (false, false) => w.put(3, other),
                    }
                }
                let across = x > 0;
                if plus {
                    // the colour's mode counts as unusual for the next one
                    w.bit(26 + (x > 1) as usize, across);
                    if across {
                        w.bit(29, false);
                    }
                    let none = |v: u8, i: usize| (v >> i & 1 == 0) as usize;
                    w.bit(48 + none(before, 1), coded & 1 == 1);
                    w.bit(48 + none(coded, 0), coded >> 1 & 1 == 1);
                    w.bit(48 + none(before, 3) + 2 * none(coded, 0), coded >> 2 & 1 == 1);
                    w.bit(48 + none(coded, 2) + 2 * none(coded, 1), coded >> 3 & 1 == 1);
                    w.bit(52, coded >> 4 != 0);
                    if coded >> 4 != 0 {
                        w.bit(53, coded >> 4 == 3);
                        if coded >> 4 != 3 {
                            w.bit(53, coded >> 5 == 1);
                        }
                    }
                    before = coded;
                } else {
                    w.golomb(0, across as usize);
                    w.golomb(0, CODED.iter().position(|c| c[0] == coded).unwrap());
                }
                for i in (0..6).filter(|i| coded >> i & 1 == 1) {
                    let v = 8 * differ[i];
                    if plus {
                        let base = 58 + 66 * (i > 3) as usize;
                        w.unary(&[base, base + 1], v.unsigned_abs() as usize - 1);
                        w.next(false, EVEN, v < 0);
                        w.bit(base + 46 + 2, true);
                        // the end: two models tell of it, neither of which was used
                        let c = w.code.as_mut().unwrap();
                        let both = [base + 11, base + 14].map(|m| c.a.models[m]);
                        let (likely, cost) = match both[0].likely == both[1].likely {
                            true => (both[0].likely, (both[0].cost + both[1].cost) / 2),
                            false => (if both[0].cost < both[1].cost { both[0].likely } else { both[1].likely }, EVEN - (both[0].cost.abs_diff(both[1].cost) >> 1)),
                        };
                        [base + 11, base + 14].iter().for_each(|m| c.a.learn(*m, true));
                        w.next(likely, cost, true);
                    } else {
                        let (tables, order) = if i < 4 { (&INTRA[..], 1) } else { (&CHROMA[..], 0) };
                        w.golomb(tables[0].order, ESCAPE + (v > 0) as usize);
                        w.golomb(order, (v.abs() - tables[0].more[0] as i32) as usize);
                        let last = tables.last().unwrap();
                        w.golomb(last.order, last.end);
                    }
                }
                if plus {
                    w.next(false, 4, x + 1 == ACROSS);
                }
            }
            out.extend(w.unit(row as u8));
        }
        out
    }

    /// Every macroblock moved by as much, in quarters of a sample; what they are predicted from is not corrected.
    fn moved(plus: bool, by: [i32; 2]) -> Vec<u8> {
        let mut w = Writer::default();
        w.put(1, 0);
        if plus {
            w.begin();
        }
        for i in 0..ACROSS * DOWN {
            let differ = if i == 0 { by } else { [0; 2] };
            if plus {
                w.unary(&[0, 1, 2, 3], 0);
                w.unary(&[4, 5, 6, 7, 8], 1);
                for (k, v) in differ.into_iter().enumerate() {
                    // an even number over two: by halves, in an Exp-Golomb code
                    let base = 36 + 6 * k;
                    // the second one follows a great correction
                    w.bit(base + 2 * (i == 1) as usize, v != 0);
                    if v != 0 {
                        assert!(v > 2);
                        w.bit(base + 3, true);
                        w.bit(base + 4, true);
                        w.bit(base + 5, v % 2 == 0);
                        let half = (v as usize - 3) / 2 + 1;
                        let n = half.ilog2() as usize;
                        (0..=n).for_each(|i| w.next(false, EVEN, i == n));
                        (0..n).rev().for_each(|i| w.next(false, EVEN, half >> i & 1 == 1));
                        w.next(false, EVEN, false);
                    }
                }
                let (left, above) = ((i % ACROSS > 0) as usize, (i >= ACROSS) as usize);
                [left + 2 * above, 1 + 2 * above, left + 2, 3].iter().for_each(|m| w.bit(48 + m, false));
                w.bit(52, false);
                w.next(false, 4, i + 1 == ACROSS * DOWN);
            } else {
                w.golomb(0, 0);
                w.golomb(0, 0);
                differ.into_iter().for_each(|v| w.signed(v));
                w.golomb(0, CODED.iter().position(|c| c[1] == 0).unwrap());
            }
        }
        w.unit(0)
    }

    /// All macroblocks skipped.
    fn skipped(plus: bool) -> Vec<u8> {
        let mut w = Writer::default();
        w.put(1, 0);
        if plus {
            w.begin();
            w.unary(&[0, 1, 2, 3], ACROSS * DOWN);
            w.next(false, 4, true);
        } else {
            w.golomb(0, ACROSS * DOWN);
        }
        w.unit(0)
    }

    /// A picture, one that it moved into, and one between the two.
    fn stream(plus: bool) -> Vec<Vec<u8>> {
        let first = [sequence(plus), picture(plus, Kind::I, 0), intra(plus)].concat();
        let last = [picture(plus, Kind::P, 2), moved(plus, [64, 32])].concat();
        vec![first, last, [picture(plus, Kind::B, 1), skipped(plus)].concat()]
    }

    fn decoded(units: &[Vec<u8>]) -> Vec<Shown> {
        let (mut d, mut out) = (Decoder::new(), Vec::new());
        for (i, u) in units.iter().enumerate() {
            d.push(u, Some([0, 80_000, 40_000][i % 3]), &mut out);
        }
        d.flush(&mut out);
        out
    }

    #[test]
    fn pictures_of_both_codes_come_out_as_they_were() {
        for plus in [false, true] {
            let shown = decoded(&stream(plus));
            assert_eq!(shown.iter().map(|s| s.pts_us).collect::<Vec<_>>(), [Some(0), Some(40_000), Some(80_000)], "{plus}");
            let s = &shown[0];
            assert_eq!((s.width, s.height, s.aspect, s.duration_us, s.interlaced), (80, 40, (16, 9), 40_000, false));
            // as sent, moved by half a macroblock and by a whole one
            for (s, by) in shown.iter().zip([[0, 0], [8, 4], [16, 8]]) {
                for (plane, samples) in [&s.frame.y, &s.frame.u, &s.frame.v].into_iter().enumerate() {
                    let half = (plane > 0) as usize;
                    let (w, h) = (ACROSS * 16 >> half, DOWN * 16 >> half);
                    // what came from beyond the edges is not compared
                    let [across, down] = by.map(|by| by >> half);
                    for (y, x) in (down..h - down).flat_map(|y| (across..w - across).map(move |x| (y, x))) {
                        let from = (x + across, y + down);
                        assert_eq!(samples[y * w + x] as i32, level(plane, from.0 / 8, from.1 / 8), "{plus} {by:?} {plane} {x} {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_picture_without_its_references_is_not_shown() {
        let s = stream(true);
        assert_eq!(decoded(&[s[0].clone(), s[2].clone()]).len(), 1);
        assert_eq!(decoded(&[s[1].clone(), s[2].clone()]).len(), 0);
    }

    #[test]
    fn broken_streams_do_no_harm() {
        let mut seed = 7u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize
        };
        for plus in [false, true] {
            let whole = stream(plus);
            for _ in 0..400 {
                let mut s = [whole.clone(), whole.clone()].concat();
                for u in &mut s {
                    for _ in 0..random() % 4 {
                        // the sequence stays, or nothing would be decoded
                        let from = if u[3] == 0xB0 { 25 } else { 4 };
                        let at = from + random() % (u.len() - from);
                        u[at] ^= 1 << (random() % 8);
                    }
                }
                decoded(&s);
            }
        }
    }
}
