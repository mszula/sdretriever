# SDRetriever

Kierunek projektu opisuje [docs/koncepcja.md](docs/koncepcja.md): aplikacja w przeglądarce, która sama przemiata
pasmo, rozpoznaje sygnały i buduje inwentarz tego, co nadaje wokół. Bez backendu: radia przez WebUSB (tylko Chrome
i Edge), DSP w Ruście kompilowanym do WASM, interfejs w React.

Stan (etap 1): mapa pasma na żywo z HackRF (sprzętowy tryb sweep) i RTL-SDR (przemiatanie programowe), detektor
sygnałów, lista "Wokół Ciebie" z opisem pasm, inwentarz w IndexedDB z pozycją GPS
(w sesjach: każde miejsce osobno, `app/src/visits.ts`),
nazwy i notatki do sygnałów, odcisk radia (jego własne kreski nagrane bez anteny). Każda grupa usług ma własną
podstronę (`/radio`, `/cellular`…, adresy po angielsku, niezależne od języka interfejsu), karta sygnału otwiera
się w panelu z prawej. Kanał APRS, kanały VDL2, numeracja kanałów TV i plan pasm zależą od regionu (z ustawień
albo zgadnięty z sieci komórkowej i strefy czasowej). Interfejs jest po angielsku i po polsku (teksty w kodzie po
angielsku, tłumaczenie w `app/src/locales/pl/`). Hosting musi kierować nieznane ścieżki na `index.html`.
HackRF sprawdzony w Chrome 2026-12-03: przebieg 1–6000 MHz co 0,75 s, 13,3 MB/s z USB, dane zgodne z
`hackrf_sweep` (mediana różnicy poziomu -0,06 dB). RTL-SDR jeszcze niesprawdzony na sprzęcie.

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
(`cargo install wasm-bindgen-cli --version 0.2.130`). Dekodery 433/868 MHz to rtl_433 (GPL-2.0) skompilowany
Emscriptenem: przy pierwszym `npm run dev` skrypt `scripts/build-rtl433.sh` pobiera wersję 25.12 i buduje ją do
`src/rtl433/` (poza gitem). Potrzebny `emcc` (`brew install emscripten`) i Python 3.10+, który skrypt sam wskaże. Pod `http://localhost:5180/?demo` działa syntetyczny HackRF:
cały tor po USB jest prawdziwy, tylko dane są wygenerowane.

- `dsp/` - crate Rust: składanie przebiegów sweep (`sweep.rs`), programowy sweep RTL-SDR (`rtl_sweep.rs`),
  detektor (`detector.rs`). `cargo test` w katalogu `dsp/`; `cargo run --release --example csv -- plik.csv` puszcza
  detektor na nagraniu z `hackrf_sweep -r`.
- Rozpoznawanie: cechy sygnału (`features.rs`) i klasa (`classify.rs`), potwierdzane dekoderami: RDS (`rds.rs`), LTE PCI (`lte.rs`), BLE (`ble.rs`), ADS-B (`adsb.rs`), TETRA (`tetra.rs`), DECT (`dect.rs`), AM (`am.rs`), a także beacony Wi-Fi 802.11b i 802.11a/g OFDM (`wifi.rs`, `wifi_ofdm.rs`, `cargo run --release --example wifi -- nagranie.cs8
  2437`, nagranie 20 MS/s) i FIC DAB z nazwami stacji (`dab.rs`, `cargo run --release --example dab --
  nagranie.cs8`, nagranie 2,048 MS/s na środku bloku), i symbol P1 DVB-T2 (`dvbt2.rs`, `--example dvbt2`,
  nagranie 64/7 MS/s na środku kanału), i LoRa z nagłówkami LoRaWAN i Meshtastic (`lora.rs`, `lora_mac.rs`; czułość:
  `cargo test --release lora::tests::sensitivity -- --ignored --nocapture`). `--example identify` puszcza całą ścieżkę
  rozpoznania z aplikacji.
- Słuchanie: radio FM z RDS (`fm.rs`, `rds.rs`) i odbiornik do ręcznego słuchania NFM, AM, USB, LSB i CW z
  wyborem szerokości i blokadą szumu (`receiver.rs`).
- Nagrania IQ z karty sygnału jako archiwa SigMF (`app/src/sigmf.ts`): próbki ci8 i opis z tym, co rozpoznano.
- APRS na 144,800 MHz (`aprs.rs`): AFSK 1200 z kanału NFM, AX.25, pozycje (zwykłe, skompresowane, Mic-E),
  obiekty, statusy, wiadomości i pogoda; `cargo run --release --example aprs -- nagranie.cs8 144.5 2e6`.
  W aplikacji nasłuch na stronie Łączność: stacje na mapie i liście, zapamiętywane między sesjami.
