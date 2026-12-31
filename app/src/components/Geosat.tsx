// Weather satellites that stay over one place: on the Aviation screen and on a satellite's card, the picture coming in,
// line by line, those received before, and what else it sends.
import { ago, clock, tr, trn } from "../i18n.ts";
import { geosatName, productKey, productName, type GeosatHeard } from "../geosat.ts";
import { freqText } from "../names.ts";
import type { HeardPicture } from "../pictures.ts";
import { shownFreq, type Entry } from "../signals.ts";
import { store, useStore, type GeosatSession } from "../store.ts";
import { Canvas, Gallery, Picture } from "./HeardPictures.tsx";
import { PageLink, Reads, Rows, Tool } from "./parts.tsx";
import { Facts, JobKey, More, Part } from "./ui.tsx";

/** The session, when it is on this signal. */
export const geosatOn = (s: GeosatSession | null, freq: number) => (s && Math.abs(s.freqHz - freq) < 700e3 ? s : null);

const label = (p: Pick<HeardPicture, "from" | "product">) => [p.from, p.product && productName(p.product)].filter(Boolean).join(", ");

/** The one that grew last, while it does. */
function Coming() {
  const c = store.geosatPictures().coming.find((x) => x.open);
  if (!c) return null;
  return (
    <Picture label={label(c.about)} foot={`${label(c.about)} · ${tr("coming in now")}, ${tr("{n} of {all} lines", { n: c.lines, all: c.of })}`}>
      <Canvas image={c.image} />
    </Picture>
  );
}

/** What it sends besides pictures, and the names of all of it. */
function Files({ heard }: { heard: GeosatHeard }) {
  const why = (f: GeosatHeard["files"][number]) => (f.locked ? tr("encrypted") : f.unread ? tr("coded in a way the app doesn't read") : null);
  return (
    <>
      {heard.files.length > 0 && (
        <More title={trn(heard.files.length, "{n} kind of file", "{n} kinds of files")}>
          <Rows items={heard.files.map((f) => ({ key: productKey(f), name: productName(f), sub: [f.satellite, why(f)].filter(Boolean).join(", "), side: clock(f.at) }))} />
        </More>
      )}
      {heard.texts.length > 0 && (
        <More title={trn(heard.texts.length, "{n} bulletin", "{n} bulletins")}>
          <ul className="rows">
            {heard.texts.map((t) => (
              <li key={`${t.name}|${t.at}`} className="entry">
                <span className="t-small muted">{clock(t.at)}</span>
                <p className="telex">{t.text}</p>
                <p className="t-small muted">{t.name}</p>
              </li>
            ))}
          </ul>
        </More>
      )}
    </>
  );
}

/** What a session is at. */
function status(s: GeosatSession): string {
  if (!s.live) return tr("Tuning…");
  const { summary } = s;
  if (!summary?.frames) return tr("Waiting {seconds} s for the satellite.", { seconds: Math.round(summary?.seconds ?? 0) });
  const name = geosatName(summary);
  if (!summary.live) return tr("{name} is silent now.", { name });
  const { pictures, products } = summary;
  // nothing to draw will come from these
  if (!pictures.length && products.some((p) => p.locked)) return tr("{name} encrypts its pictures, so only their names are shown.", { name });
  if (!pictures.length && products.some((p) => p.unread)) return tr("{name} sends pictures coded in a way the app doesn't read.", { name });
  // numbered from 1, and only the latest are listed
  const done = Math.max(0, ...pictures.map((p) => p.id)) - pictures.filter((p) => p.open).length;
  return trn(done, "Receiving {name}: {n} picture so far.", "Receiving {name}: {n} pictures so far.", { name });
}

export function GeosatSection({ entries }: { entries: Entry[] }) {
  const { geosat: s } = useStore();
  const { saved } = store.geosatPictures();
  const found = entries.filter((e) => e.identity?.geosat).sort((a, b) => b.identity!.geosat!.at - a.identity!.geosat!.at)[0];
  // it takes a dish: nothing to offer until there is a satellite in it
  if (!s && !found && !saved.length) return null;
  const heard = found?.identity?.geosat;
  const freq = found ? shownFreq(found) : (s?.freqHz ?? saved[0].hz);
  const text = s
    ? status(s)
    : saved.length
      ? trn(saved.length, "{n} picture, received {ago}.", "{n} pictures, the last one received {ago}.", { ago: ago(saved[0].last) })
      : tr("{name} on {freq}. It stays over one place and sends pictures of the Earth all day.", { name: geosatName(heard!), freq: freqText(freq) });
  return (
    <Part title={tr("Geostationary weather satellites")} id="geosat">
      <Tool
        text={text}
        running={!!s}
        start={tr("Receive pictures")}
        end={tr("Stop receiving")}
        blocked={store.whyNot("geosat", freq)}
        onStart={() => store.followGeosat(freq, found?.emitter?.id)}
        onEnd={() => store.endGeosat()}
      />
      <Coming />
      <Gallery
        saved={saved}
        label={label}
        foot={label}
        at={(p) => p.taken ?? p.at}
        part={tr("part of a picture")}
        file="satellite"
        earlier={(n) => trn(n, "{n} earlier picture", "{n} earlier pictures")}
      />
      {heard && <Files heard={heard} />}
    </Part>
  );
}

export function GeosatBlock({ freq, emitterId, heard, canFollow }: { freq: number; emitterId?: number; heard?: GeosatHeard; canFollow: boolean }) {
  const me = geosatOn(useStore().geosat, freq);
  return (
    <Reads title={me?.summary?.frames ? geosatName(me.summary) : heard ? geosatName(heard) : tr("Geostationary weather satellites")}>
      <Facts rows={[!!heard && [tr("Last heard"), clock(heard.at)]]} />
      {me && <Coming />}
      <p className="muted">{me ? status(me) : heard ? tr("It stays over one place and sends pictures of the Earth all day.") : tr("They send in this band. Receiving shows whether this is one of them.")}</p>
      {(me || canFollow) && (
        <JobKey running={!!me} start={tr("Receive pictures")} end={tr("Stop receiving")} onStart={() => store.followGeosat(freq, emitterId)} onEnd={() => store.endGeosat()} />
      )}
      {heard && <Files heard={heard} />}
      {store.geosatPictures().saved.length > 0 && (
        <p>
          {tr("Pictures received:")} <PageLink id="aviation" />
        </p>
      )}
    </Reads>
  );
}
