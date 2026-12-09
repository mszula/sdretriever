# SDRetriever - koncepcja: co nadaje wokół mnie

Notatka z rozpoznania przed budową webowej aplikacji do HackRF i RTL-SDR. Cel: zamiast klasycznego SDR (widmo,
kręcenie częstotliwością, wybór demodulacji) narzędzie, które samo przemiata pasmo, rozpoznaje sygnały, wyciąga z
nich informacje i pozwala je oznaczać. Tryb eksperta (widmo, wodospad, ustawienia) zostaje, ale jako dodatek do
konkretnego sygnału, a nie punkt wyjścia. Stan na 2026-12-03.

## Decyzje

1. **Aplikacja webowa bez backendu**, uruchamiana lokalnie na Macu w Chrome. Radia przez WebUSB, całe DSP,
   dekodery i baza w przeglądarce. Serwujemy tylko pliki statyczne (Vite).
2. **HackRF i RTL-SDR**, oba naraz albo każdy osobno.
3. **GPS przy obserwacjach.**
4. **React + TypeScript** w interfejsie, **Rust → WASM** w DSP i dekoderach.
5. **Kolejność:** najpierw inwentarz "Wokół mnie", bo to wyróżnia SDRetrievera na tle innych narzędzi. Jako pierwszy
   pełny typ karty FM + RDS: szybko daje efekt (nazwa stacji, co gra, słuchanie) i sprawdza cały tor od radia
   do karty.
6. **Kod aplikacji w tym repo:** `app/` (React) i `dsp/` (crate w Ruście).

## Co już jest

Przed aplikacją powstały, poza tym repo, dekodery w numpy sprawdzone na żywym sygnale (RDS, TETRA z mapą
i sąsiadami, LTE PCI, BLE, ADS-B, DECT, AM), szkielet DAB, przegląd pasma przez `hackrf_sweep` z opisem wg
polskiego planu pasm i nasłuch 868 MHz przez `rtl_433`. W przeglądarce Python nie zadziała, więc dekodery
przenosimy do Rusta. Zysk: znana logika, stałe i pułapki są już rozpracowane, a każdy port da się
sprawdzić, puszczając to samo nagranie przez obie wersje.

Na rynku (stan z grudnia 2026):

- **BrowSDR** (hackrf.app, jLynx, AGPL-3.0) - HackRF i RTL-SDR przez WebUSB, DSP w Rust/WASM w Web Workerach,
  kilka VFO naraz, dekodery ADS-B, AIS, ACARS, RS41, BLE, DMR, część rtl_433 przepisana do Rusta, transkrypcja
  mowy przez Whisper.
- **Antennaut** - przeglądarka + WebUSB, RTL-SDR i HackRF, dekodery ADS-B, AIS, APRS, ACARS, FT8, SSTV, POCSAG,
  RS41, 433/868, LoRa (Meshtastic, MeshCore).
- **OpenWebRX+** - serwer z interfejsem webowym, kilkanaście dekoderów, dekodowanie w tle.
- **SDR++, SDRangel** - klasyczne aplikacje desktopowe.
- Pomysł automatycznej identyfikacji nie jest nowy: Michael Ossmann (twórca HackRF) mówił o tym na Black Hat 2017
  ("What's on the Wireless?"), ale z tego nie powstało narzędzie dla zwykłego użytkownika.

Wniosek: dekodery to dziś towar, a BrowSDR i Antennaut pokazują, że w przeglądarce da się je uruchomić przy
pełnej szybkości HackRF. Wszystkie te narzędzia dalej działają według schematu "ustaw częstotliwość, wybierz
tryb". Nie znalazłem żadnego, który robi inwentarz nadajników wokół użytkownika: sam szuka, rozpoznaje, pamięta
historię i pozwala oznaczać. Tu jest miejsce dla SDRetrievera.

## Ograniczenia sprzętu

