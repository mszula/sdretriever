// Whether the navigation satellites are the real ones, beside them on the Aviation screen and in their card.
import { GALILEO_HZ, howLong, type GalileoSaved } from "../galileo.ts";
import { ago, num, tr, trn } from "../i18n.ts";
import type { GalileoReport } from "../radio/protocol.ts";
import { store, useStore } from "../store.ts";
import { Rows, Tool } from "./parts.tsx";
import { More, Part } from "./ui.tsx";

/** What a check found. Not to be said louder than it is: a fake only where the signatures are wrong again and again. */
function found(r: GalileoSaved | GalileoReport): string {
  switch (r.verdict) {
    case "authentic": {
      const n = r.satellites.filter((s) => s.confirmed).length;
      return trn(n, "Real: {n} satellite of Galileo sends data with the right signature.", "Real: {n} satellites of Galileo send data with the right signature.");
    }
    case "forged":
      return tr("Not real: signals that pass for Galileo's carry wrong signatures again and again. Don't trust the position a phone shows here.");
    case "late":
      return r.ahead_s! > 0
        ? tr("The signatures are right, but by the satellites this computer's clock is {time} slow.", { time: howLong(r.ahead_s!) })
        : tr("The signatures are right, but {time} old. Either this computer's clock is fast, or somebody plays a recording.", { time: howLong(r.ahead_s!) });
    case "unsigned":
      return tr("Not known: Galileo signs with a newer key than this version has.");
    case "off":
      return tr("Not known: Galileo says that its signatures are not to be used now.");
    case "silent":
      return tr("Not known: Galileo sends no signatures now.");
    case "unread":
      return tr("Not known: Galileo signs in a way that this version can't check.");
    default:
      if (r.reception === "nothing") return tr("Not known: no satellite of Galileo is heard. The antenna has to see the sky.");
      if (r.reception === "weak") return tr("Not known: Galileo's satellites are too weak to be read. The antenna has to see the sky.");
      return tr("Not known: too little was read.");
  }
}

function progress(r: GalileoReport): string {
  if (r.verdict !== "unknown" || r.reception === "nothing" || r.reception === "weak") return found(r);
  if (r.reception === "searching") return tr("Looking for Galileo's satellites…");
  const n = r.satellites.filter((s) => s.pages > 0).length;
  const reading = trn(n, "Reading {n} satellite.", "Reading {n} satellites.");
  if (r.signed) return `${reading} ${tr("The key is right, now their data.")}`;
  return r.blocks_all ? `${reading} ${tr("{n} of {all} parts of the key came.", { n: r.blocks, all: r.blocks_all })}` : reading;
}

/** The check: what it found, and the key that starts and ends it. */
export function GalileoCheck() {
  const { galileo: s } = useStore();
  const kept = store.galileoHeard();
  const now = s ? s.report : (kept[0] ?? null);
  let text: string;
  if (s) text = s.live && s.report ? progress(s.report) : tr("Tuning…");
  else if (now) text = found(now as GalileoSaved);
  else text = tr("Galileo signs what its satellites send, so a fake can be told from them. It takes two to three minutes.");
  const earlier = s ? kept : kept.slice(1);
  return (
    <>
      <Tool
        text={text}
        running={!!s}
        start={tr("Check the signatures")}
        end={tr("Stop checking")}
        blocked={store.whyNot("galileo", GALILEO_HZ)}
        onStart={() => store.checkGalileo()}
        onEnd={() => store.endGalileo()}
      />
      <p className="t-small muted">{tr("This is about Galileo only. GPS, GLONASS and BeiDou sign nothing, so a fake of theirs stays unseen.")}</p>
      {now && now.satellites.length > 0 && (
        <Rows
          items={now.satellites.map((h) => ({
            key: String(h.prn),
            name: `Galileo ${h.prn}`,
            sub: h.refuted ? tr("wrong signature") : h.confirmed ? tr("right signature") : tr("not checked"),
            side: `${num(h.cn0_db)} dB-Hz`,
          }))}
        />
      )}
      {earlier.length > 0 && (
        <More title={tr("Earlier")}>
          <Rows items={earlier.map((e) => ({ key: String(e.at), name: ago(e.at), sub: found(e) }))} />
        </More>
      )}
    </>
  );
}

export function GalileoSection() {
  return (
    <Part title={tr("Are the navigation satellites real?")}>
      <GalileoCheck />
    </Part>
  );
}
