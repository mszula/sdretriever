// VDL2 on the aviation screen: listening on the region's data link channels, the aircraft and ground stations
// heard, and the ACARS messages (registration, flight, label, text).
import { clock, num, tr, trn } from "../i18n.ts";
import { region } from "../region.ts";
import { store, useStore } from "../store.ts";
import { Rows, Tool } from "./parts.tsx";
import { Part } from "./ui.tsx";

/** What common ACARS labels mean (ARINC 618/620). */
const LABELS = new Map<string, () => string>([
  ["H1", () => tr("onboard systems message")],
  ["B9", () => tr("ATIS request")],
  ["B6", () => tr("oceanic clearance request")],
  ["5Z", () => tr("airline message")],
  ["Q0", () => tr("link test")],
  ["_d", () => tr("acknowledgement")],
  ["10", () => tr("flight report")],
  ["15", () => tr("position report")],
  ["16", () => tr("position report")],
  ["80", () => tr("OOOI report (out, off, on, in)")],
  ["SA", () => tr("link status")],
  ["4N", () => tr("position and flight data")],
  ["2Z", () => tr("flight data")],
  ["QQ", () => tr("takeoff report")],
  ["QR", () => tr("landing report")],
]);

const hex = (a: number) => a.toString(16).toUpperCase().padStart(6, "0");

export function Vdl2Section() {
  const snap = useStore();
  const v = snap.vdl2 ?? snap.vdl2Heard;
  const s = v?.summary;
  const aircraft = s?.stations.filter((x) => x.kind === "aircraft") ?? [];
  const ground = s?.stations.filter((x) => x.kind === "ground") ?? [];
  const at = (t: number) => clock((v?.startedAt ?? 0) + t * 1000, true);
  const name = (addr: number) => {
    const a = aircraft.find((x) => x.addr === addr);
    return a ? [a.reg, a.flight].filter(Boolean).join(" ") || hex(addr) : hex(addr);
  };
  const ch = region().vdl2;
  const span = `${num(Math.min(...ch) / 1e6, 3)}–${num(Math.max(...ch) / 1e6, 3)} MHz`;
  const planes = trn(aircraft.length, "{n} aircraft", "{n} aircraft");
  let text: string;
  if (snap.vdl2) {
    text = !snap.vdl2.live
      ? tr("Tuning to {freq}…", { freq: span })
      : tr("{aircraft}, {ground}, listening for {seconds} s.", {
          aircraft: planes,
          ground: trn(ground.length, "{n} ground station", "{n} ground stations"),
          seconds: Math.round(snap.vdl2.seconds),
        });
  } else if (s) {
    text = tr("Last heard {aircraft} and {messages}.", { aircraft: planes, messages: trn(s.messages.length, "{n} ACARS message", "{n} ACARS messages") });
  } else {
    text = tr("ACARS messages from aircraft on {freq}. Range is hundreds of kilometres.", { freq: span });
  }
  const messages = s ? [...s.messages].reverse().slice(0, 12) : [];
  return (
    <Part title={tr("Aircraft messages (VDL2)")}>
      <Tool
        text={text}
        running={!!snap.vdl2}
        start={tr("Monitor VDL2")}
        end={tr("End monitoring")}
        blocked={store.whyNot("vdl2", region().vdl2[0])}
        onStart={() => store.listenVdl2()}
        onEnd={() => store.endVdl2()}
      />
      {aircraft.length > 0 && (
        <Rows
          items={aircraft.map((a) => ({
            key: String(a.addr),
            kind: "vdl2",
            ink: "air",
            name: a.reg ?? tr("no registration"),
            sub: [a.flight && tr("flight {flight}", { flight: a.flight }), `ICAO ${hex(a.addr)}`].filter(Boolean).join(", "),
            side: trn(a.frames, "{n} frame", "{n} frames"),
          }))}
        />
      )}
      {messages.length > 0 && (
        <div className="table-wrap">
          <table className="table log">
            <caption>{tr("ACARS messages")}</caption>
            <tbody>
              {messages.map((m, i) => (
                <tr key={`${m.t}-${i}`}>
                  <td>{at(m.t)}</td>
                  <th scope="row">{name(m.from)}</th>
                  <td title={tr("label {label}", { label: m.acars.label })}>{LABELS.get(m.acars.label)?.() ?? m.acars.label}</td>
                  <td className="text">{m.acars.text || tr("no text")}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Part>
  );
}