| | HackRF One | RTL-SDR (R820T/R828D) | Airspy R2 / Mini | Airspy HF+ |
|---|---|---|---|---|
| Zakres | 1-6000 MHz (realnie od ok. 30 MHz) | 24-1766 MHz (V4: KF przez wbudowany konwerter) | 24-1800 MHz | 0,01-31 i 60-260 MHz |
| Szerokość naraz | do 20 MHz | do ok. 2,4 MHz | 10 MHz (Mini: 6 MHz) | do ok. 0,9 MHz |
| Przetwornik | 8 bit, ok. 48 dB dynamiki | 8 bit | 12 bit | 16 bit na wyjściu |
| Przemiatanie | sprzętowy tryb sweep, ok. 8 GHz/s, sama moc | brak, tylko programowo przestrajając co ok. 2 MHz | brak, programowo co ok. 7,6 MHz | brak, programowo co 0,3-0,6 MHz |
| Rola w SDRetrieverze | zwiadowca i szerokie przechwyty | stały słuchacz | drugi zwiadowca (na razie samo przemiatanie) | fale krótkie (na razie samo przemiatanie) |

Co z tego wynika:

1. **Harmonogram jako rdzeń.** Żadne radio nie słyszy wszystkiego naraz, więc aplikacja dzieli urządzenia w
   czasie i między sobą. HackRF przemiata 1-6000 MHz i robi szerokie przechwyty (LTE, DVB-T2, DAB, BLE, Wi-Fi).
   RTL-SDR obsługuje to, co wymaga ciągłości: dźwięk, ADS-B, 433/868, dłuższe nasłuchy. Słuchasz stacji na
   RTL-SDR, a HackRF dalej skanuje. Z jednym urządzeniem wszystko działa, tylko po kolei. Interfejs pokazuje, co
   każde radio robi w tej chwili.
2. **Pamięć zamiast ponownej analizy.** Przemiatanie trwa ok. 0,75 s na całe pasmo, ale każde rozpoznanie to
   przestrojenie i przechwyt 0,2-2 s. Przy 500 wykrytych sygnałach pełna analiza trwa minuty, więc znane sygnały
   tylko potwierdzamy, a nowe i zmienione idą pierwsze.
3. **Wzmocnienie automatycznie per pasmo.** Przy przesterowaniu wychodzą fałszywe "nadajniki" (README), więc
   tablica wzmocnień zamiast suwaka.
4. **Szpilka DC.** Przechwyty z HackRF z nośną odsuniętą od środka, jak w obecnych dekoderach.
5. **Szerokie sygnały na granicy.** DVB-T2 (8 MHz) mieści się z zapasem. Nośna LTE 20 MHz w 20 MS/s już na
   styk: PSS/SSS/MIB są w środkowym 1,08 MHz, ale pełny SIB1 dla nośnych 20 MHz może nie wyjść.
6. **Fale krótkie.** HackRF słaby poniżej ok. 30 MHz. Jeśli RTL-SDR to V4, KF przechodzi na niego (do
   sprawdzenia, czy biblioteka WebUSB obsługuje jego konwerter).

## Interfejs

Ekrany zamiast trybów demodulacji:

- **Wokół mnie** (ekran główny). Karty rozpoznanych źródeł pogrupowane po kategoriach: radio, telewizja,
  telefonia, lotnictwo, IoT, służby, krótkofalowcy, satelity, nieznane. Karta mówi po ludzku, co to jest i co
  niesie: "Radio Demo 100,0 MHz, gra: ...", "Multipleks DAB+ 12A, 12 stacji", "Maszt LTE Play, B20, PCI 250",
  "Czujnik pogody Nexus 433,92 MHz, 4,2°C", "Samolot LOT3AB, FL350". Do tego siła sygnału w czasie, pierwsze i
  ostatnie wystąpienie, pewność rozpoznania.
- **Mapa eteru.** Pas 1-6000 MHz w skali logarytmicznej z kolorowymi blokami zamiast surowego wodospadu.
  Klik w blok przenosi do karty.
- **Mapa.** Samoloty, radiosondy, statki, przeloty satelitów, nadajniki stacjonarne z baz (maszty LTE,
  nadajniki FM i DVB-T) i **ślady z wycieczek**: gdzie dany sygnał było słychać i jak mocno. Z kilku punktów
  wychodzi zgrubne położenie nadajnika.
