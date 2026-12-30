// The calls of ships (DSC) on the Radio comms screen: who called whom on channel 70, or on medium and short waves.
import { dscBand, dscFacts, isDistress, station, type DscSaved } from "../dsc.ts";
import { ago, clock, num, tr, trn } from "../i18n.ts";
import { listenerAt, store, useStore } from "../store.ts";
import type { Point } from "./map.ts";
import { Tool } from "./parts.tsx";
import { More, Part, Select, Tag } from "./ui.tsx";

const LISTED = 10;
/** After this long without a call it is worth saying what these waves need, seconds. */
const LONG_S = 300;

const freq = (hz: number) => (hz > 30e6 ? dscBand(hz) : `${num(hz / 1e3, hz % 1e3 ? 1 : 0)} kHz`);

function Calls({ calls, home }: { calls: DscSaved[]; home: Point | null }) {
  return (
    <ul className="rows">
      {calls.map((c) => (
        <li key={`${c.hz}|${c.from}|${c.to}|${c.telecommand}|${c.eos}|${c.first}`} className="entry">
          <div>
            <div className="inline">
              <span className="t-name">{station(c.from)}</span>
              {isDistress(c) && <Tag>{tr("Call for help")}</Tag>}
            </div>
            <p>{dscFacts(c, home).join(", ")}</p>
            <p className="t-small muted">{[freq(c.hz), c.last - c.first > 30_000 && tr("since {time}", { time: clock(c.first) }), ago(c.last)].filter(Boolean).join(", ")}</p>
          </div>
        </li>
      ))}
    </ul>
  );
}

function Band() {
  const bands = store.dscBands();
  if (bands.length < 2) return null;
  return <Select label={tr("Band")} hideLabel width={220} value={store.dscHz} onChange={(e) => store.setDscBand(Number(e.target.value))} options={bands.map((hz) => [hz, dscBand(hz)])} />;
}

export function DscSection() {
  const snap = useStore();
  const s = snap.dsc;
  const calls = store.dscHeard();
  const home = listenerAt(snap);
  let text: string;
  if (s && !s.live) text = tr("Tuning…");
  else if (calls.length) text = trn(calls.length, "{n} call, last heard {ago}.", "{n} calls, last heard {ago}.", { ago: ago(calls[0].last) });
  else if (s) {
    text = tr("No calls on {band} yet.", { band: dscBand(s.freqHz) });
    if (s.seconds > LONG_S) text += " " + (s.freqHz > 30e6 ? tr("Ships are heard on it within tens of kilometres of the sea.") : tr("Short waves need a long wire or a loop for an antenna."));
  } else text = tr("Ships and coast stations call each other here before they talk, and call for help.");
  const more = calls.slice(LISTED);
  return (
    <Part title={tr("Ship calls (DSC)")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Monitor calls")}
        end={tr("End monitoring")}
        blocked={store.whyNot("dsc", store.dscHz)}
        onStart={() => store.listenDsc()}
        onEnd={() => store.endDsc()}
      >
        {!s && <Band />}
      </Tool>
      {calls.length > 0 && <Calls calls={calls.slice(0, LISTED)} home={home} />}
      {more.length > 0 && (
        <More title={trn(more.length, "{n} earlier call", "{n} earlier calls")}>
          <Calls calls={more} home={home} />
        </More>
      )}
    </Part>
  );
}
