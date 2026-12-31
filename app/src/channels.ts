// The TV channels and radio stations heard, across every multiplex: a list to watch or listen from and to step through,
// as a set's channel keys do.
import { isDvbs } from "./dvbs.ts";
import type { TsService, TvSystem } from "./radio/protocol.ts";
import { tvChannelAt } from "./region.ts";
import type { Entry } from "./signals.ts";
import { audible, isRadio, multiplexOf, programmesOf, watchable } from "./tv.ts";

export type Channel = {
  /** The same programme on two multiplexes (two transmitters of one network) has one key. */
  key: string;
  service: TsService;
  /** The multiplex it comes in. */
  entry: Entry;
  /** Where to tune for it: its channel's centre, or the carrier's own where the system has no channels. */
  hz: number;
  widthHz: number;
  system: TvSystem;
  /** A radio station, without a picture. */
  radio: boolean;
  /** It can be watched, or listened to: with a picture or a sound that plays, not scrambled. */
  live: boolean;
};

/** The centre of the TV channel holding `hz`, as the multiplex's name has it. */
const centreInRegion = (hz: number) => tvChannelAt(hz)?.centreHz ?? hz;

/** By the numbers the broadcasters give, as on a set; then those without one. Where two networks give the same number, and
 *  without any, by the multiplexes' frequencies and the service ids. */
function inOrder(a: Channel, b: Channel): number {
  const [p, q] = [a.service, b.service];
  return (p.lcn || Infinity) - (q.lcn || Infinity) || (p.minor ?? 0) - (q.minor ?? 0) || a.hz - b.hz || p.id - q.id;
}

/** Every programme to list, television and radio, in the order of a set's channels. A programme heard on several
 *  multiplexes comes once, from the strongest of them. `centreOf`: where to tune. */
export function channelsOf(entries: Entry[], centreOf: (hz: number) => number = centreInRegion): Channel[] {
  const by = new Map<string, Channel>();
  for (const entry of [...entries].sort((a, b) => b.s.peak_db - a.s.peak_db)) {
    const mux = multiplexOf(entry.identity);
    if (!mux?.ts) continue;
    const { ts, system, widthHz } = mux;
    const mid = (entry.s.freq_lo + entry.s.freq_hi) / 2;
    const hz = isDvbs(system) ? (entry.identity?.freqHz ?? mid) : centreOf(mid);
    for (const service of programmesOf(ts)) {
      // a programme is known by its network, its transport stream and its service id; without the stream's id, by
      // its multiplex
      const key = ts.ts_id != null ? `${ts.original_network_id ?? ts.network_id ?? ""}/${ts.ts_id}/${service.id}` : `${entry.key}/${service.id}`;
      if (by.has(key)) continue;
      const radio = isRadio(service);
      by.set(key, { key, service, entry, hz, widthHz, system, radio, live: radio ? audible(service) : watchable(service) });
    }
  }
  return [...by.values()].sort(inOrder);
}

/** Whether a multiplex tuned to on `hz` is the channel's own. Amateurs' carriers stand much closer than TV channels. */
export const isAt = (c: Pick<Channel, "hz" | "widthHz">, hz: number): boolean => Math.abs(c.hz - hz) < Math.min(1e6, c.widthHz / 2);

/** The channel being watched: the programme `service` of the multiplex on `hz`. */
export function channelAt(list: Channel[], hz: number, service: number | null): Channel | undefined {
  return list.find((c) => c.service.id === service && isAt(c, hz));
}

/** The channel `step` places from the one watched, among those that can be watched, round the end of the list. From a
 *  radio station the next one is a station too. */
export function stepChannel(list: Channel[], hz: number, service: number | null, step: number): Channel | null {
  const radio = !!channelAt(list, hz, service)?.radio;
  const live = list.filter((c) => c.live && c.radio === radio);
  if (!live.length) return null;
  const at = live.findIndex((c) => c.service.id === service && isAt(c, hz));
  if (at < 0) return live[step > 0 ? 0 : live.length - 1];
  return live[(((at + step) % live.length) + live.length) % live.length];
}
