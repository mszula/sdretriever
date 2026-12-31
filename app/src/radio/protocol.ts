// Messages between the main thread and the radio / analysis workers.

import type { Recording } from "../recordings.ts";
import type { ShortWaves } from "./spec.ts";

/** One connected radio: its kind (radios.ts) for the first of each ("hackrf", "rtlsdr"), then "rtlsdr-2", "rtlsdr-3"…, so
 *  fingerprints and sessions saved before several radios of a kind were possible still match. */
export type RadioId = string;

/** `auto`: LNA and VGA set by the sweep itself (sweep-gain.ts); `lna` and `vga` wait for when it is off. The
 *  amplifier is always the user's. Every HackRF gets the same ones: each takes the step of its LNA nearest to `lna`. */
export type HackrfGains = { lna: number; vga: number; amp: boolean; auto: boolean };

export type ScanSettings = {
  loMhz: number;
  hiMhz: number;
  binHz: number;
  hackrf: HackrfGains;
  /** Tuner gain in dB, null = AGC. */
  rtlGain: number | null;
  /** Bands (MHz) the sweep may leave out: the known steady transmitters' (HackRF; whole 20 MHz steps only). */
  skipMhz?: [number, number][];
  /** Only these bands (MHz): a screen's "sweep only this" (HackRF; steps that touch them). */
  focusMhz?: [number, number][];
};

/** Bin grid of one radio's sweep rows. */
export type Grid = { startHz: number; binHz: number; bins: number };

export type ToRadio =
  /** `nth`: which of the devices with these ids and serial (cheap RTL sticks all say "00000001"). `recording`: what to
   *  play, for the one that is no device. */
  | { type: "open"; vendorId: number; productId: number; serial: string; nth?: number; shortWaves?: ShortWaves; recording?: Recording }
  | { type: "scan"; settings: ScanSettings }
  /** New gains for the running sweep, applied on the fly. */
  | { type: "gains"; hackrf: HackrfGains; rtlGain: number | null }
  | { type: "stop" }
  | { type: "close" }
  /** Stop the sweep while recognition captures one signal after another, then carry on (a software sweep from where
   *  it was). */
  | { type: "hold"; on: boolean }
  /** Pause the sweep, record IQ around `centerHz` (gain set automatically), resume. `dvbtHz`: no IQ, but the DVB-T channel
   *  of that width as the radio's own demodulator receives it. */
  | { type: "capture"; id: number; centerHz: number; sampleRate: number; seconds: number; narrow?: boolean; filterHz?: number; pulses?: boolean; dvbtHz?: number }
  /** The last seconds of what the running session receives, `bytes` of it at most: answered like a capture. */
  | { type: "keepLast"; id: number; bytes: number }
  /** Pause the sweep and play a channel (`deemphasisUs` for broadcast FM: 50 or 75 depending on the region). A new
   *  frequency within the band already tuned only swaps the demodulator; the radio keeps streaming. DAB: `freqHz`
   *  is the ensemble's block centre, another station of it (`settings.dabSid`) needs no retuning. */
  | { type: "listen"; freqHz: number; settings: ListenSettings; deemphasisUs: number }
  | { type: "stopListen" }
  /** Pause the sweep and watch a multiplex: `freqHz` its channel's centre, `widthHz` its width, `service` the
   *  programme to show by its service id (null: none yet). Another programme of the same channel needs no retuning. */
  | { type: "watch"; system: TvSystem; freqHz: number; widthHz: number; service: number | null }
  | { type: "stopWatch" }
  /** Pause the sweep and follow aircraft on Mode S (1090 MHz). `around`: where the demo's aircraft fly. */
  | { type: "track"; freqHz: number; around: { lat: number; lon: number } | null }
  | { type: "stopTrack" }
  /** Pause the sweep and listen for devices at `freqHz`: rtl_433's, LoRa, meters and Z-Wave below 1 GHz, Zigbee and Thread
   *  at 2.4 GHz (`WPAN_HZ`: over the whole band, a stretch at a time). */
  | { type: "sense"; freqHz: number }
  | { type: "stopSense" }
  /** Pause the sweep and decode APRS packets at `freqHz` (144.800 MHz). `around`: where the demo's stations are. */
  | { type: "aprs"; freqHz: number; around: { lat: number; lon: number } | null }
  | { type: "stopAprs" }
  /** Pause the sweep and decode digital voice (DMR, D-STAR, YSF, P25) on the channel at `freqHz`. */
  | { type: "dmr"; freqHz: number }
  | { type: "stopDmr" }
  /** Pause the sweep and follow radiosondes on `freqHz`. `around`: where the demo's sonde flies. */
  | { type: "sonde"; freqHz: number; around: { lat: number; lon: number } | null }
  | { type: "stopSonde" }
  /** Pause the sweep and follow a Meteor-M pass on `freqHz` for its pictures. */
  | { type: "meteor"; freqHz: number }
  | { type: "stopMeteor" }
  /** Pause the sweep and receive the pictures and texts of the geostationary weather satellite on `freqHz`. */
  | { type: "geosat"; freqHz: number }
  | { type: "stopGeosat" }
  /** Pause the sweep and show analogue video: broadcast TV in AM, `freqHz` its vision carrier, or a camera's in FM
   *  (`fm`), `freqHz` its middle. */
  | { type: "picture"; freqHz: number; fm: boolean }
  | { type: "stopPicture" }
  /** Pause the sweep and decode VDL2 on these channels (Hz, within 1 MHz of each other: the region's). */
  | { type: "vdl2"; channels: number[] }
  | { type: "stopVdl2" }
  /** Pause the sweep and decode ACARS on every channel within 1 MHz of `freqHz`. */
  | { type: "acars"; freqHz: number }
  | { type: "stopAcars" }
  /** Pause the sweep and decode HFDL on every channel in the stream around `freqHz` (hfdlStops). */
  | { type: "hfdl"; freqHz: number }
  | { type: "stopHfdl" }
  /** Pause the sweep and read what a satellite sends to aircraft on every channel in the stream around `freqHz` (aeroStops). */
  | { type: "aero"; freqHz: number }
  | { type: "stopAero" }
  /** Pause the sweep and read the time signals of long waves in the stream around `freqHz` (timecodeTuning). */
  | { type: "timecode"; freqHz: number }
  | { type: "stopTimecode" }
  /** Pause the sweep and read NAVTEX on every channel of it in the stream around `freqHz` (navtexStops). */
  | { type: "navtex"; freqHz: number }
  | { type: "stopNavtex" }
  /** Pause the sweep and read SafetyNET on every channel of it in the stream around `freqHz` (safetynetStops). */
  | { type: "safetynet"; freqHz: number }
  | { type: "stopSafetynet" }
  /** Pause the sweep and receive weather charts on every channel of theirs in the stream around `freqHz` (faxStops). */
  | { type: "fax"; freqHz: number }
  | { type: "stopFax" }
  /** Pause the sweep and read radio amateurs' FT8, FT4, JS8 and WSPR, whatever of them is in the stream around `freqHz`
   *  (hamsStops). */
  | { type: "hams"; freqHz: number }
  | { type: "stopHams" }
  /** Pause the sweep and receive SSTV pictures on every channel for them in the stream around `freqHz` (sstvStops), and on
   *  `moreHz` in FM. */
  | { type: "sstv"; freqHz: number; moreHz?: number }
  | { type: "stopSstv" }
  /** Pause the sweep and read the calls of ships (DSC) on every channel for them in the stream around `freqHz` (DSC_HZ in dsc.ts). */
  | { type: "dsc"; freqHz: number }
  | { type: "stopDsc" }
  /** Pause the sweep and read distress beacons in their band, `freqHz` its middle. */
  | { type: "sarsat"; freqHz: number }
  | { type: "stopSarsat" }
  /** Pause the sweep and count meteors, by the echoes of a carrier on `freqHz` that is too far away to be heard itself. */
  | { type: "trails"; freqHz: number }
  | { type: "stopTrails" }
  /** The hydrogen line: the radio takes turns at two places around it (hydrogen.rs). */
  | { type: "hydrogen" }
  | { type: "stopHydrogen" }
  /** Whether Galileo's satellites are the real ones (galileo.rs). `clock`: what comes is on air now, so that the computer's
   *  clock tells whether their time is right. */
  | { type: "galileo"; clock: boolean }
  | { type: "stopGalileo" }
  /** Pause the sweep and decode AIS on both its channels, `freqHz` halfway between them. `around`: where the demo's
   *  ships sail. */
  | { type: "ais"; freqHz: number; around: { lat: number; lon: number } | null }
  | { type: "stopAis" }
  /** DC on the antenna socket (RadioSpec.antennaPower). A radio opens with it off and keeps it through everything it
   *  does until told otherwise; it answers with `antennaPower`. */
  | { type: "antennaPower"; on: boolean }
  /** How far the radio's clock is off, ppm (clock.ts): from the next tuning on it is asked for f / (1 + ppm) to be on f,
   *  and everything it reports is on the true scale. Sends nothing to the radio by itself. */
  | { type: "clock"; ppm: number };

/** Wide FM (broadcast, with RDS), narrow FM, AM, upper and lower sideband, CW; DAB/DAB+ digital radio and DRM; every channel
 *  of the airband at once (airband.ts). */
export type ListenMode = "wfm" | "nfm" | "am" | "usb" | "lsb" | "cw" | "dab" | "drm" | "air";

/** Squelch: always open, open on a channel standing over the band beside it, or over a power level. */
export type SquelchKind = "off" | "auto" | "level";

export type ListenSettings = {
  mode: ListenMode;
  bandwidthHz: number;
  squelch: SquelchKind;
  squelchDb: number;
  /** DAB: the station (SId, hex) of the ensemble to play; none yet: the first one with audio. */
  dabSid?: string;
  /** Wide FM: the programme of the station's HD Radio to play in place of the analogue sound, from 1. */
  hdProgram?: number;
  /** DRM: the service to play by its identifier; none yet: the first one with audio. */
  drmId?: number;
  /** The whole airband: channels not to play, Hz. */
  skip?: number[];
};

