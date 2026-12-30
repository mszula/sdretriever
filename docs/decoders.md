# Decoders

Signal processing lives in `dsp/`, a Rust crate compiled to WASM for the app and natively for tests and examples. This
page says what each part does and how to run it on a recording.

Recordings are cs8: interleaved signed 8-bit I and Q, as `hackrf_transfer` writes them. Run the examples from `dsp/`.
`FILE.cs8` is your recording. The numbers after it are usually the centre frequency in MHz and the sample rate, and the
comment at the top of each file in `dsp/examples/` lists the arguments.

```bash
cd dsp
cargo test --release
cargo run --release --example identify -- FILE.cs8 2280000 98000000 98250000 200000
```

`identify` runs the same path as the app: features, class, then the decoders that could confirm it. Its arguments are the
sample rate, the centre of the recording, the signal's frequency and its width, all in Hz.

## All recordings at once

The tests run on synthetic signals. What a change does to real ones shows in `recordings`, which takes every recording
in `skany/` (git ignores it; `--dir` takes another folder) through the app's recognition and compares what was read with
the last run you accepted:

```bash
cargo run --release --example recordings                # what differs, and the exit code 1 if anything does
cargo run --release --example recordings -- 2427 dab_   # only files with one of these in their path
cargo run --release --example recordings -- --accept    # what it reads now is right
```

A signal that lost its name is marked `LOST`, one that got a name `gained`, and any other that reads differently
`changed`, each with the fields that differ. Measurements that moved are only counted (`--all` lists the larger moves),
because every change to a filter moves them. The first run accepts everything, and so does a recording's first time.

It reads `.cs8` files and the `.sigmf` archives that the app saves. `sdretriever.dumpCaptures()` names its files so that
the tool knows where and how fast they were recorded. For any other `.cs8`, put a line `NAME fc=433920000 fs=2280000` in
a `recordings.txt` beside it. The detector picks the signals to look at, once for each recording, so that later runs
compare the same ones; `--find` picks them again.

The accepted results are in `accepted.json` in the same folder. They name what was heard, cells and addresses included,
so keep them out of the repository like the recordings. The tool runs what the app runs on a capture, and APRS. Not in it:
rtl_433, the pulse captures of radars, and what only a followed stream gives (DAB's sound, a TV picture, Meteor's
pictures).

## From sweep to signal

- `sweep.rs` assembles the HackRF's hardware sweep the way `hackrf_sweep` does. `rtl_sweep.rs` does the same in software
  for radios that retune step by step.
- `detector.rs` finds signals in the sweeps. `--example csv -- FILE.csv` runs it on a recording from `hackrf_sweep -r`,
  and `--example rows` on sweeps dumped from the app.
- `features.rs` measures a signal: width, flatness, carrier, envelope, bursts and their rhythm, OFDM symbol time, FSK
  levels.
- `classify.rs` turns the features into a class with a confidence and the evidence behind it.
- `receiver.rs` and `fm.rs` demodulate for listening.

Two details of the detector came from real signals. A burst has to rise 15 dB above the local noise floor, not only
above the median of its bin, because the power of a single FFT is exponentially distributed and noise got through.
And analysis starts after 20 HackRF sweeps: with 8, about 130 of 61,000 bins of pure noise passed the threshold.

### Lines of the radio's own

A radio also hears itself: narrow steady lines that no transmitter sends, and the noise of its power supply. The list
hides both behind a switch. There are two kinds of lines:

- Lines of the clock stay where they are however the radio is tuned. The HackRF has them on multiples of 10 MHz, and
  the detector marks them there (`Signal::clock_spur`, `clockSpurs` in `spec.ts`).
- Lines that come from the synthesiser move with the tuning, so no list of frequencies can name them. The sweep always
  tunes the same way and sees such a line all the time, steady to a decibel, while a capture is tuned otherwise and
  finds nothing there. The detector marks a lone line that never pauses (`Signal::line`), a capture measures how far
  anything steady at the target stands over its surroundings (`features::Steady`, `stands_db`), and a line missing from
  two captures is the radio's own (`goneAfter` in `recognition.ts`) until a capture finds it. This holds for any radio.

A line that a capture does find is a bare carrier, and must not pass for AM. Noise 15 dB below a carrier moves its
envelope by 13%, as shallow AM does, but it moves the phase as much. `am_depth` in `features.rs` therefore takes what is
in quadrature with the carrier away from what is in phase with it, and only the rest counts as modulation.

A switching power supply leaves noise 50 to 300 kHz wide on every multiple of the frequency it switches at. One such
piece alone looks like OFDM, a run of packets or a strange FM station, in the middle of the airband too. Together they
make a comb, which nothing that transmits does. `combs.ts` in the app looks for one between 1 and 3.5 MHz among the
signals below 250 MHz that a capture has shown and no decoder has read. It takes at least ten teeth, and a chance below
one in a billion that signals strewn at random would fit that frequency as well: 300 scrambled scans gave no comb. The
recordings from a HackRF One have a comb of 2.321 MHz with 21 of the 24 teeth from 107 to 160 MHz. Its converter
(TPS62410) switches at 2.0 to 2.5 MHz by the data sheet, so that is the likely source, though nobody has measured it on
the board. A charger near any radio would do the same, so the search does not ask which radio it is. The frequency found
also says which of the later signals belong to the comb. A signal that a decoder read or the user named never does.

## Constellation and MER

`constellation.rs` measures what a decoder's symbols look like once the decoder has demodulated and read the signal.
It takes the points where the receiver decides on them, on the decoder's own carrier and clock, finds the best gain
and the nearest ideal point for each one, and gives the modulation error ratio (ETSI TR 101 290, 9.11) plus up to 640
points for the card. Bursts and frames go in each at its own level, brought to unit power, so that transmitters near
and far gather on the same points. Only a decoder that read something hands its points over, so that picture is never
a guess. A
signal no decoder named gets the picture of the blind analysis instead (below), and the card calls its modulation
an estimate.

| Decoder | What the card shows |
| --- | --- |
| TETRA | π/4-DQPSK on its eight phases, the carrier taken from the eighth power |
| Iridium, Meteor, Orbcomm | the burst's or the stream's points on four phases |
| VDL2 | D8PSK where the decoder's carrier loop left it, only bursts whose Reed–Solomon held |
| HFDL | the data symbols after the equaliser, descrambled, of the latest burst with a good CRC |
| DMR | the four levels of 4FSK, read between samples at each burst's best instant |
| Wi-Fi, V2X | the equalised data carriers of frames with a good FCS, the richest modulation heard ten symbols or more |
| DAB | the change of phase between symbols, each carrier against its own level |
| 5G NR | the broadcast channel (PBCH) of the block whose MIB was read |
| LTE | the broadcast channel (PBCH) of the frames whose MIB agreed, transmit diversity combined |
| NB-IoT | the broadcast channel (NPBCH) on the ports the MIB was read with |
| DRM | the QPSK of the fast access channel (FAC), from the blocks whose CRC held |
| CDR | the service data channel, from the subframes whose system information held |
| DVB-T2 | the first cells of the PLP with the richest constellation that a block held in, a rotated one turned back with its imaginary part from the cell that carried it |
| DVB-T | the equalised data cells of eight symbols against the constellation the TPS names, α's points when hierarchical |
| ISDB-T | the data cells of the layer with the most segments, when every segment is coherent |
| ATSC | the eight levels of six segments |
| P25, YSF | the four levels of C4FM, from the frames that passed their checks |
| NXDN, dPMR, M17 | the four levels of 4FSK, likewise |
| POCSAG, FLEX | two levels, or FLEX's four, from batches and frames that passed their checks |
| Zigbee | the chips of O-QPSK, each in-phase chip with the quadrature one a chip later, turned onto the phase of their symbol, from frames whose check sequence held |
| Z-Wave | the two levels at 9.6 and 40 kbit/s, from frames whose check held (at 100 kbit/s an eye, below) |
| Sigfox | the strongest frame's symbols on their two phases, the carrier followed from symbol to symbol |
| UAT | the two levels of every bit of frames whose Reed–Solomon code held |

One LTE or 5G capture often holds several carriers. Each constellation goes with the frequency of its carrier, and a
signal shows only that of the carrier it is on.

DVB-T equalises each symbol from its scattered pilots, whose signs come from the standard's sequence. ISDB-T's start
anew in each segment from values the receiver does not hold, so it equalises with the square of the channel, which a
sign does not change: the root's unknown sign turns a square constellation over onto itself. ATSC's levels are the
real part at each symbol once the pilot is at 0 Hz and the matched filter applied. The pilot's phase, followed over
the capture, is the carrier's, and each segment finds its own symbol timing, so a clock some ppm off does not smear
them. In OFDM a receiver's clock error spills between the carriers far from the middle: at 9 ppm it sets a ceiling of
about 31 dB on ISDB-T's mode 3.

The OFDM decoders whose cells cover the whole channel also give the MER carrier by carrier
(`constellation::measure_carriers`): DAB, DVB-T, DVB-T2, ISDB-T and Wi-Fi. The card draws it as bars in at most 96
groups of neighbouring carriers, the lowest on the left, so what one number averages away shows where it happens: an
echo makes the channel rise and fall across it, and the noise with it, a narrow interferer takes a few carriers down,
and a clock error the ones at both edges (ISDB-T's test finds 45 dB in the middle and 27 dB at the edges at 9 ppm). A
group with fewer than 24 cells stays empty: the pilots, Wi-Fi's middle carrier, ISDB-T's segments of another layer.
DVB-T2 follows each cell's carrier back through the frequency, time and cell interleavers; a rotated point takes its
imaginary part from another carrier and counts for the carrier of its real part. LTE, 5G and NB-IoT have none: their
points come from the broadcast channel alone, 72 or 240 subcarriers in the middle of the carrier.

For frequency shift keying the levels come from the FM discriminator. What a tuning error adds and the scale are
fitted to the nearest levels, not taken from the mean, since idle words and preambles leave the data unevenly spread.
GMSK and GFSK have no such picture: their Gaussian filter spreads each symbol into its neighbours on purpose, so a
distance to the nearest level would call a clean signal poor. For them `constellation::eye` takes the frequency over
packets whose check held, decides their symbols again, and fits the course those symbols give (Gaussian pulses of the
standard's BT) to the frequency, block by block of 200 symbols, for the deviation and what is left of a tuning error.
Both are averaged over half a symbol first. The card draws the eye, the frequency a symbol either side of each
decision laid over the others, and gives the FSK error: the RMS distance from that course over every sample, as a share
of the deviation, as instruments give it. The moment of the decisions is the one where the course fits best: the
widest opening of the eye moves with the noise. White noise of σ in each part adds √2·σ / (w·d) to the error, w the
samples of half a symbol and d the deviation in radians a sample, and the tests find it within 10%.

| Decoder | What the eye is made of |
|---|---|
| GSM | the synchronisation bursts that decoded, taken from the capture again through a 170 kHz low-pass: the decoder's 120 kHz one narrows the swings by a fifth |
| DECT | sync and A-field of the bursts whose R-CRC held |
| Bluetooth LE | advertising packets whose CRC held, at 4 MS/s |
| AIS | the messages whose CRC held, from the discriminator at its 9600 bit/s channel |
| RS41 | the first 800 bits of frames that parsed, from the NFM audio at 24 kHz, whose scale the receiver knows |
| Z-Wave | frames at 100 kbit/s (BT 0.6) whose CRC held, from the discriminator at about 400 kHz |

D-STAR, read by the shared digital voice listener, has no eye yet.

A carrier that is off, a wrong clock or multipath shows as clouds that turn, smear or stretch. With a good receiver
MER is the signal-to-noise ratio at the decisions, but a decoder's loops can set a ceiling of their own: the DMR
discriminator and its filters reach about 22 dB on a clean signal, and Iridium's fast carrier loop about 18 dB. The
pagers' filter, which sums one symbol while the transmitter's raised cosine spreads it into the next, stops at about
16 to 19 dB, so their picture tells a weak signal from a strong one only below that. UAT's two samples a bit, and
the filter that keeps out the noise, stop a clean signal at about 18 dB.

### Blind analysis

`blind.rs` reads the modulation of a signal from the signal alone, for the ones no decoder knows. The symbol rate is
the line the symbols leave in the spectrum of the signal's power (the filter of phase shift keying makes the envelope
dip between symbols) or of how fast its phase turns (frequency shift keying). For phase shift keying, the power of
the symbols that wipes the data off tells the order: the square for BPSK, the fourth power for QPSK and for 16-QAM
(whose amplitude varies), the eighth for 8PSK. π/4-DQPSK turns by an odd number of eighths each symbol, so the fourth
power of the turn is −1. The receiving filter is a root raised cosine with a roll-off of 0.3, whatever the
transmitter used. Frequency shift keying keeps the levels the features found, read at each symbol, and the index
(neighbouring levels apart over the rate): two levels about half the rate apart are GMSK or GFSK, which get no
picture, as above. Filtered phase shift keying can pass for levels of frequency, so levels that read poorly at the
symbols give way to phase shift keying when that reads.

The sweep sees a signal through bins tens of kHz wide: its frequency can be off the signal's middle and its width
many times the signal's (a TETRA carrier's target lands 40 kHz off it, 400 kHz wide). A narrow signal (under 100 kHz)
is first found again within twice its width, where a channel as wide as it measured holds the most power, and gets a
channel of its own there, in which `features.rs` measures all of it: width, spectrum, envelope, frequency levels and
modulation. That is how an AM carrier or a bare carrier beside its target keeps its line in the middle. Its middle is
the frequency a signal no decoder places is shown at, with the width measured there; wider signals are measured where
their target says, so neighbouring carriers stay apart. Through a channel that narrow, 250 µs of noise now and then rose
6 dB over the quietest and passed for a burst, so the envelope's windows there hold at least 16 over the channel's width
(0.64 ms in 25 kHz).

