# Broadcast

Part of [Decoders](../decoders.md), which says how to run the examples and what each decoder was checked on.

| Signal | Source | Example |
|---|---|---|
| FM in stereo, and RDS: name, RadioText, PI, alternative frequencies, the artist and title from RadioText+, the broadcaster's other programmes, the programme-type name, the extended country code (and, where known, the country), from the TMC traffic service what its messages tell of, and whether the station warns the public right now (programme type 31) | `fm.rs`, `rds.rs`, `tmc.rs` | `rds` |
| DAB: ensemble, stations and labels from the FIC, DAB+ and DAB audio frames, what plays and the pictures sent with it (SlideShow), transmitters by their TII, warnings to the public: which station reads them, how urgent they are and for where | `dab.rs`, `dab_audio.rs`, `dab_warnings.rs`, `mot.rs` | `dab -- FILE.cs8`, `dab_listen -- FILE.cs8 SID out` (2.048 MS/s, centred on the block) |
| DVB-T2: the P1 symbol gives the FFT size and guard interval group; the L1 signalling the guard interval, pilots, network, system and cell IDs, and each PLP's modulation, code rate and bit rate; the PLPs give the transport stream: services, their names, streams, channel number (from the NIT) and type, the programmes on now and next, and the region's time offset (from the TOT) | `dvbt2.rs`, `dvbt2_data.rs`, `dvb_fec.rs`, `mpeg_ts.rs` | `dvbt2 -- FILE.cs8` (64/7 MS/s, centred on the channel; `BLOCKS=n` decodes up to n PLP blocks) |
| DVB-T: the TPS gives the mode, constellation, hierarchy, code rates, guard interval, cell ID and bit rate; the data gives the transport stream: services, their names, streams, channel number (from the NIT) and type, the programmes on now and next, and the region's time offset (from the TOT) | `dvbt.rs`, `dvbt_data.rs`, `ofdm.rs`, `mpeg_ts.rs` | `tv -- FILE.cs8 8` (8/7 of the channel's width, centred on it), `tv_live -- dvbt FILE.cs8 8 > out.ts` |
| DVB-S and DVB-S2, one carrier of up to about 15 MBd: television of radio amateurs, of the space station, and behind a satellite dish. The symbol rate, modulation, code rate, roll-off, frame length, pilots and bit rate; the transport stream: the network, services, their names, streams and the programmes on now and next | `dvbs.rs`, `dvbs2.rs`, `dvbs2_tables.rs`, `dvb_fec.rs`, `dvbt_data.rs`, `mpeg_ts.rs` | `dvbs -- FILE.cs8 FS [MHZ_OFF] [MHZ_WIDE]` (FS in MS/s), `tv_live -- dvbs:RATE FILE.cs8 FS > out.ts` |
| ISDB-T: the TMCC gives each layer's segments, modulation, code rate and interleaving, one-seg and the emergency warning flag | `isdbt.rs`, `ofdm.rs` | `tv -- FILE.cs8 6` |
| ATSC 1.0 (8VSB): field syncs and the pilot; the data gives the transport stream: channels with their names, numbers (from the TVCT) and streams | `atsc.rs`, `atsc_data.rs`, `rs.rs`, `mpeg_ts.rs` | `tv -- FILE.cs8 6`, `tv_live -- atsc FILE.cs8 > out.ts` |
| ATSC 3.0: the bootstrap (version, emergency wake-up, sample rate, time to the next frame) and L1-Basic (frame length, FFT size, guard interval, pilots) | `atsc3.rs` | `tv -- FILE.cs8 6 MHZ` |
| DTMB: the frame headers and which of the three they are; the data gives the modulation, code rate, interleaver and bit rate, and the transport stream: the network, services, their names and streams | `dtmb.rs`, `dtmb_data.rs`, `mpeg_ts.rs` | `tv -- FILE.cs8 8`, `tv_live -- dtmb FILE.cs8 8 > out.ts` |
| A TV programme's picture and sound, or a radio station's sound, live from the multiplex: MPEG-2, AVS, AVS+, H.264 and HEVC; AC-3, E-AC-3, MPEG audio and AAC | `tv.rs`, `tv_live.rs`, `mpeg2.rs`, `avs.rs`, `yuv.rs`, `eac3.rs` | `ts_video -- FILE.ts [PID] > out.yuv`, `eac3 -- FILE.ec3 out.wav` |
| The programme guide of DVB (EIT schedule) and ATSC (EIT-0 and on): what each channel shows in the coming days, collected while one of them is watched | `epg.rs`, `mpeg_ts.rs` | `tv_text -- FILE.ts [dtmb]` |
| Teletext of the programme being watched | `teletext.rs`, `tv_text.rs` | `tv_text -- FILE.ts [dtmb]` |
| Its subtitles: of teletext, as pictures (DVB), and the closed captions of ATSC (CTA-608) | `teletext.rs`, `dvb_subtitles.rs`, `captions.rs`, `tv_text.rs` | `tv_text -- FILE.ts [dtmb]` |
| Analogue video: broadcast TV in AM with a vestigial sideband, and video in FM from FPV drones, wireless cameras and amateur TV; the lines, the line sync, the colour system, the sound subcarrier and broadcast TV's system, or that a game console draws it | `video.rs` | `video -- FILE.cs8 FS OFFSET_HZ WIDTH_HZ` |
| Its picture, in colour for PAL and NTSC, and its sound | `picture.rs` | `picture -- FILE.cs8 FS OFFSET_HZ WIDTH_HZ OUT` writes the last picture and the sound |
| AM broadcasting on the long, medium and short waves: a carrier that never drops, with speech or music on it | `am.rs` | `am -- --scan FILE.cs8 9.5 2.28e6` |
| DRM on the long, medium and short waves (modes A to D): mode, channel width, constellations, the services with their IDs, labels, language, programme type and audio coding | `drm.rs` | `drm -- FILE.cs8 FS OFFSET_HZ`, or `scan` in place of the offset |
| The sound of a DRM service, live, and its text message | `drm_live.rs`, `drm_msc.rs`, `drm_audio.rs`, `drm_aac.rs`, `aac_codes.rs` | `drm_listen -- FILE.cs8 FS OFFSET_HZ [OUT]` writes the frames for the browser's decoder |
| CDR, China's digital radio in the FM band, beside an analogue station or alone (modes 1 to 3): the network's name, ID, country and frequencies, the neighbouring networks' frequencies, the programmes with their IDs, audio coding and language, modulation, code rate | `cdr.rs`, `cdr_fec.rs` | `cdr -- FILE.cs8 FS OFFSET_HZ`, or `scan` in place of the offset |
| HD Radio, the digital sidebands of FM stations in North America: the station's name, slogan and message, emergency alerts, the programmes with their types and the artist and title of what they play, and their sound | `hdradio.rs`, `hdc.rs` | `hdradio -- FILE.cs8 FS [OFFSET_HZ [PROGRAM OUT.aac]]` (`.cu8` too) |
| Time signals on long waves: DCF77 (77.5 kHz), MSF (60 kHz), JJY (40 and 60 kHz), WWVB (60 kHz), ALS162 (162 kHz), e-CzasPL (225 kHz), and DCF49 (129.1 kHz), HGA22 (135.6 kHz) and DCF39 (139 kHz) of EFR: the date and time, summer time, a change of it or a leap second to come, MSF's and WWVB's DUT1 | `timecode.rs`, `efr.rs` | `timecode -- FILE.cs8 0.0895 500e3` |

