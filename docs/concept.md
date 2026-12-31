# Concept

Why SDRetriever is the way it is: the idea, the decisions behind it and what it may read. How the code is laid out is in
[architecture.md](architecture.md), what it reads in [decoders.md](decoders.md).

## The idea

A classic SDR program shows a spectrum, and you turn a frequency knob and choose a demodulator. That works when you know
what you are looking for. SDRetriever starts from the other end: it sweeps the spectrum on its own, recognises signals,
gets out of them what they say, and shows a list of what transmits around you. The spectrum, the waterfall and listening
by hand are there too, but as a tool for one signal, not as the place to start.

In December 2026, before the first line of the app, I looked at what there was:

- **BrowSDR** and **Antennaut** run in the browser over WebUSB, with many decoders.
- **OpenWebRX+** is a server with a web interface and decoding in the background.
- **SDR++** and **SDRangel** are classic desktop programs.
- Michael Ossmann, who made HackRF, talked about automatic identification at Black Hat 2017 ("What's on the Wireless?"),
  but I found no tool for ordinary users that came out of it.

They all work on the pattern "set a frequency, choose a mode". I found none that makes an inventory of the transmitters
around you: one that searches on its own, recognises, and remembers.

## Decisions

1. **A web app without a server.** The radio over WebUSB, all signal processing and the results in the browser. There is
   nothing to install, and what you receive stays with you. The price is that only Chromium browsers can use a radio,
   and the tab has to stay open.
2. **Rust compiled to WebAssembly** for the signal processing. The same crate runs natively, so its tests and examples
   need no browser. Parallel work goes to several workers with a copy of the module each, not to threads inside WASM.
3. **Captures instead of one endless stream.** Recognition works on pieces of IQ from tens of milliseconds to a few
   seconds. A stream is needed only for listening and for decoders that follow something.
4. **Identify by features and a decoder, never by frequency** (3 December 2026). Band plans differ between countries: FM
   starts at 76 MHz in Japan, short-range devices are at 433 MHz in Europe and 915 MHz in the USA. Frequency may only
   rule out what exists nowhere in the world. The band plan of the region is a hint, shown as one.
5. **A wrong name is worse than none.** A decoder counts when its checksum holds. What it read outweighs later guesses
   from looks for a week, because most transmitters fall silent now and then and others share their channel.
6. **No country is assumed.** What depends on the region is in one file, and everything has to work without it.
7. **Radios are a pool.** One is enough, and with several a station can play on one while another goes on scanning.
8. **Results never disappear by themselves.** They survive stopping, unplugging the radio and a reload. Results from
   another place are kept apart, as other stations use the same frequencies there.
