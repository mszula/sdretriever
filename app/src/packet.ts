// Packet radio at 9600 bit/s (dsp/src/g3ruh.rs), satellites' telemetry among it: who sends to whom, kept over
// captures, not what.
import { tr, trn } from "./i18n.ts";
import type { PacketReport } from "./radio/protocol.ts";

/** A station by its call sign: whom it sent to last, through which digipeaters, and how much. */
export type PacketStation = { call: string; dest: string; via: string[]; kinds: string[]; frames: number; seen: number };

export type PacketHeard = { stations: PacketStation[]; at: number };

const KEEP = 30;

export function mergePackets(old: PacketHeard | undefined, r: PacketReport, now: number): PacketHeard {
  const by = new Map((old?.stations ?? []).map((s) => [s.call, s]));
  for (const p of r.packets) {
    const o = by.get(p.source);
    by.set(p.source, {
      call: p.source,
      dest: p.dest,
      via: p.via,
      kinds: [...new Set([...(o?.kinds ?? []), p.kind])].sort(),
      frames: (o?.frames ?? 0) + 1,
      seen: Math.round(now - Math.max(0, r.seconds - p.at_s) * 1000),
    });
  }
  return { stations: [...by.values()].sort((a, b) => b.seen - a.seen).slice(0, KEEP), at: now };
}

/** "→ CQ, via WIDE2-1, UI, 3 frames". */
export function packetFacts(s: PacketStation): string[] {
  return [`→ ${s.dest}`, s.via.length > 0 && tr("via {digi}", { digi: s.via.join(", ") }), s.kinds.join("/"), trn(s.frames, "{n} frame", "{n} frames")].filter(
    (v): v is string => !!v,
  );
}
