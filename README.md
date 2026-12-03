# eter

Kierunek projektu opisuje [docs/koncepcja.md](docs/koncepcja.md): aplikacja w przeglądarce, która sama przemiata
pasmo, rozpoznaje sygnały i buduje inwentarz tego, co nadaje wokół. Bez backendu: radia przez WebUSB (tylko Chrome
i Edge), DSP w Ruście kompilowanym do WASM, interfejs w React.

Stan (etap 1): mapa eteru na żywo z HackRF (sprzętowy tryb sweep) i RTL-SDR (przemiatanie programowe), detektor
sygnałów, lista "Wokół Ciebie" z opisem pasm, inwentarz w IndexedDB z pozycją GPS,
nazwy i notatki do sygnałów, odcisk radia (jego własne kreski nagrane bez anteny). HackRF sprawdzony w Chrome
2026-12-03: przebieg 1–6000 MHz co 0,75 s, 13,3 MB/s z USB, dane zgodne z `hackrf_sweep` (mediana różnicy
poziomu -0,06 dB). RTL-SDR jeszcze niesprawdzony na sprzęcie.

Dwie rzeczy w detektorze wyszły dopiero na prawdziwym sygnale:

- Paczka musi przebić też lokalne tło o 15 dB, nie tylko medianę binu. Sama mediana z kilkunastu przebiegów
  przepuszczała szum (moc z jednego FFT ma rozkład wykładniczy).
- Analiza rusza po 20 przebiegach HackRF. Przy 8 przebiegach próg "6 dB nad tłem" przepuszczał ok. 130 binów
  samego szumu na 61 tys., przy 20 praktycznie zero.

```bash
cd app
npm install
npm run dev          # buduje dsp/ do WASM i startuje Vite na http://localhost:5180
```

Wymaga rustupa z celem `wasm32-unknown-unknown` i `wasm-bindgen-cli` w wersji z `dsp/Cargo.lock`
(`cargo install wasm-bindgen-cli --version 0.2.130`). Pod `http://localhost:5180/?demo` działa syntetyczny HackRF:
cały tor po USB jest prawdziwy, tylko dane są wygenerowane.

- `dsp/` - crate Rust: składanie przebiegów sweep (`sweep.rs`), programowy sweep RTL-SDR (`rtl_sweep.rs`),
  detektor (`detector.rs`). `cargo test` w katalogu `dsp/`; `cargo run --release --example csv -- plik.csv` puszcza
  detektor na nagraniu z `hackrf_sweep -r`.
- Rozpoznawanie: cechy sygnału (`features.rs`) i klasa (`classify.rs`), potwierdzane dekoderami: RDS (`rds.rs`), LTE PCI (`lte.rs`), BLE (`ble.rs`), ADS-B (`adsb.rs`), TETRA (`tetra.rs`), DECT (`dect.rs`), AM (`am.rs`). `--example identify` puszcza całą ścieżkę
  rozpoznania z aplikacji.
- `app/src/radio/` - sterownik HackRF przez WebUSB (`hackrf.ts`) i workery radiów oraz analizy.
- `app/tools/hackrf-probe.ts` - ten sam sterownik uruchomiony w Node przez pakiet `usb`, do sprawdzenia
  sprzętu bez przeglądarki: `node --experimental-strip-types tools/hackrf-probe.ts 10`.

Kod aplikacji i crate'a jest po angielsku.
