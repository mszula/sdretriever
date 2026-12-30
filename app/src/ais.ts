// Ships heard in a visit over AIS (dsp/src/ais.rs): where they are, where they go, and what they say of themselves.
// Recognition and the monitor add to the same list. AIS is a public system: ships send it for everybody around.
import { locale, tr } from "./i18n.ts";
import type { AisMessage, AisSummary } from "./radio/protocol.ts";

/** Halfway between the two AIS channels (161.975 and 162.025 MHz), the same all over the world. */
export const AIS_HZ = 162e6;

/** A ship, a shore station or a buoy; times in ms since the epoch. */
export type AisSaved = AisMessage & { messages: number; first: number; last: number; trail: [number, number][] };
export type AisHeard = { messages: number; ships: AisSaved[] };

/** The most stations a visit keeps: the ones heard last. */
const KEEP = 500;
const TRAIL = 200;

const place = ["lat", "lon", "speed_kn", "course", "heading"] as const;

/** A stream's stations (it began at `startedAt`) on top of what was heard before it. What a station did not say now
 *  keeps its old value, but its place, speed and course come together. */
export function mergeAis(old: AisHeard | undefined, now: AisSummary, startedAt: number): AisHeard {
  const by = new Map((old?.ships ?? []).map((s) => [s.mmsi, s]));
  for (const { last, messages, first_s, last_s, trail } of now.ships) {
    const b = by.get(last.mmsi);
    const moved = last.lat !== null;
    const said = Object.fromEntries(Object.entries(last).filter(([k, v]) => v !== null || (moved && (place as readonly string[]).includes(k)))) as AisMessage;
    by.set(last.mmsi, {
      ...(b ?? last),
      ...said,
      messages: (b?.messages ?? 0) + messages,
      first: b?.first ?? startedAt + first_s * 1000,
      last: Math.max(b?.last ?? 0, startedAt + last_s * 1000),
      trail: [...(b?.trail ?? []), ...trail].slice(-TRAIL),
    });
  }
  const ships = [...by.values()].sort((a, b) => b.last - a.last).slice(0, KEEP);
  return { messages: (old?.messages ?? 0) + now.messages, ships };
}

// Maritime identification digits (ITU): the country in the middle of every MMSI.
const MIDS =
  "201AL 202AD 203AT 204PT 205BE 206BY 207BG 208VA 209CY 210CY 211DE 212CY 213GE 214MD 215MT 216AM 218DE 219DK 220DK 224ES 225ES 226FR 227FR 228FR " +
  "229MT 230FI 231FO 232GB 233GB 234GB 235GB 236GI 237GR 238HR 239GR 240GR 241GR 242MA 243HU 244NL 245NL 246NL 247IT 248MT 249MT 250IE 251IS 252LI " +
  "253LU 254MC 255PT 256MT 257NO 258NO 259NO 261PL 262ME 263PT 264RO 265SE 266SE 267SK 268SM 269CH 270CZ 271TR 272UA 273RU 274MK 275LV 276EE 277LT " +
  "278SI 279RS 301AI 303US 304AG 305AG 306CW 307AW 308BS 309BS 310BM 311BS 312BZ 314BB 316CA 319KY 321CR 323CU 325DM 327DO 329GP 330GD 331GL 332GT " +
  "334HN 336HT 338US 339JM 341KN 343LC 345MX 347MQ 348MS 350NI 351PA 352PA 353PA 354PA 355PA 356PA 357PA 358PR 359SV 361PM 362TT 364TC 366US 367US " +
  "368US 369US 370PA 371PA 372PA 373PA 374PA 375VC 376VC 377VC 378VG 379VI 401AF 403SA 405BD 408BH 410BT 412CN 413CN 414CN 416TW 417LK 419IN 422IR " +
  "423AZ 425IQ 428IL 431JP 432JP 434TM 436KZ 437UZ 438JO 440KR 441KR 443PS 445KP 447KW 450LB 451KG 453MO 455MV 457MN 459NP 461OM 463PK 466QA 468SY " +
  "470AE 471AE 472TJ 473YE 475YE 477HK 478BA 501TF 503AU 506MM 508BN 510FM 511PW 512NZ 514KH 515KH 516CX 518CK 520FJ 523CC 525ID 529KI 531LA 533MY " +
  "536MP 538MH 540NC 542NU 544NR 546PF 548PH 550TL 553PG 555PN 557SB 559AS 561WS 563SG 564SG 565SG 566SG 567TH 570TO 572TV 574VN 576VU 577VU 578WF " +
  "601ZA 603AO 605DZ 607TF 608SH 609BI 610BJ 611BW 612CF 613CM 615CG 616KM 617CV 618TF 619CI 620KM 621DJ 622EG 624ET 625ER 626GA 627GH 629GM 630GW " +
  "631GQ 632GN 633BF 634KE 635TF 636LR 637LR 638SS 642LY 644LS 645MU 647MG 649ML 650MZ 654MR 655MW 656NE 657NG 659NA 660RE 661RW 662SD 663SN 664SC " +
  "665SH 666SO 667SL 668ST 669SZ 670TD 671TG 672TN 674TZ 675UG 676CD 677TZ 678ZM 679ZW 701AR 710BR 720BO 725CL 730CO 735EC 740FK 745GF 750GY 755PY " +
  "760PE 765SR 770UY 775VE";