- **Dziennik.** Oś czasu zdarzeń: "14:02 nowy sygnał 433,92 MHz, czujnik temperatury", "14:05 przelot
  Meteor-M N2-4 za 12 min", "radiosonda z Legionowa 12 km od Ciebie".
- **Karta sygnału (dossier).** Co rozpoznało i dlaczego (hipotezy z uzasadnieniem), zdekodowane pola, wycinek
  widma i IQ, historia, miejsca odbioru, etykieta i notatki, przycisk "słuchaj".
- **Warsztat.** Klasyczne widmo, wodospad, ręczne strojenie, wzmocnienia, nagrywanie IQ. Otwierany z karty
  sygnału, już nastawiony na ten sygnał.
- **Flagi i obserwowane.** Etykiety użytkownika zasilają lokalną bazę odcisków, a "powiadom, gdy pojawi się X"
  daje alerty (Notification API).

## Jak rozpoznawać sygnały

Po tym, jak sygnał wygląda i co da się z niego zdekodować, a nie po częstotliwości. Plany pasm różnią się między
krajami (FM w Japonii od 76 MHz, OIRT 66–74 MHz, ISM 433 MHz w Europie i 915 MHz w USA), a SDRetriever ma docelowo
działać u każdego. Decyzja z 2026-12-03.

1. **Wykrycie w przemiataniu.** Detektor (`dsp/src/detector.rs`) daje kandydatów: zakres, szczyt, charakter
   (ciągły, przerywany, paczki).
2. **Wycinek IQ.** Harmonogram w przerwach skanu nagrywa krótkie IQ wokół kandydatów: wąskie razem po kilka w
   4,56 MS/s przez 1,5 s, szerokie w 20 MS/s przez 80 ms. Wzmocnienie ustawia się samo (cel: RMS ok. 20 poziomów
   przetwornika, bez obcinania).
3. **Cechy** (`dsp/src/features.rs`): szerokość zajmowana (99% mocy), płaskość widma, nośna w środku, obwiednia
   (stała jak FM/FSK albo zmienna jak OFDM/AM), paczki i ich rytm, OFDM z przedrostka cyklicznego (czas symbolu
   wprost wskazuje standard: Wi-Fi 3,2 µs, LTE/NR 66,7 µs, DAB 1 ms, DVB-T/T2 112–3584 µs, ISDB-T), pilot
   stereo 19 kHz i RDS, poziomy i szybkość FSK.
4. **Klasa z dowodami** (`dsp/src/classify.rs`): klasa, rodzina, pewność i lista dowodów jako klucze z liczbami.
   Słowa do nich są w `app/src/classes.ts`, więc inny język to druga tabela.
5. **Potwierdzenie dekoderem.** Poprawne CRC albo synchronizacja to pewne rozpoznanie (RDS → konkretna stacja
   FM; dalej PSS → LTE, BSCH → TETRA itd.).
6. **Plan pasm jako podpowiedź.** Tylko w szczegółach i dla sygnałów jeszcze niesprawdzonych, z regionu
   wybranego w ustawieniach (na razie Polska albo wyłączone). Nazwy sygnału z niego nie bierzemy.
7. **Bazy zewnętrzne** (później): pozwolenia radiowe, BTSearch, FMLIST, SatNOGS DB, Signal Identification Wiki,
   też zależnie od kraju.

Na prawdziwym sygnale (korpus `skany/korpus/`, antena w słabym miejscu): LTE na 813,5 MHz i blok 945–951 MHz
rozpoznane po symbolu 66,7 µs (polski plan nazywa ten drugi "GSM/LTE 900"), na 2,4 GHz OFDM z parametrami
DVB-T 8K (prawdopodobnie bezprzewodowa kamera albo nadajnik wideo), brak fałszywych OFDM w paśmie lotniczym.
Pułapki, które wyszły po drodze: okresowy sygnał (grzebień zakłóceń, ton testowy) też pasuje do przedrostka,
więc sprawdzamy, czy przy 2·Tu korelacja znika; artefakty transferów USB HackRF (ok. 412,8 µs) to nie OFDM.

