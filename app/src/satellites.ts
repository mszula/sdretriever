// The satellites of 137 MHz (dsp/src/meteor.rs, orbcomm.rs): a pass lasts a few minutes, and what each capture read
// adds to what earlier ones did.
import type { MeteorReport, OrbcommReport } from "./radio/protocol.ts";

export type MeteorHeard = MeteorReport & { at: number };
export type OrbcommHeard = OrbcommReport & { at: number };

const union = <T extends number>(a: T[] = [], b: T[]) => [...new Set([...a, ...b])].sort((x, y) => x - y);

export function mergeMeteor(old: MeteorHeard | undefined, r: MeteorReport, now: number): MeteorHeard {
  return { ...r, spacecraft: r.spacecraft ?? old?.spacecraft ?? null, channels: union(old?.channels, r.channels), apids: union(old?.apids, r.apids), at: now };
}

export function mergeOrbcomm(old: OrbcommHeard | undefined, r: OrbcommReport, now: number): OrbcommHeard {
  return { ...r, satellites: union(old?.satellites, r.satellites), at: now };
}
