//! OSNMA: whether Galileo's satellites are the real ones. In the spare bits of their navigation message (`galileo.rs` reads
//! it) they send signatures of what they say (Galileo OSNMA SIS ICD 1.1 and OSNMA Receiver Guidelines 1.3):
//! - A tag is a short MAC of a satellite's orbit and clock, made with a key that nobody but the operator knows yet. The key
//!   follows half a minute later, or five and a half ("slow" tags), when it is too late to forge anything with it.
//! - The keys are a chain: each is the hash of the next one, down to a root key. So one key that is known to be right vouches
//!   for all that follow, and nobody can work out the next one.
//! - The root key comes in pieces with a signature (ECDSA P-256), which is checked with Galileo's public key.
//! - A public key that replaces it comes the same way, and is checked with the root of a Merkle tree.
//!
//! What it proves: the message is Galileo's and it is not older than the computer's clock allows. It says nothing about the
//! other systems, which sign nothing (on L1 GPS, GLONASS, BeiDou), and a repeater that sends the real signals on at once
//! passes. What counts against the satellites is only what they said clearly: pages with a right checksum whose tags, keys or
//! root key are wrong again and again. A page that did not come through says nothing.
//!
//! **No position.** None of it needs to know where the receiver is, and none of it may tell. The orbits are only hashed, never
//! worked out, and the time is compared with the clock in whole seconds.

use std::collections::BTreeMap;

use hmac::{Hmac, KeyInit, Mac};
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// A subframe of the message: the seconds that one round of its words takes, and one key of the chain is valid.
pub const SUBFRAME_S: u32 = 30;
const WEEK_S: u32 = 604_800;
/// Pages in a subframe. Each carries 40 bits of OSNMA.
const PAGES: usize = 15;
/// Galileo's time started at midnight on 22 August 1999, 13 s ahead of UTC (OS SIS ICD, 5.1.2). In Unix time, as if it
/// had no leap seconds.
const EPOCH_UNIX: i64 = 935_280_000;
/// How far Galileo's time is ahead of UTC, unless a satellite says (word 6).
const LEAP_S: i64 = 18;
/// How far the time of the satellites may be from the clock's. A tag is worth something only while its key is secret, half a
/// minute, and half of that is what the guidelines (2.1) leave for the clock.
pub const CLOCK_S: i64 = 15;
/// The bits of tags that have to be right to believe a satellite's data (OSNMA Service Definition Document, 2.1.5.2).
const LEAST_BITS: u32 = 40;
/// Satellites whose data has to be right before the sky is called authentic.
pub const LEAST_SATELLITES: usize = 3;
/// What counts as evidence of a forgery: as many failures as this, in as many subframes, with nothing right among them.
const FAILURES: usize = 3;
const FAILED_SUBFRAMES: usize = 2;
/// Subframes kept of each satellite: a slow tag waits eleven for its key.
const KEPT: u32 = 14;
/// The most subframes a root key may be old. New ones come every day at the latest.
const MOST_STEPS: u32 = 40 * 2880;
/// How long the pieces of a root key and of a public key are collected (guidelines 3.2 and 3.3), seconds.
const COLLECT_ROOT_S: u32 = 3600;
const COLLECT_KEY_S: u32 = 13 * 3600;

/// What the checks rest on: the operator's public keys by their number, and the root of the Merkle tree new ones hang from.
pub struct Trust {
    keys: Vec<(u8, [u8; 33])>,
    tree: [u8; 32],
}

impl Trust {
    /// Galileo's own, as published by the European GNSS Service Centre. The tree is in force since 2024-01-15 10:00 UTC, key
    /// 1 was from then to 2025-12-10 10:00 UTC and key 2 is since. No end of either is announced; a new tree is to be published
    /// two years ahead (Receiver Guidelines, 3.1), and then this has to be changed.
    /// Both the tree and the keys were taken from two places that copied them independently: u-blox's application note
    /// UBXDOC-963802114-12194 (R03) and the notes of the open project uBloxOSNMA, the tree and key 2 also from the Service
    /// Centre's own file as kept in the open receiver Algafix/OSNMA (OSNMA_MerkleTree.xml, issued 2025-12-09). They also
    /// bear each other out: the keys are leaves of the tree, which the tests work out.
    pub fn galileo() -> Trust {
        Trust {
            keys: vec![
                (1, bytes("0397EB43789AA0F6D052A638468ECF5278E6F6DF8465ECB8D8B84B8C7A3501F73B")),
                (2, bytes("02219204B5CA6C46B623EEED6CDD2CDDB1F7D6A7532767E5B8DA0DE1EBD695FC99")),
            ],
            tree: bytes("832E15EDE55655EAC6E399A539477B7C034CCE24C3C93FFC904ACD9BF842F04E"),
        }
    }
}

/// Octets written in hexadecimal.
fn bytes<const N: usize>(hex: &str) -> [u8; N] {
    assert_eq!(hex.len(), 2 * N);
    std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hexadecimal"))
}

/// Bits put one behind the other, the highest first, filled up with zeros to whole octets.
#[derive(Clone, Default)]
struct Bits {
    bytes: Vec<u8>,
    len: usize,
}

impl Bits {
    fn put(mut self, value: u128, count: usize) -> Bits {
        for i in (0..count).rev() {
            if self.len % 8 == 0 {
                self.bytes.push(0);
            }
            self.bytes[self.len / 8] |= ((value >> i & 1) as u8) << (7 - self.len % 8);
            self.len += 1;
        }
        self
    }

    fn all(self, bytes: &[u8]) -> Bits {
        bytes.iter().fold(self, |b, &v| b.put(v as u128, 8))
    }
}

/// `count` bits of `bytes` from bit `at` on (up to 64).
fn field(bytes: &[u8], at: usize, count: usize) -> u64 {
    (at..at + count).fold(0, |v, i| v << 1 | (bytes[i / 8] >> (7 - i % 8) & 1) as u64)
}

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    parts.iter().for_each(|p| h.update(p));
    h.finalize().into()
}

/// A key of the chain, up to 32 octets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    octets: [u8; 32],
    len: usize,
}

impl Key {
    fn new(b: &[u8]) -> Key {
        let mut octets = [0; 32];
        octets[..b.len()].copy_from_slice(b);
        Key { octets, len: b.len() }
    }

    fn octets(&self) -> &[u8] {
        &self.octets[..self.len]
    }

    /// The key before this one, sent in the subframe that began at `gst` (ICD 6.4).
    fn before(&self, gst: u32, alpha: &[u8; 6]) -> Key {
        Key::new(&sha256(&[self.octets(), &stamp(gst), alpha])[..self.len])
    }

    /// The first `bits` of the MAC of `message` with this key (up to 64).
    fn mac(&self, message: &[u8], bits: usize) -> u64 {
        let mut m = Hmac::<Sha256>::new_from_slice(self.octets()).expect("any length");
        m.update(message);
        field(&m.finalize().into_bytes(), 0, bits)
    }
}

/// A time as it goes into the hashes: 12 bits of week, 20 of the second in it.
fn stamp(gst: u32) -> [u8; 4] {
    (gst / WEEK_S << 20 | gst % WEEK_S).to_be_bytes()
}

/// The header of every subframe's message (ICD 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header(u8);

impl Header {
    /// 1: a test, 2: in service, 3: not to be used.
    fn status(self) -> u8 {
        self.0 >> 6
    }

    /// Which chain is in force.
    fn chain(self) -> u8 {
        self.0 >> 4 & 3
    }

    /// 1: everything as usual. Others announce a new chain, key or tree, and 7 that nothing may be used.
    fn keys(self) -> u8 {
        self.0 >> 1 & 7
    }

    /// In service, and nothing changes: only then is a failure one.
    fn nominal(self) -> bool {
        self.status() == 2 && self.keys() == 1
    }
}

