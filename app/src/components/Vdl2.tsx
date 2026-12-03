// VDL2 on the aviation screen: listening on Europe's four data link channels, the aircraft and ground stations
// heard, and the ACARS messages (registration, flight, label, text).
import { RadioReceiver, Square } from "lucide-react";

import { store, useStore } from "../store.ts";
import { count } from "../words.ts";

/** What common ACARS labels mean (ARINC 618/620), in Polish. */
const LABELS: Record<string, string> = {
  H1: "wiadomość systemów pokładowych",
  B9: "prośba o ATIS",
  B6: "prośba o zgodę oceaniczną",
  "5Z": "wiadomość do linii lotniczej",
  Q0: "test łącza",
  "_d": "potwierdzenie",
  "10": "raport z lotu",
  "15": "raport pozycji",
  "16": "raport pozycji",
  "80": "raport OOOI (odlot, start, lądowanie, przylot)",
  SA: "status łącza",
  "4N": "pozycja i dane lotu",
  "2Z": "dane lotu",
  QQ: "raport startu",
  QR: "raport lądowania",
};

const hex = (a: number) => a.toString(16).toUpperCase().padStart(6, "0");

export function Vdl2Section() {
  const snap = useStore();
  const v = snap.vdl2 ?? snap.vdl2Heard;
  const s = v?.summary;
  const aircraft = s?.stations.filter((x) => x.kind === "aircraft") ?? [];
  const ground = s?.stations.filter((x) => x.kind === "ground") ?? [];
  const clock = (t: number) => new Date((v?.startedAt ?? 0) + t * 1000).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  const name = (addr: number) => {
    const a = aircraft.find((x) => x.addr === addr);
    return a ? [a.reg, a.flight].filter(Boolean).join(" ") || hex(addr) : hex(addr);
  };
  let text: string;
  if (snap.vdl2) {
    text = !snap.vdl2.live
      ? "Stroję radio na 136,725–136,975 MHz…"
      : `Nasłuch VDL2 od ${Math.round(snap.vdl2.seconds)} s: ${count(s?.bursts ?? 0, "burst", "bursty", "burstów")}, ${count(aircraft.length, "samolot", "samoloty", "samolotów")}, ${count(ground.length, "stacja naziemna", "stacje naziemne", "stacji naziemnych")}.`;
  } else if (s) {
    text = `Ostatni nasłuch VDL2: ${count(aircraft.length, "samolot", "samoloty", "samolotów")}, ${count(s.messages.length, "wiadomość", "wiadomości", "wiadomości")} ACARS.`;
  } else {
    text = "Samoloty i stacje naziemne wymieniają dane na 136,725–136,975 MHz (VDL2): wiadomości ACARS z numerem rejestracyjnym, lotem i treścią. Słychać samoloty w promieniu setek kilometrów.";
  }
  return (
    <section className="vdl2">
      <p>
        {text}{" "}
        <button className="btn" disabled={snap.radios.hackrf.status === "absent"} onClick={() => (snap.vdl2 ? store.endVdl2() : store.listenVdl2())}>
          {snap.vdl2 ? <Square className="icon" size={15} aria-hidden="true" /> : <RadioReceiver className="icon" size={16} aria-hidden="true" />}{" "}
          {snap.vdl2 ? "Zakończ nasłuch VDL2" : "Nasłuchuj VDL2"}
        </button>
      </p>
      {aircraft.length > 0 && (
        <ul className="plain">
          {aircraft.map((a) => (
            <li key={a.addr}>
              {a.reg ?? "bez rejestracji"} <span className="sub">{[a.flight && `lot ${a.flight}`, `ICAO ${hex(a.addr)}`, count(a.frames, "ramka", "ramki", "ramek")].filter(Boolean).join(", ")}</span>
            </li>
          ))}
        </ul>
      )}
      {s && s.messages.length > 0 && (
        <table className="aircraft aprs-log">
          <caption>Wiadomości ACARS</caption>
          <tbody>
            {[...s.messages].reverse().slice(0, 12).map((m, i) => (
              <tr key={`${m.t}-${i}`}>
                <td>{clock(m.t)}</td>
                <th scope="row">{name(m.from)}</th>
                <td title={LABELS[m.acars.label] ?? undefined}>
                  {m.acars.label}
                  {LABELS[m.acars.label] ? ` (${LABELS[m.acars.label]})` : ""}
                </td>
                <td>{m.acars.text || "bez treści"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