RDS takes its carrier and its bit clock from the stereo pilot, so it is read only where the pilot stands more than 10 dB
over the noise beside it. Blocks A and B make a group, each with a CRC of 10 bits, and noise passes for that in about
two captures of a thousand: without the pilot, one such group named a signal FM broadcasting. On synthetic stations the
first groups come at a pilot of 16 dB, and with the strongest RDS allowed at about 10 dB.

The sound plays in stereo when the station sends a pilot (`StereoAudio` in `fm.rs`): the difference between the channels
rides on twice the pilot's frequency, and is demodulated with the pilot's own phase, followed by a loop. It sits where
FM's noise is stronger, so a weak station would hiss some 20 dB more than in mono. The difference therefore fades out as
the pilot sinks into the noise, and a station without a pilot plays the same in both channels. On synthetic stations at
full deviation the channels are more than 30 dB apart; no real one has been listened to yet.

A station sends its name in four parts, two letters in each. The app shows and stores the name only once all four came,
and a later reading that starts over keeps the whole name until it has one again.

It is the same with RadioText, of up to 64 characters in 16 parts. A capture is mostly too short for all of them, so the
text usually comes while the station is listened to. It is whole when every part up to the mark of its end came. Some
stations don't mark the end of a short text, and theirs counts as whole after about three rounds. A text that changes
without the flag meant for that starts over too. A warning on FM is told at once, and again when its text is whole.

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
to 60 ppm off, and the tests go to 50. DVB-T and ISDB-T have been checked on synthetic
signals only: the multiplexes heard so far were DVB-T2, and these decoders find nothing in them. ATSC has been checked
on a recording of a real station too.

