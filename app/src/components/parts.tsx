// What the pages and the card are built of besides the controls: rows that open a signal, and a tool that holds
// a radio for longer (tracking aircraft, monitoring a channel).
import type { ReactNode } from "react";

import { drmPlayable } from "../drm.ts";
import { num, tr } from "../i18n.ts";
import type { Ink, SignatureKind } from "../inks.ts";
import { drmSettings, settingsFor } from "../listen.ts";
import type { ListenMode } from "../radio/protocol.ts";
import { href, linkTo, select } from "../router.ts";
import { SCREENS, type ScreenId } from "../screens.ts";
import { shownFreq, type Entry } from "../signals.ts";
import { store, useStore } from "../store.ts";
import { Signature } from "./Signature.tsx";
import { JobKey, Key, Meter, Why } from "./ui.tsx";

export type Row = {
  key: string;
  name: ReactNode;
  /** One line of facts under the name. */
  sub?: ReactNode;
  kind?: SignatureKind;
  ink?: Ink;
  /** On the right: the frequency, a time, a count. */
  side?: ReactNode;
  /** Strength over the noise, dB. */
  db?: number;
  /** A key left of the row: listen. */
  lead?: ReactNode;
  /** The signal whose card it opens. */
  entry?: Entry;
  /** What the row shows under itself instead, and whether it does now. */
  below?: { open: boolean; toggle: () => void; content: ReactNode };
  /** Known by something weaker than recognition: the name in a lighter hand. */
  dim?: boolean;
  /** Being recognised right now. */
  now?: boolean;
};

export const openCard = (e: Entry) => select({ radio: e.radio, freq: e.s.freq });

/** One line per thing: its signature, name and facts, the frequency on the right, how strong it is. */
export function Rows({ items, selected }: { items: Row[]; selected?: Entry }) {
  const levels = items.some((i) => i.db !== undefined);
  return (
    <ul className="rows">
      {items.map((i) => {
        const body = (
          <>
            <span className="state" data-now={i.now || undefined}>
              {i.kind && <Signature kind={i.kind} ink={i.ink} size={24} />}
            </span>
            <span className="what">
              <span className="t-name">{i.name}</span>
              <small>{i.sub}</small>
            </span>
            <span className="hz">{i.side}</span>
            {levels && (i.db !== undefined ? <Meter db={i.db} /> : <span />)}
            {levels && <span className="db">{i.db !== undefined && `+${num(i.db)} dB`}</span>}
          </>
        );
        const cls = `row${levels ? "" : " plain"}`;
        const e = i.entry;
        const row = i.below ? (
          <button type="button" className={cls} data-dim={i.dim || undefined} aria-expanded={i.below.open} onClick={i.below.toggle}>
            {body}
          </button>
        ) : e ? (
          <button type="button" className={cls} data-dim={i.dim || undefined} aria-current={e === selected || undefined} onClick={() => openCard(e)}>
            {body}
          </button>
        ) : (
          <div className={cls} data-dim={i.dim || undefined}>
            {body}
          </div>
        );
        return (
          <li key={i.key} className={i.lead ? "with-lead" : undefined}>
            {i.lead}
            {row}
            {i.below?.open && i.below.content}
          </li>
        );
      })}
    </ul>
  );
}

/** The key next to a row: plays it, or stops it. */
export function PlayKey({ playing, name, disabled, watch, onPlay, onStop }: {
  playing: boolean; name: string; disabled?: boolean; /** A programme to watch rather than listen to. */ watch?: boolean; onPlay: () => void; onStop: () => void;
}) {
  const label = watch ? (playing ? tr("Stop watching") : tr("Watch {name}", { name })) : playing ? tr("Stop listening") : tr("Listen to {name}", { name });
  return (
    <Key
      light
      on={playing}
      icon={playing ? "stop" : "play"}
      className="lead-key"
      disabled={disabled && !playing}
      aria-label={label}
      onClick={playing ? onStop : onPlay}
    />
  );
}

/** Playing a DRM station: whether it plays now, why it can't, and how to start a service (without one, the first). */
export function useDrm(e: Entry) {
  const l = useStore().listening;
  const hz = shownFreq(e);
  const here = l?.settings.mode === "drm" && Math.abs(l.freqHz - hz) < 1e3 ? l : null;
  const drm = e.identity?.drm;
  return {
    here,
    /** What the station says while it plays, or what was read of it before. */
    services: here?.drm?.services.length ? here.drm.services : (drm?.services ?? []),
    whyNot: store.whyNot("listen", hz),
    play: (id = drmPlayable(drm?.services ?? [])[0]?.id) => {
      // another service of the station already playing: no retuning
      if (here) store.tune({ settings: { ...here.settings, drmId: id } });
      else store.listen(hz, drmSettings(drm?.bandwidth_hz ?? 10e3, id), e.emitter?.id);
    },
  };
}

/** A radio put to one job for longer: what it does or did, and the key that starts and ends it. */
export function Tool({ text, running, start, end, blocked, onStart, onEnd, children }: {
  text: ReactNode; running: boolean; start: string; end: string; blocked?: string | null; onStart: () => void; onEnd: () => void; children?: ReactNode;
}) {
  return (
    <div className="stack">
      <p>{text}</p>
      <Why reason={running ? null : blocked}>
        <div className="line">
          {children}
          <JobKey running={running} start={start} end={end} disabled={!!blocked} onStart={onStart} onEnd={onEnd} />
        </div>
      </Why>
    </div>
  );
}

/** Known channels to listen to, a key for each: it starts the listening and ends it. */
export function Channels({ text, channels }: { text: ReactNode; channels: { hz: number; mode: ListenMode; name: string }[] }) {
  const { listening: l } = useStore();
  const blocked = channels.length ? store.whyNot("listen", channels[0].hz) : null;
  return (
    <div className="stack">
      <p>{text}</p>
      <Why reason={blocked}>
        <div className="line">
          {channels.map((c) => {
            const on = l?.freqHz === c.hz && l.settings.mode === c.mode;
            return (
              <Key
                key={c.hz}
                light
                on={on}
                icon={on ? "stop" : "play"}
                disabled={!!blocked}
                onClick={() => (on ? void store.endListening() : store.listen(c.hz, { ...settingsFor(c.mode), squelch: "off" }))}
              >
                {c.name}
              </Key>
            );
          })}
        </div>
      </Why>
    </div>
  );
}

/** What a decoder read, on a card: a title, lines, a list. */
export function Reads({ title, children }: { title: ReactNode; children?: ReactNode }) {
  return (
    <section className="reads">
      <h3 className="t-heading">{title}</h3>
      {children}
    </section>
  );
}

/** The way to another page, by its name. */
export function PageLink({ id }: { id: Exclude<ScreenId, "unknown"> }) {
  return (
    <a className="link" href={href(id)} onClick={linkTo(id)}>
      {tr(SCREENS.find((s) => s.id === id)!.label)}
    </a>
  );
}