9. **Read the data, not only the signalling** (23 December 2026). [Legal scope](#legal-scope) says how far.
10. **Open source, GPL-3.0-or-later**, so that decoders can build on other free ones, rtl_433 among them.

## Hardware limits

| | HackRF One | RTL-SDR (R820T/R828D) | Airspy R2 / Mini, HydraSDR RFOne | Airspy HF+ |
|---|---|---|---|---|
| Range | 1-6000 MHz (in practice from about 30 MHz) | 24-1766 MHz (V4: HF through a built-in converter; V3: 0.5-14.4 MHz straight into the ADC) | 26-1800 MHz (at 2.5 MS/s the tuner's synthesiser gets no lower than 26.4) | 0.01-31 and 60-260 MHz |
| Bandwidth at once | up to 20 MHz | up to about 2.4 MHz | 10 MHz (Mini: 6 MHz) | up to about 0.9 MHz |
| Converter (ADC) | 8 bit, about 48 dB of dynamic range | 8 bit | 12 bit | 16 bit at the output |
| Sweep | hardware sweep mode, about 8 GHz/s, power only | none, only in software, retuning every 2 MHz or so | none, in software every 7.6 MHz or so | none, in software every 0.3-0.6 MHz |
| Role in SDRetriever | scout and wide captures | constant listener | second scout, and what RTL-SDR does | shortwave and narrow signals |

HackRF Pro does what a HackRF One does and receives from 0.1 MHz. Its first amplifier (LNA) has three gains, 0, 17 and
33 dB, where a One's has six. It needs firmware 2026.01.3 or newer, because older ones now and then deliver an inverted
spectrum. Nobody has tried HackRF Pro, Airspy, Airspy HF+ or HydraSDR on hardware yet.

What follows from this:

1. **Scheduling is the core.** No radio hears everything at once, so the app divides them over time and between tasks.
   HackRF sweeps 1-6000 MHz and makes wide captures. RTL-SDR suits what needs continuity: sound, aircraft, devices.
2. **Memory instead of repeated analysis.** A HackRF sweeps the whole band in under a second, but each recognition means
   a retune and a capture of 0.2-2 s. With 500 signals that takes minutes, so new and changed ones go first.
3. **Gain per band.** Overload makes transmitters that aren't there, so the sweep sets its gain for each part of the
   band.
4. **Captures beside the centre.** The middle of the band has a spike of the receiver's own (DC), so the radio is tuned
   next to the signal.
5. **Wide signals at the limit.** DVB-T2 (8 MHz) fits with room to spare, a 20 MHz LTE carrier in 20 MS/s only just.
6. **Short waves need a radio made for them.** A HackRF One is weak below about 30 MHz.
7. **The clock is off.** The app measures by how much on transmitters whose frequency is exact, and
   [makes up for it](architecture.md#a-radios-clock).

## Legal scope

The rule: we fully decode public and broadcast systems (radio, TV, ADS-B, AIS, APRS, amateur radio, radiosondes, weather
satellites). From all other systems we read what they send in the clear or under a published key, the data included:
meter readings, sensors, the state of devices, positions, and texts sent to everybody. This is a decision from
2026-12-23. Before it, non-public systems (5G, LTE, NB-IoT, GSM, TETRA, DMR, P25, NXDN, dPMR, pagers, LoRaWAN, wM-Bus,
Bluetooth, Zigbee, Thread, Z-Wave) were read only to the level of open broadcast metadata. Where there was more in the
clear (Cell Broadcast on GSM and LTE, wM-Bus, Bluetooth sensors, Z-Wave, V2X) the decoders read it now; the rest encrypt
what they carry or carry only private traffic, and stay at that level.

What stays out: breaking encryption or using a key nobody published, voice calls, messages addressed to a person or a
closed group (pagers, SMS, the short data of radio networks, direct messages), and tracking people. That is what the
secrecy of communications protects, in Poland under the Electronic Communications Law (Prawo komunikacji
elektronicznej). What machines send in the clear is a grey area, which we chose to read; the rules differ between
countries. This is not legal advice.

The public channel of Meshtastic has a key that is public by design. From 2026-12-06 we read there what a node says
about itself (name, board, role, battery, sensor readings), and since 2026-12-23 also its position and the texts sent to
the whole channel. MeshCore's public channel, whose key is in the project's FAQ, is read the same way. The app keeps
only the last position of a node, so nobody's way can be followed. For private channels and messages to one node we stay
with the open header.

Wireless M-Bus meter readings, also from 2026-12-23. Diehl/IZAR water meters in the PRIOS format do not encrypt their
payload, only scramble it with a key published for years (wmbusmeters ships it), so anyone can read the volume on the
dial. A reading is still someone's consumption, and consumption shows when a home is empty, so we do not put every
neighbour's meter on screen. The decoder reads the two volume registers; the interface shows them only in the local
build (for the developer's own use) or, in the published build, for a meter the user has marked as their own. Every
other meter stays metadata only. The app has no server, so no reading leaves the machine that heard it in any case.
Meters with real encryption keep their readings. Meters that send the common format in the clear are read behind the
same gate, and so are Z-Wave devices and the Bluetooth sensors that tell whether somebody is at home. So are the bytes
that Sigfox devices send: nothing in them says whether they come from a meter, a door or a weather station.

Vehicles on 5.9 GHz say where they are ten times a second, under names that change every few minutes so that nobody can
be followed. We keep to that: the app shows the last position a capture heard and keeps neither names nor a trail.

## Sources

- [BrowSDR (GitHub)](https://github.com/jLynx/BrowSDR), [update with decoders
  (rtl-sdr.com)](https://www.rtl-sdr.com/browsdr-update-multi-sdr-support-limesdr-and-decoders-for-ads-b-ais-acars-rs41-rtl_433-ble-and-dmr/)
- [Antennaut
  (rtl-sdr.com)](https://www.rtl-sdr.com/antennaut-a-browser-based-rtl-sdr-and-hackrf-receiver-with-ads-b-ais-ft8-lora-and-more-decoders-built-in/)
- [OpenWebRX+ (GitHub)](https://github.com/luarvique/openwebrx)
- [Ossmann, "What's on the Wireless? Automating RF Signal Identification" (Black Hat
  2017)](https://www.blackhat.com/docs/us-17/wednesday/us-17-Ossmann-Whats-On-The-Wireless-Automating-RF-Signal-Identification-wp.pdf)
- [@jtarrio/webrtlsdr](https://socket.dev/npm/package/@jtarrio/webrtlsdr),
  [hackrf-sweep-webusb](https://github.com/cho45/hackrf-sweep-webusb)
- [WebUSB in dedicated workers
  (Chromium)](https://groups.google.com/a/chromium.org/g/blink-dev/c/dKj0z6n6n5s/m/s7s7j5D0BQAJ), [WebUSB (Chrome
  Developers)](https://developer.chrome.com/docs/capabilities/usb)
- [TorchSig](https://github.com/torchdsp/torchsig),
  [Large Scale RF Signal Classification](https://arxiv.org/abs/2207.09918)
- [LTE-Cell-Scanner](https://awesome.ecosyste.ms/projects/github.com%2FJiaoXianjun%2FLTE-Cell-Scanner)
- [gr-dvbs2rx (DVB-S2/T2)](https://github.com/drmpeg/gr-dvbs2rx)
- [NOAA: the POES satellites are switched
  off](https://www.nesdis.noaa.gov/news/legacy-orbit-noaa-decommissions-the-poes-satellite-constellation), [Meteor-M
  N2-4 (WMO OSCAR)](https://space.oscar.wmo.int/satellites/view/meteor_m_n2_4)
- [meshtastic-sniffer](https://github.com/alphafox02/meshtastic-sniffer), [Meshtastic with GNU Radio (Jeff
  Geerling)](https://www.jeffgeerling.com/blog/2025/decoding-meshtastic-gnuradio-on-raspberry-pi/)
- [welle.io](https://github.com/albrechtl/welle.io)