The class says only "PSK" or "FSK", with the modulation and the symbol rate as evidence, never a service, and a
decoder's name replaces both. On synthetic signals with noise, a 700 Hz offset and 40 ppm of clock drift the rate
comes within 0.3%, and the name holds down to a signal-to-noise ratio in the symbol rate's band of about 8 dB for
BPSK, 12 dB for QPSK and π/4-DQPSK and 16 dB for 8PSK. Noise, an AM or FM voice and a carrier get none.

## Broadcast

| Signal | Source | Example |
|---|---|---|
| FM and RDS: name, RadioText, PI, alternative frequencies, the artist and title from RadioText+, the broadcaster's other programmes, the programme-type name, the extended country code (and, where known, the country), from the TMC traffic service what its messages tell of, and whether the station warns the public right now (programme type 31) | `fm.rs`, `rds.rs`, `tmc.rs` | `rds` |
| DAB: ensemble, stations and labels from the FIC, DAB+ and DAB audio frames, what plays and the pictures sent with it (SlideShow), transmitters by their TII, warnings to the public: which station reads them, how urgent they are and for where | `dab.rs`, `dab_audio.rs`, `dab_warnings.rs`, `mot.rs` | `dab -- FILE.cs8`, `dab_listen -- FILE.cs8 SID out` (2.048 MS/s, centred on the block) |
| DVB-T2: the P1 symbol gives the FFT size and guard interval group; the L1 signalling the guard interval, pilots, network, system and cell IDs, and each PLP's modulation, code rate and bit rate; the PLPs give the transport stream: services, their names, streams, channel number (from the NIT) and type, the programmes on now and next, and the region's time offset (from the TOT) | `dvbt2.rs`, `dvbt2_data.rs`, `dvb_fec.rs`, `mpeg_ts.rs` | `dvbt2 -- FILE.cs8` (64/7 MS/s, centred on the channel; `BLOCKS=n` decodes up to n PLP blocks) |
| DVB-T: the TPS gives the mode, constellation, hierarchy, code rates, guard interval, cell ID and bit rate; the data gives the transport stream: services, their names, streams, channel number (from the NIT) and type, the programmes on now and next, and the region's time offset (from the TOT) | `dvbt.rs`, `dvbt_data.rs`, `ofdm.rs`, `mpeg_ts.rs` | `tv -- FILE.cs8 8` (8/7 of the channel's width, centred on it), `tv_live -- dvbt FILE.cs8 8 > out.ts` |
| ISDB-T: the TMCC gives each layer's segments, modulation, code rate and interleaving, one-seg and the emergency warning flag | `isdbt.rs`, `ofdm.rs` | `tv -- FILE.cs8 6` |
| ATSC 1.0 (8VSB): field syncs and the pilot; the data gives the transport stream: channels with their names, numbers (from the TVCT) and streams | `atsc.rs`, `atsc_data.rs`, `rs.rs`, `mpeg_ts.rs` | `tv -- FILE.cs8 6`, `tv_live -- atsc FILE.cs8 > out.ts` |
| DTMB: the frame headers and which of the three they are; the data gives the modulation, code rate, interleaver and bit rate, and the transport stream: the network, services, their names and streams | `dtmb.rs`, `dtmb_data.rs`, `mpeg_ts.rs` | `tv -- FILE.cs8 8`, `tv_live -- dtmb FILE.cs8 8 > out.ts` |
| A TV programme's picture and sound, live: MPEG-2, AVS, AVS+, H.264 and HEVC; AC-3, E-AC-3, MPEG audio and AAC | `tv.rs`, `tv_live.rs`, `mpeg2.rs`, `avs.rs`, `yuv.rs`, `eac3.rs` | `ts_video -- FILE.ts [PID] > out.yuv`, `eac3 -- FILE.ec3 out.wav` |
| Analogue video: broadcast TV in AM with a vestigial sideband, and video in FM from FPV drones, wireless cameras and amateur TV; the lines, the line sync, the colour system, the sound subcarrier and broadcast TV's system, or that a game console draws it | `video.rs` | `video -- FILE.cs8 FS OFFSET_HZ WIDTH_HZ` |
| Its picture, in colour for PAL and NTSC, and its sound | `picture.rs` | `picture -- FILE.cs8 FS OFFSET_HZ WIDTH_HZ OUT` writes the last picture and the sound |
| AM broadcasting on the long, medium and short waves: a carrier that never drops, with speech or music on it | `am.rs` | `am -- --scan FILE.cs8 9.5 2.28e6` |
| DRM on the long, medium and short waves (modes A to D): mode, channel width, constellations, the services with their IDs, labels, language, programme type and audio coding | `drm.rs` | `drm -- FILE.cs8 FS OFFSET_HZ`, or `scan` in place of the offset |
| CDR, China's digital radio in the FM band, beside an analogue station or alone (modes 1 to 3): the network's name, ID, country and frequencies, the neighbouring networks' frequencies, the programmes with their IDs, audio coding and language, modulation, code rate | `cdr.rs`, `cdr_fec.rs` | `cdr -- FILE.cs8 FS OFFSET_HZ`, or `scan` in place of the offset |
| HD Radio, the digital sidebands of FM stations in North America: the station's name, slogan and message, emergency alerts, the programmes with their types and the artist and title of what they play | `hdradio.rs` | `hdradio -- FILE.cs8 FS [OFFSET_HZ]` (`.cu8` too) |
| Time signals on long waves: DCF77 (77.5 kHz), MSF (60 kHz), JJY (40 and 60 kHz), WWVB (60 kHz), ALS162 (162 kHz), e-CzasPL (225 kHz), and DCF49 (129.1 kHz), HGA22 (135.6 kHz) and DCF39 (139 kHz) of EFR: the date and time, summer time, a change of it or a leap second to come, MSF's and WWVB's DUT1 | `timecode.rs`, `efr.rs` | `timecode -- FILE.cs8 0.0895 500e3` |

RDS takes its carrier and its bit clock from the stereo pilot, so it is read only where the pilot stands more than 10 dB
over the noise beside it. Blocks A and B make a group, each with a CRC of 10 bits, and noise passes for that in about
two captures of a thousand: without the pilot, one such group named a signal FM broadcasting. On synthetic stations the
first groups come at a pilot of 16 dB, and with the strongest RDS allowed at about 10 dB.

RadioText+ tags parts of the RadioText, such as the artist and the title, in a group that a 3A group announces.
The card shows them while the station says an item is running, and only once every tagged character has come. EON
(14A) sends the names of the broadcaster's other programmes, and the card lists those whose whole name has come. Both
have been checked on synthetic signals only.

DAB audio is decoded by the browser through WebCodecs. The crate only delivers the access units and Layer II frames.
Pictures come through the few bytes that a station leaves beside its sound, so one of 20 kB can take half a minute.
`mot.rs` hands on only what begins like a JPEG or a PNG, and is checked on synthetic streams only.

All transmitters of a DAB network send the same signal on the same frequency, but each fills the null symbol of every
other frame with a few carrier pairs of its own: its TII (EN 300 401, clause 14.8). The comb of pairs is the SubId,
the four pairs lit out of the comb's eight are the MainId. `dab.rs` multiplies each pair's two carriers, which share
one phase, so what is left is the channel, alike for all pairs of one transmitter: it adds up over the four copies
across the band and over the frames, and noise does not. The card lists the transmitters heard, each against the
strongest. FIG 0/22, where a network may say where its transmitters stand, is not read. TII has been checked on
synthetic signals only, with three transmitters 6 dB apart, delays and noise.

A DAB ensemble can warn the public in two ways, and `dab_warnings.rs` reads both from the FIC. The Emergency Warning
System (ETSI TS 104 089, FIG 0/15) says which sub-channel or which other ensemble reads the warning, how urgent it is,
and where it applies, as rectangles down to a few hundred metres. An ensemble that takes part says so all the time, also
when it has nothing to warn of, and the card shows that. The older alarm announcement (FIG 0/19 and 0/26 of EN 300 401)
says only who reads it, and counts only when the ensemble announces that it has alarms at all. What the warning is
about comes as sound and in the station's text. The stage and the area are sent for the first seconds only, so for a
warning that has begun before, the app says that it may be a test. A real test is shown and not notified of. When the
app knows where you are and the warning is for another place, it goes to the journal without a notification.

An FM station warns by changing its programme type to 31. The app looks at the last five groups, not at the type the
station has most of the time. On DAB and FM alike a warning is noticed while you listen to the station. The scan notices
one only when it happens to record that signal during the warning. Both have been checked on synthetic signals, and the
areas on the examples in the standard.

The app records a TV channel whole, at 8/7 of its width, and tries DVB-T2's P1 first. The channels are those of the
region, except in a recording made at that rate, which holds one channel by itself and may come from anywhere. Without
one, an OFDM symbol goes to DVB-T and then ISDB-T, a 6 MHz channel with no OFDM to ATSC, and what none of them claimed
to DTMB. DVB-T and ISDB-T send their signalling one bit per symbol by differential BPSK on a few carriers. `ofdm.rs`
finds those carriers without the standards' tables: it times the symbols by their cyclic prefix, follows the receiver's
clock drift, and keeps the carriers whose product with the previous symbol stays on one axis and changes sign together.
So a frequency error of whole carrier spacings does not matter. A TPS frame counts when its sync word and BCH code
agree. A TMCC frame counts when its parity checks. A TMCC frame lasts a quarter of a second, so one cut off by the end
of a capture is completed from the bits before its sync word, which the frame before sent the same. ATSC is found by its
field sync, which comes back every 24.2 ms while the data between never repeats. A receiver's clock 10 ppm off already
makes a field 1.7 samples longer or shorter, enough to lose it, so the field's length is found first: in the capture
summed over 8 samples, at lags 4 samples apart, then sample by sample at the sync it shows. That holds with the clock up
to 60 ppm off, and the tests go to 50. ATSC 3.0 is not recognised. DVB-T and ISDB-T have been checked on synthetic
signals only: the multiplexes heard so far were DVB-T2, and these decoders find nothing in them. ATSC has been checked
on a recording of a real station too.

`atsc_data.rs` reads ATSC's data. 8VSB is a single carrier, so echoes are taken off by an equaliser instead of being
measured carrier by carrier: 121 complex taps a symbol apart, solved for each field from the 704 symbols of its sync that
are known beforehand, and held near those of the field before. The pilot, followed through the capture, gives the
carrier, and a line through the field syncs the symbol clock. Twelve trellis codes take turns symbol by symbol, and each
goes through a Viterbi decoder of its own. After the interleaver RS (207,187) corrects the packets. The names and the
channels' numbers are in ATSC's own table (the TVCT of A/65). The real station comes out at an MER of 28 dB, all of its
packets right, both of its channels named in every half second. A strong echo has to be a few times nearer than the
equaliser's 8.4 µs. The programmes' titles (the EIT of A/65) are not read.

DTMB (GB 20600) sends a pseudo-random header in front of every 3780 symbols, 420, 595 or 945 symbols long at 7.56
million a second. The headers of 420 and 945 symbols go on past the end of their sequence, so their start comes again
within the header, and the one of 595 is the same in every frame. The data never repeats. `dtmb.rs` looks for that
repetition at the pace of each kind of frame, which names the system and the header.

`dtmb_data.rs` reads DTMB's data. The receiver knows each header, so the header gives the channel's echoes, averaged
over the frames near it, and the carrier's phase. What the headers on both sides spill into the 3780 symbols between
them is taken off and what those spill out is folded back, and then a division in the frequency domain undoes the
channel. The 3780 are either carriers or symbols sent one after another, and 36 of them name the constellation, the code
rate and the interleaver. The interleaver spreads a frame over the 170 or 510 that follow, a third of a second, so the
app takes a second of a multiplex it knows to be DTMB. The LDPC code (7493 bits) and a BCH code of 762 bits correct what
is left. Both recorded multiplexes, one of single symbols with the header of 595 and one of carriers with that of 945,
come out with every packet right. The header of 420, the constellations they don't use and 4-QAM with its NR code have
been checked on synthetic signals only. China's stations send their texts in GB 2312 without naming the table, so text
from DTMB whose high bytes all come in pairs is taken for Chinese, and the browser's `TextDecoder` has the characters.

`dvbt_data.rs` decodes DVB-T's data once the TPS are read. Here the standard's tables are needed: the continual
pilots, which keep their phase from symbol to symbol, give the whole carriers of frequency error, and the TPS
carriers give each symbol's place in its frame. A whole-carrier error also turns every carrier's phase by the same
angle from one symbol to the next, through the guard interval; the continual pilots show that angle, and it comes off
the TPS bits. Each symbol is equalised from its own scattered pilots, as DVB-T2's are. Then the receiver undoes the
symbol interleaver (even and odd symbols the other way round), the six bit interleavers and the demultiplexer, and
the punctured code goes through a Viterbi decoder that runs on from symbol to symbol. The sync bytes come every 204
bytes through the convolutional interleaver, which sends them with no delay, so they show where the packets are.
RS (204,188) corrects each packet, and the energy dispersal, which starts again after every inverted sync byte, comes
off. A look decodes about 4 million bits at most and stops when every service and the network have their names.
Hierarchical modulation and the 4K mode are not decoded past the TPS. This too has been checked on synthetic signals
only.

DVB-T2 sends its L1 signalling in the P2 symbols right after the P1. The P1 gives the FFT size, so the receiver tries
the guard intervals it allows, best cyclic prefix first, takes the fine frequency from the prefixes and the whole
carriers from the P1, and finds the window's last whole-carrier error by where the P2 pilots agree. The channel comes
from the pilots through its impulse response: the taps that stand out of the noise are kept, which takes most of the
noise out of the estimate, and what was taken out gives the noise level each cell's log-likelihood ratios need. The
frequency interleaver is undone, then L1-pre (BPSK, 16K LDPC at rate 1/4, shortened and punctured as clause 7.3.2 says)
and L1-post (BPSK to 64-QAM, rate 1/2) go through belief propagation and BCH's place in the codeword. Each counts only
when its CRC-32 holds. Normal and extended carrier modes are both tried. In a MISO frame two groups of transmitters
send each pair of cells as a modified Alamouti code, and the second group inverts the P2 pilots on odd multiples of
three. Those pilots give the difference of the two groups' channels and the others their sum, each smoothed on its
own every sixth carrier, and each pair of cells is solved from both channels. MISO has been checked on synthetic
signals only, with the second group weaker and later than the first; its PLPs are not decoded, because their
scattered pilots give the two channels only across symbols. FEF parts are not read past the P1. On two real
multiplexes, one with 64-QAM L1-post at about 9 dB SNR, both parts decode.

