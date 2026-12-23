// node --experimental-strip-types --test src/hackrf.test.ts
// What the HackRF driver asks of the radio over USB, where the app relies on the order: a stand-in device logs the
// requests.
import assert from "node:assert/strict";
import { test } from "node:test";

import { HackRF } from "./radio/hackrf.ts";

type Call = { request: number; value: number };

/** Enough of a USBDevice for the driver: logs control requests, answers every IN one with 1 (accepted). Its bulk
 *  transfers wait until the interface is released, as a real one's are cancelled. */
function fakeUsb() {
  const calls: Call[] = [];
  let pending: ((e: Error) => void)[] = [];
  const usb = {
    opened: false,
    configuration: null as { configurationValue: number } | null,
    // USB API 1.08: sweep mode is there
    deviceVersionMajor: 1,
    deviceVersionMinor: 0,
    deviceVersionSubminor: 8,
    async open() {
      this.opened = true;
    },
    async close() {},
    async selectConfiguration(v: number) {
      this.configuration = { configurationValue: v };
    },
    async claimInterface() {},
    async releaseInterface() {
      for (const cancel of pending) cancel(new Error("transfer cancelled"));
      pending = [];
    },
    async controlTransferOut(s: USBControlTransferParameters, data: Uint8Array) {
      calls.push({ request: s.request, value: s.value });
      return { status: "ok", bytesWritten: data.length };
    },
    async controlTransferIn(s: USBControlTransferParameters) {
      calls.push({ request: s.request, value: s.value });
      return { status: "ok", data: new DataView(new Uint8Array([1]).buffer) };
    },
    transferIn() {
      return new Promise((_, reject) => pending.push(reject));
    },
  };
  return { usb: usb as unknown as USBDevice, calls };
}

const MODE_REQUEST = 1;
const ANTENNA_REQUEST = 23;
const gains = { lna: 16, vga: 20, amp: false };

test("HackRF: antenna power stays on through every reception once asked for, and goes off when it closes", async () => {
  const { usb, calls } = fakeUsb();
  const h = await HackRF.open(usb);
  await h.setAntennaPower(true);
  await h.startReceive(100e6, 2e6, gains, () => {});
  await h.stop();
  await h.startSweep([[80, 120]], gains, () => {});
  await h.stop();
  await h.setAntennaPower(false);
  await h.startReceive(100e6, 2e6, gains, () => {});
  await h.setAntennaPower(true);
  await h.close();
  const modeAndAntenna = calls.filter((c) => c.request === MODE_REQUEST || c.request === ANTENNA_REQUEST).map((c) => [c.request, c.value]);
  assert.deepEqual(modeAndAntenna, [
    // open (the worker switches the port off right after it)
    [MODE_REQUEST, 0],
    [ANTENNA_REQUEST, 1],
    // the firmware turns the port off when the radio goes idle: each reception turns it on again after starting
    [MODE_REQUEST, 1],
    [ANTENNA_REQUEST, 1],
    [MODE_REQUEST, 0],
    [MODE_REQUEST, 5],
    [ANTENNA_REQUEST, 1],
    [MODE_REQUEST, 0],
    [ANTENNA_REQUEST, 0],
    [MODE_REQUEST, 1],
    [ANTENNA_REQUEST, 1],
    // close, with the power on
    [MODE_REQUEST, 0],
    [ANTENNA_REQUEST, 0],
  ]);
});
