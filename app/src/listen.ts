// Listening by hand: the modes, their channel widths and tuning steps, and a first guess for a signal.
import type { ListenMode, ListenSettings } from "./radio/protocol.ts";
import { shownFreq, type Entry } from "./signals.ts";

export type ModeInfo = {
  mode: ListenMode;
  short: string;
  label: string;
  /** Channel widths to pick from, Hz; the first one is the default. */
  widths: number[];
  /** Tuning step, Hz. */
  step: number;
};

export const MODES: ModeInfo[] = [
  { mode: "wfm", short: "WFM", label: "Szerokie FM, radio", widths: [200e3], step: 100e3 },
  { mode: "nfm", short: "NFM", label: "Wąskie FM, krótkofalówki i przemienniki", widths: [12.5e3, 6.25e3, 25e3], step: 12.5e3 },
  { mode: "am", short: "AM", label: "AM, lotnictwo i fale średnie", widths: [8e3, 5e3, 10e3], step: 5e3 },
  { mode: "usb", short: "USB", label: "Górna wstęga, krótkofalowcy powyżej 10 MHz", widths: [2.7e3, 1.8e3, 2.4e3, 3e3], step: 100 },
  { mode: "lsb", short: "LSB", label: "Dolna wstęga, krótkofalowcy poniżej 10 MHz", widths: [2.7e3, 1.8e3, 2.4e3, 3e3], step: 100 },
  { mode: "cw", short: "CW", label: "Telegrafia, ton 700 Hz", widths: [500, 250, 1000], step: 50 },
];

export const modeInfo = (m: ListenMode): ModeInfo => MODES.find((x) => x.mode === m)!;

export function settingsFor(mode: ListenMode, prev?: ListenSettings): ListenSettings {
  return {
    mode,
    bandwidthHz: modeInfo(mode).widths[0],
    // wide FM has no squelch: coming from it, start with the automatic one
    squelch: mode === "wfm" ? "off" : prev && prev.mode !== "wfm" ? prev.squelch : "auto",
    squelchDb: prev?.squelchDb ?? -50,
  };
}

const FM_CLASSES = new Set(["fm_broadcast", "fm_broadcast_mono", "fm_wide"]);
const AM_CLASSES = new Set(["am", "am_voice", "carrier"]);

/** A first guess at how to listen to a signal: what recognition says, else its width. */
export function guessMode(e: Entry): ListenMode {
  const c = e.identity?.class;
  if (c && FM_CLASSES.has(c)) return "wfm";
  if (c && AM_CLASSES.has(c)) return "am";
  const mhz = shownFreq(e) / 1e6;
  if (mhz >= 108 && mhz <= 137) return "am"; // the airband is AM everywhere
  if (mhz < 30) return mhz < 10 ? "lsb" : "usb";
  const width = e.s.freq_hi - e.s.freq_lo;
  if (width >= 150e3 && width <= 300e3 && e.s.kind === "continuous") return "wfm";
  // remotes and sensors mostly switch the carrier on and off: AM makes their packets audible
  // the short-range bands of every region: 315 and 902–928 MHz in the Americas, 433 and 863–870 MHz elsewhere
  const ism = (mhz >= 314 && mhz <= 316) || (mhz >= 433.05 && mhz <= 434.79) || (mhz >= 863 && mhz <= 870) || (mhz >= 902 && mhz <= 928);
  if (c === "ism_device" || (ism && e.s.kind !== "continuous")) return "am";
  return "nfm";
}

export function formatStep(hz: number): string {
  return hz >= 1e3 ? `${(hz / 1e3).toLocaleString("pl-PL")} kHz` : `${hz} Hz`;
}
