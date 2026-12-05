// DMR: listening on a channel, what was heard there (colour code, who transmits, calls), and the channels on the
// Radio comms screen. Only the open signalling: talkgroups and radio IDs from the call headers, no voice.
import { Radio, Square } from "lucide-react";

import { ago, tr, trn } from "../i18n.ts";
import type { DmrHeard } from "../inventory.ts";
import type { DmrCall } from "../radio/protocol.ts";
import { store, useStore } from "../store.ts";

/** Who the bursts came from, by the code the decoder gives. */
function sourceName(x: string): string {
  switch (x) {
    case "bs":
      return tr("repeater");
    case "ms":
      return tr("handhelds");
    case "direct":
      return tr("direct mode");
    case "rc":
      return tr("reverse channel");
    default:
      return x;
  }
}

export function sourcesText(s: string[]): string {
  return s.map(sourceName).join(", ");
}

type CallRow = Omit<DmrCall, "first_s" | "last_s"> & { first: number; last: number };

function callText(c: CallRow): string {
  const who = c.group ? tr("group {id}", { id: c.target }) : tr("to radio {id}", { id: c.target });
  return [
    tr("{target} ← radio {source}", { target: who, source: c.source }),
    c.slot && tr("slot {slot}", { slot: c.slot }),
    c.emergency && tr("EMERGENCY"),
    c.privacy && tr("encrypted"),
  ]
    .filter(Boolean)
    .join(", ");
}

/** DMR is used on professional VHF/UHF (and 800/900 MHz) channels a few kHz wide. */
export function dmrRange(hz: number): boolean {
  return [[66e6, 88e6], [136e6, 174e6], [400e6, 480e6], [806e6, 941e6]].some(([lo, hi]) => hz >= lo && hz <= hi);
}

/** On a signal's card: what DMR said here, and listening for more. */
export function DmrBlock({ freq, emitterId, saved, canListen }: { freq: number; emitterId?: number; saved: DmrHeard | null; canListen: boolean }) {
  const snap = useStore();
  const d = snap.dmr && Math.abs(snap.dmr.freqHz - freq) < 6.25e3 ? snap.dmr : null;
  // this session's calls with wall-clock times, on top of the saved ones
  const live: CallRow[] = d?.summary?.calls.map(({ first_s, last_s, ...c }) => ({ ...c, first: d.startedAt + first_s * 1000, last: d.startedAt + last_s * 1000 })) ?? [];
  const calls = [...(saved?.calls ?? []), ...live].slice(-12).reverse();
  const sources = [...new Set([...(saved?.sources ?? []), ...(d?.summary?.sources ?? [])])];
  const ccs = [...new Set([...(saved?.colour_codes ?? []), ...(d?.summary?.colour_codes ?? [])])];
  const s = d?.summary;
  return (
    <div className="rds dmr" aria-live="off">
      <div className="ps">{d ? tr("DMR monitoring") : "DMR"}</div>
      <div className="meta">
        {d
          ? d.live
            ? s?.bursts
              ? trn(s.bursts, "{n} burst in {seconds} s, {voice} with voice. Scan paused.", "{n} bursts in {seconds} s, {voice} with voice. Scan paused.", {
                  seconds: Math.round(d.seconds),
                  voice: s.voice,
                })
              : tr("Quiet for {seconds} s. A repeater only transmits while someone talks.", { seconds: Math.round(d.seconds) })
            : tr("Tuning…")
          : sources.length
            ? tr("Shows who transmits and to which group. No audio.")
            : tr("Could be a business or public service radio. Monitoring will tell if it's DMR.")}
      </div>
      {(sources.length > 0 || ccs.length > 0) && (
        <div className="facts">
          {[sources.length > 0 && sourcesText(sources), ccs.length > 0 && tr("colour code {cc}", { cc: ccs.join(", ") })].filter(Boolean).join(", ")}
        </div>
      )}
      {calls.length > 0 && (
        <ul className="devices">
          {calls.map((c, i) => (
            <li key={`${c.first}-${i}`}>
              <div className="what">{callText(c)}</div>
              <div className="meta">
                {[ago(c.first), `${Math.max(1, Math.round((c.last - c.first) / 1000))} s`, !c.ended && tr("end not heard")].filter(Boolean).join(", ")}
              </div>
            </li>
          ))}
        </ul>
      )}
      {(d || canListen) && (
        <div className="listen">
          {d ? (
            <button className="btn primary" onClick={() => store.endDmr()}>
              <Square className="icon" size={15} aria-hidden="true" /> {tr("Stop monitoring")}
            </button>
          ) : (
            <button className="btn" onClick={() => store.listenDmr(freq, emitterId)}>
              <Radio className="icon" size={16} aria-hidden="true" /> {tr("Monitor DMR")}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
