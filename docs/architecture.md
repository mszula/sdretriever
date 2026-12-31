# Architecture

Where things are in the code and how a signal gets from the radio to the screen. [concept.md](concept.md) says why it is
done this way, [decoders.md](decoders.md) describes the decoders, and [CONTRIBUTING.md](../CONTRIBUTING.md) has the
steps for adding a decoder or a radio.

Everything runs in one browser tab. The page keeps the state and draws, workers do the rest:

```
 page          store.ts: the state, the pool of radios, who does what
   │           components/: the interface    inventory.ts: results in IndexedDB
   │
   ├─ a worker for each radio        USB, the sweep, captures, sessions (listening, following aircraft…)
   ├─ two analysis workers for each  the detector; recognition of captures
   └─ workers for slow decoding      RDS, devices, television frames, pictures
```

The workers and the page talk in messages (`app/src/radio/protocol.ts`). Each worker that needs the DSP loads its own
copy of the WASM module.

A signal's way through the app:

1. The radio sweeps its range, and the crate builds rows of the spectrum from it.
2. The detector finds what stands out of the noise.
3. Recognition picks what to check and in which order. It works in rounds: sweep the whole range first, then go through
   the list of signals to its end.
4. For each one the radio makes a capture, a short piece of IQ. The crate measures its features, names its class, and
   lets the decoders that fit confirm it.
5. The result goes to the inventory, under the signal's identity (a station's PI, a cell, an aircraft's address), so
   that hearing it again adds to the same entry.

The spectrum and the waterfall stay live all the time, whatever the radio is doing (`radio/live.ts`).

## `dsp/`: the signal processing

A Rust crate, compiled to WASM for the app and natively for tests and examples.

- `src/sweep.rs`, `src/rtl_sweep.rs`: the spectrum, from a HackRF's own sweep and from radios that retune step by step
- `src/detector.rs` finds signals, `src/features.rs` measures them, `src/classify.rs` names them
- one file for each decoder, listed in [decoders.md](decoders.md); `src/beacon.rs` is what those of the beacons that call
  satellites share, `src/ccsds.rs` the frames and packets of the weather satellites, over the code in `src/viterbi.rs`,
  which DVB-T has too, and `src/jpeg.rs` their pictures' coding. `src/xrit.rs` reads the files that `src/geosat.rs`
  receives
- `src/wasm.rs`: the only file the app sees
- `examples/`: each decoder as a command that reads a `.cs8` recording

## `app/src/radio/`: the radios

Each driver module declares what the app needs to know about its radio, a `RadioSpec` (`spec.ts`), and `radios.ts`
registers it with its worker. The rest of the app asks the declaration what a radio can do, never which radio it is.
Radios are a pool: any number can be connected, and a task goes to a free one that can do it.

- `radio-worker.ts` is what the worker of any radio does with the messages, and the captures. `sessions.ts` has
  listening and the decoders that follow a stream, `reception.ts` the rates and levels. A new message or decoder goes
  there, for all radios.
- `software-radio.ts` builds on it for radios that sweep by retuning (RTL-SDR, Airspy, HydraSDR, Airspy HF+): a loop
  with one piece of work a round. What differs between them is a tuner (`tuner.ts`, `*-tuner.ts`).
- `hardware-radio.ts` builds on it for radios that sweep on their own (HackRF): a queue of messages, and a watch over
  the stream. HackRF's own part is `hackrf-radio.ts` (gain, rates) and `hackrf-sweep.ts`.
- `recording-radio.ts` plays a file (`../recordings.ts` reads it) as if it were a radio, over and over, at the speed it
  was recorded. While it is open there are no other radios (`snap.playback`), and its results are kept apart from the
  air's.
- `demo.worker.ts` is a synthetic HackRF. Its signals come from the modulators that also test the decoders.
- `protocol.ts` has the messages between the workers and the store.

`app/src/testing/` has made-up radios at the level of USB, and a clock, to run those workers in Node.

### A radio's clock

A crystal without temperature control is off by a few to a few dozen ppm: 20 ppm is 18 kHz at 900 MHz. Transmitters
whose frequency is exact measure it (`clock.ts`), such as a DAB ensemble, a GSM or a 3G cell. Each radio keeps its last
readings by its USB ids and serial number, and their median is made up for in the radio's worker: a radio off by e is
asked for f / (1 + e) to be on f, and what it says about its frequencies is multiplied by (1 + e).