- VDL Mode 2 (`vdl2.rs`): łącze danych samolotów na 136,725–136,975 MHz, wszystkie cztery europejskie kanały
  naraz: adresy ICAO samolotów i stacji naziemnych, wiadomości ACARS (rejestracja, lot, etykieta, treść).
  Koherentna demodulacja D8PSK, Reed–Solomon z wymazaniami, ramki AVLC i CRC ACARS.
  `cargo run --release --example vdl2 -- nagranie.cs8 134 8e6`. W aplikacji "Nasłuchuj VDL2" na stronie Lotnictwo.
- Radiosondy Vaisala RS41 na 400–406 MHz (`rs41.rs`): numer sondy, pozycja, wysokość, wznoszenie i dryf z GPS
  sondy (bloki ramki z CRC, ECEF na WGS-84), ślad lotu na mapie i przybliżone miejsce lądowania przy opadaniu.
  Rozpoznawanie z krótkiego nagrania i "Śledź sondę" na karcie sygnału.
- DMR (`dmr.rs`): jawna sygnalizacja ETSI DMR bez dźwięku: kto nadaje (przemiennik, radiotelefony, tryb
  bezpośredni), kod koloru, typy burstów i z nagłówków rozmów grupa albo wywoływane radio i numer dzwoniącego
  (BPTC(196,96), RS(12,9)). Próba przy rozpoznawaniu wąskich sygnałów w pasmach profesjonalnych i długi nasłuch
  z karty sygnału. `cargo run --release --example dmr -- --scan nagranie.cs8 435 10e6` szuka DMR na każdym
  zajętym kanale szerokiego nagrania.
- GSM (`gsm.rs`): z nośnej rozgłoszeniowej stacji bazowej BSIC, numer ramki i informacje systemowe: sieć
  (MCC-MNC), obszar (LAC), numer komórki, kanały sąsiadów; FCCH, SCH (CRC-10) i BCCH (kod Fire) z korektorem
  Viterbiego dla GMSK. `cargo run --release --example gsm -- nagranie.cs8 952.35 2166666.6667 952.8`.
- LTE (`lte_cell.rs`, `turbo.rs`): z nośnej MIB (szerokość, liczba anten, PHICH, numer ramki) i SIB1: sieć
  (MCC-MNC), obszar (TAC), numer komórki (eNodeB i sektor), pasmo, minimalny poziom sygnału i lista dalszych
  bloków SIB. Droga jak w telefonie: PSS i SSS, PBCH (kod splotowy z zawijaniem), PCFICH, wspólna przestrzeń
  wyszukiwania PDCCH dla SI-RNTI (DCI 1A i 1C), PDSCH z turbo kodem (max-log-MAP) i łączeniem wersji
  redundancji; 1, 2 i 4 porty anten (SFBC). `cargo run --release --example lte_cell -- nagranie.cs8 801 20e6 796`.
  W aplikacji przy rozpoznawaniu; nośną, której SIB1 nie zmieścił się w przechwycie, aplikacja nagrywa jeszcze
  raz, wycentrowaną.
- VOR i ILS na 108–118 MHz (`vor.rs`): z 20 s wąskiego zapisu znak radiolatarni w Morse'ie (1020 Hz) i radial,
  czyli kierunek magnetyczny od VOR do Ciebie (faza 30 Hz z AM względem 30 Hz z FM podnośnej 9960 Hz); dla
  localizera ILS różnica głębokości 90 i 150 Hz. Zapis wąski robi worker radia: 2 MS/s decymowane w locie do
  125 kS/s (`NarrowCapture`).
- Pozycja z odbiornika GPS na USB (NMEA przez Web Serial, `app/src/gps.ts`, `nmea.ts`) zamiast lokalizacji
  z przeglądarki, a na karcie sygnału ślady: mapa miejsc, w których go słychać, z siłą odbioru i zgrubnym
  położeniem nadajnika (`locate.ts`). Testy części w TypeScripcie: `npm test` w `app/` (Node 22).
- `app/src/radio/` - sterowniki przez WebUSB: HackRF (`hackrf.ts`), Airspy R2 i Mini (`airspy.ts`), Airspy HF+
  (`airspyhf.ts`), lista klonów RTL2832U z librtlsdr (`rtlsdr-ids.ts`; samo RTL-SDR prowadzi @jtarrio/webrtlsdr),
  workery radiów oraz analizy. Oba Airspy na razie tylko przemiatają pasmo, programowo jak RTL-SDR; na sprzęcie
  jeszcze niesprawdzone.
- `app/tools/hackrf-probe.ts` - ten sam sterownik uruchomiony w Node przez pakiet `usb`, do sprawdzenia
  sprzętu bez przeglądarki: `node --experimental-strip-types tools/hackrf-probe.ts 10`. Dla Airspy to samo robi
  `tools/airspy-probe.ts [od MHz] [do MHz] [przebiegi] [wzmocnienie dB | agc]`: przemiata (domyślnie FM albo
  3-30 MHz na HF+) i wypisuje znalezione sygnały.

Kod aplikacji i crate'a jest po angielsku.
