// node --experimental-strip-types --test src/awake.test.ts
// Keeping the computer awake, with a made-up page and browser.
import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";

class Lock extends EventTarget {
  released = false;
  async release() {
    this.released = true;
    this.dispatchEvent(new Event("release"));
  }
}

const page = Object.assign(new EventTarget(), { visibilityState: "visible" });
let locks: Lock[] = [];
let answer: () => Promise<Lock> = async () => new Lock();
Object.defineProperty(globalThis, "document", { value: page });
Object.defineProperty(globalThis, "navigator", { value: { wakeLock: { request: async () => ((l) => (locks.push(l), l))(await answer()) } } });
const { Awake } = await import("./awake.ts");

const settled = () => new Promise((r) => setTimeout(r));
const held = () => locks.filter((l) => !l.released).length;
function show(state: "visible" | "hidden") {
  page.visibilityState = state;
  // the browser takes it back from a page out of sight
  if (state === "hidden") for (const l of locks) if (!l.released) void l.release();
  page.dispatchEvent(new Event("visibilitychange"));
}

beforeEach(() => {
  locks = [];
  answer = async () => new Lock();
  page.visibilityState = "visible";
});

test("held while wanted, once", async () => {
  const a = new Awake(() => {});
  for (const on of [true, true, true]) a.want(on);
  await settled();
  assert.deepEqual([locks.length, held()], [1, 1]);
  a.want(false);
  await settled();
  assert.equal(held(), 0);
});

test("asked for again when the page returns", async () => {
  const a = new Awake(() => {});
  a.want(true);
  await settled();
  show("hidden");
  await settled();
  assert.equal(held(), 0);
  show("visible");
  await settled();
  assert.deepEqual([locks.length, held()], [2, 1]);
  a.want(false);
  await settled();
  assert.equal(held(), 0);
});

test("called off before the browser answered", async () => {
  const a = new Awake(() => {});
  a.want(true);
  a.want(false);
  await settled();
  assert.equal(held(), 0);
});

test("a refusal is told, and taken back", async () => {
  const told: boolean[] = [];
  answer = () => Promise.reject(new Error("NotAllowedError"));
  const a = new Awake((r) => told.push(r));
  a.want(true);
  await settled();
  assert.deepEqual(told, [true]);
  answer = async () => new Lock();
  show("visible");
  await settled();
  assert.deepEqual([told, held()], [[true, false], 1]);
  a.want(false);
});
