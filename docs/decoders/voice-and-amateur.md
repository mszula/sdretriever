# Voice networks, ships and amateur radio

Part of [Decoders](../decoders.md), which says how to run the examples and what each decoder was checked on.

| Signal | Source | Example |
|---|---|---|
| TETRA base stations: network, colour code, location area, carrier | `tetra.rs` | `tetra` |
| TETRAPOL channels: the network's country code and number, area, cell, and whether the cell has lost its network | `tetrapol.rs` | `tetrapol -- FILE.cs8 442 2.28e6 442.6` |
| DECT base stations: RFPI and manufacturer | `dect.rs` | `dect` |
| DMR signalling: colour code, talkgroups, radio IDs, no audio | `dmr.rs` | `dmr -- --scan FILE.cs8 435 10e6` searches every busy channel |
| D-STAR, System Fusion (YSF), M17, P25 Phase 1, NXDN and dPMR: who talks to whom, radio amateurs' texts and positions, no audio | `voice.rs` with `dstar.rs`, `ysf.rs`, `m17.rs`, `p25.rs`, `nxdn.rs`, `dpmr.rs` | `voice -- --scan FILE.cs8 435 10e6` searches every busy channel |
| APRS: positions (plain, compressed, Mic-E), objects, messages, weather | `aprs.rs` | `aprs -- FILE.cs8 144.5 2e6` |
| AIS: ships, shore stations and buoys on 161.975 and 162.025 MHz | `ais.rs` | `ais -- FILE.cs8 161.7 2e6` |
| Pagers, POCSAG (512, 1200, 2400 bit/s) and FLEX (1600 and 3200 symbols/s, two or four levels): how busy, never whom or what | `pager.rs` with `pocsag.rs`, `flex.rs` | `pager -- --scan FILE.cs8 169 10e6` searches every busy channel |
| End-of-train devices on 457.9375 MHz (North America): unit number, brake pressure, moving or not, marker light, battery | `eot.rs` | `eot -- FILE.cs8 458 2.28e6` |
| Analogue FM voice: speech, the CTCSS tone or DCS code under it, and whether somebody was called by a row of tones (CCIR, EEA, ZVEI, EIA), not whom | `nfm.rs`, `selcall.rs` | `nfm -- --scan FILE.cs8 446 10e6` searches every busy channel |
| Voice in single sideband on short waves and in radio amateurs' bands: that somebody talks, which sideband, and where the dial belongs | `ssb.rs` | `ssb -- FILE.cs8 14.02 2e6` searches all of it |
| Buses and trams that ask traffic lights for green (R09.10-R09.18): reporting point, line, run, destination, delay, priority | `r09.rs` | `r09 -- FILE.cs8 152 2.28e6 152.3` |
| Control channels of analogue trunked networks (MPT 1327): the system's number, the channels calls are sent to | `mpt1327.rs` | `mpt1327 -- FILE.cs8 164 2.28e6 164.2` |
| Digital selective calling on VHF channel 70 (156.525 MHz) and on medium and short waves from 2177 kHz to 26.1 MHz: who calls whom, how urgent, where to talk, where a ship in distress is and what happened | `dsc.rs`, `dsc_live.rs` | `dsc -- FILE.cs8 156.5 2.28e6` |
| Distress beacons on 406.0–406.1 MHz (COSPAS-SARSAT, first generation): of a ship, an aircraft or a person, whose, from which country, a test or an alarm, what happened, where | `sarsat.rs` | `sarsat -- FILE.cs8 406.05 125e3` |
| Transmitters that report to the satellites of Argos on 401.65 MHz (buoys, weather stations, tagged animals): the platform's number, how much it sends and how often, not what it measured | `argos.rs` | `argos -- FILE.cs8 401.65 125e3` |
| The signal of distress beacons that rescuers home in on, 121.5 and 243 MHz: that there is one | `homing.rs` | |
| WWV and WWVH, the time stations of the USA on short waves: date and time, which of the two, UT1, summer time | `wwv.rs` | `wwv -- FILE.cs8 2.4 300e3` |
| Radioteletype (RTTY): the text of weather services and radio amateurs, and the weather reports of stations and ships in it | `rtty.rs` | `written -- FILE.cs8 2.4 298.5e3 usb` |
| Morse: what radio amateurs, their beacons and other stations send with one tone, up to six at once | `morse.rs` | `written -- FILE.cs8 2.4 298.5e3 usb` |
| PSK31 and PSK63: what radio amateurs type to each other, up to eight at once | `psk31.rs` | `written -- FILE.cs8 2.4 298.5e3 usb` |
| MFSK16, 32, 64 and 128: texts and pictures of Shortwave Radiogram, a programme broadcast in AM, and of radio amateurs | `mfsk.rs` | `written -- FILE.cs8 2.4 300e3 am NAME` writes the pictures too |
| ALE, second generation: which station calls which on short waves, who says that it is there, messages to everybody | `ale.rs` | `written -- FILE.cs8 2.4 300e3 usb` |
| ATIS: which ship spoke, from the signature that radios on Europe's inland waterways put after each transmission | `atis.rs` | `atis -- FILE.cs8 2.4 300e3` |
| SAME: the header of a warning on North America's weather radio and broadcast stations | `same.rs` | `same -- FILE.cs8 2.4 300e3 [wfm]` |
| NAVTEX on 490, 518 and 4209.5 kHz, and safety information in the same form on eight channels from 4210 kHz to 26.1 MHz: the messages of coast stations to all ships | `navtex.rs` | `navtex -- FILE.cs8 0.504 96e3` |
| SafetyNET over Inmarsat-C on 1537.1, 1537.7 and 1541.45 MHz: what satellites broadcast to ships on the open sea | `inmarsat.rs` | `inmarsat -- FILE.cs8 1541.3 2e6` |
| Weather charts that coast stations send to ships on short waves (radiofax), 2-22.6 MHz: the pictures, line by line | `fax.rs` | `fax -- FILE.cs8 7.88 48e3 7880` |
| Radio amateurs' FT8 and FT4, 1.8-1296 MHz: call signs, locators and the messages of a contact | `ft8.rs` with `ft8_fec.rs`, `ft8_message.rs`, `narrow.rs`, `osd.rs` | `hams -- FILE.cs8 14.085 48e3` |
| Radio amateurs' JS8, 1.8-144 MHz: call signs, locators, how well stations hear each other, what they say to everybody | `js8.rs` with `ft8.rs`, `ft8_fec.rs` | `hams -- FILE.cs8 14.085 48e3` |
| Radio amateurs' WSPR beacons, 136 kHz-1296 MHz: call sign, locator, power | `wspr.rs` with `wspr_message.rs`, `narrow.rs`, `osd.rs` | `hams -- FILE.cs8 14.085 48e3` |
| SSTV, pictures sent as sound in single sideband and FM, the space station's among them: 26 modes | `sstv.rs` | `sstv -- FILE.cs8 145.7 2e6` writes the pictures; add MHz for another FM channel |
| Packet radio at 9600 bit/s (G3RUH), satellites' telemetry among it: who sends to whom, through which digipeaters, and what beacons say | `g3ruh.rs` with `aprs.rs` | `packet -- FILE.cs8 435 2.28e6 435.85` |
| Vehicles and roadside units on 5.9 GHz, ITS-G5 and DSRC (802.11p): station types, messages, warnings, where they are and how fast they go | `v2x.rs` with `wifi_ofdm.rs` | `v2x -- FILE.cs8 5900 10e6 5900` |
| The same by C-V2X (LTE's sidelink) | `cv2x.rs` with `v2x.rs`, `turbo.rs` | `v2x -- FILE.cs8 5915 20e6` |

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

On short waves people talk in single sideband (SSB): the voice alone, moved up or down by the frequency on the dial, with no
carrier to tune to. `ssb.rs` knows it by the vocal cords. They make a comb of harmonics, so 40 ms of a voice look the same
again one period of the pitch later, and the period changes from syllable to syllable, which data and power supplies do not
do. The comb also says where the dial belongs, because only one carrier fits all the pitches: the signal turns over each
period by the carrier's distance times that period. In a real recording of 50 s from 13 to 15 MHz it found a voice on
13.479 MHz in eight of the ten pieces of 5 s, always within 20 Hz, and nothing where nobody talks. Of the 33 pieces of
1.5 s, which is what a capture lasts, 12 had enough of the voice. In so short a piece the dial may come out a pitch off (some
200 Hz), and then the voice sounds too low or too high. Both sides of an AM station have the comb as well, so a
steady carrier beside it, or the same voice on its other side, rules SSB out.

Some of these radios call each other by a row of tones before the voice: five or more, one after another without a pause,
each for a digit. `selcall.rs` looks for them in 16 ms spectra of the sound, in captures and in what is listened to in narrow
FM. A row counts when each tone is within 1.1 % of the table of one system and all of them are off by as much, within 0.5 %,
when they last equally long (the first may be longer), when there are three different ones or more, and when no other note
comes before or after them, as in a melody. It says that somebody was called and by which system, and drops the digits:
that is whom. The five variants of ZVEI share their tones, so they are one name here. CCIR and EEA share theirs too; tones
of 100 ms are CCIR's, and for other lengths it says "CCIR/EEA". The tables are those of
[Wikipedia](https://en.wikipedia.org/wiki/Selcall), and no second source for them could be read. Checked on synthetic
calls: speech, scales, sirens, DTMF and noise gave none. No call from the air has been heard yet.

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

Buses and trams in Germany and around it tell the traffic lights ahead that they are coming, in short telegrams over the
voice channels of public transport (VDV 420, R09): 2400 bit/s in one continuous phase over FM, half a wave of 1200 Hz for
a 1 and a whole one of 2400 Hz for a 0. `r09.rs` finds the synchronisation word and takes what follows only if its
16-bit check holds. It reads the reporting point, the line, the run, the destination, how late the vehicle is and what
priority it asks for; the short kinds have the point only. They are read in a capture and while the channel is listened
to in FM, and the last thirty stay on its card. The numbers are each town's own, and how a reporting point is made up
(crossing, direction, on the way or at the stop) differs too, so the app shows the bare number. Drivers and passengers
are nowhere in them. The standard is not free to read. The tones and the rate are in two independent descriptions, the
[Signal Identification Wiki](https://www.sigidwiki.com/wiki/Traffic_Light_Control_R09) and the
[TLMS project](https://github.com/tlm-solutions/r09-receiver); the synchronisation, the check and the order of the fields
only in the latter, and two received telegrams that it published hold with them. Telegrams of other kinds, and what may
stand behind the fields in the longest ones, are not read. Checked on synthetic telegrams only: 19 of 20 come through at
8 dB over the noise of a 12.5 kHz channel. No recording of a real one was at hand.

TETRAPOL carries the calls of police, rescue services and utilities in France, Spain, Switzerland, Czechia and other
countries: 8000 bit/s of GMSK (BT 0.25) in channels of 10 or 12.5 kHz, a frame every 20 ms. `tetrapol.rs` reads the bits coherently. The
square of a GMSK signal has two lines, whose mean is the carrier and whose phases give the clock. It finds the 8 bits
that begin each frame, tries the 127 shifts of the scrambling and the two ways of spreading the bits (one for VHF, one
for UHF) until the convolutional code agrees with itself, and counts the frames whose CRC holds, of data and of speech.
A signal is TETRAPOL when at least eight frames and three in ten hold. Every two seconds the control channel says which
country, network, area and cell it is, in a message with a CRC of its own to all radios, and only that message is read.
A capture of 1.5 s misses it about three times in ten, so the app looks again. The country codes are shown as numbers,
because no list of them was found. The coding comes from [tetrapol-kit](https://github.com/jswo/tetrapol-kit). It has
been checked on synthetic signals only: from about 2 dB over the noise in the channel nearly every frame holds.

Ships and coast stations call each other on VHF channel 70 before they talk on another channel, with digital selective
calling (ITU-R M.493): FSK at 1200 bit/s, 2100 and 1300 Hz, over FM. Each character is a 7-bit symbol with a 3-bit
count of its zeros, sent twice, the second copy a few characters after the first, and a call ends with a check
character over all of them. `dsc.rs` finds the phasing sequence, takes each character from whichever copy holds, and
keeps a call only when its format agrees in two copies and the check character holds. What comes out is who calls
(nine digits, a coast station's with 00 in front), whom or which ships, the category (routine, safety, urgency,
distress), what is proposed and the working channel. A distress alert, and the relays and acknowledgements that follow
it, also say where the ship is, to a minute of arc, and when it was there. It has been checked on synthetic calls
only, and on the recordings here for false finds.

Far from the coast the same calls go over medium and short waves, on six frequencies for distress and safety (2187.5,
4207.5, 6312, 8414.5, 12577 and 16804.5 kHz) and beside them for everything else (ITU-R M.541). They are slower there:
100 bit/s and 170 Hz between the tones, as in NAVTEX, so a call takes 6 to 8 s. A ship may propose frequencies instead of
a channel, ask another one where it is, or test its radio with a coast station, which answers. A capture is too short for
that, so there is a monitor: `dsc_live.rs` listens to all the channels of a band at once, or to channel 70. It finds the
twelve known characters of a beginning, up to 240 Hz off, adds both copies of a character up and takes the nearest of the
128 symbols. Up to two characters may be unclear when the check agrees and nothing else that would agree with it is near.
The check could also give back a character that was lost, but of the calls mended like that some came out wrong, and a
wrong call for help is worse than none. On synthetic calls 95 % are read at 7 dB in the 100 Hz of a bit, 68 % at 6 dB and
32 % at 5 dB. A signal that fades to nothing every 5 s needs more: 82 % at 20 dB, 25 % at 15 dB. None of the 1080 calls
sent in that trial came out wrong. Crackles cost about half a decibel. Two minutes each of noise, a carrier, NAVTEX,
dots and random bits gave no call. No ship has been heard on the air with it yet.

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

Argos collects what buoys, weather stations and animals with a transmitter on their back measure. Its first generation of
transmitters (PTT-A2) sends the same kind of burst as a distress beacon on 401.61-401.69 MHz: 160 ms of bare carrier, then
400 bit/s in phase, 0.36 to 0.92 s in all, every 40 to 220 s. `beacon.rs` finds the bursts of both. `argos.rs` reads the
sync, the length (one to eight blocks of 32 bits) and the platform's number. No code protects a message, so it has to begin
with a bare carrier, have at most one wrong bit in its sync, a length whose parity is right, a number with no doubtful bit,
and end where its length says. The number is the first 20 bits: newer platforms have 28, but nothing in a message says so,
and the last eight then stand in its first block. What the blocks mean only the owner knows, so the app says how many bytes
came and how often. As with distress beacons, after a flash in the band the app records it whole, for 62 s. On synthetic
bursts all of 40 were read at 38 dBHz, 37 at 36 and 28 at 34, none with a wrong number. Nobody has tried it on a
transmitter from the air yet, and the later generations (Argos-3 at 4800 bit/s, Argos-4, Kinéis) are not read.

Distress beacons have a second transmitter for rescuers who are near: on 121.5 MHz, some on 243 MHz, a carrier in AM with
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

`app/src/synop.ts` finds the weather reports in such a text: those of land stations (FM 12 SYNOP, after `AAXX`) and of ships
(FM 13 SHIP, after `BBXX`), in groups of five digits. The code is defined in WMO-No. 306; what the groups mean was taken from
Wikipedia's account of it and an example in fldigi's help, not from the manual itself. It reads the temperature, dew point or
humidity, wind, pressure at sea level, cloud, visibility and the weather itself. Teletype has no check, so a report is dropped
when one of its first groups is garbled, or two of the later ones, and when the groups are out of order or say what can't be,
such as a dew point above the temperature. A single garbled group is left out. A ship says where it is, to a tenth of a
degree, and goes on the map. A land station gives only its number, and the app has no table of their places, so it is listed
with its number and, where the range of numbers leaves no doubt, its country. These ranges are from memory, not checked
against the WMO's list. Reports were only tried on made-up ones, sent and read as teletype too.

Morse is a tone that comes and goes, and most of it is sent by hand. `morse.rs` listens to the same sound as `rtty.rs`, to
up to six stations in it, each with its own tone and speed (6 to 46 words a minute). It doesn't cut the tone into pieces
and look them up: it looks for the text that explains all of it best, a path through the letters of the code (ITU-R
M.1677-1) in steps of a sixth of a dot, where every dot, dash and silence may be somewhat longer or shorter than it should
be. A dash is measured whole, with its phase, so a station may be weaker than an ear can follow. How strong a station is
comes from the moments around, so a fade to a quarter in five seconds costs nothing.

The code has no parity, and any tone that comes and goes can be cut into letters: T, E, M and O above all. So a station has
to prove itself before anything is written: ten letters whose dots and dashes keep to their lengths, or four from a
machine, which keeps to them exactly, silence between them, and hardly any tone two units long, which other data has as
often as one. A hand's text also has to be two fifths dots: the notes of something that sounded like music on long waves
were nearly all dashes. On synthetic signals sent by a steady hand at 12 to 20 words a minute, 96 letters in a hundred
are right with the station 6 dB under the noise in 3 kHz, and about 90 at 10 dB under it. A machine at 40 words a minute
is read as well at 6 dB under the noise and not at all at 10 dB under it. An uneven hand costs more: at 28 words a
minute the first seconds are lost already at 0 dB. Noise, a voice, a carrier, and tones and pairs of tones keyed at
random gave no letters. Public recordings of short waves had two stations: five seconds of a general call at about 46
words a minute, and a weak one at about 15, whose letters can't all be right.

The International Beacon Project (NCDXF and IARU) has eighteen beacons around the world that take turns on five
frequencies, ten seconds each: a call sign at 22 words a minute, then four tones of a second, at 100 W, 10 W, 1 W and
0.1 W. A tone longer than a dash is written as —. The text is that of one frequency, so the beacons stand in it one under
another.

PSK31 is how radio amateurs type to each other: 31.25 symbols a second, where a 0 turns the phase round and a 1 leaves it.
The tone gets weaker before each turn and stronger after it, so a station takes no more than 60 Hz, and many fit in the
sideband of one dial. The letters have codes of 1 to 10 bits, the common ones the short ones (Varicode), and two zeros
between them. PSK63 is the same at twice the speed. The code is by Peter Martinez, G3PLX; the ARRL has it on its pages,
where I and p share one code, a slip: p is 111111. QPSK31, which corrects errors, isn't read.

`psk31.rs` listens to the same sound. The square of a station's signal has a steady tone, which gives its place to a
hundredth of a hertz. The phase comes from sixteen symbols on both sides of the one that is read, the time from how strong
the signal is a quarter, half and three quarters of the way to the next, and the filter takes out what a symbol shares with
its neighbours. Like the others, a station has to prove itself: its symbols lie on two points, it is weaker between them,
and some turn round. That the letters exist proves little, because nearly every code is one: where the phase turns by
chance, one letter in four is a space and one in eight an e. So each letter counts for how much likelier it is in text than
by chance, and together they have to be a million times likelier, which takes ten to twenty letters; they aren't lost. A
naval station on 45.9 kHz, whose data turned into e and spaces, showed that this is needed. A letter that isn't clear is
written as \*. On synthetic signals every letter of PSK31 is right with the station 11 dB under the noise in 3 kHz, 96 in a
hundred at 13 dB and 81 at 15 dB; PSK63 has every letter at 6 dB and 97 in a hundred at 10 dB. A station is read beside
one 25 dB stronger and 80 Hz away, and while it drifts by two hertz in ten seconds or fades. No real station has been heard
yet.

MFSK carries text on one tone at a time out of sixteen, with a code that corrects errors and spreads them. MFSK16 has
15.625 tones a second, as many hertz apart, and MFSK32, 64 and 128 are the same two, four and eight times as fast and as
wide. The specification is by Murray Greenman, ZL1BPU, and Nino Porcino, IZ8BLY; what fldigi added to it, the faster
ones and pictures, has no document that was found, so the numbers are from fldigi's source and none of its code is used.
Radio amateurs use MFSK in single sideband, and Shortwave Radiogram, a weekly programme, sends it as the sound of
ordinary stations in AM. The frequencies that the app offers for it are from a list without a date, except for 9265 kHz
(WINB), which wasn't confirmed anywhere, and stations change them with the season. They only save the search: any
station played in AM, USB or LSB is read.

`mfsk.rs` looks where one of sixteen tones is stronger than the others together would be by chance, in each of the four
spacings, and reads the best two places of each. How well the bits agree with the code says whether it is one: 1 in a clear
signal, 0.7 in noise. Before anything is written it has to stay above 0.9 for 160 bits, with the strength spread over at
least six tones and letters that look like text, as with PSK31. The last twelve seconds are kept, so nothing is lost
meanwhile. RSID, a burst that names the mode, isn't read, because the code already does it. A picture is announced in the
text (`Pic:120x90C;`) and then is one tone whose pitch is the brightness, line after line, three times a line in colour, at 8,
4 or 2 samples a pixel. Nothing in it keeps the time, so the clock of the station comes from the text before it, and one that
breaks off ends where its tone does. Pictures are kept with those of SSTV.

All of this was checked on synthetic signals only, never on a real station. In noise measured in 3 kHz, every letter was
right down to -14 dB in MFSK16, -10 dB in MFSK32, -8 dB in MFSK64 and -4 dB in MFSK128, and 2 dB lower most of them in MFSK32
and in half of the runs in MFSK128. The tests also fade a station for eight seconds, broadcast a programme with a colour
picture in AM through a radio whose clock drifts, and play voices, tunes, Morse, ALE and random tones, which give nothing.

ALE (automatic link establishment, MIL-STD-188-141, appendix A) is how stations of short waves find each other without an
operator: one calls another by its address on one channel after another until it answers, and says its own address now and
then, so that the others know where it is heard. Coast guards, armies, aid organisations and radio amateurs use it; the
channels of the amateurs' HFN net are from hflink.com, whose list is of 2019. Eight tones 250 Hz apart from 750 Hz up,
125 a second, carry three bits each. A word is a kind and three characters, a Golay code makes 48 bits of its 24, and with
one more it is sent three times in a row, 0.392 s for all. Later generations of ALE aren't read.

`ale.rs` listens to the same sound, up to 125 Hz off the dial. The Golay code alone finds something in every third word of
noise, so a word has to be there in its tones: 29 of the 49 have to be exactly those that it would be sent with, where
noise has 14 and never had more than 25, and a transmission needs two words in step. A steady tone looks the same three
times over too, so what has one tone 33 times or more is no word. Each transmission is a line in the words of the standard:
`TO Q1TEST, THIS IS Q0TEST`, and `THIS WAS` when the station wants no answer. A \* stands where a part is missing, also when
the end of an address couldn't be read. When a fade takes that end away altogether nothing shows it, and the address is
short. A message to one station or a group is only mentioned; one to everybody (`@?@`, `@@?`) is written down. On synthetic
signals 99 transmissions in a hundred are right with the station 8 dB under the noise in 3 kHz and 60 at 9 dB; with fades of
16 dB every three seconds it takes 3 to 6 dB above the noise. The example of the Golay code in the standard (figure A-8) has
other check bits than the rows that it adds up; the matrix and the polynomial agree with each other, and the decoder keeps
to them. No real station has been heard yet.

Radio amateurs reach other continents with a few watts by sending slowly and with a strong code. FT8 is a message of 77
bits in 13 s, eight tones 6.25 Hz apart, an LDPC code and a CRC of 14 bits; everybody on a band is within 3 kHz, one
beside the other, and takes turns by the clock, four times a minute. FT4 is the same message and code in 5 s, on four
tones 20.8 Hz apart, eight times a minute, for contests. WSPR is a beacon: 50 bits in 111 s within 6 Hz, four tones, a
convolutional code of 32 stages. All are described by their authors: FT8 and FT4 in QEX of July 2020, WSPR in the source
of WSJT-X, whose table of frequencies is used here too. For WSPR on 60 m no source gave one, so it isn't there.

`ft8.rs` and `wspr.rs` look for a beginning at any moment, so the clock of the computer may be wrong: it only says when
to look for WSPR first. Once somebody was read, the turns are known. What was read is taken away from the stream, and
what it covered is looked for again. A word that belief propagation doesn't find is looked for among those nearest to
what came (`osd.rs`), which is also how WSPR is read. WSPR has no CRC, so a word has to be much nearer than chance would
bring it, and its message has to make sense. On synthetic signals, against the noise in 2500 Hz as amateurs give it, FT8
is read every time at -20 dB, in three of four cases at -21 dB and in one of five at -22 dB; WSPR every time at -30 dB,
in four of five cases at -31 dB. FT4 is read every time at -15 dB and in two of three cases at -17 dB. Ten minutes of
noise gave no false FT8 or FT4, and eight hours no false WSPR.

JS8 is a chat with the signal of FT8 and the code that FT8 had at first, at four speeds: a message takes as many
transmissions of 4 to 25 s as it needs. Stations send heartbeats by themselves and answer each other's with how well they
heard them, so one says a lot about who hears whom. The decoder reads heartbeats, calls to everybody, commands with their
numbers and text by letters, and puts a message together by its frequency and time. Text can also come as the numbers of
words in a dictionary of 262,144, which the app doesn't have (6 MB): such a part is only marked with "…". What is said to
one station is only mentioned, and so are messages left with a station for somebody; text to everybody or to a group is
written down. The generator of the code follows from its checks and is the one that FT8 had then. On synthetic signals all
are read at -19 dB and three in four at -21 dB; at the slow speed at -23 and -24 dB, at the fast one at -18 and -19 dB, at
the turbo one at -15 and -16 dB. Eighty minutes of noise gave nothing false. No real one was heard yet.

A call sign too long for the message of FT8 is sent as a hash, and the app shows it once it has heard the whole one. The country
comes from the ITU's series (`callsigns.ts`), so it says who gave the call sign, and nothing for a station at sea. The
place is the middle of a locator's square, about 100 km wide. The monitor goes from band to band, 20 m first, and stays
on each for one whole transmission of WSPR, two minutes by the computer's clock, or stays on the band that was chosen. A
transmission is longer than the captures of recognition, so only the monitor finds them. FT8 was checked on synthetic
signals and on one public recording made for DRM, which held 20 messages of 13 stations on 20 m. FT4, of which it held
nothing, and WSPR, for which the recordings here are too short, were checked on synthetic signals only. Nobody has tried
any of them live yet.

SSTV sends a picture as one tone, from 1500 Hz for black to 2300 Hz for white, line by line, with a pulse of 1200 Hz in
each. `sstv.rs` has the modes of the Dayton Paper by J. L. Barber (N7CXI) and of the SSTV Handbook by M. Bruchanov
(OK2MNM): Martin, Scottie, Robot 36 and 72, Wraase SC2-180, Pasokon, PD and MMSSTV's MP. A picture is found by its header,
which names the mode, or by its pulses when the radio came late: no two modes have the same interval and length of them. The
pulses keep the time, so that a sender's clock may be 0.1 % off, and in single sideband they give the dial, to 10 Hz. A
pixel is the pitch around it, over the longer a time the more noise there is.

On synthetic signals a whole picture is received down to -3 dB against the noise in 2500 Hz in single sideband, and down to
3 dB in the 12.5 kHz of an FM channel. Six hours of noise gave no picture, nor did 328 channels of the voice and data
recordings here. The monitor goes from band to band, 2 m first, 15 s on each, and stays while a picture is coming. In
recognition, a second and a half of an FM channel is enough for the modes with a line in less than 0.38 s, and for some of
the slower ones; single sideband is left to the monitor.

A few small satellites send pictures too, most of them on 437 MHz, where their speed moves the carrier by up to 11 kHz: more
than a voice channel has room for. So a channel listened to for a satellite is 48 kHz wide at first, and a filter as wide as
FM needs goes after the place with the most power. On synthetic passes, one rising over the horizon and one overhead
(150 Hz a second), the picture comes whole at 9 dB in 12.5 kHz.

It was checked on six public recordings of SatNOGS from December 2026, turned from sound back into FM, with and without
Doppler. Four of them have five pictures of three satellites (UmKA-1, Luca, SakhaCube-Cholbon), all in Robot 36, and all
five were found with their headers; in the clearest one the satellite's name and call sign can be read. The other two, for
SONATE-2 and QMR-KWT 2, have only a carrier. The pictures showed what synthetic passes hadn't: a satellite that tumbles is gone for up to 18 s in the middle of a
picture. So one with a header waits 20 s for its pulses to come back where its lines are, a pixel is as wide as the noise
around its line asks for, not the noise in the whole picture, and rows of noise alone have no colour. Nobody has received
one live with the app yet.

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
Above Wi-Fi's channels (5895-5905 MHz) the channel gets a capture of its own at 10 MS/s for half a second; below, the
20 MS/s captures of Wi-Fi read it too, and higher up those for C-V2X. `v2x.rs` takes broadcast data frames with LLC/SNAP and reads either
GeoNetworking (ITS-G5, Europe and most of the world) or WSMP (DSRC, North America), through the IEEE 1609.2 wrapper,
which signs a message but does not hide it. Under GeoNetworking and BTP comes ETSI's message in unaligned PER: a CAM
says what kind of station sent it, a DENM what it warns of (roadworks, a stopped vehicle, an emergency vehicle
coming), a traffic light sends its phases (SPaT) and the map of its crossing (MAP). Under WSMP comes an SAE J2735
message (BSM, SPaT, MAP...). Both kinds of message say where the vehicle is, how fast it goes and which way, and the app
shows the last of it that a capture heard, never a trail. The station ID and MAC address are pseudonyms that change
every few minutes, and they don't leave `v2x.rs`, so a vehicle is not told from the one of an earlier capture. It has
been checked on synthetic packets only, with noise, a frequency offset and clock drift: no recording here has one.

In North America and China the same messages go by C-V2X: LTE's sidelink between the cars themselves, with no base
station (3GPP Release 14, mode 4), as a rule in one channel of 20 MHz at 5915 MHz. Everything from 5905 to 5925 MHz is
therefore captured at once, at 20 MS/s for 0.3 s, and tried for 802.11p first and then with `cv2x.rs`. The cars keep time
by satellites, which a capture knows nothing of, so the subframes are found by their shape: thirteen cyclic prefixes
with silence around them. In each one the reference signal of the control channel is looked for from every subcarrier
up, which finds stations side by side in one subframe and takes 20 ppm of the radio's error (118 kHz) as it comes. The
control's CRC of 16 bits is the confirmation, and nothing is called C-V2X without it. It says how the data is coded and
seeds its scrambling and reference signals; the data (QPSK or 16QAM, turbo coded) has 24 bits of CRC and may come a
second time with other parity bits, which are then added to the first. A block sent twice counts once. The control is
taken to be right below its data, in subchannels of any size the standard has; pools that keep the two apart are not
read.

Under MAC, RLC and PDCP an octet says whose message it is: GeoNetworking, WSMP, or China's DSMP (YD/T 3707) with the
messages of T/CSAE 53 (BSM, MAP, RSM, SPaT, RSI), of which the type is read, and a BSM's position. A station whose data
is ciphered, or did not decode, still counts as one, with nothing else said of it. The layer 2 addresses are pseudonyms
as well and stay in `cv2x.rs`. On synthetic signals the control reads from about -1 dB in the station's own bandwidth,
QPSK at a rate of 0.6 from 3 dB, from -1 dB when it is sent twice, and 16QAM at 0.4 from 6 dB. Tried too: two cars in
one subframe that drive 200 km/h towards the listener and away, an echo, and clock drift. Noise, Wi-Fi, 802.11p and
LTE's downlink (FDD and TDD) give nothing. The reading stops after 600 packets, so that a full channel does not hold the
app up. No real C-V2X signal has been tried.