const COUNTRY = new Map(MIDS.split(" ").map((x) => [x.slice(0, 3), x.slice(3)]));

/** An MMSI as it is written: nine digits. */
export const mmsiText = (mmsi: number) => String(mmsi).padStart(9, "0");

/** ISO code of the flag: after 00 for a shore station, 99 for a buoy, 98 for a ship's boat, 111 for an aircraft. */
export function flagOf(mmsi: number): string | null {
  const t = mmsiText(mmsi);
  const at = t.startsWith("111") ? 3 : t.startsWith("00") || t.startsWith("98") || t.startsWith("99") ? 2 : t.startsWith("0") ? 1 : 0;
  return COUNTRY.get(t.slice(at, at + 3)) ?? null;
}

const called = (iso: string | null | undefined) => iso ? new Intl.DisplayNames([locale()], { type: "region" }).of(iso) ?? iso : null;

export const flagName = (mmsi: number): string | null => called(flagOf(mmsi));

/** The country of three digits, as they stand in an MMSI: its name, and its ISO code. */
export const countryOfMid = (mid: number): string | null => called(isoOfMid(mid));
export const isoOfMid = (mid: number): string | undefined => COUNTRY.get(String(mid));

/** Search and rescue beacons: a transponder in a life raft, on a person overboard, on a sinking ship. */
export const isBeacon = (s: AisMessage) => /^97[024]/.test(mmsiText(s.mmsi));

export const shipName = (s: AisMessage): string => s.name || mmsiText(s.mmsi);

/** What it is, in words. */
export function shipKind(s: AisMessage): string {
  const beacon = isBeacon(s) && mmsiText(s.mmsi).slice(0, 3);
  if (beacon === "970") return tr("rescue transponder (AIS-SART)");
  if (beacon === "972") return tr("man overboard beacon (MOB)");
  if (beacon === "974") return tr("ship's beacon (EPIRB)");
  if (s.kind === "base") return tr("shore station");
  if (s.kind === "aton") return tr("navigation mark");
  if (s.kind === "sar") return tr("rescue aircraft");
  const t = s.ship_type ?? 0;
  if (t === 30) return tr("fishing boat");
  if (t === 31 || t === 32 || t === 52) return tr("tug");
  if (t === 33) return tr("dredger");
  if (t === 34) return tr("diving vessel");
  if (t === 35) return tr("naval vessel");
  if (t === 36) return tr("sailing boat");
  if (t === 37) return tr("pleasure craft");
  if (t >= 40 && t < 50) return tr("high-speed craft");
  if (t === 50) return tr("pilot boat");
  if (t === 51) return tr("rescue vessel");
  if (t === 55) return tr("patrol vessel");
  if (t >= 60 && t < 70) return tr("passenger ship");
  if (t >= 70 && t < 80) return tr("cargo ship");
  if (t >= 80 && t < 90) return tr("tanker");
  return s.kind === "B" ? tr("small craft") : tr("ship");
}

/** Navigational status, where it says more than the speed does. */
export function shipStatus(s: AisMessage): string | null {
  switch (s.status) {
    case 1:
      return tr("at anchor");
    case 2:
      return tr("not under command");
    case 3:
      return tr("restricted in manoeuvring");
    case 4:
      return tr("constrained by its draught");
    case 5:
      return tr("moored");
    case 6:
      return tr("aground");
    case 7:
      return tr("fishing");
    case 8:
      return tr("under sail");
    // these two only the rescue beacons send
    case 14:
      return tr("alert");
    case 15:
      return isBeacon(s) ? tr("self-test") : null;
    default:
      return null;
  }
}

export const shipMoves = (s: AisMessage) => (s.speed_kn ?? 0) >= 0.5 && s.course !== null;
