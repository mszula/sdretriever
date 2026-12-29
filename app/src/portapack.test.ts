// node --experimental-strip-types --test src/portapack.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { PortaPack, type PortaPackState } from "./portapack.ts";
import type { SerialLike, SerialPortLike } from "./serial.ts";

/** Serial ports of a computer. `obeys`: the PortaPack leaves the bus when it gets the command. */
function computer({ granted = true, obeys = true, plugged = true } = {}) {
  const heard: string[] = [];
  const listeners: (() => void)[] = [];
  let line = "";
  const port: SerialPortLike = {
    open: async () => {},
    close: async () => {
      if (!plugged) throw new Error("The device has been lost.");
    },
    readable: null,
    writable: new WritableStream<Uint8Array>({
      write(b) {
        line += new TextDecoder().decode(b);
        for (let i; (i = line.indexOf("\r")) >= 0; line = line.slice(i + 1)) {
          heard.push(line.slice(0, i));
          if (line.slice(0, i) === "hackrf" && obeys) plug(false);
        }
      },
    }),
    getInfo: () => ({ usbVendorId: 0x1d50, usbProductId: 0x6018 }),
  };
  const gps: SerialPortLike = { ...port, getInfo: () => ({ usbVendorId: 0x1546, usbProductId: 0x01a7 }) };
  function plug(on: boolean) {
    plugged = on;
    for (const l of listeners) l();
  }
  const serial: SerialLike = {
    getPorts: async () => [gps, ...(granted && plugged ? [port] : [])],
    requestPort: async (o) => {
      assert.deepEqual(o?.filters, [{ usbVendorId: 0x1d50, usbProductId: 0x6018 }]);
      if (!plugged) throw new DOMException("No port selected by the user.", "NotFoundError");
      granted = true;
      return port;
    },
    addEventListener: (_, l) => void listeners.push(l),
  };
  return { serial, heard, plug };
}

const settle = () => new Promise<void>((r) => setTimeout(r));

function setUp(c: ReturnType<typeof computer>) {
  const states: PortaPackState[] = [];
  const p = new PortaPack((s) => states.push(s), c.serial, settle);
  return { p, states };
}

test("one in its menu is noticed, and switched without asking which port", async () => {
  const c = computer();
  const { p, states } = setUp(c);
  await p.watch();
  assert.equal(p.state, "here");
  const done = p.toHackRf();
  while (p.state === "here" || !c.heard.includes("hackrf")) await settle();
  await settle();
  p.connected(); // the browser hands over the HackRF it has turned into
  await done;
  assert.deepEqual(c.heard, ["", "hackrf"]);
  assert.deepEqual(states, ["here", "switching", null]);
});

test("the first time the browser asks for the port, and then for the HackRF", async () => {
  const c = computer({ granted: false });
  const { p, states } = setUp(c);
  await p.watch();
  assert.equal(p.state, null);
  p.nothingPicked();
  await p.toHackRf();
  assert.deepEqual(states, ["maybe", "switching", "switched"]);
  p.connected();
  await settle();
  assert.equal(p.state, null);
});

test("one that ignores the command, until it is unplugged", async () => {
  const c = computer({ obeys: false });
  const { p } = setUp(c);
  await p.watch();
  await p.toHackRf();
  assert.equal(p.state, "deaf");
  c.plug(false);
  await settle();
  assert.equal(p.state, null);
});

test("closing the list of ports changes nothing, and other serial devices are left alone", async () => {
  const c = computer({ granted: false, plugged: false });
  const { p, states } = setUp(c);
  await p.watch();
  p.nothingPicked();
  await p.toHackRf();
  assert.deepEqual(states, ["maybe"]);
  assert.deepEqual(c.heard, []);
});

test("a browser without Web Serial says nothing", async () => {
  const states: PortaPackState[] = [];
  const p = new PortaPack((s) => states.push(s), null);
  await p.watch();
  p.nothingPicked();
  await p.toHackRf();
  assert.deepEqual(states, []);
});
