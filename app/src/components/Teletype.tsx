// Radioteletype on the Radio comms screen: where a weather service sends it, and the texts read while listening.
import { clock, num, tr, trn } from "../i18n.ts";
import { store, useStore } from "../store.ts";
import { TELETYPE_DIAL_HZ, TELETYPE_HZ, type TeletypeText } from "../teletype.ts";
import { khz } from "./HeardPictures.tsx";
import { Channels } from "./parts.tsx";
import { More, Part } from "./ui.tsx";

/** As many are shown at once, the rest on request. */
const LISTED = 3;

function Texts({ texts }: { texts: TeletypeText[] }) {
  return (
    <ul className="rows">
      {texts.map((t) => (
        <li key={`${t.hz}|${t.at}`} className="entry">
          <span className="t-name">{khz(t.hz)}</span>
          <span className="t-small muted">{clock(t.at)}</span>
          <p className="telex">{t.text}</p>
          <p className="t-small muted">
            {[`${num(t.baud, t.baud % 1 ? 2 : 0)} Bd`, `${num(t.shift, 0)} Hz`, t.lost > 0 && trn(t.lost, "{n} character lost", "{n} characters lost")].filter(Boolean).join(", ")}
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
  if (!texts.length && !channels.length) return null;
  const more = texts.slice(LISTED);
  return (
    <Part title={tr("Teletype (RTTY)")}>
      <Channels
        text={tr("The German weather service sends forecasts for ships this way, and radio amateurs talk. What you listen to in USB, LSB or CW is written down here.")}
        channels={channels.map((hz) => ({ hz: hz + TELETYPE_DIAL_HZ, mode: "usb", name: khz(hz) }))}
      />
      {texts.length > 0 && <Texts texts={texts.slice(0, LISTED)} />}
      {more.length > 0 && (
        <More title={trn(more.length, "{n} earlier text", "{n} earlier texts")}>
          <Texts texts={more} />
        </More>
      )}
    </Part>
  );
}
