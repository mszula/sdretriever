// node --experimental-strip-types --test src/hackrf-worker.test.ts
// The HackRF worker against a made-up radio: some sequences of requests hang a real one, so what goes to it, when, and
// what the app hears stay as they were in the record (testing/hackrf-record.txt). It was made with the worker HackRF had
// for itself (57d08e1). After a change that is meant to be seen on the wire, or in the messages:
//   RECORD=1 node --experimental-strip-types --test src/hackrf-worker.test.ts
// and read the difference. TRACE=<file> writes every single transfer. Skipped until the WASM module is built.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { test } from "node:test";

import { condense } from "./testing/condense.ts";
import { hackRfScript } from "./testing/hackrf-script.ts";
import { noWasm, WorkerHost } from "./testing/worker-host.ts";

const RECORD = new URL("./testing/hackrf-record.txt", import.meta.url);

test("the HackRF worker does to the radio what it always did", { skip: noWasm }, async () => {
  const host = new WorkerHost();
  await host.start(() => import("./radio/hackrf.worker.ts"));
  const { onAir } = await import("./testing/hackrf-on-air.ts");
  const dsp = await import("./dsp/pkg/sdretriever_dsp.js");
  const lines: string[] = [];
  host.log = (line) => lines.push(`${host.clock.now.toFixed(3)} ${line}`);
  await hackRfScript(host, onAir(dsp), (name) => lines.push(`== ${name}`));
  if (process.env.TRACE) writeFileSync(process.env.TRACE, `${lines.join("\n")}\n`);

  const now = condense(lines);
  if (process.env.RECORD) return writeFileSync(RECORD, `${now.join("\n")}\n`);
  const then = readFileSync(RECORD, "utf8").trimEnd().split("\n");
  const k = now.findIndex((line, i) => line !== then[i]);
  const part = now.slice(0, k + 1).findLast((line) => line.startsWith("=="));
  assert.ok(k < 0 && now.length === then.length, `${part}\n  was: ${then[k]}\n  is:  ${now[k]}`);
});
