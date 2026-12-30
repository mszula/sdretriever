// SafetyNET on the Radio comms screen: what satellites broadcast to ships on the open sea, as it is spelt.
import { ago, clock, num, tr, trn } from "../i18n.ts";
import { areaName, isUrgent, oceanOf, safetyKind, type SafetyMessage } from "../safetynet.ts";
import { store, useStore } from "../store.ts";
import { Tool } from "./parts.tsx";
import { More, Part, Tag } from "./ui.tsx";

/** As many are shown at once, the rest on request. */
const LISTED = 6;
/** After this long without a satellite it is worth saying what it takes, seconds. */
const LONG_S = 60;

function Messages({ messages }: { messages: SafetyMessage[] }) {
  return (
    <ul className="rows">
      {messages.map((m) => {
        const kind = safetyKind(m);
        const about = [oceanOf(m.region), !m.whole && tr("part of the message")].filter(Boolean).join(", ");
        return (
          <li key={`${m.region}|${m.id}|${m.at}`} className="entry">
            <div className="inline">
              <span className="t-name">{areaName(m)}</span>
              {kind && (isUrgent(m) ? <Tag>{kind}</Tag> : <span className="muted">{kind}</span>)}
            </div>
            <span className="t-small muted">{clock(m.last)}</span>
            <p className="telex">{m.text}</p>
            {about && <p className="t-small muted">{about}</p>}
          </li>
        );
      })}
    </ul>
  );
}

export function SafetyNetSection() {
  const { safetynet: s } = useStore();
  const messages = store.safetynetHeard();
  if (!s && !messages.length && !store.canDo("safetynet", store.safetynetHz)) return null;
  let text: string;
  const on = s?.summary.on_air[0];
  if (s && !s.live) text = tr("Tuning…");
  // how well it comes in, for whoever is turning the antenna
  else if (on) text = tr("Receiving the satellite ({ocean}), {db} dB above the noise.", { ocean: oceanOf(on.region) ?? "–", db: num(on.db, 1) });
  else if (s) {
    text = tr("Looking for a satellite.");
    if (s.totalS > LONG_S) text += " " + tr("They stand over the equator. It takes an amplified antenna for 1.5 GHz that points at one, with nothing in between.");
  } else if (messages.length) text = trn(messages.length, "{n} message, last heard {ago}.", "{n} messages, last heard {ago}.", { ago: ago(messages[0].last) });
  else text = tr("Warnings, forecasts and distress alerts that satellites send to ships on the open sea as text.");
  const more = messages.slice(LISTED);
  return (
    <Part title={tr("Satellite broadcasts to ships (SafetyNET)")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Monitor SafetyNET")}
        end={tr("End monitoring")}
        blocked={store.whyNot("safetynet", store.safetynetHz)}
        onStart={() => store.listenSafetynet()}
        onEnd={() => store.endSafetynet()}
      />
      {messages.length > 0 && <Messages messages={messages.slice(0, LISTED)} />}
      {more.length > 0 && (
        <More title={trn(more.length, "{n} earlier message", "{n} earlier messages")}>
          <Messages messages={more} />
        </More>
      )}
    </Part>
  );
}
