# Recognition and measurements

Part of [Decoders](../decoders.md). How a signal is found and measured before a decoder reads it, and what is measured on the
symbols that a decoder has read.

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
| Geostationary weather satellites | the symbols after the clock and carrier loops, on two phases, or on four for Elektro-L's HRIT |
| VDL2 | D8PSK where the decoder's carrier loop left it, only bursts whose Reed–Solomon held |
| HFDL | the data symbols after the equaliser, descrambled, of the latest burst with a good CRC |
| DMR | the four levels of 4FSK, read between samples at each burst's best instant |
| Wi-Fi, V2X | the equalised data carriers of frames with a good FCS, the richest modulation heard ten symbols or more; C-V2X's symbols after the DFT is undone, of blocks with a good CRC |
| DAB | the change of phase between symbols, each carrier against its own level |
| 5G NR | the broadcast channel (PBCH) of the block whose MIB was read |
| LTE | the broadcast channel (PBCH) of the frames whose MIB agreed, transmit diversity combined |
| UMTS | the broadcast channel (P-CCPCH) of the frames it was read from, the paths put together |
| NB-IoT | the broadcast channel (NPBCH) on the ports the MIB was read with |
| DRM | the QPSK of the fast access channel (FAC), from the blocks whose CRC held |
| CDR | the service data channel, from the subframes whose system information held |
| DVB-T2 | the first cells of the PLP with the richest constellation that a block held in, a rotated one turned back with its imaginary part from the cell that carried it |
| DVB-T | the equalised data cells of eight symbols against the constellation the TPS names, α's points when hierarchical |
| ISDB-T | the data cells of the layer with the most segments, when every segment is coherent |
| ATSC 1.0 | the eight levels of six segments |
| ATSC 3.0 | the cells of L1-Basic, equalised from the preamble's pilots, when its CRC held |
| P25, YSF | the four levels of C4FM, from the frames that passed their checks |
| NXDN, dPMR, M17 | the four levels of 4FSK, likewise |
| POCSAG, FLEX | two levels, or FLEX's four, from batches and frames that passed their checks |
| Zigbee | the chips of O-QPSK, each in-phase chip with the quadrature one a chip later, turned onto the phase of their symbol, from frames whose check sequence held |
| Z-Wave | the two levels at 9.6 and 40 kbit/s, from frames whose check held (at 100 kbit/s an eye, below) |
| Sigfox | the strongest frame's symbols on their two phases, the carrier followed from symbol to symbol |
| UAT | the two levels of every bit of frames whose Reed–Solomon code held |

One LTE, 5G or 3G capture often holds several carriers. Each constellation goes with the frequency of its carrier, and a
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
Both are averaged over half a symbol first. With a low BT the symbols that alternate stay close to the middle, so the
decisions start from two guesses of where it is and are corrected by what the fit says. The card draws the eye, the frequency a symbol either side of each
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
| TETRAPOL | runs of frames whose CRC held |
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