/// How a chain is used, from the first block of its root key's message (ICD 3.2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rules {
    /// The chain's number, and that of the public key which signed its root.
    chain: u8,
    signer: u8,
    /// Bits in a key and in a tag.
    key: usize,
    tag: usize,
    /// Which data each tag of a subframe is about.
    table: u8,
    alpha: [u8; 6],
    /// The subframe of the root key.
    root_gst: u32,
}

/// The length of keys (KS) and of tags (TS), bits.
const KEY_BITS: [usize; 9] = [96, 104, 112, 120, 128, 160, 192, 224, 256];
const TAG_BITS: [usize; 5] = [20, 24, 28, 32, 40];

impl Rules {
    /// None: values that are reserved, or hashes other than SHA-256 (the ICD also allows SHA3-256 and CMAC-AES, which no
    /// chain has used).
    fn read(block: &[u8]) -> Option<Rules> {
        let f = |at, count| field(block, at, count) as usize;
        if f(12, 4) != 0 {
            return None;
        }
        let (week, hour) = (f(36, 12) as u32, f(48, 8) as u32);
        Some(Rules {
            chain: f(8, 2) as u8,
            signer: f(4, 4) as u8,
            key: *KEY_BITS.get(f(16, 4))?,
            tag: *TAG_BITS.get(f(20, 4).checked_sub(5)?)?,
            table: f(24, 8) as u8,
            alpha: block[7..13].try_into().ok()?,
            root_gst: (week * WEEK_S + hour * 3600).checked_sub(SUBFRAME_S)?,
        })
    }

    /// Tags in a subframe.
    fn tags(&self) -> usize {
        (480 - self.key) / (self.tag + 16)
    }

    /// What the table says of tag `slot` in the subframe at `gst`; None: the table isn't known here.
    fn slot(&self, slot: usize, gst: u32) -> Option<Slot> {
        let (_, halves) = TABLES.iter().find(|(id, _)| *id == self.table)?;
        Some(halves[(gst / SUBFRAME_S % 2) as usize].get(slot).copied().unwrap_or(Slot::Own(15)))
    }
}

/// What a tag is about: data of the kind (ADKD) of the satellite that sends it or of another one, or what its own info says,
/// which a MAC of its own covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Own(u8),
    Other(u8),
    Free,
}

/// ICD annex C, table 16: for the first and the second half of a minute. Since 2023 table 34 is in use.
const TABLES: [(u8, [&[Slot]; 2]); 12] = {
    use Slot::{Free as X, Other as E, Own as S};
    [
        (27, [&[S(0), E(0), E(0), E(0), S(12), E(0)], &[S(0), E(0), E(0), S(4), S(12), E(0)]]),
        (28, [&[S(0), E(0), E(0), E(0), S(0), E(0), E(0), S(12), E(0), E(0)], &[S(0), E(0), E(0), S(0), E(0), E(0), S(4), S(12), E(0), E(0)]]),
        (31, [&[S(0), E(0), E(0), S(12), E(0)], &[S(0), E(0), E(0), S(12), S(4)]]),
        (33, [&[S(0), E(0), S(4), E(0), S(12), E(0)], &[S(0), E(0), E(0), S(12), E(0), E(12)]]),
        (34, [&[S(0), X, S(4), X, S(12), E(0)], &[S(0), X, E(0), S(12), E(0), E(12)]]),
        (35, [&[S(0), X, S(4), X, S(12), X], &[S(0), X, X, S(12), X, X]]),
        (36, [&[S(0), X, S(4), X, S(12)], &[S(0), X, E(0), S(12), E(12)]]),
        (37, [&[S(0), E(0), S(4), E(0), S(12)], &[S(0), E(0), E(0), S(12), E(12)]]),
        (38, [&[S(0), X, S(4), X, S(12)], &[S(0), X, X, S(12), X]]),
        (39, [&[S(0), X, S(4), X], &[S(0), X, E(0), S(12)]]),
        (40, [&[S(0), E(0), S(4), S(12)], &[S(0), E(0), E(0), E(12)]]),
        (41, [&[S(0), X, S(4), X], &[S(0), X, X, S(12)]]),
    ]
};

/// A page of a satellite's message that came with a right checksum.
#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub prn: u8,
    /// When it began, seconds of Galileo's time.
    pub gst: u32,
    /// Its word of 128 bits, the type in the highest six.
    pub word: u128,
    /// The 40 bits of OSNMA.
    pub osnma: u64,
}

/// What a satellite sent in one subframe, as far as it came through.
struct Frame {
    gst: u32,
    /// Words 1–5, 6 and 10: those that tags are about.
    words: [Option<u128>; 7],
    /// The 40 bits of each page: 8 of the header and the root key, 32 of tags and the key.
    osnma: [Option<u64>; PAGES],
    /// Tags that are through with, one way or another.
    done: [bool; 20],
    /// The subframe has ended and was looked at.
    over: bool,
}

/// The words that tags are about, by where a frame keeps them.
const WORDS: [u128; 7] = [1, 2, 3, 4, 5, 6, 10];
/// Bits of each that the tags cover, behind the type (ICD annex B), but for word 10: its last 42.
const COVERED: [usize; 7] = [120, 120, 122, 120, 67, 99, 42];

impl Frame {
    fn new(gst: u32) -> Frame {
        Frame { gst, words: [None; 7], osnma: [None; PAGES], done: [false; 20], over: false }
    }

    /// `count` bits (up to 64) of the 480 with tags and the key from bit `at` on, if the pages they came in did.
    fn mack(&self, at: usize, count: usize) -> Option<u64> {
        (at..at + count).try_fold(0, |v, i| Some(v << 1 | self.osnma[i / 32]? >> (31 - i % 32) & 1))
    }

    fn header(&self) -> Option<Header> {
        self.osnma[0].map(|v| Header((v >> 32) as u8))
    }

    /// The key it sent.
    fn key(&self, rules: &Rules) -> Option<Key> {
        let from = rules.tags() * (rules.tag + 16);
        let octets: Option<Vec<u8>> = (0..rules.key / 8).map(|i| self.mack(from + 8 * i, 8).map(|v| v as u8)).collect();
        octets.map(|o| Key::new(&o))
    }

    /// Which satellite's data tag `slot` is about, the kind of data, and for how many subframes back it was the same.
    fn info(&self, slot: usize, rules: &Rules, prn: u8) -> Option<(u8, u8, u32)> {
        if slot == 0 {
            return Some((prn, 0, self.mack(rules.tag + 12, 4)? as u32));
        }
        let v = self.mack(slot * (rules.tag + 16) + rules.tag, 16)?;
        Some(((v >> 8) as u8, (v >> 4 & 15) as u8, (v & 15) as u32))
    }
}

/// A satellite as far as the checks go.
struct Satellite {
    frames: Vec<Frame>,
    /// Bits of tags that its data passed, and the tags of its own that its data failed since the last that it passed:
    /// their subframes.
    passed: u32,
    failed: Vec<u32>,
    /// Its data failed so often that it isn't Galileo's.
    refuted: bool,
}

/// A message in blocks that all satellites send together, each its own block in a subframe (ICD 3.2).
struct Blocks {
    id: u8,
    /// The header that went with it, which the signature covers.
    header: Header,
    since: u32,
    /// Each block's octets, a page each: what is missing of one comes with the next that sends it.
    blocks: [[Option<u8>; 13]; 16],
}

impl Blocks {
    fn block(&self, at: usize) -> Option<Vec<u8>> {
        self.blocks[at].iter().copied().collect()
    }

    /// How many are whole.
    fn have(&self) -> usize {
        (0..16).filter(|&i| self.block(i).is_some()).count()
    }

    /// How many there are, which the first one says. A root key's message has 7 to 14, a public key's 13 to 16.
    fn need(&self) -> Option<usize> {
        let n = (self.blocks[0][0]? >> 4) as usize;
        let known = if self.id < 12 { 1..=8 } else { 7..=10 };
        known.contains(&n).then_some(n + 6)
    }

