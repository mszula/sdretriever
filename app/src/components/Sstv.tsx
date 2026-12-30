// Pictures sent as sound: the monitor on the Radio comms screen, which goes from band to band or stays on one, with the
// picture that is coming and the ones received; and the same on the card of a signal that carries one.
import { ago, num, tr, trn } from "../i18n.ts";
import { freqText } from "../names.ts";
import type { Drawn, SstvShown } from "../radio/protocol.ts";
import { stopName, type SstvPicture } from "../sstv.ts";
import { store, useStore, type SstvSession } from "../store.ts";
import { Reads, Tool } from "./parts.tsx";
import { LivePicture, SavedPicture } from "./Received.tsx";
import { JobKey, More, Part, Select } from "./ui.tsx";

/** As many are shown at once, the rest on request. */
const SHOWN = 6;
/** A signal and a picture this near are the same channel, Hz. */
const SAME_HZ = 6e3;

const alt = () => tr("Picture received by radio");

/** The ones that are coming, as far as they have come. */
const comingOf = (v: SstvSession | null): [SstvShown, Drawn][] => (v?.summary.pictures ?? []).filter((p) => !p.over && v!.drawn[p.id]).map((p) => [p, v!.drawn[p.id]]);

function Pictures({ coming, saved }: { coming: [SstvShown, Drawn][]; saved: SstvPicture[] }) {
  if (!coming.length && !saved.length) return null;
  return (
    <div className="pictures">
      {coming.map(([p, picture]) => (
        <figure className="received-saved" key={`${p.id}-${p.at_s}`}>
          <LivePicture picture={picture} alt={alt()} />
          <figcaption className="t-small muted">
            {freqText(p.hz)}, {p.mode} · {tr("{percent}% received", { percent: num((100 * p.rows) / p.height) })}
          </figcaption>
        </figure>
      ))}
      {saved.map((p) => (
        <SavedPicture key={`${p.at}-${p.hz}`} image={p.image} width={p.width} height={p.rows} alt={alt()} name="sstv" at={p.at}>
          {freqText(p.hz)}, {p.mode} · {ago(p.last)}
        </SavedPicture>
      ))}
    </div>
  );
}

/** Whether the picture on the list is one of those that are coming, kept so that a reload doesn't lose it. */
const isComing = (p: SstvPicture, v: SstvSession | null) => comingOf(v).some(([c]) => Math.abs(p.at - (v!.startedAt + c.at_s * 1000)) < 5000 && Math.abs(p.hz - c.hz) < SAME_HZ);

export function SstvSection() {
  const snap = useStore();
  const v = snap.sstv;
  const saved = store.sstvHeard().filter((p) => !isComing(p, v));
  const stops = store.sstvBands();
  const more = saved.slice(SHOWN);
  return (
    <Part title={tr("Pictures by radio (SSTV)")}>
      <Tool
        text={v ? tr("Listening on {band}.", { band: stopName(v.freqHz, v.stops) }) : tr("Pictures that radio amateurs and the space station send as sound.")}
        running={!!v}
        start={tr("Receive pictures")}
        end={tr("End monitoring")}
        blocked={store.whyNot("sstv", store.sstvHz)}
        onStart={() => store.listenSstv()}
        onEnd={() => store.endSstv()}
      >
        {v && stops.length > 1 && (
          <Select
            label={tr("Band")}
            hideLabel
            width={270}
            value={v.stops.length > 1 || !stops.includes(v.freqHz) ? 0 : v.freqHz}
            options={[[0, tr("all bands in turn")], ...stops.map((hz): [number, string] => [hz, stopName(hz, stops)])]}
            onChange={(e) => store.listenSstv(Number(e.target.value) || null)}
          />
        )}
      </Tool>
      <Pictures coming={comingOf(v)} saved={saved.slice(0, SHOWN)} />
      {more.length > 0 && (
        <More title={trn(more.length, "{n} more picture", "{n} more pictures")}>
          <Pictures coming={[]} saved={more} />
        </More>
      )}
    </Part>
  );
}

export function SstvBlock({ freq }: { freq: number }) {
  const snap = useStore();
  const here = (hz: number) => Math.abs(hz - freq) < SAME_HZ;
  const v = snap.sstv;
  const running = v?.moreHz !== undefined && here(v.moreHz);
  const saved = store.sstvHeard().filter((p) => here(p.hz) && !isComing(p, v));
  return (
    <Reads title="SSTV">
      <Pictures coming={comingOf(v).filter(([p]) => here(p.hz))} saved={saved.slice(0, 1)} />
      <p className="muted">{tr("A picture sent as sound, line by line.")}</p>
      {(running || store.canDo("sstv", freq)) && (
        <JobKey running={running} start={tr("Receive pictures")} end={tr("Stop receiving")} onStart={() => store.receiveSstv(freq)} onEnd={() => store.endSstv()} />
      )}
    </Reads>
  );
}
