// Wi-Fi networks in words: security, standards, the BSSID's kind.
import { tr } from "./i18n.ts";
import type { WifiNetwork } from "./radio/protocol.ts";

const SECURITY: Record<string, string> = {
  get open() { return tr("open"); },
  get owe() { return tr("open, encrypted (OWE)"); },
  get wep() { return tr("WEP, outdated"); },
  get wpa() { return tr("WPA, outdated"); },
  wpa2: "WPA2",
  wpa3: "WPA3",
  "wpa2/wpa3": "WPA2/WPA3",
  "wpa2-enterprise": "WPA2 Enterprise",
  "wpa3-enterprise": "WPA3 Enterprise",
};

export const securityLabel = (s: string): string => SECURITY[s] ?? s;

const GENERATION: Record<string, string> = { n: "Wi-Fi 4", ac: "Wi-Fi 5", ax: "Wi-Fi 6", be: "Wi-Fi 7" };

/** "802.11b/g/n (Wi-Fi 4)": the standards the beacon advertises, with the newest one's marketing name. */
export function standardsLabel(st: string[]): string {
  if (!st.length) return "802.11b";
  const gen = [...st].reverse().map((s) => GENERATION[s]).find(Boolean);
  return `802.11${st.join("/")}${gen ? ` (${gen})` : ""}`;
}

export const ssidLabel = (n: Pick<WifiNetwork, "ssid">): string => n.ssid ?? tr("hidden network");

/** The network to name a signal by: the strongest one that shows its name. */
export function mainNetwork<T extends WifiNetwork>(networks: T[]): T | undefined {
  return [...networks].sort((a, b) => Number(b.ssid !== null) - Number(a.ssid !== null) || b.level_db - a.level_db)[0];
}
