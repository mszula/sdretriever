// A Meteor-M satellite on its card: what the captures heard, and the picture of a pass followed, live or the latest
// one saved.
import { useEffect, useRef } from "react";
import { ago, clock, tr, trn } from "../i18n.ts";
import type { MeteorPicture } from "../radio/protocol.ts";
import type { LrptHeard, MeteorHeard } from "../satellites.ts";
import { store, useStore } from "../store.ts";
import { Reads } from "./parts.tsx";
import { Facts, JobKey } from "./ui.tsx";

export function MeteorBlock({ freq, emitterId, heard, saved, canFollow }: { freq: number; emitterId?: number; heard?: MeteorHeard; saved?: LrptHeard; canFollow: boolean }) {
  const snap = useStore();
  const me = snap.meteor && Math.abs(snap.meteor.freqHz - freq) < 50e3 ? snap.meteor : null;
  const lines = me?.summary?.lines ?? 0;
  return (
    <Reads title="Meteor-M LRPT">
      <Facts
        rows={[
          !!heard?.apids.length && [tr("Instrument channels"), heard.apids.join(", ")],
          !!heard && [tr("Last heard"), clock(heard.at)],
        ]}
      />
      {me?.picture ? <Live picture={me.picture} /> : !me && saved && <Saved saved={saved} />}
      <p className="muted">
        {me
          ? me.live
            ? lines > 0
              ? trn(lines, "{n} line in {seconds} s. Scan paused.", "{n} lines in {seconds} s. Scan paused.", { seconds: Math.round(me.summary?.seconds ?? 0) })
              : tr("Waiting {seconds} s for the satellite.", { seconds: Math.round(me.summary?.seconds ?? 0) })
            : tr("Tuning…")
          : tr("A Russian weather satellite. It sends pictures of the Earth as it passes over.")}
      </p>
      {(me || canFollow) && (
        <JobKey running={!!me} start={tr("Receive pictures")} end={tr("Stop receiving")} onStart={() => store.followMeteor(freq, emitterId)} onEnd={() => store.endMeteor()} />
      )}
    </Reads>
  );
}

const ALT = () => tr("Picture from a weather satellite");

/** The picture of the pass under way, its newest lines in view. */
function Live({ picture }: { picture: MeteorPicture }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const c = canvas.current;
    if (!c) return;
    c.width = picture.width;
    c.height = picture.height;
    c.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(picture.rgba), picture.width, picture.height), 0, 0);
    box.current?.scrollTo({ top: box.current.scrollHeight });
  }, [picture]);
  return (
    <div className="lrpt" ref={box}>
      <canvas ref={canvas} role="img" aria-label={ALT()} />
    </div>
  );
}

function Saved({ saved }: { saved: LrptHeard }) {
  return (
    <figure className="lrpt-saved">
      <div className="lrpt">
        <img src={saved.image} alt={ALT()} width={saved.width} height={saved.height} />
      </div>
      <figcaption className="t-small muted">
        {ago(saved.startedAt)} ·{" "}
        <a href={saved.image} download={`meteor-${new Date(saved.startedAt).toISOString().slice(0, 16).replace(":", "")}.jpg`}>
          {tr("Save picture")}
        </a>
      </figcaption>
    </figure>
  );
}