`atsc3.rs` looks for ATSC 3.0 after DVB-T2, before the look of the signal counts, because its symbols may be of any
length. Each frame starts with a bootstrap: four symbols of 500 µs, always 4.5 MHz wide at 6.144 MS/s, whatever follows.
Two parts of each symbol are sent again, one of them turned by a carrier, and that finds it with noise 3 dB above the
signal. Its Zadoff–Chu sequence names the version, and the cyclic shift from one symbol to the next carries 8 bits: when
the next frame comes, whether receivers are to wake up for an emergency, the channel's width and sample rate, and which of
160 kinds of preamble follows. The first symbol of the preamble has pilots at every carrier the kind says, and among the
other cells L1-Basic, 200 bits in one of five strengths, with an LDPC and a BCH code and a CRC. It describes the frame and
its first subframe. The timing comes from the bootstrap and the clock from its frequency error, so the decoder needs to
know the channel's frequency. L1-Detail, which describes the data pipes, is not read, nor are the programmes: they are
files sent over IP, some of them encrypted. No recording of a real station has been tried.

`atsc_data.rs` reads ATSC's data. 8VSB is a single carrier, so echoes are taken off by an equaliser instead of being
measured carrier by carrier: 121 complex taps a symbol apart, solved for each field from the 704 symbols of its sync
that are known beforehand, and held near those of the field before. The pilot, followed through the capture, gives the
carrier, and a line through the field syncs the symbol clock. Twelve trellis codes take turns symbol by symbol, and each
goes through a Viterbi decoder of its own. After the interleaver RS (207,187) corrects the packets. The names and the
channels' numbers are in ATSC's own table (the TVCT of A/65). The real station comes out at an MER of 28 dB, all of its
packets right, both of its channels named in every half second. A strong echo has to be a few times nearer than the
equaliser's 8.4 µs.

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

`dvbs.rs` reads satellite television's two systems. A HackRF takes in 20 MHz, which leaves out most of a satellite's
transponders (27.5 MBd and more), but not the narrow ones, the feeds of news crews, radio amateurs' television on 70, 23
and 13 cm and over the QO-100 satellite (125 kBd to 1.5 MBd), or the space station's (HamTV, 2 MBd on 2395 MHz). Such a
carrier may have any symbol rate and stand on any frequency, and behind a dish the converter moves it, so the app shows
the frequency it receives and takes no place for a sign of what is on it. The bands around such a carrier's two edges
repeat each other, a symbol rate apart. Multiplied, they give a line at the exact symbol rate, and the slope of the edges
gives the roll-off. A signal without that line is left alone after that, 20 ms of work for a capture.