    /// All of it, once it is there.
    fn whole(&self) -> Option<Vec<u8>> {
        let blocks: Option<Vec<Vec<u8>>> = (0..self.need()?).map(|i| self.block(i)).collect();
        Some(blocks?.concat())
    }
}

/// How the root key of a chain stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    /// Not all of its message came yet.
    Awaited,
    /// Signed with a public key that is not known here.
    Unknown,
    Signed,
}

/// A chain of keys.
struct Chain {
    rules: Rules,
    root: Root,
    /// The latest key that is right (or, as long as there is no root key, that the others are compared with) and its
    /// subframe.
    top: Option<(u32, Key)>,
    /// Keys heard that led to one another.
    steps: u32,
}

impl Chain {
    fn new(rules: Rules) -> Chain {
        Chain { rules, root: Root::Awaited, top: None, steps: 0 }
    }

    /// The key of the subframe at `to` that `key` of the one at `from` leads down to. None: it is later, or too far.
    fn down(&self, (from, key): (u32, Key), to: u32) -> Option<Key> {
        let count = from.checked_sub(to)? / SUBFRAME_S;
        (count <= MOST_STEPS).then(|| (1..=count).fold(key, |k, i| k.before(from - i * SUBFRAME_S, &self.rules.alpha)))
    }

    /// The key of the subframe at `gst`, once it or a later one came.
    fn key(&self, gst: u32) -> Option<Key> {
        self.down(self.top?, gst)
    }

    /// Whether `key` of the subframe at `gst` belongs to the chain. None: it can't be told.
    fn check(&mut self, gst: u32, key: Key) -> Option<bool> {
        let Some((at, top)) = self.top else {
            // the first one stands for itself until another leads to it
            self.top = Some((gst, key));
            return None;
        };
        if gst <= at {
            return self.key(gst).map(|k| k == key);
        }
        let right = self.down((gst, key), at)? == top;
        if right {
            self.top = Some((gst, key));
            self.steps += 1;
        }
        Some(right)
    }

    /// Takes the root key, and tells whether those heard come from it. They are forgotten if not.
    fn rooted(&mut self, root: Key) -> bool {
        let heard = self.top.replace((self.rules.root_gst, root));
        let right = heard.is_none_or(|(at, key)| self.check(at, key) == Some(true));
        if !right {
            self.steps = 0;
        }
        right
    }

    /// Whether a tag that fails with its keys tells something: they are Galileo's, or at least a chain.
    fn holds(&self) -> bool {
        self.root == Root::Signed || self.steps > 0
    }
}

/// What came out so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Too little yet.
    Unknown,
    /// The data of several satellites passed, with keys from a root key that Galileo signed, at the right time.
    Authentic,
    /// What clearly came through is wrong again and again.
    Forged,
    /// Everything passed, but for the time: an old recording sounds like this, and so does a computer whose clock is wrong.
    Late,
    /// The root key is signed with a public key that this version doesn't know.
    Unsigned,
    /// The satellites say not to use it.
    Off,
    /// The satellites send no signatures.
    Silent,
    /// The chain is made in a way that is not read here.
    Unread,
}

/// A satellite's part in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Standing {
    /// Its orbit and clock passed.
    pub confirmed: bool,
    pub refuted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Findings {
    pub verdict: Verdict,
    /// Tags that passed.
    pub tags: u32,
    /// Blocks of the root key's message, those that came and all.
    pub blocks: (usize, usize),
    /// The root key's signature was checked, and is right.
    pub signed: bool,
    /// How far the satellites' time is ahead of the clock, whole seconds.
    pub ahead_s: Option<i64>,
}

/// Checks what the satellites sign.
pub struct Osnma {
    trust: Trust,
    satellites: BTreeMap<u8, Satellite>,
    header: Option<Header>,
    /// The messages being collected: a root key and a public key.
    root: Option<Blocks>,
    key: Option<Blocks>,
    /// The chains by their number.
    chains: [Option<Chain>; 4],
    /// A chain whose first block says that it is made in a way that is not read here.
    unread: bool,
    tags: u32,
    /// Subframes with a key that is not of the chain, since the last one that is; and with a root key whose signature is
    /// wrong.
    odd_keys: Vec<u32>,
    odd_roots: Vec<u32>,
    forged: bool,
    /// Pages, and those with nothing at all in the place of OSNMA.
    pages: u32,
    empty: u32,
    leap_s: i64,
    ahead_s: BTreeMap<u8, i64>,
}

/// What a tag is the MAC of (ICD 6.7): the satellite whose data it is about (which the first tag of a subframe leaves out,
/// it is always the sender's), the sender, when, which tag, the state of the service, and the words of the data by where a
/// frame keeps them.
fn message(about: Option<u8>, from: u8, gst: u32, slot: usize, header: Header, words: &[(usize, u128)]) -> Vec<u8> {
    let start = about.map_or(Bits::default(), |a| Bits::default().put(a as u128, 8));
    let start = start.put(from as u128, 8).all(&stamp(gst)).put(slot as u128 + 1, 8).put(header.status() as u128, 2);
    let covered = |b: Bits, &(k, w): &(usize, u128)| {
        let low = if k == 6 { 0 } else { 122 - COVERED[k] };
        b.put(w >> low & ((1 << COVERED[k]) - 1), COVERED[k])
    };
    words.iter().fold(start, covered).bytes
}

/// What the MAC over the infos of the free tags covers (ICD 6.6).
fn sequence(from: u8, gst: u32, infos: &[u64]) -> Vec<u8> {
    infos.iter().fold(Bits::default().put(from as u128, 8).all(&stamp(gst)), |b, &i| b.put(i as u128, 16)).bytes
}

/// So many failures that they are no accident.
fn evident(failed: &[u32]) -> bool {
    let mut at = failed.to_vec();
    at.sort_unstable();
    at.dedup();
    failed.len() >= FAILURES && at.len() >= FAILED_SUBFRAMES
}

impl Osnma {
    pub fn new(trust: Trust) -> Osnma {
        Osnma {
            trust,
            satellites: BTreeMap::new(),
            header: None,
            root: None,
            key: None,
            chains: [const { None }; 4],
            unread: false,
            tags: 0,
            odd_keys: Vec::new(),
            odd_roots: Vec::new(),
            forged: false,
            pages: 0,
            empty: 0,
            leap_s: LEAP_S,
            ahead_s: BTreeMap::new(),
        }
    }

    /// Takes a page. `heard_unix`: when its first bit arrived by the computer's clock, if there is one to go by.
    pub fn page(&mut self, p: Page, heard_unix: Option<f64>) {
        let kind = p.word >> 122;
        // a dummy message has no OSNMA (guidelines 5.1)
        if kind == 63 || p.gst == 0 || !(p.gst - 1).is_multiple_of(2) {
            return;
        }
        if kind == 6 {
            // the leap seconds have a sign of their own
            self.leap_s = (p.word >> (122 - 64) & 0xFF) as u8 as i8 as i64;
        }
        if let Some(heard) = heard_unix {
            let sent = EPOCH_UNIX + p.gst as i64 - self.leap_s;
            self.ahead_s.insert(p.prn, (sent as f64 - heard).round() as i64);
        }
        self.pages += 1;
        self.empty += (p.osnma == 0) as u32;
        // the first page of a subframe begins a second into it (OS SIS ICD, table 38)
        let gst = (p.gst - 1) / SUBFRAME_S * SUBFRAME_S;
        let sat = self.satellites.entry(p.prn).or_insert_with(|| Satellite { frames: Vec::new(), passed: 0, failed: Vec::new(), refuted: false });
        let last = sat.frames.last().map(|f| f.gst);
        if last.is_some_and(|l| l > gst) {
            // its time went back: whatever that was, nothing before it can be compared with it
            sat.frames.clear();
        }
        if last != Some(gst) {
            sat.frames.push(Frame::new(gst));
            sat.frames.retain(|f| f.gst + KEPT * SUBFRAME_S > gst);
        }
        let frame = sat.frames.last_mut().expect("just made");
        if let Some(k) = WORDS.iter().position(|&w| w == kind) {
            frame.words[k] = Some(p.word);
        }
        if p.osnma != 0 {
            frame.osnma[((p.gst - 1 - gst) / 2) as usize] = Some(p.osnma);
        }
        let ended = p.gst == gst + SUBFRAME_S - 1;
        // of the one before the last page may have got lost
        for t in last.filter(|&l| l < gst).into_iter().chain(ended.then_some(gst)) {
            self.subframe(p.prn, t);
        }
    }

