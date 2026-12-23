// Where the symbols of a decoder that read the signal landed: the points of its constellation around the ideal ones,
// or for frequency shift keying the level of each symbol, time going down as on the waterfall. The colour is the
// signal's family; the tighter the clouds, the cleaner the signal. With no decoder, the modulation is the one the
// signal itself suggested (blind.rs), and the card says it is an estimate.
import type { Ink } from "../inks.ts";
import { num, tr } from "../i18n.ts";
import type { Constellation } from "../radio/protocol.ts";
import { Reads } from "./parts.tsx";
import { Facts } from "./ui.tsx";

/** Technical names, the same in every language. */
const NAMES: Record<Constellation["modulation"], string> = {
  bpsk: "BPSK",
  qpsk: "QPSK",
  oqpsk: "OQPSK",
  pi4_dqpsk: "π/4-DQPSK",
  dqpsk: "DQPSK",
  d8psk: "D8PSK",
  sdpsk: "SDPSK",
  psk8: "8PSK",
  qam16: "16-QAM",
  qam64: "64-QAM",
  qam256: "256-QAM",
  fsk2: "2FSK",
  fsk4: "4FSK",
  c4fm: "C4FM",
  vsb8: "8VSB",
};

export const modulationName = (c: Pick<Constellation, "modulation">) => NAMES[c.modulation] ?? c.modulation;

export function ConstellationBlock({ c, ink }: { c: Constellation; ink?: Ink }) {
  const name = modulationName(c);
  const mer = `${num(c.mer_db, 1)} dB`;
  return (
    <Reads title={c.dims === 1 ? tr("Symbol levels") : tr("Constellation")}>
      <div className="constellation-row">
        <Plot c={c} ink={ink} label={`${name}, MER ${mer}`} />
        <Facts
          rows={[
            [c.blind ? tr("Estimated modulation") : tr("Modulation"), name],
            ["MER", <span key="m" title={tr("Modulation error ratio over {n} symbols: the higher, the cleaner the signal.", { n: num(c.symbols) })}>{mer}</span>],
          ]}
        />
      </div>
    </Reads>
  );
}

function Plot({ c, ink, label }: { c: Constellation; ink?: Ink; label: string }) {
  // room for the ideal points and some of the noise around them, within what the numbers can hold
  const reach = Math.min(127, Math.max(60, 1.6 * Math.max(...c.ideal.map(Math.abs))));
  const dot = reach * 0.018;
  if (c.dims === 1) {
    const rows = c.points.length;
    const h = reach;
    return (
      <svg className="constellation levels" data-fam={ink} viewBox={`${-reach} 0 ${2 * reach} ${h}`} role="img" aria-label={label}>
        {c.ideal.map((x) => (
          <line key={x} className="ideal" x1={x} x2={x} y1={0} y2={h} />
        ))}
        {c.points.map((x, i) => (
          <circle key={i} cx={x} cy={((i + 0.5) / rows) * h} r={dot} />
        ))}
      </svg>
    );
  }
  const ideal = pairs(c.ideal);
  // dense constellations (64- and 256-QAM) get rings that leave room between them
  const gap = Math.min(...ideal.flatMap(([a, b], i) => ideal.slice(i + 1).map(([x, y]) => Math.hypot(a - x, b - y))));
  const ring = Math.min(dot * 2.6, 0.3 * gap);
  return (
    <svg className="constellation" data-fam={ink} viewBox={`${-reach} ${-reach} ${2 * reach} ${2 * reach}`} role="img" aria-label={label}>
      <line className="axis" x1={-reach} x2={reach} y1={0} y2={0} />
      <line className="axis" x1={0} x2={0} y1={-reach} y2={reach} />
      {pairs(c.points).map(([i, q], k) => (
        <circle key={k} cx={i} cy={-q} r={dot} />
      ))}
      {ideal.map(([i, q]) => (
        <circle key={`${i},${q}`} className="ideal" cx={i} cy={-q} r={ring} />
      ))}
    </svg>
  );
}

function pairs(v: number[]): [number, number][] {
  const out: [number, number][] = [];
  for (let k = 0; k + 1 < v.length; k += 2) out.push([v[k], v[k + 1]]);
  return out;
}
