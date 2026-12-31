// Voices of the airband on the aviation page: every channel at once, the channels somebody spoke on, and the ones
// recognition found.
import { AIRBAND, type AirChannel } from "../airband.ts";
import { ago, tr, trn } from "../i18n.ts";
import { settingsFor } from "../listen.ts";
import { freqText } from "../names.ts";
import { shownFreq, type Entry } from "../signals.ts";
import { store, useStore } from "../store.ts";
import { PlayKey, Rows, Tool, type Row } from "./parts.tsx";
import { Part } from "./ui.tsx";

/** A signal from the sweep this near a channel is that channel. */
const SAME_HZ = 5e3;

const facts = (c: AirChannel) =>
  [
    c.steady ? tr("on the air all the time") : c.count > 0 && trn(c.count, "{n} transmission", "{n} transmissions"),
    c.skip && tr("skipped"),
    ago(c.last),
  ].filter(Boolean).join(", ");

/** `voice`: signals with speech in AM; `row`: one of them as a row with a key to play it. */
export function AirbandSection({ voice, row, selected }: { voice: Entry[]; row: (e: Entry) => Row; selected?: Entry }) {
  const { listening: l } = useStore();
  const on = l?.settings.mode === "air" ? l : null;
  const heard = store.airHeard();
  const known = (c: AirChannel) => voice.find((e) => Math.abs(shownFreq(e) - c.hz) < SAME_HZ);
  const playing = (hz: number) => !!l && (on ? on.air === hz && on.open : l.settings.mode !== "dab" && l.settings.mode !== "drm" && Math.abs(l.freqHz - hz) < SAME_HZ);
  const channels = heard.map((c): Row => {
    const e = known(c);
    const name = e?.emitter?.label || freqText(c.hz);
    return {
      key: `air-${c.hz}`,
      kind: "am",
      ink: "air",
      name,
      sub: facts(c),
      side: e?.emitter?.label ? freqText(c.hz) : undefined,
      now: !!on && playing(c.hz),
      dim: c.skip,
      entry: e,
      lead: (
        <PlayKey
          playing={!on && playing(c.hz)}
          name={name}
          disabled={!store.canListen(c.hz)}
          onPlay={() => store.listen(c.hz, settingsFor("am"), e?.emitter?.id)}
          onStop={() => void store.endListening()}
        />
      ),
    };
  });
  const rest = voice.filter((e) => !heard.some((c) => known(c) === e));
  const text = !on
    ? tr("Every channel from 118 to 137 MHz at once: you hear whoever speaks.")
    : !on.live
      ? tr("Tuning…")
      : on.air
        ? tr("Playing {freq}.", { freq: freqText(on.air) })
        : tr("Waiting for somebody to speak.");
  return (
    <Part title={tr("Voice channels")} note={heard.length ? trn(heard.length, "{n} channel", "{n} channels") : undefined}>
      <Tool
        text={text}
        running={!!on}
        start={tr("Listen to the whole airband")}
        end={tr("Stop listening")}
        blocked={store.whyNot("airband", AIRBAND.hz, AIRBAND.widthHz)}
        onStart={() => store.listenAirband()}
        onEnd={() => void store.endListening()}
      />
      {channels.length + rest.length > 0 && <Rows selected={selected} items={[...channels, ...rest.map(row)]} />}
    </Part>
  );
}
