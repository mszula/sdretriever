# SDRetriever

A web app that sweeps the radio spectrum with an SDR (HackRF, RTL-SDR, Airspy) and shows what transmits nearby. It
receives only. The DSP is Rust compiled to WebAssembly, the interface is React and TypeScript, and the radios are
driven over WebUSB. There is no server.

[CONTRIBUTING.md](CONTRIBUTING.md) has the rules for people, and they apply here too.
[docs/concept.md](docs/concept.md) explains why things are the way they are, and [docs/decoders.md](docs/decoders.md)
describes each decoder.

## Layout

- `dsp/src/`: the Rust crate. `sweep.rs` and `rtl_sweep.rs` build the spectrum, `detector.rs` finds signals,
  `features.rs` measures them, `classify.rs` names them, and there is one file per decoder. `wasm.rs` is the only file
  the app sees.
- `dsp/examples/`: each decoder as a command that reads a `.cs8` recording.
- `app/src/radio/`: the USB drivers and the workers that run them, `demo.worker.ts` (a synthetic HackRF) and
  `protocol.ts` (the messages between workers and the store). Each driver module declares what the app needs to know
  about its radio (`RadioSpec` in `spec.ts`), and `radios.ts` registers it with its worker. A new radio is added there.
- `app/src/radio/radio-worker.ts`: what the worker of any radio does with the messages, and the captures.
  `sessions.ts` has listening and the decoders that follow a stream, `reception.ts` the rates and levels. A new message
  or decoder goes there, for all radios. Two workers build on it and decide when the radio does what:
  - `software-radio.ts` for radios that sweep by retuning (RTL-SDR, Airspy, HydraSDR, Airspy HF+): a loop with one
    piece of work a round. What differs between them is a tuner (`tuner.ts`, `*-tuner.ts`).
  - `hardware-radio.ts` for radios that sweep on their own (HackRF): a queue of messages, and a watch over the stream.
    HackRF's own part is `hackrf-radio.ts` (gain, rates) and `hackrf-sweep.ts`.
  A third one, `recording-radio.ts`, plays a file (`app/src/recordings.ts` reads it) as if it were a radio, the kind
  `recording` with `file: true` in its spec. While it is open there are no other radios (`snap.playback`), and its
  results belong to a visit with `recording` set.
- `app/src/testing/`: made-up radios at the level of USB, and a clock, to run those workers in Node.
- `app/src/store.ts`: the state of the app, the pool of radios and who does what.
- `app/src/inventory.ts`: the signals found and their identities, kept in IndexedDB. `recognition.ts` decides what to
  check next, `visits.ts` splits results into sessions, `region.ts` holds what depends on the country.
- `app/src/hours.ts`: how often each signal was heard, hour by hour, and `compare.ts`: an earlier visit against this one.
- `app/src/passes.ts`: satellites worth waiting for and when they pass (`orbits.ts` is the mathematics). It is one of the
  two places that ask an outside service for anything, the other is the map. Never tell it where the listener is.
- `app/src/components/`: the interface. `app/src/locales/`: translations.
- `app/src/router.ts`: the addresses. The landing page (`components/Landing.tsx`) is at `/` and in one language at `/de/`,
  `/pl/`…, the app at `/app`. `app/tools/static-landing.ts` draws the landing page to HTML at build time, so what it
  renders may not import the store or touch the browser outside an effect.
- `app/tools/version.ts`: the version of a build, `0.1.<number of commits>`. The first two numbers are in
  `app/package.json`, and nothing else is raised by hand. CI publishes every push to `main` and tags it.
- `app/src/updates.ts`: when a new version replaces the one a page runs. It waits until no tab has a radio.
- `scripts/dab_demo_clip.py`: makes the demo's DAB audio with ffmpeg.

Generated and not versioned: `app/src/dsp/pkg/` (`npm run dsp`), `app/src/rtl433/` (`npm run rtl433`).

## Commands

```bash
cd dsp && cargo test --profile ci --lib   # never the dev profile, the DSP tests are slow in it; --release compiles longer
cd dsp && cargo check --examples   # CI checks them too
cd dsp && cargo run --release --example recordings   # what a change did to the real recordings in skany/
cd app && npm test                 # node's test runner on src/*.test.ts
cd app && npm run typecheck
cd app && npm run dsp              # rebuild the WASM after a change in dsp/
cd app && npm run dev              # builds everything and serves http://localhost:5180
cd app && npm run build
```

