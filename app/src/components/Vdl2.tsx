// VDL2 on the aviation screen: listening on Europe's four data link channels, the aircraft and ground stations
// heard, and the ACARS messages (registration, flight, label, text).
import { RadioReceiver, Square } from "lucide-react";

import { clock, num, tr, trn } from "../i18n.ts";
import { region } from "../region.ts";
import { store, useStore } from "../store.ts";
import { ToolPanel } from "./ToolPanel.tsx";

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
  return (
    <section className="vdl2">
      <ToolPanel
        icon={RadioReceiver}
        title={tr("Aircraft messages (VDL2)")}
        about={text}
        active={!!snap.vdl2}
        blocked={store.whyNot("vdl2", region().vdl2[0])}
        actions={
          <button className={`btn${snap.vdl2 ? "" : " primary"}`} disabled={!snap.vdl2 && !store.canDo("vdl2", region().vdl2[0])} onClick={() => (snap.vdl2 ? store.endVdl2() : store.listenVdl2())}>
            {snap.vdl2 ? <Square className="icon" size={15} aria-hidden="true" /> : <RadioReceiver className="icon" size={16} aria-hidden="true" />}{" "}
            {snap.vdl2 ? tr("End monitoring") : tr("Monitor VDL2")}
          </button>
        }
      />
      {(aircraft.length > 0 || (s && s.messages.length > 0)) && (
      <div className="summary">
      {aircraft.length > 0 && (
        <ul className="plain">
          {aircraft.map((a) => (
            <li key={a.addr}>
              {a.reg ?? tr("no registration")}{" "}
              <span className="sub">{[a.flight && tr("flight {flight}", { flight: a.flight }), `ICAO ${hex(a.addr)}`, trn(a.frames, "{n} frame", "{n} frames")].filter(Boolean).join(", ")}</span>
            </li>
          ))}
        </ul>
      )}
      {s && s.messages.length > 0 && (
        <table className="aircraft aprs-log">
          <caption>{tr("ACARS messages")}</caption>
          <tbody>
            {[...s.messages].reverse().slice(0, 12).map((m, i) => (
              <tr key={`${m.t}-${i}`}>
                <td>{at(m.t)}</td>
                <th scope="row">{name(m.from)}</th>
                <td title={tr("label {label}", { label: m.acars.label })}>{LABELS.get(m.acars.label)?.() ?? m.acars.label}</td>
                <td>{m.acars.text || tr("no text")}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      </div>
      )}
    </section>
  );
}
