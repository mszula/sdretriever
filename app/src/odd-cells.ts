// Cells unlike the rest of their network. A false base station, such as one that sends scam texts to every phone near it,
// uses a real operator's codes, but has to draw phones away from the real cells and keep them, and what it broadcasts
// shows that. Each sign has an innocent explanation as well (a cell set up badly, the border of an area), so it takes two
// of them. Everything here is what cells tell every phone; nothing is sent, and no phone is listened to.
import type { Identity } from "./inventory.ts";
import { tr } from "./i18n.ts";
import { arfcnOf, gsmName } from "./plmn.ts";

/** "alone": it names no other cells. "area": its area (LAC, TAC) is another than that of the network's other cells.
 *  "unknown": none of the network's other cells names it. "holds": it asks phones to stay however weak it gets. */
export type Oddity = "alone" | "area" | "unknown" | "holds";

export type HeardCell = { key: string; freq: number; identity?: Identity };

/** A cell's network and area, and what tells it from the others. */
type Cell = { key: string; net: string; area: number; id: number; odd: Set<Oddity>; channel?: number; names?: number[] };

/** An offset real networks have no use for: 126 dB is the most there is, and they give the cells they prefer some 10 to
 *  40. Nobody has published a limit, so this one is chosen with room to spare. */
const HOLDS_DB = 80;
/** How many other cells of the network have to agree before one is compared with them. */
const OTHERS = 2;

/** Cells name their neighbours on the 900 MHz band and on the 1800 MHz one in separate messages, and one may be missing. */
const upper = (n: number) => n >= 512 && n <= 885;

function gsmCell({ key, freq, identity }: HeardCell): Cell | null {
  const g = identity?.gsm;
  if (!g?.mcc || !g.mnc || g.lac === null || g.cell_id === null || gsmName(freq) === "GSM-R") return null;
  const odd = new Set<Oddity>();
  const channel = arfcnOf(freq) ?? undefined;
  const names = g.neighbours.filter((n) => n !== channel);
  if (g.system_info.includes("2") && !names.length) odd.add("alone");
  if ((g.reselect_offset_db ?? 0) >= HOLDS_DB) odd.add("holds");
  return { key, net: `gsm ${g.mcc}-${g.mnc}`, area: g.lac, id: g.cell_id, odd, channel, names };
}

function lteCell({ key, identity }: HeardCell): Cell | null {
  const sib = identity?.lte?.cell?.sib1;
  const p = sib?.plmns[0];
  if (!sib || !p) return null;
  // SIB2, which every cell has, isn't in the list; the ones after it name the cells to go to
  return { key, net: `lte ${p.mcc}-${p.mnc}`, area: sib.tac, id: sib.cell_id, odd: new Set(sib.sibs.length ? [] : ["alone"]) };
}

/** The cells with at least two oddities, by their keys. */
export function oddCells(heard: HeardCell[]): Map<string, Oddity[]> {
  const nets = new Map<string, Cell[]>();
  for (const c of heard.flatMap((x) => [gsmCell(x), lteCell(x)])) if (c) nets.set(c.net, [...(nets.get(c.net) ?? []), c]);
  const out = new Map<string, Oddity[]>();
  for (const cells of nets.values()) {
    for (const c of cells) {
      // a GSM cell heard twice: one of them is an image of it that the radio made, on a channel of nobody's
      if (c.names && cells.some((o) => o !== c && o.id === c.id && o.area === c.area)) continue;
      const others = [...new Map(cells.filter((o) => o !== c && o.id !== c.id).map((o) => [o.id, o])).values()];
      if (others.length >= OTHERS && others.every((o) => o.area === others[0].area) && others[0].area !== c.area) c.odd.add("area");
      const { channel } = c;
      if (channel !== undefined) {
        const lists = others.map((o) => (o.names ?? []).filter((n) => upper(n) === upper(channel))).filter((l) => l.length);
        if (lists.length >= OTHERS && lists.every((l) => !l.includes(channel))) c.odd.add("unknown");
      }
      if (c.odd.size >= 2) out.set(c.key, [...c.odd]);
    }
  }
  return out;
}

export const oddityText = (o: Oddity): string =>
  ({
    alone: tr("it names no neighbour cells"),
    area: tr("its area number differs from the network's other cells"),
    unknown: tr("the network's other cells don't name it"),
    holds: tr("it asks phones to stay with it however weak it gets"),
  })[o];
