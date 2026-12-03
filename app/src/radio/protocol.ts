// Messages between the main thread and the radio / analysis workers.

export type RadioKind = "hackrf" | "rtlsdr";

export type HackrfGains = { lna: number; vga: number; amp: boolean };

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
  | { type: "open"; vendorId: number; productId: number; serial: string }
  | { type: "scan"; settings: ScanSettings }
  /** New gains for the running sweep, applied on the fly. */
  | { type: "gains"; hackrf: HackrfGains; rtlGain: number | null }
  | { type: "stop" }
  | { type: "close" }
  /** Pause the sweep, record IQ around `centerHz` (gain set automatically), resume. */
  | { type: "capture"; id: number; centerHz: number; sampleRate: number; seconds: number }
  /** Pause the sweep and play a channel (`deemphasisUs` for broadcast FM: 50 or 75 depending on the region). A new
   *  frequency within the band already tuned only swaps the demodulator; the radio keeps streaming. */
  | { type: "listen"; freqHz: number; settings: ListenSettings; deemphasisUs: number }
  | { type: "stopListen" }
  /** Pause the sweep and follow aircraft on Mode S (1090 MHz). `around`: where the demo's aircraft fly. */
  | { type: "track"; freqHz: number; around: { lat: number; lon: number } | null }
  | { type: "stopTrack" }
  /** Pause the sweep and listen for 433/868 MHz devices (rtl_433) at `freqHz`. */
  | { type: "sense"; freqHz: number }
  | { type: "stopSense" };

/** Wide FM (broadcast, with RDS), narrow FM, AM, upper and lower sideband, CW. */
export type ListenMode = "wfm" | "nfm" | "am" | "usb" | "lsb" | "cw";

/** Squelch: always open, open on a channel standing over the band beside it, or over a power level. */
export type SquelchKind = "off" | "auto" | "level";

export type ListenSettings = { mode: ListenMode; bandwidthHz: number; squelch: SquelchKind; squelchDb: number };

export type FromRadio =
  | { type: "opened"; name: string; detail: string; minHz: number; maxHz: number }
  | { type: "grid"; grid: Grid }
  /** `partial`: a software sweep still in progress (preview only, not fed to the detector). */
  | { type: "row"; row: Float32Array; partial: boolean; sweep: number; sweepMs: number; mbps: number }
  | { type: "stopped" }
  | { type: "closed" }
  | { type: "error"; message: string }
  | { type: "capture"; id: number; cs8: ArrayBuffer; sampleRate: number; centerHz: number; vga: number; rms: number }
  | { type: "captureFailed"; id: number; message: string }
  | { type: "listening"; freqHz: number | null }
  | { type: "audio"; samples: Float32Array; rate: number }
  /** A few times a second while listening: the channel's power, whether the squelch is open, RDS (FM). */
  | { type: "listenRds"; station: RdsStation | null; powerDb: number; open: boolean }
  | { type: "tracking"; freqHz: number | null }
  /** Aircraft heard in the last minute; `seconds` of stream so far. */
  | { type: "aircraft"; aircraft: Aircraft[]; frames: number; seconds: number }
  | { type: "sensing"; freqHz: number | null }
  /** New device messages; `seconds` of stream looked at so far. */
  | { type: "ismEvents"; events: IsmEvent[]; seconds: number };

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
};

/** Mirrors `rds::Station` in dsp/src/rds.rs. */
export type RdsStation = {
  pi: number;
  ps: string;
  rt: string;
  pty: number | null;
  tp: boolean;
  ta: boolean;
  af_mhz: number[];
  clock: { utc_ms: number; offset_min: number } | null;
  groups: number;
  group_types: [string, number][];
  ps_complete: boolean;
};

export type Evidence = { key: string; value: number; detail?: string };

/** Mirrors `classify::Classification`. */
export type Classification = { class: string; family: string; confidence: number; evidence: Evidence[] };

/** Mirrors `lte::Carrier`: a carrier confirmed by its PSS/SSS, with the cells heard on it. */
export type LteCarrier = {
  freq_hz: number;
  /** Width of the occupied block it was found in (0: searched blind). */
  occupied_hz: number;
  band: string | null;
  earfcn: number | null;
  cells: { pci: number; n1: number; n2: number; above_db: number; sss_votes: number; sss_total: number }[];
};

/** One Bluetooth LE advertiser (`ble::Device`); names for the numbers are in ble.ts. */
export type BleDevice = {
  address: string;
  address_kind: "public" | "static" | "rpa" | "nrpa" | "random";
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
  modulation: number;
  rhythm: number;
  dropouts: number;
  speech: boolean;
  seconds: number;
};

/** What one capture showed on Mode S (`adsb::Report`). */
export type AdsbReport = { frames: number; seconds: number; aircraft: Aircraft[] };

/** What one capture of a Bluetooth LE advertising channel showed (`ble::Report`). */
export type BleReport = { packets: number; channels: number[]; seconds: number; devices: BleDevice[]; radios: number };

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
};

/** One target's result from a capture (`wasm::Identified`). */
export type Identified = {
  key: string;
  classification: Classification;
  rds: RdsStation | null;
  /** Confirmed carriers inside the target; a merged target can hold several operators' carriers. */
  lte: LteCarrier[];
  ble: BleReport | null;
  adsb: AdsbReport | null;
  tetra: TetraCell | null;
  dect: DectReport | null;
  am: AmReport | null;
  wifi: WifiReport | null;
  dab: DabReport | null;
  dvbt2: Dvbt2Report | null;
  /** Carrier or channel centre measured in the capture, Hz. */
  freq_hz: number | null;
  /** That frequency on the service's channel raster, when it has one. */
  channel_hz: number | null;
  /** What the features said (only the parts the app looks at). */
  features?: { width_hz: number; envelope: { duty: number } };
  /** rtl_433's messages, added by the analysis worker. */
  ism?: IsmEvent[] | null;
};

export type CaptureTarget = { key: string; freqHz: number; widthHz: number };

export type ToAnalysis =
  /** `minSweeps`: no analysis before that many sweeps (single-FFT rows are too noisy on their own). */
  | { type: "grid"; grid: Grid; capacity: number; minSweeps: number }
  | { type: "row"; row: Float32Array }
  /** The radio's own fingerprint for the current grid and gains (null: none). */
  | { type: "baseline"; mean: Float32Array | null }
  | { type: "clear" }
  | { type: "identify"; id: number; cs8: ArrayBuffer; sampleRate: number; centerHz: number; targets: CaptureTarget[] };

export type FromAnalysis =
  | {
      type: "analysis";
      mean: Float32Array;
      max: Float32Array;
      floor: Float32Array;
      signals: DetectedSignal[];
      sweeps: number;
    }
  | { type: "identified"; id: number; results: Identified[]; ms: number };

/** Finds a device this origin already has permission for (workers cannot show the chooser). */
export async function findDevice(vendorId: number, productId: number, serial: string): Promise<USBDevice> {
  const all = await navigator.usb.getDevices();
  const dev = all.find(
    (d) => d.vendorId === vendorId && d.productId === productId && (d.serialNumber ?? "") === serial,
  );
  if (!dev) throw new Error("device not found or no permission");
  return dev;
}