    /// Goes through what satellite `prn` sent in the subframe at `gst`, which is over.
    fn subframe(&mut self, prn: u8, gst: u32) {
        let sat = self.satellites.get_mut(&prn).expect("it sent a page");
        let Some(frame) = sat.frames.iter_mut().find(|f| f.gst == gst && !f.over) else { return };
        frame.over = true;
        let header = frame.header();
        self.header = header.or(self.header);
        // the second page has the number of the message and of the block, the others an octet of the block each
        let octets: [Option<u8>; PAGES] = frame.osnma.map(|v| v.map(|v| (v >> 32) as u8));
        if let (Some(of), Some(header)) = (octets[1], self.header) {
            self.block(header, of, octets[2..].try_into().expect("13 of them"), gst);
        }
        self.keys(prn, gst);
        self.check();
    }

    /// Takes what came of a block of the message about the chain or the public key.
    fn block(&mut self, header: Header, of: u8, octets: [Option<u8>; 13], gst: u32) {
        let (id, at) = (of >> 4, (of & 15) as usize);
        let (place, longest) = if id < 12 { (&mut self.root, COLLECT_ROOT_S) } else { (&mut self.key, COLLECT_KEY_S) };
        let agree = |had: &[Option<u8>; 13]| had.iter().zip(&octets).all(|(a, b)| a.is_none() || b.is_none() || a == b);
        let same = |b: &Blocks| b.id == id && b.header == header && gst < b.since + longest && agree(&b.blocks[at]);
        let blocks = match place {
            Some(b) if same(b) => b,
            _ => place.insert(Blocks { id, header, since: gst, blocks: [[None; 13]; 16] }),
        };
        let before = blocks.block(at);
        blocks.blocks[at].iter_mut().zip(octets).for_each(|(had, new)| *had = had.or(new));
        let Some(block) = blocks.block(at).filter(|_| before.is_none()) else { return };
        if id < 12 && at == 0 {
            match Rules::read(&block) {
                Some(r) => {
                    let place = &mut self.chains[r.chain as usize];
                    // a root key of the same chain, only later: the chain goes on
                    let same = |c: &Chain| Rules { root_gst: 0, signer: 0, ..c.rules } == Rules { root_gst: 0, signer: 0, ..r };
                    if !place.as_ref().is_some_and(same) {
                        *place = Some(Chain::new(r));
                    }
                    self.unread = false;
                }
                None => self.unread = true,
            }
        }
        let Some(whole) = blocks.whole() else { return };
        if id < 12 {
            self.root_key(header, &whole, gst);
        } else {
            self.public_key(&whole);
        }
    }

    /// Checks a root key's signature (ICD 6.3).
    fn root_key(&mut self, header: Header, message: &[u8], gst: u32) {
        let Some(rules) = Rules::read(message) else { return };
        let end = 13 + rules.key / 8;
        let Some(signature) = message.get(end..end + 64) else { return };
        let signed = [&[header.0], &message[1..end]].concat();
        let Some(chain) = self.chains[rules.chain as usize].as_mut() else { return };
        let Some((_, key)) = self.trust.keys.iter().find(|k| k.0 == rules.signer) else {
            if chain.root == Root::Awaited {
                chain.root = Root::Unknown;
            }
            return;
        };
        let right = VerifyingKey::from_sec1_bytes(key).is_ok_and(|k| Signature::from_slice(signature).is_ok_and(|s| k.verify(&signed, &s).is_ok()));
        if !right {
            // blocks of two messages may have got mixed: collected again from the start
            self.root = None;
            if header.nominal() {
                self.odd_roots.push(gst);
                // each took a whole message of right pages
                self.forged |= self.odd_roots.len() >= FAILED_SUBFRAMES;
            }
            return;
        }
        self.odd_roots.clear();
        if chain.root == Root::Signed {
            return;
        }
        chain.rules = rules;
        chain.root = Root::Signed;
        if !chain.rooted(Key::new(&message[13..end])) {
            // what passed until now passed with somebody else's keys
            self.tags = 0;
            self.satellites.values_mut().for_each(|s| s.passed = 0);
        }
    }

    /// Checks a new public key with the Merkle tree (ICD 6.2), and takes it over.
    fn public_key(&mut self, message: &[u8]) {
        let (place, kind, number) = (message[0] & 15, message[129] >> 4, message[129] & 15);
        // only keys of P-256: 1. Another tree than ours gives another root, which proves nothing
        let Some(key) = message.get(130..163).filter(|_| kind == 1) else { return };
        let mut node = sha256(&[&message[129..163]]);
        for (i, sibling) in message[1..129].chunks_exact(32).enumerate() {
            node = if place >> i & 1 == 1 { sha256(&[sibling, &node]) } else { sha256(&[&node, sibling]) };
        }
        if node == self.trust.tree && !self.trust.keys.iter().any(|k| k.0 == number) {
            self.trust.keys.push((number, key.try_into().expect("33 octets")));
            // the root key that waited for it is read again
            if let Some(Blocks { header, since, .. }) = self.root
                && let Some(whole) = self.root.as_ref().and_then(Blocks::whole)
            {
                self.root_key(header, &whole, since);
            }
        }
    }

    /// Checks the key that `prn` sent in the subframe at `gst`.
    fn keys(&mut self, prn: u8, gst: u32) {
        let Some(header) = self.header else { return };
        let Some(chain) = self.chains[header.chain() as usize].as_mut() else { return };
        // a chain that has just become known begins with the keys that came before
        let new = chain.top.is_none();
        let frames = self.satellites.iter().flat_map(|(&p, s)| s.frames.iter().map(move |f| (p, f)));
        let mut sent: Vec<(&Frame, Key)> =
            frames.filter(|(p, f)| f.over && (new || (*p, f.gst) == (prn, gst))).filter_map(|(_, f)| Some((f, f.key(&chain.rules)?))).collect();
        sent.sort_by_key(|(f, _)| f.gst);
        for (frame, key) in sent {
            match chain.check(frame.gst, key) {
                Some(true) => self.odd_keys.clear(),
                Some(false) if chain.root == Root::Signed => {
                    if frame.header().is_some_and(|h| h.nominal() && h.chain() == header.chain()) {
                        self.odd_keys.push(frame.gst);
                        self.forged |= evident(&self.odd_keys);
                    }
                }
                // one of the two was wrong: the later one stands
                Some(false) => (chain.top, chain.steps) = (Some((frame.gst, key)), 0),
                None => {}
            }
        }
    }

