// The country of a call sign, by the series that the ITU gives to its members (Radio Regulations, Appendix 42). What a
// country does within its series is its own matter, so there are no regions of a country and few of its islands here.
import { regionName } from "./countries.ts";

/** From one beginning of a call sign to another, and the ISO code. Letters come before digits, as in the Regulations.
 *  Two characters, one where all that begin with it are one country's, or three where two countries share. */
const SERIES = `
AA-AL:US AM-AO:ES AP-AS:PK AT-AW:IN AX:AU AY-AZ:AR A2:BW A3:TO A4:OM A5:BT A6:AE A7:QA A8:LR A9:BH
B:CN BM-BQ:TW BU-BX:TW
CA-CE:CL CF-CK:CA CL-CM:CU CN:MA CO:CU CP:BO CQ-CU:PT CV-CX:UY CY-CZ:CA C2:NR C3:AD C4:CY C5:GM C6:BS C8-C9:MZ
DA-DR:DE DS-DT:KR DU-DZ:PH D2-D3:AO D4:CV D5:LR D6:KM D7-D9:KR
EA-EH:ES EI-EJ:IE EK:AM EL:LR EM-EO:UA EP-EQ:IR ER:MD ES:EE ET:ET EU-EW:BY EX:KG EY:TJ EZ:TM E2:TH E3:ER E4:PS E5:CK E6:NU E7:BA
F:FR G:GB
HA:HU HB:CH HB0:LI HC-HD:EC HE:CH HF:PL HG:HU HH:HT HI:DO HJ-HK:CO HL:KR HM:KP HN:IQ HO-HP:PA HQ-HR:HN HS:TH HT:NI HU:SV HV:VA HW-HY:FR HZ:SA
H2:CY H3:PA H4:SB H6-H7:NI H8-H9:PA
I:IT
JA-JS:JP JT-JV:MN JW-JX:NO JY:JO JZ:ID J2:DJ J3:GD J4:GR J5:GW J6:LC J7:DM J8:VC
K:US
LA-LN:NO LO-LW:AR LX:LU LY:LT LZ:BG L2-L9:AR
M:GB N:US
OA-OC:PE OD:LB OE:AT OF-OJ:FI OK-OL:CZ OM:SK ON-OT:BE OU-OZ:DK OX:GL OY:FO
PA-PI:NL PJ:BQ PJ2:CW PJ7:SX PK-PO:ID PP-PY:BR PZ:SR P2:PG P3:CY P4:AW P5-P9:KP
R:RU
SA-SM:SE SN-SR:PL SSA-SSM:EG SSN-SSZ:SD ST:SD SU:EG SV-SZ:GR S2-S3:BD S5:SI S6:SG S7:SC S8:ZA S9:ST
TA-TC:TR TD:GT TE:CR TF:IS TG:GT TH:FR TI:CR TJ:CM TK:FR TL:CF TM:FR TN:CG TO-TQ:FR TR:GA TS:TN TT:TD TU:CI TV-TX:FR TY:BJ TZ:ML
T2:TV T3:KI T4:CU T5:SO T6:AF T7:SM T8:PW
UA-UI:RU UJ-UM:UZ UN-UQ:KZ UR-UZ:UA
VA-VG:CA VH-VN:AU VO:CA VP-VQ:GB VR:HK VS:GB VT-VW:IN VX-VY:CA VZ:AU V2:AG V3:BZ V4:KN V5:NA V6:FM V7:MH V8:BN
W:US
XA-XI:MX XJ-XO:CA XP:DK XQ-XR:CL XS:CN XT:BF XU:KH XV:VN XW:LA XX:MO XY-XZ:MM
YA:AF YB-YH:ID YI:IQ YJ:VU YK:SY YL:LV YM:TR YN:NI YO-YR:RO YS:SV YT-YU:RS YV-YY:VE Y2-Y9:DE
ZA:AL ZB-ZJ:GB ZK-ZM:NZ ZN-ZO:GB ZP:PY ZQ:GB ZR-ZU:ZA ZV-ZZ:BR Z2:ZW Z3:MK Z8:SS
2:GB
3A:MC 3B:MU 3C:GQ 3DA-3DM:SZ 3DN-3DZ:FJ 3D2:FJ 3E-3F:PA 3G:CL 3H-3U:CN 3V:TN 3W:VN 3X:GN 3Y:NO 3Z:PL
4A-4C:MX 4D-4I:PH 4J-4K:AZ 4L:GE 4M:VE 4O:ME 4P-4S:LK 4T:PE 4V:HT 4W:TL 4X:IL 4Z:IL
5A:LY 5B:CY 5C-5G:MA 5H-5I:TZ 5J-5K:CO 5L-5M:LR 5N-5O:NG 5P-5Q:DK 5R-5S:MG 5T:MR 5U:NE 5V:TG 5W:WS 5X:UG 5Y-5Z:KE
6A-6B:EG 6C:SY 6D-6J:MX 6K-6N:KR 6O:SO 6P-6S:PK 6T-6U:SD 6V-6W:SN 6X:MG 6Y:JM 6Z:LR
7A-7I:ID 7J-7N:JP 7O:YE 7P:LS 7Q:MW 7R:DZ 7S:SE 7T-7Y:DZ 7Z:SA
8A-8I:ID 8J-8N:JP 8O:BW 8P:BB 8Q:MV 8R:GY 8S:SE 8T-8Y:IN 8Z:SA
9A:HR 9B-9D:IR 9E-9F:ET 9G:GH 9H:MT 9I-9J:ZM 9K:KW 9L:SL 9M:MY 9N:NP 9O-9T:CD 9U:BI 9V:SG 9W:MY 9X:RW 9Y-9Z:TT
`;

const ORDER = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const place = (s: string) => [...s].reduce((n, c) => n * 36 + ORDER.indexOf(c), 0);

const RANGES = SERIES.trim().split(/\s+/).map((r) => {
  const [range, iso] = r.split(":");
  const [lo, hi = lo] = range.split("-");
  return { chars: lo.length, lo: place(lo), hi: place(hi), iso };
});

/** The part of a call sign that says where its station is: "PJ4" of PJ4/K1ABC, "VK2" of K1ABC/VK2, all of K1ABC/P. None
 *  at sea or in the air. */
function whereabouts(call: string): string | null {
  const parts = call.toUpperCase().split("/");
  if (parts.includes("MM") || parts.includes("AM")) return null;
  const own = parts.reduce((a, b) => (b.length > a.length ? b : a));
  const before = parts[parts.indexOf(own) - 1];
  const after = parts[parts.indexOf(own) + 1];
  if (before && /[A-Z]/.test(before)) return before;
  return after && /^(?=.*[A-Z])[A-Z0-9]{1,2}\d$/.test(after) ? after : own;
}

/** ISO 3166-1 code of the country that a call sign belongs to, as far as its beginning says; null for none. */
export function callCountry(call: string): string | null {
  const at = whereabouts(call);
  if (!at) return null;
  for (const chars of [3, 2, 1]) {
    if (at.length < chars) continue;
    const n = place(at.slice(0, chars));
    const found = RANGES.findLast((r) => r.chars === chars && r.lo <= n && n <= r.hi);
    if (found) return found.iso;
  }
  return null;
}

export const callCountryName = (call: string): string | null => {
  const iso = callCountry(call);
  return iso && regionName(iso);
};
