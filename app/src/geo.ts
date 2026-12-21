// Position for observations: a USB GPS (gps.ts) when one is connected and has a fix, otherwise the browser's
// Geolocation API (on a Mac: Wi-Fi based, tens of metres).
import { tr } from "./i18n.ts";
import type { Fix } from "./nmea.ts";

export type Position = { lat: number; lon: number; accuracy: number; time: number };
export type GeoState =
  | { status: "off" }
  | { status: "waiting" }
  | { status: "ok"; position: Position; source: "browser" | "gps"; satellites?: number }
  | { status: "denied" }
  | { status: "error"; message: string };

const PREF_KEY = "sdretriever.geo";

type Listener = (s: GeoState) => void;

export class Geo {
  state: GeoState = { status: "off" };
  private watch: number | null = null;
  /** The GPS has a fix: browser positions wait. */
  private gps = false;
  private listeners = new Set<Listener>();

  subscribe(l: Listener): () => void {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  }

  private set(s: GeoState) {
    this.state = s;
    for (const l of this.listeners) l(s);
  }

  /** Starts again if the user turned it on in an earlier visit (Chrome remembers the permission). */
  resume() {
    if (localStorage.getItem(PREF_KEY) === "on") this.start();
  }

  start() {
    if (!("geolocation" in navigator)) return this.set({ status: "error", message: tr("no Geolocation API") });
    localStorage.setItem(PREF_KEY, "on");
    if (this.watch !== null) return;
    if (this.state.status !== "ok") this.set({ status: "waiting" });
    this.watch = navigator.geolocation.watchPosition(
      (p) => {
        if (this.gps) return;
        this.set({
          status: "ok",
          source: "browser",
          position: { lat: p.coords.latitude, lon: p.coords.longitude, accuracy: p.coords.accuracy, time: p.timestamp },
        });
      },
      (e) => {
        if (e.code === e.PERMISSION_DENIED) {
          this.stop();
          this.set({ status: "denied" });
        } else if (this.state.status !== "ok") {
          this.set({ status: "error", message: e.message });
        }
      },
      { enableHighAccuracy: true, maximumAge: 30_000 },
    );
  }

  stop() {
    localStorage.setItem(PREF_KEY, "off");
    if (this.watch !== null) navigator.geolocation.clearWatch(this.watch);
    this.watch = null;
    if (!this.gps) this.set({ status: "off" });
  }

  /** A fix from the USB GPS (it wins over the browser), or null when it has none or went away. */
  fromGps(fix: Fix | null) {
    if (fix) {
      this.gps = true;
      this.set({ status: "ok", source: "gps", satellites: fix.satellites, position: { lat: fix.lat, lon: fix.lon, accuracy: fix.accuracy, time: fix.time } });
      return;
    }
    if (!this.gps) return;
    this.gps = false;
    // back to the browser's position if that is on (its next update comes soon), else nothing
    this.set(this.watch !== null ? { status: "waiting" } : { status: "off" });
  }

  get position(): Position | null {
    return this.state.status === "ok" ? this.state.position : null;
  }
}

/** Distance in metres (equirectangular, fine for "did I move?"). */
export function distanceM(a: Position, b: Position): number {
  const R = 6_371_000;
  const x = ((b.lon - a.lon) * Math.PI) / 180 * Math.cos(((a.lat + b.lat) * Math.PI) / 360);
  const y = ((b.lat - a.lat) * Math.PI) / 180;
  return Math.hypot(x, y) * R;
}