    /// Checks every tag whose key has come (ICD 6.7).
    fn check(&mut self) {
        let Some(header) = self.header else { return };
        let Some(chain) = self.chains[header.chain() as usize].as_ref() else { return };
        let rules = &chain.rules;
        let mut results: Vec<(u8, u8, u8, u32, bool, bool)> = Vec::new();
        let mut done: Vec<(u8, u32, usize)> = Vec::new();
        for (&from, sat) in &self.satellites {
            for frame in &sat.frames {
                for slot in (0..rules.tags().min(20)).filter(|&s| !frame.done[s]) {
                    let Some((about, kind, same)) = frame.info(slot, rules, from) else { continue };
                    let Some(key) = chain.key(frame.gst + if kind == 12 { 11 } else { 1 } * SUBFRAME_S) else { continue };
                    done.push((from, frame.gst, slot));
                    // the header may have been lost: the last one heard then
                    let status = frame.header().unwrap_or(header);
                    if let Some(right) = self.tag(frame, slot, (from, about, kind, same), rules, &key, chain, status) {
                        let counts = status.nominal() && chain.holds() && rules.slot(slot, frame.gst).is_some();
                        results.push((from, about, kind, frame.gst, right, counts));
                    }
                }
            }
        }
        for (from, gst, slot) in done {
            let sat = self.satellites.get_mut(&from).expect("just seen");
            sat.frames.iter_mut().filter(|f| f.gst == gst).for_each(|f| f.done[slot] = true);
        }
        let bits = rules.tag as u32;
        for (from, about, kind, gst, right, counts) in results {
            let sat = self.satellites.get_mut(&about).expect("its data was there");
            if right {
                self.tags += 1;
                // kind 4 is about the time that all send
                if kind != 4 {
                    sat.passed += bits;
                    sat.failed.clear();
                }
            } else if counts && from == about && kind != 4 {
                // of another satellite's data it may be either that is wrong
                sat.failed.push(gst);
                sat.refuted |= evident(&sat.failed);
                self.forged |= sat.refuted;
            }
        }
    }

    /// Whether tag `slot` of `frame` is right. None: what it takes to tell didn't all come through.
    #[allow(clippy::too_many_arguments)]
    fn tag(&self, frame: &Frame, slot: usize, (from, about, kind, same): (u8, u8, u8, u32), rules: &Rules, key: &Key, chain: &Chain, header: Header) -> Option<bool> {
        // a dummy, which is about no data
        if same == 0 {
            return None;
        }
        match rules.slot(slot, frame.gst) {
            Some(Slot::Own(k)) if k != kind || about != from => return None,
            Some(Slot::Other(k)) if k != kind => return None,
            // which data it is about is covered by a MAC of its own, over all such tags
            Some(Slot::Free) => {
                let key = chain.key(frame.gst + SUBFRAME_S)?;
                let free = (1..rules.tags()).filter(|&s| rules.slot(s, frame.gst) == Some(Slot::Free));
                let infos: Option<Vec<u64>> = free.map(|s| frame.mack(s * (rules.tag + 16) + rules.tag, 16)).collect();
                if key.mac(&sequence(from, frame.gst, &infos?), 12) != frame.mack(rules.tag, 12)? {
                    return None;
                }
            }
            _ => {}
        }
        let sent = frame.mack(slot * (rules.tag + 16), rules.tag)?;
        let right = |words: &[(usize, u128)]| key.mac(&message((slot > 0).then_some(about), from, frame.gst, slot, header, words), rules.tag) == sent;
        let data = &self.satellites.get(&about)?.frames;
        // the newest of each word, no older than the tag allows
        let word = |k: usize, back: u32| -> Option<(usize, u128)> {
            let found = data.iter().rev().filter(|f| f.gst < frame.gst && f.gst + back * SUBFRAME_S >= frame.gst).find_map(|f| f.words[k]);
            found.map(|w| (k, w))
        };
        match kind {
            // word 10 comes in every other subframe
            4 => Some(right(&[word(5, same)?, word(6, same.max(2))?])),
            0 | 12 => {
                let mut words: Vec<(usize, u128)> = (0..5).map(|k| word(k, same)).collect::<Option<_>>()?;
                // the number of the set of data, at the start of the first four
                let set = |w: &(usize, u128)| w.1 >> 112 & 0x3FF;
                if words[1..4].iter().any(|w| set(w) != set(&words[0])) {
                    return None;
                }
                // the tag may have been made over what is sent on E5b, where the two flags of valid data can differ for a
                // while (ICD 4.2.1.3): the last bits covered
                let flags = words[4].1;
                Some((0..4).any(|f| {
                    words[4].1 = flags ^ f << (122 - COVERED[4]);
                    right(&words)
                }))
            }
            _ => None,
        }
    }

    pub fn standing(&self, prn: u8) -> Standing {
        let sat = self.satellites.get(&prn);
        Standing { confirmed: sat.is_some_and(|s| s.passed >= LEAST_BITS && !s.refuted), refuted: sat.is_some_and(|s| s.refuted) }
    }

