// Radiosondes: following one on its frequency, its path on a map with the landing guess, and the facts.
import L from "leaflet";
import { useEffect } from "react";

import { ago, getLang, num, tr, trn } from "../i18n.ts";
import { compass, formatDistance, offset } from "../locate.ts";
import { pictureKey } from "../pictures.ts";
import type { Sonde } from "../radio/protocol.ts";
import { balloonRange, sondeName, sondeRange, sondeTitle } from "../sonde.ts";
import { listenerAt, store, useStore } from "../store.ts";
import { INK, escape, estimateIcon, homeMark, paint, useMap, type Point } from "./map.ts";
import { Reads } from "./parts.tsx";
import { LivePicture, SavedPicture } from "./Received.tsx";
import { JobKey, More } from "./ui.tsx";

function SondeMap({ sonde, home }: { sonde: Sonde; home: Point | null }) {
  const { el, map, layer, fitted } = useMap(14);
  const lang = getLang();

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const pts: L.LatLngTuple[] = sonde.trail.map((p) => [p[0], p[1]]);
    const f = sonde.last;
    if (f.lat !== null && f.lon !== null) pts.push([f.lat, f.lon]);
    if (pts.length > 1) L.polyline(pts, { color: paint("air"), weight: 2.5, opacity: 0.8 }).addTo(g);
    if (f.lat !== null && f.lon !== null) {
      L.circleMarker([f.lat, f.lon], { radius: 7, color: "var(--surface)", weight: 2, fillColor: paint("air"), fillOpacity: 1 })
        .bindTooltip(`${escape(sondeName(sonde))}${f.alt_m !== null ? `, ${Math.round(f.alt_m)} m` : ""}`, { permanent: true, direction: "right", offset: [8, 0] })
        .addTo(g);
    }
    if (sonde.landing) {
      L.marker(sonde.landing, { icon: estimateIcon(), keyboard: false }).bindTooltip(tr("Approximate landing spot")).addTo(g);
      L.polyline([pts.at(-1) ?? sonde.landing, sonde.landing], { color: INK, weight: 1.5, dashArray: "6 5", interactive: false }).addTo(g);
      pts.push(sonde.landing);
    }
    if (home) {
      homeMark(home).addTo(g);
      pts.push([home.lat, home.lon]);
    }
    // frame the scene when it first has a path, then again only if it has grown a lot
    if (pts.length && (fitted.current === 0 || pts.length > fitted.current * 2)) {
      m.fitBounds(L.latLngBounds(pts).pad(0.25), { maxZoom: 12 });
      fitted.current = pts.length;
    }
  }, [sonde, home, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("Radiosonde flight map")} />
    </div>
  );
}

export function sondeFacts(s: Sonde, home: { lat: number; lon: number } | null): string[] {
  const f = s.last;
  const out: string[] = [];
  if (f.alt_m !== null) out.push(tr("{alt} km, peak {max} km", { alt: num(f.alt_m / 1000, 1), max: num(s.max_alt_m / 1000, 1) }));
  if (f.climb_ms !== null) {
    const rate = num(Math.abs(f.climb_ms), 1);
    out.push(
      f.climb_ms >= 0
        ? tr("climbing {rate} m/s", { rate })
        : s.max_alt_m - (f.alt_m ?? 0) > 500
          ? tr("descending {rate} m/s, balloon burst", { rate })
          : tr("descending {rate} m/s", { rate }),
    );
  }
  if (f.speed_kmh !== null) out.push(f.heading !== null ? tr("drifting {direction} at {speed} km/h", { direction: compass(f.heading), speed: num(f.speed_kmh) }) : tr("{speed} km/h", { speed: num(f.speed_kmh) }));
  if (home && f.lat !== null && f.lon !== null) {
    const o = offset(home, { lat: f.lat, lon: f.lon });
    out.push(tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }));
  }
  if (f.temperature_c != null) out.push(tr("temperature {value} °C", { value: num(f.temperature_c, 1) }));
  if (f.humidity != null) out.push(tr("humidity {value}%", { value: num(f.humidity) }));
  if (f.battery_v != null) out.push(tr("battery {value} V", { value: num(f.battery_v, 1) }));
  if (f.satellites !== null) out.push(trn(f.satellites, "{n} GPS satellite", "{n} GPS satellites"));
  return out;
}

/** As many pictures are shown at once, the rest on request. */
const SHOWN = 6;

