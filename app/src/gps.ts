// A USB GPS receiver over Web Serial (Chrome/Edge): NMEA lines in, fixes out. The baud rate is found by trying the
// common ones until sentences with a good checksum come through. A port the user granted once is reopened on the
// next visit without asking.
import { tr } from "./i18n.ts";
import { NmeaParser, type Fix } from "./nmea.ts";

// minimal Web Serial types (not in TypeScript's DOM library)
type SerialPortLike = {
  open(o: { baudRate: number }): Promise<void>;
  close(): Promise<void>;
  readable: ReadableStream<Uint8Array> | null;
  getInfo(): { usbVendorId?: number; usbProductId?: number };
};
type SerialLike = {
  requestPort(o?: object): Promise<SerialPortLike>;
  getPorts(): Promise<SerialPortLike[]>;
};

export type GpsState =
  | { status: "off" }
  | { status: "opening" }
  /** Sentences come in, but no fix yet (indoors, or just switched on). */
  | { status: "searching"; baud: number; satellites?: number }
  | { status: "fix"; baud: number; fix: Fix }
  | { status: "error"; message: string };

const BAUDS = [9600, 4800, 38400, 115200];
const PREF_KEY = "sdretriever.gps";

function serial(): SerialLike | null {
  return (navigator as unknown as { serial?: SerialLike }).serial ?? null;
}

export class GpsSerial {
  state: GpsState = { status: "off" };
  readonly supported = serial() !== null;
  private port: SerialPortLike | null = null;
  private reader: ReadableStreamDefaultReader<Uint8Array> | null = null;
  private listeners = new Set<(s: GpsState) => void>();
  /** Bumped on every close: a read loop from an older session ending is not an unplug. */
  private session = 0;
  /** performance.now() of the last fix, kept across the probe and the steady read. */
  private lastFix = 0;

  subscribe(l: (s: GpsState) => void): () => void {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  }

  private set(s: GpsState) {
    this.state = s;
    for (const l of this.listeners) l(s);
  }

  /** Asks the user for the port (needs a click). */
  async connect() {
    const s = serial();
    if (!s) return this.set({ status: "error", message: tr("This browser doesn't support Web Serial. Open SDRetriever in Chrome or Edge.") });
    try {
      const port = await s.requestPort();
      await this.start(port);
    } catch (e) {
      // the user closed the chooser: not an error worth showing
      if (e instanceof DOMException && e.name === "NotFoundError") return;
      this.set({ status: "error", message: e instanceof Error ? e.message : String(e) });
    }
  }

  /** Reopens a port granted on an earlier visit, if the user had the GPS on. */
  async resume() {
    const s = serial();
    if (!s || localStorage.getItem(PREF_KEY) !== "on") return;
    const [port] = await s.getPorts();
    if (port) await this.start(port).catch(() => this.set({ status: "off" }));
  }

  async disconnect() {
    localStorage.setItem(PREF_KEY, "off");
    await this.close();
    this.set({ status: "off" });
  }

  private async close() {
    this.session++;
    await this.reader?.cancel().catch(() => {});
    this.reader = null;
    await this.port?.close().catch(() => {});
    this.port = null;
  }

  private async start(port: SerialPortLike) {
    await this.close();
    this.set({ status: "opening" });
    for (const baud of BAUDS) {
      await port.open({ baudRate: baud });
      this.port = port;
      const parser = new NmeaParser();
      // a receiver sends several sentences a second: 2.5 s at the right rate gives a few good ones
      const ok = await this.read(parser, baud, 2500);
      if (ok) {
        localStorage.setItem(PREF_KEY, "on");
        void this.read(parser, baud, Infinity);
        return;
      }
      await this.close();
    }
    this.set({ status: "error", message: tr("The port works, but no NMEA data comes through.") });
  }

  /** Reads lines for `ms` (or until closed); true when NMEA came through. */
  private async read(parser: NmeaParser, baud: number, ms: number): Promise<boolean> {
    const port = this.port;
    if (!port?.readable) return false;
    const session = this.session;
    const reader = port.readable.getReader();
    this.reader = reader;
    const decoder = new TextDecoder();
    const until = performance.now() + ms;
    let buf = "";
    let timer: ReturnType<typeof setTimeout> | undefined;
    if (Number.isFinite(ms)) timer = setTimeout(() => void reader.cancel(), ms);
    try {
      while (performance.now() < until) {
        const { value, done } = await reader.read();
        if (done || !value) break;
        buf += decoder.decode(value, { stream: true });
        let nl: number;
        while ((nl = buf.indexOf("\n")) >= 0) {
          const line = buf.slice(0, nl);
          buf = buf.slice(nl + 1);
          const fix = parser.push(line);
          const now = performance.now();
          if (fix) {
            this.lastFix = now;
            this.set({ status: "fix", baud, fix });
          } else if (parser.good > 0 && (this.state.status !== "fix" || now - this.lastFix > 5000)) {
            // no fix yet, or the receiver lost it (indoors, a tunnel): stop handing out the old position
            if (this.state.status !== "searching") this.set({ status: "searching", baud });
          }
        }
        if (buf.length > 4096) buf = ""; // no line ends: wrong baud rate
      }
    } catch {
      // unplugged, or cancelled by us
    } finally {
      clearTimeout(timer);
      reader.releaseLock();
      if (this.reader === reader) this.reader = null;
    }
    if (!Number.isFinite(ms) && session === this.session) {
      // the stream ended on its own: the receiver was unplugged
      this.port = null;
      this.set({ status: "error", message: tr("GPS receiver disconnected.") });
    }
    return parser.good >= 2;
  }
}
