# Aviation, satellites and radars

Part of [Decoders](../decoders.md), which says how to run the examples and what each decoder was checked on.

| Signal | Source | Example |
|---|---|---|
| ADS-B and Mode S on 1090 MHz: callsign, altitude, speed, position, emitter category, how good the position is (NACp) and the ADS-B version, the autopilot's selected altitude, heading and pressure setting, a declared emergency; from replies to radars the squawk, altitude, magnetic heading, air speeds, Mach number and bank; the codes of Mode A/C replies | `adsb.rs` | `adsb` |
| VDL Mode 2 on 136 MHz with ACARS messages | `vdl2.rs` | `vdl2 -- FILE.cs8 134 8e6` |
| ACARS on VHF, around 131.5 MHz | `acars.rs` | `acars -- FILE.cs8 131.5 2e6` |
| Air traffic services inside ACARS, whichever link carried it: position reports (ADS-C) and what controllers and pilots write (CPDLC) | `arinc622.rs` | `arinc622 -- "TEXT"` |
| HFDL on short waves, 2.8-22 MHz: ground stations, aircraft over oceans with their positions, ACARS messages | `hfdl.rs` | `hfdl -- FILE.cs8 13.31 384e3` |
| Inmarsat's Classic Aero around 1545 and 1546 MHz, from the satellite to aircraft: the satellite, ground stations, aircraft, ACARS messages | `aero.rs` | `aero -- FILE.cs8 1545.6 2e6` |
| VOR and ILS localizers: Morse identifier, radial, side of the course; ILS glide paths, markers and NDBs | `vor.rs` | `vor -- FILE.cs8 125000 332` |
| Radiosondes on 400-406 MHz: Vaisala RS41, Graw DFM, Meteomodem M10 and M20 | `sonde.rs` with `rs41.rs`, `dfm.rs`, `m10.rs` | `sonde -- FILE.cs8 403 2e6 402.7` |
| Radio amateurs' balloons with Horus Binary, mostly around 434 MHz | `sonde.rs` with `horus.rs` | `sonde -- FILE.cs8 434 2e6 434.2` |
| And those with a camera, which send Wenet, mostly around 440 MHz: pictures, place, texts | `sonde.rs` with `wenet.rs`, `ssdv.rs`, `jpeg.rs` | `wenet -- FILE.cs8 443 2.4e6 443.5` writes the pictures |
| ADS-L on 868.2, 868.4 and 869.525 MHz: gliders, light aircraft, drones | `adsl.rs` | `adsl -- FILE.cs8 868.9 2.4e6` |
| FANET on 868.2 MHz (920.8, 923.2 or 866.2 elsewhere): paragliders, hang gliders and weather stations | `lora.rs`, `lora_mac.rs` | `lora -- FILE.cs8 868.9 2.4e6` |
| AM voice: finds active carriers and tells speech from ATIS, empty carriers, single packets and FM | `am.rs` | `am -- --scan FILE.cs8 122 4.56e6` searches every busy channel |
| The whole airband at once (118–137 MHz in one stream of 20 MS/s): plays the channel somebody speaks on, and lists the channels heard | `airband.rs` | `airband -- FILE.cs8 127.5 20e6 [out.wav]` |
| UAT on 978 MHz (North America): aircraft, and the weather reports in the ground stations' uplinks | `uat.rs` with `rs.rs` | `uat -- FILE.cs8 978 4.56e6` |
| Meteor-M LRPT on 137.1 and 137.9 MHz: frames and instrument channels; the scanner's pictures while following a pass | `meteor.rs` with `psk.rs`, `ccsds.rs`, `rs.rs`, `msumr.rs` | `satellites -- FILE.cs8 137.5 2.28e6 137.9` |
| Weather satellites that stay over one place, on 1691-1694.1 MHz: the pictures and texts of GOES-R (HRIT) and the pictures of Elektro-L (LRIT); the names of what Elektro-L's HRIT and GK-2A send | `geosat.rs` with `ccsds.rs`, `rs.rs`, `xrit.rs`, `jpeg.rs`, `rice.rs`, `gif.rs`, `inflate.rs` | `geosat -- FILE.cs8 1694.1 2e6 1694.1 [DIR]` writes the pictures |
| Orbcomm on 137-138 MHz: the satellite's number and its packets | `orbcomm.rs` with `psk.rs` | `satellites -- FILE.cs8 137.5 2.28e6 137.25` |
| DME and TACAN on 962-1213 MHz: channel, X or Y, the VOR or ILS it is paired with, beacon replies or aircraft asking | `dme.rs` | `dme -- FILE.cs8 1044.75 4.56e6 1045` |
| Iridium's ring alerts on 1626.27 MHz: satellite, beams, height, how many pages | `iridium.rs` | `iridium -- FILE.cs8 1626 2.28e6 1626.27` |
| Navigation satellites: GPS, Galileo, BeiDou, QZSS and SBAS on 1575.42 MHz, BeiDou also on 1561.098, GLONASS on 1598-1605.4: which are in view, each with its C/N0 and Doppler, never a position | `gnss.rs` | `gnss -- FILE.cs8 1575.92 4.56e6` |
| Whether Galileo's satellites are the real ones (OSNMA) on 1575.42 MHz: the signatures of their orbits, clocks and time, never a position | `galileo.rs`, `osnma.rs` | `galileo -- FILE.cs8 1575.42 2.048e6` |
| GNSS jammers: a carrier sweeping across a satellite navigation band, its span and rhythm | `chirp.rs` | `features` |
| Pulse radars on 1030 MHz and in L, S and C band: pulses a second, stagger, width, the antenna's turn, the kind judged from these | `radar.rs` | `radar -- FILE.cs8 2.4e6 2800` |
| Radars that see beyond the horizon, on short waves: how wide they sweep and how often | `chirp.rs` | `features` |
| Meteors, by the echoes of the radar GRAVES on 143.050 MHz (Europe): when, how long, how strong | `trails.rs` | `trails -- FILE.cs8 143 240e3 143.05` |
| The line of hydrogen on 1420.406 MHz: the profile of its speeds in the direction of the antenna | `hydrogen.rs` | |