Klasyfikator ML (np. modele z TorchSig) ma sens dopiero dla nieznanych sygnałów, później.

## Sygnały: co, czym i jak trudno

W kolumnie "Wzorzec" są projekty, z których bierzemy algorytm. W przeglądarce każdy trzeba przenieść do Rusta albo
skompilować do WASM (C/C++ przez Emscripten). "Jest" znaczy, że dekoder działa w SDRetrieverze w Pythonie i zostaje
do przeniesienia, "łatwe" - gotowy wzorzec do przeniesienia lub kompilacji, "średnie" - trzeba coś dopisać,
"trudne" - duża praca albo ograniczenia sprzętu. Radio: H = HackRF, R = RTL-SDR.

| Sygnał | MHz | Co da się wyciągnąć | Wzorzec | Radio | Trudność |
|---|---|---|---|---|---|
| FM + RDS | 87,5-108 | nazwa, RadioText (co gra), PI → nadajnik, dźwięk | własne | H R | jest |
| DAB+ | 174-240 | multipleks, stacje, co gra (DLS), slajdy, dźwięk | welle.io (C++ → WASM) albo własny; HE-AAC przez WebCodecs do sprawdzenia | H | średnie |
| DVB-T2 | 470-694 | kanał, parametry (FFT, GI, PLP), jakość; nazwy kanałów dopiero z pełnego dekodu | rozpoznanie własne; pełny dekod wg gr-dvbs2rx | H | trudne |
| AM, fale krótkie | 0,5-30 | stacje, dźwięk, FT8/WSPR | własne, ft8_lib (C) | R (V4) | trudne sprzętowo |
| Lotnictwo głos | 118-137 | aktywne kanały, ATIS, dźwięk | własne | H R | jest |
| ADS-B | 1090 | znak, wysokość, pozycja → mapa | własne | R H | jest |
| VOR, ILS | 108-118 | znak radiolatarni (Morse), radial, czyli kierunek od VOR do Ciebie; localizer: strona osi podejścia | własny (`vor.rs`) | H | jest |
| VDL2 | 136,725–136,975 | samoloty (ICAO, rejestracja, lot), stacje naziemne, wiadomości ACARS | własny (`vdl2.rs`), wzorem dumpvdl2 i libacars | H | jest |
| ACARS (VHF) | 131,525, 131,725 | wiadomości z samolotów | acarsdec (C) | R | łatwe |
| AIS | 161,975, 162,025 | statki → mapa (jeśli w zasięgu jest woda) | AIS-catcher (C++) | R | łatwe |
| Radiosondy | 400-406 | RS41: numer, pozycja, wysokość, wznoszenie, dryf, ślad lotu, przybliżone lądowanie (bez PTU) | własny (`rs41.rs`), wzorem rs1729 | H | jest |
| APRS | 144,800 | stacje krótkofalowców, pozycje, pogoda | własny (`aprs.rs`), wzorem direwolf | H | jest |
| Krótkofalowcy, PMR446, CB | 27, 144-146, 430-440, 446 | aktywne kanały, przemienniki, CTCSS, dźwięk | własny demod FM/AM | R H | łatwe |
| Pagery POCSAG/FLEX | różne | wykrycie i parametry | multimon-ng (C) | R | łatwe |
| ISM 433/868 | 433,92, 868 | czujniki pogody, piloty, TPMS, alarmy (ponad 200 protokołów) | rtl_433 (C99, oficjalnego WASM brak) | R H | średnie |
| LoRa, Meshtastic, MeshCore | 868 (Meshtastic 869,525) | wykrycie chirpów, SF/BW; Meshtastic na publicznym kanale: węzły, pozycje, telemetria | gr-lora_sdr, meshtastic-sniffer (C) | R H | średnie |
| wM-Bus | 868,95, 169,4 | ID i producent licznika | rtl_433 | R | łatwe |
| LTE | 700-2600 | PCI; z MIB szerokość i anteny, z SIB1 operator, TAC, eNodeB i sektor → lokalizacja masztu | własny (`lte.rs`, `lte_cell.rs`, `turbo.rs`), wzorem srsRAN | H | jest |
| 5G NR | 700, 3400-3800 | PCI z bloku SSB | własny | H | średnie |
| GSM | 900, 1800 | operator, LAC, CI, BSIC, kanały sąsiadów | własny (`gsm.rs`), wzorem gr-gsm i osmocom | H | jest |
| TETRA | 380-395, 410-430 | sieć, kolor, LA, sąsiedzi, zajętość szczelin | własne | H R | jest |
| DMR | 136-174, 400-480 | kto nadaje, kod koloru, grupy, ID radiotelefonów (bez dźwięku) | własny (`dmr.rs`), wzorem dsd i MMDVM | H | jest |
| dPMR, NXDN | 146-174, 410-470 | kod koloru, grupy, ID radiotelefonów | dsd-fme (C) | R | średnie |
| DECT | 1880-1900 | stacje bazowe, RFPI, producent | własne | H | jest |
| BLE | 2402-2480 | urządzenia, producent, Find My | własne | H | jest |
| Wi-Fi | 2400, 5000 | sieci (SSID z beaconów), kanały, zajętość | gr-ieee802-11 | H | średnie |
| Zigbee, Thread | 2405-2480 | sieci (PAN ID), urządzenia | własny (O-QPSK 2 Mchip/s) | H | średnie |
| Meteor-M LRPT | 137,1, 137,9 | zdjęcia Ziemi | SatDump (za duży na WASM, własny dekoder) + prognoza przelotów | R H | trudne, antena QFH |
| NOAA APT | 137 | nic: ostatni NOAA-15 wyłączony 19.08.2025 | - | - | - |
| ISS, cubesaty | 145,8, 435-438 | SSTV, APRS, telemetria | SatNOGS DB | R H | średnie |
| Iridium, Inmarsat | 1616-1626, 1525-1559 | ramki Iridium, komunikaty morskie Inmarsat EGC | gr-iridium, JAERO | H | średnie, antena patch |
| GNSS | 1176-1602 | samo wykrycie | - | H | - |
| Nieznane OOK/FSK | dowolne | parametry, bity, porównanie z odciskami | własny analizator w stylu Universal Radio Hacker | H R | średnie |