export type FromRadio =
  /** `gap`: a stretch between the two that it cannot tune to. `lna`: the steps of its LNA, dB, where the model has
   *  others than its kind (RadioSpec). */
  | { type: "opened"; name: string; detail: string; minHz: number; maxHz: number; gap?: [number, number]; lna?: readonly number[] }
  | { type: "grid"; grid: Grid }
  /** `partial`: a software sweep still in progress (preview only, not fed to the detector), `progress` of it
   *  done so far (0–1), the step it is at `atHz`. */
  | { type: "row"; row: Float32Array; partial: boolean; progress?: number; atHz?: number; sweep: number; sweepMs: number; mbps: number }
  /** The spectrum of what the radio receives while it does something other than sweep (a capture, listening, a
   *  decoder), on the grid it last sent: `values` for bins `start` on. Display only, never for the detector. */
  | { type: "live"; start: number; values: Float32Array }
  | { type: "stopped" }
  | { type: "closed" }
  /** Whether the antenna socket has DC now, after a request to change it, also when the request failed. */
  | { type: "antennaPower"; on: boolean }
  | { type: "error"; message: string }
  /** `centerHz` on the true scale; `ppm`: the clock correction it was tuned with, absent for none; `dvbt`: what `cs8` is
   *  instead of samples. */
  | { type: "capture"; id: number; cs8: ArrayBuffer; sampleRate: number; centerHz: number; vga: number; rms: number; ppm?: number; dvbt?: DvbtStream }
  | { type: "captureFailed"; id: number; message: string }
  | { type: "listening"; freqHz: number | null }
  /** `channels`: 2 for interleaved stereo (DAB, wide FM), else mono. */
  | { type: "audio"; samples: Float32Array; rate: number; channels?: number }
  /** Twice a second while listening to DAB: the ensemble, its stations, what plays and how well; `audioError`
   *  when the browser's decoder refused the stream. */
  | { type: "dabStatus"; status: DabStatus; audioError: string | null }
  /** The same while listening to a DRM station. */
  | { type: "drmStatus"; status: DrmStatus; audioError: string | null }
  /** Frames of the DRM service `id` that only a media element decodes (element-sound.ts), end to end; `lens` tells them
   *  apart, 0 for a lost one. */
  | { type: "codedSound"; id: number | undefined; bytes: Uint8Array; lens: Uint32Array; codec: SoundCodec }
  /** A picture that the station `sid` sent along with its sound, to be shown now: a JPEG or PNG file. */
  | { type: "dabSlide"; sid: string; image: ArrayBuffer; mime: string }
  /** Four times a second while listening to the whole airband: the channel that plays (also for a moment after it fell
   *  silent), whether its carrier is there and how strong (dB full scale), and what ended since the last one. */
  | { type: "airStatus"; hz: number | null; open: boolean; powerDb: number | null; heard: AirHeard[] }
  | { type: "watching"; freqHz: number | null }
  /** Twice a second while watching: the multiplex and the programme (`decodeMs`: a frame's decoding on average,
   *  `frameMs` the time each frame stands for, so the radio keeps up while it is shorter times `workers`). */
  | { type: "tvStatus"; status: TvStatus; decodeMs: number | null; frameMs: number | null; workers: number }
  /** What the multiplex said of the coming days since the last time, for the channels where it said something new. */
  | { type: "tvGuide"; news: TvGuideNews }
  /** The programme's video since the last: access units end to end, `meta` three numbers each (length, 1 where
   *  decoding may begin, presentation time in µs or NaN), `codec` its WebCodecs string once known, or "mpeg2" or "avs",
   *  which `TvPictures` decodes. `interlaced`: its pictures are to be deinterlaced after decoding. `service`: whose it is,
   *  since the last of one programme may come after another was chosen. */
  | { type: "tvVideo"; service: number | null; data: ArrayBuffer; meta: Float64Array; codec: string | null; interlaced: boolean }
  /** The programme's sound since the last, decoded (AC-3, E-AC-3): stereo interleaved, frame after frame, `meta`
   *  three numbers a frame (presentation time of its first sample in µs or NaN, sample rate, samples a channel). */
  | { type: "tvAudio"; service: number | null; samples: Float32Array; meta: Float64Array }
  /** The same of a sound that the browser decodes (MPEG audio, AAC): frames end to end, `meta` two numbers a frame
   *  (length, presentation time in µs or NaN). */
  | { type: "tvCoded"; service: number | null; data: ArrayBuffer; meta: Float64Array; codec: TvSoundCodec }
  /** The pages of its teletext that came or changed since the last, 1000 characters each (`teletext.ts`), `meta` ten
   *  numbers a page (its number, which of those that take turns, the time it is for in µs or NaN, 1 if it goes over the
   *  picture, its six links or 0). */
  | { type: "tvPages"; service: number | null; cells: Uint32Array; meta: Float64Array }
  /** Its subtitles that came as pictures since the last, RGBA end to end. `meta` for each: which of the status's `texts`
   *  it is of, the time it is for and how long it stands at most (µs), the width and height of the screen it is made for,
   *  and how many areas it has, with x, y, width and height for each. One without any takes the last one off. */
  | { type: "tvCues"; service: number | null; data: ArrayBuffer; meta: Float64Array }
  /** The data before a warning, in the sound of what is being listened to. */
  | { type: "same"; alerts: SameAlert[] }
  /** Texts on the channel listened to, as they stand: each began `at` (ms since the epoch), and its tone, or the middle
   *  between its tones, is at `stationHz`. */
  | { type: "written"; freqHz: number; texts: { stationHz: number; at: number; text: WrittenText }[] }
  /** Pictures that came between the letters, as far as they have come, in the same way. */
  | { type: "drawn"; pictures: { stationHz: number; at: number; about: WrittenPicture; picture: Drawn }[] }
  /** The time that WWV or WWVH gave on the channel listened to, `age_s` ago; `id` null when its beep was not clear. */
  | { type: "timeHeard"; freqHz: number; time: WwvTime }
  /** The signatures (ATIS, ten digits) of the ships that spoke on the channel listened to. */
  | { type: "signed"; ids: string[] }
  /** A selective call on the channel listened to. */
  | { type: "called"; freqHz: number; call: Selcall }
  /** What buses and trams said to the traffic lights on the channel listened to. */
  | { type: "telegrams"; freqHz: number; telegrams: Telegram[] }
  /** A few times a second while listening: the channel's power, whether the squelch is open, RDS and HD Radio (FM),
   *  and whether its channels differ (`stereo`). `hdSound`: whether the HD Radio `program` that was chosen plays, and why
   *  the browser can't decode it. */
  | { type: "listenRds"; station: RdsStation | null; hd?: HdStation; powerDb: number; open: boolean; stereo?: boolean; hdSound?: { program: number; plays: boolean; error: string | null } }
  | { type: "tracking"; freqHz: number | null }
  /** Aircraft heard in the last minute; `seconds` of stream so far. */
  | { type: "aircraft"; aircraft: Aircraft[]; frames: number; seconds: number }
  | { type: "sensing"; freqHz: number | null }
  /** New device messages; `seconds` of stream looked at so far. */
  | { type: "ismEvents"; events: IsmEvent[]; seconds: number }
  | { type: "aprsListening"; freqHz: number | null }
  | { type: "dmrListening"; freqHz: number | null }
  | { type: "sondeListening"; freqHz: number | null }
  | { type: "meteorListening"; freqHz: number | null }
  | { type: "geosatListening"; freqHz: number | null }
  | { type: "picturing"; freqHz: number | null }
  | { type: "vdl2Listening"; on: boolean }
  | { type: "acarsListening"; freqHz: number | null }
  /** Once a second while decoding ACARS. */
  | { type: "acars"; summary: AcarsSummary; seconds: number }
  | { type: "hfdlListening"; freqHz: number | null }
  /** Once a second while decoding HFDL around `freqHz`. */
  | { type: "hfdl"; freqHz: number; summary: HfdlSummary; seconds: number }
  | { type: "aeroListening"; freqHz: number | null }
  /** Once a second while reading a satellite's channels to aircraft around `freqHz`. */
  | { type: "aero"; freqHz: number; summary: AeroSummary; seconds: number }
  | { type: "timecodeListening"; freqHz: number | null }
  /** Once a second while reading time signals. */
  | { type: "timecode"; summary: TimecodeSummary; seconds: number }
  | { type: "navtexListening"; freqHz: number | null }
  /** Once a second while reading NAVTEX around `freqHz`. */
  | { type: "navtex"; freqHz: number; summary: NavtexSummary; seconds: number }
  | { type: "safetynetListening"; freqHz: number | null }
  /** Once a second while reading SafetyNET around `freqHz`. */
  | { type: "safetynet"; freqHz: number; summary: SafetynetSummary; seconds: number }
  | { type: "faxListening"; freqHz: number | null }
  /** Once a second while receiving weather charts around `freqHz`; `images`: those that have grown, every few seconds, and
   *  each once more when it is over. */
  | { type: "fax"; freqHz: number; summary: FaxSummary; images: FaxImage[]; seconds: number }
  | { type: "hamsListening"; freqHz: number | null }
  /** Once a second while reading FT8, FT4, JS8 and WSPR around `freqHz`. */
  | { type: "hams"; freqHz: number; summary: HamsSummary; seconds: number }
  | { type: "sstvListening"; freqHz: number | null }
  /** Once a second while receiving SSTV around `freqHz`; `drawn`: the pictures that have grown, every few seconds. */
  | { type: "sstv"; freqHz: number; summary: SstvSummary; drawn: { id: number; picture: Drawn }[]; seconds: number }
  | { type: "dscListening"; freqHz: number | null }
  /** Once a second while reading the calls of ships around `freqHz`. */
  | { type: "dsc"; freqHz: number; summary: DscSummary; seconds: number }
  | { type: "sarsatListening"; freqHz: number | null }
  /** Once a second while reading distress beacons. */
  | { type: "sarsat"; summary: SarsatSummary; seconds: number }
  | { type: "trailsListening"; freqHz: number | null }
  /** Once a second while counting meteors: what is new since the last one. `strip`: columns of the spectrum, a byte for
   *  each of TRAILS_ROWS frequencies (trails.ts). */
  | { type: "trails"; news: TrailsNews; strip: Uint8Array; hearing: boolean; seconds: number }
  | { type: "hydrogenListening"; freqHz: number | null }
  /** What came so far; null until the radio was at both places. */
  | { type: "hydrogen"; profile: HydrogenProfile | null }
  | { type: "galileoListening"; freqHz: number | null }
  | { type: "galileo"; report: GalileoReport }
  | { type: "aisListening"; freqHz: number | null }
  /** Once a second while decoding AIS: every station of this session. */
  | { type: "ais"; summary: AisSummary; seconds: number }
  /** Once a second while decoding VDL2. */
  | { type: "vdl2"; summary: Vdl2Summary; seconds: number }
  /** Once a second while following radiosondes. */
  /** `unnamed`: the kind of a sonde heard that has not said its serial number yet. `drawn`: a balloon's pictures that have
   *  grown, every few seconds, and each once more when it is over. */
  | { type: "sondes"; freqHz: number; sondes: Sonde[]; unnamed: string | null; frames: number; seconds: number; pictures: BalloonPicture[]; drawn: { id: number; picture: Drawn }[] }
  /** Once a second while following a Meteor pass; `picture` when it has grown, every few seconds. */
  | { type: "meteorPass"; summary: MeteorSummary; picture: Drawn | null }
  /** Once a second while receiving a geostationary satellite; `images`: the pictures that have grown, every few seconds, and
   *  each once more when it is over. */
  | { type: "geosat"; summary: GeosatSummary; images: FaxImage[] }
  /** Analogue video as it comes: a picture for every field, RGBA, to be shown as 4:3, `atS` seconds into the stream. */
  | { type: "pictureFrame"; width: number; height: number; rgba: Uint8ClampedArray<ArrayBuffer>; atS: number }
  /** Its sound, one channel, by the same clock. */
  | { type: "pictureSound"; samples: Float32Array<ArrayBuffer>; rate: number; atS: number }
  /** Twice a second meanwhile; `dropped`: the share of the stream the decoder had no time for lately. */
  | { type: "pictureStatus"; status: PictureStatus; dropped: number }
  /** Once a second while decoding digital voice: DMR, and the other modes. */
  | { type: "dmr"; summary: DmrSummary; recent: DmrBurst[]; voice: VoiceReport; seconds: number }
  /** Once a second while decoding APRS: stations heard this session and the last packets. */
  | { type: "aprs"; stations: AprsStation[]; log: AprsHeard[]; packets: number; seconds: number };

/** dsp/src/aprs.rs: Weather. Wind in km/h, temperature in °C, rain over the last hour in mm. */
export type AprsWeather = {
  temp_c: number | null;
  humidity: number | null;
  pressure_hpa: number | null;
  wind_dir: number | null;
  wind_kmh: number | null;
  gust_kmh: number | null;
  rain_1h_mm: number | null;
};

/** dsp/src/aprs.rs: Packet. */
export type AprsPacket = {
  source: string;
  dest: string;
  /** "SR9DIG*" for a digipeater the packet has been through. */
  path: string[];
  kind: "position" | "object" | "item" | "status" | "message" | "weather" | "telemetry" | "other";
  name: string | null;
  killed: boolean;
  lat: number | null;
  lon: number | null;
  ambiguity_m: number | null;
  symbol: string | null;
  course: number | null;
  speed_kmh: number | null;
  altitude_m: number | null;
  comment: string;
  message: { to: string; text: string } | null;
  weather: AprsWeather | null;
  mic_e: boolean;
  /** The radio, when Mic-E names it. */
  device: string | null;
  raw: string;
};

/** dsp/src/aprs.rs: Station (an object or item is a station too, with `by` who reports it). Seconds of stream. */
export type AprsStation = {
  call: string;
  by: string | null;
  kind: AprsPacket["kind"];
  lat: number | null;
  lon: number | null;
  ambiguity_m: number | null;
  symbol: string | null;
  symbol_label: string | null;
  course: number | null;
  speed_kmh: number | null;
  altitude_m: number | null;
  comment: string;
  status: string | null;
  weather: AprsWeather | null;
  path: string[];
  /** Some copy came straight from it, not through a digipeater. */
  direct: boolean;
  packets: number;
  first_s: number;
  last_s: number;
  trail: [number, number][];
  killed: boolean;
  device: string | null;
};

export type AprsHeard = { t: number; packet: AprsPacket };

export type SignalKind = "continuous" | "intermittent" | "bursts";

/** Mirrors `detector::Signal` in dsp/src/detector.rs. */
export type DetectedSignal = {
  freq: number;
  freq_lo: number;
  freq_hi: number;
  peak_db: number;
  mean_db: number;
  activity: number;
  kind: SignalKind;
  bursts: number;
  sweeps: number;
  level_db: number;
  clock_spur: boolean;
  /** A narrow line that stands alone and never pauses: a transmitter's bare carrier, or one of the radio's own. */
  line: boolean;
};

/** Mirrors `rds::Station` in dsp/src/rds.rs. */
export type RdsStation = {
  pi: number;
  ps: string;
  rt: string;
  pty: number | null;
  /** The latest groups are those of an alarm: it warns the public right now. Absent in what older versions stored. */
  alarm?: boolean;
  tp: boolean;
  ta: boolean;
  /** Extended country code (group 1A); with the PI it names the country. Absent in stations stored before it was read. */
  ecc?: number | null;
  /** Programme type name (group 10A), the station's own words for its format. */
  pty_name?: string | null;
  /** The station carries the TMC traffic service (group 8A). */
  tmc?: boolean;
  tmc_messages?: number;
  /** What its messages tell of, by kind (dsp/src/tmc.rs), the most common first. */
  traffic?: { kind: string; count: number }[];
  af_mhz: number[];
  clock: { utc_ms: number; offset_min: number } | null;
  groups: number;
  group_types: [string, number][];
  ps_complete: boolean;
  /** Whether `rt` came whole, to its end; absent in stations stored before it was known. */
  rt_complete?: boolean;
  /** RadioText+; absent in stations stored before it was read. */
  artist?: string | null;
  title?: string | null;
  /** The broadcaster's other programmes (EON). */
  others?: { pi: number; ps: string }[];
};

export type Evidence = { key: string; value: number; detail?: string };

/** Mirrors `classify::Classification`. */
export type Classification = { class: string; family: string; confidence: number; evidence: Evidence[] };

/** Mirrors `lte::Cell`. RSRP is against the strongest cell measured on the carrier; the measurements are absent in
 *  identities stored before they were made, null where the cell was too weak for them. */
export type LteCell = {
  pci: number;
  n1: number;
  n2: number;
  above_db: number;
  sss_votes: number;
  sss_total: number;
  tdd?: boolean;
  rsrp_db?: number | null;
  rsrq_db?: number | null;
  sinr_db?: number | null;
};

/** Mirrors `lte::Carrier`: a carrier confirmed by its PSS/SSS, with the cells heard on it. */
export type LteCarrier = {
  freq_hz: number;
  /** Width of the occupied block it was found in (0: searched blind). */
  occupied_hz: number;
  band: string | null;
  earfcn: number | null;
  /** Time division duplex (absent in identities stored before it was told apart). */
  tdd?: boolean;
  cells: LteCell[];
  /** MIB and SIB1 of the strongest cell (absent in identities stored before they were read). */
  cell?: LteCellInfo | null;
};

