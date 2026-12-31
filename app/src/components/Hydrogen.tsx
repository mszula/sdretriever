// Hydrogen of the Milky Way on the Aviation screen, beside the meteors: a hill in the noise of the sky.
import { formatFreq } from "../bands.ts";
import { HYDROGEN_HZ } from "../hydrogen.ts";
import { ago, num, tr, trn } from "../i18n.ts";
import type { HydrogenProfile } from "../radio/protocol.ts";
import { store, useStore } from "../store.ts";
import { Rows, Tool } from "./parts.tsx";
import { More, Part } from "./ui.tsx";

const [W, H] = [300, 90];
/** What the drawing is high at least, so that the noise of an empty sky doesn't look like hills. */
const LOWEST_TOP = 0.02;

/** The hill by the speed of the gas: what comes closer on the left. */
function Hill({ profile: { share, step_kms, from_kms, peak } }: { profile: HydrogenProfile }) {
  const top = Math.max(LOWEST_TOP, ...share) * 1.1;
  const x = (i: number) => (i / (share.length - 1)) * W;
  const y = (v: number) => H - Math.max(0, Math.min(1, (v / top + 0.15) / 1.15)) * H;
  const line = share.map((v, i) => `${x(i).toFixed(1)},${y(v).toFixed(1)}`).join(" ");
  const end = Math.abs(from_kms);
  return (
    <div data-fam="air">
      <svg className="hill" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" role="img" aria-label={tr("The noise by the speed of hydrogen")}>
        <line className="axis" x1={W / 2} x2={W / 2} y1={0} y2={H} />
        <polygon className="area" points={`0,${y(0)} ${line} ${W},${y(0)}`} />
        {peak && <line className="axis" x1={x((peak.kms - from_kms) / step_kms)} x2={x((peak.kms - from_kms) / step_kms)} y1={0} y2={8} />}
      </svg>
      <div className="plate-axis t-print">
        <span>{tr("{speed} km/s closer", { speed: num(end) })}</span>
        <span>0</span>
        <span>{tr("{speed} km/s away", { speed: num(end) })}</span>
      </div>
    </div>
  );
}

function minutes(p: HydrogenProfile): string {
  const n = Math.max(1, Math.round(p.seconds / 60));
  return trn(n, "{n} minute", "{n} minutes");
}

function found({ peak }: HydrogenProfile): string {
  if (!peak) return tr("no hydrogen");
  const by = { percent: num(peak.share * 100, 1), speed: num(Math.abs(peak.kms)) };
  if (Math.abs(peak.kms) < 3) return tr("{percent}% over the noise, not moving", by);
  return peak.kms > 0 ? tr("{percent}% over the noise, going away at {speed} km/s", by) : tr("{percent}% over the noise, coming at {speed} km/s", by);
}

export function HydrogenSection() {
  const { hydrogen: s } = useStore();
  const kept = store.hydrogenHeard();
  const now = s ? s.heard.profile : (kept[0]?.profile ?? null);
  let text: string;
  if (s && !s.live) text = tr("Tuning…");
  else if (now?.peak) text = tr("Hydrogen heard: {what}.", { what: found(now) });
  else if (s) text = tr("Nothing yet. Point the antenna at the Milky Way and wait a few minutes.");
  else text = tr("Hydrogen between the stars glows on {freq}. It takes a directional antenna with an amplifier, pointed at the Milky Way.", { freq: formatFreq(HYDROGEN_HZ, 2) });
  const earlier = s ? kept : kept.slice(1);
  return (
    <Part title={tr("Hydrogen of the Milky Way")} note={now ? minutes(now) : undefined}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Listen for hydrogen")}
        end={tr("Stop listening")}
        blocked={store.whyNot("hydrogen", HYDROGEN_HZ)}
        onStart={() => store.listenForHydrogen()}
        onEnd={() => store.endHydrogen()}
      />
      {now && <Hill profile={now} />}
      {earlier.length > 0 && (
        <More title={tr("Earlier")}>
          <Rows items={earlier.map((e) => ({ key: String(e.at), name: ago(e.at), sub: [found(e.profile), minutes(e.profile)].join(", ") }))} />
        </More>
      )}
    </Part>
  );
}
