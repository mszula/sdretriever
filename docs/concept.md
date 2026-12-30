# SDRetriever - concept: what transmits around me

This is the original concept, translated from Polish. It explains the decisions behind the project. Some parts
describe plans, or an older state of the app.

A note from the research done before building a web app for HackRF and RTL-SDR. The goal: instead of a classic SDR
(spectrum, turning the frequency knob, choosing a demodulator), a tool that sweeps the band on its own, recognises
signals, extracts information from them and lets you label them. Expert mode (spectrum, waterfall, settings) stays,
but as an extra for a specific signal, not as the starting point. As of 2026-12-03.

## Decisions

1. **A web app with no backend**, run locally on a Mac in Chrome. Radios over WebUSB, all DSP, decoders and the
   database in the browser. We serve only static files (Vite).
2. **HackRF and RTL-SDR**, both at once or each on its own.
3. **GPS with observations.**
4. **React + TypeScript** in the interface, **Rust → WASM** in DSP and decoders.
5. **Order:** first the "Around me" inventory, because that is what sets SDRetriever apart from other tools. The
   first full card type is FM + RDS: it gives a result quickly (station name, what is playing, listening) and tests
   the whole chain from the radio to the card.
6. **App code in this repo:** `app/` (React) and `dsp/` (a Rust crate). The first decoders were written in Python and
   then ported to Rust. They are not part of this repository.

## What already exists

Before the app there were numpy decoders tested on live signals (RDS, TETRA, LTE PCI, BLE, ADS-B, DECT, AM) and a band
survey with `hackrf_sweep` described by the Polish band plan. Python will not run in the browser, so we move the
decoders to Rust. The gain: the logic, the constants and the pitfalls are already worked out, and each port can be
checked by running the same recording through both versions.

On the market (as of December 2026):

- **BrowSDR** (hackrf.app, jLynx, AGPL-3.0) - HackRF and RTL-SDR over WebUSB, DSP in Rust/WASM in Web Workers,
  several VFOs at once, decoders for ADS-B, AIS, ACARS, RS41, BLE, DMR, part of rtl_433 rewritten in Rust, speech
  transcription with Whisper.
- **Antennaut** - browser + WebUSB, RTL-SDR and HackRF, decoders for ADS-B, AIS, APRS, ACARS, FT8, SSTV, POCSAG,
  RS41, 433/868, LoRa (Meshtastic, MeshCore).
- **OpenWebRX+** - a server with a web interface, more than ten decoders, background decoding.
- **SDR++, SDRangel** - classic desktop apps.
- The idea of automatic identification is not new: Michael Ossmann (creator of HackRF) talked about it at Black Hat
  2017 ("What's on the Wireless?"), but no tool for ordinary users came out of it.

Conclusion: decoders are a commodity today, and BrowSDR and Antennaut show that they can run in the browser at the
full HackRF rate. All these tools still work on the pattern "set a frequency, choose a mode". I found none that
makes an inventory of the transmitters around the user: one that searches on its own, recognises, remembers the
history and lets you label. This is the place for SDRetriever.

## Hardware limits