/** What balloons see: the picture that is coming and those received before, all of them or a channel's. */
export function BalloonPictures({ freq }: { freq?: number }) {
  const { coming, saved } = store.balloonPictures();
  const here = (p: { hz: number }) => freq === undefined || Math.abs(p.hz - freq) < WIDE_HZ;
  const alt = tr("Picture received by radio");
  const before = saved.filter(here).sort((a, b) => b.at - a.at);
  const list = (all: typeof before) =>
    all.map((p) => (
      <SavedPicture key={pictureKey(p)} image={p.image} width={p.width} height={p.height} alt={alt} name={p.from ?? "balloon"} at={p.at}>
        {[p.from, !p.whole && tr("part of a picture"), ago(p.last)].filter(Boolean).join(", ")}
      </SavedPicture>
    ));
  const now = coming.filter((c) => here(c.about));
  const more = before.slice(SHOWN);
  return (
    <>
      {now.length + before.length > 0 && (
        <div className="pictures">
          {now.map((c) => (
            <figure className="received-saved" key={pictureKey(c.about)}>
              <LivePicture picture={c.picture} alt={alt} />
              <figcaption className="t-small muted">
                {c.about.from}, {tr("coming in now")}
              </figcaption>
            </figure>
          ))}
          {list(before.slice(0, SHOWN))}
        </div>
      )}
      {more.length > 0 && (
        <More title={trn(more.length, "{n} more picture", "{n} more pictures")}>
          <div className="pictures">{list(more)}</div>
        </More>
      )}
    </>
  );
}

/** A balloon with a camera takes a channel this wide, so its middle is found less exactly. */
const WIDE_HZ = 100e3;

/** On a card of a signal where sondes and balloons are: what it says, and following it. */
export function SondeBlock({ freq, emitterId, saved, canFollow }: { freq: number; emitterId?: number; saved: (Sonde & { at: number }) | null; canFollow: boolean }) {
  const snap = useStore();
  const wide = [saved, ...(snap.sonde?.sondes ?? [])].some((x) => x?.kind === "Wenet");
  const so = snap.sonde && Math.abs(snap.sonde.freqHz - freq) < (wide ? WIDE_HZ : 10e3) ? snap.sonde : null;
  const s = so?.sondes.at(-1) ?? saved;
  const home = listenerAt(snap);
  return (
    <Reads title={s ? sondeTitle(s) : so ? (sondeRange(freq) ? tr("Sonde tracking") : tr("Balloon tracking")) : balloonRange(freq) ? tr("Maybe a balloon") : tr("Maybe a radiosonde")}>
      {s && <p>{sondeFacts(s, home).join(", ")}</p>}
      {s?.landing && (
        <p>
          {home
            ? tr("Will land about {distance} from you (estimate).", { distance: formatDistance(offset(home, { lat: s.landing[0], lon: s.landing[1] }).m) })
            : tr("Will land roughly at the marked spot.")}
        </p>
      )}
      <p className="muted">
        {so
          ? so.live
            ? s
              ? trn(so.frames, "{n} frame in {seconds} s. Scan paused.", "{n} frames in {seconds} s. Scan paused.", { seconds: Math.round(so.seconds) })
              : so.unnamed === "Horus" || so.unnamed === "Wenet"
                ? tr("Hearing a balloon. It says who it is within seconds.")
                : so.unnamed
                  ? tr("Hearing a {kind} sonde. It needs up to half a minute to say its serial number.", { kind: so.unnamed })
                  : tr("Waiting {seconds} s for a frame.", { seconds: Math.round(so.seconds) })
            : tr("Tuning…")
          : s
            ? tr("Last heard {ago}.", { ago: ago(saved?.at ?? Date.now()) })
            : balloonRange(freq)
              ? tr("Radio amateurs send up balloons of their own. Tracking shows position and altitude.")
              : tr("Weather balloons launch around 11 and 23 UTC. Tracking shows position and altitude.")}
      </p>
      {!!s?.texts?.length && <p className="telex">{s.texts.join("\n")}</p>}
      {s && (s.last.lat !== null || s.trail.length > 0) && <SondeMap sonde={s} home={home} />}
      <BalloonPictures freq={freq} />
      {(so || canFollow) && (
        <JobKey running={!!so} start={sondeRange(freq) ? tr("Track the sonde") : tr("Track the balloon")} end={tr("Stop tracking")} onStart={() => store.followSonde(freq, emitterId)} onEnd={() => store.endSonde()} />
      )}
    </Reads>
  );
}
