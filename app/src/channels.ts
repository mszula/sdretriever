// The TV channels heard, across every multiplex: a list to watch from and to step through, as a set's channel keys
// do.
import type { TsService, TsSummary } from "./radio/protocol.ts";
import { tvChannelAt } from "./region.ts";
import type { Entry } from "./signals.ts";
import { isRadio, watchable } from "./tv.ts";

export type Channel = {
  /** The same programme on two multiplexes (two transmitters of one network) has one key. */
  key: string;
  service: TsService;
  /** The multiplex it comes in. */
  entry: Entry;
  /** Where to tune for it: its channel's centre. */
  hz: number;
  widthHz: number;
  /** It can be watched: DVB-T2, with a picture, not scrambled. */
  live: boolean;
};

/** Every television programme with a name, in the order of their multiplexes' frequencies and of their service
 *  ids. A programme heard on several multiplexes comes once, from the strongest of them. */
export function channelsOf(entries: Entry[]): Channel[] {
  const by = new Map<string, Channel>();
  for (const entry of [...entries].sort((a, b) => b.s.peak_db - a.s.peak_db)) {
    const t2 = entry.identity?.dvbt2;
    const { dvbt, atsc } = entry.identity ?? {};
    const ts: TsSummary | undefined = t2?.data?.ts ?? dvbt?.data?.ts ?? atsc?.data?.ts;
    if (!ts) continue;
    // the centre of its channel, as the multiplex's name has it
    const mid = (entry.s.freq_lo + entry.s.freq_hi) / 2;
    const hz = tvChannelAt(mid)?.centreHz ?? mid;
    for (const service of ts.services) {
      if (!service.name || isRadio(service)) continue;
      // a programme is known by its network, its transport stream and its service id; without the stream's id, by
      // its multiplex
      const key = ts.ts_id != null ? `${ts.original_network_id ?? ts.network_id ?? ""}/${ts.ts_id}/${service.id}` : `${entry.key}/${service.id}`;
      if (by.has(key)) continue;
      by.set(key, { key, service, entry, hz, widthHz: (t2?.bandwidth_mhz ?? dvbt?.bandwidth_mhz ?? (atsc ? 6 : 8)) * 1e6, live: !!t2 && watchable(service) });
    }
  }
  return [...by.values()].sort((a, b) => a.hz - b.hz || a.service.id - b.service.id);
}

/** The channel being watched: the programme `service` of the multiplex on `hz`. */
export function channelAt(list: Channel[], hz: number, service: number | null): Channel | undefined {
  return list.find((c) => c.service.id === service && Math.abs(c.hz - hz) < 1e6);
}

/** The channel `step` places from the one watched, among those that can be watched, round the end of the list. */
export function stepChannel(list: Channel[], hz: number, service: number | null, step: number): Channel | null {
  const live = list.filter((c) => c.live);
  if (!live.length) return null;
  const at = live.findIndex((c) => c.service.id === service && Math.abs(c.hz - hz) < 1e6);
  if (at < 0) return live[step > 0 ? 0 : live.length - 1];
  return live[(((at + step) % live.length) + live.length) % live.length];
}