/** Mirrors `lte_cell::Mib`. */
export type LteMib = { n_rb: number; ports: number; phich_ng6: number; phich_extended: boolean; sfn: number };

/** Mirrors `lte_cell::Sib1`: operators, tracking area, cell identity (eNodeB and local cell), band. */
export type LteSib1 = {
  plmns: { mcc: string; mnc: string }[];
  tac: number;
  cell_id: number;
  enb_id: number;
  local_cell: number;
  barred: boolean;
  q_rx_lev_min_dbm: number | null;
  p_max_dbm: number | null;
  band: number | null;
  sibs: number[];
  /** How often its warnings to everybody come (SIB10 to 12), null when it has none on the air. */
  warnings_ms?: number | null;
  si_window_ms: number | null;
  value_tag: number | null;
  /** A TDD cell's frame: its configuration (0–6), the special subframe's pattern, and the frame as D, S and U. */
  tdd?: { subframe_assignment: number; special_subframe_pattern: number; frame: string } | null;
};

/** Mirrors `lte_cell::CellInfo`. */
export type LteCellInfo = {
  pci: number;
  tdd?: boolean;
  cfo_hz: number;
  frames: number;
  mib_ok: number;
  mib: LteMib | null;
  si_tries: number;
  si_found: number;
  sib1: LteSib1 | null;
};

/** Mirrors `nr::Mib`. */
export type NrMib = {
  sfn: number;
  scs_khz: number;
  /** 24 and up: no SIB1 on this carrier, phones get it from an LTE cell. */
  k_ssb: number;
  dmrs_pos: number;
  coreset0: number;
  search0: number;
  barred: boolean;
  half_frame: number;
};

/** Mirrors `nr::Sib1`: operators, tracking area, cell identity (36 bits), and the carrier it says it is on. */
export type NrSib1 = {
  plmns: { mcc: string; mnc: string }[];
  tac: number | null;
  cell_id: number;
  q_rx_lev_min_dbm: number | null;
  sibs: number[];
  carrier: { band: number | null; scs_khz: number; n_rb: number; width_mhz: number | null; center_hz: number } | null;
};

/** Mirrors `nr::Cell`: a 5G cell found by its synchronisation block. */
export type NrCell = {
  /** Centre of the synchronisation block, which may lie anywhere in the carrier. */
  freq_hz: number;
  gscn: number;
  arfcn: number;
  scs_khz: number;
  /** Bands with a block there ("n78"); SIB1 says which it is. */
  bands: string[];
  pci: number;
  snr_db: number;
  cfo_hz: number;
  blocks: number;
  beam: number | null;
  mib: NrMib | null;
  sib1: NrSib1 | null;
  /** The capture was too narrow for SIB1. */
  cut_off: boolean;
  others: number[];
};

/** Mirrors `umts::Cell`: a 3G carrier, from the strongest cell on it. */
export type UmtsCell = {
  freq_hz: number;
  bands: string[];
  /** Primary scrambling codes (0…511), the strongest cell's and the others'. */
  code: number;
  others: number[];
  /** The pilot's share of everything received on the carrier. */
  ec_io_db: number;
  cfo_hz: number;
  plmn: { mcc: string; mnc: string } | null;
  lac: number | null;
  rac: number | null;
  /** 28 bits: the controller (RNC) and the cell under it. */
  cell_id: number | null;
  rnc: number | null;
  sfn: number | null;
  /** Blocks of the broadcast channel that passed their CRC. */
  blocks: number;
};

/** Mirrors `nbiot::Cell`: a narrowband IoT carrier, from its synchronisation signals and broadcast channel. */
export type NbiotCell = {
  pci: number;
  freq_hz: number;
  snr_db: number;
  /** Alone, beside an LTE carrier or inside one; null: no MIB said. */
  mode: "standalone" | "guard" | "inband" | null;
  mib: boolean;
  plmns: { mcc: string; mnc: string }[];
  tac: number | null;
  cell_id: number | null;
  enb_id: number | null;
  barred: boolean | null;
  /** PCIs of weaker cells on the same carrier, usually the site's other sectors. */
  others: number[];
};

/** One Bluetooth LE advertiser (`ble::Device`); names for the numbers are in ble.ts. */
export type BleDevice = {
  /** Empty when it advertises without one. */
  address: string;
  address_kind: "public" | "static" | "rpa" | "nrpa" | "random" | "none";
  packets: number;
  pdu_types: Record<string, number>;
  category: string;
  names: string[];
  companies: number[];
  uuids: number[];
  service_data: number[];
  appearance: number | null;
  tx_power: number | null;
  apple: number[];
  apple_model: number | null;
  nearby_state: number | null;
  nearby_action: number | null;
  airplay_ip: number[] | null;
  find_my: "near" | "away" | null;
  find_my_kind: number | null;
  ms_cdp: number | null;
  swift_pair: boolean;
  fast_pair: number | null;
  eddystone: number | null;
  ibeacon: [string, number, number] | null;
  level_db: number;
  freq_offset_hz: number;
  radio: number;
  /** Absent from results saved before Remote ID was read. */
  drone?: Drone | null;
  /** What a sensor put in its advertisement, as BTHome, Xiaomi's MiBeacon, ATC, pvvx or Ruuvi write it. */
  sensor?: { format: "bthome" | "mibeacon" | "atc" | "pvvx" | "ruuvi"; encrypted: boolean; readings: { what: string; value: number }[] } | null;
  /** The four absent from results saved before extended advertising was read. */
  broadcast?: BleBroadcast | null;
  /** Heard in the long-range radio (LE Coded). */
  long_range?: boolean;
  /** Where it last said something, 0–39. */
  channel?: number;
  snr_db?: number;
};

/** A public audio broadcast, from its announcement (`ble_ext::Broadcast`). */
export type BleBroadcast = {
  id: number | null;
  name: string | null;
  /** null: the public announcement, which says it, was not heard. */
  encrypted: boolean | null;
  /** 16 or 24 kHz, and 48 kHz. */
  standard: boolean;
  high: boolean;
};

/** What a drone broadcasts about itself (`remote_id::Drone`). */
export type Drone = {
  id: string | null;
  id_kind: "serial" | "registration" | "utm" | "session" | null;
  /** ASTM F3411's aircraft type: 1 aeroplane, 2 helicopter or multirotor…, 0 not said. */
  kind: number;
  status: "ground" | "airborne" | "emergency" | "failure" | null;
  lat: number | null;
  lon: number | null;
  altitude_m: number | null;
  height_m: number | null;
  height_over: "takeoff" | "ground" | null;
  speed_ms: number | null;
  climb_ms: number | null;
  heading_deg: number | null;
  /** The operator; absent from results saved before it was read. */
  operator_lat?: number | null;
  operator_lon?: number | null;
  operator_place?: "takeoff" | "live" | "fixed" | null;
  operator_id?: string | null;
  /** What the operator says of the flight. */
  note?: string | null;
};

/** One aircraft from Mode S / ADS-B (`adsb::Aircraft`). */
export type Aircraft = {
  /** Six hex digits; "~" in front for a non-ICAO (DF18) address. */
  icao: string;
  callsign: string | null;
  altitude_ft: number | null;
  gnss_altitude_ft: number | null;
  speed_kt: number | null;
  speed_kind: "GS" | "IAS" | "TAS" | "";
  track_deg: number | null;
  vertical_rate_fpm: number | null;
  /** Emitter category (light, heavy, rotorcraft, glider…); null when the aircraft sent none. */
  category?: string | null;
  /** How tight the aircraft says its own position is (NACp, 0–11; higher is better). */
  nav_accuracy?: number | null;
  /** The ADS-B version the aircraft announces (0, 1 or 2). */
  adsb_version?: number | null;
  /** The altitude set in the autopilot/FMS, feet. */
  selected_altitude_ft?: number | null;
  /** The barometric pressure setting (QNH), hPa. */
  qnh_hpa?: number | null;
  /** The heading set in the autopilot, magnetic. */
  selected_heading_deg?: number | null;
  /** The transponder's code, four octal digits. */
  squawk?: string | null;
  emergency?: "general" | "medical" | "fuel" | "radio" | "unlawful" | "downed" | null;
  /** Where the nose points, magnetic; `track_deg` is where the aircraft goes. */
  heading_deg?: number | null;
  indicated_kt?: number | null;
  true_kt?: number | null;
  mach?: number | null;
  /** Positive with the right wing down. */
  roll_deg?: number | null;
  lat: number | null;
  lon: number | null;
  position_s: number;
  positions: number;
  frames: Record<string, number>;
  address_parity: number;
  first_s: number;
  last_s: number;
  level_db: number;
  /** [lat, lon, seconds], oldest first. */
  trail: [number, number, number][];
};

/** A TETRA cell from its synchronisation bursts (`tetra::Cell`). */
export type TetraCell = {
  bursts: number;
  good: number;
  mcc: number;
  mnc: number;
  colour: number;
  system_code: number;
  sysinfo: {
    main_carrier: number;
    band: number;
    downlink_mhz: number;
    uplink_mhz: number | null;
    max_power_dbm: number;
    rxlev_min_dbm: number;
    location_area: number;
    subscriber_classes: number;
    services: string[];
  } | null;
  seconds: number;
};

/** A DECT base from its broadcast (`dect::Report`). */
export type DectReport = {
  syncs: number;
  crc_ok: number;
  tails: Record<string, number>;
  bases: { rfpi: string; ari_class: number; emc: number; fpn: number; rpn: number; count: number; crc_ok: boolean }[];
  seconds: number;
};

/** One message from rtl_433: always a model, usually an id; `at_s`: stream seconds when listening. */
export type IsmEvent = { model: string; time?: string; at_s?: number } & Record<string, string | number | boolean | null>;

/** A device heard over one or more messages. */
export type IsmDevice = { key: string; model: string; count: number; first: number; last: number; message: IsmEvent };

/** An AM channel looked at for speech (`am::Report`). */
export type AmReport = {
  carrier_share: number;
  /** Share of the power in the carrier's own line: AM keeps more than half there, FM spreads it. */
  carrier_line: number;
  modulation: number;
  rhythm: number;
  dropouts: number;
  /** Audio power per hertz low (150–2000 Hz) over high (2.5–3.5 kHz): programme ≳ 3, a bare carrier's noise ≈ 1. */
  tilt: number;
  /** Share of the audio power in its strongest line: a beacon's tone ≈ 1. */
  tonal: number;
  speech: boolean;
  seconds: number;
};

/** A code heard in replies to modes A and C, three times at least (`adsb::ModeAc`). */
export type ModeAc = {
  /** Four octal digits: 7500, 7600 and 7700 are a hijacking, a radio failure and an emergency. */
  code: string;
  replies: number;
  /** What the same bits say in a reply to mode C, when they say anything. */
  altitude_ft: number | null;
  level_db: number;
};

/** What one capture showed on Mode S (`adsb::Report`); tracking hears no replies to modes A and C. */
export type AdsbReport = { frames: number; seconds: number; aircraft: Aircraft[]; mode_ac?: ModeAc[] };

/** What one capture of a Bluetooth LE advertising channel, or of many channels, showed (`ble::Report`). `follows`: the
 *  channels where its advertisements go on; absent from results saved before extended advertising was read. */
export type BleReport = { packets: number; channels: number[]; follows?: number[]; seconds: number; devices: BleDevice[]; radios: number };

/** An access point from its beacons (`wifi::Network`). */
export type WifiNetwork = {
  bssid: string;
  /** null: a hidden network. */
  ssid: string | null;
  channel: number | null;
  security: string;
  standards: string[];
  interval_tu: number;
  country: string | null;
  beacons: number;
  level_db: number;
  /** Locally administered BSSID: a virtual interface (guest network, mesh, a phone's hotspot). */
  local: boolean;
  /** Channel width the access point uses, MHz. */
  width_mhz: number;
  /** A drone's Remote ID beacon, not a network. */
  drone?: Drone | null;
};

/** What one capture of a 2.4 GHz Wi-Fi channel showed (`wifi::Report`). */
export type WifiReport = { dsss: number; ofdm: number; frames: number; networks: WifiNetwork[]; seconds: number };

/** A station of a DAB ensemble (`dab::Service`). */
export type DabService = {
  sid: string;
  label: string | null;
  short: string | null;
  /** "dab+", "dab" (MPEG Layer II) or "data"; null until the service organisation came. */
  kind: string | null;
  subchannel: number | null;
  bitrate_kbps: number | null;
};

/** A transmitter of a DAB ensemble by its TII (`dab::Tii`): MainId, SubId, dB against the strongest one heard. */
export type DabTii = { main: number; sub: number; db: number };

/** A warning to the public that a DAB ensemble signals (`dab_warnings::Warning`). */
export type DabWarning = {
  /** The sub-channel it is read on; null when another ensemble (EId, hex) reads it. */
  subchannel: number | null;
  ensemble: string | null;
  /** Null when nobody said: an alarm of the older kind, or one that had begun before. */
  stage: "start" | "update" | "repeat" | "critical" | "test" | null;
  level: number | null;
  incident: number | null;
  /** South, west, north and east, degrees. None: for everybody who hears the ensemble. */
  areas: [number, number, number, number][];
  /** Those are all of its areas. */
  complete: boolean;
};

/** What one capture of a DAB ensemble showed (`dab::Report`). */
export type DabReport = {
  frames: number;
  fibs: number;
  fibs_ok: number;
  null_db: number;
  freq_offset_hz: number;
  ensemble_id: string | null;
  ensemble: string | null;
  ensemble_short: string | null;
  services: DabService[];
  seconds: number;
  /** Absent in what older versions stored. */
  tii?: DabTii[];
  /** It takes part in the emergency warning system; what it warned of during the capture. */
  ews?: boolean;
  warnings?: DabWarning[];
};