L1 says where each PLP's cells are, so `dvbt2_data.rs` takes them from the P2 and data symbols and the frame closing
symbol. Every data symbol is equalised from its own scattered pilots, as the P2 was. Then the receiver undoes what
clause 6 did, in reverse: the time interleaver, the cell interleaver, the constellation's rotation and Q delay (a
rotated cell is demapped in two dimensions, every point against both coordinates), the demultiplexer and the bit
interleaver, all as one bit order per code rate and constellation. Each 64K LDPC block goes through layered
normalised min-sum, which hands the few blocks it leaves almost right to belief propagation, and then through BCH.
The base-band frame is descrambled and its header checked by its CRC-8. Its user packets become transport stream
packets again: in normal mode the CRC-8 of each one stands where the next one's sync byte was, and a packet whose CRC
fails is marked as errored. `mpeg_ts.rs` reads the PAT, the PMTs, the SDT, the NIT, the EIT's present programme and
the TDT, a demultiplexer per PLP. A look decodes at most 96 blocks and stops when every service has its name or a
PLP's first four blocks all failed. The SDT comes every second or two, so a look may miss it; the app keeps what each
look read, so the names come with a later one. The demo's multiplexes are made the same way forwards, from made-up
transport streams. On a real multiplex with 64-QAM at 3/5, all 192 blocks of six frames decode with no errored
packet; a 256-QAM PLP at 3/4 with an L1 MER of 8 dB does not decode.

Watching a programme live takes the same chains in pieces, for DVB-T2, DVB-T, ATSC and DTMB. The radio is tuned to the
channel's centre at 8/7 of its width. For DVB-T2 `Cutter` (`dvbt2.rs`) finds each P1 in what it sends and cuts the
stream into T2-frames. A frame decodes on its own, its L1 and the blocks of its PLPs (`FrameDecoder`), so the radio
worker hands frames to several workers of their own (`tv-chain.ts`, `tv-frame.worker.ts`: the processor's cores less
two, from two to six) and puts what comes back in order. A frame that finds every worker two frames behind is dropped
and counts as lost. `Streams` joins the frames' packets, a demultiplexer per PLP. The other systems have no frames that
stand on their own, so `tv_live.rs` cuts their stream into stretches of 0.4 s (0.6 s for DTMB). A stretch goes on into
the next one by as much as the interleaver spreads a packet and the receiver needs to settle: 35 ms for DVB-T, 40 ms for
ATSC, 335 ms for DTMB. Each packet keeps the sample it began at, so `Joined` leaves out the ones that came twice. A
stretch with samples missing costs its own packets and no others.

Once the chosen programme's PMT has come, only its video PID and its first audio PID that can be played go on, unless
the programme is scrambled. Whether it is, its packets say once some have come, and the tables until then, because some
multiplexes announce a scrambling that they don't use. `tv.rs` cuts the video PES into access units with their
presentation times and reads the codec from the sequence header or parameter set. HEVC and H.264 are decoded by the
browser (WebCodecs, `tv-video.ts`) from the first key frame on. No browser decodes MPEG-2, which ATSC and older DVB-T
and DTMB stations send, or China's AVS and AVS+, so a worker of the page does (`tv-picture.worker.ts`, with `mpeg2.rs`
and `avs.rs`). Interlaced pictures, H.264's too, go through `yuv.rs` there: lines stay from both fields where nothing
moves and are filled in from one where something does, 25 or 30 pictures a second.

The sound sets the clock: it plays 0.7 s after it came in, because a T2-frame brings a tenth of a second or more at
once, and the clock is set again when sound comes too late for it. Real multiplexes send the picture 0.4 to 0.9 s ahead
of its sound, at 50 pictures a second, far more than a decoder can hold, so the units wait compressed and are decoded a
few pictures before their time. The first picture stands on the screen until its time comes. Browsers decode neither
AC-3 nor E-AC-3, so that sound is decoded in the radio worker (`eac3.rs`): `tv.rs` finds the sync frames in the audio
PES and gives each the time of the PES it starts in, or the time of the frame before it plus that frame's length, and
the page plays the PCM through Web Audio (`tv-audio.ts`), and the picture keeps to its clock. MPEG audio and AAC go to
the browser's decoder, which counts time by samples and ignores a gap, so after one the page starts a new decoder.

An RTL-SDR takes at most 2.56 MS/s, but its RTL2832U is a DVB-T receiver, and `radio/rtl2832-dvbt.ts` puts it to that
use: the chip demodulates a channel of 6, 7 or 8 MHz itself and sends the transport stream over USB instead of samples.
Its registers give the TPS (all but the cell ID) and the signal-to-noise ratio. `mpeg_ts.rs` `Packets` finds the packets
in a stream cut anywhere. Recognition reads 2.5 s of a channel for its programmes (`Identifier::identify_packets`), and
watching goes on from the packets as above (`TvWatch::of_packets`). The chip knows no other system, so a channel where
it finds nothing within 1.5 s is left alone for six hours, unless the user asks. It is used where no connected radio
records whole channels. While the chip demodulates there are no samples, so this is the one task with no live spectrum,
and the stick is opened anew after it. All of it has been tried on a made-up stick only.

Watching the other systems needs a radio that takes a whole channel, so only HackRF offers it, and it has not been tried
on one yet. It has been tried on recordings of a real ATSC station (MPEG-2 at 1080i and 480i, AC-3) and of two real DTMB multiplexes
(MPEG-2 and AVS+ at 576i, MPEG audio), and for DVB-T on synthetic signals that carry H.264, MPEG-2, MPEG audio, AAC and
AC-3.

The TV page lists the programmes of every multiplex heard as channels (`channels.ts`), a programme carried by two
transmitters once, from the stronger one. It shows the picture above them, and its keys, or the arrow and page keys on
the picture, go to the channel before or after, retuning when the next one is on another multiplex. Scrambled programmes
are listed without a key. A multiplex that names none of its programmes has them listed by number, and is looked at
again for the names. The demo puts lighter multiplexes on air (16-QAM at 1/2, ten blocks a frame; the second one with
four more in a second PLP) whose programmes play clips and E-AC-3 tones made by `scripts/tv_demo_clip.py`, and a DVB-T
one with interlaced H.264 and MPEG-2 and MPEG audio.

`mpeg2.rs` decodes MPEG-2 video (ISO/IEC 13818-2, Main profile, 4:2:0). What was lost stays as it was in the picture
before. On the recorded stations its pictures are 64 to 69 dB from ffmpeg's, one or two levels of brightness at most.
Streams of field pictures have not been met yet. `avs.rs` decodes AVS (GB/T 20090.2, Jizhun profile) and AVS+ (GY/T
257.1, Broadcasting profile), which codes everything arithmetically. It is a port of FFmpeg's decoder and, like it,
leaves out weighted prediction. AVS+ decodes from a recorded multiplex without an errored slice, and both codes are
checked sample by sample on streams that a small encoder in the tests makes; plain AVS has not been met on air.

`eac3.rs` decodes AC-3 and E-AC-3 (ETSI TS 102 366) to stereo. A sync frame counts only when both its CRCs hold; the
first covers the first 5/8 of the frame, so a frame is checked before anything in it is decoded. Then come the
exponents, the parametric bit allocation with its delta bit allocation, the mantissas with dither, coupling,
rematrixing, dynamic range and the IMDCT with block switching and the KBD window, and the channels come down to Lo/Ro.
Of E-AC-3 it reads the frame's exponent strategies, spectral extension and the adaptive hybrid transform with its
vector and gain-adaptive quantisation, as broadcasters use them. Without mixing metadata, E-AC-3's centre and surround
come down at -4.5 and -6 dB. Enhanced coupling drops the frame, transient pre-noise processing is skipped, and so are
dependent substreams (channels past 5.1) and other independent ones. The LFE stays out of the stereo. Checked against
ffmpeg's decoder on tones that ffmpeg encoded at 32 to 48 kHz, mono to 5.1, with and without coupling and
rematrixing: 60 to 85 dB apart, and at low bit rates as close as two dither seeds are to each other. On a real
broadcast's E-AC-3 with the hybrid transform, spectral extension and coupling, the levels match ffmpeg's.
`eac3 -- FILE.ec3 out.wav` decodes an elementary stream.

`video.rs` tells analogue video by its lines. Every standard sends 625 lines 25 times a second (15 625 Hz) or 525
lines 29.97 or 30 times (15 734 or 15 750 Hz), each with a sync pulse 4.7 µs wide, so the video holds a comb of
harmonics of the line rate. Broadcast TV is AM: a vision carrier stands far above the rest, and its envelope is the
video. Video in FM is the instantaneous frequency of the whole signal. In either, at least 12 of the first 20 harmonics
of a standard's line rate have to stand 10 dB above the floor between them. Folding the video at the line rate then
shows one pulse a line, 3.5 to 6.5 µs wide at half its height, with the blanking level on both sides of it; a tone at
the line rate, or a radar, has no such shape. The colour system comes from the colour subcarrier's line in the
spectrum: PAL at 4.43 MHz (or PAL's pair of lines half the line rate either side of it), NTSC at 3.58 MHz, PAL-M and
PAL-N near it. SECAM is not named, because its subcarriers sit on harmonics of the line rate, where the picture puts
lines too. The sound subcarrier at 4.5, 5.5, 6.0 or 6.5 MHz, with the number of lines and the polarity of the sync,
gives broadcast TV's system (B/G, I, D/K, L, M, N). The app tries it on a TV channel with no digital multiplex in it, and on any signal wider than 1.5 MHz
that nothing else has named. Analogue TV goes to the TV page, video in FM to Devices. Video in FM is real only on the
bands that FPV, wireless cameras and amateur TV use (70 cm, 0.9 to 1.4, 2.4, 3.3 and 5 to 6 GHz); elsewhere it is
taken for a mirror image. Such a signal is some 15 MHz wide, has no edges and moves with the picture, so a sweep finds
only pieces of it, too narrow for the lines to show. On those bands the 10 MHz about the strongest piece that nothing has
named are therefore looked at too, and the pieces within 7 MHz of a camera found there are that camera, one entry in the
lists. DVB-T2's P1 detector, which an analogue vision carrier used to pass, now also wants the
energy spread over its 384 carriers, and wants those to carry one of the patterns of S1 and of S2, as a signal that
only happens to repeat itself does not. Checked on synthetic PAL, NTSC and black and white video with drift and noise, a
DVB-T multiplex, noise and a tone, and on 49 real recordings of Wi-Fi, LTE, 5G, DVB-T2 and VHF, where it finds
nothing, and on recordings of two real transmitters, one in AM and one in FM.

In a video of FM a line may stand above the rest as a vision carrier does, when much of the picture is one brightness.
So the level decides as well: AM's goes up and down with the lines, and FM's stays where it is.

A game console or a home computer on a TV channel draws the same lines in every field, 262 or 312 of them with no half
line, and its line rate may be 0.3% off the standard's. The lines are counted between the field syncs, and such a
signal is said to come from a console and gets no broadcast system. The sweep breaks a TV channel into pieces (the
vision carrier, the colour, the sound). When one of them turns out to be analogue TV, the pieces around it whose names
nothing bore out get its name.

`picture.rs` turns that signal into pictures and sound, live. In AM a loop follows the vision carrier every 128 samples,
because a console's modulator wanders by kilohertz, and a filter with a slope through the carrier (Nyquist's) makes the
rest of the lower sideband and the upper one add up to a flat video. Where both sidebands are whole, as from a console,
the video is the envelope instead, so that a modulator whose phase moves with the brightness does no harm. In FM it is
the discriminator's output, and the de-emphasis of CCIR 405 comes on when the edges of the sync overshoot, because some
cameras send with the emphasis and some without.

The start of every line comes from a loop that weighs the area before and after both edges of the sync, and goes on by
itself through lines that noise has spoilt. A line counts when its sync is about as deep as the ones before. Three broad
half-lines in a row begin a field, and whether they come at the start of a line or in the middle of one tells which field
it is. A console's fields, all alike, are counted and then taken as they are. Each field gives one picture 640 pixels
across: the lines of the other field stay where nothing moved, and are drawn between their neighbours where something did.

The burst before each line gives the phase of the colour subcarrier. PAL turns one of its two parts over on every other
line, which the burst shows too, and two lines averaged take a phase error out as a loss of colour rather than a wrong
one. Without a steady burst the picture is black and white, and so is SECAM. While there is colour the brightness stops
below the subcarrier. The sound is the FM carrier above the picture, one channel, and silent where there is no clean
carrier. There is no AM sound (system L), no second sound channel and no NICAM.

A TV channel takes 10 MS/s, a camera 20 MS/s, which only HackRF streams. An RTL-SDR or an Airspy tunes with the vision
carrier near the lower edge of its 2.5 MS/s, where the brightness is, and gets a soft picture in black and white without
sound. The decoder has a worker of its own. When the computer falls behind, a long piece of the stream is left out at
once, because after each gap the lines have to be found again. The app shows a picture only when asked to, and keeps
nothing of it. Checked on synthetic PAL, NTSC and black and white video in AM and FM with noise, clock drift, a frequency
offset and gaps, and on recordings of a console in AM and of a wireless video sender in FM (PAL, with sound). Nobody has
tried it live on a radio, nor on a recording of NTSC or of a broadcaster's AM.

