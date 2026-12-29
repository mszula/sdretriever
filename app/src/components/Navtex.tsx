// NAVTEX on the Radio comms screen: what coast stations broadcast to ships, as they spell it.
import { ago, clock, num, tr, trn } from "../i18n.ts";
import { isRescue, navtexSubject, nextTurn, type NavtexMessage } from "../navtex.ts";
import { store, useStore } from "../store.ts";
import { Tool } from "./parts.tsx";
import { More, Part, Tag } from "./ui.tsx";

/** As many are shown at once, the rest on request. */
const LISTED = 6;
/** After this long without a message it is worth saying what these waves need, seconds. */
const LONG_S = 300;

/** A repeat of a message has the name of its first copy, which may be the one that is shown. */
const keyOf = (hz: number, id: string | null, at: number) => `${hz}|${id ?? at}`;

const khz = (hz: number) => `${num(hz / 1e3, hz % 1e3 ? 1 : 0)} kHz`;

function about(m: NavtexMessage): string {
  const next = nextTurn(m, Date.now());
  return [
    khz(m.hz),
    next !== null && tr("station {letter} again at {time}", { letter: m.id![0], time: clock(next) }),
    m.lost > 0 && tr("{lost} of {n} characters lost", { lost: num(m.lost), n: num(m.chars) }),
  ].filter(Boolean).join(", ");
}

function Messages({ messages, coming }: { messages: NavtexMessage[]; coming: Set<string> }) {
  return (
    <ul className="rows">
      {messages.map((m) => {
        const subject = navtexSubject(m.id);
        return (
          <li key={`${m.hz}|${m.id}|${m.at}`} className="entry">
            <div className="inline">
              <span className="t-name">{m.id ?? tr("Part of a message")}</span>
              {subject && (isRescue(m.id) ? <Tag>{subject}</Tag> : <span className="muted">{subject}</span>)}
            </div>
            <span className="t-small muted">{coming.has(keyOf(m.hz, m.id, m.at)) ? tr("coming in now") : clock(m.last)}</span>
            <p className="telex">{m.text}</p>
            <p className="t-small muted">{about(m)}</p>
          </li>
        );
      })}
    </ul>
  );
}

export function NavtexSection() {
  const { navtex: s } = useStore();
  const heard = store.navtexHeard();
  // many radios begin above these waves: nothing to offer then
  if (!s && !heard.length && !store.canDo("navtex", store.navtexHz)) return null;
  const coming = new Set(s?.summary.messages.filter((m) => m.open).map((m) => keyOf(m.hz, m.id, Math.round(s.startedAt + m.at_s * 1000))));
  const now = (m: NavtexMessage) => coming.has(keyOf(m.hz, m.id, m.at));
  // what is coming in stays in its place, or two stations would take turns at the top with every character
  const messages = [...heard.filter(now).sort((a, b) => a.hz - b.hz), ...heard.filter((m) => !now(m))];
  let text: string;
  if (s && !s.live) text = tr("Tuning…");
  else if (s) {
    const on = s.summary.on_air.map((x) => khz(x.hz));
    text = on.length ? tr("On the air now: {freq}.", { freq: on.join(", ") }) : s.stops.length > 1 ? tr("Listening around {freq}.", { freq: khz(s.freqHz) }) : tr("Nobody is sending now. Stations take turns of ten minutes.");
    if (!messages.length && s.stops.length === 1 && s.seconds > LONG_S) text += " " + tr("Medium waves need a loop or a long wire for an antenna, and stations are heard from hundreds of kilometres.");
  } else if (messages.length) text = trn(messages.length, "{n} message, last heard {ago}.", "{n} messages, last heard {ago}.", { ago: ago(messages[0].last) });
  else text = tr("Warnings, weather forecasts and rescue calls that coast stations send to ships as text.");
  const more = messages.slice(LISTED);
  return (
    <Part title={tr("Broadcasts to ships (NAVTEX)")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Monitor NAVTEX")}
        end={tr("End monitoring")}
        blocked={store.whyNot("navtex", store.navtexHz)}
        onStart={() => store.listenNavtex()}
        onEnd={() => store.endNavtex()}
      />
      {messages.length > 0 && <Messages messages={messages.slice(0, LISTED)} coming={coming} />}
      {more.length > 0 && (
        <More title={trn(more.length, "{n} earlier message", "{n} earlier messages")}>
          <Messages messages={more} coming={coming} />
        </More>
      )}
    </Part>
  );
}
