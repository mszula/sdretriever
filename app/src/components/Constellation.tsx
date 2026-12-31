// Where the symbols of a decoder that read the signal landed: the points of its constellation around the ideal ones,
// or for frequency shift keying the level of each symbol, time going down as on the waterfall. The colour is the
// signal's family; the tighter the clouds, the cleaner the signal. With no decoder, the modulation is the one the
// signal itself suggested (blind.rs), and the card says it is an estimate. Gaussian FSK gets an eye diagram instead:
// the frequency around each decision, all laid over each other; the wider the eye, the cleaner the signal.
import type { Ink } from "../inks.ts";
import { num, tr } from "../i18n.ts";
import type { Constellation, Eye } from "../radio/protocol.ts";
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
  apsk16: "16APSK",
  apsk32: "32APSK",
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
      {c.carriers && <CarrierMer m={c.carriers} ink={ink} />}
    </Reads>
  );
}

/** Highest MER drawn, as the DSP gives it at most. */
const MER_TOP = 45;

/** An OFDM channel's MER, a bar for each group of neighbouring carriers, the lowest on the left. */
function CarrierMer({ m, ink }: { m: NonNullable<Constellation["carriers"]>; ink?: Ink }) {
  const n = m.mer_db.length;
  const half = (n * m.per_group * m.spacing_hz) / 2;
  const mhz = (hz: number) => `${hz > 0 ? "+" : hz < 0 ? "−" : ""}${num(Math.abs(hz) / 1e6, Math.abs(hz) < 1e6 ? 2 : 1)} MHz`;
  const at = (i: number) => (i + 0.5) * m.per_group * m.spacing_hz - half;
  return (
    <figure className="carrier-mer" data-fam={ink} title={tr("From the lowest carrier to the highest. A dip is where an echo fades the channel or something interferes there.")}>
      <figcaption>{tr("MER across the channel")}</figcaption>
      <svg viewBox={`0 0 ${n} ${MER_TOP}`} preserveAspectRatio="none" role="img" aria-label={tr("MER across the channel")}>
        {m.mer_db.map((v, i) => {
          if (v == null) return null;
          const h = Math.max(0.5, Math.min(v, MER_TOP));
          return (
            <rect key={i} x={i + 0.12} width={0.76} y={MER_TOP - h} height={h}>
              <title>{`${mhz(at(i))}: ${num(v, 1)} dB`}</title>
            </rect>
          );
        })}
      </svg>
      <div className="carrier-mer-axis">
        <span>{mhz(-half)}</span>
        <span>0</span>
        <span>{mhz(half)}</span>
      </div>
    </figure>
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

const EYE_NAMES: Record<Eye["modulation"], string> = { gmsk: "GMSK", gfsk: "GFSK" };

export function EyeBlock({ e, ink }: { e: Eye; ink?: Ink }) {
  const name = EYE_NAMES[e.modulation] ?? e.modulation;
  const error = `${num(e.error * 100, 1)} %`;
  const dev = e.deviation_hz;
  return (
    <Reads title={tr("Eye diagram")}>
      <div className="constellation-row">
        <EyePlot e={e} ink={ink} label={`${name}, ${tr("FSK error")} ${error}`} />
        <Facts
          rows={[
            [tr("Modulation"), name],
            [tr("FSK error"), <span key="e" title={tr("How far the frequency strays from where its symbols put it, over {n} symbols: the lower, the cleaner the signal.", { n: num(e.symbols) })}>{error}</span>],
            dev !== undefined && [tr("Deviation"), `±${num(dev / 1e3, dev < 1e4 ? 2 : 1)} kHz`],
          ]}
        />
      </div>
    </Reads>
  );
}

function EyePlot({ e, ink, label }: { e: Eye; ink?: Ink; label: string }) {
  const n = 2 * e.per_symbol + 1;
  // two symbols across, the deviation at 40 either side and room for the overshoot
  const w = 100;
  const reach = 64;
  const x = (j: number) => (j / (n - 1)) * w;
  const traces: string[] = [];
  for (let k = 0; k + n <= e.traces.length; k += n) {
    traces.push(e.traces.slice(k, k + n).map((v, j) => `${x(j).toFixed(1)},${(-Math.max(-reach, Math.min(reach, v))).toFixed(1)}`).join(" "));
  }
  return (
    <svg className="constellation eye" data-fam={ink} viewBox={`0 ${-reach} ${w} ${2 * reach}`} preserveAspectRatio="none" role="img" aria-label={label}>
      <line className="axis" x1={0} x2={w} y1={0} y2={0} />
      <line className="axis" x1={w / 2} x2={w / 2} y1={-reach} y2={reach} />
      <line className="ideal" x1={0} x2={w} y1={-40} y2={-40} />
      <line className="ideal" x1={0} x2={w} y1={40} y2={40} />
      {traces.map((p, k) => (
        <polyline key={k} points={p} />
      ))}
    </svg>
  );
}
