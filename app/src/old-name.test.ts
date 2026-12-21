import assert from "node:assert/strict";
import { test } from "node:test";

import { moveSettings } from "./old-name.ts";

function storage(init: Record<string, string>): Storage & { all(): Record<string, string> } {
  const m = new Map(Object.entries(init));
  return {
    get length() {
      return m.size;
    },
    key: (i) => [...m.keys()][i] ?? null,
    getItem: (k) => m.get(k) ?? null,
    setItem: (k, v) => void m.set(k, v),
    removeItem: (k) => void m.delete(k),
    clear: () => m.clear(),
    all: () => Object.fromEntries(m),
  };
}

test("settings saved under the old name move to the new one", () => {
  const s = storage({ "eter.lang": "pl", "eter.volume": "0.4", "eterx.lang": "de", other: "1" });
  moveSettings(s);
  assert.deepEqual(s.all(), { "eterx.lang": "de", other: "1", "sdretriever.lang": "pl", "sdretriever.volume": "0.4" });
});

test("a setting made under the new name wins over the old one", () => {
  const s = storage({ "eter.lang": "pl", "sdretriever.lang": "en" });
  moveSettings(s);
  assert.deepEqual(s.all(), { "sdretriever.lang": "en" });
});

test("a setting removed later does not come back", () => {
  const s = storage({ "eter.visit": "5" });
  moveSettings(s);
  s.removeItem("sdretriever.visit");
  moveSettings(s);
  assert.deepEqual(s.all(), {});
});