DVB-S2 (EN 302 307-1) is tried first, because every frame begins with 90 known symbols. `dvbs2.rs` matches all 128
headers there can be at once, by an FFT, so the carrier may be off by a tenth of the symbol rate and more, and an
upside-down spectrum shows as a turn of half the rate. Something else passes for a header now and then under strong noise,
so the longest chain, where each frame ends at the next header, says which way up it is. The headers and pilots say how
the carrier turns, and a loop follows it in between, forwards and backwards from each. Two of those known places leave
open how many whole turns lie between them; a line through all the headers' frequencies says about how many, and the
symbols raised to a power at which the constellation falls to one point settle it. How fast the loop follows depends on
the noise and on how steady the converter is, so a few paces are tried on the first frame, and the one at which its
symbols are the likeliest stays. All 28 pairs of modulation and code rate are read, QPSK to 32APSK, in long and short
frames. LDPC and BCH are DVB-T2's family (`dvb_fec.rs`) with tables of their own where the two differ
(`dvbs2_tables.rs`). Frames of several kinds may follow each other; of several streams in a carrier the first one is
read. What is no transport stream is only named, and of DVB-S2X only the narrower roll-offs are known.

DVB-S (EN 300 421) has no header. The fourth power gives the carrier, and 1536 symbols are tried with each code rate, start
and quarter turn: the reading whose code has the fewest errors is right, by far. At 5/6 the code fits as well in a mirror,
and there the sync bytes decide. After Viterbi's it is DVB-T's outer code (`dvbt_data.rs`), but for the bits' inner
interleaver, which DVB-S lacks.

Either is named only once a code has held, BCH over a frame or RS over a packet. No real carrier has been received yet.
The tests' carriers have noise, a clock 12 ppm off, a drift of 300 Hz a second and a converter's phase noise. Of four such
captures of 1.5 s at 333 kBd, which is 56 to 148 long frames of DVB-S2, every frame decodes from these ratios:

| | QPSK 1/4 | QPSK 1/2 | QPSK 4/5 | 8PSK 3/5 | 8PSK 3/4 | 16APSK 2/3 | 32APSK 3/4 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| with pilots | -1.5 dB | 1.5 dB | 5 dB | 6 dB | 8.5 dB | 11 dB | 15 dB |
| without | -0.5 dB | 1.5 dB | 5 dB | 2 of 88 lost at 9 dB | 9 dB | 13 dB | some lost up to 16.5 dB |

DVB-S takes 2.5 dB at 1/2, 4.5 at 2/3, 5 at 3/4, 6 at 5/6 and 7 at 7/8. A recording is read three seconds at a time, and
there 8PSK 3/5 and 32APSK lose a few frames in a hundred even with pilots, and 16APSK and 32APSK without them about half
or more. Naming one stops at its last programme, which took 0.1 s at 333 kBd and 0.7 s at 12 MBd in the native build. Two
wide carriers so close that the sweep takes them for one signal are not read.

Watching a programme live takes the same chains in pieces, for DVB-T2, DVB-T, ATSC, DTMB, DVB-S and DVB-S2. The radio is
tuned to the channel's centre at 8/7 of its width. For DVB-T2 `Cutter` (`dvbt2.rs`) finds each P1 in what it sends and cuts
the stream into T2-frames. A frame decodes on its own, its L1 and the blocks of its PLPs (`FrameDecoder`), so the radio
worker hands frames to several workers of their own (`tv-chain.ts`, `tv-frame.worker.ts`: the processor's cores less
two, from two to six) and puts what comes back in order. A frame that finds every worker two frames behind is dropped
and counts as lost. `Streams` joins the frames' packets, a demultiplexer per PLP. The other systems have no frames that
stand on their own, so `tv_live.rs` cuts their stream into stretches of 0.4 s (0.6 s for DTMB). A stretch goes on into
the next one by as much as the interleaver spreads a packet and the receiver needs to settle: 35 ms for DVB-T, 40 ms for
ATSC, 335 ms for DTMB. Those of DVB-S and DVB-S2 are counted in symbols, whatever the rate: 140 000, and 70 000 more, two
of DVB-S2's longest frames. Each packet keeps the sample it began at, so `Joined` leaves out the ones that came twice. A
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

