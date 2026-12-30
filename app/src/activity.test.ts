// node --experimental-strip-types --test src/activity.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { setupPart } from "./activity.ts";

const LINUX = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
const MACOS = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
const ANDROID = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36";

test("a radio the system keeps from the browser leads to the guide of that system", () => {
  const denied = "SecurityError: Failed to execute 'open' on 'USBDevice': Access denied.";
  const taken = "NetworkError: Failed to execute 'claimInterface' on 'USBDevice': Unable to claim interface.";
  for (const e of [denied, taken, "Could not connect to the RTL-SDR stick. Are you using it in another application?"]) {
    assert.equal(setupPart(e, LINUX), "linux");
    assert.equal(setupPart(e, WINDOWS), "windows");
    assert.equal(setupPart(e, MACOS), null);
    assert.equal(setupPart(e, ANDROID), null);
  }
});

test("other errors have nothing to do with the system", () => {
  for (const e of [undefined, "stopped responding", "unsupported tuner"]) assert.equal(setupPart(e, LINUX), null);
});
