// The picture of the programme being watched, on its multiplex's card, its sound, its teletext and subtitles, and a line on
// how the reception keeps up. Of a radio station there is only the sound, and teletext if it sends any.
import { useEffect, useRef, useState } from "react";
import { num, tr } from "../i18n.ts";
import { DEFAULT_RADIO, kindOfId, RADIOS } from "../radio/radios.ts";
import { store, type Watching } from "../store.ts";
import { pickSubtitles, Subtitles } from "../subtitles.ts";
import { pagesOf } from "../teletext.ts";
import { TvAudio } from "../tv-audio.ts";
import { TvClock, TvVideo, type TvPicture } from "../tv-video.ts";
import { TeletextKeys, TeletextScreen, type TeletextOpen, type TeletextPages } from "./Teletext.tsx";
import { Key } from "./ui.tsx";

const SUBTITLES_KEY = "sdretriever.subtitles";
const NONE: TeletextPages = new Map();

export function TvPlayer({ w, radio }: { w: Watching; /** A radio station of the multiplex. */ radio?: boolean }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [picture, setPicture] = useState<TvPicture>("waiting");
  const [sound, setSound] = useState(true);
  const [silent, setSilent] = useState(false);
  const [pages, setPages] = useState(NONE);
  const [text, setText] = useState<TeletextOpen | null>(null);
  const over = useRef<HTMLCanvasElement>(null);
  const [subtitled, setSubtitled] = useState(() => localStorage.getItem(SUBTITLES_KEY) === "on");
  const texts = w.status?.texts ?? [];
  const chosen = radio ? null : pickSubtitles(texts, navigator.languages);
  // which of the texts goes over the picture, and its page if it is one of teletext
  const shown = useRef<{ index: number; page: number | null } | null>(null);
  shown.current = chosen !== null && subtitled ? { index: chosen, page: texts[chosen].kind === "page" ? texts[chosen].page : null } : null;
  const subtitles = useRef<Subtitles | null>(null);
  const clockRef = useRef<TvClock | null>(null);
  const audio = useRef<TvAudio | null>(null);
  // a radio station has no key to bring its sound back
  const muted = !sound && !radio;
  const mutedRef = useRef(muted);
  mutedRef.current = muted;
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    setPicture("waiting");
    setSilent(false);
    setPages(NONE);
    setText(null);
    const clock = new TvClock();
    clockRef.current = clock;
    const video = new TvVideo(canvas, clock, setPicture);
    const a = new TvAudio(clock, mutedRef.current, () => setSilent(true));
    audio.current = a;
    const off = store.onTv((c) => {
      // what was on its way from the programme before has a clock of its own
      if (c.service !== w.service) return;
      if (c.type === "tvVideo") video.push(c);
      else if (c.type === "tvAudio") a.push(c);
      else if (c.type === "tvCoded") a.pushCoded(c);
      else if (c.type === "tvPages") {
        const came = pagesOf(c.cells, c.meta);
        setPages((p) => new Map([...p, ...came.map((n) => [n.number, n] as const)]));
        for (const p of came) if (p.number === shown.current?.page) subtitles.current?.page(p);
      } else if (shown.current?.page === null) subtitles.current?.pictures(c, shown.current.index);
    });
    return () => {
      off();
      video.close();
      a.close();
      audio.current = null;
    };
  }, [w.radio, w.system, w.freqHz, w.service]);
  useEffect(() => audio.current?.setMuted(muted), [muted]);
  const showing = chosen !== null && subtitled;
  useEffect(() => {
    if (!showing || !over.current || !ref.current || !clockRef.current) return;
    const s = new Subtitles(over.current, ref.current, clockRef.current);
    subtitles.current = s;
    return () => {
      s.close();
      subtitles.current = null;
    };
  }, [showing, chosen, w.radio, w.system, w.freqHz, w.service]);
  const st = w.status;
  const heard = !!st?.audio && !silent;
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
  const waiting = radio && !heard && (silent && st?.audio ? tr("The browser can't decode this audio: {error}", { error: st.audio }) : st?.scrambled ? tr("This programme is scrambled.") : tr("Tuning in…"));
  const facts = [
    waiting,
    st?.mer_db != null && `MER ${num(st.mer_db, 0)} dB`,
    lost >= 0.01 && tr("{pct}% of frames lost", { pct: Math.round(lost * 100) }),
    behind && tr("The computer doesn't keep up."),
    // the radio demodulates by itself and gives no samples (radio/rtl2832-dvbt.ts)
    w.live && w.system === "dvbt" && !RADIOS[kindOfId(w.radio) ?? DEFAULT_RADIO].features.has("tv") && tr("The spectrum waits until you finish."),
    // a sound that neither the radio nor the browser decodes, or none
    !radio && st && st.streams.length > 0 && !st.scrambled && !heard && tr("Picture only, without sound."),
  ].filter(Boolean);
  const subtitle = (on: boolean) => {
    setSubtitled(on);
    localStorage.setItem(SUBTITLES_KEY, on ? "on" : "off");
  };
  const teletext = texts.find((t) => t.kind === "teletext");
  return (
    <figure className="tv">
      <div className="tv-screen" hidden={radio && !text} data-text={!!text || undefined}>
        <canvas ref={ref} aria-label={name ? tr("Picture of {name}", { name }) : tr("Picture")} />
        {showing && <canvas ref={over} className="tv-over" aria-hidden="true" />}
        {note && <p className="tv-note">{note}</p>}
        {text && <TeletextScreen pages={pages} open={text} onOpen={setText} />}
      </div>
      <figcaption className="tv-foot">
        {heard && !radio && (
          <Key light on={sound} icon="lamp" aria-pressed={sound} onClick={() => setSound(!sound)}>
            {tr("Sound")}
          </Key>
        )}
        {chosen !== null && (
          <Key light on={subtitled} icon="lamp" aria-pressed={subtitled} onClick={() => subtitle(!subtitled)}>
            {tr("Subtitles")}
          </Key>
        )}
        {teletext && (
          <Key light on={!!text} icon="lamp" aria-pressed={!!text} onClick={() => setText(text ? null : { number: teletext.page, reveal: false })}>
            {tr("Teletext")}
          </Key>
        )}
        {text && <TeletextKeys pages={pages} open={text} onOpen={setText} />}
        {facts.length > 0 && <span className="t-small muted">{facts.join(", ")}</span>}
      </figcaption>
    </figure>
  );
}