A DVB-S or DVB-S2 carrier of up to 1.95 MHz is watched at 2.4 MS/s on any of the radios, a wider one on a HackRF only.
The other systems need a radio that takes a whole channel, so only HackRF offers them, and none of it has been tried on
one yet. It has been tried on recordings of a real ATSC station (MPEG-2 at 1080i and 480i, AC-3) and of two real DTMB
multiplexes (MPEG-2 and AVS+ at 576i, MPEG audio), and for DVB-T on synthetic signals that carry H.264, MPEG-2, MPEG
audio, AAC and AC-3.

While a programme is watched, `epg.rs` collects the guide that its multiplex sends for all of its channels, and for those
of others if it has them (EN 300 468: tables 0x50 to 0x6F, a week or so in pieces of three hours that take from seconds
to minutes to come round; A/65: EIT-0 and on, three hours each, on the PIDs that the MGT gives). It takes titles and
times, no descriptions. ATSC's times are GPS seconds, so its system time table is read for the leap seconds, and with the
clock and the titles its channels get what is on now and next as DVB's do. Titles packed with a Huffman code (Britain's
HD multiplexes, some American stations) are left out. The guide belongs to the visit (`epg.ts`): the later word on a time
holds, because a match that runs on moves everything after it, what is over is dropped, and there are at most nine days,
500 titles a channel and 6000 a visit. Where a multiplex's clock is hours off, its times are taken to be off by as much,
because some broadcasters count in the time of the place. A channel whose guide is known unfolds it on the TV page, by
day. On the recorded DTMB multiplex the guide of its three channels comes out, 74 titles without a gap but for tables that
the short recording lacks, and on the ATSC station 31 titles of its two channels over the next twelve hours. DVB's has
been checked on made-up streams only.

`teletext.rs` reads the teletext that DVB programmes carry (EN 300 706 to level 1.5, packed as EN 300 472 says): pages 100
to 899 with their colours, block mosaics, tall and wide characters, hidden and flashing text, the four coloured links of
the last row (packet X/27), and packets X/26, which put accented letters over the plain ones. The alphabet comes from the
page's header and from packets X/28 and M/29, and where those leave it open from the language in the programme's tables:
the thirteen national sets of Latin letters, three of Cyrillic, Greek and Hebrew are in, Arabic is not. A page counts once
its header and addresses pass their Hamming codes, and a character with a wrong parity leaves what stood there before.
Finer colours, characters that a page defines itself, smoothed mosaics and the menus of TOP are left out. The app draws a
page over the picture (`teletext.ts`), mosaics included, and keeps those that have come for as long as the programme is
watched: they are nobody's results. One goes to a page by its number, by the pages before and after, or by a click on a
number or a coloured word in the text. Of pages that take turns under one number the latest shows.

Subtitles go over the picture when their time comes, by the clock that picture and sound share (`subtitles.ts`), in the
reader's language if the programme has it. They come as a teletext page, whose cells outside its boxes let the picture
through, or as pictures (`dvb_subtitles.rs`, EN 300 743: regions of 2, 4 or 8 bits a pixel with their tables of colours,
in run-length code; objects made of characters, and the compressed ones of the 2018 edition, are left out), or, in the
MPEG-2 video of ATSC, as closed captions (`captions.rs`, CTA-608: those that appear at once, roll up or are painted, in
four channels), which are turned into a page of teletext. The newer captions (CTA-708), which the same stations send
beside them, are not read.