AM broadcasting exists only up to 26.1 MHz, so `am.rs` names an AM signal a broadcaster only below that, and only
when its carrier stays up for the whole capture: two-way radio keys off between overs, and CB, just above, is voice.
Speech on it is told as for voice. Music has no rhythm of syllables, so it counts when the audio (the envelope over
its mean) puts at least three times more power per hertz below 2 kHz than in 2.5 to 3.5 kHz, as speech and music do,
while the noise on a bare carrier spreads evenly; when no single line holds half of it, as a beacon's Morse tone
would; and when its loudness varies more than noise does. A transmission of two-way radio longer than the capture still
passes for a broadcaster. Checked on synthetic speech and music, a bare carrier and a beacon only.

DRM (ETSI ES 201 980) is OFDM in a broadcast channel of 4.5 to 20 kHz. `drm.rs` brings the signal to 48 kHz, where
every mode's symbol is a whole number of samples, and finds it by the three tones every mode sends 750, 2250 and 3000
Hz above the reference frequency. The flat spectrum around them shows how wide the channel is, and the rest is filtered
out, so that an AM station beside it does not drown the guard interval. The sweep often finds several stations of the
short waves as one signal, whose middle is no station's, so the three tones are looked for all over it. The guard interval's repetition gives the mode
and the symbols' timing, the time references in the first symbol of each frame give the frames, and the gain
references, whose phases the standard computes from small tables, give the channel. The pilots that are the same in
every spectrum occupancy are enough for the FAC: 65 QPSK cells a frame, rate 3/5, a CRC-8. Its channel parameters give
the occupancy, so the SDC, in the first symbols of every third frame, is read with all the pilots: 4-QAM or 16-QAM,
the latter decoded level by level, with a CRC-16. A lone FAC block counts only when an SDC block bears it out: 1 in
256 noises passes a CRC-8. The SDC's data entities give the labels (type 1) and how the audio is coded (type 9). A
station spreads what does not fit in one SDC block over several super frames of 1.2 s, and the app keeps what each
capture read. The audio itself (AAC or xHE-AAC in the MSC) is not decoded, and neither is mode E, DRM+ on VHF. DRM
has been checked on synthetic signals in every mode and occupancy, through an echo, a clock 100 ppm off, a frequency
error and noise down to about 2 dB over the whole 48 kHz, and beside an AM station 15 dB stronger, and on recordings of
three real stations, one of them only 12 dB over the noise.

CDR (GY/T 268.1 and 268.2, system H of ITU-R BS.1114) is OFDM in the FM band. A station sends it in two bands of 50 or
100 kHz, at both edges of its analogue neighbour's channel or in place of it. Every 160 ms comes a beacon, a known
sequence sent twice in a row. `cdr.rs` takes one spectrum of the capture and, for each FM station and each signal that
nothing named, cuts the bands beside it out of that, so that the analogue station does not drown them, and looks for
the repetition. The sequence then gives the mode, the bands in use, the timing and the frequency error. The system
information of every subframe (CRC-6) says how the rest is sent, the service description (CRC-8, CRC-32) names the
network and its programmes, and the data channel (LDPC of 9216 bits at rates 1/4, 1/3, 1/2 and 3/4, CRC-32) carries
headers that say how the audio is coded. Bands that the sweep found on their own get the name CDR, and the FM station
between them keeps its own and has the CDR on its card. The audio (DRA+) is not decoded, since browsers can't play it,
and the programmes' names, which the standard puts in the electronic guide, are not read. CDR has been checked on
synthetic signals in every mode, with the frame spread or not, a clock 40 ppm off, a frequency error and noise down to
7 dB, and beside a stronger FM station, and on a recording of one real station in mode 1.

HD Radio (NRSC-5, system C of ITU-R BS.1114) is OFDM in two sidebands 129 to 198 kHz off an FM station's carrier, some
20 dB under it. `hdradio.rs` finds the symbols by their cyclic prefix and the block by the reference carriers, whose
known bits also give the frequency error and the mode. In every block of 93 ms are 80 bits of station information
(CRC-12): the name, the slogan, the message and the types of the programmes, a piece at a time. The main channel is
spread over a frame of 1.5 s, so it takes a longer capture or listening: there every programme has a Reed-Solomon
header and packets with ID3 tags, the artist and title of what plays. Both are under a convolutional code. Any station
in a capture is looked at in one spectrum of its first fifth of a second first, since most have no HD Radio. The FM
station keeps its name and has the HD Radio on its card, and a sideband that the sweep found on its own is called HD
Radio. The sound (HDC) is not decoded, since nobody has published its decoder. Programmes in the extended partitions
(the third or fourth of some stations), the all-digital modes and HD Radio on AM are not read either. A station also
sends where its transmitter stands, and that is left out, because it would tell where the listener is. The
constants come from two free programs, nrsc5 and gr-nrsc5. HD Radio has been checked on synthetic signals with a clock
45 ppm off, a frequency error and noise down to 9 dB, beside an FM signal 20 dB stronger, and on nrsc5's recording of
one real station, read to its end without a wrong checksum. Nobody has tried it live.

Time signals set radio-controlled clocks. A station of long waves keys its carrier once a second, the length of each
drop is a digit, and a minute of them spells the date and the time. `timecode.rs` follows what the operators publish:
PTB for DCF77, NPL for MSF, NICT for JJY, NIST for WWVB, LNE-SYRTE for ALS162, GUM for e-CzasPL. Every channel in the
stream is brought down to 1 kS/s, the beat of the seconds is found by folding the carrier's power (for ALS162, the turns
of its phase) over the last ones, and each second is compared with the shapes its code has. A minute counts when it was
heard from its first second to its last, no second was near the border between two shapes, every parity holds, the
digits are digits and the weekday is that date's. At a noise where half of the minutes are lost, none of some 650 read
on synthetic signals was wrong, nor any of the 1169 read from ALS162 at several levels.

- DCF77 has three parity bits and MSF four. Both spell the time of the minute that follows.
- JJY has two parity bits, and in minutes 15 and 45 its call sign stands where the year is, so those are not read.
- WWVB's code has no parity. NIST also sends the time in the carrier's phase, with an error-correcting code, and a
  minute counts only when both were read and agree. Its time is UTC, for a country of several time zones.
- ALS162 keeps its power, as a broadcaster shared the carrier until 2016. The phase swings by a radian up, down and
  back in 0.1 s, once around each second for a 0 and twice for a 1, and second 59 has no swing. LNE-SYRTE refers to a
  paper of 1986 for the code (B. Dubouis, Bulletin BNM 63-64). From second 15 its bits are DCF77's, except that second
  19 is always 0, so no leap second is announced. On the air there is more than in the paper, and the decoder leaves it
  alone: seconds 3 to 5 are not 0, and from 0.15 to 0.85 s of each second the phase swings with other data.
- e-CzasPL shares its carrier with a broadcaster, whose programme is in the amplitude. The phase turns by a tenth of a
  circle, 50 bits a second, and a frame of two seconds, which can come every three, has the whole time with a
  Reed-Solomon code and a CRC-8.
- DCF49, DCF39 and HGA22 belong to EFR, which switches street lights, tariffs and solar plants for power companies. In
  between they send the time, about every ten seconds, for the clocks in those receivers. `efr.rs` reads these telegrams
  alone: bytes at 200 Bd in FSK with 340 Hz between the tones, each with its parity, in a frame with a sum. No operator's
  description is public, so this follows what K. Betke worked out in 2001 and an example in the German Wikipedia. On the
  recording the second a telegram names begins 0.1 s before its end. The telegrams to the receivers carry 16 bytes that
  look encrypted, and are left alone.
- BPC on 68.5 kHz in China is left out, as its operator has not published the code.

The monitor hears all of them in one stream around 187.75 kHz, where neither the radio's DC spike nor a mirror image
falls on a station. Recognition doesn't look for them: its captures are 1.5 s long, and the sweep begins at 1 MHz. Of the
radios, Airspy HF+ reaches them all, and HackRF Pro only those from 129.1 kHz up. DCF77, MSF, ALS162, e-CzasPL and the
three of EFR were checked on one recording, 97 s long, where all seven agree to the second, JJY and WWVB on synthetic
signals only. Nobody has tried it on a live radio yet. Long waves need a loop or a ferrite rod, away from chargers and screens.

## Cellular

| Signal | Source | Example |
|---|---|---|
| LTE carriers, cell IDs, FDD or TDD from PSS and SSS | `lte.rs` | `lte` |
| LTE MIB and SIB1: bandwidth, operator, TAC, cell, band, a TDD cell's frame | `lte_cell.rs`, `turbo.rs` | `lte_cell -- FILE.cs8 801 20e6 796` |
| LTE public warnings: earthquake and tsunami alerts (ETWS), and those of CMAS, WEA and EU-Alert with their text | `lte_warnings.rs`, `lte_cell.rs`, `cbs.rs` | `lte_cell`, on a recording of a second or more |
| 5G NR: cell ID and beam from the synchronisation block, then MIB and SIB1: operator, TAC, cell, band, width | `nr.rs`, `polar.rs`, `ldpc.rs` | `nr -- FILE.cs8 3650 20e6` |
| GSM broadcast carrier: BSIC, operator, LAC, cell, neighbours, and the messages of Cell Broadcast; GSM-R (the railways' network) the same way | `gsm.rs`, `cbs.rs` | `gsm -- FILE.cs8 952.35 2166666.6667 952.8` |
| NB-IoT: cell ID, where the carrier sits, then operator, TAC and cell | `nbiot.rs` | `nbiot -- FILE.cs8 820.6 4.56e6` |

LTE follows the path a phone takes: PSS and SSS, the PBCH, the PCFICH, the common PDCCH search space for SI-RNTI and the
PDSCH with a max-log-MAP turbo decoder. It handles 1, 2 and 4 antenna ports. When SIB1 does not fit in a capture, the
app records the carrier again, centred.

The band and the EARFCN are guessed from the frequency until SIB1 names the band. Its own field for that ends at 64,
which stands for every band above; which one, an extension says (freqBandIndicator-v9e0). Bands 87 and 88 at 420 to
427 MHz need it, as they lie over each other. Read from one real cell in band 87.

A TDD cell (bands 33-48) puts its SSS three symbols before the PSS instead of one, and `lte.rs` tries both. The cell
reader then skips the uplink subframes, finds the PHICH and the control region as the frame's configuration has them,
and reads DCI with TDD's extra fields. SIB1 says which of the seven configurations the cell uses. TDD has been checked on
synthetic cells only.

Every LTE cell found on a carrier is measured on its own reference signals, at the timing of its own PSS, in the central
six resource blocks of the subframes that can never be MBSFN ones (TS 36.214). Its power is the correlation of
neighbouring reference signals, which noise and the other cells do not add to; what they do add to each signal's own
power gives the SINR, and the power of the whole symbols gives the RSRQ. The receiver's gain is not known, so RSRP is
shown against the strongest cell, never in dBm. A cell too weak for its correlation to stand out of what the others
leave in it gets no values. The card also draws how the strongest cell's SINR changed over the checks (5G's SINR in
its synchronisation signals, NB-IoT's and GSM's SNR where there is no LTE). Checked on synthetic cells, with noise and
with a second cell from another site.

A cell with a warning on the air lists SIB10, 11 or 12 in SIB1's schedule, with how often they come. Then the app records
its carrier for longer, four of their rounds and at most 2 s, and `lte_warnings.rs` reads the messages in the windows
the schedule gives them, joining repeats of a transmission that one alone would not give. A long text comes in segments,
one a round, so the decoder keeps those it has for the next recording. A cell without warnings is looked at again every
quarter of an hour, one with them every two minutes. Read after TS 36.331, 36.321 and 23.041, and checked on synthetic
cells only, FDD and TDD, in noise and off a drifting clock: real warnings are rare, and a cell shows nothing between them.

5G hides its synchronisation block anywhere in the carrier, on a raster of its own, so `nr.rs` searches the raster over
the whole capture: PSS, SSS, then the PBCH with a polar decoder. The MIB says where CORESET 0 is, a DCI there says where
SIB1 is, and SIB1 goes through an LDPC decoder. The app covers a wide block (up to 100 MHz) with several captures and
records the cell once more, centred. Many carriers work only beside an LTE cell and broadcast no SIB1: of those you see
the cell ID and the band. The decoder covers the bands below 7 GHz. So far it has run on synthetic cells only, not on a
real one.

NB-IoT is LTE squeezed into 180 kHz, for meters, trackers and sensors. `nbiot.rs` finds it by its own synchronisation
signals (NPSS and NSSS), then reads the MIB, which takes 640 ms, and SIB1, which comes round in 2.56 s. Repetitions add
up, so a cell is read well below the noise of its channel. It has read a real carrier at the edge of an LTE one, with two
sectors of the same site on it. Carriers inside LTE and on a channel of their own have been checked on synthetic signals
only. The app looks for NB-IoT where the sweep found a narrow signal, so it does not see one inside a wide LTE carrier.
TDD carriers are not read.

GSM-R is GSM on channels 940-974 (918.2-925 MHz), which the standard sets aside for railways in every country, so the
channel alone tells the two apart once a cell has been read.

Cell Broadcast is how a network writes to every phone in a cell at once: public warnings, tests of them, and the
operator's own notices. When system information type 4 says that the cell has the channel for it on the same carrier,
`gsm.rs` reads its blocks and `cbs.rs` the pages in them, in the GSM alphabet or UCS-2 (LTE carries the same pages its
own way, above). A page takes the first four of
every eight multiframes, so a 2 s capture holds a whole one about half of the time, and the app joins the pages that
several captures caught. A channel that hops over other carriers is not read. SMS goes to one phone, is encrypted and is
never touched. Cell Broadcast has been checked against the specifications (TS 23.041, 23.038, 44.012 and 45.002) and on
synthetic cells only: the one recording of GSM here is too short.

Operator, area and cell together can be looked up in public databases and show where a recording was made. Please don't
put real ones in issues or tests.

## Wi-Fi and Bluetooth

