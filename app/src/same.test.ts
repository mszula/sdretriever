// node --experimental-strip-types --test src/same.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { clock } from "./i18n.ts";
import type { SameAlert } from "./radio/protocol.ts";
import { endsAt, isDrill, sameKey, sameText } from "./same.ts";

const alert = (a: Partial<SameAlert>): SameAlert => ({
  originator: "WXR", event: "TOR", places: ["040109", "040027", "140027"], minutes: 45, day: 159, hour: 12, minute: 0, station: "KXYZ/NWS", ...a,
});
const NOW = Date.UTC(2026, 5, 8, 12, 1);

test("a warning in words: what, where, until when", () => {
  const until = `until ${clock(Date.UTC(2026, 5, 8, 12, 45))}`;
  assert.equal(sameText(alert({}), NOW), `Tornado: warning, 2 counties in Oklahoma, ${until}`);
  assert.equal(sameText(alert({ event: "SVA", places: ["048000", "005001"] }), NOW), `Severe thunderstorm: watch, Texas, 1 county in Arkansas, ${until}`);
  assert.equal(sameText(alert({ event: "EVI", places: ["000000"] }), NOW), `Evacuate now, the whole country, ${until}`);
  // a code nobody has explained yet stays a code, and another country's places are only counted
  assert.equal(sameText(alert({ event: "XYZ", places: ["064200"], station: "CXYZ/EC" }), NOW), `XYZ, 1 area, ${until}`);
});

test("the year is the one that puts an alert closest to now", () => {
  const newYear = Date.UTC(2027, 0, 1, 0, 10);
  assert.equal(endsAt(alert({ day: 365, hour: 23, minute: 50, minutes: 30 }), newYear), Date.UTC(2027, 0, 1, 0, 20));
  assert.equal(endsAt(alert({ day: 1, hour: 0, minute: 5, minutes: 15 }), Date.UTC(2026, 11, 31, 23, 59)), Date.UTC(2027, 0, 1, 0, 20));
});

test("the weekly test is a drill, and the same alert has the same key", () => {
  assert.ok(isDrill(alert({ event: "RWT" })) && !isDrill(alert({})));
  assert.equal(sameKey(alert({})), sameKey(alert({ station: "KABC/FM" })));
});