No recording with teletext or DVB subtitles was at hand, so both are checked only against transmitters written from the
same standards, with wrong bits and noise. The captions have been read from the recorded ATSC station: a sentence and the
beginnings of others in the few seconds there are, on both of its channels. The demo's first DVB-T2 programme has teletext
and subtitles as pictures, its first DVB-T one teletext and subtitles on page 888.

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

`video.rs` tells analogue video by its lines. Every standard sends 625 lines 25 times a second (15 625 Hz) or 525 lines
29.97 or 30 times (15 734 or 15 750 Hz), each with a sync pulse 4.7 µs wide, so the video holds a comb of harmonics of
the line rate. Broadcast TV is AM: a vision carrier stands far above the rest, and its envelope is the video. Video in
FM is the instantaneous frequency of the whole signal. In either, at least 12 of the first 20 harmonics of a standard's
line rate have to stand 10 dB above the floor between them. Folding the video at the line rate then shows one pulse a
line, 3.5 to 6.5 µs wide at half its height, with the blanking level on both sides of it; a tone at the line rate, or a
radar, has no such shape. The colour system comes from the colour subcarrier's line in the spectrum: PAL at 4.43 MHz (or
PAL's pair of lines half the line rate either side of it), NTSC at 3.58 MHz, PAL-M and PAL-N near it. SECAM is not
named, because its subcarriers sit on harmonics of the line rate, where the picture puts lines too. The sound subcarrier
at 4.5, 5.5, 6.0 or 6.5 MHz, with the number of lines and the polarity of the sync, gives broadcast TV's system (B/G, I,
D/K, L, M, N). The app tries it on a TV channel with no digital multiplex in it, and on any signal wider than 1.5 MHz
that nothing else has named. Analogue TV goes to the TV page, video in FM to Devices. Video in FM is real only on the
bands that FPV, wireless cameras and amateur TV use (70 cm, 0.9 to 1.4, 2.4, 3.3 and 5 to 6 GHz); elsewhere it is taken
for a mirror image. Such a signal is some 15 MHz wide, has no edges and moves with the picture, so a sweep finds only
pieces of it, too narrow for the lines to show. On those bands the 10 MHz about the strongest piece that nothing has
named are therefore looked at too, and the pieces within 7 MHz of a camera found there are that camera, one entry in the
lists. DVB-T2's P1 detector, which an analogue vision carrier used to pass, now also wants the energy spread over its
384 carriers, and wants those to carry one of the patterns of S1 and of S2, as a signal that only happens to repeat
itself does not. Checked on synthetic PAL, NTSC and black and white video with drift and noise, a DVB-T multiplex, noise
and a tone, and on 49 real recordings of Wi-Fi, LTE, 5G, DVB-T2 and VHF, where it finds nothing, and on recordings of
two real transmitters, one in AM and one in FM.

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
half-lines in a row begin a field, and whether they come at the start of a line or in the middle of one tells which
field it is. A console's fields, all alike, are counted and then taken as they are. Each field gives one picture 640
pixels across: the lines of the other field stay where nothing moved, and are drawn between their neighbours where
something did.

The burst before each line gives the phase of the colour subcarrier. PAL turns one of its two parts over on every other
line, which the burst shows too, and two lines averaged take a phase error out as a loss of colour rather than a wrong
one. Without a steady burst the picture is black and white, and so is SECAM. While there is colour the brightness stops
below the subcarrier. The sound is the FM carrier above the picture, one channel, and silent where there is no clean
carrier. There is no AM sound (system L), no second sound channel and no NICAM.

A TV channel takes 10 MS/s, a camera 20 MS/s, which only HackRF streams. An RTL-SDR or an Airspy tunes with the vision
carrier near the lower edge of its 2.5 MS/s, where the brightness is, and gets a soft picture in black and white without
sound. The decoder has a worker of its own. When the computer falls behind, a long piece of the stream is left out at
once, because after each gap the lines have to be found again. The app shows a picture only when asked to, and keeps
nothing of it. Checked on synthetic PAL, NTSC and black and white video in AM and FM with noise, clock drift, a
frequency offset and gaps, and on recordings of a console in AM and of a wireless video sender in FM (PAL, with sound).
Nobody has tried it live on a radio, nor on a recording of NTSC or of a broadcaster's AM.