/** The station's audio as the browser decodes it (`dab_audio::Codec`). */
export type SoundCodec = {
  /** "aac" (DAB+, DRM), "mp2" (DAB) or "usac" (DRM's xHE-AAC). */
  kind: "aac" | "mp2" | "usac";
  /** WebCodecs codec string. */
  codec: string;
  /** "HE-AAC v2", "HE-AAC", "AAC-LC", "MPEG Layer II", "xHE-AAC". */
  name: string;
  sample_rate: number;
  channels: number;
  /** AudioSpecificConfig (not for MP2). */
  description: number[];
  frame_samples: number;
};

/** Somebody spoke on a channel of the airband (`airband::Heard`). `steady`: and goes on without a pause; `db`: the carrier
 *  over the noise. */
export type AirHeard = { hz: number; seconds: number; db: number; steady: boolean };

/** Listening to a DAB ensemble (`dab_audio::Status`). */
export type DabStatus = {
  synced: boolean;
  frames: number;
  /** Share of good FIBs over the last frames (0–1). */
  fic_quality: number;
  freq_offset_hz: number;
  null_db: number;
  ensemble_id: string | null;
  ensemble: string | null;
  ensemble_short: string | null;
  services: DabService[];
  ews: boolean;
  /** On the air right now. */
  warnings: DabWarning[];
  /** The station asked for, and whether its sub-channel is being decoded. */
  sid: string | null;
  decoding: boolean;
  codec: SoundCodec | null;
  /** Super frames (DAB+) or frames (MP2) through and lost; bytes Reed-Solomon put right. */
  audio: { ok: number; lost: number; fixed: number };
  /** Dynamic label: what is on now. */
  label: string | null;
};

/** DVB-T2 from its P1 symbols (`dvbt2::Report`). */
export type Dvbt2Report = {
  p1: { at_us: number; s1: number; s2: number; quality: number; freq_offset_hz: number }[];
  /** "T2-SISO", "T2-MISO", "T2-Lite SISO", "T2-Lite MISO", "FEF". */
  preamble: string | null;
  fft: string | null;
  guards: string | null;
  mixed: boolean;
  frame_ms: number | null;
  bandwidth_mhz: number;
  seconds: number;
  /** The L1 signalling of the first T2-frame whose CRC held; null when only P1 symbols were read. */
  l1: Dvbt2L1 | null;
  /** The PLPs decoded down to their transport streams; null when L1 did not decode or no PLP was tried. */
  data: Dvbt2Data | null;
};

/** What a DVB-T2 multiplex's PLPs gave (`dvbt2_data::Data`). */
export type Dvbt2Data = {
  /** FEC blocks tried and those whose LDPC and BCH held; transport stream packets out and those whose CRC-8 failed. */
  plps: { id: number; blocks: number; good: number; packets: number; bad_packets: number }[];
  /** The tables of the transport streams, all PLPs together. */
  ts: TsSummary;
  frames: number;
};

/** The PSI and SI tables of a transport stream, as far as a look got (`mpeg_ts::Summary`). */
export type TsSummary = {
  ts_id: number | null;
  original_network_id: number | null;
  network_id: number | null;
  network_name: string | null;
  services: TsService[];
  /** Seconds since 1970 from the TDT. */
  utc: number | null;
  /** The region's offset from UTC in minutes, from the TOT. */
  local_offset_min?: number | null;
  packets: number;
  errors: number;
};

/** One service of a transport stream (`mpeg_ts::Service`): its name from the SDT, its streams from the PMT. */
export type TsService = {
  id: number;
  name: string | null;
  provider: string | null;
  /** service_type: 0x01 television, 0x02 radio, 0x19 H.264 HD, 0x1F HEVC and so on. */
  kind: number | null;
  /** "HEVC", "H.264", "MPEG-2", "AAC", "E-AC-3", "teletext"… */
  streams: string[];
  /** The programme on now (EIT present/following). */
  now: string | null;
  /** The programme on next (EIT present/following, section 1). */
  next?: string | null;
  /** The channel number the broadcaster gives it (NIT logical channel number descriptor), or the major one of ATSC's two. */
  lcn?: number | null;
  /** The minor one: channel 10.2 is lcn 10, minor 2. */
  minor?: number | null;
  scrambled: boolean;
};

/** The systems of digital television that can be watched. DVB-S and DVB-S2 have no channels of a fixed width, so theirs
 *  carries the symbol rate; which of the two it is, the decoder finds. */
export type TvSystem = "dvbt2" | "dvbt" | "atsc" | "dtmb" | `dvbs:${number}`;

/** A programme's sound for the browser's decoder (`tv::SoundCodec`). */
export type TvSoundCodec = { codec: string; sample_rate: number; channels: number; description: number[] };

/** Of the programme guide (dsp/src/epg.rs), in seconds since the epoch: the multiplex's clock, and all that is known of
 *  each channel by now. */
export type TvGuideNews = {
  utc: number;
  channels: { original_network_id: number | null; ts_id: number; service: number; events: { at: number; for_s: number; title: string }[] }[];
};

/** Watching a multiplex (`TvWatch.status`): what its tables said, the frames joined, the programme. */
export type TvStatus = {
  services: TsService[];
  network_name: string | null;
  /** T2-frames, or stretches of the other systems, joined, and of them those lost (not decoded in time, or not at all). */
  frames: number;
  lost: number;
  /** FEC blocks tried and good, all PLPs together; transport stream packets of the systems without. */
  blocks: number;
  good: number;
  mer_db: number | null;
  /** The programme watched, its streams once its PMT came, and whether it is scrambled. */
  service: number | null;
  streams: string[];
  scrambled: boolean;
  /** Its video: "HEVC", "H.264"…, and the codec string once a sequence parameter set came by. */
  video: string | null;
  codec: string | null;
  /** Its sound ("E-AC-3", "AC-3", "MPEG audio" or "AAC"), and its frames decoded or handed on and those dropped. */
  audio: string | null;
  sound_frames: number;
  sound_dropped: number;
  texts: TvText[];
};

/** Teletext, a page of it that is subtitles (or captions of ATSC turned into one, with numbers below 5), or subtitles as
 *  pictures. `language`: ISO 639-2, "" if unknown; `hearing`: with notes for the deaf; `page`: the one to begin with. */
export type TvText = { kind: "teletext" | "page" | "pictures"; language: string; hearing: boolean; page: number };

/** What DVB-T2's L1 signalling says about the multiplex (`dvbt2::L1`). */
export type Dvbt2L1 = {
  /** "TS", "GS" or "TS+GS". */
  streams: string | null;
  guard: string;
  /** Extended carrier mode. */
  extended: boolean;
  /** Scattered pilot pattern, "PP1".."PP8". */
  pilots: string;
  cell_id: number;
  network_id: number;
  t2_system_id: number;
  /** T2-frames in a super-frame, data symbols in a frame. */
  frames: number;
  data_symbols: number;
  frame_ms: number;
  /** The version of the standard, "1.1.1" to "1.3.1". */
  version: string | null;
  l1_modulation: string;
  /** Whether L1-post decoded too; without it there are no PLPs or frequencies. */
  post: boolean;
  frequencies_hz: number[];
  plps: Dvbt2Plp[];
  /** Modulation error ratio of the L1-pre cells. */
  mer_db: number;
};

/** One PLP (physical layer pipe) of a DVB-T2 multiplex (`dvbt2::Plp`). */
export type Dvbt2Plp = {
  id: number;
  /** "common", "1" or "2". */
  kind: string;
  /** "TS", "GSE", "GFPS" or "GCS". */
  payload: string | null;
  modulation: string | null;
  code_rate: string | null;
  rotated: boolean;
  /** "16K" or "64K" LDPC. */
  fec: string | null;
  /** FEC blocks in the current T2-frame. */
  blocks: number;
  frame_interval: number;
  hem: boolean;
  bitrate_mbps: number | null;
};

/** DVB-T from its TPS (`dvbt::Report`). */
/** A stretch of a DVB-T channel's transport stream, received by the radio's own demodulator: how wide the channel is, how
 *  long the stretch, and the TPS by the numbers of the standard's tables (dvbt.rs `Tps`); null for no signal. */
export type DvbtStream = { widthHz: number; seconds: number; tps: number[] | null };

export type DvbtReport = {
  /** "2K", "4K" or "8K". */
  mode: string;
  guard: string;
  constellation: string;
  /** Hierarchical modulation's α; null when not hierarchical. */
  alpha: number | null;
  code_rate: string;
  code_rate_lp: string | null;
  cell_id: number | null;
  bitrate_mbps: number | null;
  /** 0 where the radio's own demodulator read the TPS. */
  frames: number;
  bandwidth_mhz: number;
  seconds: number;
  /** The data decoded down to the transport stream; null when it was not tried or did not decode. */
  data: DvbtData | null;
};

/** What DVB-T's data gave (`dvbt_data::Data`). */
export type DvbtData = {
  symbols: number;
  /** Transport stream packets that RS found right or corrected, and those it could not. */
  packets: number;
  bad_packets: number;
  ts: TsSummary;
};

/** ISDB-T from its TMCC (`isdbt::Report`). */
export type IsdbtReport = {
  /** 1, 2 or 3. */
  mode: number;
  guard: string;
  /** The centre segment can be received alone (one-seg). */
  partial_reception: boolean;
  layers: { name: string; modulation: string; code_rate: string; interleave: number; segments: number; bitrate_mbps: number }[];
  /** The emergency warning broadcast's start flag. */
  emergency: boolean;
  /** ISDB-TSB (sound) rather than television. */
  sound: boolean;
  frames: number;
  bandwidth_mhz: number;
  seconds: number;
};

/** ATSC 1.0 from its field syncs and pilot (`atsc::Report`). Results from before the data was read have no `data`. */
export type AtscReport = { fields: number; sync_quality: number; pilot_db: number; pilot_offset_hz: number; seconds: number; data?: AtscData | null };

/** What ATSC's data gave (`atsc_data::Data`). */
export type AtscData = {
  fields: number;
  /** Transport stream packets that RS found right or corrected, and those it could not. */
  packets: number;
  bad_packets: number;
  /** How far the eight levels lie from their places after the equaliser. */
  mer_db: number;
  ts: TsSummary;
};

/** ATSC 3.0 from its bootstrap (`atsc3::Report`), and what L1-Basic said when it came through. */
export type Atsc3Report = {
  frames: number;
  major: number;
  minor: number;
  /** Not 0: receivers are to wake up for an emergency message. */
  wake_up: number;
  /** The next frame comes in this many ms or later. */
  next_ms: number;
  /** null when wider than 8 MHz. */
  width_mhz: number | null;
  sample_rate: number;
  /** The symbol after the bootstrap. */
  preamble: { fft: number; guard: number; l1_mode: number } | null;
  /** Measured from one bootstrap to the next. */
  frame_ms: number | null;
  freq_offset_hz: number;
  snr_db: number;
  l1: Atsc3L1 | null;
  seconds: number;
};

/** The frame and its first subframe, as L1-Basic describes them (`atsc3::L1`). */
export type Atsc3L1 = {
  version: number;
  /** A data pipe here has the table of services, and L1-Detail the time. */
  services: boolean;
  time: boolean;
  frame_ms: number | null;
  subframes: number;
  preamble_symbols: number;
  detail_bytes: number;
  fft: number;
  guard: number;
  symbols: number;
  /** Scattered pilots: every how many carriers, and every how many symbols. */
  pilots: [number, number];
  mimo: boolean;
  miso: boolean;
};

/** dsp/src/dtmb.rs: Report, DTMB from the headers of its frames, `header` (420, 595 or 945) symbols long. Results from
 *  before the data was read have no `data`. */
export type DtmbReport = { header: number; frames: number; sync_quality: number; bandwidth_mhz: number; seconds: number; data?: DtmbData | null };

/** What DTMB's data gave (`dtmb_data::Data`). */
export type DtmbData = {
  /** 3780, or 1 for a single carrier. */
  carriers: number;
  /** "QPSK", "QPSK-NR", "16-QAM", "32-QAM" or "64-QAM". */
  constellation: string;
  /** "0.4", "0.6" or "0.8". */
  code_rate: string;
  /** Frames the time interleaver spreads the data over: 170 or 510. */
  interleaver: number;
  mer_db: number;
  bitrate_mbps: number;
  /** Transport stream packets that the codes bore out, and those they did not. */
  packets: number;
  bad_packets: number;
  ts: TsSummary;
};

/** dsp/src/dvbs.rs: Report, a DVB-S or DVB-S2 carrier. */
export type DvbsReport = {
  system: "DVB-S" | "DVB-S2";
  /** Symbols a second. */
  symbol_rate: number;
  /** "QPSK", "8PSK", "16APSK" or "32APSK". */
  modulation: string;
  code_rate: string;
  roll_off?: number;
  /** DVB-S2 only: short frames, pilots, and a modulation or code rate that changes from frame to frame. */
  short_frames?: boolean;
  pilots?: boolean;
  varies?: boolean;
  /** The spectrum came upside down, as from a converter whose oscillator lies above the band. */
  inverted?: boolean;
  mer_db: number;
  bitrate_mbps?: number;
  /** Frames (DVB-S2) or packets (DVB-S) that the codes bore out, and those they did not. */
  good: number;
  bad: number;
  /** Other data than television, which is not read. */
  generic?: boolean;
  ts?: TsSummary;
};

