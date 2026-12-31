# Third-party notices

SDRetriever is licensed under [GPL-3.0-or-later](LICENSE). It also contains or is built with work by other people,
listed here with its licences.

## In this repository

### libairspy (BSD-3-Clause)

`app/src/radio/airspy.ts` speaks the USB protocol of the Airspy R2 and Mini. The request numbers and the gain tables
come from [airspyone_host](https://github.com/airspy/airspyone_host), `libairspy/src/airspy.c` and
`airspy_commands.h`. HydraSDR RFOne speaks the same protocol. What differs was read in its
[firmware](https://github.com/hydrasdr/rfone_fw); no code comes from there.

```text
Copyright (c) 2013, Michael Ossmann <mike@ossmann.com>
Copyright (c) 2012, Jared Boone <jared@sharebrained.com>
Copyright (c) 2014, Youssef Touil <youssef@airspy.com>
Copyright (c) 2014, Benjamin Vernoux <bvernoux@airspy.com>
Copyright (c) 2015, Ian Gilmour <ian@sdrsharp.com>

All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted
provided that the following conditions are met:

* Redistributions of source code must retain the above copyright notice, this list of conditions and
  the following disclaimer.
* Redistributions in binary form must reproduce the above copyright notice, this list of conditions
  and the following disclaimer in the documentation and/or other materials provided with the
  distribution.
* Neither the name of AirSpy nor the names of its contributors may be used to endorse or promote
  products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR
IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER
IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF
THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### libairspy's IQ converter (MIT)

`IqConverter` in the same file is a port of `libairspy/src/iqconverter_float.c`, with the filter from `filters.h`. It
follows the version of the file from 2018 (commit `871fcdc`), which is under the MIT licence. Later versions carry
other terms, so please don't update the port from them.

```text
Copyright (C) 2014, Youssef Touil <youssef@airspy.com>

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial
portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES
OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

### libairspyhf (BSD-3-Clause)

`app/src/radio/airspyhf.ts` speaks the USB protocol of the Airspy HF+. The request numbers and the tuning steps come
from [airspyhf](https://github.com/airspy/airspyhf), `libairspyhf/src/airspyhf.c`.

```text
Copyright (c) 2013-2023, Youssef Touil <youssef@airspy.com>
Copyright (c) 2013-2017, Ian Gilmour <ian@sdrsharp.com>
Copyright (c) 2013-2017, Benjamin Vernoux <bvernoux@airspy.com>
Copyright (c) 2013, Michael Ossmann <mike@ossmann.com>
Copyright (c) 2012, Jared Boone <jared@sharebrained.com>

All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted
provided that the following conditions are met:

* Redistributions of source code must retain the above copyright notice, this list of conditions and
  the following disclaimer.
* Redistributions in binary form must reproduce the above copyright notice, this list of conditions
  and the following disclaimer in the documentation and/or other materials provided with the
  distribution.
* Neither the name of Airspy HF+ nor the names of its contributors may be used to endorse or promote
  products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR
IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER
IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF
THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### librtlsdr (GPL-2.0-or-later)

The list of USB devices in `app/src/radio/rtlsdr-ids.ts` comes from `known_devices` in
[librtlsdr](https://gitea.osmocom.org/sdr/rtl-sdr), (c) 2012-2014 Steve Markgraf, (c) 2012 Dimitri Stolnikov. It is
used here under the GPL, version 3 or later.

The filters of the R820T tuner in `app/src/radio/rtl2832-dvbt.ts` come from its `tuner_r82xx.c`, (c) 2013 Mauro Carvalho
Chehab, (c) 2013 Steve Markgraf, under the same terms.

### Linux's drivers for the RTL2832 (GPL-2.0-or-later)

`app/src/radio/rtl2832-dvbt.ts` sets up the DVB-T demodulator of an RTL-SDR stick. The registers, their values and their
order come from [Linux](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git), `rtl2832.c`,
`rtl2832_priv.h` and `rtl2832_sdr.c`, (c) 2012 Thomas Mair, (c) 2012-2014 Antti Palosaari. They are used here under the
GPL, version 3 or later. Linux's driver for the tuner, `r820t.c`, is under version 2 only, so nothing comes from it.

### dump1090 (BSD-2-Clause)

The preamble test and the phase correction in `dsp/src/adsb.rs` follow `detectModeS`, `detectOutOfPhase` and
`applyPhaseCorrection` in [dump1090](https://github.com/antirez/dump1090).

```text
Copyright (C) 2012 by Salvatore Sanfilippo <antirez@gmail.com>

All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted
provided that the following conditions are met:

* Redistributions of source code must retain the above copyright notice, this list of conditions and
  the following disclaimer.
* Redistributions in binary form must reproduce the above copyright notice, this list of conditions
  and the following disclaimer in the documentation and/or other materials provided with the
  distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR
IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER
IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF
THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### FFmpeg (LGPL-2.1-or-later)

`dsp/src/avs.rs`, the decoder of AVS and AVS+ video, is a port of `libavcodec/cavs*.c` and its tables from
[FFmpeg](https://ffmpeg.org), (c) 2006 Stefan Gehrer and the FFmpeg developers. It is used here under the GPL, version 3
or later, as the LGPL allows. The code tables in `dsp/src/mpeg2.rs` were checked against FFmpeg's; no code comes from
there.

### dtmb-sdr (MIT)

The constants of GB 20600 in `dsp/src/dtmb_data.rs` (the vectors of the system information and the matrices of the LDPC
codes) come from [dtmb-sdr](https://github.com/ningzichun/dtmb-sdr). The receiver itself is written from scratch.

```text
Copyright (c) 2026 Ning

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial
portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES
OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## Downloaded and built

### rtl_433 (GPL-2.0-or-later)

`app/scripts/build-rtl433.sh` downloads [rtl_433](https://github.com/merbanan/rtl_433), release 25.12, by Benjamin
Larsson and contributors, and compiles it to WebAssembly without changes to its source. It is not stored in this
repository, but it is a part of the built app. Whoever publishes the app has to offer the source of rtl_433 too: the
release is at <https://github.com/merbanan/rtl_433/tree/25.12> and the script holds the exact build steps.

The compiler, [Emscripten](https://emscripten.org), adds its runtime and the C library
[musl](https://musl.libc.org) to the module, both under the MIT licence:
[LICENSES/Emscripten.txt](LICENSES/Emscripten.txt) and [LICENSES/musl.txt](LICENSES/musl.txt).

### Packages

| Package | Licence |
|---|---|
| [webrtlsdr](https://github.com/jtarrio/webrtlsdr) (`@jtarrio/webrtlsdr`), the RTL-SDR driver, (c) 2024-2026 Jacobo Tarrio Barreiro, (c) 2013 Google Inc. | [Apache-2.0](LICENSES/Apache-2.0.txt) |
| [React](https://react.dev) | MIT |
| [Leaflet](https://leafletjs.com) | BSD-2-Clause |
| [idb](https://github.com/jakearchibald/idb) | ISC |
| [Radio Canada](https://github.com/cbcrc/radiocanadafonts), the typeface, (c) 2017 The Radio-Canada Project Authors, through Fontsource | OFL-1.1 |
| [RustFFT](https://github.com/ejmahler/RustFFT), [Serde](https://serde.rs), [wasm-bindgen](https://github.com/wasm-bindgen/wasm-bindgen) and their dependencies | MIT or Apache-2.0, some only MIT |
| [Rust](https://www.rust-lang.org)'s standard library, (c) The Rust Project contributors | MIT or [Apache-2.0](LICENSES/Apache-2.0.txt) |

`npm run build` puts this file, the licences, and the licence texts of the Rust crates and of the packages in the main
bundle together in `app/dist/licences.txt`. Vite doesn't collect webrtlsdr's, because it runs in a worker with a bundle of
its own, so its licence is in `LICENSES/`. The crates are pinned in `dsp/Cargo.lock`, and `app/tools/crate-licences.ts`
takes their licences from their sources.

### Maps

The map background comes from [OpenStreetMap](https://www.openstreetmap.org/copyright), (c) OpenStreetMap
contributors, under the ODbL. It is loaded while the app runs and is not stored here.

### Orbits

The orbits of satellites come from [CelesTrak](https://celestrak.org), which takes them from the US Space Force's
catalogue. They are fetched while the app runs, once the user asks for the passes, and are not stored here. The satellites'
frequencies were checked in the [SatNOGS database](https://db.satnogs.org) of transmitters.

### Galileo's codes

`dsp/src/galileo_e1.bin` holds the E1-B and E1-C primary codes of the European GNSS (Galileo) Open Service, from annex C
of its [Signal-In-Space Interface Control Document](https://www.gsc-europa.eu/electronic-library/programme-reference-documents),
issue 2.3, (c) European Union 2026. They are used under the authorisation in its annex H. The European Union has not
approved or endorsed this project.

### Wenet's code

`dsp/src/wenet_ldpc.bin` holds the parity check matrix of the LDPC code of [Wenet](https://github.com/projecthorus/wenet)
by Project Horus, GPL-3.0, from its `H2064_516_sparse.h`.

## Protocols

The decoders are implementations of their own, written from the public specifications where there are any. These
projects showed how the protocols work in practice. Constants, bit orders and code tables were checked against them,
and where no specification is public, or it leaves a question open, they come from there:

- HackRF's USB protocol: [libhackrf](https://github.com/greatscottgadgets/hackrf)
- LTE: [srsRAN](https://github.com/srsran/srsRAN_4G)
- TETRA: [osmo-tetra](https://gitea.osmocom.org/tetra/osmo-tetra)
- GSM: [gr-gsm](https://github.com/ptrkrysik/gr-gsm) and libosmocore
- DECT: [gr-dect2](https://github.com/pavelyazev/gr-dect2)
- P25, NXDN, D-STAR and System Fusion: [MMDVM](https://github.com/g4klx/MMDVM),
  [MMDVMHost](https://github.com/g4klx/MMDVM-Host), [ircDDBGateway](https://github.com/g4klx/ircDDBGateway) and
  [YSFClients](https://github.com/g4klx/YSFClients) by Jonathan Naylor (G4KLX), GPL-2.0-or-later. The codes and the
  layout of P25, and the constants and the order of the fields of D-STAR, come from them. Also
  [op25](https://github.com/boatbod/op25) and [dsd-fme](https://github.com/lwvmobile/dsd-fme)
- dPMR: [dsd-fme](https://github.com/lwvmobile/dsd-fme) and [dsdcc](https://github.com/f4exb/dsdcc)
- M17: [libm17](https://github.com/M17-Project/libm17) and [dsd-fme](https://github.com/lwvmobile/dsd-fme)
- MPT 1327: [sdrtrunk](https://github.com/DSheirer/sdrtrunk)
- TETRAPOL: [tetrapol-kit](https://github.com/jswo/tetrapol-kit), GPL-2.0. The scrambling, the tables that spread the bits,
  the checks and the layout of the fields were learnt from it. None of its code is used.
- FLEX: [multimon-ng](https://github.com/EliasOenal/multimon-ng), `demod_flex.c`, GPL-3.0-or-later, (c) 2015 Craig
  Shelley, (c) 2024 Jason Lingohr. The modes, the sync, the fields and the interleaving come from it.
- Argos: Telonics' [manual of the ST-13](https://s.campbellsci.com/documents/us/manuals/st13.pdf) transmitter and a
  [thesis of the University of Porto](https://repositorio-aberto.up.pt/bitstream/10216/59266/1/000146273.pdf) on
  receiving it. The layout of a message comes from them.
- End-of-train devices: [PyEOT](https://github.com/ereuter/PyEOT) by Eric Reuter, GPL-3.0. The layout of the packets
  and their code come from it.
- Horus Binary: [horusdemodlib](https://github.com/projecthorus/horusdemodlib) by Project Horus, David Rowe and others,
  LGPL-2.1. The layout of the packets, the order of the bits and the tables come from it and its wiki.
- Wenet: [wenet](https://github.com/projecthorus/wenet) by Project Horus, GPL-3.0. The rates, the scrambling and the layout
  of the packets come from it and its wiki.
- SSDV: the UKHAS [guide to the format](https://ukhas.org.uk/doku.php?id=guides:ssdv) and
  [ssdv](https://codeberg.org/fsphil/ssdv) by Philip Heron, GPL-3.0-or-later. The order of the fields and the tables
  come from them.
- R09: [r09-receiver](https://github.com/tlm-solutions/r09-receiver) of the TLMS project. The synchronisation, the check and
  the order of the fields come from it.
- LoRa: [gr-lora_sdr](https://github.com/tapparelj/gr-lora_sdr)
- Meshtastic and MeshCore: the projects' own [firmware](https://github.com/meshtastic/firmware) and
  [documentation](https://github.com/meshcore-dev/MeshCore/tree/main/docs)
- FANET: the description of the protocol in [fanet-stm32](https://github.com/3s1d/fanet-stm32)
- ADS-L: [ogn-tracker](https://github.com/pjalocha/ogn-tracker), where the specification contradicts itself
- VDL2 and ACARS: [dumpvdl2](https://github.com/szpajder/dumpvdl2) and
  [libacars](https://github.com/szpajder/libacars)
- UAT: [dump978](https://github.com/mutability/dump978) by Oliver Jowett
- Drones' Remote ID: [opendroneid-core-c](https://github.com/opendroneid/opendroneid-core-c)
- APRS: [Dire Wolf](https://github.com/wb2osz/direwolf)
- FT8, FT4 and WSPR: [WSJT-X](https://github.com/WSJTX/wsjtx), GPL-3.0. The table of frequencies and the definition of
  WSPR come from it. Also [mfsk-core](https://docs.rs/mfsk-core) for FT4
- JS8: [JS8Call](https://github.com/js8call/js8call) by Jordan Sherer, KN4CRD, GPL-3.0-or-later. The checks of its code,
  the layout of its messages and the table of frequencies come from it.
- BeiDou, QZSS and SBAS: [PocketSDR](https://github.com/tomojitakasu/PocketSDR) and
  [GNSS-SDR](https://github.com/gnss-sdr/gnss-sdr)
- Iridium: [gr-iridium](https://github.com/muccc/gr-iridium) and
  [iridium-toolkit](https://github.com/muccc/iridium-toolkit). The layout of the frames comes from them.
- Orbcomm: [ORBCOMM-receiver](https://github.com/fbieberly/ORBCOMM-receiver) by Frank Bieberly, MIT. The layout of the
  packets comes from it.
- Meteor-M: [SatDump](https://github.com/SatDump/SatDump)
- GOES: [goestools](https://github.com/pietern/goestools) by Pieter Noordhuis. The numbers and the layout of the records
  that NOAA adds to its files come from it.
- ATSC 3.0: [gr-atsc3](https://github.com/drmpeg/gr-atsc3) by Ron Economos, GPL-3.0-or-later. The order of the steps
  behind L1-Basic and the tables of its codes and pilots come from it.
- HD Radio: [nrsc5](https://github.com/theori-io/nrsc5) and [gr-nrsc5](https://github.com/argilo/gr-nrsc5), both
  GPL-3.0-or-later. The interleavers, the polynomials and the layout of the messages come from them. How HDC differs from
  AAC comes from nrsc5's patch for [FAAD2](https://github.com/knik0/faad2), GPL-2.0-or-later.
- Bluetooth Classic: [libbtbb](https://github.com/greatscottgadgets/libbtbb)
- Wireless M-Bus: [wmbusmeters](https://github.com/wmbusmeters/wmbusmeters), GPL-3.0-or-later. The published keys of
  Diehl's and IZAR's meters, the list of makers and the telegrams in the tests come from it.
- Z-Wave: [rtl-zwave](https://github.com/andersesbensen/rtl-zwave), [waving-z](https://github.com/baol/waving-z) and
  [zwave-js](https://github.com/zwave-js/zwave-js)
- Sigfox: [renard](https://github.com/Jeija/renard-spec), a specification from reverse engineering
- ExpressLRS: [ExpressLRS](https://github.com/ExpressLRS/ExpressLRS), GPL-3.0. The packets, the rates and the channels
  come from its source.
- Radiosondes: [rs1729's decoders](https://github.com/rs1729/RS), also in
  [radiosonde_auto_rx](https://github.com/projecthorus/radiosonde_auto_rx), GPL-3.0. The constants of the RS41, the
  DFM, the M10 and the M20 come from them. Also [rdz_ttgo_sonde](https://github.com/dl9rdz/rdz_ttgo_sonde) and
  [sondedump](https://github.com/dbdexter-dev/sondedump)
- The orbits of satellites: [python-sgp4](https://github.com/brandon-rhodes/python-sgp4) and
  [Skyfield](https://github.com/skyfielders/python-skyfield). The app's results were compared with theirs.

The names of radios, services and networks belong to their owners. This project is not affiliated with any of them.
