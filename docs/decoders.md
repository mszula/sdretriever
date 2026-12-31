# Decoders

Signal processing lives in `dsp/`, a Rust crate compiled to WASM for the app and natively for tests and examples. This
page lists what it reads, says what each decoder was checked on, and shows how to run them on a recording.

Recordings are cs8: interleaved signed 8-bit I and Q, as `hackrf_transfer` writes them. Run the examples from `dsp/`.
`FILE.cs8` is your recording. The numbers after it are usually the centre frequency in MHz and the sample rate, and the
comment at the top of each file in `dsp/examples/` lists the arguments.

```bash
cd dsp
cargo test --profile ci --lib
cargo run --release --example identify -- FILE.cs8 2280000 98000000 98250000 200000
```

`identify` runs the same path as the app: features, class, then the decoders that could confirm it. Its arguments are
the sample rate, the centre of the recording, the signal's frequency and its width, all in Hz.

How a signal is found, measured and told from others is in [decoders/recognition.md](decoders/recognition.md).

## What it reads

The radio column says which radio reaches the signal: H is HackRF, R is RTL-SDR. The last column says what a decoder has
been checked on:

- **air**: signals received by the author, live or from a recording made with SDRetriever's radios
- **recording**: somebody else's published recording of a real signal, but nothing live yet
- **synthetic**: only signals that the tests make, with noise, a frequency offset and clock drift