AM broadcasting exists only up to 26.1 MHz, so `am.rs` names an AM signal a broadcaster only below that, and only when
its carrier stays up for the whole capture: two-way radio keys off between overs, and CB, just above, is voice. Speech
on it is told as for voice. Music has no rhythm of syllables, so it counts when the audio (the envelope over its mean)
puts at least three times more power per hertz below 2 kHz than in 2.5 to 3.5 kHz, as speech and music do, while the
noise on a bare carrier spreads evenly; when no single line holds half of it, as a beacon's Morse tone would; and when
its loudness varies more than noise does. A transmission of two-way radio longer than the capture still passes for a
broadcaster. Checked on synthetic speech and music, a bare carrier and a beacon, and on public recordings of short
waves.

DRM (ETSI ES 201 980) is OFDM in a broadcast channel of 4.5 to 20 kHz. `drm.rs` brings the signal to 48 kHz, where every
mode's symbol is a whole number of samples, and finds it by the three tones every mode sends 750, 2250 and 3000 Hz above
the reference frequency. The flat spectrum around them shows how wide the channel is, and the rest is filtered out, so
that an AM station beside it does not drown the guard interval. The sweep often finds several stations of the short
waves as one signal, whose middle is no station's, so the three tones are looked for all over it. The guard interval's
repetition gives the mode and the symbols' timing, the time references in the first symbol of each frame give the
frames, and the gain references, whose phases the standard computes from small tables, give the channel. The pilots that
are the same in every spectrum occupancy are enough for the FAC: 65 QPSK cells a frame, rate 3/5, a CRC-8. Its channel
parameters give the occupancy, so the SDC, in the first symbols of every third frame, is read with all the pilots: 4-QAM
or 16-QAM, the latter decoded level by level, with a CRC-16. A lone FAC block counts only when an SDC block bears it
out: 1 in 256 noises passes a CRC-8. The SDC's data entities give the labels (type 1) and how the audio is coded (type
9). A station spreads what does not fit in one SDC block over several super frames of 1.2 s, and the app keeps what each
capture read. Mode E, DRM+ on VHF, is not read. DRM has been checked on synthetic signals in every mode and occupancy,
through an echo, a clock 100 ppm off, a frequency error and noise down to about 2 dB over the whole 48 kHz, and beside
an AM station 15 dB stronger, and on recordings of three real stations, one of them only 12 dB over the noise.

