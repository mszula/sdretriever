// Texts on the Radio comms screen: where a weather service sends teletype, amateurs Morse and PSK31 and their stations call
// each other, where a programme of texts is broadcast, and what was read while listening.
import { clock, num, tr, trn } from "../i18n.ts";
import { store, useStore } from "../store.ts";
import { ALE_DIAL_HZ, BEACONS_HZ, PSK_DIAL_HZ, RADIOGRAM_HZ, TELETYPE_DIAL_HZ, TELETYPE_HZ, type TeletypeText, kindOf, wordsAMinute } from "../teletype.ts";
import { khz } from "./HeardPictures.tsx";
import { Channels } from "./parts.tsx";
import { More, Part } from "./ui.tsx";

/** As many are shown at once, the rest on request. */
const LISTED = 3;

const speed = (t: TeletypeText) => {
  if (t.kind === "psk" || t.kind === "ale" || t.kind === "mfsk") return [];
  return t.kind === "morse" ? [tr("{n} words a minute", { n: num(wordsAMinute(t.baud), 0) })] : [`${num(t.baud, t.baud % 1 ? 2 : 0)} Bd`, `${num(t.shift, 0)} Hz`];
};

function Texts({ texts }: { texts: TeletypeText[] }) {
  return (
    <ul className="rows">
      {texts.map((t) => (
        <li key={`${t.hz}|${t.at}`} className="entry">
          <span className="t-name">{khz(t.hz)}</span>
          <span className="t-small muted">{clock(t.at)}</span>
          <p className="telex">{t.text}</p>
          <p className="t-small muted">
            {[kindOf(t), ...speed(t), t.lost > 0 && trn(t.lost, "{n} character lost", "{n} characters lost")].filter(Boolean).join(", ")}
          </p>
        </li>
      ))}
    </ul>
  );
}

export function TeletypeSection() {
  useStore();
  const texts = store.inventory.visit?.teletype ?? [];
  const channels = TELETYPE_HZ.filter((hz) => store.canListen(hz));
  const beacons = BEACONS_HZ.filter((hz) => store.canListen(hz));
  const typed = PSK_DIAL_HZ.filter((hz) => store.canListen(hz));
  const calls = ALE_DIAL_HZ.filter((hz) => store.canListen(hz));
  const radiograms = RADIOGRAM_HZ.filter((hz) => store.canListen(hz));
  if (![texts, channels, beacons, typed, calls, radiograms].some((list) => list.length)) return null;
  const more = texts.slice(LISTED);
  return (
    <Part title={tr("Teletype, Morse, PSK31, MFSK and ALE")}>
      <p>{tr("What you listen to in USB, LSB, CW or AM is written down here.")}</p>
      {channels.length > 0 && (
        <Channels text={tr("The German weather service sends forecasts for ships as teletype (RTTY):")} channels={channels.map((hz) => ({ hz: hz + TELETYPE_DIAL_HZ, mode: "usb", name: khz(hz) }))} />
      )}
      {beacons.length > 0 && (
        <Channels text={tr("Radio amateurs’ beacons around the world take turns in Morse, ten seconds each:")} channels={beacons.map((hz) => ({ hz, mode: "cw", name: khz(hz) }))} />
      )}
      {typed.length > 0 && (
        <Channels text={tr("Radio amateurs type to each other in PSK31, many next to each other:")} channels={typed.map((hz) => ({ hz, mode: "usb", name: khz(hz) }))} />
      )}
      {calls.length > 0 && (
        <Channels text={tr("Radio amateurs’ stations call each other by themselves (ALE):")} channels={calls.map((hz) => ({ hz, mode: "usb", name: khz(hz) }))} />
      )}
      {radiograms.length > 0 && (
        <Channels text={tr("Shortwave Radiogram is broadcast a few times a week, texts and pictures as sound:")} channels={radiograms.map((hz) => ({ hz, mode: "am", name: khz(hz) }))} />
      )}
      {texts.length > 0 && <Texts texts={texts.slice(0, LISTED)} />}
      {more.length > 0 && (
        <More title={trn(more.length, "{n} earlier text", "{n} earlier texts")}>
          <Texts texts={more} />
        </More>
      )}
    </Part>
  );
}
