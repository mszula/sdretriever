// The signatures that ships on Europe's inland waterways put after what they say on VHF (dsp/src/atis.rs, ATIS): ten digits
// that stand for a call sign, or for an MMSI.
import { countryOfMid, isoOfMid, mmsiText, type AisHeard } from "./ais.ts";

/** The first letter of a country's call signs, by which letters may come second: the signature has only the second. */
const FIRST: Record<string, [first: string, second: RegExp][]> = {
  AT: [["O", /E/]], BE: [["O", /[N-T]/]], BG: [["L", /Z/]], CH: [["H", /[BE]/]], CZ: [["O", /[KL]/]], DE: [["D", /[A-R]/]], FR: [["F", /[A-Z]/]],
  HR: [["9", /A/]], HU: [["H", /[AG]/]], LU: [["L", /X/]], MD: [["E", /R/]], ME: [["4", /O/]], NL: [["P", /[A-I]/]], PL: [["S", /[N-R]/], ["H", /F/]],
  RO: [["Y", /[O-R]/]], RS: [["Y", /[TU]/]], SK: [["O", /M/]], UA: [["E", /[MNO]/], ["U", /[R-Z]/]],
};

export type Signed = { call: string | null; mmsi: number | null; country: string | null };

export function readSignature(id: string): Signed {
  const mid = Number(id.slice(1, 4));
  const letter = Number(id.slice(4, 6));
  const second = letter >= 1 && letter <= 26 ? String.fromCharCode(64 + letter) : null;
  const first = second && FIRST[isoOfMid(mid) ?? ""]?.find(([, may]) => may.test(second))?.[0];
  const call = first ? `${first}${second}${id.slice(6)}` : null;
  return { call, mmsi: second ? null : Number(id.slice(1)), country: countryOfMid(mid) };
}

/** The ship's name, when AIS has told it; else its call sign, its MMSI or the digits as they came. */
export function signedName(id: string, ais: AisHeard | null | undefined): string {
  const { call, mmsi } = readSignature(id);
  const known = ais?.ships.find((s) => (mmsi !== null ? s.mmsi === mmsi : !!call && s.callsign?.replace(/\s/g, "") === call));
  return known?.name || call || (mmsi === null ? `ATIS ${id}` : mmsiText(mmsi));
}
