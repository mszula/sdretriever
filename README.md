<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/logo/logo-on-dark.svg">
    <img src="docs/logo/logo-on-light.svg" alt="SDRetriever" width="420">
  </picture>
</p>

<p align="center">Plug in an SDR, open a browser tab and see what transmits around you.</p>

<p align="center">
  <a href="https://sdretriever.dx9.eu"><b>sdretriever.dx9.eu</b></a> ·
  <a href="https://sdretriever.dx9.eu/app?demo">Demo, no radio needed</a> ·
  <a href="https://discord.dx9.eu/">Discord</a>
</p>

<p align="center">
  <a href="https://github.com/mszula/sdretriever/actions/workflows/ci.yml"><img src="https://github.com/mszula/sdretriever/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-GPL--3.0--or--later-blue" alt="Licence: GPL-3.0-or-later"></a>
</p>

SDRetriever sweeps the radio spectrum with a HackRF or an RTL-SDR, works out what each signal is, and decodes what it
says about itself: station names, aircraft, weather sensors, cell towers, Wi-Fi networks. You don't tune to a
frequency or pick a demodulator. It finds the signals and brings them to you, hence the dog.

Everything runs in the browser: the radio over WebUSB, the signal processing in Rust compiled to WebAssembly. There
is no server and no account, and what you receive stays on your computer.

![The home page in demo mode](docs/screenshot.png)

## Try it

Open <https://sdretriever.dx9.eu>, plug in a radio and press Scan. There is nothing to install.