`.claude/launch.json` has the dev server as `sdretriever-app`. It runs Vite only, so build the WASM modules first.
Check changes in the interface at `http://localhost:5180/app?demo`, which needs no radio.

On the dev server the browser console has the store as `sdretriever`. `sdretriever.dumpCaptures()` writes the latest IQ
captures to `skany/dumps/`, so that you can run them through `dsp/examples/`.

## Rules

- Never run `cargo fmt` in `dsp/`. The crate is formatted by hand (about 120 characters a line).
- Code, comments, docs and commits are in English. Text for the interface goes through `tr`, `trn` or `msg` and needs a
  translation in every language of `app/src/locales/`. `i18n.test.ts` checks that none is missing or left over.
- Identify a signal by its features and by a decoder that confirmed it. Frequency may only rule out what exists
  nowhere in the world. The national band plan is a hint, never the source of a name.
- Assume no country. What depends on the region goes to `region.ts`.
- When recognition changes what it would say about a signal, raise `RECOGNITION_VERSION` in `inventory.ts`.
- Radios are a pool. Ask what a radio can do and how it behaves (`RADIOS[kind]` in `radio/radios.ts`), not whether
  `kind === "hackrf"`. Any number of radios can be connected.
- Recognition works in rounds: sweep the whole range first, then check the list of signals to its end.
- Results never disappear. They survive stopping, switching tasks, unplugging the radio and a reload, and starting
  again adds to them. Each kind of stored result belongs to a visit (`visits.ts`), because another place has other
  stations on the same frequencies.
- The spectrum and the waterfall stay live whatever the radio is doing.
- A page may load a part of itself at any time (a worker, a language), so the files of its version have to stay until it
  reloads. Never let the service worker take over by itself (`skipWaiting`), and never reload a page with a radio.
- A disabled control says why (`store.whyNot`). Counters and lists don't promise work the app won't do.
- Test decoders on synthetic signals with noise, a frequency offset and clock drift. Check the CRC wherever there is one.

## Privacy

- Never put real cell IDs, BSSIDs, network names, DECT identities or coordinates in code, tests, docs or commits. Use
  made-up ones.
- Never commit recordings or anything from `skany/`.
- Read the data, not only the signalling (decided 2026-12-23; before that, networks that are not public were read only
  for their open signalling). Whatever is sent in the clear, or under a key that is published, may be decoded and
  shown: meter readings, sensors, the state of devices, positions, and texts sent to everybody (GSM Cell Broadcast, the
  public channels of Meshtastic and MeshCore, radio amateurs, FANET).
- Still out: breaking encryption or using a key nobody published, voice calls, messages addressed to a person or a
  closed group (pagers, SMS, the short data of radio networks, direct messages), and following a person around.
- Never work out or show where the listener is (a GNSS fix, the position of an Iridium beam).
- Many decoders are older than this rule and still leave data out. Their comments, `docs/decoders.md`, the README and the
  texts in the interface say what a decoder does today, so change them together with the decoder.
- The published site counts visits with Umami (`visits` in `vite.config.ts`): the page, never its query, and no events.
  Nothing about what was received may go there, not even a frequency or a page title with a name in it.
- Meter readings are somebody's consumption, so the interface shows them only in the local/dev build
  (`import.meta.env.DEV`), or for a meter the user has marked as their own (`readingsVisible` in `meters.ts`); the
  published build shows everyone else's meters as metadata only. There is no server, so no reading ever leaves the
  machine that heard it; the gate is only about what goes on screen. Today `wmbus.rs` reads Diehl/IZAR water
  meters (PRIOS), which scramble their payload with a long-published key, and `mbus.rs` the common format (OMS) of
  meters that don't encrypt. Another format goes behind the same gate, and so does other data that shows whether
  somebody is at home: Z-Wave's devices, and the Bluetooth sensors that `tellsOfHome` in `readings.ts` names.

## Working with real hardware

- Only one tab or program can hold a radio. Close the others first.
- Stop the scan before you reload the page: an RTL-SDR interrupted in the middle of a transfer may hang until it is
  unplugged. Editing `store.ts` or a worker reloads the page through Vite.
- On RTL-SDR the length passed to `readSamples` has to be a multiple of 256 samples, or the transfer fails.
- What goes to an RTL-SDR is compared with a record (`rtlsdr-worker.test.ts`). Make a new record only for a change that
  is meant to be seen on the wire.
- Nobody has tried HackRF Pro, Airspy, Airspy HF+ or HydraSDR on hardware yet. Their tests use made-up radios, so don't
  call them tested.
