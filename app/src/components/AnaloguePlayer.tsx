// The picture and the sound of analogue video, live: a TV channel or a camera's. The picture starts only when the user asks
// for it, and nothing of it is kept.
import { useEffect, useRef, useState } from "react";
import { num, tr } from "../i18n.ts";
import { PicturePlayer } from "../picture-player.ts";
import type { Entry } from "../signals.ts";
import { store, useStore, type Picturing } from "../store.ts";
import { Key } from "./ui.tsx";

/** Showing the video of a signal: the session if it is this signal's, why it can't begin, and how to start it. Null for
 *  what is no analogue video. */
export function usePicture(e: Entry): { here: Picturing | null; fm: boolean; whyNot: string | null; play: () => void } | null {
  const p = useStore().picturing;
  return pictureOf(e, p);
}

export function pictureOf({ s, emitter, identity }: Entry, p: Picturing | null) {
  if (identity?.class !== "analog_tv" && identity?.class !== "fm_video") return null;
  const fm = identity.video ? identity.video.modulation === "fm" : identity.class === "fm_video";
  // the vision carrier or the middle of the FM, not the centre of the TV channel
  const hz = identity.freqHz ?? s.freq;
  return {
    here: p && p.fm === fm && Math.abs(p.freqHz - hz) < 1e6 ? p : null,
    fm,
    whyNot: store.whyNotPicture(hz, fm),
    play: () => store.showPicture(hz, fm, emitter?.id),
  };
}

export function AnaloguePlayer({ p }: { p: Picturing }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const player = useRef<PicturePlayer | null>(null);
  const [sound, setSound] = useState(true);
  const soundRef = useRef(sound);
  soundRef.current = sound;
  useEffect(() => {
    if (!ref.current) return;
    const pl = new PicturePlayer(ref.current, !soundRef.current);
    player.current = pl;
    const off = store.onPicture((c) => pl.push(c));
    return () => {
      off();
      pl.close();
      player.current = null;
    };
  }, [p.radio, p.freqHz, p.fm]);
  useEffect(() => player.current?.setMuted(!sound), [sound]);
  const st = p.status;
  const note = !p.live ? tr("Tuning in…") : !st?.locked ? tr("Waiting for the picture…") : null;
  const facts = st?.locked
    ? [
        st.colour ?? tr("black and white"),
        st.snr_db !== null && `SNR ${num(st.snr_db, 0)} dB`,
        st.narrow && tr("This radio takes in too little of the channel for its colour and sound."),
        !st.narrow && !st.sound && tr("Picture only, without sound."),
        p.dropped > 0.05 && tr("The computer doesn't keep up."),
      ].filter(Boolean)
    : [];
  return (
    <figure className="tv">
      <div className="tv-screen analogue">
        <canvas ref={ref} aria-label={tr("Picture")} />
        {note && <p className="tv-note">{note}</p>}
      </div>
      <figcaption className="tv-foot">
        {st?.sound && (
          <Key light on={sound} icon="lamp" aria-pressed={sound} onClick={() => setSound(!sound)}>
            {tr("Sound")}
          </Key>
        )}
        {facts.length > 0 && <span className="t-small muted">{facts.join(", ")}</span>}
      </figcaption>
    </figure>
  );
}
