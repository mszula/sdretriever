// node --experimental-strip-types --test src/rtlsdr-worker.test.ts
// The RTL-SDR worker against a made-up stick: a stick is easily wedged, so what goes to it, when, and what the app
// hears stay as they were in the record (testing/rtlsdr-record.txt). It was made with the worker as it was when only
// RTL-SDR had all of it (6c9ef85). After a change that is meant to be seen on the wire, or in the messages:
//   RECORD=1 node --experimental-strip-types --test src/rtlsdr-worker.test.ts
// and read the difference. TRACE=<file> writes every single transfer. Skipped until the WASM module is built.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { test } from "node:test";

import { condense } from "./testing/condense.ts";
import { rtlSdrScript } from "./testing/rtlsdr-script.ts";
import { noWasm, WorkerHost } from "./testing/worker-host.ts";

const RECORD = new URL("./testing/rtlsdr-record.txt", import.meta.url);

test("the RTL-SDR worker does to the stick what it always did", { skip: noWasm }, async () => {
  const host = new WorkerHost();
  await host.start(() => import("./radio/rtlsdr.worker.ts"));
  const { multiplex, onAir } = await import("./testing/rtlsdr-on-air.ts");
  const dsp = await import("./dsp/pkg/sdretriever_dsp.js");
  const lines: string[] = [];
  host.log = (line) => lines.push(`${host.clock.now.toFixed(3)} ${line}`);
  await rtlSdrScript(host, onAir(dsp), multiplex(dsp), (name) => lines.push(`== ${name}`));
  if (process.env.TRACE) writeFileSync(process.env.TRACE, `${lines.join("\n")}\n`);

  const now = condense(lines);
  if (process.env.RECORD) return writeFileSync(RECORD, `${now.join("\n")}\n`);
  const then = readFileSync(RECORD, "utf8").trimEnd().split("\n");
  const k = now.findIndex((line, i) => line !== then[i]);
  const part = now.slice(0, k + 1).findLast((line) => line.startsWith("=="));
  assert.ok(k < 0 && now.length === then.length, `${part}\n  was: ${then[k]}\n  is:  ${now[k]}`);
});
