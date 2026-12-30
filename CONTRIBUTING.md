# Contributing

Thanks for wanting to help. Useful things, from small to large:

- a bug report, with the radio and browser you used
- a signal that SDRetriever names wrongly or cannot name
- a translation of the interface
- testing on hardware nobody has tried yet (HackRF Pro, Airspy, HydraSDR), and on Windows and Linux, with the steps in
  [docs/setup.md](docs/setup.md)
- word of a signal that a decoder has [only seen from the tests](docs/decoders.md#what-it-reads) and you receive
- a new decoder

For anything bigger than a fix, open an issue first, so that we agree on the approach before you put the hours in.

## Setting up

The [README](README.md#run-it-yourself) lists what to install. Then:

```bash
cd app
npm install
npm run dev
```

You don't need a radio for most of the work. <http://localhost:5180/app?demo> runs the whole app on a synthetic HackRF:
the sweep, the detector, recognition and the decoders are the real ones. "Open a recording" does the same with a file.

After a change in `dsp/`, run `npm run dsp` to rebuild the WASM module. `npm run serve` starts Vite alone, without
rebuilding anything.

[docs/architecture.md](docs/architecture.md) shows where things are and how a signal gets from the radio to the screen.
[docs/concept.md](docs/concept.md) has the decisions behind it.

## Checks

CI runs the same commands, so run them before you open a pull request. The type check needs the WASM modules, which
`npm run dev` or `npm run dsp && npm run rtl433` builds. The tests of the radio workers need the DSP one, two of them
rtl_433 as well, and are skipped without them.

```bash
cd dsp && cargo test --profile ci --lib && cargo check --examples
```

```bash
cd app && npm test && npm run typecheck
```

`npm run build` makes the production build.

What lands on `main` is published right away, with the number of commits as the last part of its version. You don't
raise anything yourself.

## Code

- Code, comments and commit messages are in English.
- `dsp/` is formatted by hand, with lines of up to about 120 characters. No rustfmt setting reproduces it, so
  `dsp/rustfmt.toml` turns the formatter off. Follow the code around your change.
- A comment says why something is done, or where a constant comes from. A decoder names its specification at the top.

### Text in the interface

The source strings are English and sit in the code, wrapped in `tr("...")`, `trn(n, "...", "...")` or `msg("...")`
from `app/src/i18n.ts`. Each needs a translation in every folder of `app/src/locales/`, and a test fails if one is
missing. Translate it into the languages you speak, name the others in the pull request, and someone will add them.

To add a language, copy one of the folders, translate it, and register it in `app/src/i18n.ts` and in the script of
`app/index.html`. The font has only the Latin script, so other scripts show in the system's font. If a translation
sounds wrong to you, fix it: apart from English and Polish, native speakers have not read them yet.

### Anywhere in the world

The app is for people in every country, so nothing in it may assume one of them. Bands, channel plans, operators and
units differ. What depends on the region goes to `app/src/region.ts`, and everything else has to work without it.

## A new decoder

1. Write it in `dsp/src/` as a function or a struct that takes IQ samples and returns what it read. Check the CRC or
   the parity wherever the protocol has one: a wrong name is worse than none.
2. Test it on a synthetic signal: a modulator in the same file, with noise, a carrier offset and a drifting clock.
   This is how the other decoders are tested.
3. Add `dsp/examples/<name>.rs`, which runs it on a `.cs8` recording, and describe it in
   the file of its group in [docs/decoders/](docs/decoders/). Its row in the table of
   [docs/decoders.md](docs/decoders.md) says what it was checked on.
4. Try it on real recordings, also of other signals. It should stay silent on those. If you have a folder of them,
   `cargo run --release --example recordings` shows what your change did to all of them at once
   ([docs/decoders.md](docs/decoders.md#all-recordings-at-once)).
5. Export it in `dsp/src/wasm.rs`, and connect it to recognition in `classify.rs` or as a listening mode in the app. One
   that follows a stream gets its session in `app/src/radio/sessions.ts`, which serves every radio.
6. If recognition can now give a different answer for the same signal, raise `RECOGNITION_VERSION` in
   `app/src/inventory.ts`.

A signal gets its name from its features and from a decoder that confirmed it. Frequency can only rule something out,
as in "there is no FM broadcasting at 1.9 GHz anywhere in the world".

## A new radio

1. Write its USB driver in `app/src/radio/`. In the same module, declare the radio as a `RadioSpec`: its USB ids, what it
   can do, how it sweeps and captures. `spec.ts` explains the fields, and the type check says which are missing.
2. If it sweeps by retuning step by step, write its tuner: a `SoftwareRadio` (`tuner.ts`) that opens it, sets its rate,
   frequency and gain, and hands over samples. `float-tuner.ts` has most of it for radios with more than 8 bits and a
   few fixed rates. The worker is then one line, `serve(MY_RADIO)`, and `software-radio.ts` does the rest: the sweep,
   captures, listening, the decoders and starting again after a stall. A radio that sweeps on its own, as HackRF does,
   gets a `HardwareRadio` instead (`hardware-radio.ts` has the type and runs it; `hackrf-radio.ts` is the example): how
   it streams, how its gain is found, and its sweep.
3. Register the declaration and the worker in `app/src/radio/radios.ts`. The rest of the app reads the declaration and
   never asks which radio it is.
4. Test the driver against a fake USB device, as in `airspy.test.ts`, and the whole worker, as in
   `airspy-worker.test.ts`. Then try it on the real radio.

A change to the workers' shared code (`radio-worker.ts`, `sessions.ts`, `software-radio.ts`, `hardware-radio.ts`) or to
the parts of RTL-SDR and HackRF must not change what goes to these two, which hang on some sequences of requests.
`rtlsdr-worker.test.ts` and `hackrf-worker.test.ts` compare it with a record, and say how to make a new one if the change
is meant.

## What we don't accept

- Transmitting. SDRetriever only receives.
- Decoding calls, or messages addressed to a person or a closed group, breaking encryption, or tracking subscribers.
  Data sent in the clear or under a published key is welcome: sensors, meters, the state of devices, texts sent to
  everybody. Meter readings go behind `readingsVisible` in `meters.ts`.

## Recordings and privacy

A recording or a screenshot can show where you live: cell IDs, Wi-Fi names and addresses, DECT bases, nearby aircraft
and coordinates. Before you attach anything to an issue or commit it:

- crop it to the signal in question
- blur or replace identifiers and coordinates
- in tests and docs, use made-up identifiers

Don't commit recordings. Tests run on synthetic signals.

## Pull requests

Keep a pull request to one subject and describe how you checked it: which radio, or the demo, or a test. Commit
subjects are short and imperative, like "Add a DMR decoder".

By contributing you agree that your work is licensed under [GPL-3.0-or-later](LICENSE). If you bring in code or tables
from another project, check that its licence allows it and add it to
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).
