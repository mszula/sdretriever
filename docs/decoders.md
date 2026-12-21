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

## Broadcast

| Signal | Source | Example |
|---|---|---|
| FM and RDS: name, RadioText, PI, alternative frequencies | `fm.rs`, `rds.rs` | `rds` |
| DAB: ensemble, stations and labels from the FIC, DAB+ and DAB audio frames | `dab.rs`, `dab_audio.rs` | `dab -- FILE.cs8`, `dab_listen -- FILE.cs8 SID out` (2.048 MS/s, centred on the block) |
| DVB-T2: the P1 symbol gives the FFT size, guard interval group and frame length | `dvbt2.rs` | `dvbt2` (64/7 MS/s, centred on the channel) |

DAB audio is decoded by the browser through WebCodecs. The crate only delivers the access units and Layer II frames.

## Cellular

| Signal | Source | Example |
|---|---|---|
| LTE carriers and cell IDs from PSS and SSS | `lte.rs` | `lte` |
| LTE MIB and SIB1: bandwidth, operator, TAC, cell, band | `lte_cell.rs`, `turbo.rs` | `lte_cell -- FILE.cs8 801 20e6 796` |
| 5G NR: cell ID and beam from the synchronisation block, then MIB and SIB1: operator, TAC, cell, band, width | `nr.rs`, `polar.rs`, `ldpc.rs` | `nr -- FILE.cs8 3650 20e6` |
| GSM broadcast carrier: BSIC, operator, LAC, cell, neighbours; GSM-R (the railways' network) the same way | `gsm.rs` | `gsm -- FILE.cs8 952.35 2166666.6667 952.8` |

LTE follows the path a phone takes: PSS and SSS, the PBCH, the PCFICH, the common PDCCH search space for SI-RNTI and the
PDSCH with a max-log-MAP turbo decoder. It handles 1, 2 and 4 antenna ports. When SIB1 does not fit in a capture, the
app records the carrier again, centred.

5G hides its synchronisation block anywhere in the carrier, on a raster of its own, so `nr.rs` searches the raster over
the whole capture: PSS, SSS, then the PBCH with a polar decoder. The MIB says where CORESET 0 is, a DCI there says where
SIB1 is, and SIB1 goes through an LDPC decoder. The app covers a wide block (up to 100 MHz) with several captures and
records the cell once more, centred. Many carriers work only beside an LTE cell and broadcast no SIB1: of those you see
the cell ID and the band. The decoder covers the bands below 7 GHz. So far it has run on synthetic cells only, not on a
real one.

GSM-R is GSM on channels 940-974 (918.2-925 MHz), which the standard sets aside for railways in every country, so the
channel alone tells the two apart once a cell has been read.

Operator, area and cell together can be looked up in public databases and show where a recording was made. Please don't
put real ones in issues or tests.

## Wi-Fi and Bluetooth

| Signal | Source | Example |
|---|---|---|
| 802.11b beacons (DSSS, 1 and 2 Mb/s) | `wifi.rs` | `wifi -- FILE.cs8 2437` (20 MS/s) |
| 802.11a/g beacons (OFDM, 6-54 Mb/s) | `wifi_ofdm.rs` | the same |
| Bluetooth LE advertisements | `ble.rs` | `ble -- FILE.cs8 2404 8e6 2402` |
| Drones' Remote ID (ASTM F3411): serial number, type, position, height, speed | `remote_id.rs` | the two above |

Drones put Remote ID in Wi-Fi beacons and in Bluetooth advertisements, and the app shows them with the aircraft. The
decoder skips the messages that say who the operator is and where they stand. It does not hear Remote ID sent as Wi-Fi
NAN or Bluetooth long range.

## Aviation

| Signal | Source | Example |
|---|---|---|
| ADS-B and Mode S on 1090 MHz: callsign, altitude, speed, position | `adsb.rs` | `adsb` |
| VDL Mode 2 on 136 MHz with ACARS messages | `vdl2.rs` | `vdl2 -- FILE.cs8 134 8e6` |
| ACARS on VHF, around 131.5 MHz | `acars.rs` | `acars -- FILE.cs8 131.5 2e6` |
| VOR and ILS localizers: Morse identifier, radial, side of the course | `vor.rs` | `vor` |
| Radiosondes on 400-406 MHz: Vaisala RS41, Graw DFM, Meteomodem M10 and M20 | `sonde.rs` with `rs41.rs`, `dfm.rs`, `m10.rs` | `sonde -- FILE.cs8 403 2e6 402.7` |
| AM voice: finds active carriers and tells speech from ATIS | `am.rs` | `am` |

VDL2 covers all four European channels at once: coherent D8PSK, Reed-Solomon with erasures, AVLC frames and the ACARS
CRC. ACARS on VHF is the older link with the same messages: AM with 2400 bit/s MSK. The monitor listens to every channel
within 1 MHz of 131.5 MHz, and only messages with a good CRC count. It has been checked on synthetic messages only.

A sonde's channel goes to all three decoders at once, because only the frames say who made it. What comes out is the same
for each: number, position, height, climb, drift and a rough landing spot. A DFM spells its serial number over half a
minute, so until then the app says only that a DFM is there. All four have been checked on synthetic frames only.

VOR and ILS need a 20 s capture of a narrow band, which the radio worker decimates from 2 MS/s to 125 kS/s on the
fly.

## Voice networks and amateur radio

| Signal | Source | Example |
|---|---|---|
| TETRA base stations: network, colour code, location area, carrier | `tetra.rs` | `tetra` |
| DECT base stations: RFPI and manufacturer | `dect.rs` | `dect` |
| DMR signalling: colour code, talkgroups, radio IDs, no audio | `dmr.rs` | `dmr -- --scan FILE.cs8 435 10e6` searches every busy channel |
| D-STAR, System Fusion (YSF) and P25 Phase 1: who talks to whom, no audio | `voice.rs` with `dstar.rs`, `ysf.rs`, `p25.rs` | `voice -- --scan FILE.cs8 435 10e6` searches every busy channel |
| APRS: positions (plain, compressed, Mic-E), objects, messages, weather | `aprs.rs` | `aprs -- FILE.cs8 144.5 2e6` |
| AIS: ships, shore stations and buoys on 161.975 and 162.025 MHz | `ais.rs` | `ais -- FILE.cs8 161.7 2e6` |

Digital voice has one monitor in the app, which looks for DMR, D-STAR, YSF and P25 at the same time: a card cannot tell
beforehand which of them a narrow channel carries. A mode counts only when its own check held (D-STAR's header CRC,
YSF's FICH, P25's network identifier, for DMR a checksum or bursts that keep its 30 ms rhythm), never by a sync pattern
alone. Of D-STAR and YSF, which only radio amateurs use, it shows call signs and repeaters. Of P25 it shows the open
signalling: network access code, talkgroup, radio ID and whether the call is encrypted. D-STAR, YSF and P25 have been
checked on synthetic signals only.

AIS is GMSK at 9600 bit/s in packets of 27 ms. `ais.rs` finds the start of a packet in the FM discriminator, then reads
the bits coherently, which takes about 2 dB less signal, and keeps only messages with a good CRC. The app listens to both
channels at once and keeps a list of ships: name, kind, flag, size, destination, position, course and speed. The flag
comes from the country digits of the MMSI. It has been checked on synthetic messages and on a published sentence, not on
a real recording.

## Devices

- 433/868 MHz sensors, remotes and meters go through [rtl_433](https://github.com/merbanan/rtl_433), built to WebAssembly
  by `app/scripts/build-rtl433.sh`. `ism.rs` prepares its input. Bursts that no decoder knows are described by
  rtl_433's pulse analyser.
- Utility meters on wireless M-Bus (EN 13757-4), modes T and C on 868.95 MHz: `wmbus.rs`, tried with
  `wmbus -- FILE.cs8 868.7 4.56e6`. It reads who the meter is (maker, number, what it measures) and whether it encrypts,
  and leaves the readings out. Mode S comes from rtl_433, and the app drops the readings there too.
- Zigbee and Thread in 2.4 GHz (IEEE 802.15.4): `wpan.rs`, tried with `wpan -- FILE.cs8 2472.5 20e6`. It reads the MAC
  headers and beacons, which go out in the clear: the network's number and name, its channel and how many devices talk.
  What the devices say is encrypted. The app searches Wi-Fi captures for it, and its monitor goes over the whole band
  20 MHz at a time. It has been checked on synthetic networks, and on real Wi-Fi and Bluetooth for false finds.
- Z-Wave below 1 GHz (ITU-T G.9959): `zwave.rs`, tried with `zwave -- FILE.cs8 868.7 4e6`. It knows the channels from
  published lists of the world's regions and all three data rates (9.6, 40 and 100 kbit/s), and reads the header of a
  frame, which goes out in the clear: the network's number (home ID) and which of its devices talk. The rest of the
  frame only goes into the checksum. Z-Wave Long Range is something else and is not read. It has been checked on
  synthetic frames only.
- LoRa: `lora.rs` finds and demodulates packets with SF7-SF12 at 62.5, 125, 250 and 500 kHz, and `lora_mac.rs` reads
  LoRaWAN, Meshtastic and MeshCore headers, the public Meshtastic channel and MeshCore's adverts (a node's name and
  type, not its coordinates). Radio amateurs' LoRa APRS goes on to `aprs.rs`: call sign, weather and comment, and only
  the fact that a station shares its position. Its packets take seconds, so the monitor joins the ones that its 6 s pieces
  cut in half. Try a recording with `lora -- FILE.cs8 869.5 4.56e6`. To measure its sensitivity:
  `cargo test --release lora::tests::sensitivity -- --ignored --nocapture`.

## Drivers without a browser

The WebUSB drivers also run in Node through the `usb` package, to check the hardware without the app. Run these in
`app/`:

```bash
node --experimental-strip-types tools/hackrf-probe.ts 10
node --experimental-strip-types tools/airspy-probe.ts
```

The Airspy one takes a start and end frequency in MHz, the number of sweeps and the gain in dB (or `agc`), and prints
the signals it finds.
