// node --experimental-strip-types --test src/updates.test.ts
// When a new version of the app comes in, on a made-up service worker shared by the pages of one browser.
import assert from "node:assert/strict";
import { afterEach, mock, test } from "node:test";

import { Updates } from "./updates.ts";

afterEach(() => mock.timers.reset());

const settled = () => new Promise((r) => setImmediate(r));

class FakeWorker extends EventTarget {
  state = "installing";
  asked = false;
  browser: Browser;
  constructor(browser: Browser) {
    super();
    this.browser = browser;
  }
  become(state: string) {
    this.state = state;
    this.dispatchEvent(new Event("statechange"));
  }
  postMessage(m: { type: string }) {
    assert.equal(m.type, "SKIP_WAITING");
    this.asked = true;
    this.browser.activate();
  }
}

/** One browser: a registration, locks, and pages that see both. */
class Browser {
  reg = Object.assign(new EventTarget(), { installing: null, waiting: null, active: null, update: async () => {} }) as EventTarget & {
    installing: FakeWorker | null;
    waiting: FakeWorker | null;
    active: FakeWorker | null;
  };
  containers: (EventTarget & { controller: unknown })[] = [];
  shared = 0;

  async request(_: string, options: LockOptions, f: (lock: unknown) => unknown) {
    if (options.ifAvailable) return f(this.shared ? null : {});
    this.shared++;
    try {
      return await f({});
    } finally {
      this.shared--;
    }
  }

  /** A version is downloaded; the first one goes straight to work, a later one waits. */
  publish() {
    const next = new FakeWorker(this);
    this.reg.installing = next;
    this.reg.dispatchEvent(new Event("updatefound"));
    this.reg.installing = null;
    this.reg.waiting = next;
    next.become("installed");
    if (!this.reg.active) this.activate();
    return next;
  }

  activate() {
    const next = this.reg.waiting!;
    this.reg.waiting = null;
    this.reg.active = next;
    next.become("activated");
    for (const c of this.containers) {
      c.controller = next;
      c.dispatchEvent(new Event("controllerchange"));
    }
  }

  async open({ kept = true, reloaded = false } = {}) {
    const page = { reloads: 0, hidden: false, hide: () => {}, updates: null as unknown as Updates, reloading: false };
    const workers = Object.assign(new EventTarget(), {
      controller: this.reg.active as unknown,
      getRegistration: async () => (this.reg.active || this.reg.waiting ? this.reg : undefined),
      register: async () => this.reg,
    });
    this.containers.push(workers);
    const env = {
      workers,
      locks: { request: (...a: Parameters<Browser["request"]>) => this.request(...a) },
      kept: async () => kept,
      reloaded: () => reloaded,
      hidden: () => page.hidden,
      onHidden: (f: () => void) => {
        page.hide = () => {
          page.hidden = true;
          f();
          mock.timers.tick(60e3);
        };
      },
      reload: () => void page.reloads++,
    };
    page.updates = new Updates(() => env as never);
    page.reloading = await page.updates.start();
    if (!page.reloading) await page.updates.register("/sw.js");
    return page;
  }
}

/** A browser with the first version, the page it is open in, and no clock running on after the test. */
async function opened() {
  mock.timers.enable({ apis: ["setInterval", "setTimeout"] });
  const browser = new Browser();
  const page = await browser.open();
  browser.publish();
  return { browser, page };
}

test("the first version takes the page in without a reload", async () => {
  const { page } = await opened();
  assert.equal(page.reloads, 0);
  assert.equal(page.updates.now().waiting, false);
});

test("a new version waits while the page is in sight, and comes in when it is not", async () => {
  const { browser, page } = await opened();
  const next = browser.publish();
  await settled();
  assert.equal(page.updates.now().waiting, true);
  assert.equal(next.asked, false);
  page.hide();
  await settled();
  assert.equal(next.asked, true);
  assert.equal(page.reloads, 1);
});

test("a version that waited comes in as the app opens again", async () => {
  const { browser } = await opened();
  const next = browser.publish();
  const again = await browser.open();
  assert.equal(next.asked, true);
  assert.equal(again.reloading, true);
  assert.equal(again.reloads, 1);
});

test("it leaves a page with a radio alone, also when another page opens or asks", async () => {
  const { browser, page } = await opened();
  page.updates.radio("working");
  const next = browser.publish();
  page.hide();
  await page.updates.update();
  const other = await browser.open();
  assert.equal(other.reloading, false);
  await other.updates.update();
  assert.equal(other.updates.now().elsewhere, true);
  other.hide();
  await settled();
  assert.equal(next.asked, false);
  assert.equal(page.reloads + other.reloads, 0);

  page.updates.radio("none");
  await settled();
  assert.equal(next.asked, true);
});

test("with a radio connected and idle only the user lets it in", async () => {
  const { browser, page } = await opened();
  page.updates.radio("idle");
  const next = browser.publish();
  page.hide();
  await settled();
  assert.equal(next.asked, false);
  await page.updates.update();
  assert.equal(next.asked, true);
  assert.equal(page.reloads, 1);
});

test("a page without a radio follows the one that let the new version in", async () => {
  const { browser, page } = await opened();
  const other = await browser.open();
  browser.publish();
  await page.updates.update();
  assert.equal(page.reloads, 1);
  assert.equal(other.reloads, 1);
});

test("a page follows also when it was just asking for the new version itself", async () => {
  const { browser, page } = await opened();
  const other = await browser.open();
  browser.publish();
  // the other page has the lock, and the version comes in before this one hears that it was refused
  const { request } = browser;
  browser.request = async () => {
    browser.activate();
    return false;
  };
  page.hide();
  await settled();
  browser.request = request;
  assert.equal(page.reloads, 1);
  assert.equal(other.reloads, 1);
});

test("a page that a new version overtook while it was loading starts over, but only once", async () => {
  const { browser } = await opened();
  const overtaken = await browser.open({ kept: false });
  assert.equal(overtaken.reloading, true);
  assert.equal(overtaken.reloads, 1);

  const again = await browser.open({ kept: false, reloaded: true });
  assert.equal(again.reloads, 0);
  assert.equal(again.updates.now().waiting, true);
  await again.updates.update();
  assert.equal(again.reloads, 1);
});

test("a browser without service workers has nothing to update", async () => {
  const updates = new Updates(() => ({ onHidden: () => {}, hidden: () => false, reload: () => assert.fail(), locks: {} }) as never);
  assert.equal(await updates.start(), false);
  await updates.register("/sw.js");
  await updates.update();
});