/** dsp/src/picture.rs: Status, how the reception of an analogue picture goes. */
export type PictureStatus = {
  /** What the signal is, once something was found. */
  video: VideoReport | null;
  /** The lines are in step: there is a picture. */
  locked: boolean;
  /** The colour system shown; null in black and white. */
  colour: string | null;
  sound_mhz: number | null;
  /** The sound's carrier is good enough to hear. */
  sound: boolean;
  /** White over the noise. */
  snr_db: number | null;
  pictures: number;
  /** The stream is too narrow for the colour. */
  narrow: boolean;
  seconds: number;
};

/** dsp/src/video.rs: Report, analogue video told by its lines. */
export type VideoReport = {
  /** "am": broadcast TV (vestigial sideband); "fm": FPV and wireless cameras, amateur TV. */
  modulation: "am" | "fm";
  /** Of a picture: 525 or 625. A console draws the same ones in every field, so for it those of a field: about 262 or 312. */
  lines: number;
  field_hz: number;
  line_hz: number;
  /** Width of the line sync pulse (4.7 µs by every standard). */
  sync_us: number;
  /** Harmonics of the line rate that stood out, of 20. */
  harmonics: number;
  /** "PAL", "NTSC", "PAL-M" or "PAL-N", when a colour subcarrier shows. */
  colour: string | null;
  /** The sound subcarrier above the vision carrier (AM) or in the baseband (FM), MHz. */
  sound_mhz: number | null;
  /** Broadcast TV's system from its lines and sound: "B/G", "I", "D/K", "L", "M" or "N". */
  system: string | null;
  /** A game console or a home computer: a line rate no broadcaster uses. */
  console: boolean;
  /** Sync tips at the most power: broadcast TV everywhere but in System L. */
  negative: boolean;
  /** The vision carrier (AM) or the middle of the signal (FM) against the centre of the capture. */
  carrier_offset_hz: number;
};

/** dsp/src/lora_mac.rs: LoRaWan. */
export type LoRaWan = {
  mtype: string;
  dev_addr: string | null;
  dev_eui: string | null;
  join_eui: string | null;
  fcnt: number | null;
  port: number | null;
  /** "ttn", "private" or null. */
  network: string | null;
  adr: boolean;
};

/** dsp/src/lora_mac.rs: MeshUser (a node's NODEINFO). */
export type MeshUser = { id: string | null; long_name: string | null; short_name: string | null; hw_model: number | null; role: number | null };

/** dsp/src/lora_mac.rs: Mesh (a Meshtastic packet's header, and what the public channel's key opened). */
export type Mesh = {
  from: string;
  to: string;
  broadcast: boolean;
  id: number;
  hop_limit: number;
  hop_start: number;
  want_ack: boolean;
  via_mqtt: boolean;
  channel: number;
  relay: number;
  preset: string | null;
  decrypted: boolean;
  port: number | null;
  user: MeshUser | null;
  battery: number | null;
  voltage: number | null;
  temperature: number | null;
  humidity: number | null;
  pressure: number | null;
  /** To everybody on the public channel. */
  text: string | null;
  lat: number | null;
  lon: number | null;
  altitude_m: number | null;
  /** How far off a position rounded on purpose may be, m. */
  precision_m: number | null;
};

/** dsp/src/lora_mac.rs: MeshCore (a packet's type and route; a node, when it is that node's advert; a text, when it
 *  is on the public channel). */
export type MeshCorePacket = {
  kind: string;
  hops: number | null;
  node: { id: string; role: "companion" | "repeater" | "room" | "sensor" | null; name: string | null; lat: number | null; lon: number | null } | null;
  text: string | null;
};

/** dsp/src/lora.rs: Packet. */
export type LoraPacket = {
  at_s: number;
  offset_hz: number;
  sf: number;
  bw_hz: number;
  sync_word: number | null;
  inverted: boolean;
  header: boolean;
  length: number;
  cr: number;
  has_crc: boolean;
  crc_ok: boolean | null;
  ldro: boolean;
  snr_db: number;
  lorawan: LoRaWan | null;
  mesh: Mesh | null;
  core: MeshCorePacket | null;
  aprs: LoraAprs | null;
  fanet: Fanet | null;
};

/** What a light aircraft is, in FANET's and ADS-L's words together. */
export type AircraftKind =
  | "glider" | "paraglider" | "hang_glider" | "light" | "heavy" | "helicopter" | "balloon" | "drone" | "parachutist" | "other";

/** dsp/src/lora_mac.rs: Fanet (paragliders and hang gliders, and the weather stations at their launches). */
export type Fanet = {
  address: string;
  kind: "tracking" | "name" | "service" | "ground" | "thermal" | "message" | "other";
  category: AircraftKind | null;
  name: string | null;
  lat: number | null;
  lon: number | null;
  alt_m: number | null;
  speed_ms: number | null;
  climb_ms: number | null;
  track_deg: number | null;
  temp_c: number | null;
  humidity: number | null;
  pressure_hpa: number | null;
  wind_ms: number | null;
  gust_ms: number | null;
  wind_deg: number | null;
  /** On the ground: what the pilot's device says ("walking", "needs_ride", "distress"…). */
  state: string | null;
  /** A message to everybody around. */
  text: string | null;
};

/** dsp/src/lora_mac.rs: LoraAprs (a radio amateur's station). */
export type LoraAprs = {
  call: string;
  kind: AprsPacket["kind"];
  symbol: string | null;
  lat: number | null;
  lon: number | null;
  ambiguity_m: number | null;
  altitude_m: number | null;
  weather: AprsWeather | null;
  comment: string;
  device: "tracker" | "gateway" | null;
  hops: number;
};

export type LoraReport = { packets: LoraPacket[]; seconds: number };

/** dsp/src/wmbus.rs: Readings (a water meter's registers, from a Diehl/IZAR PRIOS telegram, scrambled with a
 *  published key, not encrypted). Litres; the printed dial is m³ = litres/1000. */
export type MeterReadings = {
  total_l: number;
  /** The meter's earlier stored register (its last billing reading); null when the telegram is short. */
  prev_l: number | null;
};

/** dsp/src/wmbus.rs: Telegram (a Wireless M-Bus meter introducing itself). */
export type MeterTelegram = {
  at_s: number;
  offset_hz: number;
  mode: "T" | "C" | "N";
  maker: string;
  number: string;
  version: number;
  kind: number;
  /** null: the telegram does not say. */
  encrypted: boolean | null;
  /** Only from a Diehl/IZAR PRIOS telegram a published key unscrambles; null/absent otherwise. */
  readings?: MeterReadings | null;
  /** What an open telegram says in the common format (OMS, EN 13757-3): the names readings.ts has words for. */
  values?: { what: string; value: number }[];
  snr_db: number;
};

/** dsp/src/wpan.rs: Network (Zigbee, Thread or another IEEE 802.15.4 network, from the open parts of its frames). */
export type WpanNetwork = {
  kind: "zigbee" | "thread" | null;
  pan: number;
  channel: number;
  ext_pan: string | null;
  name: string | null;
  /** Lets new devices join now; null: no beacon said. */
  joinable: boolean | null;
  /** Short addresses heard, hex; "0000" is a Zigbee network's coordinator. */
  nodes: string[];
  packets: number;
  snr_db: number;
  offset_hz: number;
  first_s: number;
  last_s: number;
};

export type WpanReport = { networks: WpanNetwork[]; packets: number; seconds: number };

/** dsp/src/zwave.rs: Network (a Z-Wave network, from its frames). */
export type ZwaveNetwork = {
  home: number;
  freq_hz: number;
  rates_kbps: number[];
  /** Devices heard, by their number; 1 is the controller that started the network. */
  nodes: number[];
  /** What devices said of themselves without encryption. */
  devices?: { node: number; readings: { what: string; value: number }[] }[];
  frames: number;
  first_s: number;
  last_s: number;
  snr_db: number;
};

export type ZwaveReport = { networks: ZwaveNetwork[] };

/** dsp/src/sigfox.rs: Message (what a Sigfox device sent, from all of its transmissions that were heard). */
export type SigfoxMessage = {
  id: number;
  /** Counts the device's messages, 0–4095. */
  seq: number;
  /** Empty when the message is a single bit. */
  payload: number[];
  bit: boolean | null;
  wants_reply: boolean;
  /** Which of the three transmissions were read, 1–3, and when each started. */
  copies: number[];
  times: number[];
  baud: number;
  first_s: number;
  seconds: number;
  freq_hz: number;
  snr_db: number;
};

export type SigfoxReport = { messages: SigfoxMessage[] };

/** dsp/src/elrs.rs: Link (an ExpressLRS remote control and its aircraft). */
export type ElrsLink = {
  /** 3 or 4: the two don't understand each other. */
  version: number;
  packets_per_s: number;
  /** 8, or 13 at full resolution. */
  bytes: number;
  /** The aircraft answers in one slot of this many, 0: never, null: not heard yet. */
  telemetry: number | null;
  /** Packets that agreed with each other, and the channels they were on. */
  packets: number;
  channels: number[];
  /** Each packet: when it began, s, and on which channel, Hz. */
  heard: [number, number][];
  first_s: number;
  packet_s: number;
  snr_db: number;
};

export type ElrsReport = { links: ElrsLink[] };

/** dsp/src/btc.rs: Piconet (a Bluetooth Classic connection, by the access code its packets begin with). */
export type BtcPiconet = {
  /** The lower half of the address of the device that runs it. */
  lap: number;
  /** The next byte of the address, once enough packet headers agreed on it. */
  uap: number | null;
  packets: number;
  /** Channels heard, 0–78: 2402 MHz and up, 1 MHz apart. */
  channels: number[];
  kind: "call" | "stream" | "data" | "idle" | null;
  first_s: number;
  last_s: number;
  snr_db: number;
};

export type BtcReport = {
  piconets: BtcPiconet[];
  packets: number;
  /** A device was looking for others around it. */
  inquiry: boolean;
  /** How many different channels carried any of this. */
  channels_heard: number;
  seconds: number;
};

/** dsp/src/adsl.rs: Aircraft (one that reports itself over ADS-L). */
export type AdslAircraft = {
  /** Empty in privacy mode, where the device makes one up each time it is switched on. */
  address: string;
  address_kind: "icao" | "flarm" | "ogn" | "fanet" | "random" | "other";
  category: AircraftKind | null;
  emergency: boolean;
  airborne: boolean | null;
  lat: number | null;
  lon: number | null;
  alt_m: number | null;
  speed_ms: number | null;
  climb_ms: number | null;
  track_deg: number | null;
  packets: number;
  first_s: number;
  last_s: number;
  snr_db: number;
  freq_hz: number;
};

/** `other`: packets that held but carry no position (or are encrypted). */
export type AdslReport = {
  aircraft: AdslAircraft[];
  packets: number;
  /** When each packet was sent (s): the pulse analyser must not take it for an unknown transmitter. */
  times: number[];
  /** Frames of other systems on the same channels, like FLARM. */
  other: number;
  seconds: number;
};

/** dsp/src/pager.rs: Summary. What a POCSAG or FLEX network is like, without its addresses or messages. */
export type PagerSummary = {
  /** "POCSAG" or "FLEX", the one heard most first. */
  protocols: string[];
  /** POCSAG's bit rates and FLEX's symbol rates, the most heard first. */
  rates: number[];
  /** FLEX: two or four levels. */
  levels: number | null;
  words: number;
  /** POCSAG batches and FLEX frames. */
  batches: number;
  pages: number;
  /** Different receivers among them. */
  receivers: number;
  tone: number;
  numeric: number;
  alpha: number;
  other: number;
  /** FLEX: the cycle and frame of the last frame. */
  cycle: number | null;
  frame: number | null;
  seconds: number;
};

/** dsp/src/eot.rs: Unit, an end-of-train device. */
export type EotUnit = {
  unit: number;
  pressure_psi: number;
  battery: "ok" | "low" | "very_low" | null;
  charge_used_pct: number;
  moving: boolean;
  marker_light: boolean;
  arming: "arming" | "armed" | null;
  turbine: boolean;
  packets: number;
  first_s: number;
  last_s: number;
};

export type EotReport = { units: EotUnit[]; packets: number; seconds: number };

/** dsp/src/argos.rs: Platform, a transmitter that reports to the satellites of Argos. `bytes`: how much its last message
 *  carried. */
export type ArgosPlatform = { id: string; bytes: number; hz: number; db: number; bursts: number; first_s: number; last_s: number };

export type ArgosReport = { platforms: ArgosPlatform[]; seconds: number };

/** dsp/src/drm.rs: Service, one of the (up to four) services of a DRM multiplex. */
export type DrmService = {
  /** The service identifier, 24 bits. */
  id: number;
  short_id: number;
  /** From the SDC; a station may need several super frames to send them all. */
  label: string | null;
  audio: boolean;
  /** ISO 639-1, when the FAC names one of its fourteen languages. */
  language: string | null;
  /** Programme type of an audio service (RDS's list), the application of a data service. */
  descriptor: number;
  /** Conditional access: not for every receiver. */
  scrambled: boolean;
  codec: string | null;
  stereo: boolean | null;
  sample_rate: number | null;
};

/** dsp/src/drm.rs: Report, a DRM multiplex on the long, medium or short waves (robustness modes A to D). */
export type DrmReport = {
  mode: "A" | "B" | "C" | "D";
  /** Spectrum occupancy 0 to 5, and the channel it makes. */
  occupancy: number;
  bandwidth_hz: number;
  /** The reference frequency (carrier 0) against the centre of the capture. */
  reference_offset_hz: number;
  msc: string;
  sdc: string;
  /** Time interleaving of the audio: 2 s, or 400 ms. */
  long_interleaving: boolean;
  audio_services: number;
  data_services: number;
  services: DrmService[];
  fac_ok: number;
  fac_total: number;
  sdc_ok: number;
  sdc_total: number;
};