## Architektura

Wszystko w jednej karcie Chrome, ciężka praca w Web Workerach:

```
Chrome, localhost (Vite)
 ├─ wątek UI: React + TS, WebGL (widmo, mapa eteru), MapLibre (mapa), Web Audio (dźwięk)
 ├─ worker radia HackRF: WebUSB, tryb sweep i odbiór IQ
 ├─ worker radia RTL-SDR: WebUSB (@jtarrio/webrtlsdr), odbiór IQ
 ├─ worker radia Airspy (R2, Mini, HF+): WebUSB, własne sterowniki według libairspy i libairspyhf
 ├─ koordynator: harmonogram, kolejka kandydatów, przydział zadań do radiów
 ├─ workery DSP: detektor sygnałów, identyfikatory, dekodery (Rust → WASM, instancja na worker)
 └─ pamięć: IndexedDB (emitery, obserwacje, zdarzenia, etykiety), OPFS (wycinki IQ w SigMF)
```

1. **WebUSB w workerach.** Chrome wystawia WebUSB w dedicated workerach; zgodę na urządzenie trzeba raz dać w
   oknie (`requestDevice`), potem worker otwiera je sam. Na Macu żaden sterownik systemowy nie zajmuje HackRF
   ani RTL-SDR, więc nic nie trzeba instalować. Urządzenie może trzymać tylko jeden program naraz (BrowSDR,
   SDR++ i `hackrf_sweep` muszą być zamknięte).
