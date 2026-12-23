import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { LANGS, langOfPath } from "./i18n.ts";
import { landingIn, parse } from "./router.ts";

test("the landing page has the root, the app an address of its own", () => {
  assert.equal(parse("/", "").page, "landing");
  assert.equal(parse("/app", "").page, "overview");
  assert.equal(parse("/app/", "?demo").page, "overview");
  assert.equal(parse("/radio", "").page, "radio");
  assert.equal(parse("/unknown", "").page, "spectrum");
});

test("an address the app doesn't know leads to the landing page", () => {
  assert.equal(parse("/about", "").page, "landing");
  assert.equal(parse("/nothing/here", "").page, "landing");
});

test("a signal's card is in the address", () => {
  assert.deepEqual(parse("/radio", "?s=hackrf:104500").selection, { radio: "hackrf", freq: 104.5e6 });
  assert.equal(parse("/radio", "?s=toaster:104500").selection, null);
});

test("every language has a landing page of its own, and its address says which", () => {
  for (const { id } of LANGS) {
    const at = landingIn(id);
    assert.equal(parse(at, "").page, "landing");
    assert.equal(langOfPath(at), id === "en" ? undefined : id);
  }
  assert.equal(langOfPath("/app"), undefined);
});

test("index.html knows every language, or it would show the page in a wrong one first", () => {
  const known = /const known = \/\^\((.+?)\)/.exec(readFileSync(new URL("../index.html", import.meta.url), "utf8"))![1].split("|");
  assert.deepEqual(known.sort(), LANGS.map((l) => l.id.slice(0, 2)).sort());
});