/** Listening to a DRM station (`drm_live::Status`). */
export type DrmStatus = {
  synced: boolean;
  mode: DrmReport["mode"] | null;
  bandwidth_hz: number | null;
  msc: string | null;
  long_interleaving: boolean | null;
  /** Share of good FAC blocks over the last ones (0–1). */
  fac_quality: number;
  /** How far the audio's cells lie from where they belong. */
  mer_db: number | null;
  freq_offset_hz: number;
  services: DrmService[];
  /** The service asked for, and whether the station has said how to decode it. */
  service: number | null;
  decoding: boolean;
  codec: SoundCodec | null;
  /** Audio frames through and lost. */
  audio: { ok: number; lost: number; fixed: number };
  /** The text message: what is on now. */
  text: string | null;
};

/** dsp/src/cdr.rs: Programme, one of a CDR station's. */
export type CdrProgramme = {
  id: number | null;
  /** Empty while only the tables were read. */
  streams: { channels: "mono" | "stereo" | "5.1" | null; sample_rate_hz: number | null; language: string | null }[];
  bit_rate: number | null;
  data: boolean;
};

/** dsp/src/cdr.rs: Report, China's digital radio in the FM band. */
export type CdrReport = {
  /** The centre of the signal, and of the FM station it stands beside, against the centre of the capture. */
  freq_offset_hz: number;
  mode: number;
  spectrum: number;
  /** Beside an analogue station. */
  hybrid: boolean;
  bandwidth_hz: number;
  span_hz: number;
  modulation: string;
  code_rate: string;
  bit_rate: number;
  /** `name_gb`: a name in Chinese characters, as sent (GB 18030). */
  network: { id: number; country: string | null; name: string | null; name_gb: number[] | null; frequencies_hz: number[] } | null;
  neighbours: { id: number; frequencies_hz: number[] }[];
  programmes: CdrProgramme[];
  emergency: boolean;
  subframes: number;
  subframes_total: number;
  snr_db: number;
  seconds: number;
};

/** dsp/src/r09.rs: Telegram, what a bus or a tram tells the traffic lights ahead. `delay_min` is below zero for one that is
 *  early. The short kinds have the reporting point only. */
export type Telegram = { at_s: number; kind: string; point: number; line: number | null; run: number | null; destination: number | null; delay_min: number; priority: number | null };

/** dsp/src/mpt1327.rs: Report, the control channel of an analogue trunked network. */
export type MptReport = {
  system: number;
  slots: number;
  /** The channels calls were sent to, by the network's own numbers. */
  channels: number[];
  seconds: number;
};

/** dsp/src/tetrapol.rs: System, what a cell says of itself to every radio. */
export type TetrapolSystem = {
  /** Its connection to the network is down, and then it names no network. */
  cut_off: boolean;
  country: number | null;
  network: number | null;
  area: number | null;
  base_network: number;
  switch: number;
  station: number;
};

/** dsp/src/tetrapol.rs: Report, a channel of a TETRAPOL network. */
export type TetrapolReport = {
  /** Coded as in UHF rather than VHF. */
  uhf: boolean;
  /** Frames whose check held, of data and of speech, and all of them. */
  data: number;
  speech: number;
  frames: number;
  system: TetrapolSystem | null;
  freq_offset_hz: number;
  seconds: number;
};

/** dsp/src/hdradio.rs: Program, one of an HD Radio station's. */
export type HdProgram = {
  /** From 1. */
  number: number;
  /** The programme type, numbered as in North America's RDS. */
  kind: number | null;
  title: string | null;
  artist: string | null;
  album: string | null;
  /** Whether its sound can be played; null before it is known, absent from results saved before it could be. */
  sound?: boolean | null;
};

/** dsp/src/hdradio.rs: Station, the digital sidebands of an FM station. */
export type HdStation = {
  mode: number;
  name: string | null;
  slogan: string | null;
  message: string | null;
  /** An emergency alert, while the station sends it. */
  alert: string | null;
  programs: HdProgram[];
  /** Blocks whose station information passed its checksum. */
  blocks: number;
  mer_db: number;
  /** Against the centre the station was looked for at. */
  freq_offset_hz: number;
};

/** dsp/src/dsc.rs: Call, a digital selective call on VHF channel 70, or on medium and short waves. */
export type DscCall = {
  at_s: number;
  /** Where it was heard; absent from results saved before other waves than channel 70 were read. */
  hz?: number;
  /** 112 distress alert, 116 all ships, 114 a group, 120 one station, 123 one station (automatic), 102 an area. */
  format: number;
  /** 100 routine, 108 safety, 110 urgency, 112 distress. */
  category: number | null;
  from: string;
  to: string | null;
  distress_of: string | null;
  nature: number | null;
  /** Where and when ("14:05" UTC) the ship in distress was, or one that was asked; absent from results saved before it was read. */
  lat?: number | null;
  lon?: number | null;
  utc?: string | null;
  telecommand: number | null;
  telecommand2: number | null;
  channel: number | null;
  /** The frequencies proposed below 30 MHz: where the station that is called receives, then where it sends if elsewhere. */
  working_hz?: number[];
  /** 117: asks for an answer, 122: is one, 127: neither. */
  eos: number;
};

export type DscReport = { calls: DscCall[]; seconds: number };

/** dsp/src/dsc_live.rs: Summary. The last calls, the latest at the end, and the channels in the stream. */
export type DscSummary = { calls: DscCall[]; channels: number[] };

/** dsp/src/homing.rs: Beacon. The tone that rescuers home in on; `distress`: on 121.5 or 243 MHz, not for training. */
export type HomingBeacon = { rate: number; from_hz: number; to_hz: number; distress: boolean };

/** dsp/src/g3ruh.rs: Packet, an AX.25 frame at 9600 bit/s: who to whom, and what a frame to everybody (UI)
 *  says, as `text` or as `data` in hex. */
export type Packet = {
  at_s: number;
  source: string;
  dest: string;
  via: string[];
  kind: "UI" | "I" | "S" | "U";
  bytes: number;
  text: string | null;
  data: string | null;
};

export type PacketReport = { packets: Packet[]; seconds: number };

/** dsp/src/uat.rs: Bulletin. A weather report for pilots: "METAR", the airport, the rest in the code pilots read. */
export type Bulletin = { kind: string; place: string; text: string };

/** dsp/src/uat.rs: Report. Aircraft on 978 MHz, and what the ground stations sent up. */
export type UatReport = { frames: number; uplinks: number; stations: number; weather: Bulletin[]; seconds: number; aircraft: Aircraft[] };

/** dsp/src/meteor.rs: Report. A Meteor satellite's LRPT. */
export type MeteorReport = { frames: number; corrected: number; spacecraft: number | null; channels: number[]; apids: number[]; seconds: number };

/** dsp/src/xrit.rs: Product. What a file of a geostationary weather satellite is of: `code`, the product ("CMIP", "EMWIN")
 *  or the file's name without its numbers; `satellite`, whose it is ("GOES-19"); `um`, the middle of the channel. */
export type GeosatProduct = {
  kind: "picture" | "text" | "other";
  code: string;
  satellite: string | null;
  region: "disk" | "conus" | "mesoscale" | null;
  sector: number | null;
  channel: number | null;
  um: number | null;
};

/** dsp/src/geosat.rs: Report. A geostationary weather satellite: how it sends, `name` in words, and the files that began in
 *  the capture. */
export type GeosatReport = {
  mode: "goes_hrit" | "elektro_lrit" | "elektro_hrit" | "gk2a_lrit";
  name: string;
  satellite: string | null;
  spacecraft: number | null;
  frames: number;
  fill: number;
  corrected: number;
  products: GeosatProduct[];
  offset_hz: number;
  seconds: number;
};

/** dsp/src/orbcomm.rs: Report. */
export type OrbcommReport = { satellites: number[]; packets: number; messages: number; ephemerides: number; seconds: number };

/** dsp/src/selcall.rs: Call. A row of tones that called a radio or a group; whom, isn't told. `system`: "CCIR",
 *  "CCIR/EEA" (the same tones, not as long as CCIR's), "ZVEI" or "EIA". */
export type Selcall = { system: string; tone_ms: number };

/** dsp/src/nfm.rs: Report. Analogue FM voice: whether it was speech, and the squelch tone or code under it. */
export type FmVoiceReport = {
  carrier_share: number;
  deviation_khz: number;
  speech: boolean;
  rhythm: number;
  ctcss_hz: number | null;
  /** `code`: the three octal digits as radios write them, read as a decimal number (23 is "023"). */
  dcs: { code: number; inverted: boolean } | null;
  selcall: Selcall | null;
  /** From the capture's centre, Hz. */
  carrier_hz: number;
  seconds: number;
};

/** dsp/src/dme.rs: Report. DME or TACAN pulse pairs: a beacon's replies, or aircraft asking. */
export type DmeReport = {
  pairs: number;
  /** Pairs a second. */
  rate: number;
  spacing_us: number;
  mode: "X" | "Y";
  reply: boolean;
  channel: number;
  /** The VHF frequency the channel is paired with (a VOR or ILS), Hz. */
  paired_hz: number | null;
  tacan: boolean;
  depth15: number;
  depth135: number;
  seconds: number;
};

/** dsp/src/iridium.rs: Satellite. */
export type IridiumSatellite = { id: number; beams: number[]; altitude_km: number | null; frames: number };

/** dsp/src/iridium.rs: Report. Iridium's ring alerts; the pages are only counted. */
export type IridiumReport = { bursts: number; frames: number; pages: number; satellites: IridiumSatellite[]; seconds: number };

export type GnssSystem = "gps" | "galileo" | "beidou" | "glonass" | "qzss" | "sbas";

/** dsp/src/gnss.rs: Satellite. `system`: results from before there was more than GPS lack it; `prn`: its number in the
 *  system, for GLONASS its channel (−7 to 6); `cn0_db`: how well it is heard, dB-Hz; `offset_hz`: its carrier from its
 *  nominal place as the radio sees it (the satellite's Doppler and the radio's clock error). */
export type GnssSatellite = { system?: GnssSystem; prn: number; cn0_db: number; offset_hz: number };

/** dsp/src/gnss.rs: Sky. Navigation satellites of one band found by their codes, strongest first; never a position. */
export type GnssSky = { satellites: GnssSatellite[] };

/** dsp/src/radar.rs: Report. A pulse radar, by its pulses: what kind is a judgement by these features. */
export type RadarReport = {
  kind: "surveillance" | "marine" | "weather" | "ssr" | "radar";
  pulses: number;
  prf_hz: number;
  /** The intervals it repeats, µs: one, or the values of a stagger; empty when they change at random. */
  pri_us: number[];
  jittered: boolean;
  width_us: number;
  rotation_s: number | null;
  /** The beam came by once: a turn takes longer than this, s. */
  slower_than_s: number | null;
  steady: boolean;
  passes: number;
  /** A secondary radar's interrogation modes. */
  modes: ("A" | "C" | "S")[];
  peak_db: number;
  seconds: number;
};

/** dsp/src/v2x.rs: Station. `kind`: ETSI's station type (5 car, 6 bus, 11 tram, 15 roadside unit...). `place`: the last
 *  it said. Its pseudonym is not given out. */
export type V2xStation = {
  kind: number;
  messages: string[];
  packets: number;
  signed: boolean;
  place?: { lat: number; lon: number; speed_kmh: number | null; heading: number | null } | null;
};

/** dsp/src/v2x.rs: Report. Vehicles and roadside units on 5.9 GHz, over 802.11p or, as C-V2X, over LTE's sidelink
 *  (dsp/src/cv2x.rs). */
export type V2xReport = {
  standard: "ITS-G5" | "DSRC" | "C-V2X";
  packets: number;
  stations: V2xStation[];
  /** DENM events: ETSI's cause code and sub-cause. */
  warnings: { cause: number; sub: number }[];
  channel: number;
  seconds: number;
};

/** dsp/src/constellation.rs: where the symbols of a decoder that read the signal lay. `points` and `ideal` hold
 *  `dims` numbers a point (I and Q, or for frequency shift keying the level alone), 40 to the unit of an ideal
 *  constellation with a mean power of one. MER as ETSI TR 101 290 measures it, over `symbols` symbols. */
export type Constellation = {
  modulation: "bpsk" | "qpsk" | "oqpsk" | "pi4_dqpsk" | "dqpsk" | "d8psk" | "sdpsk" | "psk8" | "apsk16" | "apsk32" | "qam16" | "qam64" | "qam256" | "fsk2" | "fsk4" | "c4fm" | "vsb8";
  dims: 1 | 2;
  points: number[];
  ideal: number[];
  mer_db: number;
  symbols: number;
  /** The carrier it was read on, where one capture holds several (LTE, 5G). */
  freq_hz?: number;
  /** Measured on a modulation the signal alone suggested, not on a decoder's word. */
  blind?: boolean;
  /** For OFDM, the MER across the channel: a group of `per_group` neighbouring carriers a value, from the lowest up,
   *  null where too few cells fell (pilots, the middle carrier, another layer's segment). */
  carriers?: { mer_db: (number | null)[]; per_group: number; spacing_hz: number };
};

/** dsp/src/constellation.rs: the eye of Gaussian frequency shift keying, whose filter leaves no points to show. Each
 *  trace is the frequency from a symbol before a decision to a symbol after it, `2·per_symbol + 1` numbers, 40 to
 *  the deviation. `error` is how far the frequency lies from the course its symbols give it, a share of the deviation. */