2. **Przepływ próbek.** HackRF przy 20 MS/s to 40 MB/s. Między workerami bufory pierścieniowe na
   SharedArrayBuffer, co wymaga nagłówków COOP/COEP (Vite je ustawi). BrowSDR pokazuje, że taka przepustowość w
   Chrome jest osiągalna.
3. **"Przechwyć i przeanalizuj" zamiast ciągłego strumienia.** Rozpoznawanie pracuje na krótkich kawałkach IQ,
   strumień jest potrzebny tylko przy słuchaniu i usługach ciągłych. Do słuchania stroimy radio na niskie
   próbkowanie (2-2,4 MS/s), żeby nie filtrować 20 MS/s w JS.
4. **DSP w Ruście.** Crate `dsp/` z FFT (rustfft), filtrami, demodulatorami, detektorem i dekoderami,
   kompilowany przez wasm-bindgen do `wasm32-unknown-unknown` z SIMD (`+simd128`), tak jak BrowSDR i
   hackrf-sweep-webusb. Równoległość przez kilka workerów z osobnymi instancjami WASM, bez wątków w samym WASM
   (te wymagają nightly i komplikują budowanie). TS zostaje w interfejsie, harmonogramie i sterownikach USB:
   WebUSB to API JS, a transfer i tak kończy się kopią bufora do pamięci WASM. Ten sam crate kompiluje się
   natywnie, więc `cargo test` puszcza dekodery na nagraniach cs8 i porównuje z wynikami Pythona bez
   przeglądarki. Dekodery w C (rtl_433, multimon-ng, rs1729, dsd-fme) kompilujemy Emscriptenem do osobnych
   modułów zamiast przepisywać.
5. **Wtyczki dekoderów.** Każdy deklaruje: jakie hipotezy obsługuje, jakiej szerokości, częstotliwości
   próbkowania i czasu przechwytu potrzebuje, które radio się nadaje, jakie pola zwraca i jak wygląda klucz
   tożsamości emitera (FM: PI + częstotliwość, LTE: EARFCN + PCI, TETRA: MCC/MNC + nośna + kolor, ISM: model + ID,
   ADS-B: ICAO). Dzięki kluczowi kolejna obserwacja trafia do tej samej karty zamiast tworzyć nową.
6. **GPS.** Geolocation API (na Macu pozycja z Wi-Fi, dokładność rzędu kilkudziesięciu metrów, wymaga zgody) jako
   domyślne źródło. Na wycieczki odbiornik GPS na USB (NMEA) przez Web Serial: dokładniej i bez internetu. Każda
   obserwacja zapisuje pozycję i jej dokładność. Zrobione w etapie 4 (`gps.ts`, `nmea.ts`).
7. **Offline.** PWA z service workerem, więc w terenie działa bez sieci. Dane statyczne (plan pasm, bazy UKE)
   są w paczce; podkład mapy wymaga sieci albo wcześniej zapisanego obszaru.
8. **Eksport.** Baza do JSON i nagrania w SigMF, żeby niczego nie trzymać tylko w przeglądarce.

## Ryzyka

- **Tylko Chrome/Edge.** WebUSB i Web Serial nie działają w Safari ani Firefoksie.
- **Karta musi być otwarta.** Chrome dławi timery w kartach w tle. Praca w workerach i osobne okno PWA powinny
  wystarczyć, ale zachowanie transferów USB w tle trzeba sprawdzić w etapie 1.
- **Przepustowość 20 MS/s przez WebUSB i kopie do WASM.** Do zmierzenia w etapie 1.
- **Toolchain.** Rust z Homebrew ma tylko cel `aarch64-apple-darwin`; do WASM trzeba rustupa z celem
  `wasm32-unknown-unknown` i wasm-bindgen-cli (albo wasm-pack). Emscripten z Homebrew jest zainstalowany, ale
  `emcc` kończy się błędem, do naprawy przed modułami w C (etap 3).
- **Licencje.** rtl_433 i multimon-ng są na GPL-2.0, BrowSDR na AGPL-3.0. Do prywatnego użytku bez znaczenia;
  przy publikacji całość musiałaby przejść na zgodną licencję.
