// node --experimental-strip-types --test src/i18n.test.ts
// Every English source string in the code has a translation in each language, with the same placeholders, plural
// strings have all the forms the language needs, and nothing in the dictionaries is left over.
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { type Dict, LANGS, pickLang } from "./i18n.ts";

const ROOT = new URL(".", import.meta.url).pathname;

const DICTS: { id: string; name: string; dict: Dict; PARTS: Record<string, Dict> }[] = [];
for (const { id } of LANGS) {
  if (id === "en") continue;
  const name = new Intl.DisplayNames("en", { type: "language" }).of(id)!;
  DICTS.push({ id, name, ...(await import(`./locales/${id}/index.ts`)) });
}

/** The plural forms a language uses for whole numbers up to 200 ("many" in Spanish is only for millions). */
function forms(id: string): Intl.LDMLPluralRule[] {
  const rules = new Intl.PluralRules(id);
  return [...new Set(Array.from({ length: 201 }, (_, n) => rules.select(n)))];
}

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

const USES = uses();

for (const { id, name, dict, PARTS } of DICTS) {
  test(`every source string has a translation: ${name}`, () => {
    const need = forms(id);
    const missing = new Set<string>();
    for (const u of USES) {
      const e = dict[u.key];
      if (e === undefined) {
        missing.add(`${u.file}: ${JSON.stringify(u.key)}`);
        continue;
      }
      if (u.plural !== undefined) {
        assert.ok(typeof e === "object" && need.every((f) => e[f]), `${u.file}: ${JSON.stringify(u.key)} needs ${need.join(", ")} in ${name}`);
        const want = [...new Set([...holes(u.key), ...holes(u.plural)])].sort();
        for (const form of Object.values(e)) assert.deepEqual(holes(form!), want, `${u.file}: placeholders of ${JSON.stringify(form)}`);
      } else {
        assert.equal(typeof e, "string", `${u.file}: ${JSON.stringify(u.key)} is not a plural`);
        assert.deepEqual(holes(e as string), holes(u.key), `${u.file}: placeholders of ${JSON.stringify(e)}`);
      }
    }
    assert.deepEqual([...missing], []);
  });

  test(`the dictionary has nothing the code does not use: ${name}`, () => {
    const used = new Set(USES.map((u) => u.key));
    assert.deepEqual(Object.keys(dict).filter((k) => !used.has(k)), []);
  });

  test(`the parts agree: ${name}`, () => {
    const seen = new Map<string, [string, unknown]>();
    for (const [part, entries] of Object.entries(PARTS)) {
      for (const [k, v] of Object.entries(entries)) {
        const had = seen.get(k);
        if (had) assert.deepEqual(v, had[1], `${JSON.stringify(k)} differs between ${had[0]} and ${part}`);
        seen.set(k, [part, v]);
      }
    }
  });
}

test("the browser's languages pick the first one the interface has", () => {
  assert.equal(pickLang(["de-AT", "en"]), "de");
  assert.equal(pickLang(["ja", "pt-PT", "en-US"]), "pt-BR");
  assert.equal(pickLang(["en-US", "pl"]), "en");
  assert.equal(pickLang(["ja"]), "en");
  assert.equal(pickLang([]), "en");
});
