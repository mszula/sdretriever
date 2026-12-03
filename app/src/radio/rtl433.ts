// rtl_433 (C, GPL-2.0, built to WebAssembly by scripts/build-rtl433.sh) decodes 433/868 MHz devices: weather
// stations, remotes, tyre sensors, meters. It runs as a program: the capture goes into its virtual file system and
// main() reads it with "-r", printing one JSON line per message.
import createRtl433 from "../rtl433/rtl_433.mjs";
import wasmUrl from "../rtl433/rtl_433.wasm?url";

/** One message as rtl_433 prints it: always a model, usually an id, the rest depends on the device. */
export type Rtl433Event = { model: string; time?: string } & Record<string, string | number | boolean | null>;

let compiled: Promise<WebAssembly.Module> | null = null;

/** Messages in 1 MS/s cu8 centred on `centerHz`. A fresh instance each time (from the compiled module, so it is
 *  quick): rtl_433's main() keeps global state and hangs when run twice in one instance. */
export async function decode433(cu8: Uint8Array, centerHz: number): Promise<Rtl433Event[]> {
  compiled ??= WebAssembly.compileStreaming(fetch(wasmUrl));
  const module = await compiled;
  const lines: string[] = [];
  const m = await createRtl433({
    print: (s) => lines.push(s),
    printErr: () => {},
    instantiateWasm: (imports, done) => {
      void WebAssembly.instantiate(module, imports).then((i) => done(i, module));
      return {};
    },
  });
  m.FS.writeFile("/in.cu8", cu8);
  try {
    m.callMain(["-r", "cu8:/in.cu8", "-s", "1000k", "-f", `${Math.round(centerHz / 1e3)}k`, "-F", "json", "-M", "level"]);
  } catch (e) {
    // exit() at the end of the file arrives as an exception
    if ((e as { name?: string })?.name !== "ExitStatus") throw e;
  }
  const out: Rtl433Event[] = [];
  for (const l of lines) {
    if (!l.startsWith("{")) continue;
    try {
      out.push(JSON.parse(l) as Rtl433Event);
    } catch {
      // a line cut short: skip it
    }
  }
  return out;
}

/** Seconds from the start of the file, from rtl_433's "@1.494143s". */
export function eventSeconds(ev: Rtl433Event): number {
  const m = /^@([\d.]+)s$/.exec(String(ev.time ?? ""));
  return m ? Number(m[1]) : 0;
}

/** Same device: model, id and channel. */
export function deviceKey(ev: Rtl433Event): string {
  return `${ev.model}|${ev.id ?? ""}|${ev.channel ?? ""}`;
}
