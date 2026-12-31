// ACARS on VHF: the monitor on the aviation screen, and the messages heard in the visit, also from the captures of
// recognition.
import { ACARS_HZ, acarsLabel, acarsReg, acarsText, type AcarsHeard } from "../acars.ts";
import { clock, num, tr, trn } from "../i18n.ts";
import { listenerAt, store, useStore } from "../store.ts";
import { Reads, Rows, Tool } from "./parts.tsx";
import { PlaneMap } from "./PlaneMap.tsx";
import { JobKey, Part } from "./ui.tsx";

/** The latest messages first: when, who, what kind, and the text. */
export function Messages({ heard, max, channelHz }: { heard: Pick<AcarsHeard, "messages">; max: number; channelHz?: number }) {
  const messages = heard.messages.filter((m) => channelHz === undefined || Math.abs(m.channelHz - channelHz) < 12.5e3);
  if (!messages.length) return null;
  return (
    <div className="table-wrap">
      <table className="table log">
        <caption>{tr("ACARS messages")}</caption>
        <tbody>
          {[...messages]
            .reverse()
            .slice(0, max)
            .map((m, i) => (
              <tr key={`${m.at}-${i}`}>
                <td>{clock(m.at, true)}</td>
                <th scope="row">{[acarsReg(m.acars), m.acars.flight].filter(Boolean).join(" ") || tr("to every aircraft")}</th>
                <td title={tr("label {label}", { label: m.acars.label })}>{acarsLabel(m.acars)}</td>
                <td className="text">{acarsText(m.acars)}</td>
              </tr>
            ))}
        </tbody>
      </table>
    </div>
  );
}

export function AcarsSection() {
  const snap = useStore();
  const session = snap.acars;
  const heard = store.inventory.visit?.acars;
  const planes = heard?.aircraft ?? [];
  const placed = planes.flatMap((a) => (a.place ? [{ ...a.place, name: a.flight ?? a.reg }] : []));
  let text: string;
  if (session) {
    text = session.live
      ? tr("{messages} in {s} s.", { messages: trn(session.count, "{n} ACARS message", "{n} ACARS messages"), s: Math.round(session.seconds) })
      : tr("Tuning…");
  } else if (heard) {
    text = tr("Last heard {aircraft} and {messages}.", {
      aircraft: trn(planes.length, "{n} aircraft", "{n} aircraft"),
      messages: trn(heard.count, "{n} ACARS message", "{n} ACARS messages"),
    });
  } else {
    text = tr("Short messages between aircraft and airlines, on the older channels around {freq}. Range is hundreds of kilometres.", { freq: `${num(ACARS_HZ / 1e6, 1)} MHz` });
  }
  return (
    <Part title={tr("Aircraft messages (ACARS)")}>
      <Tool
        text={text}
        running={!!session}
        start={tr("Monitor ACARS")}
        end={tr("End monitoring")}
        blocked={store.whyNot("acars", ACARS_HZ)}
        onStart={() => store.listenAcars()}
        onEnd={() => store.endAcars()}
      />
      {placed.length > 0 && <PlaneMap planes={placed} home={listenerAt(snap)} />}
      {planes.length > 0 && (
        <Rows
          items={planes.slice(0, 20).map((a) => ({
            key: a.reg,
            kind: "vdl2",
            ink: "air",
            name: a.reg,
            sub: [a.flight && tr("flight {flight}", { flight: a.flight }), trn(a.messages, "{n} message", "{n} messages")].filter(Boolean).join(", "),
            side: clock(a.last),
          }))}
        />
      )}
      {heard && <Messages heard={heard} max={12} />}
    </Part>
  );
}

/** On the card of an ACARS channel: what was heard on it. */
export function AcarsBlock({ freq }: { freq: number }) {
  const { acars: session } = useStore();
  const heard = store.inventory.visit?.acars;
  const canMonitor = store.canDo("acars", ACARS_HZ);
  return (
    <Reads title={tr("Aircraft messages (ACARS)")}>
      {heard && <Messages heard={heard} max={8} channelHz={freq} />}
      <p className="t-small muted">{tr("Only messages that came through without errors are shown.")}</p>
      {(session || canMonitor) && (
        <JobKey running={!!session} start={tr("Monitor ACARS")} end={tr("End monitoring")} onStart={() => store.listenAcars()} onEnd={() => store.endAcars()} />
      )}
    </Reads>
  );
}