- **Biblioteka WebUSB dla HackRF.** Dla RTL-SDR jest gotowa i utrzymywana (@jtarrio/webrtlsdr). Dla HackRF są
  przykłady (hackrf-sweep-webusb, BrowSDR), ale licencji pierwszego nie sprawdziłem, a drugi to AGPL. Najpewniej
  piszemy własny cienki sterownik: protokół libhackrf to kilkanaście żądań kontrolnych i transfer bulk.

## Zakres prawny

Zostaje zasada z README: systemy publiczne i rozgłoszeniowe (radio, TV, ADS-B, AIS, APRS, krótkofalowcy,
radiosondy, satelity pogodowe) dekodujemy w całości. Systemy niepubliczne (LTE, GSM, TETRA, DMR, pagery,
LoRaWAN, wM-Bus) tylko do poziomu jawnych metadanych rozgłoszeniowych, bez treści, bo obowiązuje tajemnica
komunikacji z Prawa komunikacji elektronicznej. To nie jest porada prawna, tylko bezpieczne ustawienie domyślne.
Szara strefa do świadomej decyzji: treść z publicznego kanału Meshtastic (domyślny klucz jest jawny z założenia).
Decyzja z 2026-12-06: z publicznego kanału czytamy, co węzeł mówi o sobie (nazwę, płytkę, rolę, baterię,
odczyty czujników i to, że udostępnia pozycję), ale bez treści wiadomości tekstowych i bez współrzędnych.
Kanały prywatne zostają przy jawnym nagłówku.

## Źródła

- [BrowSDR (GitHub)](https://github.com/jLynx/BrowSDR),
  [aktualizacja z dekoderami (rtl-sdr.com)](https://www.rtl-sdr.com/browsdr-update-multi-sdr-support-limesdr-and-decoders-for-ads-b-ais-acars-rs41-rtl_433-ble-and-dmr/)
- [Antennaut (rtl-sdr.com)](https://www.rtl-sdr.com/antennaut-a-browser-based-rtl-sdr-and-hackrf-receiver-with-ads-b-ais-ft8-lora-and-more-decoders-built-in/)
- [OpenWebRX+ (GitHub)](https://github.com/luarvique/openwebrx)
- [Ossmann, "What's on the Wireless? Automating RF Signal Identification" (Black Hat 2017)](https://www.blackhat.com/docs/us-17/wednesday/us-17-Ossmann-Whats-On-The-Wireless-Automating-RF-Signal-Identification-wp.pdf)
- [@jtarrio/webrtlsdr](https://socket.dev/npm/package/@jtarrio/webrtlsdr), [hackrf-sweep-webusb](https://github.com/cho45/hackrf-sweep-webusb)
- [WebUSB w dedicated workerach (Chromium)](https://groups.google.com/a/chromium.org/g/blink-dev/c/dKj0z6n6n5s/m/s7s7j5D0BQAJ),
  [WebUSB (Chrome Developers)](https://developer.chrome.com/docs/capabilities/usb)
- [TorchSig](https://github.com/torchdsp/torchsig), [Large Scale RF Signal Classification](https://arxiv.org/abs/2207.09918)
- [LTE-Cell-Scanner](https://awesome.ecosyste.ms/projects/github.com%2FJiaoXianjun%2FLTE-Cell-Scanner)
- [gr-dvbs2rx (DVB-S2/T2)](https://github.com/drmpeg/gr-dvbs2rx)
- [NOAA: wyłączenie satelitów POES](https://www.nesdis.noaa.gov/news/legacy-orbit-noaa-decommissions-the-poes-satellite-constellation),
  [Meteor-M N2-4 (WMO OSCAR)](https://space.oscar.wmo.int/satellites/view/meteor_m_n2_4)
- [meshtastic-sniffer](https://github.com/alphafox02/meshtastic-sniffer),
  [Meshtastic przez GNU Radio (Jeff Geerling)](https://www.jeffgeerling.com/blog/2025/decoding-meshtastic-gnuradio-on-raspberry-pi/)
- [welle.io](https://github.com/albrechtl/welle.io)
