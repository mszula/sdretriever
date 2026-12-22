// Digital voice (DMR, P25, NXDN, dPMR, D-STAR, YSF, M17): listening on a channel and what was heard there (who transmits, colour codes,
// calls). Only the open signalling, from the headers of calls, no voice.
import { ago, tr } from "../i18n.ts";
import type { DmrHeard, VoiceHeard } from "../inventory.ts";
import { store, useStore } from "../store.ts";
import { callLines, dmrLast, heardText, sourcesText } from "../voice.ts";
import { Reads } from "./parts.tsx";
import { JobKey } from "./ui.tsx";

type Props = { freq: number; emitterId?: number; saved: DmrHeard | null; savedVoice: VoiceHeard | null; canListen: boolean };

/** On a signal's card: what digital voice said here, and listening for more. */
export function DmrBlock({ freq, emitterId, saved, savedVoice, canListen }: Props) {
  const snap = useStore();
  const d = snap.dmr && Math.abs(snap.dmr.freqHz - freq) < 6.25e3 ? snap.dmr : null;
  const union = <T,>(a: T[] = [], b: T[] = []) => [...new Set([...a, ...b])];
  const sources = union(saved?.sources, d?.summary?.sources);
  const dmrCodes = union(saved?.colour_codes, d?.summary?.colour_codes);
  const ccs = union(dmrCodes, union(savedVoice?.colours, d?.voice?.colours));
  const nacs = union(savedVoice?.nacs, d?.voice?.nacs);
  const rans = union(savedVoice?.rans, d?.voice?.rans);
  // the mode heard last goes first: a channel that carried DMR once and NXDN since is an NXDN channel
  const dmrFirst = d?.summary?.sources.length || d?.summary?.colour_codes.length ? !d.voice?.modes.length : dmrLast(saved ?? undefined, savedVoice ?? undefined);
  const dmrMode = sources.length || dmrCodes.length ? ["DMR"] : [];
  const others = union(savedVoice?.modes, d?.voice?.modes);
  const modes = dmrFirst ? [...dmrMode, ...others] : [...others, ...dmrMode];
  // this session's calls on top of the saved ones
  const calls = callLines(saved, savedVoice, d).slice(-12).reverse();
  const facts = [
    sources.length > 0 && sourcesText(sources),
    ccs.length > 0 && tr("colour code {cc}", { cc: ccs.join(", ") }),
    nacs.length > 0 && `NAC ${nacs.map((n) => n.toString(16).toUpperCase().padStart(3, "0")).join(", ")}`,
    rans.length > 0 && `RAN ${rans.join(", ")}`,
  ].filter(Boolean);
  return (
    <Reads title={d ? tr("Digital voice monitoring") : modes.join(", ") || tr("Digital voice")}>
      {facts.length > 0 && <p>{facts.join(", ")}</p>}
      <p className="muted">
        {d
          ? d.live
            ? (heardText(d.summary, d.voice, d.seconds) ?? tr("Quiet for {seconds} s. A repeater only transmits while someone talks.", { seconds: Math.round(d.seconds) }))
            : tr("Tuning…")
          : modes.length
            ? tr("Shows who transmits and to which group. No audio.")
            : tr("Could be a business, public service or amateur radio. Monitoring will tell which digital voice it uses, if any: DMR, P25, NXDN, dPMR, D-STAR, YSF or M17.")}
      </p>
      {calls.length > 0 && (
        <ul className="rows">
          {calls.map((c, i) => (
            <li key={`${c.first}-${i}`} className="entry">
              <span className="t-name">{c.text}</span>
              <span className="t-small muted">
                {[modes.length > 1 && c.mode, ago(c.first), `${Math.max(1, Math.round((c.last - c.first) / 1000))} s`, !c.ended && tr("end not heard")].filter(Boolean).join(", ")}
              </span>
            </li>
          ))}
        </ul>
      )}
      {(d || canListen) && (
        <JobKey running={!!d} start={tr("Monitor digital voice")} end={tr("Stop monitoring")} onStart={() => store.listenDmr(freq, emitterId)} onEnd={() => store.endDmr()} />
      )}
    </Reads>
  );
}
