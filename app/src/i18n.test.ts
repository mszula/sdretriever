// node --experimental-strip-types --test src/i18n.test.ts
// Every English source string in the code has a Polish translation, with the same placeholders, plural strings
// have all the forms Polish needs, and nothing in the dictionary is left over.
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { PARTS, pl } from "./locales/pl/index.ts";

const ROOT = new URL(".", import.meta.url).pathname;

function sources(dir: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) {
      if (name !== "locales" && name !== "dsp" && name !== "rtl433") out.push(...sources(p));
    } else if (/\.tsx?$/.test(name) && !name.endsWith(".test.ts")) out.push(p);
  }
  return out;
}

const STR = String.raw`"((?:[^"\\]|\\.)*)"`;
const unquote = (raw: string) => JSON.parse(`"${raw}"`) as string;
const holes = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

type Use = { file: string; key: string; plural?: string };

function uses(): Use[] {
  const out: Use[] = [];
  for (const file of sources(ROOT)) {
    const src = readFileSync(file, "utf8");
    const short = file.slice(ROOT.length);
    for (const m of src.matchAll(new RegExp(String.raw`\b(?:tr|msg)\(\s*${STR}`, "g"))) out.push({ file: short, key: unquote(m[1]) });
    for (const m of src.matchAll(new RegExp(String.raw`\btrn\(\s*[^,()]+(?:\([^()]*\))?[^,()]*,\s*${STR}\s*,\s*${STR}`, "g")))
      out.push({ file: short, key: unquote(m[1]), plural: unquote(m[2]) });
    // i18n.ts defines the functions (their parameters are not keys) and uses a literal or two itself
    if (short === "i18n.ts") continue;
    // a template cannot be checked (and usually builds a sentence out of pieces, which does not translate);
    // tr(variable) is fine for strings marked with msg() where they are kept
    for (const m of src.matchAll(/\b(tr|trn|msg)\(\s*`/g)) assert.fail(`${short}: ${m[1]}( with a template literal`);
    for (const m of src.matchAll(/\bmsg\(\s*([^\s"])/g)) assert.fail(`${short}: msg( with a non-literal (${m[1]}…)`);
    for (const m of src.matchAll(/\btrn\(\s*[^,()]+(?:\([^()]*\))?[^,()]*,\s*([^\s"])/g)) assert.fail(`${short}: trn( with a non-literal form (${m[1]}…)`);
  }
  return out;
}

test("every source string has a Polish translation", () => {
  const missing = new Set<string>();
  for (const u of uses()) {
    const e = pl[u.key];
    if (e === undefined) {
      missing.add(`${u.file}: ${JSON.stringify(u.key)}`);
      continue;
    }
    if (u.plural !== undefined) {
      assert.ok(typeof e === "object" && e.one && e.few && e.many, `${u.file}: ${JSON.stringify(u.key)} needs one, few and many in Polish`);
      const want = [...new Set([...holes(u.key), ...holes(u.plural)])].sort();
      for (const form of Object.values(e)) assert.deepEqual(holes(form!), want, `${u.file}: placeholders of ${JSON.stringify(form)}`);
    } else {
      assert.equal(typeof e, "string", `${u.file}: ${JSON.stringify(u.key)} is not a plural`);
      assert.deepEqual(holes(e as string), holes(u.key), `${u.file}: placeholders of ${JSON.stringify(e)}`);
    }
  }
  assert.deepEqual([...missing], []);
});

test("the dictionary has nothing the code does not use", () => {
  const used = new Set(uses().map((u) => u.key));
  assert.deepEqual(Object.keys(pl).filter((k) => !used.has(k)), []);
});

test("the parts agree", () => {
  const seen = new Map<string, [string, unknown]>();
  for (const [part, dict] of Object.entries(PARTS)) {
    for (const [k, v] of Object.entries(dict)) {
      const had = seen.get(k);
      if (had) assert.deepEqual(v, had[1], `${JSON.stringify(k)} differs between ${had[0]} and ${part}`);
      seen.set(k, [part, v]);
    }
  }
});