export type Eye = {
  modulation: "gmsk" | "gfsk";
  per_symbol: number;
  traces: number[];
  error: number;
  deviation_hz?: number;
  symbols: number;
};

/** One target's result from a capture (`wasm::Identified`). */
export type Identified = {
  key: string;
  classification: Classification;
  /** How far anything steady at a narrow target stands over what surrounds it, dB: about 0 where there is nothing.
   *  Null where the capture cannot tell. */
  stands_db: number | null;
  rds: RdsStation | null;
  /** Confirmed carriers inside the target; a merged target can hold several operators' carriers. */
  lte: LteCarrier[];
  /** 5G cells inside the target, the strongest on each frequency. */
  nr: NrCell[];
  /** 3G carriers inside the target, each with its strongest cell. */
  umts: UmtsCell[];
  /** The strongest NB-IoT cell inside the target. */
  nbiot: NbiotCell | null;
  ble: BleReport | null;
  adsb: AdsbReport | null;
  tetra: TetraCell | null;
  dect: DectReport | null;
  am: AmReport | null;
  wifi: WifiReport | null;
  dab: DabReport | null;
  dvbt2: Dvbt2Report | null;
  dvbt: DvbtReport | null;
  isdbt: IsdbtReport | null;
  atsc: AtscReport | null;
  atsc3: Atsc3Report | null;
  dtmb: DtmbReport | null;
  dvbs: DvbsReport | null;
  vor: VorReport | null;
  gsm: GsmReport | null;
  dmr: DmrSummary | null;
  voice: VoiceReport | null;
  sonde: Sonde | null;
  vdl2: Vdl2Summary | null;
  acars: AcarsSummary | null;
  hfdl: HfdlSummary | null;
  ais: AisSummary | null;
  lora: LoraReport | null;
  meters: { telegrams: MeterTelegram[]; seconds: number } | null;
  /** Also on Wi-Fi and Bluetooth targets: their frames share the channels. */
  wpan: WpanReport | null;
  /** The same: Bluetooth Classic hops over the whole band. */
  btc: BtcReport | null;
  /** The same: only the public audio broadcasts and the drones of the Bluetooth LE heard in the capture. */
  announced: BleReport | null;
  zwave: ZwaveReport | null;
  sigfox: SigfoxReport | null;
  elrs: ElrsReport | null;
  adsl: AdslReport | null;
  pager: PagerSummary | null;
  eot: EotReport | null;
  sarsat: Pick<SarsatSummary, "beacons"> | null;
  argos: ArgosReport | null;
  uat: UatReport | null;
  meteor: MeteorReport | null;
  geosat: GeosatReport | null;
  orbcomm: OrbcommReport | null;
  nfm: FmVoiceReport | null;
  /** A picture sent as sound was on the air (dsp/src/sstv.rs: Report). */
  sstv: { mode: string; pulses: number } | null;
  dme: DmeReport | null;
  iridium: IridiumReport | null;
  gnss: GnssSky | null;
  radar: RadarReport | null;
  v2x: V2xReport | null;
  dsc: DscReport | null;
  mpt1327: MptReport | null;
  r09: { telegrams: Telegram[]; seconds: number; width_hz: number } | null;
  tetrapol: TetrapolReport | null;
  homing: HomingBeacon | null;
  packet: PacketReport | null;
  drm: DrmReport | null;
  cdr: CdrReport | null;
  hd: HdStation | null;
  video: VideoReport | null;
  /** Carrier or channel centre measured in the capture, Hz. */
  freq_hz: number | null;
  /** That frequency on the service's channel raster, when it has one. */
  channel_hz: number | null;
  /** A narrow signal's width, measured around `freq_hz` (the sweep's comes from its bins and can be many times wider). */
  width_hz?: number | null;
  /** What the features said (only the parts the app looks at). */
  features?: { width_hz: number; envelope: { duty: number } };
  /** rtl_433's messages (LoRa's, the meters', ADS-L's, Z-Wave's, Zigbee's, Bluetooth Classic's, Auracast's and Remote
   *  ID's in Bluetooth too, as the same kind of device message), added by the analysis worker. */
  ism?: IsmEvent[] | null;
  /** From the decoder that read the target, when it demodulates (not from pulse captures). */
  constellation?: Constellation | null;
  /** The same for Gaussian FSK (GSM, DECT, Bluetooth, AIS, radiosondes). */
  eye?: Eye | null;
  /** LTE and 5G: one for each carrier whose broadcast channel was read, with its `freq_hz`. */
  carrier_constellations?: Constellation[];
  /** An LTE cell's warnings, from a capture long enough for them (dsp/src/lte_warnings.rs), added by the analysis worker. */
  broadcasts?: BroadcastPage[];
};

/** dsp/src/acars.rs: Acars, a message as VHF ACARS and VDL2 carry it. */
export type Acars = {
  mode: string;
  reg: string;
  label: string;
  block_id: string;
  flight: string | null;
  msg_num: string | null;
  text: string;
  /** Not in what was kept before there was such a thing. */
  atc?: Atc | null;
  crc_ok: boolean;
};

/** dsp/src/arinc622.rs: Atc, what air traffic services say inside a message. */
export type Atc = {
  /** The ground station's address. */
  station: string;
  kind: "report" | "contract" | "adsc" | "cpdlc";
  report: AtcReport | null;
  /** The phrases of controller and pilot, in English as they see them. */
  says: string[];
};
export type AtcReport = {
  lat: number;
  lon: number;
  alt_ft: number;
  /** When it was there, seconds past the hour. */
  past_hour_s: number;
  emergency: boolean;
  flight: string | null;
  icao: string | null;
  track_deg: number | null;
  ground_kt: number | null;
  climb_fpm: number | null;
  mach: number | null;
  wind_deg: number | null;
  wind_kt: number | null;
  temp_c: number | null;
  next: { lat: number; lon: number; alt_ft: number | null; in_s: number | null }[];
};

/** dsp/src/acars.rs: Message; `t` in seconds of stream, `down` from an aircraft. */
export type AcarsMessage = { t: number; channel_hz: number; down: boolean; acars: Acars };

/** dsp/src/acars.rs: Summary. `count` all messages so far, `messages` the last hundred. */
export type AcarsSummary = {
  count: number;
  channels_hz: number[];
  aircraft: { reg: string; flight: string | null; messages: number; first_s: number; last_s: number }[];
  messages: AcarsMessage[];
};

/** dsp/src/hfdl.rs: Summary. `bursts` read, `lost` only noticed; `at_s` a second of the UTC day, `icao` in hex,
 *  `messages` the last hundred. */
export type HfdlSummary = {
  bursts: number;
  lost: number;
  channels_hz: number[];
  stations: { id: number; name: string | null; squitters: number; channels_hz: number[]; last_s: number }[];
  aircraft: { icao: string | null; flight: string | null; reg: string | null; lat: number | null; lon: number | null; at_s: number | null; station: number; messages: number; last_s: number }[];
  messages: AcarsMessage[];
};

/** dsp/src/aero.rs: Summary. `news` grows with whatever is worth keeping, `satellite_deg` is east of Greenwich and null
 *  until it is certain which satellite it is, `messages` the last hundred, `others` those that aren't ACARS. */
export type AeroSummary = {
  on_air: { hz: number; bits_s: number; frames: number; lost: number; db: number }[];
  news: number;
  satellite_deg: number | null;
  stations: { id: number; name: string | null; channels_hz: number[]; last_s: number }[];
  aircraft: { icao: string; reg: string | null; station: number; messages: number; last_s: number }[];
  messages: AcarsMessage[];
  others: number;
};

/** dsp/src/timecode.rs: Reading. The time a station gave last. */
export type TimecodeReading = {
  id: "DCF77" | "MSF" | "JJY" | "WWVB" | "ALS162" | "e-CzasPL" | "DCF49" | "DCF39" | "HGA22" | "WWV" | "WWVH" | "WWV/WWVH";
  hz: number;
  /** The time, s since 1970 UTC, and how far ahead of it the station's local time is. */
  unix_s: number;
  offset_min: number;
  /** Null: the station doesn't say. */
  summer: boolean | null;
  /** Summer time is about to begin or end. */
  change: boolean;
  /** A leap second is announced. */
  leap: boolean;
  dut1_ms: number | null;
};

/** dsp/src/wwv.rs: Reading. */
export type WwvTime = { id: "WWV" | "WWVH" | null; unix_s: number; age_s: number; summer: boolean; change: boolean; leap: boolean; dut1_ms: number };

/** dsp/src/timecode.rs: Summary. `at_s`: when that time was, s of the stream. `beats`: carriers keyed like a station's,
 *  with the seconds of the minute being heard (if `marked`, from its first), and how many minutes could not be read. */
export type TimecodeSummary = {
  stations: (TimecodeReading & { count: number; at_s: number })[];
  beats: { id: TimecodeReading["id"]; hz: number; seconds: number[]; marked: boolean; missed: number }[];
};

/** dsp/src/navtex.rs: Summary. Stations on the air now, `phasing` between messages, and the last messages: `id` the
 *  station's letter, the subject's and two digits, null when it was missed; `*` in the text for a character lost; `open`
 *  while it is coming, `whole` from its name to its end. */
export type NavtexSummary = {
  on_air: { hz: number; off_hz: number; phasing: boolean }[];
  messages: { hz: number; id: string | null; text: string; at_s: number; last_s: number; chars: number; lost: number; open: boolean; whole: boolean }[];
};

/** dsp/src/inmarsat.rs: Area. Which ships a message is for: those in one of the 21 areas of the seas or on a stretch of
 *  coast in it, `nm` nautical miles around a place, or from a south-west corner so many degrees north and east. */
export type SafetyArea =
  | { shape: "navarea"; number: number }
  | { shape: "coast"; number: number; coast: string; subject: string }
  | { shape: "circle"; lat: number; lon: number; nm: number }
  | { shape: "rectangle"; lat: number; lon: number; north: number; east: number };

/** dsp/src/inmarsat.rs: Summary. The satellites on the air, each with the frames read and lost and how strong the last one
 *  was, and the last messages; `[…]` in the text for a piece missing, `whole` when none is. */
export type SafetynetSummary = {
  on_air: { hz: number; off_hz: number; region: number | null; frames: number; lost: number; db: number }[];
  messages: { hz: number; region: number | null; id: number; kind: "warning" | "distress" | "rescue" | "general"; priority: number; area: SafetyArea | null; text: string; at_s: number; last_s: number; whole: boolean }[];
};

/** dsp/src/fax.rs: Summary. The channels with a station on, and the charts, the latest at the end: `width` in points, `open`
 *  while one is coming, `whole` from its first line to its last. */
export type FaxSummary = {
  on_air: number[];
  pictures: { id: number; hz: number; at_s: number; last_s: number; width: number; lines: number; lines_a_minute: number; open: boolean; whole: boolean }[];
};

/** A chart, or a geostationary satellite's picture, as it stands, by its id in the summary, in shades of grey. */
export type FaxImage = { id: number; width: number; height: number; grey: Uint8Array<ArrayBuffer> };

/** dsp/src/hams.rs: Summary. Who was heard on this stream, the last at the end: `dial_hz` where their mode is on the band,
 *  `db` against the noise in 2500 Hz, `text` the last message in FT8, FT4 or JS8, `power_dbm` what WSPR says of the transmitter;
 *  `read` counts the transmissions. */
export type HamsSummary = {
  stations: { call: string; mode: "ft8" | "ft4" | "js8" | "wspr"; dial_hz: number; db: number; locator: string | null; power_dbm: number | null; text: string | null; count: number; first_s: number; last_s: number }[];
  read: number;
};

/** dsp/src/sstv.rs: Shown. A picture of this stream: its `rows` of `height` so far, on the dial `hz`; `header`: it was heard
 *  from its beginning; `at_s` when that was, or would have been. */
export type SstvShown = { id: number; hz: number; mode: string; width: number; rows: number; height: number; header: boolean; over: boolean; db: number; at_s: number };
/** The ones coming and the last few that ended. */
export type SstvSummary = { pictures: SstvShown[] };

/** dsp/src/sarsat.rs: Beacon. What a distress beacon's message says. `id`: the 15 hexadecimal digits it is registered under,
 *  without its position; `kind`: "epirb", "elt", "plb", "ssas" or "reference"; `mid`: the country, as a ship's number begins;
 *  `within_m`: how far off the position may be by its resolution; `altitude_m`: from, to. */
export type SarsatBeacon = {
  id: string;
  kind: string | null;
  mid: number;
  test: boolean;
  cancelled: boolean;
  mmsi: string | null;
  call: string | null;
  registration: string | null;
  icao: string | null;
  operator: string | null;
  serial: number | null;
  approval: number | null;
  lat: number | null;
  lon: number | null;
  within_m: number | null;
  altitude_m: [number, number | null] | null;
  nature: string[];
  automatic: boolean | null;
  homing: boolean;
};

/** dsp/src/sarsat.rs: Summary. Beacons, the latest at the end; times in seconds of the stream. */
export type SarsatSummary = { beacons: (SarsatBeacon & { hz: number; db: number; bursts: number; first_s: number; last_s: number })[]; bursts: number };

/** dsp/src/galileo.rs: Heard. `confirmed`: its orbit and clock passed; `refuted`: they are wrong again and again. */
export type GalileoSatellite = { prn: number; cn0_db: number; pages: number; confirmed: boolean; refuted: boolean };

/** dsp/src/galileo.rs: Report. `verdict`: what the signatures say, as osnma.rs has it; `reception`: how it goes until they do;
 *  `blocks` of `blocks_all` parts of the signed root key came (0 before the first says how many); `ahead_s`: the satellites'
 *  time less the computer's. */