While somebody listens to a DRM station, `drm_live.rs` follows its symbols one by one: the timing by the guard interval,
the frequency by the pilot tones, the channel by the gain references of the last few symbols. `drm_msc.rs` puts the
cells of the main service channel back in order (interleaved over one super frame's part or over five, 2 s), decodes
their constellation level by level (4, 16 or 64-QAM) and gives each stream its bytes, those with the stronger
protection first. Hierarchical modulation (HMsym and HMmix) is not decoded; no recording at hand uses it.
`drm_audio.rs` finds the audio frames in the super frames and puts the text message together. Every frame has a CRC,
and one that fails it is silence for as long as it would have lasted.

- xHE-AAC goes to the browser as it is, with the configuration from the SDC. The stations in our recordings send in their
  frames an extension (a fill element) that their configuration doesn't declare, so the configuration is written with
  one; without it the system's decoder on a Mac refuses all their frames. Chrome 159 on a Mac claims to decode xHE-AAC
  through WebCodecs and then fails on every frame, but its media element plays the same frames, so the page gives them
  to one (`element-sound.ts`). The element falls silent a little before a hole and needs about 0.3 s after it, so a weak
  station loses more than its broken frames. Where the browser has no decoder for it, as on Linux, the key says so.
- AAC in DRM is a kind of its own, which no browser decodes: 960 samples a frame, the Huffman codes of the spectrum in
  another order (HCR) and with other escape tables (VCB11), SBR written backwards at the end. `drm_aac.rs` reads such a
  frame and writes the same spectrum and SBR again as plain AAC-LC, as DAB+ has it, for WebCodecs. A frame whose
  spectrum doesn't come out even is silence, and a broken SBR is left out. Stations that follow the standard's older
  editions, whose parametric stereo is not MPEG's, play in mono.
- Opus, CELP and HVXC are not decoded.

The sound was checked on two public recordings of xHE-AAC stations, which hold five signals between them. Two are strong
(20 and 31 dB over the errors): 636 of 641 audio frames passed the CRC. Two are weak (4 to 11 dB): 261 of 945. One
below 6 dB gave none. All 897 frames that passed were decoded by the system's decoder on a Mac. No recording of an AAC
station was at hand. There the way from DRM's order to plain AAC was checked on the output of a real encoder, in mono,
stereo, with SBR and with parametric stereo, brought to DRM's order and back: two decoders gave the same samples for
both. The rest is checked on synthetic stations in every mode, through noise, a frequency error, a clock that is off,
and a gap.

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
Radio. Programmes in the extended partitions (the third or fourth of some stations), the all-digital modes and HD Radio
on AM are not read. A station also sends where its transmitter stands, and that is left out, because it would tell where
the listener is. The constants come from two free programs, nrsc5 and gr-nrsc5. HD Radio has been checked on synthetic
signals with a clock 45 ppm off, a frequency error and noise down to 9 dB, beside an FM signal 20 dB stronger, and its
names and titles on nrsc5's recording of one real station, read to its end without a wrong checksum. Nobody has tried it
live.

The sound of HD Radio is HDC, a codec that was never published, but it is AAC with its fields in another order, a few of
them shorter or left out, and nrsc5 has a patch that teaches a free AAC decoder to read it. `hdc.rs` writes each packet
as a frame of ordinary HE-AAC, bit for bit where the two agree, and the browser decodes that. The high frequencies (SBR)
come along. The parametric stereo of the lowest rates is of a kind that AAC decoders skip, so such a programme plays in
mono. A frame of the main channel has 32 packets of sound for each programme, each with a CRC-8, and one may begin in a
frame and end in the next. A lost packet is a moment of silence. A programme takes 2 to 4 s to begin. Until then, and
when a whole frame is lost, the first one goes on with the FM sound, which carries the same some seconds earlier, and
the others are silent. The second, enhancing stream that a programme may have is not read. The rewriting was checked on
frames of a real AAC encoder, taken to HDC and back without a change, and the sound on tones sent through the synthetic
station and decoded by ffmpeg and by Chrome. **No real station's sound has ever been played with it**, since there was
no recording of one to try.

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
  alone: bytes at 200 Bd in FSK with 340 Hz between the tones, each with its parity, in a frame with a sum. No
  operator's description is public, so this follows what K. Betke worked out in 2001 and an example in the German
  Wikipedia. On the recording the second a telegram names begins 0.1 s before its end. The telegrams to the receivers
  carry 16 bytes that look encrypted, and are left alone.
- BPC on 68.5 kHz in China is left out, as its operator has not published the code.

The monitor hears all of them in one stream around 187.75 kHz, where neither the radio's DC spike nor a mirror image
falls on a station. Recognition doesn't look for them: its captures are 1.5 s long, and the sweep begins at 1 MHz. Of
the radios, Airspy HF+ reaches them all, and HackRF Pro only those from 129.1 kHz up. DCF77, MSF, ALS162, e-CzasPL and
the three of EFR were checked on one recording, 97 s long, where all seven agree to the second, JJY and WWVB on
synthetic signals only. Nobody has tried it on a live radio yet. Long waves need a loop or a ferrite rod, away from
chargers and screens.