| Signal | Source | Example |
|---|---|---|
| 802.11b beacons (DSSS, 1 and 2 Mb/s) | `wifi.rs` | `wifi -- FILE.cs8 2437` (20 MS/s) |
| 802.11a/g beacons (OFDM, 6-54 Mb/s) | `wifi_ofdm.rs` | the same |
| Bluetooth LE advertisements, and what sensors measure in them | `ble.rs`, `ble_sensors.rs` | `ble -- FILE.cs8 2404 8e6 2402` |
| Bluetooth Classic: connections and what kind they are | `btc.rs` | `btc -- FILE.cs8 2422` (20 MS/s) |
| Drones' Remote ID (ASTM F3411): serial number, type, position, height, speed, the operator's place and registration | `remote_id.rs` | the two above |

Bluetooth Classic hops over 79 channels, so a capture hears a share of a connection's packets. `btc.rs` reads their
access code and header and never the payload: which part of the address the device in charge shows, on how many
channels it was heard, and from the types and lengths of its packets whether it is a call, long packets (music or a
file), other data or nothing at the moment. The address byte that the headers only imply (UAP) is given when a single
clock fits them all. It has read connections in recordings of the real band, though not calls. The example numbers the
connections instead of printing addresses.

Many thermometers and other sensors put what they measure into their advertisements. `ble_sensors.rs` reads BTHome,
Xiaomi's MiBeacon, the ATC and pvvx firmwares and Ruuvi's tags; of an encrypted one it says only that it is encrypted.
Whether a door is open or somebody moves, and how much power something uses, show under the same rule as meters'
readings. BTHome and Ruuvi have been checked on the examples in their documentation, the rest on synthetic packets.

Drones put Remote ID in Wi-Fi beacons and in Bluetooth advertisements, and the app shows them with the aircraft. It
reads who flies them as well: where the operator stands or took off, the registration and the description of the
flight. A European registration ends with three characters that are the operator's secret and should not be sent; if
they are, the decoder drops them. It does not read the authentication messages, and it does not hear Remote ID sent as
Wi-Fi NAN or Bluetooth long range.

## Aviation

| Signal | Source | Example |
|---|---|---|
| ADS-B and Mode S on 1090 MHz: callsign, altitude, speed, position, emitter category, how good the position is (NACp) and the ADS-B version, the autopilot's selected altitude, heading and pressure setting, a declared emergency; from replies to radars the squawk, altitude, magnetic heading, air speeds, Mach number and bank; the codes of Mode A/C replies | `adsb.rs` | `adsb` |
| VDL Mode 2 on 136 MHz with ACARS messages | `vdl2.rs` | `vdl2 -- FILE.cs8 134 8e6` |
| ACARS on VHF, around 131.5 MHz | `acars.rs` | `acars -- FILE.cs8 131.5 2e6` |
| HFDL on short waves, 2.8-22 MHz: ground stations, aircraft over oceans with their positions, ACARS messages | `hfdl.rs` | `hfdl -- FILE.cs8 13.31 384e3` |
| VOR and ILS localizers: Morse identifier, radial, side of the course | `vor.rs` | `vor` |
| Radiosondes on 400-406 MHz: Vaisala RS41, Graw DFM, Meteomodem M10 and M20 | `sonde.rs` with `rs41.rs`, `dfm.rs`, `m10.rs` | `sonde -- FILE.cs8 403 2e6 402.7` |
| ADS-L on 868.2, 868.4 and 869.525 MHz: gliders, light aircraft, drones | `adsl.rs` | `adsl -- FILE.cs8 868.9 2.4e6` |
| FANET on 868.2 MHz (920.8, 923.2 or 866.2 elsewhere): paragliders, hang gliders and weather stations | `lora.rs`, `lora_mac.rs` | `lora -- FILE.cs8 868.9 2.4e6` |
| AM voice: finds active carriers and tells speech from ATIS, empty carriers, single packets and FM | `am.rs` | `am -- --scan FILE.cs8 122 4.56e6` searches every busy channel |
| The whole airband at once (118–137 MHz in one stream of 20 MS/s): plays the channel somebody speaks on, and lists the channels heard | `airband.rs` | `airband -- FILE.cs8 127.5 20e6 [out.wav]` |
| UAT on 978 MHz (North America): aircraft, and the weather reports in the ground stations' uplinks | `uat.rs` with `rs.rs` | `uat -- FILE.cs8 978 4.56e6` |
| Meteor-M LRPT on 137.1 and 137.9 MHz: frames and instrument channels; the scanner's pictures while following a pass | `meteor.rs` with `psk.rs`, `rs.rs`, `msumr.rs` | `satellites -- FILE.cs8 137.5 2.28e6 137.9` |
| Orbcomm on 137-138 MHz: the satellite's number and its packets | `orbcomm.rs` with `psk.rs` | `satellites -- FILE.cs8 137.5 2.28e6 137.25` |
| DME and TACAN on 962-1213 MHz: channel, X or Y, the VOR or ILS it is paired with, beacon replies or aircraft asking | `dme.rs` | `dme -- FILE.cs8 1044.75 4.56e6 1045` |
| Iridium's ring alerts on 1626.27 MHz: satellite, beams, height, how many pages | `iridium.rs` | `iridium -- FILE.cs8 1626 2.28e6 1626.27` |
| Navigation satellites: GPS, Galileo, BeiDou, QZSS and SBAS on 1575.42 MHz, BeiDou also on 1561.098, GLONASS on 1598-1605.4: which are in view, each with its C/N0 and Doppler, never a position | `gnss.rs` | `gnss -- FILE.cs8 1575.92 4.56e6` |
| GNSS jammers: a carrier sweeping across a satellite navigation band, its span and rhythm | `chirp.rs` | `features` |
| Pulse radars on 1030 MHz and in L, S and C band: pulses a second, stagger, width, the antenna's turn, the kind judged from these | `radar.rs` | `radar -- FILE.cs8 2.4e6 2800` |
| Meteors, by the echoes of the radar GRAVES on 143.050 MHz (Europe): when, how long, how strong | `trails.rs` | `trails -- FILE.cs8 143 240e3 143.05` |

The whole airband goes through one transform of 16384 bins, from which each open channel is cut out, so ten of them cost
hardly more than one. A channel opens on its carrier: a line that holds most of the power around it, which VDL2 has not.
The sound is a quarter of a second late, to leave out what is no voice (ACARS, a carrier with nothing on it) and the noise
after the end. One channel plays until it falls silent for two seconds, and then the strongest one that is on. What never
stops (ATIS, VOLMET) and what was on before the start is listed but not played. Checked on synthetic voices only.

VDL2 covers all four European channels at once: coherent D8PSK, Reed-Solomon with erasures, AVLC frames and the ACARS
CRC. ACARS on VHF is the older link with the same messages: AM with 2400 bit/s MSK. The monitor listens to every channel
within 1 MHz of 131.5 MHz, and only messages with a good CRC count. It has been checked on synthetic messages only.

HFDL is the data link of aircraft that no station on VHF hears. Some fifteen ground stations cover the world, each on a
few frequencies between 2.8 and 22 MHz that change with the time of day. A burst is a carrier 1440 Hz above its channel,
then 1800 symbols a second in two, four or eight phases with a convolutional code. Short waves arrive by several paths
milliseconds apart, so the symbols go through an equaliser fitted to the burst's opening and refitted at every probe.
All the channels in the stream are listened to at once. An aircraft says its ICAO address when it logs on and gets a
number from the station, and later bursts carry the number alone: the two are put together when both were heard.

The monitor tunes to one part of the aircraft's bands after another, the one around 9 MHz first. Every station repeats
itself every 32 s on each of its frequencies, so it moves on after 40 s without a word and stays where it hears somebody.
A burst lasts over two seconds, longer than most captures of recognition, so the monitor is what finds HFDL. It was
checked on synthetic signals and on public recordings: three of them, two made for DRM, held bursts from Auckland, Muan
and Hat Yai. Nobody has tried it live yet. Short waves need a long wire or a loop, the whip of a VHF radio hears little.

