// Countries by mobile country code (MCC, ITU-T E.212), as GSM, LTE and TETRA cells announce them, and the region
// each one belongs to for eter's purposes (which APRS channel, TV raster and band plan apply).
import type { RegionId } from "./region.ts";

const COUNTRIES: Record<number, string> = {
  202: "Grecja", 204: "Holandia", 206: "Belgia", 208: "Francja", 212: "Monako", 213: "Andora", 214: "Hiszpania",
  216: "Węgry", 218: "Bośnia i Hercegowina", 219: "Chorwacja", 220: "Serbia", 221: "Kosowo", 222: "Włochy",
  225: "Watykan", 226: "Rumunia", 228: "Szwajcaria", 230: "Czechy", 231: "Słowacja", 232: "Austria",
  234: "Wielka Brytania", 235: "Wielka Brytania", 238: "Dania", 240: "Szwecja", 242: "Norwegia", 244: "Finlandia",
  246: "Litwa", 247: "Łotwa", 248: "Estonia", 250: "Rosja", 255: "Ukraina", 257: "Białoruś", 259: "Mołdawia",
  260: "Polska", 262: "Niemcy", 266: "Gibraltar", 268: "Portugalia", 270: "Luksemburg", 272: "Irlandia",
  274: "Islandia", 276: "Albania", 278: "Malta", 280: "Cypr", 282: "Gruzja", 283: "Armenia", 284: "Bułgaria",
  286: "Turcja", 288: "Wyspy Owcze", 290: "Grenlandia", 292: "San Marino", 293: "Słowenia",
  294: "Macedonia Północna", 295: "Liechtenstein", 297: "Czarnogóra",
  302: "Kanada", 308: "Saint-Pierre i Miquelon", 310: "USA", 311: "USA", 312: "USA", 313: "USA", 314: "USA",
  315: "USA", 316: "USA", 330: "Portoryko", 334: "Meksyk", 338: "Jamajka", 340: "Antyle Francuskie",
  342: "Barbados", 350: "Bermudy", 368: "Kuba", 370: "Dominikana", 372: "Haiti", 374: "Trynidad i Tobago",
  400: "Azerbejdżan", 401: "Kazachstan", 402: "Bhutan", 404: "Indie", 405: "Indie", 406: "Indie",
  410: "Pakistan", 412: "Afganistan", 413: "Sri Lanka", 414: "Mjanma", 415: "Liban", 416: "Jordania",
  417: "Syria", 418: "Irak", 419: "Kuwejt", 420: "Arabia Saudyjska", 421: "Jemen", 422: "Oman",
  424: "Zjednoczone Emiraty Arabskie", 425: "Izrael", 426: "Bahrajn", 427: "Katar", 428: "Mongolia",
  429: "Nepal", 432: "Iran", 434: "Uzbekistan", 436: "Tadżykistan", 437: "Kirgistan", 438: "Turkmenistan",
  440: "Japonia", 441: "Japonia", 450: "Korea Południowa", 452: "Wietnam", 454: "Hongkong", 455: "Makau",
  456: "Kambodża", 457: "Laos", 460: "Chiny", 466: "Tajwan", 470: "Bangladesz", 472: "Malediwy",
  502: "Malezja", 505: "Australia", 510: "Indonezja", 514: "Timor Wschodni", 515: "Filipiny", 520: "Tajlandia",
  525: "Singapur", 528: "Brunei", 530: "Nowa Zelandia", 537: "Papua-Nowa Gwinea", 542: "Fidżi",
  602: "Egipt", 603: "Algieria", 604: "Maroko", 605: "Tunezja", 606: "Libia", 608: "Senegal",
  612: "Wybrzeże Kości Słoniowej", 620: "Ghana", 621: "Nigeria", 624: "Kamerun", 630: "DR Konga", 636: "Etiopia",
  639: "Kenia", 640: "Tanzania", 641: "Uganda", 643: "Mozambik", 645: "Zambia", 648: "Zimbabwe", 649: "Namibia",
  652: "Botswana", 655: "RPA",
  702: "Belize", 704: "Gwatemala", 706: "Salwador", 708: "Honduras", 710: "Nikaragua", 712: "Kostaryka",
  714: "Panama", 716: "Peru", 722: "Argentyna", 724: "Brazylia", 730: "Chile", 732: "Kolumbia", 734: "Wenezuela",
  736: "Boliwia", 738: "Gujana", 740: "Ekwador", 744: "Paragwaj", 746: "Surinam", 748: "Urugwaj",
};

export function country(mcc: number): string {
  return COUNTRIES[mcc] ?? `kraj ${mcc}`;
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
