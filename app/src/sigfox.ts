// Sigfox devices (dsp/src/sigfox.rs) as device messages of the shape rtl_433's have, and in words. A device sends up to
// twelve bytes in the clear, and nothing says what they mean: it may be a meter or a door. So the bytes are shown
// under the same rule as meters' readings, and otherwise only how many there are.
import { tr, trn } from "./i18n.ts";
import { readingsVisible } from "./meters.ts";
import type { IsmEvent, SigfoxMessage, SigfoxReport } from "./radio/protocol.ts";

const SIGFOX = "Sigfox";

export const isSigfox = (ev: IsmEvent) => ev.model === SIGFOX;

const hex = (bytes: number[]) => bytes.map((b) => b.toString(16).toUpperCase().padStart(2, "0")).join(" ");

/** The messages of a capture or a monitor stretch. `at` adds the stretch's start (s). */
export function sigfoxEvents(r: SigfoxReport, at = 0): IsmEvent[] {
  return r.messages.map((m) => ({
    model: SIGFOX,
    at_s: at + m.first_s,
    // as Sigfox itself writes them: no zeros in front
    id: m.id.toString(16).toUpperCase(),
    freq: Math.round(m.freq_hz / 100) / 1e4,
    snr: Math.round(m.snr_db),
    baud: m.baud,
    seq: m.seq,
    bytes: m.payload.length,
    ...(m.bit === null ? { payload: hex(m.payload) } : { bit: Number(m.bit) }),
    ...(m.wants_reply ? { wants_reply: true } : {}),
  }));
}

/** When each of a message's transmissions was on the air, seconds in its stretch. */
export const sigfoxSpans = (m: SigfoxMessage): [number, number][] => m.times.map((t) => [t - 0.1, t + m.seconds + 0.1]);

/** A message goes out up to three times, so one may begin in one stretch and end in the next. */
export const sigfoxKey = (ev: IsmEvent): string => `${ev.id} ${ev.seq}`;

export const sigfoxIdentity = (ev: IsmEvent): string => String(ev.id);

export function sigfoxFacts(ev: IsmEvent): string[] {
  const single = typeof ev.bit === "number";
  const said = !readingsVisible(ev)
    ? single
      ? tr("a single bit")
      : trn(Number(ev.bytes), "{n} byte", "{n} bytes")
    : single
      ? tr("a single bit, {value}", { value: String(ev.bit) })
      : String(ev.payload);
  return [tr("message no. {n}", { n: String(ev.seq) }), said, ev.wants_reply === true && tr("waits for a reply")].filter((s): s is string => !!s);
}
