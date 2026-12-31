// Listening by hand: the modes, their channel widths and tuning steps, and a first guess for a signal.
import { AIRBAND } from "./airband.ts";
import { num, tr } from "./i18n.ts";
import type { ListenMode, ListenSettings } from "./radio/protocol.ts";
import { region } from "./region.ts";
import { shownFreq, shownWidth, type Entry } from "./signals.ts";

export type ModeInfo = {
  mode: ListenMode;
  short: string;
  /** In the interface language. */
  label: string;
  /** Channel widths to pick from, Hz; the first one is the default. */
  widths: number[];
  /** Tuning step, Hz. */
  step: number;
};

export const MODES: ModeInfo[] = [
  { mode: "wfm", short: "WFM", get label() { return tr("Wide FM, broadcast radio"); }, widths: [200e3], step: 100e3 },
  { mode: "nfm", short: "NFM", get label() { return tr("Narrow FM, walkie-talkies and repeaters"); }, widths: [12.5e3, 6.25e3, 25e3], step: 12.5e3 },
  { mode: "am", short: "AM", get label() { return tr("AM, aviation and medium wave"); }, widths: [8e3, 5e3, 10e3], step: 5e3 },
  { mode: "usb", short: "USB", get label() { return tr("Upper sideband, radio amateurs above 10 MHz"); }, widths: [2.7e3, 1.8e3, 2.4e3, 3e3], step: 100 },
  { mode: "lsb", short: "LSB", get label() { return tr("Lower sideband, radio amateurs below 10 MHz"); }, widths: [2.7e3, 1.8e3, 2.4e3, 3e3], step: 100 },
  { mode: "cw", short: "CW", get label() { return tr("Morse code, 700 Hz tone"); }, widths: [500, 250, 1000], step: 50 },
];

/** DAB: not a mode to pick for any signal (the station list of an ensemble starts it), but listening has one. */
export const DAB_MODE: ModeInfo = { mode: "dab", short: "DAB", get label() { return tr("DAB and DAB+ digital radio"); }, widths: [1_536_000], step: 1e3 };

/** DRM: a station's services start it, as with DAB. */
export const DRM_MODE: ModeInfo = { mode: "drm", short: "DRM", get label() { return tr("Digital DRM radio"); }, widths: [10e3], step: 1e3 };

/** The whole airband: started from the aviation page. */
export const AIR_MODE: ModeInfo = { mode: "air", short: "AM", get label() { return tr("The whole airband"); }, widths: [AIRBAND.widthHz], step: 25e3 };

export const modeInfo = (m: ListenMode): ModeInfo => (m === "dab" ? DAB_MODE : m === "drm" ? DRM_MODE : m === "air" ? AIR_MODE : MODES.find((x) => x.mode === m)!);

/** Settings for a DAB ensemble (tuned to its block centre): the station `sid` or, without one, the first. */
export const dabSettings = (sid?: string): ListenSettings => ({ mode: "dab", bandwidthHz: 1_536_000, squelch: "off", squelchDb: -50, dabSid: sid });

/** Settings for a DRM station tuned to its reference frequency: the service `id` or, without one, the first. */
export const drmSettings = (bandwidthHz: number, id?: number): ListenSettings => ({ mode: "drm", bandwidthHz, squelch: "off", squelchDb: -50, drmId: id });

export function settingsFor(mode: ListenMode, prev?: ListenSettings): ListenSettings {
  return {
    mode,
    bandwidthHz: modeInfo(mode).widths[0],
    // wide FM has no squelch: coming from it, start with the automatic one
    squelch: mode === "wfm" ? "off" : prev && prev.mode !== "wfm" ? prev.squelch : "auto",
    squelchDb: prev?.squelchDb ?? -50,
  };
}

/** The FM station `prev` with a programme of its HD Radio in place of the analogue sound, or without one. */
export const hdSettings = (program: number | undefined, prev?: ListenSettings): ListenSettings => ({ ...settingsFor("wfm", prev), hdProgram: program });

const FM_CLASSES = new Set(["fm_broadcast", "fm_broadcast_mono", "fm_wide"]);
/** Analogue two-way radio, as decoders heard it. */
const NFM_CLASSES = new Set(["fm_voice", "sstv", "r09"]);
const AM_CLASSES = new Set(["am", "am_voice", "am_broadcast", "homing", "carrier"]);

/** A first guess at how to listen to a signal: what recognition says, else its width. */
export function guessMode(e: Entry): ListenMode {
  const c = e.identity?.class;
  if (c && FM_CLASSES.has(c)) return "wfm";
  if (c && AM_CLASSES.has(c)) return "am";
  if (c && NFM_CLASSES.has(c)) return "nfm";
  if (c === "ssb_voice") return e.identity!.evidence.some((v) => v.key === "ssb_pitch" && v.detail === "lsb") ? "lsb" : "usb";
  const mhz = shownFreq(e) / 1e6;
  // the FM broadcast band (76–95 MHz in Japan): a crowded stretch of it can show up as one wide signal, still FM
  const [fmLo, fmHi] = region().id === "japan" ? [76, 95] : [87.5, 108];
  if (mhz >= fmLo && mhz < fmHi) return "wfm";
  if (mhz >= 108 && mhz <= 137) return "am"; // the airband is AM everywhere
  if (mhz < 30) return mhz < 10 ? "lsb" : "usb";
  const width = shownWidth(e);
  if (width >= 150e3 && width <= 300e3 && e.s.kind === "continuous") return "wfm";
  // remotes and sensors mostly switch the carrier on and off: AM makes their packets audible
  // the short-range bands of every region: 315 and 902–928 MHz in the Americas, 433 and 863–870 MHz elsewhere
  const ism = (mhz >= 314 && mhz <= 316) || (mhz >= 433.05 && mhz <= 434.79) || (mhz >= 863 && mhz <= 870) || (mhz >= 902 && mhz <= 928);
  if (c === "ism_device" || (ism && e.s.kind !== "continuous")) return "am";
  return "nfm";
}

export function formatStep(hz: number): string {
  if (hz < 1e3) return `${hz} Hz`;
  const khz = hz / 1e3;
  // as few decimals as the value needs: 12.5, 6.25, 100
  const digits = [0, 1, 2].find((d) => Math.abs(Math.round(khz * 10 ** d) - khz * 10 ** d) < 1e-6) ?? 3;
  return `${num(khz, digits, true)} kHz`;
}
