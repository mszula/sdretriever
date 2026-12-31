// What each radio is doing right now, in words, and how far along it is: the user should never have to wonder
// whether anything is happening. Shown under every radio in the menu and on the first page.
import { formatFreq } from "./bands.ts";
import { dabStation } from "./dab.ts";
import { dscBand } from "./dsc.ts";
import { bandName } from "./hams.ts";
import { num, tr } from "./i18n.ts";
import { RADIOS } from "./radio/radios.ts";
import type { RadioState, Snapshot } from "./store.ts";
import { WPAN_HZ } from "./zigbee.ts";

export type Activity = {
  /** What it does: the dot's colour and the line's look follow it. */
  phase: "connecting" | "error" | "idle" | "sweep" | "recognize" | "listen" | "decode";
  text: string;
  /** 0–1 when it can be told. */
  progress?: number;
};

/** A channel to the kHz (127.825 MHz). */
const f = (hz: number) => formatFreq(hz, hz >= 1e9 ? 4 : 3);
/** Where a sweep is: a tenth of a megahertz is plenty, and steadier to read as it runs. */
const at = (hz: number) => formatFreq(hz, 1);

export function activityOf(snap: Snapshot, r: RadioState): Activity {
  if (r.status === "connecting") return { phase: "connecting", text: tr("connecting…") };
  if (r.status === "error") return { phase: "error", text: radioError(r.error) };
  const l = snap.listening;
  if (l?.radio === r.id) {
    if (l.settings.mode === "air") {
      return { phase: "listen", text: !l.live ? tr("tuning to {freq}…", { freq: f(l.freqHz) }) : l.air ? tr("playing {freq}", { freq: f(l.air) }) : tr("listening to the whole airband") };
    }
    const station = dabStation(l);
    if (l.live && station) return { phase: "listen", text: tr("playing {station} (DAB)", { station }) };
    return { phase: "listen", text: l.live ? tr("playing {freq}", { freq: f(l.freqHz) }) : tr("tuning to {freq}…", { freq: f(l.freqHz) }) };
  }
  if (snap.tracking?.radio === r.id) return { phase: "decode", text: tr("following aircraft on {freq}", { freq: f(snap.tracking.freqHz) }) };
  if (snap.sensing?.radio === r.id && snap.sensing.freqHz === WPAN_HZ) return { phase: "decode", text: tr("listening for Zigbee, Thread and Bluetooth in 2.4 GHz") };
  if (snap.sensing?.radio === r.id) return { phase: "decode", text: tr("listening for devices on {freq}", { freq: f(snap.sensing.freqHz) }) };
  if (snap.aprs?.radio === r.id) return { phase: "decode", text: tr("decoding APRS on {freq}", { freq: f(snap.aprs.freqHz) }) };
  if (snap.dmr?.radio === r.id) return { phase: "decode", text: tr("decoding digital voice on {freq}", { freq: f(snap.dmr.freqHz) }) };
  if (snap.sonde?.radio === r.id) return { phase: "decode", text: tr("following radiosondes on {freq}", { freq: f(snap.sonde.freqHz) }) };
  if (snap.vdl2?.radio === r.id) return { phase: "decode", text: tr("decoding VDL2 messages from aircraft") };
  if (snap.acars?.radio === r.id) return { phase: "decode", text: tr("decoding ACARS messages from aircraft") };
  if (snap.hfdl?.radio === r.id) return { phase: "decode", text: tr("decoding HFDL around {freq}", { freq: f(snap.hfdl.freqHz) }) };
  if (snap.aero?.radio === r.id) return { phase: "decode", text: tr("reading a satellite's messages to aircraft around {freq}", { freq: f(snap.aero.freqHz) }) };
  if (snap.timecode?.radio === r.id) return { phase: "decode", text: tr("listening to time signals") };
  if (snap.navtex?.radio === r.id) return { phase: "decode", text: tr("reading NAVTEX around {freq}", { freq: f(snap.navtex.freqHz) }) };
  if (snap.safetynet?.radio === r.id) return { phase: "decode", text: tr("reading SafetyNET around {freq}", { freq: f(snap.safetynet.freqHz) }) };
  if (snap.fax?.radio === r.id) return { phase: "decode", text: tr("receiving weather charts around {freq}", { freq: f(snap.fax.freqHz) }) };
  if (snap.geosat?.radio === r.id) return { phase: "decode", text: tr("receiving a weather satellite on {freq}", { freq: f(snap.geosat.freqHz) }) };
  if (snap.hams?.radio === r.id) return { phase: "decode", text: tr("reading radio amateurs on {band}", { band: bandName(snap.hams.freqHz) }) };
  if (snap.sstv?.radio === r.id) return { phase: "decode", text: tr("receiving SSTV pictures on {band}", { band: bandName(snap.sstv.freqHz) }) };
  if (snap.dsc?.radio === r.id) return { phase: "decode", text: tr("reading the calls of ships on {band}", { band: dscBand(snap.dsc.freqHz) }) };
  if (snap.sarsat?.radio === r.id) return { phase: "decode", text: tr("listening for distress beacons") };
  if (snap.hydrogen?.radio === r.id) return { phase: "decode", text: tr("listening for hydrogen on {freq}", { freq: at(snap.hydrogen.freqHz) }) };
  if (snap.galileo?.radio === r.id) return { phase: "decode", text: tr("checking Galileo's signatures on {freq}", { freq: at(snap.galileo.freqHz) }) };
  if (snap.trails?.radio === r.id) return { phase: "decode", text: tr("counting meteors on {freq}", { freq: f(snap.trails.freqHz) }) };
  if (snap.ais?.radio === r.id) return { phase: "decode", text: tr("decoding AIS messages from ships") };
  if (r.recording) {
    return {
      phase: "sweep",
      text: tr("recording its fingerprint, sweep {done} of {target}", r.recording),
      progress: r.recording.done / r.recording.target,
    };
  }
  if (!snap.scanning) return { phase: "idle", text: tr("ready") };
  // as the software sweeps clamp it: a page's bands on the other end of the spectrum leave nothing to sweep (a recording
  // is played whole)
  const st = snap.playback ? { loMhz: 0, hiMhz: Number.POSITIVE_INFINITY } : snap.settings;
  const [lo, hi] = [Math.max(r.minHz, Math.floor(st.loMhz) * 1e6), Math.min(r.maxHz, Math.ceil(st.hiMhz) * 1e6)];
  if (r.maxHz && (hi <= lo || (r.gap && lo >= r.gap[0] && hi <= r.gap[1]))) {
    const top = num(r.maxHz / 1e6, 0);
    const parts = r.gap ? `${num(r.gap[0] / 1e6, 0)}, ${num(r.gap[1] / 1e6, 0)}–${top}` : top; // 0–31, 60–260
    return { phase: "idle", text: tr("waiting: the bands scanned are outside its {lo}–{hi} MHz", { lo: num(r.minHz / 1e6, 1), hi: parts }) };
  }
  if (r.status !== "scanning") return { phase: "sweep", text: tr("starting the scan…") };

  const rec = snap.recognition;
  const round = rec.round;
  const roundProgress = round.total ? round.done / round.total : undefined;
  const capturing = rec.now[r.id];
  if (capturing !== undefined) {
    return {
      phase: "recognize",
      text: tr("recognising {freq} ({done} of {total})", { freq: f(capturing), done: Math.min(round.total, round.done + 1), total: round.total }),
      progress: roundProgress,
    };
  }
  if ((rec.waitingBy[r.id] ?? 0) > 0) return { phase: "recognize", text: tr("recognising the signals one by one…"), progress: roundProgress };

  // sweeping
  if (snap.playback) return { phase: "sweep", text: tr("playing") };
  const { software, minSweeps } = RADIOS[r.kind].sweep;
  if (software) {
    // slow enough to show where it is
    const p = Math.floor(r.progress * 100);
    const where = r.atHz !== undefined ? at(r.atHz) : null;
    const text =
      r.sweeps === 0
        ? where
          ? tr("first sweep, {p}%, at {freq}", { p, freq: where })
          : tr("first sweep, starting…")
        : where
          ? tr("sweeping, {p}%, at {freq}", { p, freq: where })
          : tr("sweeping, a pass takes {s} s", { s: Math.round(r.sweepMs / 1000) });
    return { phase: "sweep", text, progress: r.progress };
  }
  if (r.sweeps < minSweeps) {
    return {
      phase: "sweep",
      text: tr("first look at the band, sweep {done} of {target}", { done: r.sweeps, target: minSweeps }),
      progress: r.sweeps / minSweeps,
    };
  }
  if (rec.enabled && r.look < 1) return { phase: "sweep", text: tr("sweeping before it recognises signals, {p}%", { p: Math.floor(r.look * 100) }), progress: r.look };
  return { phase: "sweep", text: tr("sweeping, a sweep every {s} s", { s: num(r.sweepMs / 1000, 1) }) };
}

