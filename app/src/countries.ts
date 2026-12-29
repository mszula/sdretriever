// Countries by mobile country code (MCC, ITU-T E.212), as GSM, LTE and TETRA cells announce them, and the region
// each one belongs to for SDRetriever's purposes (which APRS channel, TV raster and band plan apply).
import { locale, tr } from "./i18n.ts";
import type { RegionId } from "./region.ts";

/** ISO 3166-1 alpha-2 code of each country's MCC; its name comes from Intl in the interface language. */
const ISO: Record<number, string> = {
  202: "GR", 204: "NL", 206: "BE", 208: "FR", 212: "MC", 213: "AD", 214: "ES", 216: "HU", 218: "BA", 219: "HR",
  220: "RS", 221: "XK", 222: "IT", 225: "VA", 226: "RO", 228: "CH", 230: "CZ", 231: "SK", 232: "AT", 234: "GB",
  235: "GB", 238: "DK", 240: "SE", 242: "NO", 244: "FI", 246: "LT", 247: "LV", 248: "EE", 250: "RU", 255: "UA",
  257: "BY", 259: "MD", 260: "PL", 262: "DE", 266: "GI", 268: "PT", 270: "LU", 272: "IE", 274: "IS", 276: "AL",
  278: "MT", 280: "CY", 282: "GE", 283: "AM", 284: "BG", 286: "TR", 288: "FO", 290: "GL", 292: "SM", 293: "SI",
  294: "MK", 295: "LI", 297: "ME",
  302: "CA", 308: "PM", 310: "US", 311: "US", 312: "US", 313: "US", 314: "US", 315: "US", 316: "US", 330: "PR",
  334: "MX", 338: "JM", 340: "GP", 342: "BB", 350: "BM", 368: "CU", 370: "DO", 372: "HT", 374: "TT",
  400: "AZ", 401: "KZ", 402: "BT", 404: "IN", 405: "IN", 406: "IN", 410: "PK", 412: "AF", 413: "LK", 414: "MM",
  415: "LB", 416: "JO", 417: "SY", 418: "IQ", 419: "KW", 420: "SA", 421: "YE", 422: "OM", 424: "AE", 425: "IL",
  426: "BH", 427: "QA", 428: "MN", 429: "NP", 432: "IR", 434: "UZ", 436: "TJ", 437: "KG", 438: "TM", 440: "JP",
  441: "JP", 450: "KR", 452: "VN", 454: "HK", 455: "MO", 456: "KH", 457: "LA", 460: "CN", 466: "TW", 470: "BD",
  472: "MV",
  502: "MY", 505: "AU", 510: "ID", 514: "TL", 515: "PH", 520: "TH", 525: "SG", 528: "BN", 530: "NZ", 537: "PG",
  542: "FJ",
  602: "EG", 603: "DZ", 604: "MA", 605: "TN", 606: "LY", 608: "SN", 612: "CI", 620: "GH", 621: "NG", 624: "CM",
  630: "CD", 636: "ET", 639: "KE", 640: "TZ", 641: "UG", 643: "MZ", 645: "ZM", 648: "ZW", 649: "NA", 652: "BW",
  655: "ZA",
  702: "BZ", 704: "GT", 706: "SV", 708: "HN", 710: "NI", 712: "CR", 714: "PA", 716: "PE", 722: "AR", 724: "BR",
  730: "CL", 732: "CO", 734: "VE", 736: "BO", 738: "GY", 740: "EC", 744: "PY", 746: "SR", 748: "UY",
};

let names: { locale: string; of: Intl.DisplayNames } | null = null;

/** The name of a country with this ISO code in the interface language. */
export function regionName(iso: string): string {
  if (names?.locale !== locale()) names = { locale: locale(), of: new Intl.DisplayNames([locale()], { type: "region" }) };
  return names.of.of(iso) ?? iso;
}

/** The country's name in the interface language, or "country 901" for a code not in the table. */
export function country(mcc: number): string {
  const code = ISO[mcc];
  return code ? regionName(code) : tr("country {mcc}", { mcc });
}

/** The region of a network's country. ITU Region 1 (Europe, Africa, the Middle East, Russia and Central Asia)
 *  shares one plan here; the Americas and Asia split by what differs between their countries. */
export function regionOfMcc(mcc: number): RegionId | null {
  if (mcc === 724) return "brazil";
  if (mcc === 440 || mcc === 441) return "japan";
  if (mcc === 460 || mcc === 454 || mcc === 455) return "china";
  if (mcc === 466) return "taiwan";
  if (mcc === 505) return "australia";
  if (mcc === 530) return "new_zealand";
  if (mcc === 450) return "korea";
  if (mcc >= 200 && mcc < 300) return "europe";
  if (mcc >= 600 && mcc < 700) return "europe";
  // the Middle East and Central Asia are in ITU Region 1
  if ([400, 401, 415, 416, 417, 418, 419, 420, 421, 422, 424, 425, 426, 427, 430, 431, 432, 434, 436, 437, 438].includes(mcc)) return "europe";
  if (mcc >= 300 && mcc < 400) return "north_america";
  if (mcc >= 700 && mcc < 800) return "latin_america";
  if (mcc >= 400 && mcc < 600) return "asia";
  return null;
}
