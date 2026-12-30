# Wi-Fi and Bluetooth

Part of [Decoders](../decoders.md), which says how to run the examples and what each decoder was checked on.

| Signal | Source | Example |
|---|---|---|
| 802.11b beacons (DSSS, 1 and 2 Mb/s) | `wifi.rs` | `wifi -- FILE.cs8 2437` (20 MS/s) |
| 802.11a/g beacons (OFDM, 6-54 Mb/s) | `wifi_ofdm.rs` | the same |
| Bluetooth LE advertisements, and what sensors measure in them | `ble.rs`, `ble_sensors.rs` | `ble -- FILE.cs8 2404 8e6 2402` |
| Bluetooth Classic: connections and what kind they are | `btc.rs` | `btc -- FILE.cs8 2422` (20 MS/s) |
| Drones' Remote ID (ASTM F3411): serial number, type, position, height, speed, the operator's place and registration | `remote_id.rs` | the two above |

Bluetooth Classic hops over 79 channels, so a capture hears a share of a connection's packets. `btc.rs` reads their
access code and header and never the payload: which part of the address the device in charge shows, on how many
channels it was heard, and from the types and lengths of its packets whether it is a call, long packets (music or a
file), other data or nothing at the moment. The address byte that the headers only imply (UAP) is given when a single
clock fits them all. It has read connections in recordings of the real band, though not calls. The example numbers the
connections instead of printing addresses.

Many thermometers and other sensors put what they measure into their advertisements. `ble_sensors.rs` reads BTHome,
Xiaomi's MiBeacon, the ATC and pvvx firmwares and Ruuvi's tags; of an encrypted one it says only that it is encrypted.
Whether a door is open or somebody moves, and how much power something uses, show under the same rule as meters'
readings. BTHome and Ruuvi have been checked on the examples in their documentation, the rest on synthetic packets.

Drones put Remote ID in Wi-Fi beacons and in Bluetooth advertisements, and the app shows them with the aircraft. It
reads who flies them as well: where the operator stands or took off, the registration and the description of the
flight. A European registration ends with three characters that are the operator's secret and should not be sent; if
they are, the decoder drops them. It does not read the authentication messages, and it does not hear Remote ID sent as
Wi-Fi NAN or Bluetooth long range.