You can look around without a radio. [The demo](https://sdretriever.dx9.eu/app?demo) runs the whole app on a synthetic
HackRF, in any modern browser, and "Open a recording" plays a file in place of a radio.

A real radio needs Chrome, Edge or another Chromium browser, as Firefox and Safari have no WebUSB. On macOS, where the
app has been tested, a radio works as soon as you plug it in. Linux needs a udev rule, and Windows a driver for an
RTL-SDR: [docs/setup.md](docs/setup.md) has the steps.

## Run it yourself

You need:

- Node 22 or newer
- [Rust](https://rustup.rs) with the WASM target: `rustup target add wasm32-unknown-unknown`
- `wasm-bindgen` in the version from `dsp/Cargo.lock`: `cargo install wasm-bindgen-cli --version 0.2.130`
- [Emscripten](https://emscripten.org/docs/getting_started/downloads.html), CMake and Python 3.10 or newer, to build
  rtl_433 (on macOS: `brew install emscripten cmake`)

```bash
git clone https://github.com/mszula/sdretriever.git
cd sdretriever/app
npm install
npm run dev
```

The first run takes a few minutes, because it downloads rtl_433 and compiles it to WebAssembly. Then open
<http://localhost:5180/app?demo> for the demo, or <http://localhost:5180> with a radio plugged in, and press Scan.

## Radios

| Radio | Range | What works |
|---|---|---|
| HackRF One | 1-6000 MHz, a full sweep in under a second | everything but what is below 1 MHz: the time signals, NAVTEX's own channels, and radio amateurs on 136 and 474 kHz |
| HackRF Pro | 0.1-6000 MHz, not tested on hardware yet | the same as HackRF One, the time signals from 129 to 225 kHz, NAVTEX on 490 and 518 kHz, and radio amateurs on 136 and 474 kHz. It needs firmware 2026.01.3 or newer: older ones now and then deliver an inverted spectrum |
| RTL-SDR with an R820T, R820T2, R860 or R828D tuner | 24-1766 MHz, a full sweep in about a minute; short waves too on a Blog V4, a Blog V3 or [with a converter](docs/setup.md#short-waves) | everything that fits in 2.4 MHz, so no 5G, LTE, Wi-Fi, Bluetooth, Zigbee or digital TV decoding |
| Airspy R2 and Mini | 26-1800 MHz, not tested on hardware yet | the same as RTL-SDR |
| HydraSDR RFOne | 26-1800 MHz, not tested on hardware yet | the same as RTL-SDR |
| Airspy HF+ | 10 kHz-31 MHz and 60-260 MHz, not tested on hardware yet | signals up to 0.4 MHz wide: FM and narrow radio, APRS, DMR, VDL2, HFDL, AIS, DSC, NAVTEX, weather charts, FT8, FT4, JS8 and WSPR, SSTV, time signals; no DAB, ACARS, aircraft or radiosondes |

A HackRF with a PortaPack that shows its own menu (Mayhem) is no radio to the browser. If yours is missing from the list,
close the list and the app offers to switch it to HackRF mode.

You can connect several radios at once. A task goes to whichever one is free and can do it, so an RTL-SDR can play a
station while the HackRF keeps scanning.

## What it recognises

| Group | Signals | What you see |
|---|---|---|
| Radio | FM with RDS, HD Radio, DAB and DAB+, AM, DRM, CDR, time signals on long waves (DCF77, MSF, JJY, WWVB, ALS162, e-CzasPL, DCF49, DCF39, HGA22) and short ones (WWV, WWVH) | station names, what is playing, live audio (not CDR's), the pictures of DAB stations, the warnings of North American stations in words (SAME), which DAB or FM station warns the public right now, the date and time that set radio-controlled clocks |
| TV | DVB-T2, DVB-T, DVB-S and DVB-S2 (radio amateurs, the space station, narrow satellite carriers), ISDB-T, ATSC 1.0 and 3.0, DTMB, analogue TV | channel and transmission parameters; DVB-T2's PLPs with their modulation and bit rate; the names of DVB-T, DVB-T2, DVB-S, DVB-S2, ATSC 1.0 and DTMB programmes, their picture and sound, live, with teletext and subtitles, switching channels across multiplexes, and what they show in the coming days (DVB-T on a HackRF or an RTL-SDR, DVB-S and DVB-S2 up to 1.95 MHz wide on any radio, the others on a HackRF); analogue TV live, in colour with sound on a HackRF, in black and white on an RTL-SDR |
| Cellular | 5G, LTE, NB-IoT, 3G (UMTS), GSM, GSM-R | operator, area and cell from what the tower broadcasts, and messages to everybody: public warnings on LTE and GSM, operators' notices on GSM |
| Wi-Fi and Bluetooth | 802.11a/b/g beacons, BLE advertisements with the extended and long-range ones, Bluetooth Classic | networks, channels, security, device makers, what sensors measure, connections nearby, the names of public audio broadcasts (Auracast) |
| Aviation | ADS-B with Mode A/C replies, UAT, ACARS on VHF, VDL2, HFDL and by satellite (Inmarsat Aero), VOR, ILS, DME, TACAN, RS41, DFM, M10 and M20 radiosondes, radio amateurs' balloons (Horus Binary, and pictures over Wenet), drones' Remote ID, ADS-L, FANET, AM voice, the weather satellites Meteor-M, GOES and Elektro-L, Orbcomm and Iridium satellites, navigation satellites (GPS, Galileo, GLONASS, BeiDou, QZSS, SBAS) and whether Galileo's are the real ones (OSNMA), pulse radars, radars on short waves that see beyond the horizon, meteors by the echoes of the French radar GRAVES, the hydrogen of the Milky Way | aircraft, gliders and sondes on a map, drones, messages, among them what controllers and crews write over oceans, weather reports for pilots, bearings, the VOR a DME belongs to, satellites passing over, pictures of the Earth, how well each navigation satellite is heard (never where you are), what kind of radar turns nearby, how many meteors come each hour, live audio |
| Radio comms | TETRA, TETRAPOL, MPT 1327, buses and trams asking for green (R09), DMR, D-STAR, YSF, P25, NXDN, dPMR, M17, analogue FM with CTCSS, DCS and selective calls, voice in single sideband, DECT, APRS, 9600 bit/s packet, FT8, FT4, JS8 and WSPR, AIS, DSC, ATIS, NAVTEX, SafetyNET over Inmarsat-C, radiofax, SSTV, RTTY, Morse, PSK31, MFSK (Shortwave Radiogram), ALE, distress beacons (406, 121.5 and 243 MHz), Argos transmitters, POCSAG and FLEX pagers, end-of-train devices, V2X (ITS-G5, DSRC, C-V2X) | networks, talkgroups and radio IDs, radio amateurs' texts and positions, on short waves from other continents, the pictures they, their satellites and the space station send, a radio's squelch tone or code, stations and ships on a map, warnings, forecasts and weather charts for ships, the weather that ships and stations report, whose distress beacon calls and from where, how busy pagers are, freight trains' brake pressure, cars, buses and traffic lights, where they are and what they warn of |
| Devices | over 200 protocols through rtl_433, wireless M-Bus (868 and 169 MHz), LoRaWAN, Meshtastic, MeshCore, LoRa APRS, Sigfox, ExpressLRS below 1 GHz, Zigbee, Thread, Z-Wave, analogue video in FM | weather sensors, remotes, meters, mesh nodes, smart home networks, remote controls of drones, FPV drones and wireless cameras, with their picture live on a HackRF |

A signal is identified by its features (width, envelope, symbol timing) and confirmed by a decoder. Frequency alone
never decides, because band plans differ between countries. Anything can also be listened to by hand as WFM, NFM, AM,
USB, LSB or CW, or recorded to [SigMF](https://sigmf.org). A HackRF also listens to the whole airband at once and plays
whichever channel somebody speaks on. While you listen, the receiver can record the sound to WAV,
and show the level large, with its peak, the last minute and a beep that rises with it, to walk towards the transmitter.
What has just been received, up to 20 seconds of it, can be kept as a recording too, and if you want, the app keeps one by
itself of each kind of signal it reads for the first time, except pagers and private conversations.

The Aviation page lists when the Meteor weather satellites, the space station and seven of the radio amateurs'
satellites, five of which send pictures, pass over you in the next 24 hours. The app receives one while it passes, and
if you want, it takes the pictures of every Meteor by itself, between its scans. With a dish on 1.69 GHz it also draws
the pictures that GOES and Elektro-L send of the whole Earth.

A scan can go on for days. The Journal shows hour by hour when each signal was on the air, and an earlier session can be
compared with the current one: what was there only then, and what only now. A switch in the settings keeps the computer
awake while a radio works.

The app can notify you when a kind of signal you picked, such as a weather balloon or a paraglider, comes on the air, and
of calls for help, aircraft in an emergency, public warnings and drones, whichever signal they come from.

Recordings from SDRetriever or another program open in the app and are recognised, played and decoded like the air:
SigMF, WAV with I and Q in its two channels, and raw samples (`.cs8`, `.cu8`, `.cs16`, `.cf32` and the like) named after
their frequency and sample rate, such as `433.92MHz_2.4MSps.cs8`. Each one keeps its results in a session of its own.
The file is not uploaded anywhere.

[docs/decoders.md](docs/decoders.md) describes each decoder, with a command to run it on a recording, and says what it
was checked on. More than half have only seen signals made by the tests, so if you receive one of those, please
[say how it went](https://github.com/mszula/sdretriever/issues).

## Receive only

SDRetriever does not transmit. It reads what is sent in the clear or under a published key. It does not break encryption,
decode calls, show messages addressed to a person or track subscribers.

Some systems encrypt what they carry, or carry only private traffic. From 5G, LTE, NB-IoT, 3G, TETRA, TETRAPOL, MPT
1327, DMR, P25, NXDN, dPMR, DECT, LoRaWAN, Zigbee and Thread it reads the open signalling a network uses to introduce
itself, and from GSM also the messages that go to every phone in a cell. From the public channels of Meshtastic and
MeshCore it shows the texts and where the nodes are, but messages to one node are only counted. What meters, Z-Wave and
Sigfox devices say without encryption shows only if you mark them as yours. It shows how many pages a pager network or
an Iridium satellite sends, but not to whom or what, that a radio was called by tones, but not which, and where cars and
traffic lights on 5.9 GHz are at the moment, but not who. An aircraft that hides its address stays hidden.

What you may receive, record and share depends on where you live, so check the rules in your country.

Results, settings and recordings stay in your browser's storage. The app contacts two outside services: OpenStreetMap,
for the background of the maps, and, once you ask when satellites pass over you, [CelesTrak](https://celestrak.org) for
their orbits, about once a day. CelesTrak isn't told where you are: the passes are worked out in your browser.
<https://sdretriever.dx9.eu> also counts visits with [Umami](https://umami.is) on the
author's own server, without cookies. It learns which page was opened, from which site, the browser, language and screen
size, and the rough location of the IP address, but nothing about signals. A copy you build yourself counts nothing.
Keep in mind that exported files and recordings can show where they were made.

## Repository

| Path | Contents |
|---|---|
| `app/` | the web app: React, TypeScript, Vite, WebUSB drivers, workers |
| `dsp/` | the signal processing and decoders in Rust, compiled to WASM and natively for tests |
| `scripts/` | the scripts that make the demo's DAB audio and television clips |
| `docs/` | [setting up a radio](docs/setup.md), [decoders](docs/decoders.md), [architecture](docs/architecture.md), [concept](docs/concept.md), logo files |

## Hosting

`npm run build` writes a static site to `app/dist`. The host has to:

- serve it over HTTPS, which WebUSB requires outside localhost
- answer unknown paths with `index.html`, because pages have their own addresses
- send `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: credentialless`
- send the `Content-Security-Policy` that the build writes at the end of `app/dist/_headers`. The app works without it,
  but with it a name received from the air can't run as a script, whatever bug lets it into the page

The app takes the root of its domain, not a folder. Results and permissions for radios belong to the address, so moving
the app to another domain leaves them behind.

The repository is set up for [Cloudflare Workers](https://developers.cloudflare.com/workers/static-assets/), whose free
plan is enough: `app/wrangler.jsonc` and `app/public/_headers` do the above. CI publishes every push to `main` and gives
each pull request from a branch of this repository a preview. To turn that on in your copy, set in the repository's
settings, under Secrets and variables → Actions:

- the variable `CLOUDFLARE_ACCOUNT_ID`
- the secret `CLOUDFLARE_API_TOKEN`, a token made from the "Edit Cloudflare Workers" template
- optionally the variable `SITE_URL`, the address of the app: with it a link to the app shows a picture, and search
  engines get a sitemap and know which language is where
- optionally the variables `UMAMI_SCRIPT` and `UMAMI_WEBSITE_ID`, to count visits to `SITE_URL` with your own
  [Umami](https://umami.is): the address of its script and the ID it gave the site

Every push to `main` is a version of its own, such as 0.1.136: the first two numbers are from `app/package.json`, the
third is the number of commits, so the build needs a full clone. The bottom of every page shows it, `/version.json` says
which one an address serves, and CI tags the commit with it once it is published. `npx wrangler rollback` in `app/` goes
back to an earlier one, but not past a change of `VERSION` in `app/src/inventory.ts`: an older app can't open the newer
database.

The build contains rtl_433 and other open source packages. Their licences go out with it in `licences.txt`, linked from
the bottom of every page next to the source code. If you publish a changed version, point that link to your code (`REPO`
in `app/src/project.ts`).

## Contributing

Bug reports, recordings of signals it gets wrong and new decoders are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) says
how to start. The interface is in English, French, German, Italian, Polish, Portuguese and Spanish, and adding a language
takes one folder of translations.

## Licence

[GPL-3.0-or-later](LICENSE). Code and data from other projects are listed in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

SDRetriever builds on [rtl_433](https://github.com/merbanan/rtl_433) and
[webrtlsdr](https://github.com/jtarrio/webrtlsdr), and learned a lot from osmo-tetra, gr-dect2, gr-gsm, gr-lora_sdr,
srsRAN, dumpvdl2, dump1090, Dire Wolf and rs1729's radiosonde decoders.