More than half are in the last group, mostly because the author's antenna hears none of them. If you receive one, tell
us in [an issue](https://github.com/mszula/sdretriever/issues), also when it works. When it doesn't, a recording helps
more than anything else, but it can show where you are and hold what others said, so read
[CONTRIBUTING.md](../CONTRIBUTING.md) before you share one.

### Broadcast

How each works: [decoders/broadcast.md](decoders/broadcast.md).

| Signal | MHz | What it gives | Code | Radio | Checked on |
|---|---|---|---|---|---|
| FM + RDS | 87.5-108 | name, RadioText (what is playing), PI → transmitter, kinds of traffic messages (TMC), a public alarm, audio | `rds.rs`, `tmc.rs` | H R | air; RadioText+, EON and the alarm synthetic |
| DAB+, DAB | 174-240 | ensemble, stations, what is playing, the pictures sent with it, sound, the transmitters heard, warnings to the public (EWS) | `dab.rs`, `dab_audio.rs`, `dab_warnings.rs`, `mot.rs`; the browser decodes the sound | H R | air, an ensemble's stations; sound, pictures, TII and warnings synthetic |
| DVB-T2 | 470-694 | channel and its parameters, each PLP's modulation, code rate and bit rate; the programmes, live, with teletext and subtitles, and their guide | `dvbt2.rs`, `dvbt2_data.rs`, `dvb_fec.rs`, after EN 302 755; the PLPs following gr-dvbs2rx | H | air, watched live too; two antennas (MISO) synthetic |
| DVB-T | 174-230, 470-862 | mode, constellation, hierarchy, code rates, guard interval, cell ID, bit rate from the TPS; the programmes, live, with teletext and subtitles, and their guide | `dvbt.rs`, `dvbt_data.rs`, `ofdm.rs`, after EN 300 744; on an RTL-SDR the stick's demodulator (`rtl2832-dvbt.ts`) | H, R | synthetic, and a made-up stick |
| DVB-S, DVB-S2 (up to about 15 MBd) | any: amateurs' 430-440, 1240-1300, 2300-2450, behind a satellite dish 740-750, 950-2150 | symbol rate, modulation, code rate, roll-off, bit rate; the programmes, live | `dvbs.rs`, `dvbs2.rs`, `dvb_fec.rs`, after EN 300 421 and EN 302 307-1 | H; R and Airspy up to 1.95 MHz wide | synthetic |
| ISDB-T | 174-216, 470-806 | layers (segments, modulation, code rate, interleaving), one-seg, emergency warning flag from the TMCC | `isdbt.rs`, `ofdm.rs`, after ARIB STD-B31 | H | synthetic |
| ATSC 1.0 | 54-216, 470-608 | channel, from the field syncs and pilot; the channels' names and numbers from the data; the programmes, live, with captions, and their guide | `atsc.rs`, `atsc_data.rs`, after A/53 and A/65 | H | recording |
| ATSC 3.0 | 54-216, 470-698 | channel, version, emergency wake-up, the frame: length, FFT size, guard interval, pilots | `atsc3.rs`, after A/321 and A/322 | H | synthetic |
| DTMB | 470-862 | channel and the kind of frame header; modulation, code rate and programmes from the data; the programmes, live, and their guide | `dtmb.rs`, `dtmb_data.rs`, after GB 20600 | H | recording |
| AM broadcasting | 0.15-26.1 | that it is a broadcaster; sound | `am.rs` | H, Airspy HF+ | recording |
| DRM | 0.15-26.1 | the services with their IDs, labels, language, programme type and audio coding, the sound and the text message | `drm.rs`, `drm_live.rs`, after ES 201 980 | H, Airspy HF+ | recording |
| CDR | 87.4-108.1 | the network's name, ID and frequencies, the programmes' IDs and how their audio is coded | `cdr.rs`, `cdr_fec.rs`, after GY/T 268.1 and 268.2 | H R | recording |
| HD Radio | 87.9-107.9 | the station's name, slogan and message, alerts, the programmes, artist and title; their sound | `hdradio.rs`, `hdc.rs`, with the constants of nrsc5 and gr-nrsc5 | H R | recording; the sound synthetic |
| Analogue TV | 47-862 | the lines, the colour system, broadcast TV's system; picture and sound | `video.rs`, `picture.rs` | H | recording; colour of NTSC synthetic |
| Time signals (DCF77, MSF, JJY, WWVB, ALS162, e-CzasPL, and EFR's DCF49, DCF39 and HGA22) | 0.04-0.225 | the date and time that set radio-controlled clocks, summer time, a change of it or a leap second to come | `timecode.rs`, `efr.rs`, after what PTB, NPL, NICT, NIST, LNE-SYRTE and GUM publish, and K. Betke on EFR | Airspy HF+; HackRF Pro only from 0.129 | recording; JJY and WWVB synthetic |
| WWV, WWVH | 2.5, 5, 10, 15, 20, 25 | date and time, which station, UT1, while listening in AM | `wwv.rs`, after NIST SP 432 | H, Airspy HF+; R only 25 | synthetic |

### Cellular

How each works: [decoders/cellular.md](decoders/cellular.md).

| Signal | MHz | What it gives | Code | Radio | Checked on |
|---|---|---|---|---|---|
| LTE | 420-470, 700-3800 | PCI, FDD or TDD; from MIB the bandwidth and antennas, from SIB1 the operator, TAC, eNodeB and sector → location of the mast; public warnings with their text | `lte.rs`, `lte_cell.rs`, `lte_warnings.rs`, `turbo.rs`, modelled on srsRAN | H | air; TDD and public warnings synthetic |
| 5G NR | 600-3800, up to 5000 outside Europe | PCI and beam from the SSB block; from SIB1 the operator, TAC, cell, band and width | `nr.rs`, `polar.rs`, `ldpc.rs` | H | air, one cell |
| NB-IoT | 460-2690, beside or inside LTE carriers | PCI, place of the carrier; from SIB1 the operator, TAC, eNodeB and sector | `nbiot.rs` | R H | air, beside an LTE carrier; elsewhere synthetic |
| UMTS (3G) | 730-960, 1475-1511, 1805-1990, 2110-2170, 2620-2690 | scrambling codes of the cells; operator, LAC, RAC, RNC and cell of the strongest | `umts.rs`, after TS 25.211 to 25.213 and 25.331 | H | synthetic |
| GSM, GSM-R | 900 (railways 918-925), 1800 | operator, LAC, CI, BSIC, neighbour channels, Cell Broadcast messages | `gsm.rs`, `cbs.rs`, modelled on gr-gsm and osmocom | H | air; GSM-R and Cell Broadcast synthetic |

### Wi-Fi and Bluetooth

How each works: [decoders/wifi-bluetooth.md](decoders/wifi-bluetooth.md).

| Signal | MHz | What it gives | Code | Radio | Checked on |
|---|---|---|---|---|---|
| Wi-Fi | 2400, 5000 | networks (SSID from beacons), security, channels | `wifi.rs`, `wifi_ofdm.rs` | H | air |
| BLE | 2402-2480 | devices, manufacturer, Find My, what sensors measure | `ble.rs`, `ble_sensors.rs` | H | air; most sensors on published or synthetic packets |
| BLE extended advertising, long range | 2402-2480 | public audio broadcasts (Auracast): name, encrypted or not, quality (never the sound); drones | `ble_ext.rs`, `ble_coded.rs` | H | synthetic; the long-range code on the specification's sample data |
| Bluetooth Classic | 2402-2480 | connections: part of the address, channels, call, music or data (never the content) | `btc.rs` | H | air; calls synthetic |
| Drones (Remote ID) | 2400, 5000 | serial number, type, position, height, speed; the operator's place and registration | `remote_id.rs` from Wi-Fi beacons and Bluetooth LE, long range too | H | synthetic |

### Aviation, satellites and radars

How each works: [decoders/aviation.md](decoders/aviation.md).

| Signal | MHz | What it gives | Code | Radio | Checked on |
|---|---|---|---|---|---|
| Aviation voice | 118-137 | active channels, ATIS, audio | `am.rs` | H R | synthetic |
| ADS-B, Mode S | 1090 | callsign, altitude, position → map; squawk, heading, air speeds and autopilot settings from replies to radars; Mode A/C codes (squawk or altitude) | `adsb.rs` | R H | air, one aircraft; Mode A/C and replies to radars synthetic |
| UAT | 978 (North America) | aircraft like ADS-B's; weather reports from the ground stations | `uat.rs`, `rs.rs` | H R | published frames; from the radio on synthetic |
| ADS-L, FANET | 868.2, 868.4, 869.525 (FANET elsewhere 920.8, 923.2 or 866.2) | gliders, paragliders, light aircraft, drones: kind, position, height, climb; pilots' messages to everybody; weather stations | `adsl.rs`, `lora_mac.rs`, after EASA's specification and fanet-stm32 | R H | synthetic |
| ACARS (VHF) | 131.45-131.85 | messages from aircraft: registration, flight, text | `acars.rs` | R H | synthetic |
| VDL2 | 136.725–136.975 | aircraft (ICAO, registration, flight), ground stations, ACARS messages | `vdl2.rs`, modelled on dumpvdl2 and libacars | H | air, two bursts |
| HFDL | 2.85-22 | aircraft over oceans: position, flight, registration, ACARS messages; ground stations and their frequencies | `hfdl.rs`, after ICAO Annex 10 | H, Airspy HF+ | recording |
| Inmarsat Aero (Classic) | 1545-1546.3 | the satellite, its ground stations and their channels, aircraft over oceans (ICAO, registration), ACARS messages to them | `aero.rs`, after ICAO Annex 10 and JAERO's constants | R H | synthetic; it takes an amplified antenna for 1.5 GHz |
| VOR, ILS | 108-118 | beacon ident (Morse), radial, that is the direction from the VOR to you; localizer: side of the approach centreline | `vor.rs` | H | synthetic |
| NDB, ILS glide path, markers | 0.19-0.535, 329-335, 75 | NDB: ident (Morse); glide path: the localizer it belongs to; marker: outer, middle or inner | `vor.rs`, after ICAO Annex 10 | H R; NDB: HackRF Pro | synthetic |
| DME, TACAN | 962-1213 | channel, X or Y, the VOR or ILS it is paired with, beacon or aircraft, TACAN's bearing signal | `dme.rs`, after ICAO Annex 10 | H R | synthetic |
| Pulse radars | 1030, 1215-1400, 2690-3100, 5600-5650 | pulses a second, stagger or jitter, width, the antenna's turn; kind judged from these (approach, marine, weather, secondary radar's modes) | `radar.rs` | H R (R to 1400) | synthetic |
| Over-the-horizon radars | 3-30 | the width of the sweep and how many a second | `chirp.rs` | R H, Airspy HF+ | synthetic |
| Meteors | 143.050 (the radar GRAVES, Europe) | echoes: when, how long, how strong; how many each hour | `trails.rs` | R H, Airspy HF+ | synthetic |
| Hydrogen of the Milky Way | 1420.4 | how much the noise of the sky rises at each speed of the gas, up to 150 km/s either way | `hydrogen.rs` | R H | synthetic |
| Amateurs' balloons | 144-148, 420-450, 902-928 | Horus Binary 1-3: number or callsign, position, altitude, speed, temperature, satellites, battery | `horus.rs`, `sonde.rs` | R H | synthetic, published packets |
| Amateurs' balloons with a camera | 144-148, 420-450, 902-928 | Wenet: SSDV pictures, position, altitude, speed, satellites, battery, the crew's texts | `wenet.rs`, `ssdv.rs`, `sonde.rs` | R H | synthetic |
| Radiosondes | 400-406 | RS41, DFM, M10, M20: number, position, altitude, climb rate, drift, flight track, approximate landing, temperature and humidity | `sonde.rs`, `rs41.rs`, `dfm.rs`, `m10.rs`, modelled on rs1729 | R H | synthetic |
| Meteor-M LRPT | 137.1, 137.9 | frames, instrument channels, pictures of the Earth; when the next pass comes | `meteor.rs`, `psk.rs`, `ccsds.rs`, `rs.rs`, `msumr.rs`; passes by `orbits.ts` from CelesTrak's elements | R H | synthetic |
| GOES-R HRIT, Elektro-L LRIT and HRIT, GK-2A LRIT (with a dish) | 1694.1, 1691, 1692.14 | the satellite and the names of its files; pictures of the Earth and texts of the weather service from GOES, pictures from Elektro-L's LRIT | `geosat.rs`, `xrit.rs`, `ccsds.rs`, after CGMS's, NOAA's, Roshydromet's and KMA's descriptions | H R | synthetic |
| Space station, SO-50, AO-91 | 145.825, 436.795, 145.96 | when they pass; the station's APRS, and what radio amateurs say through the other two, with the Doppler shift taken out | `passes.ts`, `aprs.rs` | R H | synthetic |
| Orbcomm | 137.2-137.8 | satellite number, packets | `orbcomm.rs`, `psk.rs` | R H | synthetic |
| Iridium | 1616-1626.5 | ring alerts: satellite, beams, height; pages counted (no phone identities or beam positions) | `iridium.rs`, modelled on gr-iridium and iridium-toolkit | H R | synthetic |
| GPS, Galileo, BeiDou, GLONASS, QZSS, SBAS | 1575.42, 1561.098, 1598-1605.4 | the satellites in view and how well each is heard (never a position) | `gnss.rs`, after IS-GPS-200, Galileo's OS SIS ICD and the other systems' specifications | H R | synthetic |
| Galileo's signatures (OSNMA) | 1575.42 | whether Galileo's satellites are the real ones: the signatures of their orbits, clocks and time, checked with Galileo's public key (never a position) | `galileo.rs`, `osnma.rs`, after Galileo's OS SIS ICD, OSNMA SIS ICD and OSNMA Receiver Guidelines | R H | synthetic, the guidelines' test vectors |
| GNSS jammers | 1164-1300, 1559-1610 | a sweep across a satellite navigation band: its span and rhythm | `chirp.rs` | H R | synthetic |

### Voice networks, ships and amateur radio

How each works: [decoders/voice-and-amateur.md](decoders/voice-and-amateur.md).

| Signal | MHz | What it gives | Code | Radio | Checked on |
|---|---|---|---|---|---|
| TETRA | 380-395, 410-430 | network, colour, LA | `tetra.rs` | H R | air |
| TETRAPOL | 66-88, 136-225, 300-512, 806-960 | country code, network, area, cell (no radio numbers, no audio) | `tetrapol.rs`, the coding after tetrapol-kit | R H | synthetic |
| DMR | 136-174, 400-480 | who transmits, colour code, groups, radio IDs (no audio) | `dmr.rs`, modelled on dsd and MMDVM | H | recording |
| P25 | 136-174, 380-512, 746-941 | network code, talkgroups, radio IDs, encryption (no audio) | `p25.rs` | R H | synthetic |
| dPMR, NXDN | 146-174, 410-470 | colour code or RAN, groups, radio IDs, encryption for NXDN (no audio) | `dpmr.rs`, `nxdn.rs`, after ETSI's and the NXDN Forum's specifications | R H | synthetic |
| R09 telegrams | 66-88, 136-225, 300-512 | buses and trams asking traffic lights for green: reporting point, line, run, destination, delay, priority | `r09.rs`, after the TLMS project | R H | synthetic |
| MPT 1327 | 66-88, 136-225, 300-512, 806-960 | the system's number, the channels it sends calls to (no radio numbers, no audio) | `mpt1327.rs`, the coding after sdrtrunk | R H | synthetic |
| D-STAR, YSF, M17 | 144-146, 430-440, 1240-1300 | call signs, repeaters, who talks to whom, texts and positions (no audio) | `dstar.rs`, `ysf.rs`, `m17.rs` | R H | synthetic |
| DECT | 1880-1900 | base stations, RFPI, manufacturer | `dect.rs` | H | synthetic |
| Analogue FM: amateur radio, PMR446, business radio, CB | 25-88, 136-174, 216-225, 380-512, 806-960, 1240-1300 | speech, the CTCSS tone or DCS code, selective calls by tones (which system, not for whom); audio by hand | `nfm.rs`, `selcall.rs` | R H | recording; selective calls synthetic |
| Voice in single sideband: radio amateurs, ships, aircraft | 1.6-30, amateur bands above | that somebody talks, which sideband, where to tune; audio by hand | `ssb.rs` | R H | recording |
| POCSAG/FLEX pagers | 25-54, 66-88, 136-175, 400-512, 929-932 | protocol, speed, how many pages to how many receivers (no addresses or messages) | `pocsag.rs`, `flex.rs`, `pager.rs` | R H | synthetic |
| End-of-train devices | 457.9375 (North America) | unit number, brake pressure, motion, marker light, battery | `eot.rs` | R H | synthetic |
| AIS | 161.975, 162.025 | ships → map (if there is water in range): name, kind, flag, course, destination; rescue beacons | `ais.rs` | R H | synthetic |
| DSC | 156.525 (VHF channel 70); 2.18-16.9 for distress, to 26.1 for other calls | ships and coast stations: who calls whom, category, working channel or frequencies; place, time and kind of a distress | `dsc.rs`, `dsc_live.rs`, after ITU-R M.493 and M.541 | R H, Airspy HF+; short waves H and Airspy HF+ | synthetic |
| ATIS on inland waterways | 156-162, on the channels where ships talk, Europe | which ship spoke: call sign, country, its name when AIS knows it, while listening | `atis.rs`, after EN 300 698-1 | R H | the standard's example |
| Distress beacons | 406.0-406.1 | EPIRB, ELT and PLB of COSPAS-SARSAT: test or alarm, country, MMSI, call sign, registration or ICAO address, number, what happened, position | `sarsat.rs`, after C/S T.001 | R H | the specification's examples |
| Argos | 401.61-401.69 | which buoys, weather stations and tagged animals report to satellites: number, how much, how often (not what they measured) | `argos.rs`, `beacon.rs`, after Telonics' manual of the ST-13 | R H | synthetic |
| Homing signal of distress beacons | 121.5, 243 | that one is on the air | `homing.rs`, after ITU-R M.690-3 | R H | synthetic |
| SAME (NOAA Weather Radio, Emergency Alert System) | 162.4-162.55 and broadcast stations, North America | what a warning is about, where and until when, while listening | `same.rs`, after 47 CFR 11.31 | R H | synthetic |
| NAVTEX | 0.49, 0.518, 4.2095; safety information in the same form on 4.21-26.1 | what coast stations broadcast to all ships: navigational and weather warnings, forecasts, search and rescue, as text | `navtex.rs`, after ITU-R M.476 and M.540 | Airspy HF+; HackRF Pro; HackRF One only from 4.2 | synthetic |
| SafetyNET over Inmarsat-C | 1537.1, 1537.7, 1541.45 | what satellites broadcast to ships on the open sea: navigational and weather warnings, forecasts, search and rescue, as text | `inmarsat.rs`, after the IMO's SafetyNET manual and open decoders | R H | recording; it takes an amplified antenna for 1.5 GHz |
| Radiofax (weather charts) | 2-22.6, 68 channels around the world | the charts that coast stations send to ships, line by line, as pictures | `fax.rs`, after WMO-No. 386 and NOAA's list of schedules | H, Airspy HF+ | synthetic |
| Radioteletype (RTTY) | 0.147, 4.6-14.5, amateur bands | the text, while listening in USB, LSB or CW, and the weather reports of stations and ships in it (made-up ones only so far) | `rtty.rs`, after ITU-T S.1; `synop.ts`, after Wikipedia on WMO-No. 306 | H from 1 MHz, Airspy HF+ | recording |
| Morse | amateur bands, beacons on 14.1, 18.11, 21.15, 24.93 and 28.2 | the text of up to six stations at once, their speed, while listening in USB, LSB or CW | `morse.rs`, after ITU-R M.1677-1 | R from 24, H from 1 MHz, Airspy HF+ | recording |
| PSK31, PSK63 | amateur bands, among others 3.58, 7.04, 7.07, 14.07, 21.07 and 28.12 | what radio amateurs type to each other, up to eight at once, while listening in USB or LSB | `psk31.rs`, after its author's description | R from 24, H from 1 MHz, Airspy HF+ | synthetic |
| MFSK16, 32, 64 and 128 | amateur bands; Shortwave Radiogram on 5.85, 7.78, 9.265, 9.955 and 15.77 | texts and the pictures in them: a programme broadcast in AM, and radio amateurs, while listening in AM, USB or LSB | `mfsk.rs`, after its authors' specification and fldigi | R from 24, H from 1 MHz, Airspy HF+ | synthetic |
| ALE (2G) | 2-30, among others 3.596, 7.102, 10.1455, 14.109, 18.106, 21.096, 24.926 and 28.146 | which station calls which and which says that it is there, messages to everybody, while listening in USB | `ale.rs`, after MIL-STD-188-141B | R from 24, H, Airspy HF+ | synthetic |
| FT8, FT4 | on every amateur band from 1.84 to 1296 (FT4 to 144) | radio amateurs across continents: call signs, locators, the messages of a contact | `ft8.rs`, `ft8_fec.rs`, `ft8_message.rs`, after the authors' paper in QEX and WSJT-X | H, Airspy HF+; R from 24 | recording; FT4 synthetic |
| JS8 | on every amateur band from 1.84 to 144 but 5.3 | radio amateurs' chat: call signs, locators, who hears whom and how well, text to everybody | `js8.rs` with `ft8.rs`, after JS8Call | H, Airspy HF+; R from 24 | synthetic |
| WSPR | on every amateur band from 0.136 to 1296 but 5.3 | radio amateurs' beacons: call sign, locator, power | `wspr.rs`, `wspr_message.rs`, after WSJT-X | H, Airspy HF+; R from 24 | synthetic |
| SSTV | 3.7, 7.0-7.2, 14.2, 21.3, 28.7, 144.5, 145.5, 145.8 (the space station), 433.4 | radio amateurs' pictures | `sstv.rs`, after the Dayton Paper and the SSTV Handbook | R H, Airspy HF+ | satellites' pictures in public recordings of SatNOGS, from their sound; the rest synthetic |
| APRS | 144.800 | amateur radio stations, positions, weather | `aprs.rs`, modelled on direwolf | H | synthetic |
| Packet 9600 (G3RUH) | 144-148, 420-450 | AX.25 frames from nodes and satellites: who to whom, digipeaters, what beacons say | `g3ruh.rs`, `aprs.rs` | R H | synthetic |

### Devices

How each works: [decoders/devices.md](decoders/devices.md).

| Signal | MHz | What it gives | Code | Radio | Checked on |
|---|---|---|---|---|---|
| Sensors, remotes, TPMS, alarms | 433.92, 868 and others | what over 200 protocols say | [rtl_433](https://github.com/merbanan/rtl_433), built to WebAssembly; `ism.rs` | R H | synthetic; rtl_433 itself is used all over the world |
| LoRa, LoRaWAN, Meshtastic, MeshCore, LoRa APRS | 433, 868, 915 (Meshtastic 869.525 in Europe, LoRa APRS 433.775) | chirp detection, SF/BW; LoRaWAN headers; Meshtastic and MeshCore: nodes, hardware, battery, positions, texts on the public channels; LoRa APRS: stations, positions, weather | `lora.rs`, `lora_mac.rs`, `aprs.rs` | R H | air, LoRaWAN; what the mesh networks and LoRa APRS say synthetic |
| wM-Bus | 868.95, 169.4 | meter number, maker, what it measures; the readings of meters that don't encrypt, and of Diehl/IZAR water meters (PRIOS), shown only locally or for your own meter | `wmbus.rs`, `mbus.rs` for modes T and C on 868.95 and mode N on 169.4, rtl_433 for mode S | R H | air; mode N synthetic |
| Zigbee, Thread | 2405-2480 | networks (PAN ID, name), channel, number of devices | `wpan.rs` | H | synthetic |
| Z-Wave | 865-869, 908-926 | networks (home ID), number of devices; what devices say without encryption, shown only locally or for your own network | `zwave.rs`, `zwave_data.rs` | R H | synthetic |
| Sigfox | 865-869, 902.2, 920.8-923.3 | devices (number), messages, whether they wait for a reply; the bytes shown only locally or for your own device | `sigfox.rs`, after the open specification renard | R H | published frames |
| ExpressLRS | 423-438, 863-870, 902-928 | links between a remote control and a drone: version, rate, telemetry; never the number that pairs the two | `elrs.rs`, after ExpressLRS's source | R H | synthetic |
| V2X: ITS-G5, DSRC, C-V2X | 5855-5925 | station types (car, bus, tram, roadside unit...), messages (CAM, DENM, SPaT, MAP, BSM), warnings, latest position and speed; no identities | `v2x.rs`, `wifi_ofdm.rs`, `cv2x.rs`, after ETSI EN 302 636, EN 302 637, SAE J2735, T/CSAE 53 and 3GPP TS 36.211-213 | H | synthetic |
| Video in FM: drones, wireless cameras, amateur TV | 900-5900 | the lines, the colour system; picture and sound | `video.rs`, `picture.rs` | H | recording |
| Unknown OOK and FSK | any | the pulses, their lengths and bits | rtl_433's pulse analyser, `blind.rs` | H R | synthetic |

### Not read

- **NOAA APT** on 137 MHz: the last of those satellites, NOAA-15, was switched off on 19 August 2025.
- The pictures of **GK-2A**, which are encrypted, and those of **Elektro-L's HRIT**, which are coded with wavelets.
- The programmes of **ATSC 3.0**, and the colour of SECAM.
- Voice calls, encrypted data and messages to a person: [concept.md](concept.md#legal-scope) says why.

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
so keep them out of the repository like the recordings. The tool runs what the app runs on a capture, and APRS. Not in
it: rtl_433, the pulse captures of radars, and what only a followed stream gives (DAB's sound, a TV picture, Meteor's
pictures).