The whole airband goes through one transform of 16384 bins, from which each open channel is cut out, so ten of them cost
hardly more than one. A channel opens on its carrier: a line that holds most of the power around it, which VDL2 has not.
The sound is a quarter of a second late, to leave out what is no voice (ACARS, a carrier with nothing on it) and the noise
after the end. One channel plays until it falls silent for two seconds, and then the strongest one that is on. What never
stops (ATIS, VOLMET) and what was on before the start is listed but not played. Checked on synthetic voices only.

VDL2 covers all four European channels at once: coherent D8PSK, Reed-Solomon with erasures, AVLC frames and the ACARS
CRC. ACARS on VHF is the older link with the same messages: AM with 2400 bit/s MSK. The monitor listens to every channel
within 1 MHz of 131.5 MHz, and only messages with a good CRC count. It has been checked on synthetic messages only.

Over oceans no radar sees an aircraft, so it reports its position to the controllers by ACARS and talks to them in standard
phrases. Such a message is a row of hexadecimal digits with a CRC of its own (ARINC 622). ADS-C gives the position, height
and time, and what else the ground asked for: the next two points of the route, speed, wind and temperature. The aircraft
goes on the map. CPDLC of FANS-1/A is read out as the crew sees it, "CLIMB TO REACH FL380 BY 0941Z". A cleared route is not
read, it shows as "…", and neither is what comes after it. A message longer than one ACARS block fails its CRC and stays as
text. Checked on synthetic messages, and on eight from the documentation of libacars: the four published with what they say
came out the same.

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

Over oceans most messages go by satellite. Inmarsat's Classic Aero has channels at 600, 1200 and 10 500 bit/s that each
ground station keeps on the air for all aircraft (P channels), and `aero.rs` reads what they carry: ACARS messages, the
aircraft they are for and the stations' own announcements. Only this direction can be heard on the ground, because what
aircraft send comes down from the satellite in C band. Channels are where the operator put them, so the monitor takes
whatever in its stream is about as wide as one, and lets the two lines in its square, the unique word and the CRC of every
signal unit decide. The satellite is named by where it stands: the stations announce their channels, and the table of
satellites has one that begins on them. The longitude comes in steps of 1.5°. The names of five ground stations are known,
the others go by their number. Voice calls have channels of their own that nobody demodulates here, and the signal units
that set them up are passed over uncounted. Of other data than ACARS only the number of messages is kept.

