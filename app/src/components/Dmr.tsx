// DMR: listening on a channel, what was heard there (colour code, who transmits, calls), and the channels on the
// Łączność screen. Only the open signalling: talkgroups and radio IDs from the call headers, no voice.
import { Radio, Square } from "lucide-react";

import type { DmrHeard } from "../inventory.ts";
import type { DmrCall } from "../radio/protocol.ts";
import { ago } from "../signals.ts";
import { store, useStore } from "../store.ts";
import { count } from "../words.ts";

const SOURCES: Record<string, string> = { bs: "przemiennik", ms: "radiotelefony", direct: "tryb bezpośredni", rc: "sterowanie zwrotne" };

export function sourcesText(s: string[]): string {
  return s.map((x) => SOURCES[x] ?? x).join(", ");
}

type CallRow = Omit<DmrCall, "first_s" | "last_s"> & { first: number; last: number };

function callText(c: CallRow): string {
  const who = c.group ? `grupa ${c.target}` : `do radia ${c.target}`;
  const flags = [c.emergency && "ALARM", c.privacy && "szyfrowana"].filter(Boolean).join(", ");
  return `${who} ← radio ${c.source}${c.slot ? `, szczelina ${c.slot}` : ""}${flags ? `, ${flags}` : ""}`;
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
      <div className="ps">{d ? "Nasłuch DMR" : "DMR"}</div>
      <div className="meta">
        {d
          ? d.live
            ? s?.bursts
              ? `${count(s.bursts, "burst", "bursty", "burstów")} w ${Math.round(d.seconds)} s (${s.voice} z głosem, ${s.idle} bezczynnych). Skan jest wstrzymany.`
              : `Cisza od ${Math.round(d.seconds)} s. Rozmowy na kanałach firm i służb są krótkie i rzadkie, a przemiennik nadaje tylko wtedy, gdy ktoś mówi.`
            : "Stroję radio…"
          : sources.length
            ? "Cyfrowa łączność radiowa (ETSI DMR). Odczytujemy tylko jawną sygnalizację: kto nadaje, do jakiej grupy, bez dźwięku."
            : "To może być łączność radiowa firmy albo służby. Nasłuch sprawdzi, czy to DMR, i zapisze grupy i numery radiotelefonów z nagłówków rozmów."}
      </div>
      {(sources.length > 0 || ccs.length > 0) && (
        <div className="facts">
          {sources.length > 0 && `Nadaje: ${sourcesText(sources)}. `}
          {ccs.length > 0 && `Kod koloru ${ccs.join(", ")}.`}
        </div>
      )}
      {calls.length > 0 && (
        <ul className="devices">
          {calls.map((c, i) => (
            <li key={`${c.first}-${i}`}>
              <div className="what">{callText(c)}</div>
              <div className="meta">
                {ago(c.first)}, {Math.max(1, Math.round((c.last - c.first) / 1000))} s{c.ended ? "" : ", bez końca w zapisie"}
              </div>
            </li>
          ))}
        </ul>
      )}
      {(d || canListen) && (
        <div className="listen">
          {d ? (
            <button className="btn primary" onClick={() => store.endDmr()}>
              <Square className="icon" size={15} aria-hidden="true" /> Przestań nasłuchiwać
            </button>
          ) : (
            <button className="btn" onClick={() => store.listenDmr(freq, emitterId)}>
              <Radio className="icon" size={16} aria-hidden="true" /> Nasłuchuj DMR
            </button>
          )}
        </div>
      )}
    </div>
  );
}