Above the workers everything counts in true hertz. Within the samples of a capture, offsets stay on the radio's own
scale. Each capture says which correction it was tuned with, and its reading adds that to what is left over, so nothing
is counted twice.

## `app/src/`: the app

- `store.ts`: the state of the app, the pool of radios and who does what. React reads it through `useSyncExternalStore`.
- `inventory.ts`: the signals found and their identities, kept in IndexedDB. Results never disappear by themselves.
- `recognition.ts` decides what to check next. `confirmed.ts` lets what a decoder read outweigh later guesses from
  looks.
- `visits.ts` splits results into sessions, because another place has other stations on the same frequencies.
- `hours.ts` counts how often each signal was heard, hour by hour. Every ten seconds the sweep's result is one look, so
  silence is told from an hour in which nobody listened. `compare.ts` sets an earlier visit against this one, only where
  both looked for at least a minute. A Z-Wave network's hours tell whether somebody is at home, so they are shown as its
  devices' readings are: in the local build, or to the owner.
- `passes.ts`: satellites worth waiting for and when they pass (`orbits.ts` is the mathematics). Their orbits come from
  CelesTrak, one of the two outside services the app asks for anything; the other has the tiles of the maps. Never tell
  them where the listener is.
- `odd-cells.ts` compares each base station with the rest of its network, as a false one differs from it.
- `region.ts` holds what depends on the country, `bands.ts` the band plans, which give hints and never a name.
- `copy.ts` reads the JSON export back. It only adds, and doesn't trust the file, which may be somebody else's.
- `kept.ts` keeps recordings of IQ, in a database of their own, and `kinds.ts` one of each kind of signal if the user
  wants that. `radio/recent.ts` holds the last 20 seconds of a stream.
- `audio.ts` plays samples, from whichever radio they come. Coded sound is decoded in the radio's worker through
  WebCodecs (`radio/coded-sound.ts`), except xHE-AAC, which only a media element plays (`element-sound.ts`, `mp4.ts`):
  its samples come back to the page and go the same way.
- `gps.ts` and `nmea.ts`: the position, from the browser or a USB receiver, only when the user turns it on.
- `components/`: the interface. `locales/`: translations, checked by `i18n.test.ts`. `styles/`: the CSS.
- `router.ts`: the addresses. The landing page is at `/` and in one language at `/de/`, `/pl/`…, the app at `/app`.

## Building and publishing

- `app/tools/static-landing.ts` draws the landing page to HTML at build time. What that page renders may not import the
  store or touch the browser outside an effect.
- `app/tools/csp.ts` writes the page's Content-Security-Policy, with the hash of the script in `index.html`. Something
  new that the page loads from elsewhere has to be allowed there.
- `app/tools/version.ts`: the version of a build, `0.1.<number of commits>`. The first two numbers are in
  `app/package.json`, and nothing else is raised by hand. CI publishes every push to `main` and tags it.
- `app/tools/crate-licences.ts` collects the licences of the crates for `licences.txt`.
- `app/src/updates.ts`: when a new version replaces the one a page runs. It waits until no tab has a radio, because a
  page may load a part of itself at any time and the files of its version have to stay until then.
- `scripts/dab_demo_clip.py`, `drm_demo_clip.py` and `tv_demo_clip.py` make the demo's DAB and DRM audio and television
  clips with ffmpeg.
- `scripts/hdc_test_clip.py` makes the frames of HE-AAC that the tests of `hdc.rs` read, with macOS's own encoder.

`app/src/dsp/pkg/` (`npm run dsp`) and `app/src/rtl433/` (`npm run rtl433`) are generated and not versioned.

## Drivers without a browser

The WebUSB drivers also run in Node through the `usb` package, to check the hardware without the app. Run these in
`app/`:

```bash
node --experimental-strip-types tools/hackrf-probe.ts 10
```

```bash
node --experimental-strip-types tools/airspy-probe.ts
```

The Airspy one also runs HydraSDR. It takes a start and end frequency in MHz, the number of sweeps and the gain in dB
(or `agc`), and prints the signals it finds.