    pub fn findings(&self) -> Findings {
        let chain = self.header.and_then(|h| self.chains[h.chain() as usize].as_ref());
        let confirmed = self.satellites.keys().filter(|&&p| self.standing(p).confirmed).count();
        let mut ahead: Vec<i64> = self.ahead_s.values().copied().collect();
        ahead.sort_unstable();
        let ahead_s = ahead.get(ahead.len() / 2).copied();
        let passed = confirmed >= LEAST_SATELLITES;
        let root = chain.map_or(Root::Awaited, |c| c.root);
        let verdict = match self.header {
            _ if self.forged => Verdict::Forged,
            Some(h) if h.status() == 3 || h.keys() == 7 => Verdict::Off,
            _ if self.unread && chain.is_none() => Verdict::Unread,
            _ if passed && root == Root::Signed && ahead_s.is_some_and(|s| s.abs() > CLOCK_S) => Verdict::Late,
            _ if passed && root == Root::Signed => Verdict::Authentic,
            _ if passed && root == Root::Unknown => Verdict::Unsigned,
            // a subframe of three satellites, or a few of one
            _ if self.pages >= 45 && self.empty == self.pages => Verdict::Silent,
            _ => Verdict::Unknown,
        };
        let blocks = self.root.as_ref().map_or((0, 0), |b| (b.have(), b.need().unwrap_or(0)));
        Findings { verdict, tags: self.tags, blocks, signed: root == Root::Signed, ahead_s }
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A made-up operator that signs a made-up message as Galileo signs its own. Its keys come from a name and are nobody's:
/// only `Operator::trust` believes them, and nothing but the tests and the demo asks for that.
pub struct Operator {
    satellites: Vec<u8>,
    name: String,
    header: Header,
    alpha: [u8; 6],
    root_gst: u32,
    /// The chain from its root key on.
    keys: Vec<Key>,
    signer: p256::ecdsa::SigningKey,
    /// The root key's message.
    root: Vec<u8>,
    tree: [u8; 32],
}

/// Galileo's time by a computer's clock.
pub fn galileo_time(unix: f64) -> u32 {
    (unix as i64 - EPOCH_UNIX + LEAP_S).max(0) as u32
}

/// The table of tags it goes by, and the number of its public key.
const MADE_UP_TABLE: u8 = 34;
const MADE_UP_SIGNER: u8 = 2;
/// How long its chain is, and how long its data stays the same, seconds.
const MADE_UP_CHAIN_S: u32 = 86_400;
const MADE_UP_SET_S: u32 = 600;

impl Operator {
    /// One with these satellites from the hour of `gst` on, for a day.
    pub fn new(name: &str, satellites: &[u8], gst: u32) -> Operator {
        let made = |what: &str| sha256(&[b"SDRetriever, made up: ", name.as_bytes(), what.as_bytes()]);
        let alpha: [u8; 6] = made("alpha")[..6].try_into().expect("six");
        let hour = gst / 3600 * 3600;
        let root_gst = hour - SUBFRAME_S;
        let count = MADE_UP_CHAIN_S / SUBFRAME_S;
        let mut keys = vec![Key::new(&made("chain")[..16])];
        for i in (0..count).rev() {
            keys.push(keys[keys.len() - 1].before(root_gst + i * SUBFRAME_S, &alpha));
        }
        keys.reverse();
        let mut o = Operator {
            satellites: satellites.to_vec(),
            name: name.to_string(),
            header: Header(2 << 6 | 1 << 1),
            alpha,
            root_gst,
            keys,
            signer: p256::ecdsa::SigningKey::from_slice(&made("signer")).expect("below the curve's order"),
            root: Vec::new(),
            tree: made("tree"),
        };
        o.sign(MADE_UP_SIGNER, hour);
        o
    }

    /// Makes the root key's message for a chain from `hour` on.
    fn sign(&mut self, signer: u8, hour: u32) {
        use p256::ecdsa::signature::Signer;
        let (week, hours) = (hour / WEEK_S, hour % WEEK_S / 3600);
        // eight blocks; keys of 128 bits and tags of 40
        let head = [2 << 4 | signer, 0, 4 << 4 | 9, MADE_UP_TABLE, (week >> 8) as u8, week as u8, hours as u8];
        let mut m = [&head[..], &self.alpha, self.keys[0].octets()].concat();
        let signed = [&[self.header.0], &m[1..]].concat();
        let signature: Signature = self.signer.sign(&signed);
        m.extend(signature.to_bytes());
        m.extend(&sha256(&[&signed, &signature.to_bytes()])[..11]);
        self.root = m;
    }

    /// Belief in its keys instead of Galileo's.
    pub fn trust(&self) -> Trust {
        let key = VerifyingKey::from(&self.signer).to_sec1_point(true);
        Trust { keys: vec![(MADE_UP_SIGNER, key.as_bytes().try_into().expect("33 octets"))], tree: self.tree }
    }

    /// The word of `kind` that satellite `prn` sends on the page that begins at `gst`.
    fn word(&self, prn: u8, kind: u128, gst: u32) -> u128 {
        let set = gst / MADE_UP_SET_S;
        let made = sha256(&[self.name.as_bytes(), &[prn, kind as u8], &set.to_be_bytes()]);
        let body = u128::from_be_bytes(made[..16].try_into().expect("16")) >> 6;
        let time = ((gst / WEEK_S) as u128) << 20 | (gst % WEEK_S) as u128;
        let rest = match kind {
            0 => 2 << 120 | time,
            1..=4 => (set as u128 & 0x3FF) << 112 | body & ((1 << 112) - 1),
            // healthy and valid
            5 => body >> 61 << 61 | time << 23,
            6 => body >> 66 << 66 | (LEAP_S as u128) << 58 | (body & 0xFF_FFFF) << 34 | (LEAP_S as u128) << 23 | (gst % WEEK_S) as u128 * 8,
            _ => body,
        };
        kind << 122 | rest
    }

    /// The data that a tag of `kind` sent in the subframe at `gst` is about, and for how long it was the same.
    fn data(&self, prn: u8, kind: u8, gst: u32) -> (Vec<(usize, u128)>, u32) {
        let before = gst - SUBFRAME_S;
        let same = (before % MADE_UP_SET_S / SUBFRAME_S + 1).min(15);
        let words = |ks: &[usize]| ks.iter().map(|&k| (k, self.word(prn, WORDS[k], before))).collect();
        match kind {
            // the time's words: the same however old
            4 => {
                let tens = if before / SUBFRAME_S % 2 == 0 { before } else { before - SUBFRAME_S };
                (vec![(5, self.word(prn, 6, before)), (6, self.word(prn, 10, tens))], same)
            }
            _ => (words(&[0, 1, 2, 3, 4]), same),
        }
    }

    /// The pages of satellite `prn` in the subframe that begins at `gst`: each a word and its bits of OSNMA.
    pub fn subframe(&self, prn: u8, gst: u32) -> [(u128, u64); PAGES] {
        let at = self.satellites.iter().position(|&p| p == prn).expect("one of its own");
        let half = gst / SUBFRAME_S % 2;
        // OS SIS ICD, table 38
        let other: [u128; 4] = if half == 0 { [9, 10, 17, 19] } else { [7, 8, 18, 20] };
        let kinds: [u128; PAGES] = [2, 4, 6, other[0], other[1], other[2], other[3], 16, 0, 22, 1, 3, 5, 0, 16];
        // every satellite a block further
        let n = self.root.len() / 13;
        let block = (gst / SUBFRAME_S) as usize + at * 3;
        let head = [&[self.header.0, (block % n) as u8][..], &self.root[block % n * 13..][..13]].concat();
        // a day later its keys are over: the last one goes on, and nothing passes any more
        let key = |later: u32| &self.keys[(((gst + later * SUBFRAME_S - self.root_gst) / SUBFRAME_S) as usize).min(self.keys.len() - 1)];
        let rules = Rules::read(&self.root).expect("its own");
        let others: Vec<u8> = self.satellites.iter().cycle().skip(at + 1).take(self.satellites.len().max(2) - 1).copied().collect();
        let (mut tags, mut free) = (Vec::new(), Vec::new());
        for slot in 0..rules.tags() {
            let (about, kind) = match rules.slot(slot, gst) {
                Some(Slot::Own(k)) => (prn, k),
                Some(Slot::Other(k)) => (others[(slot + block) % others.len()], k),
                _ => (others[(slot + block) % others.len()], 0),
            };
            let (words, same) = self.data(about, kind, gst);
            let message = message((slot > 0).then_some(about), prn, gst, slot, self.header, &words);
            let info = (about as u64) << 8 | (kind as u64) << 4 | same as u64;
            if rules.slot(slot, gst) == Some(Slot::Free) {
                free.push(info);
            }
            tags.push((key(if kind == 12 { 11 } else { 1 }).mac(&message, 40), info));
        }
        let first = key(1).mac(&sequence(prn, gst, &free), 12) << 4 | tags[0].1 & 15;
        tags[0].1 = first;
        let mack = tags.iter().fold(Bits::default(), |b, &(t, i)| b.put(t as u128, 40).put(i as u128, 16));
        let mack = mack.all(key(0).octets()).put(0, 16).bytes;
        std::array::from_fn(|i| (self.word(prn, kinds[i], gst + 1 + 2 * i as u32), (head[i] as u64) << 32 | field(&mack, 32 * i, 32)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------- the test vectors of the Receiver Guidelines 1.3, annex A ----------

    /// The parts of the pages that satellite 2 sent from second 345631 of week 1248 on, one a second (A.6.3).
    const PARTS: [&str; 30] = [
        "020EB72D6AB6C9DEBDBF3C87EE63C0", "BDFA60936A7475EAAAAA7085944100", "040E82001A000E5910006D31F00000",
        "A68070D8F793F7AAAAAA68A91DCAC0", "06FFFFFFFF0000011248E089E24A80", "8C46B2510E7B56AAAAAA7A56FF0BC0",
        "09A23A5555555555552A0110156B40", "85F48E4603DD972AAAAA7B8D5E4100", "0AADC96FE3DEC7FDC7FFF0FFBDFF00",
        "A6083B13FF8F46EAAAAA723127CAC0", "125A95F82358E0521768C7435B86C0", "871C9883F9C0976AAAAA5A59088BC0",
        "148BB93DF4BB237D30163105D10840", "851E42134280B3EAAAAA6CFB898100", "1010D97DB7D45ADCB5A831D98C00C0",
        "9990055251F6BFEAAAAA6F7FCF0AC0", "009555555555555555555555538140", "918BC4060303E5EAAAAA7BD6FCCBC0",
        "009555555555555555555555538140", "918C503FCEAF48EAAAAA63697AC100", "010E96441475A496001DACFBAA0500",
        "86FCF304B10B70EAAAAA44E2740AC0", "030EBFF0DC080EC363843AC5344440", "A39AFFE8F36C45EAAAAA7BD4640BC0",
        "0554A02C22607F7FC009C0A8C6EA80", "AAAAB3FEAB6E0EEAAAAA754D4B0100", "009555555555555555555555538140",
        "918E47D7C2DBFAAAAAAA4A4B4DCAC0", "1010D97DB7D45ADCB5A831D98C00C0", "99902DE23AC0002AAAAA5EC4050BC0",
    ];
    /// Its tags and keys in that subframe and the next (A.6.1).
    const MACK: [&str; 2] = [
        "4DA9D1D763DE4FDE4439ED5A180F765C4FFE3D1B0FE7025D4D0A02CF4947DAFF180C0F97FF3ABD2312C42DC3A3CDB117FAADB83B5F0B6FEA88EB0000",
        "E37BC4F858B08F0726A9000C12057BB238C883024FC8FB247323050F91F230FE4D02CF2F1C4D28C1220F2E9C651C410CFF23D370497D28AB4B140000",
    ];
    /// The root key's message (A.4), and a public key's (A.7).
    const ROOT: &str = "2210492204E060610BDF26D77B5BF8C9CBFCF70422081475FD445DF0FFF8CD88299FA4605800207BFEBEAC55024053F30F7C69B35C15E608\
         00AC3B6FE3ED0639952F7B028D86867445961FFE94FB226BFF7006E0C451EE3F8728C177FB5E130DA4B44BBE7EC29522";
    const NEW_KEY: &str = "717CBE05D9970CFC9E22D0A43A340EF557624453A2E821AADEAC989C405D78BA06956380BAB0D2C939EC6208151040CCFFCF1FB7156178FD\
         1255BA0AECAAA253F7407B6C5DD4DF059FF8789474061301E1C34881DB7A367A913A3674300E21EAB124EF508389B7D446C3E2ECE8D459FB\
         BD3239A794906F5B1F92469C640164FD87120303B2CE64BC207BDD8BC4DF859187FCB686320D63FFA091410FC158FBB77980EAB8884C0D33\
         D6";
    /// The header that went with them, the key that signed the first, and the tree of the second: made for tests, not in force.
    const HEADER: u8 = 0x82;
    const TEST_KEY: &str = "0303B2CE64BC207BDD8BC4DF859187FCB686320D63FFA091410FC158FBB77980EA";
    const TEST_TREE: &str = "A10C440F3AA62453526DB4AF76DF8D9410D35D8277397D7053C700D192702B0D";
    const WEEK: u32 = 1248 * WEEK_S;

    fn unhex(h: &str) -> Vec<u8> {
        (0..h.len() / 2).map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    fn test_trust(keys: bool) -> Trust {
        Trust { keys: if keys { vec![(2, bytes(TEST_KEY))] } else { Vec::new() }, tree: bytes(TEST_TREE) }
    }

    /// The pages of a subframe that carry a block of a message and these tags and keys, and no data.
    fn carrying(o: &mut Osnma, prn: u8, gst: u32, id: u8, message: &[u8], block: usize, mack: &[u8]) {
        let head = [&[HEADER, id << 4 | block as u8][..], &message[13 * block..][..13]].concat();
        for i in 0..PAGES {
            let osnma = (head[i] as u64) << 32 | field(mack, 32 * i, 32);
            o.page(Page { prn, gst: gst + 1 + 2 * i as u32, word: 16 << 122, osnma }, None);
        }
    }

    /// Tags about nothing that came, and a key.
    fn only_key(key: &str) -> Vec<u8> {
        [vec![0xFF; 42], unhex(key), vec![0; 2]].concat()
    }

    #[test]
    fn the_official_vectors_come_out_right() {
        let mut o = Osnma::new(test_trust(true));
        let root = unhex(ROOT);
        let gst = WEEK + 345_630;
        // eight other satellites bring the root key
        for b in 0..8 {
            carrying(&mut o, 10 + b, gst, 1, &root, b as usize, &only_key("2DC3A3CDB117FAADB83B5F0B6FEA88EB"));
        }
        assert!(o.findings().signed);
        // its own pages have the tags that the document reads from them
        let mut mack = Bits::default();
        for (i, p) in PARTS.chunks(2).enumerate() {
            let [even, odd] = [0, 1].map(|k| u128::from_str_radix(p[k], 16).unwrap());
            let (word, osnma) = crate::galileo::page(even, odd).expect("a right CRC");
            mack = mack.put(osnma as u128 & 0xFFFF_FFFF, 32);
            o.page(Page { prn: 2, gst: gst + 1 + 2 * i as u32, word, osnma }, None);
        }
        assert_eq!(mack.bytes, unhex(MACK[0]));
        assert_eq!(o.findings().tags, 0);
        carrying(&mut o, 2, gst + 30, 1, &root, 0, &unhex(MACK[1]));
        assert_eq!(o.findings().tags, 0, "their key is not out");
        // K4: the first tag and the one about the time
        carrying(&mut o, 2, gst + 60, 1, &root, 0, &only_key("69C00AA7364237A65EBF006AD8DDBC73"));
        assert_eq!(o.findings().tags, 2);
        assert_eq!(o.standing(2), Standing { confirmed: true, refuted: false });
        // K14, five minutes later: the slow one
        carrying(&mut o, 2, gst + 360, 1, &root, 0, &only_key("ED2B77AAED7B633B58A69551FC388421"));
        assert_eq!((o.findings().tags, o.odd_keys.len()), (3, 0));
    }

    #[test]
    fn the_official_chain_leads_to_its_root() {
        let rules = Rules::read(&unhex(ROOT)).unwrap();
        assert_eq!((rules.key, rules.tag, rules.table, rules.signer, rules.tags()), (128, 40, 34, 2, 6));
        assert_eq!(rules.root_gst, WEEK + 345_570);
        let mut chain = Chain::new(rules);
        assert!(chain.rooted(Key::new(&unhex("5BF8C9CBFCF70422081475FD445DF0FF"))));
        // K120 straight away, then those before it
        let later = [(349_170, "01D3E3E2667A0A1894D04BDD98CABA17"), (349_140, "6C9292CEF363E38C563CA756FACE5B89"), (345_600, "EFF999040E19B570835060BEBD23ED92")];
        for (t, k) in later {
            assert_eq!(chain.check(WEEK + t, Key::new(&unhex(k))), Some(true), "{t}");
        }
        assert_eq!(chain.check(WEEK + 345_630, Key::new(&[1; 16])), Some(false));
    }

    #[test]
    fn a_new_public_key_counts_when_the_tree_has_it() {
        // the root key first: its signer is not known until the other message brings it
        let mut o = Osnma::new(test_trust(false));
        let (root, key) = (unhex(ROOT), unhex(NEW_KEY));
        let filler = only_key("2DC3A3CDB117FAADB83B5F0B6FEA88EB");
        let gst = WEEK + 345_630;
        (0..8).for_each(|b| carrying(&mut o, 10 + b, gst, 1, &root, b as usize, &filler));
        assert!(!o.findings().signed);
        (0..13).for_each(|b| carrying(&mut o, 20 + b, gst, 12, &key, b as usize, &filler));
        assert!(o.findings().signed);
        // a key that is not in the tree is worth nothing, and tells nothing against the satellites
        let mut other = key.clone();
        other[140] ^= 1;
        let mut o = Osnma::new(test_trust(false));
        (0..8).for_each(|b| carrying(&mut o, 10 + b, gst, 1, &root, b as usize, &filler));
        (0..13).for_each(|b| carrying(&mut o, 20 + b, gst, 12, &other, b as usize, &filler));
        assert!(!o.findings().signed && o.trust.keys.is_empty() && !o.forged);
    }

    #[test]
    fn galileos_keys_are_leaves_of_its_tree() {
        // key 2 with its three neighbours up the tree, as the Service Centre publishes them; key 1 is the leaf beside it
        let t = Trust::galileo();
        let leaf = |k: &(u8, [u8; 33])| sha256(&[&[1 << 4 | k.0], &k.1]);
        let first = leaf(&t.keys[0]);
        assert_eq!(first, bytes::<32>("7B944FA20915C7931D48DD016D94F9C6381FD37DC6C125D97015272FDDE41393"));
        let beside = [
            "6AAFDE28017BF0744D42819CE40E3A0CDA1ECA3F7A4EA67E134E7AA714C1E843",
            "DE73D209E4C5BCDC34CD117F2FE40FD08B110009997AD2B3291D3A2CF29943F9",
            "84DE3669E6DA551292979E5B8D045787FA967C57CC23638A30237614EDD9171A",
        ];
        let node = beside.iter().fold(sha256(&[&first, &leaf(&t.keys[1])]), |n, b| sha256(&[&n, &bytes::<32>(b)]));
        assert_eq!(node, t.tree);
        assert!(t.keys.iter().all(|k| VerifyingKey::from_sec1_bytes(&k.1).is_ok()), "points of the curve");
    }

    // ---------- the made-up operator ----------

    const PRNS: [u8; 5] = [3, 8, 13, 21, 30];
    const START: u32 = 1400 * WEEK_S + 2 * 86_400 + 3600 * 5 + 1200;

    /// Subframes of the operator's satellites, each page as `meddle` leaves it (false: it doesn't come through), with the
    /// clock `late` seconds behind the satellites.
    fn hear(o: &mut Osnma, op: &Operator, from: u32, count: u32, late: f64, mut meddle: impl FnMut(u8, u32, &mut u128, &mut u64) -> bool) {
        for s in 0..count {
            let gst = from + s * SUBFRAME_S;
            let sent = PRNS.map(|p| (p, op.subframe(p, gst)));
            for i in 0..PAGES {
                for (prn, pages) in &sent {
                    let (mut word, mut osnma) = pages[i];
                    let t = gst + 1 + 2 * i as u32;
                    if meddle(*prn, t, &mut word, &mut osnma) {
                        o.page(Page { prn: *prn, gst: t, word, osnma }, Some((EPOCH_UNIX - LEAP_S + t as i64) as f64 - late));
                    }
                }
            }
        }
    }

    fn operator() -> Operator {
        Operator::new("test", &PRNS, START)
    }

    #[test]
    fn real_satellites_are_told_within_two_minutes() {
        let op = operator();
        let mut o = Osnma::new(op.trust());
        hear(&mut o, &op, START, 1, 0.3, |_, _, _, _| true);
        assert_eq!(o.findings().verdict, Verdict::Unknown);
        assert!(o.findings().blocks.0 > 0);
        hear(&mut o, &op, START + 30, 3, 0.3, |_, _, _, _| true);
        let f = o.findings();
        assert_eq!((f.verdict, f.signed, f.ahead_s), (Verdict::Authentic, true, Some(0)), "{f:?}");
        assert!(PRNS.iter().all(|&p| o.standing(p).confirmed));
        // and on, over a change of the data and the slow tags
        hear(&mut o, &op, START + 120, 40, 0.3, |_, _, _, _| true);
        assert_eq!((o.findings().verdict, o.forged, o.odd_keys.len()), (Verdict::Authentic, false, 0));
        assert!(o.satellites.values().all(|s| s.failed.is_empty()));
        assert!(o.findings().tags > 5 * 38 * 5, "{}", o.findings().tags);
    }

    #[test]
    fn pages_that_get_lost_only_take_longer() {
        // one of four doesn't come through
        let op = operator();
        for seed in 1..6 {
            let mut o = Osnma::new(op.trust());
            let mut rng = crate::voice::Lcg(seed);
            hear(&mut o, &op, START, 20, 0.0, |_, _, _, _| rng.next() > -0.25);
            let f = o.findings();
            assert_eq!((f.verdict, o.odd_keys.len(), o.odd_roots.len()), (Verdict::Authentic, 0, 0), "{seed} {f:?}");
            assert!(o.satellites.values().all(|s| s.failed.is_empty()));
        }
    }

    #[test]
    fn nobody_elses_keys_are_believed() {
        // a whole forgery with a chain and a signature of its own, under the number of the real key
        let (real, forger) = (operator(), Operator::new("forger", &PRNS, START));
        let mut o = Osnma::new(real.trust());
        hear(&mut o, &forger, START, 3, 0.0, |_, _, _, _| true);
        assert_ne!(o.findings().verdict, Verdict::Authentic);
        hear(&mut o, &forger, START + 90, 6, 0.0, |_, _, _, _| true);
        assert_eq!(o.findings().verdict, Verdict::Forged);
        // the keys of the tests and the demo are nothing to the app
        let mut o = Osnma::new(Trust::galileo());
        hear(&mut o, &real, START, 12, 0.0, |_, _, _, _| true);
        assert_eq!(o.findings().verdict, Verdict::Forged);
    }

    #[test]
    fn a_forged_orbit_is_told() {
        // the real satellites' signatures with another orbit for one of them; the CRC is right
        let op = operator();
        let mut o = Osnma::new(op.trust());
        let mut forge = |prn: u8, _: u32, word: &mut u128, _: &mut u64| {
            if prn == 13 && *word >> 122 == 2 {
                *word ^= 1 << 60;
            }
            true
        };
        hear(&mut o, &op, START, 3, 0.0, &mut forge);
        assert!(!o.forged, "one subframe is no evidence");
        hear(&mut o, &op, START + 90, 5, 0.0, &mut forge);
        assert_eq!(o.findings().verdict, Verdict::Forged);
        assert!(o.standing(13).refuted && !o.standing(8).refuted && o.standing(8).confirmed);
    }

    #[test]
    fn keys_of_no_chain_are_told() {
        // the real root key played back, and keys that don't lead to it
        let op = operator();
        let mut o = Osnma::new(op.trust());
        hear(&mut o, &op, START, 6, 0.0, |_, t, _, osnma| {
            if (t - 1) % SUBFRAME_S / 2 == 12 {
                *osnma ^= 1 << 5;
            }
            true
        });
        assert_eq!(o.findings().verdict, Verdict::Forged);
        assert_eq!(o.findings().tags, 0);
    }

    #[test]
    fn single_faults_are_no_forgery() {
        // now and then a page whose CRC is right by chance: one in a thousand, where really it is one in millions
        let op = operator();
        for seed in 1..6 {
            let mut o = Osnma::new(op.trust());
            let mut rng = crate::voice::Lcg(seed);
            hear(&mut o, &op, START, 60, 0.0, |_, _, word, osnma| {
                if rng.next() > 0.499 {
                    *word ^= 1 << ((rng.next() + 0.5) * 120.0) as u32;
                    *osnma ^= 1 << ((rng.next() + 0.5) * 40.0) as u32;
                }
                rng.next() > -0.3
            });
            assert_eq!((o.findings().verdict, o.forged), (Verdict::Authentic, false), "{seed}");
        }
    }

    #[test]
    fn an_old_recording_is_told_by_its_time() {
        let op = operator();
        for late in [-3600.0, 40.0, 7.0 * 86_400.0] {
            let mut o = Osnma::new(op.trust());
            hear(&mut o, &op, START, 5, late, |_, _, _, _| true);
            let f = o.findings();
            assert_eq!((f.verdict, f.ahead_s), (Verdict::Late, Some(late as i64)));
        }
    }

    #[test]
    fn a_service_that_is_off_is_no_forgery() {
        let op = operator();
        // no signatures at all
        let mut o = Osnma::new(op.trust());
        hear(&mut o, &op, START, 2, 0.0, |_, _, _, osnma| {
            *osnma = 0;
            true
        });
        assert_eq!(o.findings().verdict, Verdict::Silent);
        // and "don't use", with whatever comes with it
        let mut o = Osnma::new(op.trust());
        hear(&mut o, &op, START, 8, 0.0, |_, t, _, osnma| {
            if (t - 1) % SUBFRAME_S == 0 {
                *osnma |= 3 << 38;
            } else {
                *osnma ^= 1 << 7;
            }
            true
        });
        assert_eq!((o.findings().verdict, o.forged), (Verdict::Off, false));
    }

    #[test]
    fn a_key_that_isnt_known_is_said() {
        let mut op = operator();
        op.sign(7, START / 3600 * 3600);
        let mut o = Osnma::new(op.trust());
        hear(&mut o, &op, START, 5, 0.0, |_, _, _, _| true);
        assert_eq!((o.findings().verdict, o.findings().signed), (Verdict::Unsigned, false));
    }
}