A-BPSK and A-QPSK, the unique word, the interleaver, the scrambler, the convolutional code and the CRC were put together
from what is left of ICAO's Annex 10 (volume III, chapter 4, no longer in print) in open writing, and from JAERO's
constants. On synthetic signals with the tuning 2 kHz off, a drift of 5 Hz/s and a clock 60 ppm off every rate is read at
4 dB of energy per bit of the code over the noise density. On a calm carrier 93% of the signal units come through at 1 dB
and all at 3 dB (600 bit/s), 94% and all at 2 dB (1200 bit/s), 99% at 0 dB (10 500 bit/s). Twenty channels in 2 MS/s take
about a tenth of one core. On a recording of Inmarsat-C from the same satellites it stays silent, as it should, but no
recording of Aero itself was at hand and nobody has tried it on a radio yet. It takes an antenna for 1.5 GHz with an
amplifier, pointed at the satellite, as SafetyNET does.

A sonde's channel goes to all the decoders at once, because only the frames say who made it. What comes out is the same
for each: number, position, height, climb, drift and a rough landing spot, and the temperature and humidity of the air
around it (a DFM's humidity is not read). An RS41 sends its sensors' calibration in 51 pieces, so its first frames give
neither. A DFM spells its serial number over half a
minute, so until then the app says only that a DFM is there. All four have been checked on synthetic frames only.

Radio amateurs fly balloons of their own, and many of them send Horus Binary: four tones 270 Hz apart, 100 a second, so
a packet takes two to five seconds and gets through when nothing else would. `horus.rs` reads its three versions, which
all have a CRC-16 inside a Golay code. Versions 1 and 2 know a balloon by a number, and the list of who has which is on
the internet, where the app doesn't look; version 3 has the callsign itself. The balloon's place, height, speed,
temperature, satellites and battery go to the same map and list as the sondes', and what a packet leaves out, the climb
and the direction, comes from the one before it. A capture is too short for a whole packet, but not for its beginning,
40 known tones, so recognition says that a balloon is there and the monitor then reads who it is. The decoder gives the
published example packets of all three versions exactly, and reads 17 of 20 synthetic ones at 7 dB of energy a symbol
over the noise density, which is 13 dB below the noise of a 10 kHz channel. No recording of a real one was at hand.

Some of the same people's balloons carry a camera and send its pictures over Wenet: two tones and about 100 kbit/s on a
channel 200 kHz wide. `wenet.rs` reads both of its ways, 115.2 kBd (bytes from a serial port, with start and stop bits)
and 96 kBd (scrambled), through their LDPC code and CRC-16. A picture comes as SSDV: a JPEG cut into packets that each say
where in the picture they begin, so `ssdv.rs` draws what there is and a lost packet leaves a gap. It grows on the
balloon's card and on the Aviation screen, and stays with the visit. The packets of the balloon's receiver put it on the
sondes' map, and what the crew writes stands on its card. A balloon says its callsign only in its pictures, so one that
sends none for ten seconds goes by "?". What only the crew needs (orientation, the payloads beside the camera but for
their texts) is left out. A synthetic balloon comes through whole from 7 dB of energy a bit over the noise density,
25 kHz off its channel and with a clock 60 ppm off. The pictures were checked on ones the app coded itself, with JPEG's
tables from libjpeg; no recording of a real balloon was at hand.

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
pilot dialling a code passes through others. "Medical" alone raises none, as ambulance flights always send it. The
layouts were checked on published sample frames and on synthetic signals. The two recordings of 1090 MHz here have no
aircraft close enough, and give no false one.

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
fly. Three more kinds of beacon are AM on one carrier and are read from such captures too:

- The glide path of an ILS, on 329-335 MHz, sends 90 and 150 Hz that together modulate it to about 80%. ICAO pairs its
  channel with the localizer's, so when both were heard, the list says which ILS it belongs to (`navaids.ts`).
- The markers under an approach, on 75 MHz, key a tone that tells how far the runway is: 400 Hz the outer one, 1300 Hz
  the middle and 3000 Hz the inner. They send straight up, so on the ground they are heard only close by.
- Non-directional beacons (NDB), on 190-535 kHz, only key their name in Morse. A beacon that keys the carrier itself and
  not a tone is not read. Of the radios that sweep, HackRF Pro is the only one that gets that low; a recording works too.

These three were checked on synthetic signals only.

UAT is the second way American aircraft below 18,000 ft report themselves: binary CPFSK at 1.04 Mbit/s on 978 MHz.
`uat.rs` reads the short and long frames from aircraft, with Reed-Solomon (30,18) and (48,34), and the ground stations'
uplinks, six interleaved blocks of (92,72). Aircraft go on the card like ADS-B's: address, callsign, position, height,
speed. Of an uplink it reads the text reports (FIS-B product 413: METAR, TAF, winds aloft and the like) and keeps the
latest of each kind for each place, in the code that pilots read. Radar pictures and the traffic list are not read.
What frames say has been checked on the real ones that dump978 publishes, 704 uplinks with 224 reports and 439 frames
from aircraft; the way from the radio to a frame on synthetic signals only.
`rs.rs` is the Reed-Solomon code that UAT, ADS-L, Meteor and the geostationary weather satellites share.

The satellites of 137-138 MHz are heard only while they pass, for ten minutes or so, a few kHz off their channel. Meteor-M
sends LRPT: QPSK at 72,000 symbols/s, a convolutional code of rate 1/2, the CCSDS scrambler and four interleaved
Reed-Solomon (255,223) words in each frame. `meteor.rs` finds the carrier from the fourth power, tries the four ways
the bits can pair up, and counts frames whose four words held, and the instruments' channels (APIDs) in them. Its 80k
mode is not read. The code, the frames and the packets are the ones CCSDS gives all satellites, so they are in `ccsds.rs`
and `viterbi.rs`, for others too.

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

Other weather satellites stay over one place and send all day, but from 36,000 km: they take a dish of about a metre and
an amplifier with a filter for 1.69 GHz. At the end of 2026 these are GOES-19 and GOES-18 over the Americas and the
Pacific (HRIT on 1694.1 MHz), three Elektro-L from the Atlantic to the Pacific (LRIT and HRIT on 1691 MHz, a few minutes
at a time) and GK-2A over East Asia and Australia (LRIT on 1692.14 MHz). `geosat.rs` tells the four ways of sending
by their rate, a line in the power of the signal, and then by frames whose Reed-Solomon words held. Which satellite it is
comes from its frames and from the names of its files, never from the frequency. GOES passes on pictures of others, so the
one with the most files counts as the sender.

`xrit.rs` puts the files together from packets with a good CRC and reads their headers:

- GOES: the whole Earth, the United States and close-ups in the channels it sends, with Rice's compression (`rice.rs`),
  also the pictures it passes on from the other GOES and Himawari; the weather service's charts (GIF) and its texts
  (EMWIN). Reports of data collection platforms are only counted.
- Elektro-L: LRIT's pictures, JPEG in segments. HRIT's are coded with wavelets, which the decoder doesn't read, so only
  their names show.
- GK-2A: its files are encrypted, and KMA gives the keys to those who apply, not to everybody. The names of the files are
  in the clear, and nothing else is read.

A picture is drawn in grey as it was sent, line by line, and reduced to at most 2000 pixels a side as it comes: GOES's
whole Earth of 5424 is kept at 1808. The listener keeps the last twelve, and the app saves each one in the visit when it
ends, up to 30. The card has the files' names and the last 20 texts. In Chrome on an Apple laptop with other work on it, GOES
at 2 MS/s was read eight times faster than it came. All of this has been checked on synthetic signals only, with noise,
frequency offset, clock drift and a carrier that wanders. Nobody has tried it on a satellite, and the pictures' formats
follow the published descriptions, so a real file may still bring a surprise.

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

Anyone can send signals that pass for a navigation satellite's, and in some places somebody does. Since 2025 Galileo signs
what its satellites say (OSNMA), so theirs can be told from a fake. "Check the signatures" on the Aviation screen holds a
radio on 1575.42 MHz at 2.048 MS/s for that. `galileo.rs` looks for all 36 satellites in turn, a slice of the search every
tenth of a second, and follows up to ten that it finds: a loop for the carrier (third order, 8 Hz) and one for the code,
both on the pilot, while the data is read beside it. The pages of the message (I/NAV) have a convolutional code and a
CRC-24. `osnma.rs` takes the 40 bits of OSNMA from each:

- Tags are short codes over a satellite's orbit and clock (ADKD 0 and 12) or its time (ADKD 4), made with a secret key. A
  satellite sends six in half a minute, for itself and for others. The key follows half a minute later, for ADKD 12 five
  and a half minutes later.
- Each key is the hash of the next one, down to a root key. The root key is sent in 7 to 14 pieces with an ECDSA P-256
  signature, which is checked with Galileo's public key. That one is in the app, and so is the root of the Merkle tree
  which vouches for the next one when the satellites send it. A new one counts until the check ends: put it in
  `Trust::galileo` then, with its number and dates. `osnma.rs` says where both were taken from.

The satellites are called real when the orbit and clock of at least three passed, the root key's signature is right and
their time is within 15 s of the computer's. That takes two to three minutes under an open sky: a subframe with the data,
one with the tags, one with the key, and the pieces of the root key meanwhile. When only the time is wrong, it says so:
the computer's clock may be off, or somebody plays a recording. They are called not real only on evidence that came through
clearly, on pages with a right CRC: at least three wrong tags or keys in at least two subframes with not one right among
them, or a root key wrongly signed twice. Pages that got lost say nothing, and neither does anything while the message says
that OSNMA is being tested, renewed or not to be used. In between the answer is "not known", with how far it is.

What it doesn't tell: GPS, GLONASS and BeiDou sign nothing here, so a fake that leaves Galileo out stays unseen, and
somebody who receives the real satellites and sends them on at once passes. Hashes other than SHA-256, MACs other than
HMAC and keys of P-521 are in the specification but were never used, and are not read. No position is worked out: the
arrival of the codes stays inside each satellite's own loop, and the orbits are only hashed.

The message side reproduces the test vectors of the OSNMA Receiver Guidelines (their pages, tags, keys, signature and
Merkle tree) and the coding example of the signal's specification. The rest was checked on synthetic satellites with a
made-up operator, whose keys only the tests and the demo believe. Four satellites with a C/N0 of 38 dB-Hz or more lose
hardly a page, at 34 dB-Hz about a third of them, and both are told to be real within 170 s. At 32 dB-Hz none is found. They are
followed with a radio 3 ppm off that drifts by 26 Hz a second, and through a stream that breaks. No real satellite has been
heard with it yet.

A GNSS jammer sweeps a carrier over the satellites' band many thousand times a second, a sawtooth: tens of MHz in a
few microseconds, then back. `chirp.rs` follows the carrier's frequency from one sample to the next where it stands
over the noise, finds the drops of more than half the band it covers, and asks that they come at a steady rhythm
(three in four within 15% of the middle gap) and that the frequency between them falls on a line. The slope, the
rhythm and the span between them are the sweep. LoRa's chirps also sweep and fall back, but its symbols start
anywhere in the sweep, so its drops keep no rhythm. A sweep that crosses a satellite navigation signal (L1, E1, B1,
G1, L2, L5, E5, E6, B3) is a jammer: those bands are the satellites' alone everywhere. Elsewhere it is a frequency
sweep and no more. Both have been checked on synthetic signals only.

Radars on short waves reach thousands of kilometres by way of the ionosphere, and are heard as a buzz over 10 to 60 kHz of
a broadcasters' or amateurs' band. They sweep a carrier across that width 7 to 100 times a second. At that pace a narrow
channel smears the drop between two sweeps, and the signal arrives by several ways a millisecond apart, so its frequency
can't be followed as a jammer's is. `chirp.rs` finds instead that it comes again exactly after a period, and that the
signal times itself a moment earlier is a tone, which only a straight sweep gives. A radar that sweeps a few times a
second, such as those that measure sea currents, is too slow for the usual capture. Nothing in the sweep says whose radar
it is. Checked on synthetic sweeps only, with noise and an echo half as strong.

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

Hydrogen between the stars glows on 1420.406 MHz, moved up or down by how fast it comes or goes, and it is the easiest
thing beyond the solar system to hear. It is a hill in the noise, a few percent high with a directional antenna and an
amplifier, and lower than the slopes and ripples of the radio itself. So the radio listens for 2 s with the line 600 kHz
above the middle of its band, then for 2 s with the line as far below, and again: its own response is the same in both and
goes away in their ratio, as in radio telescopes (frequency switching). `hydrogen.rs` folds the two together, takes the
middle one of the 16 bins in each step of 2 km/s, so that a carrier doesn't count, and leaves out moments when a radar or
a phone is loud. It says it found hydrogen when a hill stands more than six times above the noise of the profile's empty
ends. The speeds are as seen from here, with the Earth's own motion in them (up to 30 km/s around the Sun, and the Sun's
20 km/s), because taking it out would need the place and direction of the antenna. Each session is kept with its profile,
since an antenna turned elsewhere sees other clouds. Checked on synthetic noise only, with a made-up response of the radio.
