// A HackRF with a PortaPack that shows its own menu (the Mayhem firmware). It is no radio to the computer then, only a
// serial port with a shell, so the browser's list of radios doesn't have it. The shell's `hackrf` command does what the
// "HackRF" entry of the menu does: the device leaves the bus and comes back as a HackRF.
import { serial, type SerialLike, type SerialPortLike } from "./serial.ts";

/** What the PortaPack calls itself on USB while it shows its menu (Mayhem's usb_serial_descriptor.c). */
const MENU = { usbVendorId: 0x1d50, usbProductId: 0x6018 };

/** How long it may take to leave the bus after the command. */
const LEAVES_MS = 5000;
/** How long it may take to come back as a HackRF that the browser hands over by itself. */
const RETURNS_MS = 6000;

export type PortaPackState =
  | null
  /** The user closed the browser's list of radios without picking one: maybe because theirs wasn't on it. */
  | "maybe"
  /** One that the page may talk to is plugged in and shows its menu. */
  | "here"
  | "switching"
  /** It is a HackRF now, but the browser wants to be asked for that one too. */
  | "switched"
  /** It took no notice of the command. */
  | "deaf";

export const isPortaPack = (p: SerialPortLike) => {
  const i = p.getInfo();
  return i.usbVendorId === MENU.usbVendorId && i.usbProductId === MENU.usbProductId;
};

export class PortaPack {
  state: PortaPackState = null;
  private readonly ports: SerialLike | null;
  private readonly changed: (s: PortaPackState) => void;
  private readonly wait: (ms: number) => Promise<void>;

  constructor(changed: (s: PortaPackState) => void, ports = serial(), wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms))) {
    this.changed = changed;
    this.ports = ports;
    this.wait = wait;
  }

  private set(s: PortaPackState) {
    if (s === this.state) return;
    this.state = s;
    this.changed(s);
  }

  /** Watches for one the page has permission for. */
  async watch() {
    if (!this.ports) return;
    const look = () => void this.look();
    this.ports.addEventListener("connect", look);
    this.ports.addEventListener("disconnect", look);
    await this.look();
  }

  private async find(): Promise<SerialPortLike | undefined> {
    return (await this.ports?.getPorts())?.find(isPortaPack);
  }

  private async look() {
    if (this.state === "switching") return;
    const here = !!(await this.find());
    if (here) this.set("here");
    else if (this.state === "here" || this.state === "deaf") this.set(null);
  }

  /** The browser's list of radios was closed with nothing picked. */
  nothingPicked() {
    if (this.ports && (this.state === null || this.state === "switched")) this.set("maybe");
  }

  /** A radio got connected: there is nothing left to say, unless another PortaPack waits. */
  connected() {
    this.set(null);
    void this.look();
  }

  /** Switches it to a HackRF. Needs a click the first time, as the browser asks which port that is. */
  async toHackRf() {
    if (!this.ports || this.state === "switching") return;
    let port = await this.find();
    try {
      port ??= await this.ports.requestPort({ filters: [MENU] });
    } catch {
      return; // the list was closed
    }
    this.set("switching");
    // it may be gone before the port has closed properly
    await Promise.race([this.command(port).catch(() => {}), this.wait(LEAVES_MS)]);
    for (let ms = 0; await this.find(); ms += 250) {
      if (ms >= LEAVES_MS) return this.set("deaf");
      await this.wait(250);
    }
    const waiting = () => this.state === "switching"; // until connected() sees it
    for (let ms = 0; waiting() && ms < RETURNS_MS; ms += 250) await this.wait(250);
    if (waiting()) this.set("switched");
  }

  private async command(port: SerialPortLike) {
    await port.open({ baudRate: 115200 });
    try {
      const w = port.writable!.getWriter();
      const say = (text: string) => w.write(new TextEncoder().encode(text));
      // an empty line first ends whatever the shell has been sent before; it needs a moment to answer that one
      await say("\r");
      await this.wait(300);
      await say("hackrf\r");
      w.releaseLock();
    } finally {
      await port.close();
    }
  }
}