export type GalileoReport = {
  verdict: "unknown" | "authentic" | "forged" | "late" | "unsigned" | "off" | "silent" | "unread";
  reception: "searching" | "nothing" | "weak" | "reading";
  satellites: GalileoSatellite[];
  tags: number;
  blocks: number;
  blocks_all: number;
  signed: boolean;
  ahead_s: number | null;
  seconds: number;
};

/** dsp/src/hydrogen.rs: Profile. How much the noise rises at each speed of hydrogen, as a share of all of it, the first at
 *  `from_kms` and `step_kms` apart. Positive goes away from here. */
export type HydrogenProfile = {
  seconds: number;
  from_kms: number;
  step_kms: number;
  share: number[];
  peak: { kms: number; share: number; sigma: number } | null;
};

/** dsp/src/trails.rs: News. Echoes of meteors, times in seconds of the stream; `gone`: when those began that turned out to
 *  come by the clock, which meteors don't. */
export type TrailsNews = { echoes: { at_s: number; for_s: number; hz: number; db: number }[]; gone: number[] };

/** dsp/src/ais.rs: Message. What one message says, or all of a station's so far. `kind`: "A" big ships, "B" small ones,
 *  "base" a shore station, "aton" a buoy or a lighthouse, "sar" a rescue aircraft. */
export type AisMessage = {
  mmsi: number;
  msg_type: number;
  kind: "A" | "B" | "base" | "aton" | "sar" | null;
  name: string | null;
  callsign: string | null;
  imo: number | null;
  /** For "aton" the type of the mark. */
  ship_type: number | null;
  length_m: number | null;
  beam_m: number | null;
  draught_m: number | null;
  destination: string | null;
  /** Navigational status: 0 under way, 1 at anchor, 5 moored… */
  status: number | null;
  lat: number | null;
  lon: number | null;
  speed_kn: number | null;
  course: number | null;
  heading: number | null;
};

/** dsp/src/ais.rs: Ship. Times in seconds of stream, `trail` (lat, lon) as it moved. */
export type AisShip = { last: AisMessage; messages: number; first_s: number; last_s: number; trail: [number, number][] };
export type AisSummary = { ships: AisShip[]; messages: number };

/** dsp/src/vdl2.rs: Summary. Times in seconds of stream; addresses are 24-bit (ICAO for aircraft). */
export type Vdl2Summary = {
  bursts: number;
  frames: number;
  stations: { addr: number; kind: "aircraft" | "ground"; reg: string | null; flight: string | null; frames: number; first_s: number; last_s: number }[];
  messages: { t: number; channel_hz: number; from: number; to: number; acars: Acars }[];
};

/** dsp/src/meteor.rs: Summary. What a Meteor pass followed so far gave: `channels` of the scanner heard (1 to 6),
 *  `drawn` the ones the picture shows as red, green and blue. */
export type MeteorSummary = {
  frames: number;
  corrected: number;
  spacecraft: number | null;
  channels: number[];
  drawn: number[];
  lines: number;
  packets: number;
  broken: number;
  seconds: number;
};

/** dsp/src/geosat.rs: Summary. What a geostationary weather satellite sent so far. `products`: `locked`, encrypted, so only
 *  the name is known; `unread`, coded in a way that isn't read here. `pictures`, the latest at the end: `width` and `height`
 *  as kept, `sent_…` as it was sent, `lines` of `sent_height` that came. */
export type GeosatSummary = {
  mode: GeosatReport["mode"] | null;
  satellite: string | null;
  spacecraft: number | null;
  frames: number;
  fill: number;
  corrected: number;
  packets: number;
  broken: number;
  live: boolean;
  mer_db: number | null;
  products: (GeosatProduct & { files: number; last_s: number; locked: boolean; unread: boolean })[];
  pictures: {
    id: number; product: GeosatProduct; time_ms: number | null; width: number; height: number; sent_width: number; sent_height: number; lines: number; open: boolean; whole: boolean; at_s: number; last_s: number;
  }[];
  texts: { name: string; text: string; at_s: number }[];
  seconds: number;
};

/** A picture as it is so far, RGBA. */
export type Drawn = { width: number; height: number; rgba: Uint8ClampedArray };

/** dsp/src/ssdv.rs: About. A balloon's picture, `whole` when no packet of it is missing. Times in seconds of stream. */
export type BalloonPicture = { id: number; callsign: string; width: number; height: number; packets: number; whole: boolean; open: boolean; at_s: number; last_s: number };

/** dsp/src/sonde.rs: Frame. */
export type SondeFrame = {
  serial: string;
  frame: number;
  lat: number | null;
  lon: number | null;
  alt_m: number | null;
  speed_kmh: number | null;
  heading: number | null;
  climb_ms: number | null;
  satellites: number | null;
  /** Of the air around it; absent from sondes saved before they were read. */
  temperature_c?: number | null;
  humidity?: number | null;
  pressure_hpa?: number | null;
  battery_v?: number | null;
  gps_time_ms: number | null;
  blocks_ok: number;
  blocks: number;
  extended: boolean;
};

/** dsp/src/sonde.rs: Sonde. Times in seconds of stream; trail as [lat, lon, alt]. */
export type Sonde = {
  /** "RS41", "DFM", "M10", "M20", "Horus" or "Wenet". */
  kind: string;
  /** The finer model ("DFM-17"), when its frames tell. */
  model: string | null;
  serial: string;
  last: SondeFrame;
  frames: number;
  first_s: number;
  last_s: number;
  trail: [number, number, number][];
  max_alt_m: number;
  landing: [number, number] | null;
  /** What the crew has written, the latest last (Wenet). */
  texts?: string[];
};

/** dsp/src/dmr.rs: Call. Times in seconds of stream. */
export type DmrCall = {
  slot: number | null;
  group: boolean;
  /** Talkgroup (group call) or called radio. */
  target: number;
  source: number;
  emergency: boolean;
  privacy: boolean;
  fid: number;
  cc: number | null;
  first_s: number;
  last_s: number;
  ended: boolean;
};

/** dsp/src/dmr.rs: Summary. */
export type DmrSummary = {
  bursts: number;
  voice: number;
  data: number;
  idle: number;
  /** "bs" repeater, "ms" radios, "direct" direct mode, "rc". */
  sources: string[];
  colour_codes: number[];
  calls: DmrCall[];
  csbk: number[];
  seconds: number;
};

/** dsp/src/voice.rs: Call, in D-STAR, YSF, M17, P25, NXDN or dPMR. Times in seconds of stream. */
export type VoiceCall = {
  mode: string;
  /** Call sign, or a P25, NXDN or dPMR radio ID. */
  from: string | null;
  /** Call sign, "CQCQCQ" or "ALL" for everybody, or a talkgroup or radio ID of the professional modes. */
  to: string | null;
  /** Repeaters and gateways named on air. */
  via: string[];
  group: boolean | null;
  /** null: this mode doesn't say, or its header was missed. */
  encrypted: boolean | null;
  emergency: boolean;
  /** A radio amateur's text to everybody and where the station says it is; absent from calls saved before. */
  text?: string | null;
  lat?: number | null;
  lon?: number | null;
  first_s: number;
  last_s: number;
  ended: boolean;
};

/** dsp/src/voice.rs: Summary. */
export type VoiceReport = {
  frames: number;
  modes: string[];
  /** P25 network access codes, the most common first. */
  nacs: number[];
  /** NXDN radio access numbers. */
  rans: number[];
  /** dPMR colour codes. */
  colours: number[];
  calls: VoiceCall[];
  seconds: number;
};

/** dsp/src/dmr.rs: Burst. */
export type DmrBurst = {
  t: number;
  sync: string;
  score: number;
  slot: number | null;
  cc: number | null;
  data_type: number | null;
  lc: { flco: number; fid: number; emergency: boolean; privacy: boolean; target: number; source: number } | null;
  csbk: [number, number, number[]] | null;
};

/** dsp/src/gsm.rs: Report. A GSM base station's broadcast carrier. */
export type GsmReport = {
  freq_offset_hz: number;
  fcch: number;
  sch_ok: number;
  ncc: number | null;
  bcc: number | null;
  frame_number: number | null;
  bcch_ok: number;
  bcch_tried: number;
  mcc: string | null;
  mnc: string | null;
  lac: number | null;
  cell_id: number | null;
  /** Neighbours' channels (SI2, SI2bis, SI2ter) and the cell's own (SI1), as ARFCNs. */
  neighbours: number[];
  cell_channels: number[];
  /** By how much the cell asks phones to prefer it (SI3), absent before it was read. */
  reselect_offset_db?: number | null;
  system_info: string[];
  /** The cell has a channel for Cell Broadcast on this carrier; the blocks of it read, and the pages whole. */
  broadcast_channel?: boolean;
  broadcast_blocks?: number;
  broadcasts?: BroadcastPage[];
  snr_db: number;
  seconds: number;
};

/** What a text may be sent in. */
export type WrittenKind = "rtty" | "morse" | "psk" | "ale" | "mfsk";

/** dsp/src/written.rs: Text. `middle_hz` is in the sound; `text` has `*` for each of the `lost` letters, `open` while more may come.
 *  In ALE it is a line for each transmission, with `*` where a part of it is missing, and `middle_hz` is how far off the dial the stations are. */
export type WrittenText = { id: number; kind: WrittenKind; baud: number; shift_hz: number; middle_hz: number; text: string; lost: number; age_s: number; open: boolean };

/** dsp/src/mfsk.rs: Picture. `height` rows were announced, `rows` have come. */
export type WrittenPicture = { id: number; mode: string; middle_hz: number; width: number; rows: number; height: number; open: boolean; age_s: number };

/** dsp/src/same.rs: Alert. The header of a warning on North America's weather radio or a broadcast station. */
export type SameAlert = {
  /** "WXR", "CIV", "EAS" or "PEP". */
  originator: string;
  /** "TOR", "RWT". */
  event: string;
  /** The part of a county, the state, the county: "PSSCCC". */
  places: string[];
  minutes: number;
  /** When it was sent, UTC: the day of the year from 1. */
  day: number;
  hour: number;
  minute: number;
  station: string;
};

/** dsp/src/cbs.rs: Page. A message (or a page of one) to everybody in a cell. Without a text the identifier says it all. */
export type BroadcastPage = { id: number; serial: number; kind: "alert" | "test" | "info"; language: string | null; page: number; of: number; text: string };

/** dsp/src/vor.rs: Report. A navigation beacon from a narrow capture of ~20 s: a VOR, an ILS localizer or glide path, a
 *  marker or an NDB. */
export type VorReport = {
  kind: "vor" | "ils" | "gs" | "outer" | "middle" | "inner" | "ndb" | null;
  carrier_offset_hz: number;
  cnr_db: number;
  /** The Morse name read most often, and every reading. */
  ident: string | null;
  idents: string[];
  /** Magnetic bearing from the beacon to the receiver, degrees, and how much it wandered in 3 s pieces. */
  radial_deg: number | null;
  radial_spread_deg: number | null;
  var_depth: number;
  sub_depth: number;
  ref_deviation_hz: number;
  loc90: number;
  loc150: number;
  /** Localizer and glide path: 90 Hz minus 150 Hz depth (positive: left of the course for an approaching aircraft, or
   *  above the path). */
  ddm: number | null;
  ident_depth: number;
  seconds: number;
};

export type CaptureTarget = { key: string; freqHz: number; widthHz: number };

export type ToAnalysis =
  /** `minSweeps`: no analysis before that many sweeps (single-FFT rows are too noisy on their own). */
  | { type: "grid"; grid: Grid; capacity: number; minSweeps: number }
  | { type: "row"; row: Float32Array }
  /** The radio's own fingerprint for the current grid and gains (null: none). */
  | { type: "baseline"; mean: Float32Array | null }
  | { type: "clear" }
  /** `back`: the samples are wanted back with the answer. */
  | { type: "identify"; id: number; cs8: ArrayBuffer; sampleRate: number; centerHz: number; targets: CaptureTarget[]; pulses?: boolean; warningsHz?: number; dvbt?: DvbtStream; back?: boolean };

export type FromAnalysis =
  | {
      type: "analysis";
      mean: Float32Array;
      max: Float32Array;
      floor: Float32Array;
      signals: DetectedSignal[];
      sweeps: number;
    }
  /** `failed`: the recogniser broke down; its worker is of no more use. `cs8`: the samples, if they were wanted back. */
  | { type: "identified"; id: number; results: Identified[]; ms: number; failed?: boolean; cs8?: ArrayBuffer };

/** Finds a device this origin already has permission for (workers cannot show the chooser). */
export async function findDevice(vendorId: number, productId: number, serial: string, nth = 0): Promise<USBDevice> {
  const all = await navigator.usb.getDevices();
  const same = all.filter((d) => d.vendorId === vendorId && d.productId === productId && (d.serialNumber ?? "") === serial);
  const dev = same[nth] ?? same[0];
  if (!dev) throw new Error("device not found or no permission");
  return dev;
}

/** `open()`, tried again for a few seconds while claiming the device fails: a reload (Vite's too, after an edit)
 *  opens it while the page before still holds it, and that one lets go within a second or two. Without this the
 *  radio says "in use by another tab" right after every reload. Other errors go through at once. */
export async function openRetrying<T>(dev: USBDevice, open: () => Promise<T>): Promise<T> {
  for (let attempt = 0; ; attempt++) {
    try {
      return await open();
    } catch (err) {
      if (attempt >= 5 || !/claimInterface|Unable to claim|Could not connect to the RTL-SDR/i.test(String(err))) throw err;
      await dev.close().catch(() => {});
      await new Promise((r) => setTimeout(r, 800));
    }
  }
}
