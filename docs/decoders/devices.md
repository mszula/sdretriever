# Devices

Part of [Decoders](../decoders.md), which says how to run the examples and what each decoder was checked on.

- 433/868 MHz sensors, remotes and meters go through [rtl_433](https://github.com/merbanan/rtl_433), built to WebAssembly
  by `app/scripts/build-rtl433.sh`. `ism.rs` prepares its input. Bursts that no decoder knows are described by
  rtl_433's pulse analyser.
- Utility meters on wireless M-Bus (EN 13757-4), modes T and C on 868.95 MHz and mode N on the six 12.5 kHz channels
  of 169.40625-169.46875 MHz (2.4 or 4.8 kbit/s, GFSK): `wmbus.rs`, tried with `wmbus -- FILE.cs8 868.7 4.56e6`. It
  reads who the meter is (maker, number, what it measures) and whether it encrypts. Where it does not, `mbus.rs` reads
  the values in the common format (EN 13757-3, as OMS uses it): energy, volume, power, flow, temperatures. Diehl/IZAR
  water meters in the PRIOS format scramble the payload with a key published for years (as in wmbusmeters,
  GPL-3.0-or-later), and `wmbus.rs` reads their two volume registers. Because a
  reading is still someone's consumption, the interface shows it only in the local build or for a meter the user
  marked as their own (`readingsVisible` in `meters.ts`); the published build shows every other meter as metadata
  only. There is no server, so no reading leaves the machine either way. Mode N's channels and rates follow Analog
  Devices' AN-1285 and TI's SWRA423; its 19.2 kbit/s 4-GFSK variant on 50 kHz is not read. Mode S comes from rtl_433,
  and the app drops the readings there too. Mode N has been checked on synthetic telegrams only: the recordings of
  169 MHz here have none.
- Zigbee and Thread in 2.4 GHz (IEEE 802.15.4): `wpan.rs`, tried with `wpan -- FILE.cs8 2472.5 20e6`. It reads the MAC
  headers and beacons, which go out in the clear: the network's number and name, its channel and how many devices talk.
  What the devices say is encrypted. The app searches Wi-Fi captures for it, and its monitor goes over the whole band
  20 MHz at a time, for Bluetooth Classic as well. It has been checked on synthetic networks, and on real Wi-Fi and
  Bluetooth for false finds.
- Z-Wave below 1 GHz (ITU-T G.9959): `zwave.rs`, tried with `zwave -- FILE.cs8 868.7 4e6`. It knows the channels from
  published lists of the world's regions and all three data rates (9.6, 40 and 100 kbit/s), and reads the header of a
  frame, which goes out in the clear: the network's number (home ID) and which of its devices talk. What a device says
  without encryption `zwave_data.rs` reads too: a sensor's temperature, a lamp's level, a lock, a socket's power, the
  battery. That tells whether somebody is at home, so the interface shows it under the same rule as meters' readings,
  for a network the user marked as their own. Z-Wave Long Range is something else and is not read. The reports have been
  compared with zwave-js, and everything has been checked on synthetic frames only.
- Sigfox uplinks: `sigfox.rs`, tried with `sigfox -- FILE.cs8 4e6 868e6`. Sensors, trackers and alarms send a few bytes
  in DBPSK only 100 or 600 Hz wide, up to three times in a row on frequencies picked at random in a channel of
  192 kHz. The decoder looks for such lines in a spectrogram on the channels of all seven regions, and reads the
  device's number, the message's, up to twelve bytes or a single bit, and whether the device waits for a reply. Only
  frames whose CRC held count. The authentication code needs the device's secret key, so it is not checked. What the
  bytes mean only the owner knows, and some encrypt them. They may come from a meter or a door, so the interface shows
  them under the same rule as meters' readings, and otherwise only says how many there are. What the network sends back
  and the service frames (type `f67`) are not read. The format is from the open specification
  [renard](https://github.com/Jeija/renard), whose published frames are in the tests; otherwise it has been checked on
  synthetic signals only. In noise it reads nine frames of ten from 11 dB in the width of the symbol rate. A frame at
  100 Bd takes up to two seconds, longer than most captures of the scan, so in Europe it is the monitor that hears
  them.
- ExpressLRS below 1 GHz: `elrs.rs`, tried with `elrs -- FILE.cs8 4e6 868e6`. It is the link between a remote control
  and a drone or a model aircraft: LoRa at 500 kHz without a header, 25 to 200 short packets a second, on one channel
  after another. A packet's CRC starts from a number that comes from the phrase the two were paired with, so one packet
  proves nothing. The decoder runs the CRC backwards to that number, and says there is a link when at least four packets
  agree on it. It tells the version (3 or 4), the rate, and how often the aircraft answers. The number would help
  somebody to take the aircraft over, so it never leaves the decoder, and the positions of the sticks are not read. The
  format, the rates and the channels of all regions are from ExpressLRS's own source. It reads all six rates down to
  about -2 dB in the channel. The rates at SF5 and in FSK, which only the newest modules have, are not read, and nothing
  on 2.4 GHz is: most links are there, but how LoRa interleaves its bits on that band has not been published. It has
  been checked on synthetic signals only.
- LoRa: `lora.rs` finds and demodulates packets with SF7-SF12 at 62.5, 125, 250 and 500 kHz, and `lora_mac.rs` reads
  LoRaWAN, Meshtastic and MeshCore headers, and what the two mesh networks send to everybody: the nodes' names, types
  and places, sensor readings, and the texts on the public channels, whose keys their projects publish. A Meshtastic
  position is often rounded on purpose, and then the map shows how far off it may be. Messages to one node and other
  channels are only counted. The app keeps a node's last place and its last five texts. Radio amateurs' LoRa APRS goes
  on to `aprs.rs`: call sign, place, weather, comment and bulletins, not messages to one station. The texts, places
  and MeshCore's cipher have been checked on synthetic packets and on one encrypted with OpenSSL. LoRa APRS packets
  take seconds, so the monitor joins the ones that its 6 s pieces cut in half. Try a recording with
  `lora -- FILE.cs8 869.5 4.56e6`. To measure its sensitivity:
  `cargo test --release lora::tests::sensitivity -- --ignored --nocapture`.
