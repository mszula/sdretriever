// Runs a radio's worker inside a Node test: a made-up `self`, `navigator.usb`, workers of its own that only take
// notes, and WASM read from the disk. One worker at a time: they share the process's `self`, and its clock.
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { register } from "node:module";
import { fileURLToPath } from "node:url";

import type { FromRadio, ToRadio } from "../radio/protocol.ts";
import type { FakeUsb } from "./fake-usb.ts";
import { VirtualTime } from "./virtual-time.ts";

/** Why the tests that need the WASM module can't run (false: they can), for their `skip`. */
export const noWasm: string | false = existsSync(new URL("../dsp/pkg/sdretriever_dsp_bg.wasm", import.meta.url)) ? false : "build the WASM module first: npm run dsp";

/** The same for rtl_433, which the monitor of devices needs. */
export const noRtl433: string | false = existsSync(new URL("../rtl433/rtl_433.wasm", import.meta.url)) ? false : "build rtl_433 first: npm run rtl433";

/** Vite's `import url from "x.wasm?url"`, for Node. */
const URL_IMPORTS = `export async function load(url, context, next) {
  if (!url.endsWith("?url")) return next(url, context);
  return { format: "module", shortCircuit: true, source: "export default " + JSON.stringify(url.slice(0, -4)) };
}`;

const digest = (b: Uint8Array) => createHash("sha1").update(b).digest("hex").slice(0, 12);

/** A message in one line, its samples as their number and a digest. */
export function describe(m: unknown): string {
  return JSON.stringify(m, (_, v) => {
    if (v instanceof ArrayBuffer) return `ArrayBuffer ${v.byteLength} ${digest(new Uint8Array(v))}`;
    if (ArrayBuffer.isView(v)) return `${v.constructor.name} ${v.byteLength} ${digest(new Uint8Array(v.buffer, v.byteOffset, v.byteLength))}`;
    return v;
  });
}

type Helper = (e: { data: unknown }) => void;

export class WorkerHost {
  readonly clock = new VirtualTime();
  /** Everything the worker has posted. */
  readonly posts: FromRadio[] = [];
  /** Called with a line for every message, and every call to a device. */
  log: (line: string) => void = () => {};
  /** Called with what the radio's worker sends to the ones it starts, by their name. */
  helper: (name: string, m: unknown) => void = () => {};
  private devices: FakeUsb[] = [];
  private running: Helper | null = null;
  private readonly helpers = new Map<string, { onmessage: Helper | null }>();

  constructor() {
    const g = globalThis as unknown as Record<string, unknown>;
    const note = (line: string) => this.log(line);
    const helper = (name: string, m: unknown) => this.helper(name, m);
    const { helpers } = this;
    g.self = globalThis;
    g.onmessage = null;
    g.postMessage = (m: FromRadio) => {
      note(`post ${describe(m)}`);
      this.posts.push(m);
    };
    g.Worker = class {
      private readonly name: string;
      onmessage: Helper | null = null;
      constructor(url: string | URL) {
        this.name = String(url).replace(/^.*\/|\.ts$/g, "");
        helpers.set(this.name, this);
        note(`${this.name} starts`);
      }
      postMessage(m: unknown) {
        note(`${this.name} ${describe(m)}`);
        helper(this.name, m);
      }
      terminate() {}
    };
    Object.defineProperty(globalThis, "navigator", { value: { usb: { getDevices: async () => this.devices } }, configurable: true });
    const fetched = globalThis.fetch;
    g.fetch = async (url: string | URL | Request, init?: RequestInit) =>
      String(url).startsWith("file:")
        ? new Response(readFileSync(fileURLToPath(String(url))), { headers: { "content-type": "application/wasm" } })
        : fetched(url, init);
  }

  /** Starts the worker; `load` imports its module. */
  async start(load: () => Promise<unknown>) {
    await load();
    // its WASM module compiles in real time
    await new Promise((r) => setTimeout(r, 300));
    this.clock.install();
  }

  /** Runs a worker that the radio's one starts (`load` imports its module) on what it was sent, while the radio's
   *  waits: what it answers, `answers` messages. */
  async runHelper<T>(load: () => Promise<unknown>, sent: unknown[], answers: number): Promise<T[]> {
    const g = globalThis as unknown as { onmessage: Helper | null; postMessage: (m: T) => void };
    const { onmessage, postMessage } = g;
    const got: T[] = [];
    g.postMessage = (m) => got.push(m);
    try {
      if (!this.running) {
        register(`data:text/javascript,${encodeURIComponent(URL_IMPORTS)}`);
        await load(); // puts its own in the place of the radio's
        this.running = g.onmessage;
      }
      const began = process.hrtime.bigint();
      for (const data of sent) this.running!({ data });
      while (got.length < answers) {
        if (process.hrtime.bigint() - began > 60_000_000_000n) throw new Error(`${got.length} answers of ${answers} in a minute`);
        await this.clock.settle();
      }
      return got;
    } finally {
      Object.assign(g, { onmessage, postMessage });
    }
  }

  /** What a worker that the radio's one started says to it, made up. */
  answer(name: string, data: unknown) {
    this.log(`${name} answers ${describe(data)}`);
    this.helpers.get(name)?.onmessage?.({ data });
  }

  plug(d: FakeUsb) {
    d.log = (line) => this.log(line);
    this.devices = [d];
  }

  send(m: ToRadio) {
    this.log(`send ${describe(m)}`);
    void (globalThis as unknown as { onmessage: (e: { data: ToRadio }) => Promise<void> }).onmessage({ data: m });
  }

  /** Until the worker posts a message `is` holds for (from now on), at most `ms`; the message. */
  async post<T extends FromRadio["type"]>(type: T, ms = 60_000, is: (m: Extract<FromRadio, { type: T }>) => boolean = () => true): Promise<Extract<FromRadio, { type: T }>> {
    const from = this.posts.length;
    const found = () => this.posts.slice(from).find((m) => m.type === type && is(m as Extract<FromRadio, { type: T }>));
    if (!(await this.clock.run(ms, () => found() !== undefined))) throw new Error(`no "${type}" within ${ms} ms`);
    return found() as Extract<FromRadio, { type: T }>;
  }
}
