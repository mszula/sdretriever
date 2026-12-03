// Position for observations: the browser's Geolocation API (on a Mac: Wi-Fi based, tens of metres).
// A USB GPS over Web Serial comes later (stage 4).

export type Position = { lat: number; lon: number; accuracy: number; time: number };
export type GeoState =
  | { status: "off" }
  | { status: "waiting" }
  | { status: "ok"; position: Position }
  | { status: "denied" }
  | { status: "error"; message: string };

const PREF_KEY = "eter.geo";

type Listener = (s: GeoState) => void;

export class Geo {
  state: GeoState = { status: "off" };
  private watch: number | null = null;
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
    if (!("geolocation" in navigator)) return this.set({ status: "error", message: "brak Geolocation API" });
    localStorage.setItem(PREF_KEY, "on");
    if (this.watch !== null) return;
    if (this.state.status !== "ok") this.set({ status: "waiting" });
    this.watch = navigator.geolocation.watchPosition(
      (p) =>
        this.set({
          status: "ok",
          position: { lat: p.coords.latitude, lon: p.coords.longitude, accuracy: p.coords.accuracy, time: p.timestamp },
        }),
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
    this.set({ status: "off" });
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
