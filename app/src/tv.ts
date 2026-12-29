// The services of digital TV multiplexes, as their transport streams name them.
import type { AtscReport, Dvbt2Report, DvbtReport, TsService, TsSummary } from "./radio/protocol.ts";

const VIDEO = ["HEVC", "H.264", "MPEG-2", "VVC"];

/** A radio station: so its service type says, or it carries no picture. */
export function isRadio(s: TsService): boolean {
  return s.kind === 0x02 || s.kind === 0x07 || s.kind === 0x0a || (s.streams.length > 0 && !s.streams.some((v) => VIDEO.includes(v)));
}

/** The codec of the picture, if there is one. */
export function videoCodec(s: TsService): string | null {
  return s.streams.find((v) => VIDEO.includes(v)) ?? null;
}

/** A programme that can be watched: it has a picture, and it is not scrambled. */
export function watchable(s: TsService): boolean {
  return !s.scrambled && !isRadio(s) && videoCodec(s) !== null;
}

/** What a later look says about a service, over what earlier ones said: a look that missed a table keeps theirs. */
function mergeService(old: TsService, now: TsService): TsService {
  return {
    ...old,
    name: now.name ?? old.name,
    provider: now.provider ?? old.provider,
    kind: now.kind ?? old.kind,
    streams: now.streams.length ? now.streams : old.streams,
    now: now.now ?? old.now,
    next: now.next ?? old.next,
    lcn: now.lcn ?? old.lcn,
    minor: now.minor ?? old.minor,
    scrambled: now.streams.length ? now.scrambled : old.scrambled,
  };
}

/** What a later look read of a transport stream, over what earlier ones read: a look that missed a table keeps theirs. */
export function mergeTs(old: TsSummary | undefined, now: TsSummary): TsSummary {
  if (!old) return now;
  const by = new Map(old.services.map((s) => [s.id, s]));
  for (const s of now.services) {
    const o = by.get(s.id);
    by.set(s.id, o ? mergeService(o, s) : s);
  }
  return {
    ...now,
    ts_id: now.ts_id ?? old.ts_id,
    original_network_id: now.original_network_id ?? old.original_network_id,
    network_id: now.network_id ?? old.network_id,
    network_name: now.network_name ?? old.network_name,
    utc: now.utc ?? old.utc,
    services: [...by.values()].sort((x, y) => x.id - y.id),
  };
}

/** A look at a DVB-T2 multiplex adds to what the earlier ones read here. Names come with the SDT, which a short look
 *  may miss, and L1 may not decode every time. */
export function mergeDvbt2(old: Dvbt2Report | undefined, now: Dvbt2Report): Dvbt2Report {
  if (!old) return now;
  const l1 = now.l1 ?? old.l1;
  if (!now.data) return { ...now, l1, data: old.data ?? null };
  return { ...now, l1, data: { ...now.data, ts: mergeTs(old.data?.ts, now.data.ts) } };
}

/** The same for DVB-T. The cell ID takes TPS frames of both parities, which a short look may not hold. */
export function mergeDvbt(old: DvbtReport | undefined, now: DvbtReport): DvbtReport {
  if (!old) return now;
  const cell_id = now.cell_id ?? old.cell_id;
  if (!now.data) return { ...now, cell_id, data: old.data ?? null };
  return { ...now, cell_id, data: { ...now.data, ts: mergeTs(old.data?.ts, now.data.ts) } };
}

/** The same for ATSC. */
export function mergeAtsc(old: AtscReport | undefined, now: AtscReport): AtscReport {
  if (!old) return now;
  if (!now.data) return { ...now, data: old.data ?? null };
  return { ...now, data: { ...now.data, ts: mergeTs(old.data?.ts, now.data.ts) } };
}

/** The number viewers know an ATSC channel by, 10.2; null for DVB's services. */
export function channelNumber(s: TsService): string | null {
  return s.lcn != null && s.minor != null ? `${s.lcn}.${s.minor}` : null;
}