A sonde's channel goes to all three decoders at once, because only the frames say who made it. What comes out is the same
for each: number, position, height, climb, drift and a rough landing spot, and the temperature and humidity of the air
around it (a DFM's humidity is not read). An RS41 sends its sensors' calibration in 51 pieces, so its first frames give
neither. A DFM spells its serial number over half a
minute, so until then the app says only that a DFM is there. All four have been checked on synthetic frames only.

ADS-L is how light aircraft in Europe tell everybody around where they are (EASA's ADS-L 4 SRD-860, Issue 2).
`adsl.rs` reads its three ways of sending, all of them FSK, and counts only packets whose check held. An aircraft in
privacy mode is counted without its address and place. FLARM shares the channels, but it is proprietary, so nothing in
its frames is read. FANET does the same for paragliders over LoRa, and its weather stations tell the wind at launch
sites. Pilots on the ground say how they are and where, and write to everybody around; of a message to one receiver
the app says only that it was sent. The device monitor hears both systems. They have been checked on synthetic packets
only: none of the recordings here has a real one.

Radars ask Mode S transponders for more than ADS-B tells everybody, and the answers can be heard too. `adsb.rs` reads
the altitude (DF0, 4, 16 and 20), the squawk (DF5 and 21) and four of the registers that DF20 and 21 carry: the
callsign (2,0), what the autopilot is set to (4,0), track, bank and speeds (5,0), and heading, air speeds and Mach
number (6,0). Two things in an answer have to be guessed. The address is mixed with the checksum, so only aircraft
that were heard with a good checksum before count. And nothing says which register came, so a register counts only
when exactly one layout fits, its values are possible for an aircraft and they agree with the altitude and speed known
already. A squawk has to come twice. An aircraft in an emergency (squawk 7500, 7600 or 7700, or one declared by ADS-B)
goes to the journal and can raise a notification; while the app follows aircraft, only after ten seconds, because a
pilot dialling a code passes through others. "Medical" alone raises none, as ambulance flights always send it. The layouts were checked on published sample frames and on synthetic
signals. The two recordings of 1090 MHz here have no aircraft close enough, and give no false one.

Transponders without Mode S still answer secondary radar in modes A and C: two framing pulses 20.3 µs apart and up
to twelve code pulses between them, a squawk set by the pilot or, in reply to mode C, the altitude in Gillham's Gray
code. A reply does not say which question it answers, so both meanings are shown, the altitude only up to 60,000 ft,
where aircraft fly. `adsb.rs` looks for them in the same capture as Mode S frames: the framing pulses must stand well
over the noise (six times the median of the capture, and five times that of the 20 µs around the reply), the slots must
be clearly on or off, and a code must come back three times. Codes 7500, 7600 and 7700 are a hijacking, a radio failure
and an emergency. A reply has no checksum, so it counts only on 1090 MHz, the one frequency transponders reply on
everywhere; a Mode S frame with a good checksum counts anywhere. The replies have been checked on synthetic signals
among Mode S frames; on the two recordings of 1090 MHz here, which have no transponder close enough, the rule of six
times the noise keeps out the false codes that noise peaks made before. The rule of five came from a recording at
208 MHz, where something else sends 0.36 ms bursts: over the silence between them every peak was strong enough.

With the location on, the aircraft card and the aviation page draw how far the antenna hears: the farthest place an
aircraft was heard at, in each 10° sector of the compass, from the aircraft kept for the visit (`reach.ts`). A position
more than 600 km away is taken for a bad decode, not reach.

VOR and ILS need a 20 s capture of a narrow band, which the radio worker decimates from 2 MS/s to 125 kS/s on the
fly.

UAT is the second way American aircraft below 18,000 ft report themselves: binary CPFSK at 1.04 Mbit/s on 978 MHz.
`uat.rs` reads the short and long frames from aircraft, with Reed-Solomon (30,18) and (48,34), and the ground stations'
uplinks, six interleaved blocks of (92,72). Aircraft go on the card like ADS-B's: address, callsign, position, height,
speed. Of an uplink it reads the text reports (FIS-B product 413: METAR, TAF, winds aloft and the like) and keeps the
latest of each kind for each place, in the code that pilots read. Radar pictures and the traffic list are not read.
What frames say has been checked on the real ones that dump978 publishes, 704 uplinks with 224 reports and 439 frames
from aircraft; the way from the radio to a frame on synthetic signals only.
`rs.rs` is the Reed-Solomon code that UAT, ADS-L and Meteor share.

The satellites of 137-138 MHz are heard only while they pass, for ten minutes or so, a few kHz off their channel. Meteor-M
sends LRPT: QPSK at 72,000 symbols/s, a convolutional code of rate 1/2, the CCSDS scrambler and four interleaved
Reed-Solomon (255,223) words in each frame. `meteor.rs` finds the carrier from the fourth power, tries the four ways
the bits can pair up, and counts frames whose four words held, and the instruments' channels (APIDs) in them. Its 80k
mode is not read.

Followed through a pass (the card's "Receive pictures"), Meteor gives the pictures of its scanner, MSU-MR. The
listener brings the stream down to 288 kS/s as it comes and demodulates 1.5 s at a time, each block taking the last
0.4 s of the one before again, so that no frame falls between two. A frame decoded twice is told apart by its counter.
The packets run on from frame to frame (CCSDS's M_PDU): after a lost frame they start again where the next frame says
its first packet begins. A packet of channel 1 to 6 (APIDs 64 to 69) carries 14 blocks of 8×8 pixels of a strip 8
lines high and 1568 pixels across, coded like baseline JPEG without its markers: the standard luminance Huffman tables,
the standard quantisation table scaled by the packet's quality factor, DC from zero at each packet. One loop of the
packet counter is a strip in every channel sent and a telemetry packet (14 × 3 + 1 = 43), so the counter places each
strip, and a strip that did not come stays black. `msumr.rs` decodes the blocks as libjpeg decodes the same scan, to a
level, which a test checks against libjpeg's own output. The card shows channels 2, 2 and 1 as red, green and blue
(land green, sea dark, clouds white), or one channel in grey, at a quarter of its size; the latest pass's picture stays
on the signal's card as a JPEG, and those of all passes are on the Aviation page. Checked on synthetic passes only, like
the rest of `meteor.rs`.

When the passes come is worked out in the app, not in Rust. `orbits.ts` is SGP4 for orbits shorter than 225 minutes,
from Spacetrack Report No. 3 with the later corrections, and finds when a satellite rises and sets over a place. Against
python-sgp4 it stayed within a millimetre on 162 satellites, and against Skyfield within 0.4 s and 0.005° on 207
risings, tops and settings. `passes.ts` holds the satellites worth waiting for: Meteor-M N2-3 and N2-4 with their
pictures, the space station's APRS on 145.825 MHz, and SO-50 and AO-91, through which radio amateurs talk in FM. Their
elements come from CelesTrak after the user has asked for the passes, five small files, and again when they are a day
old. After an answer that is no file it asks nothing more for a quarter of an hour, as CelesTrak wants. The request
names the satellites, and the listener's place (the browser's location, or coordinates or a locator typed in) stays in
the browser.

A satellite chosen from the list is received until it sets. FM voice is retuned for the Doppler shift in steps of 500 Hz
(up to 10 kHz at 437 MHz); LRPT and APRS find their own carrier. A Meteor from which no frame has come in a minute while
it is over 10° high is looked for on its other channel. With "Receive Meteor's pictures by itself" on, the app does this
at every pass that gets 15° high, on a radio that is free or only scans, as long as the page is open. The passes and the
reception have been tried on the demo only.

Orbcomm sends SDPSK at 4800 symbols/s. `orbcomm.rs` finds its
synchronisation packet, with the satellite's number, and counts the packets behind it whose Fletcher check holds. Both
have been checked on synthetic passes only, with noise, Doppler drift and clock error: none of the recordings here
caught a pass.

A DME beacon answers aircraft that ask how far away it is, and fills the gaps with pairs of its own, a few thousand
pairs of 3.5 µs pulses a second: 12 µs apart on X channels, 30 µs on Y, 36 µs when an aircraft asks on Y. `dme.rs`
takes the pulses more than 12 dB over the noise, pairs them by spacing and height, and needs most of them in pairs at
one spacing. The frequency and the spacing give the channel, and ICAO pairs each channel with a VOR or ILS frequency,
so when that VOR was heard too its name goes beside the DME. A TACAN's replies also swell and fade at 15 and 135 Hz as
its antenna turns, which a capture of half a second or more shows.

Iridium's satellites call phones with ring alerts on 1626.27 MHz: bursts of QPSK at 25,000 symbols/s behind a unique
word, in BCH (31,21) blocks that correct two bits. `iridium.rs` finds the bursts in a spectrogram, takes out a Doppler
shift of up to ±37 kHz from the fourth power, and counts alerts whose header blocks hold. What comes out is the
satellite's number, the beams it was heard in, its height, and how many pages it sent. The pages carry the identity of
the phone called, which is only counted, and the header the position of the beam, which would say where the listener
is and is not shown. Both have been checked on synthetic signals only, with noise, a frequency offset and clock
drift: no recording here has either.

Navigation satellites send on 1575.42 MHz about 20 dB under the noise, so the sweep never sees them. A radio whose scan
covers L1 looks there every five minutes: 60 ms at its narrow rate, tuned half a megahertz off L1 where the rate allows,
so that HackRF's DC stays out of the codes. `gnss.rs` keeps 2 MHz around L1 and looks for each satellite's own code at
every code phase and carrier offset. Three systems share the frequency:

- GPS, L1 C/A (IS-GPS-200): a Gold code of 1023 chips, a millisecond. Offsets go over ±13 kHz in 100 Hz steps: the
  satellite's Doppler, and the radio's clock off by up to 5 ppm. One FFT of five milliseconds sums them coherently
  (every fifth bin is the sum of the five), and eight such sums add up in power.
- Galileo, E1 (OS SIS ICD 2.3): two codes of 4092 chips, 4 ms, one with the data and one a pilot. They follow no formula,
  so `galileo_e1.bin` holds them.
- BeiDou, B1C (BDS-SIS-ICD-B1C-1.0): the pilot's code of 10230 chips, 10 ms, cut from a Weil code. Only the satellites of
  the third generation send it, numbers 19 to 46.

GPS goes first. Its satellites leave the radio's clock only a few kHz to be off by, which saves the longer codes of the
other two half the offsets; with not one GPS satellite heard, the others are not looked for. A look then takes some
seconds of the analysis worker, and one of GPS alone about a second.

Galileo's and BeiDou's codes ride on a square wave (BOC(1,1)), which puts their power in two lobes beside the carrier and
narrows the correlation peak to a third of a chip. The first look takes each lobe as a signal of its own, with a peak a
chip wide, and adds the two in amplitude. It goes over all offsets with a part of the capture, and only an eighth of them
get the rest. The best are weighed again over stretches that start with the code, so that no data bit turns it over
inside. A satellite counts when its peak stands far enough over the mean of all phases (six times for GPS), and its C/N0
comes from the peak over the floor, less the code's own sidelobes and with what the 2 MHz cut off put back. A strong GPS
satellite leaks into other codes about 24 dB down at whole kilohertz from it, so a detection 17 dB or more under another
and a whole number of kHz from it is left out.

On synthetic satellites with noise, a 4 ppm offset and data bits the C/N0 comes within about a dB. GPS is found nine
times out of ten from 33 dB-Hz, Galileo from 38 and BeiDou from 37; in 150 captures of noise nothing passed for a
satellite more than once. No recording here has any of the three. What comes out is the satellites and how well each is
heard: the code phases and the Doppler would give the listener's position over a longer look, and that is not worked
out. An active antenna needs the radio's antenna power.

Once GPS is heard, their relatives are looked for too. Japan's QZSS and the geostationary satellites that carry
corrections (SBAS: EGNOS, WAAS and others) are on L1 with codes of the same family, made by a lag of G2 instead of two
taps; the GPS satellites found narrow down the radio's clock, so the search for them is shorter. SBAS sends 500 symbols
a second, and BeiDou's B1I (1561.098 MHz, 2046 chips, of which the middle 2 MHz are used) turns its sign by a second
code every millisecond, so five milliseconds would cancel out: for both, forty single ones add up in power, and a peak
counts from 2.4 times the mean, which finds SBAS nine times out of ten from 34 dB-Hz and BeiDou from 36. Over single
milliseconds a strong GPS satellite leaks into SBAS's codes at any offset, so whatever is 17 dB under another there is
left out. GLONASS gives every satellite the same 511 chips and a channel of its own, 562.5 kHz apart: a radio that
captures wide takes all fourteen at once, a stick three at a time. A satellite is known by its channel there; its number
would need two seconds of data. The tables of codes come from the interface specifications by way of PocketSDR; the
tests check that they are Gold codes and that the lags give GPS's own codes. Synthetic signals only, up to now.

A GNSS jammer sweeps a carrier over the satellites' band many thousand times a second, a sawtooth: tens of MHz in a
few microseconds, then back. `chirp.rs` follows the carrier's frequency from one sample to the next where it stands
over the noise, finds the drops of more than half the band it covers, and asks that they come at a steady rhythm
(three in four within 15% of the middle gap) and that the frequency between them falls on a line. The slope, the
rhythm and the span between them are the sweep. LoRa's chirps also sweep and fall back, but its symbols start
anywhere in the sweep, so its drops keep no rhythm. A sweep that crosses a satellite navigation signal (L1, E1, B1,
G1, L2, L5, E5, E6, B3) is a jammer: those bands are the satellites' alone everywhere. Elsewhere it is a frequency
sweep and no more. Both have been checked on synthetic signals only.

A pulse radar sends a short pulse a few hundred to a few thousand times a second, and its antenna turns, so its beam
comes by once a turn for a few milliseconds and the sidelobes are all that is heard in between. A sweep catches a beam
now and then, and a capture of the usual length (80 ms) almost never does, so a radar gets a capture of its own: 10 s
at 2.4 MS/s, tuned to it, of which the radio worker keeps only the pulses (`Detector`: when, how wide, how far over
the noise) and hands over a few hundred kB instead of 48 MB. `radar.rs` then groups pulses that belong to one
transmission, finds the beam's passes as the moments within 8 dB of the strongest, and the turn from the time between
their middles. The intervals between strong pulses give the PRF and, when a radar switches between a few intervals,
the stagger; intervals that wander are jitter, and pulses at random are no radar at all. Nothing in the pulses names
the radar, so the kind is a judgement from these features, and the frequency only rules out kinds that work nowhere
in the world on it: an approach radar turns every 4 to 13 s in L or S band, a ship's or a harbour's every 1 to 3.4 s
with short pulses between 2.9 and 3.1 GHz, a weather radar slower than every 10 s (or once in a capture) in S or C
band. On 1030 MHz the interrogations of secondary radar have their own pattern, pulses 8 µs apart for mode A, 21 µs
for mode C, a long one for mode S. A radar whose features fit none of these is a pulse radar and no more. It has been
checked on synthetic radars only, with noise, a frequency offset, clock drift and sidelobes: no recording here has a
real one.

A meteor leaves a trail of ionised air some 100 km up, and for a moment, or for some seconds, VHF comes back from it. In
Europe the French space surveillance radar GRAVES sends a steady carrier on 143.050 MHz around the clock, so far from most
listeners that they hear it only that way. `trails.rs` counts those echoes. It isn't a decoder: nothing in an echo says
that it is one, so the monitor on the Aviation page has to be started, and recognition never names a signal by it. The
frequency depends on where the listener is, so it stands in `region.ts`; outside of Europe there is none.

It looks at spectra of 64 ms, four times as often, 3.5 kHz to either side for the sake of the radio's clock. An echo begins
with a line 13 dB over the noise and ends when nothing is left near it for a second. The meteor itself comes first,
shifted by kilohertz, and goes to the trail it leaves. What doesn't count: lines that were there from the beginning, lines
that last over 30 s or come back to where such a one was (aeroplanes, the radio's own), lines that drift (satellites),
clicks, speech and data, and what comes at even times. Of a transmission so weak that the noise covers all but its carrier
it makes an echo. On synthetic echoes that die away in 80 ms, 49 of 50 were found at 28 dBHz and
all at 30; of those that take 30 ms, 25 at 30 dBHz and 47 at 33. Twenty minutes of noise gave none. Nobody has tried it on
the air yet. The app counts how long it listened in each hour, so the chart shows echoes an hour also for hours that were
only partly listened to.

## Voice networks and amateur radio

| Signal | Source | Example |
|---|---|---|
| TETRA base stations: network, colour code, location area, carrier | `tetra.rs` | `tetra` |
| DECT base stations: RFPI and manufacturer | `dect.rs` | `dect` |
| DMR signalling: colour code, talkgroups, radio IDs, no audio | `dmr.rs` | `dmr -- --scan FILE.cs8 435 10e6` searches every busy channel |
| D-STAR, System Fusion (YSF), M17, P25 Phase 1, NXDN and dPMR: who talks to whom, radio amateurs' texts and positions, no audio | `voice.rs` with `dstar.rs`, `ysf.rs`, `m17.rs`, `p25.rs`, `nxdn.rs`, `dpmr.rs` | `voice -- --scan FILE.cs8 435 10e6` searches every busy channel |
| APRS: positions (plain, compressed, Mic-E), objects, messages, weather | `aprs.rs` | `aprs -- FILE.cs8 144.5 2e6` |
| AIS: ships, shore stations and buoys on 161.975 and 162.025 MHz | `ais.rs` | `ais -- FILE.cs8 161.7 2e6` |
| Pagers, POCSAG (512, 1200, 2400 bit/s) and FLEX (1600 and 3200 symbols/s, two or four levels): how busy, never whom or what | `pager.rs` with `pocsag.rs`, `flex.rs` | `pager -- --scan FILE.cs8 169 10e6` searches every busy channel |
| End-of-train devices on 457.9375 MHz (North America): unit number, brake pressure, moving or not, marker light, battery | `eot.rs` | `eot -- FILE.cs8 458 2.28e6` |
| Analogue FM voice: speech, and the CTCSS tone or DCS code under it | `nfm.rs` | `nfm -- --scan FILE.cs8 446 10e6` searches every busy channel |
| Control channels of analogue trunked networks (MPT 1327): the system's number, the channels calls are sent to | `mpt1327.rs` | `mpt1327 -- FILE.cs8 164 2.28e6 164.2` |
| Digital selective calling on VHF channel 70 (156.525 MHz): who calls whom, how urgent, which channel to talk on, where a ship in distress is | `dsc.rs` | `dsc -- FILE.cs8 156.5 2.28e6` |
| Distress beacons on 406.0–406.1 MHz (COSPAS-SARSAT, first generation): of a ship, an aircraft or a person, whose, from which country, a test or an alarm, what happened, where | `sarsat.rs` | `sarsat -- FILE.cs8 406.05 125e3` |
| The signal of distress beacons that rescuers home in on, 121.5 and 243 MHz: that there is one | `homing.rs` | |
| WWV and WWVH, the time stations of the USA on short waves: date and time, which of the two, UT1, summer time | `wwv.rs` | `wwv -- FILE.cs8 2.4 300e3` |
| Radioteletype (RTTY): the text of weather services and radio amateurs | `rtty.rs` | `rtty -- FILE.cs8 2.4 298.5e3 usb` |
| ATIS: which ship spoke, from the signature that radios on Europe's inland waterways put after each transmission | `atis.rs` | `atis -- FILE.cs8 2.4 300e3` |
| SAME: the header of a warning on North America's weather radio and broadcast stations | `same.rs` | `same -- FILE.cs8 2.4 300e3 [wfm]` |
| NAVTEX on 490, 518 and 4209.5 kHz, and safety information in the same form on eight channels from 4210 kHz to 26.1 MHz: the messages of coast stations to all ships | `navtex.rs` | `navtex -- FILE.cs8 0.504 96e3` |
| SafetyNET over Inmarsat-C on 1537.1, 1537.7 and 1541.45 MHz: what satellites broadcast to ships on the open sea | `inmarsat.rs` | `inmarsat -- FILE.cs8 1541.3 2e6` |
| Weather charts that coast stations send to ships on short waves (radiofax), 2-22.6 MHz: the pictures, line by line | `fax.rs` | `fax -- FILE.cs8 7.88 48e3 7880` |
| Radio amateurs' FT8, 1.8-1296 MHz: call signs, locators and the messages of a contact | `ft8.rs` with `ft8_fec.rs`, `ft8_message.rs`, `narrow.rs`, `osd.rs` | `hams -- FILE.cs8 14.085 48e3` |
| Radio amateurs' WSPR beacons, 136 kHz-1296 MHz: call sign, locator, power | `wspr.rs` with `wspr_message.rs`, `narrow.rs`, `osd.rs` | `hams -- FILE.cs8 14.085 48e3` |
| SSTV, pictures sent as sound in single sideband and FM, the space station's among them: 26 modes | `sstv.rs` | `sstv -- FILE.cs8 145.7 2e6` writes the pictures; add MHz for another FM channel |
| Packet radio at 9600 bit/s (G3RUH), satellites' telemetry among it: who sends to whom, through which digipeaters, and what beacons say | `g3ruh.rs` with `aprs.rs` | `packet -- FILE.cs8 435 2.28e6 435.85` |
| Vehicles and roadside units on 5.9 GHz, ITS-G5 and DSRC (802.11p): station types, messages, warnings, where they are and how fast they go | `v2x.rs` with `wifi_ofdm.rs` | `v2x -- FILE.cs8 5900 10e6 5900` |

Digital voice has one monitor in the app, which looks for DMR and all of these at the same time: a card cannot tell
beforehand which of them a narrow channel carries. A mode counts only when its own check held (the CRC of D-STAR's
header or M17's link setup, YSF's FICH, P25's network identifier, for NXDN and dPMR a CRC or several short ones that
agree, for DMR a checksum or bursts that keep its 30 ms rhythm), never by a sync pattern alone. DMR's bursts turn up by
chance in M17 and YSF, so without a call or a colour code DMR gives way to another mode. Of D-STAR, YSF and M17, which
only radio amateurs use, the app shows call signs and repeaters, and what goes along with the voice: D-STAR's 20-letter
message and its position, YSF's position, M17's texts and position. A text to one station is left out. Of P25, NXDN and
dPMR it shows the open signalling: the code that keeps users of a channel apart (NAC, RAN or colour code), talkgroup,
radio ID and, except for dPMR, whether the call is encrypted. Of NXDN the control channels of trunked networks are not read. All but DMR have been
checked on synthetic signals only.

AIS is GMSK at 9600 bit/s in packets of 27 ms. `ais.rs` finds the start of a packet in the FM discriminator, then reads
the bits coherently, which takes about 2 dB less signal, and keeps only messages with a good CRC. The app listens to both
channels at once and keeps a list of ships: name, kind, flag, size, destination, position, course and speed. The flag
comes from the country digits of the MMSI. It has been checked on synthetic messages and on a published sentence, not on
a real recording. The numbers of rescue beacons begin with 970 (a life raft's AIS-SART), 972 (a person overboard) and
974 (a ship's EPIRB). One that is on for real sends the navigational status 14, which the app treats as a call for help,
and one being tested sends 15.

Pagers still call hospital staff, firefighters and technicians. POCSAG sends batches of sixteen 32-bit words behind a
sync word, FLEX frames of 1.875 s on a 4-minute cycle, and in both each word carries a BCH (31,21) code that corrects
two bits. `pager.rs` demodulates the channel as FM and tries both. A word counts only when its code holds, and a
steady tone, which passes the code too, does not. What comes out is the protocol, its speed, and how many pages went to
how many receivers, as numbers, text or beeps. Addresses are used only to count the receivers, and messages are not
read. A FLEX frame is longer than the app's 1.5 s capture, so the blocks that came whole are read. Which bit order
FLEX puts its code in could not be checked against a real network, so both are tried.

The box on the last car of a North American freight train tells the locomotive its brake pressure and whether the
train is moving, in 1200 bit/s FSK packets with a BCH check. `eot.rs` keeps the latest state of each device. A device
speaks once a minute or when the pressure changes, so a capture rarely catches one. Both have been checked on synthetic
signals only: the recordings scanned here had no pager or train.

Most walkie-talkies, repeaters and business radios are still analogue FM, and many open their squelch only for a
sub-audible tone (CTCSS, one of 50 from 67 to 254.1 Hz) or a code (DCS, a 23-bit Golay word sent over and over at
134.4 bit/s). `nfm.rs` demodulates the channel and looks first for a DCS word whose code holds, in any of its
rotations, then for a tone within 1.2 Hz of a standard one, and tells speech by its rhythm. Only channels that no
digital mode, pager or train claimed are tried. A narrow channel filter turns FM's deviation into a ripple of the
envelope, which once passed for AM speech, so `am.rs` now also needs more than half the power in the carrier's own
line, as AM always has and FM with speech or a tone has not. When a noise goes on behind the voice, the pauses are not
quiet but only much quieter than the speech, and that counts too. Analogue FM has been checked on synthetic signals, and
on a recording of one real channel, where 6 of the 16 looks at it, 1.5 s each, had enough speech in them to tell.

In an analogue trunked network (MPT 1327) radios wait on a control channel, and the network sends each call to a free
one, where people talk in FM. The control channel never stops: 1200 bit/s, one cycle of 1200 Hz for a 1 and one and a
half of 1800 Hz for a 0, over FM, in slots of 128 bits. Each slot has two codewords of 48 bits with a cyclic code of 15
bits and a parity bit. The first one names the system and ends in the synchronisation word, the second one speaks to
radios. `mpt1327.rs` judges each bit with its neighbours, because the tones run on in one phase, wants the reversals,
the synchronisation and the code to hold without a single wrong bit, and wants the same system in two slots. It keeps
the system's number and the channels that calls went to, and drops the numbers of the radios called: that is who talks
to whom in a closed group. Ofcom's page with the specification could not be read, so the frame comes from
[sdrtrunk](https://github.com/DSheirer/sdrtrunk). France's networks use other synchronisation words and are not found.
It has been checked on synthetic signals only: from about 5 dB over the noise in the channel most slots hold.

Ships and coast stations call each other on VHF channel 70 before they talk on another channel, with digital selective
calling (ITU-R M.493): FSK at 1200 bit/s, 2100 and 1300 Hz, over FM. Each character is a 7-bit symbol with a 3-bit
count of its zeros, sent twice, the second copy a few characters after the first, and a call ends with a check
character over all of them. `dsc.rs` finds the phasing sequence, takes each character from whichever copy holds, and
keeps a call only when its format agrees in two copies and the check character holds. What comes out is who calls
(nine digits, a coast station's with 00 in front), whom or which ships, the category (routine, safety, urgency,
distress), what is proposed and the working channel. A distress alert, and the relays and acknowledgements that follow
it, also say where the ship is, to a minute of arc, and when it was there. It has been checked on synthetic calls
only, and on the recordings here for false finds.

On Europe's inland waterways a ship's radio signs whatever is said on it, on any VHF channel, when the button is let go:
ATIS (EN 300 698-1, annexes B and C), 0.3 s built like a digital selective call with 121 for its kind. Ten digits stand
for the ship: a 9, its country, the second letter of its call sign as a number, and the number in the call sign.
`atis.rs` listens to the sound of whatever is played in narrow FM, with the reader of `dsc.rs`. The first letter of a call
sign isn't sent, so `atis.ts` puts it there where the country leaves one choice; the table of those was written from
memory, after the ITU's blocks of call signs. A ship that AIS has heard is called by its name. Checked on the standard's
own example and on synthetic signals, from 12 dB over the noise in the channel; no real ship has been heard yet.

A distress beacon calls the rescue satellites for half a second every 50 seconds, in the clear, and whoever is near hears it
as well. `sarsat.rs` reads the first generation, after the specification C/S T.001: ships' EPIRBs, aircraft's ELTs, people's
PLBs and ships' silent alarms, by every protocol in it. A message says whose the beacon is, in which country it is
registered, sometimes what happened, and where it is, to 100 m when its second half came through. BCH codes mend up to
three wrong bits in the first half and two in the second, and what they can't mend is dropped. A self-test has a frame sync
of its own, and the app never calls it an alert. A person's beacon is shown like a ship's, with its number
and its position.

A burst begins with 160 ms of bare carrier, so any number of beacons in the band are followed at once, each at its own
frequency. On synthetic bursts all of 40 were read at 33 dBHz (a burst 10 dB above the noise in 200 Hz), 34 at 32 dBHz and 5
at 30, none of them wrong. Clocks 0.9 % off did no harm, and speech, bare carriers and noise gave no beacon. The messages
that the specification prints as examples come out as it says. Nobody has tried it on a beacon from the air yet. A capture
for recognition seldom falls on a burst, but nothing else is on 406.0-406.1 MHz anywhere, so after a flash there the app
records the whole band for 54 s, at 125 kS/s. The monitor listens for longer. Beacons of the second generation (C/S T.018,
spread spectrum) are not read.

The same beacons have a second transmitter for rescuers who are near: on 121.5 MHz, some on 243 MHz, a carrier in AM with
a tone that slides one way by 700 Hz or more between 300 and 1600 Hz, two to four times a second (Rec. ITU-R M.690-3).
`homing.rs` looks for it wherever recognition looks for AM voice in the airbands: the tone has to come back to the same
pitch after one slide, and to go one way all along it, so a voice, music, two tones or a siren that goes up and down don't
pass. It says nothing about whose it is. On the two channels it counts as a call for help, on others, which people train
on, only as a signal. Checked on synthetic signals of 1.5 s, from 5 dB over the noise in 8 kHz. Listening to the whole
airband at once doesn't look for it.

Weather radio in North America (seven channels from 162.4 to 162.55 MHz) and the broadcast stations of the Emergency
Alert System send a line of data before they speak a warning: SAME (47 CFR 11.31). Two tones at 520.83 bit/s, the whole
line three times, no checksum. `same.rs` listens to the sound of whatever the user is listening to in FM or AM, adds the
copies up and says nothing until two of them agree. A sweep does not look for it: a warning comes a few times a month,
and a capture of a second would have to meet it. States are named by the code of the United States, and only for stations
with a call sign of theirs. Checked on synthetic signals only, through the receiver of narrow FM and the one of
broadcast FM.

Coast stations broadcast warnings, forecasts and rescue calls to all ships as text: NAVTEX, on 518 kHz in English, on 490
and 4209.5 kHz in the language of the country, and in the same form on the channels of maritime safety information on
short waves (ITU-R M.540, with the code of M.476). It is FSK at 100 bit/s, 170 Hz between the tones. A character is seven
bits with four of one kind, sent twice, 280 ms apart. `navtex.rs` looks for the frequency and the bit where the second
copies agree with the first, adds both copies up and takes the four strongest bits of the sum, so there is no CRC to go
by: a character that isn't clear is shown as `*`, and a message without a clear name has none. On synthetic signals, all
of a message is there from 10 dB in the 100 Hz of a bit, 1 % of the characters are lost at 8 dB and 4 % at 7 dB. The
first letter of a message's name is its station, and says when it sends again: on medium waves they take turns of ten
minutes, every four hours. It has been checked on synthetic signals only, with noise, crackles, fading and a radio that is
off, and on the recordings of short and long waves here for false finds: none of them has a NAVTEX station in it.

Beyond the reach of coast stations, the same kind of messages come from Inmarsat's satellites over the equator:
SafetyNET, the enhanced group calls of Inmarsat-C, on the common channel of each ocean region (1541.45 MHz for the
Atlantic's east and the Pacific, 1537.1 MHz for the Indian Ocean, 1537.7 MHz for the Atlantic's west). It is BPSK at
1200 symbols/s with a convolutional code of rate 1/2, in frames of 8.64 s that are interleaved and scrambled, and every
packet in them has a checksum. `inmarsat.rs` finds the carrier by the line that its square gives, follows its frequency
and clock, and puts the unique word together from eight parts, so that a slip of the phase costs an eighth of a frame.
The address says which ships a message is for: one of the 21 areas of the seas, a stretch of coast, a circle or a
rectangle (IMO, MSC.1/Circ.1364). A message is sent again six minutes later, and what was missing the first time is
filled in; until then the text has `[…]` there. Messages and calls to one ship, which share the channel, and FleetNET,
which is for subscribers, are passed over. No public standard describes the frame, so that part follows three open
decoders that agree (inmarsatc, inmarsat-sniffer, xng). On synthetic signals it holds an offset of 31 kHz, drift and a
clock 25 ppm off, and in noise a whole message comes through down to 0.2 dB of Es/N0; at -0.7 dB pieces are missing.
Samples that went missing move the frames, and their new place is found without losing another one. On a public recording
of the Atlantic's east from 2008 all four whole frames are read, every packet in them is right, and their numbers agree
with the time in the warning they carry; with noise added the warning still comes through at 0 dB of Es/N0. It hasn't
been tried on a radio yet: that takes an antenna for 1.5 GHz with an amplifier, pointed at the satellite.

Coast stations also draw: weather charts for ships come as pictures on short waves, a line at a time, ten minutes each
(WMO-No. 386). The frequency is the shade, 400 Hz up from the middle of the channel for white and 400 Hz down for black,
mostly two lines a second. A tone of 300 Hz and half a minute of black lines with a white pulse come before a chart, and
a tone of 450 Hz after it. `fax.rs` finds where lines begin by the pulse. A chart whose beginning was missed is known by
its lines, each like the one before it, and is cut where the picture is calmest from top to bottom, which is its margin.
Black and white are measured, so a radio a few hundred hertz off doesn't matter, and the slant that two clocks leave is
taken out. On synthetic signals, a chart is clean with the carrier 14 dB over the noise in 3 kHz, has grain at 8 dB, may
miss its end at 5 dB, and isn't found at 2 dB. The recordings of short waves here have no chart in them and gave none.
On long waves, a station that sends data was once taken for one, but none of the channels is there. The list of channels
in `fax.ts` is NOAA's, and a chart comes a few times a day at set hours, so the monitor goes round them. It has not been
tried on the air.

WWV in Colorado and WWVH in Hawaii tell the time on 2.5, 5, 10, 15 and 20 MHz (WWV on 25 too), in AM: ticks, a voice, and a
tone of 100 Hz under them that spells the minute, the hour, the day of the year and the year, a digit of two a second (NIST
SP 432, chapter 3). `wwv.rs` listens to the sound of whatever is played in AM. The tone's phase is taken from the ten
seconds around, its size from the seconds beside, so fading doesn't matter much. The code has no parity: a minute counts
when all its seconds are clear and those that never change are right, or when the next minute agrees with it. The beep at
the start of a minute says which of the two it is. On synthetic signals every minute is read with the carrier 6 dB over
the noise in 3 kHz, three in five at 4 dB, and none was wrong. How deep the tone goes between its pulses isn't in that
document and is taken as a sixth. Canada's CHU is left out: Wikipedia says it closed in June 2026. No real station has
been heard yet.

Radioteletype sends letters of five bits (ITA2, ITU-T S.1) as two tones, one letter after another with a start and a stop
between them. The German weather service sends reports and forecasts for ships this way on 147.3 kHz and on short waves
(the frequencies are from Wikipedia, the service's own pages give them only in PDFs), and radio amateurs talk. `rtty.rs`
listens to the sound of whatever is played in USB, LSB or CW. It takes nothing for granted: it looks for two tones 85,
170, 425, 450 or 850 Hz apart, reads them at 45.45, 50 and 75 Bd and either way round, and believes in a station once the
last letters have their stops, bits of about the same strength and at least six different letters among them. The last
rule came from pictures (SSTV): a line of Robot 36 lasts exactly as long as a letter at 50 Bd. The last eight seconds are
kept, so the text begins before the station was recognised. On synthetic signals every letter is right with the station
2 dB under the noise in 3 kHz, and 4 dB under it none is read. In a public recording of long waves the service's 147.3 kHz
gave a minute and a half of weather reports without a letter lost, and three other places of it and eight of a recording
of short waves gave nothing. Codes that correct errors (SITOR, except for NAVTEX) and faster ones aren't read.

Radio amateurs reach other continents with a few watts by sending slowly and with a strong code. FT8 is a message of 77
bits in 13 s, eight tones 6.25 Hz apart, an LDPC code and a CRC of 14 bits; everybody on a band is within 3 kHz, one
beside the other, and takes turns by the clock, four times a minute. WSPR is a beacon: 50 bits in 111 s within 6 Hz, four
tones, a convolutional code of 32 stages. Both are described by their authors: FT8 in QEX of July 2020, WSPR in the
source of WSJT-X, whose table of frequencies is used here too. For WSPR on 60 m no source gave one, so it isn't there.

`ft8.rs` and `wspr.rs` look for a beginning at any moment, so the clock of the computer may be wrong: it only says when
to look for WSPR first. Once somebody was read, the turns are known. What was read is taken away from the stream, and
what it covered is looked for again. A word that belief propagation doesn't find is looked for among those nearest to
what came (`osd.rs`), which is also how WSPR is read. WSPR has no CRC, so a word has to be much nearer than chance would
bring it, and its message has to make sense. On synthetic signals, against the noise in 2500 Hz as amateurs give it, FT8
is read every time at -20 dB, in three of four cases at -21 dB and in one of five at -22 dB; WSPR every time at -30 dB,
in four of five cases at -31 dB. Ten minutes of noise gave no false FT8, and eight hours no false WSPR.

A call sign too long for the message is sent as a hash, and the app shows it once it has heard the whole one. The country
comes from the ITU's series (`callsigns.ts`), so it says who gave the call sign, and nothing for a station at sea. The
place is the middle of a locator's square, about 100 km wide. The monitor goes from band to band, 20 m first, and stays
on each for one whole transmission of WSPR, two minutes by the computer's clock, or stays on the band that was chosen. A
transmission is longer than the captures of recognition, so only the monitor finds them. FT8 was checked on synthetic
signals and on one public recording made for DRM, which held 20 messages of 13 stations on 20 m. WSPR was checked on
synthetic signals only: the recordings here are shorter than one of its transmissions. Nobody has tried either live yet.

SSTV sends a picture as one tone, from 1500 Hz for black to 2300 Hz for white, line by line, with a pulse of 1200 Hz in
each. `sstv.rs` has the modes of the Dayton Paper by J. L. Barber (N7CXI) and of the SSTV Handbook by M. Bruchanov
(OK2MNM): Martin, Scottie, Robot 36 and 72, Wraase SC2-180, Pasokon, PD and MMSSTV's MP. A picture is found by its header,
which names the mode, or by its pulses when the radio came late: no two modes have the same interval and length of them. The
pulses keep the time, so that a sender's clock may be 0.1 % off, and in single sideband they give the dial, to 10 Hz. A
pixel is the pitch around it, over the longer a time the more noise there is.

On synthetic signals a whole picture is received down to -3 dB against the noise in 2500 Hz in single sideband, and down to
3 dB in the 12.5 kHz of an FM channel. Forty minutes of noise gave no picture, nor did 254 channels of the voice and data
recordings here. The monitor goes from band to band, 2 m first, 15 s on each, and stays while a picture is coming. In
recognition, a second and a half of an FM channel is enough for the modes with a line in less than 0.38 s, and for some of
the slower ones; single sideband is left to the monitor. Nobody has tried it on a picture from the air yet.

Packet radio at 9600 bit/s, as radio amateurs' nodes and many small satellites send it, is G3RUH's scheme: AX.25
frames, NRZI, scrambled by x^17 + x^12 + 1, lowpassed and sent straight into an FM transmitter. `g3ruh.rs` takes the
discriminator, the bit clock from transitions, descrambles, and hands the bits to the HDLC reader that APRS uses. A
frame counts when its FCS holds. Of a frame the app shows who sent it, to whom, through which digipeaters and of which
kind. What a UI frame says goes to everybody, so it is shown too: as text when it is text, otherwise in hex, because
every satellite packs its telemetry in its own way. What two stations send each other over a connection, or in an APRS
message, stays out. It has been checked on synthetic frames with Doppler and clock drift, and on the recordings of 2 m
and 70 cm here for false finds.

Cars, buses, trams and traffic lights talk on 5.9 GHz with 802.11p, which is 802.11a's OFDM at half the clock in
10 MHz channels: `wifi_ofdm.rs` reads it at 10 MS/s as it reads Wi-Fi at 20, and only frames with a good FCS count.
Above Wi-Fi's channels (5895-5925 MHz) a channel gets a capture of its own at 10 MS/s for half a second; below, the
20 MS/s captures of Wi-Fi read it too. `v2x.rs` takes broadcast data frames with LLC/SNAP and reads either
GeoNetworking (ITS-G5, Europe and most of the world) or WSMP (DSRC, North America), through the IEEE 1609.2 wrapper,
which signs a message but does not hide it. Under GeoNetworking and BTP comes ETSI's message in unaligned PER: a CAM
says what kind of station sent it, a DENM what it warns of (roadworks, a stopped vehicle, an emergency vehicle
coming), a traffic light sends its phases (SPaT) and the map of its crossing (MAP). Under WSMP comes an SAE J2735
message (BSM, SPaT, MAP...). Both kinds of message say where the vehicle is, how fast it goes and which way, and the app
shows the last of it that a capture heard, never a trail. The station ID and MAC address are pseudonyms that change
every few minutes, and they don't leave `v2x.rs`, so a vehicle is not told from the one of an earlier capture. It has
been checked on synthetic packets only, with noise, a frequency offset and clock drift: no recording here has one.

## Devices

- 433/868 MHz sensors, remotes and meters go through [rtl_433](https://github.com/merbanan/rtl_433), built to WebAssembly
  by `app/scripts/build-rtl433.sh`. `ism.rs` prepares its input. Bursts that no decoder knows are described by
  rtl_433's pulse analyser.
- Utility meters on wireless M-Bus (EN 13757-4), modes T and C on 868.95 MHz and mode N on the six 12.5 kHz channels
  of 169.40625-169.46875 MHz (2.4 or 4.8 kbit/s, GFSK): `wmbus.rs`, tried with `wmbus -- FILE.cs8 868.7 4.56e6`. It
  reads who the meter is (maker, number, what it measures) and whether it encrypts. Where it does not, `mbus.rs` reads
  the values in the common format (EN 13757-3, as OMS uses it): energy, volume, power, flow, temperatures. Diehl/IZAR
  water meters in the PRIOS format scramble the payload with a key published for years (as in wmbusmeters,
  GPL-3.0-or-later), and `wmbus.rs` reads their two volume registers. Because a
  reading is still someone's consumption, the interface shows it only in the local build or for a meter the user
  marked as their own (`readingsVisible` in `meters.ts`); the published build shows every other meter as metadata
  only. There is no server, so no reading leaves the machine either way. Mode N's channels and rates follow Analog
  Devices' AN-1285 and TI's SWRA423; its 19.2 kbit/s 4-GFSK variant on 50 kHz is not read. Mode S comes from rtl_433,
  and the app drops the readings there too. Mode N has been checked on synthetic telegrams only: the recordings of
  169 MHz here have none.
- Zigbee and Thread in 2.4 GHz (IEEE 802.15.4): `wpan.rs`, tried with `wpan -- FILE.cs8 2472.5 20e6`. It reads the MAC
  headers and beacons, which go out in the clear: the network's number and name, its channel and how many devices talk.
  What the devices say is encrypted. The app searches Wi-Fi captures for it, and its monitor goes over the whole band
  20 MHz at a time, for Bluetooth Classic as well. It has been checked on synthetic networks, and on real Wi-Fi and
  Bluetooth for false finds.
- Z-Wave below 1 GHz (ITU-T G.9959): `zwave.rs`, tried with `zwave -- FILE.cs8 868.7 4e6`. It knows the channels from
  published lists of the world's regions and all three data rates (9.6, 40 and 100 kbit/s), and reads the header of a
  frame, which goes out in the clear: the network's number (home ID) and which of its devices talk. What a device says
  without encryption `zwave_data.rs` reads too: a sensor's temperature, a lamp's level, a lock, a socket's power, the
  battery. That tells whether somebody is at home, so the interface shows it under the same rule as meters' readings,
  for a network the user marked as their own. Z-Wave Long Range is something else and is not read. The reports have been
  compared with zwave-js, and everything has been checked on synthetic frames only.
- Sigfox uplinks: `sigfox.rs`, tried with `sigfox -- FILE.cs8 4e6 868e6`. Sensors, trackers and alarms send a few bytes
  in DBPSK only 100 or 600 Hz wide, up to three times in a row on frequencies picked at random in a channel of
  192 kHz. The decoder looks for such lines in a spectrogram on the channels of all seven regions, and reads the
  device's number, the message's, up to twelve bytes or a single bit, and whether the device waits for a reply. Only
  frames whose CRC held count. The authentication code needs the device's secret key, so it is not checked. What the
  bytes mean only the owner knows, and some encrypt them. They may come from a meter or a door, so the interface shows
  them under the same rule as meters' readings, and otherwise only says how many there are. What the network sends back
  and the service frames (type `f67`) are not read. The format is from the open specification
  [renard](https://github.com/Jeija/renard), whose published frames are in the tests; otherwise it has been checked on
  synthetic signals only. In noise it reads nine frames of ten from 11 dB in the width of the symbol rate. A frame at
  100 Bd takes up to two seconds, longer than most captures of the scan, so in Europe it is the monitor that hears
  them.
- ExpressLRS below 1 GHz: `elrs.rs`, tried with `elrs -- FILE.cs8 4e6 868e6`. It is the link between a remote control
  and a drone or a model aircraft: LoRa at 500 kHz without a header, 25 to 200 short packets a second, on one channel
  after another. A packet's CRC starts from a number that comes from the phrase the two were paired with, so one packet
  proves nothing. The decoder runs the CRC backwards to that number, and says there is a link when at least four packets
  agree on it. It tells the version (3 or 4), the rate, and how often the aircraft answers. The number would help
  somebody to take the aircraft over, so it never leaves the decoder, and the positions of the sticks are not read. The
  format, the rates and the channels of all regions are from ExpressLRS's own source. It reads all six rates down to
  about -2 dB in the channel. The rates at SF5 and in FSK, which only the newest modules have, are not read, and nothing
  on 2.4 GHz is: most links are there, but how LoRa interleaves its bits on that band has not been published. It has
  been checked on synthetic signals only.
- LoRa: `lora.rs` finds and demodulates packets with SF7-SF12 at 62.5, 125, 250 and 500 kHz, and `lora_mac.rs` reads
  LoRaWAN, Meshtastic and MeshCore headers, and what the two mesh networks send to everybody: the nodes' names, types
  and places, sensor readings, and the texts on the public channels, whose keys their projects publish. A Meshtastic
  position is often rounded on purpose, and then the map shows how far off it may be. Messages to one node and other
  channels are only counted. The app keeps a node's last place and its last five texts. Radio amateurs' LoRa APRS goes
  on to `aprs.rs`: call sign, place, weather, comment and bulletins, not messages to one station. The texts, places
  and MeshCore's cipher have been checked on synthetic packets and on one encrypted with OpenSSL. LoRa APRS packets
  take seconds, so the monitor joins the ones that its 6 s pieces cut in half. Try a recording with
  `lora -- FILE.cs8 869.5 4.56e6`. To measure its sensitivity:
  `cargo test --release lora::tests::sensitivity -- --ignored --nocapture`.

## Drivers without a browser

The WebUSB drivers also run in Node through the `usb` package, to check the hardware without the app. Run these in
`app/`:

```bash
node --experimental-strip-types tools/hackrf-probe.ts 10
node --experimental-strip-types tools/airspy-probe.ts
```

The Airspy one also runs HydraSDR. It takes a start and end frequency in MHz, the number of sweeps and the gain in dB
(or `agc`), and prints the signals it finds.
