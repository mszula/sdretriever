# Wi-Fi and Bluetooth

Part of [Decoders](../decoders.md), which says how to run the examples and what each decoder was checked on.

| Signal | Source | Example |
|---|---|---|
| 802.11b beacons (DSSS, 1 and 2 Mb/s) | `wifi.rs` | `wifi -- FILE.cs8 2437` (20 MS/s) |
| 802.11a/g beacons (OFDM, 6-54 Mb/s) | `wifi_ofdm.rs` | the same |
| Bluetooth LE advertisements, and what sensors measure in them | `ble.rs`, `ble_sensors.rs` | `ble -- FILE.cs8 2404 8e6 2402` |
| Bluetooth 5's extended advertising, also at 2 Mb/s and in the long-range radio (LE Coded): the name of public audio broadcasts (Auracast), whether they are encrypted, their quality | `ble_ext.rs`, `ble_coded.rs`, `ble.rs` | `ble -- FILE.cs8 2412.5 20e6 all` (20 MS/s) |
| Bluetooth Classic: connections and what kind they are | `btc.rs` | `btc -- FILE.cs8 2422` (20 MS/s) |
| Drones' Remote ID (ASTM F3411): serial number, type, position, height, speed, the operator's place and registration | `remote_id.rs` | the two above |

Bluetooth Classic hops over 79 channels, so a capture hears a share of a connection's packets. `btc.rs` reads their
access code and header and never the payload: which part of the address the device in charge shows, on how many
channels it was heard, and from the types and lengths of its packets whether it is a call, long packets (music or a
file), other data or nothing at the moment. The address byte that the headers only imply (UAP) is given when a single
clock fits them all. It has read connections in recordings of the real band, though not calls. The example numbers the
connections instead of printing addresses.

Since Bluetooth 5 an advertisement may only begin on one of the three advertising channels and go on on any of the other
37, at 1 or 2 Mb/s or in the long-range radio. A capture of 20 MHz has nine or ten of those 37, so about a quarter of what
goes on is in it. The decoder doesn't follow the pointer: it looks for packets on every channel of the capture at once,
because those that go on have the same access address and are whitened by their own channel. Wide captures made for Wi-Fi,
the monitor of 2.4 GHz, which goes over the whole band, and one more wide capture after a narrow one that heard an
advertisement begin all look this way. From a capture made for another signal the app takes only what is meant for
everybody, audio broadcasts and drones, and no phones or headphones of the people around.

Auracast is the sound of a television in a gym, a cinema or an airport gate for anybody's headphones. The app shows the
name of a broadcast, whether it takes a code and whether it has standard or high quality. The name is read only next to
the announcement that says the broadcast is public. It does not play the sound, which is in a stream of its own that hops
over the band (BIS) and is coded in LC3, and it does not read the periodic advertising that describes that stream.
Advertisements split over several packets (AUX_CHAIN_IND) are not joined.

The long-range radio sends each bit as 2 or 8 symbols of a convolutional code. The coder gives the bits of the sample data
in the Bluetooth specification. On synthetic packets of 100 bytes the decoder reads about nine in ten at a signal 0 to
1 dB over the noise in 1 MHz with 8 symbols and at 4 to 5 dB with 2, with the frequency up to 40 ppm off. Extended
advertising, 2 Mb/s and long range have been checked on synthetic signals only: no recording of the real band we have
holds any.

Many thermometers and other sensors put what they measure into their advertisements. `ble_sensors.rs` reads BTHome,
Xiaomi's MiBeacon, the ATC and pvvx firmwares and Ruuvi's tags; of an encrypted one it says only that it is encrypted.
Whether a door is open or somebody moves, and how much power something uses, show under the same rule as meters'
readings. BTHome and Ruuvi have been checked on the examples in their documentation, the rest on synthetic packets.

Drones put Remote ID in Wi-Fi beacons and in Bluetooth advertisements, the long-range ones too, and the app shows them
with the aircraft and on their map. It
reads who flies them as well: where the operator stands or took off, the registration and the description of the
flight. A European registration ends with three characters that are the operator's secret and should not be sent; if
they are, the decoder drops them. It does not read the authentication messages, and it does not hear Remote ID sent as
Wi-Fi NAN.