/** The part of docs/setup.md that helps when the system doesn't let the browser have a radio: on Linux a udev rule may be
 *  missing or a kernel driver may hold the radio, on Windows it may have another driver than WinUSB. macOS needs neither.
 *  Null when the error is about something else. */
export function setupPart(e: string | undefined, agent = navigator.userAgent): "linux" | "windows" | null {
  if (!e || !/claimInterface|Unable to claim|Could not connect to the RTL-SDR|Access denied|SecurityError/i.test(e)) return null;
  if (/Windows/.test(agent)) return "windows";
  return /Linux/.test(agent) && !/Android/.test(agent) ? "linux" : null;
}

/** Chrome's USB errors, and the radio workers' own, in words that say what to do. */
export function radioError(e: string | undefined): string {
  if (!e) return tr("error");
  if (/claimInterface|Unable to claim|Could not connect to the RTL-SDR/i.test(e)) return tr("in use by another tab or program");
  if (/stopped responding|no data for/i.test(e)) return tr("stopped responding, plug it in again");
  if (/^no answer$/.test(e)) return tr("not answering, plug it in again");
  if (/is not open$/i.test(e)) return tr("not open, connect it again");
  if (/busy listening/i.test(e)) return tr("busy with something else");
  if (/device not found or no permission/i.test(e)) return tr("not found, connect it again");
  if (/firmware too old/i.test(e)) return tr("its firmware is too old for sweeping, update it");
  if (/stopped before it began/i.test(e)) return tr("stopped before it began");
  if (/(request|read) \S+ returned/i.test(e)) return tr("refused a USB request, plug it in again");
  if (/transfer returned/i.test(e)) return tr("lost the USB connection, plug it in again");
  if (/NetworkError|transfer error|USB read failed/i.test(e)) return tr("lost the USB connection, plug it in again");
  if (/^(radio|analysis) worker:/.test(e)) return tr("failed to start, reload the page");
  if (/unsupported tuner/i.test(e)) return tr("its tuner chip is not supported (E4000, FC0012, FC0013, FC2580)");
  if (/disconnected|NotFoundError|No device selected/i.test(e)) return tr("disconnected");
  if (/Access denied|SecurityError/i.test(e)) return tr("no USB access");
  return e;
}