| | HackRF One | RTL-SDR (R820T/R828D) | Airspy R2 / Mini, HydraSDR RFOne | Airspy HF+ |
|---|---|---|---|---|
| Range | 1-6000 MHz (in practice from about 30 MHz) | 24-1766 MHz (V4: HF through a built-in converter) | 26-1800 MHz (at 2.5 MS/s the tuner's synthesiser gets no lower than 26.4) | 0.01-31 and 60-260 MHz |
| Bandwidth at once | up to 20 MHz | up to about 2.4 MHz | 10 MHz (Mini: 6 MHz) | up to about 0.9 MHz |
| Converter (ADC) | 8 bit, about 48 dB of dynamic range | 8 bit | 12 bit | 16 bit at the output |
| Sweep | hardware sweep mode, about 8 GHz/s, power only | none, only in software, retuning every 2 MHz or so | none, in software every 7.6 MHz or so | none, in software every 0.3-0.6 MHz |
| Role in SDRetriever | scout and wide captures | constant listener | second scout, and what RTL-SDR does (not tested on hardware) | shortwave and narrow signals (not tested on hardware) |

HackRF Pro does what a HackRF One does and receives from 0.1 MHz. Its first amplifier (LNA) has three gains, 0, 17 and
33 dB, where a One's has six. It needs firmware 2026.01.3 or newer, because older ones now and then deliver an inverted
spectrum. Nobody has tried it on hardware yet.

What follows from this:

1. **The scheduler is the core.** No radio hears everything at once, so the app divides the devices over time and
   between tasks. HackRF sweeps 1-6000 MHz and makes wide captures (LTE, DVB-T2, DAB, BLE, Wi-Fi). RTL-SDR handles
   what needs continuity: audio, ADS-B, 433/868, longer monitoring. You listen to a station on RTL-SDR while HackRF
   keeps scanning. With one device everything works, only one thing after another. The interface shows what each
   radio is doing right now.
2. **Memory instead of repeated analysis.** A sweep takes about 0.75 s for the whole band, but each recognition
   means a retune and a 0.2-2 s capture. With 500 detected signals a full analysis takes minutes, so we only
   confirm known signals, and new and changed ones go first.
3. **Automatic gain per band.** Overload produces false "transmitters", so there is a gain table instead
   of a slider.
4. **DC spike.** HackRF captures are made with the carrier shifted away from the centre, as in the current
   decoders.
5. **Wide signals at the limit.** DVB-T2 (8 MHz) fits with room to spare. A 20 MHz LTE carrier in 20 MS/s only just
   fits: PSS/SSS/MIB are in the middle 1.08 MHz, but a full SIB1 for 20 MHz carriers may not work.
6. **Shortwave.** HackRF is weak below about 30 MHz. If the RTL-SDR is a V4, HF moves to it (to check: whether the
   WebUSB library supports its converter).
7. **Clock error.** A crystal without temperature control is off by a few to a few dozen ppm, so the radio tunes
   beside the frequency asked for: 20 ppm is 18 kHz at 900 MHz. Transmitters whose frequency is exact measure it
   (`clock.ts`): a DAB ensemble that gave its FIC sits on its block's centre, a GSM cell whose SCH decoded on its
   200 kHz raster. Each radio keeps its last readings and the settings show their median. They are kept by the radio's
   USB ids and serial number, not by the order it was plugged in, so swapped sticks keep their own; identical sticks
   that share one serial (cheap RTL-SDRs) are told apart only by their place among the same ones.
   The median is made up for in the radio's worker, where the radio meets everything else: a radio off by e is asked
   for f / (1 + e) to be on f, and what it says about its frequencies is multiplied by (1 + e). A software sweep
   retunes so, a HackRF's sweep goes on over its own range and the assembler moves its blocks onto the true scale.
   Above the workers everything counts in true hertz, so two radios with different errors put a signal on one
   frequency, and channel rasters match. Each capture says which correction it was tuned with, and its reading adds
   that to what is left over: the readings stay the radio's whole error, which the correction never counts twice.
   Offsets within the samples stay on the radio's scale, e of the offset: 120 Hz at 10 MHz and 12 ppm. A
   fingerprint of the radio's own lines recorded before the clock was known is off by e of its frequency.

## Interface

Screens instead of demodulation modes:

- **Around me** (main screen). Cards of recognised sources grouped by category: radio, television, cellular,
  aviation, IoT, public services, amateur radio, satellites, unknown. A card says in plain words what it is and
  what it carries: "Radio Demo 100.0 MHz, playing: ...", "DAB+ ensemble 12A, 12 stations", "Play LTE mast, B20, PCI
  250", "Nexus weather sensor 433.92 MHz, 4.2°C", "Aircraft LOT3AB, FL350". On top of that, signal strength over
  time, first and last time heard, and how sure the recognition is.
- **Dial.** On top of every page, across the whole width: a 1-6000 MHz scale (logarithmic) with the live spectrum, a
  strip of the band plan and the names of what was recognised. Its glass is lit while a radio is connected, a red
  needle shows where the radio works, and a page of one group shows only its own bands. A click on a name opens its
  card.
- **Map.** Aircraft, radiosondes, ships, satellite passes, fixed transmitters from databases (LTE masts, FM and
  DVB-T transmitters) and **tracks from trips**: where a given signal was heard and how strong it was. Several
  points give a rough position of the transmitter.
- **Log.** A timeline of events: "14:02 new signal 433.92 MHz, temperature sensor", "14:05 Meteor-M N2-4 pass in
  12 min", "radiosonde from Legionowo 12 km from you".
- **Signal card (dossier).** What was recognised and why (hypotheses with reasons), decoded fields, a slice of
  spectrum and IQ, history, places of reception, a label and notes, a "listen" button.
- **Workshop.** Classic spectrum, waterfall, manual tuning, gains, IQ recording. It opens from a signal card,
  already tuned to that signal.
- **Flags and watched signals.** User labels feed a local fingerprint database, and "notify me when X appears"
  gives alerts (Notification API).

## How to recognise signals

By what a signal looks like and what can be decoded from it, not by its frequency. Band plans differ between
countries (FM in Japan from 76 MHz, OIRT 66–74 MHz, ISM 433 MHz in Europe and 915 MHz in the USA), and SDRetriever
should in the end work for everyone. Decision from 2026-12-03.

1. **Detection in the sweep.** The detector (`dsp/src/detector.rs`) gives candidates: range, peak, character
   (continuous, intermittent, bursts).
2. **IQ slice.** In pauses of the scan, the scheduler records short IQ around the candidates: narrow ones several
   at a time in 4.56 MS/s for 1.5 s, wide ones in 20 MS/s for 80 ms. The gain sets itself (target: RMS of about 20
   ADC levels, no clipping).
3. **Features** (`dsp/src/features.rs`): occupied bandwidth (99% of the power), spectral flatness, a carrier in the
   centre, the envelope (constant as in FM/FSK or varying as in OFDM/AM), bursts and their rhythm, OFDM from the
   cyclic prefix (the symbol time points straight at the standard: Wi-Fi 3.2 µs, LTE/NR 66.7 µs, DAB 1 ms, DVB-T/T2
   112–3584 µs, ISDB-T), the 19 kHz stereo pilot and RDS, FSK levels and rate. Read blind (`dsp/src/blind.rs`): the
   symbol rate and the modulation (BPSK, QPSK, π/4-DQPSK, 8PSK, 16-QAM, 2FSK, 4FSK, GMSK), with the constellation.
   The sweep's bins are tens of kHz wide, so a narrow signal is first found again near its target and measured in a
   channel of its own; one that no decoder places is shown there, as wide as it measured.
4. **Class with evidence** (`dsp/src/classify.rs`): class, family, confidence and a list of evidence as keys with
   numbers. The words for them are in `app/src/classes.ts`, so another language is a second table.
5. **Confirmation by a decoder.** A correct CRC or synchronisation is a certain recognition (RDS → a specific FM
   station; then PSS → LTE, BSCH → TETRA and so on).
   What a decoder read outweighs later guesses from looks for a week (`app/src/confirmed.ts`): most transmitters are
   silent for a while now and then, and others share their channel. Another decoder's answer replaces it at once. A
   raised `RECOGNITION_VERSION` judges the looks again, and that too leaves alone what a decoder read.
6. **The band plan as a hint.** Only in the details and for signals not checked yet, from the region chosen in the
   settings (for now Poland or off). We do not take the signal's name from it.
7. **External databases** (later): radio licences, BTSearch, FMLIST, SatNOGS DB, Signal Identification Wiki, also
   depending on the country.

On real signals (the `skany/korpus/` corpus, antenna in a poor spot): LTE at 813.5 MHz and the 945–951 MHz block
recognised by the 66.7 µs symbol (the Polish plan calls the second one "GSM/LTE 900"), at 2.4 GHz an OFDM signal
with DVB-T 8K parameters (probably a wireless camera or a video transmitter), no false OFDM in the aviation band.
Pitfalls that came up on the way: a periodic signal (an interference comb, a test tone) also matches the prefix, so
we check that the correlation disappears at 2·Tu; artefacts of HackRF USB transfers (about 412.8 µs) are not OFDM.

An ML classifier (e.g. models from TorchSig) only makes sense for unknown signals, later.

## Signals: what, with what, and how hard

The "Reference" column lists projects we take the algorithm from. In the browser each one has to be ported to Rust
or compiled to WASM (C/C++ through Emscripten). "Exists" means that SDRetriever has the decoder,
"easy" - there is a ready reference to port or compile, "medium" - something has to be written, "hard" - a lot of work
or hardware limits. Radio: H = HackRF, R = RTL-SDR.

| Signal | MHz | What can be extracted | Reference | Radio | Difficulty |
|---|---|---|---|---|---|
| FM + RDS | 87.5-108 | name, RadioText (what is playing), PI → transmitter, kinds of traffic messages (TMC), a public alarm, audio | our own (`rds.rs`, `tmc.rs`) | H R | exists |
| DAB+ | 174-240 | ensemble, stations, what is playing (DLS), slides, audio, public warnings (EWS) | welle.io (C++ → WASM) or our own; HE-AAC through WebCodecs to be checked | H | medium |
| DVB-T2 | 470-694 | channel, parameters (FFT, GI, pilots, IDs) and each PLP's modulation, code rate and bit rate from the L1 signalling; channel names only from decoding the PLPs | our own (`dvbt2.rs`, `dvb_fec.rs`), after EN 302 755; the PLPs following gr-dvbs2rx | H | L1 exists, checked on real multiplexes; PLPs hard |
| DVB-T | 174-230, 470-862 | mode, constellation, hierarchy, code rates, guard interval, cell ID, bit rate from the TPS; the programmes, live | our own (`dvbt.rs`, `dvbt_data.rs`, `ofdm.rs`), after EN 300 744; on an RTL-SDR the stick's demodulator (`rtl2832-dvbt.ts`) | H, R | exists, checked on synthetic signals and a made-up stick |
| ISDB-T | 174-216, 470-806 | layers (segments, modulation, code rate, interleaving), one-seg, emergency warning flag from the TMCC | our own (`isdbt.rs`, `ofdm.rs`), after ARIB STD-B31 | H | exists, checked on synthetic signals |
| ATSC 1.0 | 54-216, 470-608 | channel, from the field syncs and pilot; the channels' names and numbers from the data; the programmes, live | our own (`atsc.rs`, `atsc_data.rs`), after A/53 and A/65 | H | exists, checked on a real station |
| DTMB | 470-862 | channel and the kind of frame header; modulation, code rate and programmes from the data; the programmes, live | our own (`dtmb.rs`, `dtmb_data.rs`), after GB 20600 | H | exists, checked on real multiplexes |
| AM, shortwave | 0.5-30 | stations, audio | our own (`am.rs`) | R (V4) | hard because of hardware |
| CDR | 87.4-108.1 | the network's name, ID and frequencies, the programmes' IDs and how their audio is coded | our own (`cdr.rs`, `cdr_fec.rs`), after GY/T 268.1 and 268.2 | H R | exists, checked on a recording of one station, not live |
| HD Radio | 87.9-107.9 | the station's name, slogan and message, alerts, the programmes, artist and title | our own (`hdradio.rs`), with the constants of nrsc5 and gr-nrsc5 | H R | exists, checked on a recording of one station, not live |
| Time signals (DCF77, MSF, JJY, WWVB, ALS162, e-CzasPL, and EFR's DCF49, DCF39 and HGA22) | 0.04-0.225 | the date and time that set radio-controlled clocks, summer time, a change of it or a leap second to come | our own (`timecode.rs`, `efr.rs`), after what PTB, NPL, NICT, NIST, LNE-SYRTE and GUM publish, and K. Betke on EFR | Airspy HF+; HackRF Pro only from 0.129 | exists, all but JJY and WWVB checked on a recording, those on synthetic signals, not live |
| Aviation voice | 118-137 | active channels, ATIS, audio | our own (`am.rs`) | H R | exists |
| ADS-B, Mode S | 1090 | callsign, altitude, position → map; squawk, heading, air speeds and autopilot settings from replies to radars; Mode A/C codes (squawk or altitude) | our own (`adsb.rs`) | R H | exists; Mode A/C and the replies to radars checked on synthetic signals |
| ADS-L, FANET | 868.2, 868.4, 869.525 (FANET elsewhere 920.8, 923.2 or 866.2) | gliders, paragliders, light aircraft, drones: kind, position, height, climb; pilots' messages to everybody; weather stations | our own (`adsl.rs`, `lora_mac.rs`), after EASA's specification and fanet-stm32 | R H | exists, checked on synthetic signals |
| DME, TACAN | 962-1213 | channel, X or Y, the VOR or ILS it is paired with, beacon or aircraft, TACAN's bearing signal | our own (`dme.rs`), after ICAO Annex 10 | H R | exists, checked on synthetic signals |
| Pulse radars | 1030, 1215-1400, 2690-3100, 5600-5650 | pulses a second, stagger or jitter, width, the antenna's turn; kind judged from these (approach, marine, weather, secondary radar's modes) | our own (`radar.rs`) | H R (R to 1400) | exists, checked on synthetic signals |
| VOR, ILS | 108-118 | beacon ident (Morse), radial, that is the direction from the VOR to you; localizer: side of the approach centreline | our own (`vor.rs`) | H | exists |
| VDL2 | 136.725–136.975 | aircraft (ICAO, registration, flight), ground stations, ACARS messages | our own (`vdl2.rs`), modelled on dumpvdl2 and libacars | H | exists |
| ACARS (VHF) | 131.45-131.85 | messages from aircraft: registration, flight, text | our own (`acars.rs`) | R H | exists, checked on synthetic signals |
| HFDL | 2.85-22 | aircraft over oceans: position, flight, registration, ACARS messages; ground stations and their frequencies | our own (`hfdl.rs`), after ICAO Annex 10 | H, Airspy HF+ | exists, checked on recordings, not live |
| AIS | 161.975, 162.025 | ships → map (if there is water in range): name, kind, flag, course, destination; rescue beacons | our own (`ais.rs`) | R H | exists, checked on synthetic signals |
| Radiosondes | 400-406 | RS41, DFM, M10, M20: number, position, altitude, climb rate, drift, flight track, approximate landing, temperature and humidity | our own (`sonde.rs`, `rs41.rs`, `dfm.rs`, `m10.rs`), modelled on rs1729 | R H | exists, checked on synthetic signals |
| APRS | 144.800 | amateur radio stations, positions, weather | our own (`aprs.rs`), modelled on direwolf | H | exists |
| Analogue FM: amateur radio, PMR446, business radio, CB | 25-88, 136-174, 216-225, 380-512, 806-960, 1240-1300 | speech, the CTCSS tone or DCS code; audio by hand | our own (`nfm.rs`) | R H | exists, checked on synthetic signals and one real channel |
| POCSAG/FLEX pagers | 25-54, 66-88, 136-175, 400-512, 929-932 | protocol, speed, how many pages to how many receivers (no addresses or messages) | our own (`pocsag.rs`, `flex.rs`, `pager.rs`) | R H | exists, checked on synthetic signals |
| DSC | 156.525 (VHF channel 70) | ships and coast stations: who calls whom, category, working channel; place and time of a distress | our own (`dsc.rs`), after ITU-R M.493 | R H | exists, checked on synthetic signals |
| Distress beacons | 406.0-406.1 | EPIRB, ELT and PLB of COSPAS-SARSAT: test or alarm, country, MMSI, call sign, registration or ICAO address, number, what happened, position | our own (`sarsat.rs`), after C/S T.001 | R H | exists, checked on the specification's examples and synthetic signals |
| Homing signal of distress beacons | 121.5, 243 | that one is on the air | our own (`homing.rs`), after ITU-R M.690-3 | R H | exists, checked on synthetic signals |
| WWV, WWVH | 2.5, 5, 10, 15, 20, 25 | date and time, which station, UT1, while listening in AM | our own (`wwv.rs`), after NIST SP 432 | H, Airspy HF+; R only 25 | exists, checked on synthetic signals |
| Radioteletype (RTTY) | 0.147, 4.6-14.5, amateur bands | the text, while listening in USB, LSB or CW | our own (`rtty.rs`), after ITU-T S.1 | H from 1 MHz, Airspy HF+ | exists, checked on a real recording of long waves |
| ATIS on inland waterways | 156-162, on the channels where ships talk, Europe | which ship spoke: call sign, country, its name when AIS knows it, while listening | our own (`atis.rs`), after EN 300 698-1 | R H | exists, checked on the standard's example and synthetic signals |
| SAME (NOAA Weather Radio, Emergency Alert System) | 162.4-162.55 and broadcast stations, North America | what a warning is about, where and until when, while listening | our own (`same.rs`), after 47 CFR 11.31 | R H | exists, checked on synthetic signals |
| NAVTEX | 0.49, 0.518, 4.2095; safety information in the same form on 4.21-26.1 | what coast stations broadcast to all ships: navigational and weather warnings, forecasts, search and rescue, as text | our own (`navtex.rs`), after ITU-R M.476 and M.540 | Airspy HF+; HackRF Pro; HackRF One only from 4.2 | exists, checked on synthetic signals only |
| Radiofax (weather charts) | 2-22.6, 68 channels around the world | the charts that coast stations send to ships, line by line, as pictures | our own (`fax.rs`), after WMO-No. 386 and NOAA's list of schedules | H, Airspy HF+ | exists, checked on synthetic signals only |
| FT8 | on every amateur band from 1.84 to 1296 | radio amateurs across continents: call signs, locators, the messages of a contact | our own (`ft8.rs`, `ft8_fec.rs`, `ft8_message.rs`), after the authors' paper in QEX and WSJT-X | H, Airspy HF+; R from 24 | exists, checked on synthetic signals and one recording, not live |
| WSPR | on every amateur band from 0.136 to 1296 but 5.3 | radio amateurs' beacons: call sign, locator, power | our own (`wspr.rs`, `wspr_message.rs`), after WSJT-X | H, Airspy HF+; R from 24 | exists, checked on synthetic signals only |
| SSTV | 3.7, 7.0-7.2, 14.2, 21.3, 28.7, 144.5, 145.5, 145.8 (the space station), 433.4 | radio amateurs' pictures | our own (`sstv.rs`), after the Dayton Paper and the SSTV Handbook | R H, Airspy HF+ | exists, checked on synthetic signals only |
| Packet 9600 (G3RUH) | 144-148, 420-450 | AX.25 frames from nodes and satellites: who to whom, digipeaters, what beacons say | our own (`g3ruh.rs`, `aprs.rs`) | R H | exists, checked on synthetic signals |
| End-of-train devices | 457.9375 (North America) | unit number, brake pressure, motion, marker light, battery | our own (`eot.rs`) | R H | exists, checked on synthetic signals |
| UAT | 978 (North America) | aircraft like ADS-B's; weather reports from the ground stations | our own (`uat.rs`, `rs.rs`) | H R | exists, checked on synthetic signals |
| Orbcomm | 137.2-137.8 | satellite number, packets | our own (`orbcomm.rs`, `psk.rs`) | R H | exists, checked on synthetic signals |
| ISM 433/868 | 433.92, 868 | weather sensors, remotes, TPMS, alarms (over 200 protocols) | rtl_433 (C99, no official WASM) | R H | medium |
| LoRa, LoRaWAN, Meshtastic, MeshCore, LoRa APRS | 433, 868, 915 (Meshtastic 869.525 in Europe, LoRa APRS 433.775) | chirp detection, SF/BW; LoRaWAN headers; Meshtastic and MeshCore: nodes, hardware, battery, positions, texts on the public channels; LoRa APRS: stations, positions, weather | our own (`lora.rs`, `lora_mac.rs`, `aprs.rs`) | R H | exists |
| wM-Bus | 868.95, 169.4 | meter number, maker, what it measures; the readings of meters that don't encrypt, and of Diehl/IZAR water meters (PRIOS), shown only locally or for your own meter | our own (`wmbus.rs`, `mbus.rs`) for modes T and C on 868.95 and mode N on 169.4, rtl_433 for mode S | R H | exists; mode N checked on synthetic signals |
| V2X: ITS-G5, DSRC | 5855-5925 | station types (car, bus, tram, roadside unit...), messages (CAM, DENM, SPaT, MAP, BSM), warnings, latest position and speed; no identities | our own (`v2x.rs`, `wifi_ofdm.rs`), after ETSI EN 302 636, EN 302 637 and SAE J2735 | H | exists, checked on synthetic signals |
| Drones (Remote ID) | 2400, 5000 | serial number, type, position, height, speed; the operator's place and registration | our own (`remote_id.rs`) from Wi-Fi beacons and Bluetooth LE | H | exists |
| LTE | 700-3800 | PCI, FDD or TDD; from MIB the bandwidth and antennas, from SIB1 the operator, TAC, eNodeB and sector → location of the mast; public warnings with their text | our own (`lte.rs`, `lte_cell.rs`, `lte_warnings.rs`, `turbo.rs`), modelled on srsRAN | H | exists |
| 5G NR | 600-3800, up to 5000 outside Europe | PCI and beam from the SSB block; from SIB1 the operator, TAC, cell, band and width | our own (`nr.rs`, `polar.rs`, `ldpc.rs`) | H | exists, checked on synthetic signals |
| NB-IoT | 460-2690, beside or inside LTE carriers | PCI, place of the carrier; from SIB1 the operator, TAC, eNodeB and sector | our own (`nbiot.rs`) | R H | exists |
| GSM, GSM-R | 900 (railways 918-925), 1800 | operator, LAC, CI, BSIC, neighbour channels, Cell Broadcast messages | our own (`gsm.rs`, `cbs.rs`), modelled on gr-gsm and osmocom | H | exists |
| TETRA | 380-395, 410-430 | network, colour, LA | our own (`tetra.rs`) | H R | exists |
| MPT 1327 | 66-88, 136-225, 300-512, 806-960 | the system's number, the channels it sends calls to (no radio numbers, no audio) | our own (`mpt1327.rs`), the coding after sdrtrunk | R H | exists, checked on synthetic signals |
| DMR | 136-174, 400-480 | who transmits, colour code, groups, radio IDs (no audio) | our own (`dmr.rs`), modelled on dsd and MMDVM | H | exists |
| D-STAR, YSF, M17 | 144-146, 430-440, 1240-1300 | call signs, repeaters, who talks to whom, texts and positions (no audio) | our own (`dstar.rs`, `ysf.rs`, `m17.rs`) | R H | exists, checked on synthetic signals |
| P25 | 136-174, 380-512, 746-941 | network code, talkgroups, radio IDs, encryption (no audio) | our own (`p25.rs`) | R H | exists, checked on synthetic signals |
| dPMR, NXDN | 146-174, 410-470 | colour code or RAN, groups, radio IDs, encryption for NXDN (no audio) | our own (`dpmr.rs`, `nxdn.rs`), after ETSI's and the NXDN Forum's specifications | R H | exists, checked on synthetic signals |
| DECT | 1880-1900 | base stations, RFPI, manufacturer | our own (`dect.rs`) | H | exists |
| BLE | 2402-2480 | devices, manufacturer, Find My, what sensors measure | our own (`ble.rs`, `ble_sensors.rs`) | H | exists |
| Wi-Fi | 2400, 5000 | networks (SSID from beacons), channels, occupancy | gr-ieee802-11 | H | medium |
| Z-Wave | 865-869, 908-926 | networks (home ID), number of devices; what devices say without encryption, shown only locally or for your own network | our own (`zwave.rs`, `zwave_data.rs`) | R H | exists, checked on synthetic signals |
| Sigfox | 865-869, 902.2, 920.8-923.3 | devices (number), messages, whether they wait for a reply; the bytes shown only locally or for your own device | our own (`sigfox.rs`), after the open specification renard | R H | exists, checked on synthetic signals and published frames |
| ExpressLRS | 423-438, 863-870, 902-928 | links between a remote control and a drone: version, rate, telemetry; never the number that pairs the two | our own (`elrs.rs`), after ExpressLRS's source | R H | exists, checked on synthetic signals; nothing on 2.4 GHz |
| Bluetooth Classic | 2402-2480 | connections: part of the address, channels, call, music or data (never the content) | our own (`btc.rs`) | H | exists |
| Zigbee, Thread | 2405-2480 | networks (PAN ID, name), channel, number of devices | our own (`wpan.rs`) | H | exists, checked on synthetic signals |
| Meteor-M LRPT | 137.1, 137.9 | frames and instrument channels; pictures of the Earth; when the next pass comes | our own (`meteor.rs`, `msumr.rs`, `psk.rs`, `rs.rs`), passes by `orbits.ts` from CelesTrak's elements | R H | exists, checked on synthetic signals; needs an antenna for 137 MHz, best a QFH |
| Meteors | 143.050 (the radar GRAVES, Europe) | echoes: when, how long, how strong; how many each hour | our own (`trails.rs`) | R H, Airspy HF+ | exists, checked on synthetic signals only |
| NOAA APT | 137 | nothing: the last one, NOAA-15, was switched off on 19.08.2025 | - | - | - |
| ISS, cubesats | 145.8, 435-438 | SSTV, APRS, FM voice with the Doppler shift taken out; telemetry still to come | our own (`passes.ts`) | R H | passes, APRS and voice exist |
| Iridium | 1616-1626.5 | ring alerts: satellite, beams, height; pages counted (no phone identities or beam positions) | our own (`iridium.rs`), modelled on gr-iridium and iridium-toolkit | H R | exists, checked on synthetic signals; patch antenna |
| Inmarsat-C | 1537.1, 1537.7, 1541.45 | what satellites broadcast to ships on the open sea (SafetyNET): navigational and weather warnings, forecasts, search and rescue, as text | our own (`inmarsat.rs`), after the IMO's SafetyNET manual and open decoders | R H | exists, checked on synthetic signals only; needs an amplified antenna for 1.5 GHz |
| GPS, Galileo, BeiDou, GLONASS, QZSS, SBAS | 1575.42, 1561.098, 1598-1605.4 | the satellites in view and how well each is heard (never a position) | our own (`gnss.rs`), after IS-GPS-200, Galileo's OS SIS ICD and the other systems' specifications | H R | exists, checked on synthetic signals; an active antenna needs power |
| GNSS jammers | 1164-1300, 1559-1610 | a sweep across a satellite navigation band: its span and rhythm | our own (`chirp.rs`) | H R | exists, checked on synthetic signals |
| Unknown OOK/FSK | any | parameters, bits, comparison with fingerprints | our own analyser in the style of Universal Radio Hacker | H R | medium |

## Architecture

Everything in one Chrome tab, the heavy work in Web Workers:

```
Chrome, localhost (Vite)
 ├─ UI thread: React + TS, WebGL (spectrum, band map), MapLibre (map), Web Audio (sound)
 ├─ radio workers, one for each radio: WebUSB, the sweep, captures and sessions (radio-worker.ts, sessions.ts)
 │   ├─ HackRF sweeps on its own (hardware-radio.ts); our own driver based on libhackrf
 │   ├─ RTL-SDR, Airspy, HydraSDR and Airspy HF+ sweep by retuning (software-radio.ts), with a tuner for each;
 │   │  @jtarrio/webrtlsdr (RTL-SDR) and our own drivers based on libairspy and libairspyhf
 │   └─ a recording is a radio that hears one band (recording-radio.ts)
 ├─ coordinator: scheduler, candidate queue, assignment of tasks to radios
 ├─ DSP workers: signal detector, identifiers, decoders (Rust → WASM, one instance per worker)
 └─ storage: IndexedDB (emitters, observations, events, labels), OPFS (IQ slices in SigMF)
```

1. **WebUSB in workers.** Chrome exposes WebUSB in dedicated workers; permission for a device has to be given once
   in the window (`requestDevice`), then the worker opens it on its own. On a Mac no system driver takes over
   HackRF or RTL-SDR, so there is nothing to install. Only one program at a time can hold the device (BrowSDR,
   SDR++ and `hackrf_sweep` have to be closed).
2. **Sample flow.** HackRF at 20 MS/s is 40 MB/s. Between workers there are ring buffers on SharedArrayBuffer,
   which needs COOP/COEP headers (Vite will set them). BrowSDR shows that this throughput is achievable in Chrome.
3. **"Capture and analyse" instead of a continuous stream.** Recognition works on short pieces of IQ; a stream is
   needed only for listening and for continuous services. For listening we set the radio to a low sample rate
   (2-2.4 MS/s), so that we do not filter 20 MS/s in JS.
4. **DSP in Rust.** The `dsp/` crate with FFT (rustfft), filters, demodulators, the detector and decoders, compiled
   with wasm-bindgen to `wasm32-unknown-unknown` with SIMD (`+simd128`), the same way as BrowSDR and
   hackrf-sweep-webusb. Parallelism comes from several workers with separate WASM instances, without threads in
   WASM itself (those need nightly and complicate the build). TS stays in the interface, the scheduler and the USB
   drivers: WebUSB is a JS API, and a transfer ends with a copy of the buffer into WASM memory anyway. The same
   crate compiles natively, so `cargo test` runs the decoders without a browser. Decoders in C (rtl_433, multimon-ng,
   rs1729, dsd-fme) are compiled with Emscripten into separate modules instead of being rewritten.
5. **Decoder plugins.** Each one declares: which hypotheses it handles, what bandwidth, sample rate and capture
   time it needs, which radio is suitable, which fields it returns and what the emitter's identity key looks like
   (FM: PI + frequency, LTE: EARFCN + PCI, TETRA: MCC/MNC + carrier + colour, ISM: model + ID, ADS-B: ICAO). Thanks
   to the key, the next observation goes to the same card instead of creating a new one.
6. **GPS.** The Geolocation API (on a Mac the position comes from Wi-Fi, accuracy of some tens of metres, needs
   permission) as the default source. For trips, a USB GPS receiver (NMEA) through Web Serial: more accurate and
   without internet. Each observation saves the position and its accuracy. Done (`gps.ts`, `nmea.ts`).
7. **Offline.** A PWA with a service worker, so it works in the field without a network. Static data (band plan,
   UKE databases) is in the package; the map background needs a network or a previously saved area.
8. **Export.** The database to JSON and recordings in SigMF, so that nothing is kept only in the browser. The JSON can
   be read back (`copy.ts`), in this browser or another. It only adds: of a signal known on both sides the state heard
   later stays, with what only the other knows. It may be somebody else's file, so what it holds is not trusted.
   A radio's worker keeps the last 20 seconds of a session's stream, 96 MB at most (`recent.ts`), so what was just heard
   can still become a recording. Recordings have a database of their own (`kept.ts`) and leave half of the browser's
   storage to the signals. On request the app also keeps one of each kind of signal from when it is first read
   (`kinds.ts`): without a position, and none of what carries words to a person.
9. **Playing recordings.** A file takes the place of all radios while it is open, so that what comes from it never mixes
   with the air: it has a visit of its own, no position, and says nothing about what went silent. It plays over and over
   at the speed it was recorded. The detector looks for what stands out of the noise, and a carrier that fills the
   recording has no noise beside it, so recognition also looks at all of the recording at once.

10. **Hour by hour.** Every ten seconds the sweep's result goes to the inventory. That is one look, and the visit counts
    them by the hour and the range (`hours.ts`), each signal the looks that heard it. So silence is told from an hour in
    which nobody listened, or in which the radio was busy with something else. A week is kept. Two visits are compared
    (`compare.ts`) only where both looked for at least a minute, by the rule the inventory knows a signal again by. When a
    Z-Wave network is on the air tells whether somebody is at home, so its hours are shown as its devices' readings are:
    in the local build, or to the owner.

## Risks

- **Only Chrome/Edge.** WebUSB and Web Serial do not work in Safari or Firefox.
- **The tab has to stay open.** Chrome throttles timers in background tabs. Work in workers and a separate PWA
  window should be enough, but the behaviour of USB transfers in the background has to be checked.
- **20 MS/s throughput through WebUSB and copies into WASM.** To be measured.
- **Toolchain.** Rust from Homebrew has only the `aarch64-apple-darwin` target; WASM needs rustup with the
  `wasm32-unknown-unknown` target and wasm-bindgen-cli (or wasm-pack). Emscripten from Homebrew is installed, but
  `emcc` ends with an error, to be fixed before the C modules.
- **Licences.** rtl_433 and multimon-ng are under GPL-2.0, BrowSDR under AGPL-3.0. This does not matter for private
  use; on publication the whole project would have to move to a compatible licence.
- **WebUSB library for HackRF.** For RTL-SDR one exists and is maintained (@jtarrio/webrtlsdr). For HackRF there
  are examples (hackrf-sweep-webusb, BrowSDR), but I have not checked the licence of the first, and the second is
  AGPL. Most likely we write our own thin driver: the libhackrf protocol is a dozen or so control requests and a
  bulk transfer.

## Legal scope

The rule: we fully decode public and broadcast systems (radio, TV, ADS-B, AIS, APRS, amateur radio, radiosondes,
weather satellites). From all other systems we read what they send in the clear or under a published key, the data
included: meter readings, sensors, the state of devices, positions, and texts sent to everybody. This is a decision from
2026-12-23. Before it, non-public systems (5G, LTE, NB-IoT, GSM, TETRA, DMR, P25, NXDN, dPMR, pagers, LoRaWAN, wM-Bus,
Bluetooth, Zigbee, Thread, Z-Wave) were read only to the level of open broadcast metadata. Where there was more in the
clear (Cell Broadcast on GSM and LTE, wM-Bus, Bluetooth sensors, Z-Wave, V2X) the decoders read it now; the rest encrypt what
they carry or carry only private traffic, and stay at that level.

What stays out: breaking encryption or using a key nobody published, voice calls, messages addressed to a person or a
closed group (pagers, SMS, the short data of radio networks, direct messages), and tracking people. That is what the
secrecy of communications protects, in Poland under the Electronic Communications Law (Prawo komunikacji
elektronicznej). What machines send in the clear is a grey area, which we chose to read; the rules differ between
countries. This is not legal advice.

The public channel of Meshtastic has a key that is public by design. From 2026-12-06 we read there what a node says about
itself (name, board, role, battery, sensor readings), and since 2026-12-23 also its position and the texts sent to the
whole channel. MeshCore's public channel, whose key is in the project's FAQ, is read the same way. The app keeps only the
last position of a node, so nobody's way can be followed. For private channels and messages to one node we stay with the
open header.

Wireless M-Bus meter readings, also from 2026-12-23. Diehl/IZAR water meters in the PRIOS format do not encrypt their
payload, only scramble it with a key published for years (wmbusmeters ships it), so anyone can read the volume on the
dial. A reading is still someone's consumption, and consumption shows when a home is empty, so we do not put every
neighbour's meter on screen. The decoder reads the two volume registers; the interface shows them only in the local
build (for the developer's own use) or, in the published build, for a meter the user has marked as their own. Every other
meter stays metadata only. The app has no server, so no reading leaves the machine that heard it in any case. Meters with
real encryption keep their readings. Meters that send the common format in the clear are read behind the same gate, and so
are Z-Wave devices and the Bluetooth sensors that tell whether somebody is at home. So are the bytes that Sigfox devices
send: nothing in them says whether they come from a meter, a door or a weather station.

Vehicles on 5.9 GHz say where they are ten times a second, under names that change every few minutes so that nobody can
be followed. We keep to that: the app shows the last position a capture heard and keeps neither names nor a trail.

## Sources

- [BrowSDR (GitHub)](https://github.com/jLynx/BrowSDR),
  [update with decoders (rtl-sdr.com)](https://www.rtl-sdr.com/browsdr-update-multi-sdr-support-limesdr-and-decoders-for-ads-b-ais-acars-rs41-rtl_433-ble-and-dmr/)
- [Antennaut (rtl-sdr.com)](https://www.rtl-sdr.com/antennaut-a-browser-based-rtl-sdr-and-hackrf-receiver-with-ads-b-ais-ft8-lora-and-more-decoders-built-in/)
- [OpenWebRX+ (GitHub)](https://github.com/luarvique/openwebrx)
- [Ossmann, "What's on the Wireless? Automating RF Signal Identification" (Black Hat 2017)](https://www.blackhat.com/docs/us-17/wednesday/us-17-Ossmann-Whats-On-The-Wireless-Automating-RF-Signal-Identification-wp.pdf)
- [@jtarrio/webrtlsdr](https://socket.dev/npm/package/@jtarrio/webrtlsdr),
  [hackrf-sweep-webusb](https://github.com/cho45/hackrf-sweep-webusb)
- [WebUSB in dedicated workers (Chromium)](https://groups.google.com/a/chromium.org/g/blink-dev/c/dKj0z6n6n5s/m/s7s7j5D0BQAJ),
  [WebUSB (Chrome Developers)](https://developer.chrome.com/docs/capabilities/usb)
- [TorchSig](https://github.com/torchdsp/torchsig),
  [Large Scale RF Signal Classification](https://arxiv.org/abs/2207.09918)
- [LTE-Cell-Scanner](https://awesome.ecosyste.ms/projects/github.com%2FJiaoXianjun%2FLTE-Cell-Scanner)
- [gr-dvbs2rx (DVB-S2/T2)](https://github.com/drmpeg/gr-dvbs2rx)
- [NOAA: the POES satellites are switched off](https://www.nesdis.noaa.gov/news/legacy-orbit-noaa-decommissions-the-poes-satellite-constellation),
  [Meteor-M N2-4 (WMO OSCAR)](https://space.oscar.wmo.int/satellites/view/meteor_m_n2_4)
- [meshtastic-sniffer](https://github.com/alphafox02/meshtastic-sniffer),
  [Meshtastic with GNU Radio (Jeff Geerling)](https://www.jeffgeerling.com/blog/2025/decoding-meshtastic-gnuradio-on-raspberry-pi/)
- [welle.io](https://github.com/albrechtl/welle.io)
