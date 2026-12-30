// The published site's Content-Security-Policy against what the app asks of others: the dev server sends no policy, so a
// service that is missing in it would only be found out after publishing.
import assert from "node:assert/strict";
import { test } from "node:test";

import { policy } from "../tools/csp.ts";
import { ORBITS, TILES } from "./project.ts";

const HTML = '<script>document.title = "a"</script><script type="module" src="/a.js"></script>';
const rule = (all: string, name: string) => all.split("; ").find((r) => r.startsWith(`${name} `))?.split(" ").slice(1) ?? [];

test("the page may ask for the maps' tiles and the satellites' orbits, and for nothing else", () => {
  const all = policy(HTML);
  assert.deepEqual(rule(all, "connect-src"), ["'self'", new URL(ORBITS).origin]);
  assert.deepEqual(rule(all, "img-src"), ["'self'", "data:", "blob:", new URL(TILES).origin]);
  assert.ok(!all.includes("*"));
});

test("a build that counts visits may also talk to the counter", () => {
  const all = policy(HTML, "https://counter.example/script.js");
  for (const name of ["script-src", "connect-src"]) assert.ok(rule(all, name).includes("https://counter.example"), name);
});
