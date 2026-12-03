// Mobile networks by country and network code (MCC-MNC), as GSM's System Information names them.
import { country } from "./tetra.ts";

const OPERATORS: Record<string, string> = {
  "260-01": "Plus",
  "260-02": "T-Mobile",
  "260-03": "Orange",
  "260-06": "Play",
  "260-15": "Aero2",
  "260-16": "Aero2",
  "260-17": "Aero2",
  "260-34": "NetWorkS! (wspólna sieć T-Mobile i Orange)",
};

/** "Orange (260-03)", or the country and codes for a network not in the table. */
export function operatorName(mcc: string, mnc: string): string {
  const name = OPERATORS[`${mcc}-${mnc}`];
  return name ? `${name} (${mcc}-${mnc})` : `sieć ${mcc}-${mnc}, ${country(Number(mcc))}`;
}

/** Downlink frequency of a GSM channel (ARFCN) in the 900 and 1800 MHz bands. */
export function arfcnHz(n: number): number | null {
  if (n >= 1 && n <= 124) return 935.2e6 + 0.2e6 * (n - 1);
  if (n === 0) return 935e6;
  if (n >= 975 && n <= 1023) return 925.2e6 + 0.2e6 * (n - 975);
  if (n >= 512 && n <= 885) return 1805.2e6 + 0.2e6 * (n - 512);
  return null;
}

/** Channel width of an LTE carrier from the resource blocks in its MIB, MHz. */
export function lteWidthMhz(nRb: number): number {
  return ({ 6: 1.4, 15: 3, 25: 5, 50: 10, 75: 15, 100: 20 } as Record<number, number>)[nRb] ?? nRb * 0.2;
}
