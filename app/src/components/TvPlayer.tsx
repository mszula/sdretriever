// The picture of the programme being watched, on its multiplex's card, and a line on how the reception keeps up.
import { useEffect, useRef, useState } from "react";
import { num, tr } from "../i18n.ts";
import { store, type Watching } from "../store.ts";
import { TvVideo, type TvPicture } from "../tv-video.ts";

export function TvPlayer({ w }: { w: Watching }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [picture, setPicture] = useState<TvPicture>("waiting");
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    setPicture("waiting");
    const video = new TvVideo(canvas, setPicture);
    const off = store.onTvVideo((c) => video.push(c));
    return () => {
      off();
      video.close();
    };
  }, [w.radio, w.freqHz, w.service]);
  const st = w.status;
  const name = st?.services.find((s) => s.id === w.service)?.name ?? null;
  const lost = st?.frames ? st.lost / st.frames : 0;
  // each frame's decoding against the time the workers have for it
  const behind = w.decodeMs !== null && w.frameMs !== null && w.workers > 0 && w.decodeMs > w.frameMs * w.workers;
  const note =
    picture === "playing"
      ? null
      : picture === "unsupported"
        ? tr("This browser can't show {codec} video.", { codec: st?.video ?? "HEVC" })
        : !w.live
          ? tr("Tuning in…")
          : st?.scrambled
            ? tr("This programme is scrambled.")
            : tr("Waiting for the picture…");
  const facts = [
    st?.mer_db != null && `MER ${num(st.mer_db, 0)} dB`,
    lost >= 0.01 && tr("{pct}% of frames lost", { pct: Math.round(lost * 100) }),
    behind && tr("The computer doesn't keep up."),
    tr("Picture only, without sound."),
  ].filter(Boolean);
  return (
    <figure className="tv">
      <div className="tv-screen">
        <canvas ref={ref} aria-label={name ? tr("Picture of {name}", { name }) : tr("Picture")} />
        {note && <p className="tv-note">{note}</p>}
      </div>
      <figcaption className="t-small muted">{facts.join(", ")}</figcaption>
    </figure>
  );
}
