// The services of digital TV multiplexes, as their transport streams name them.
import { tr } from "./i18n.ts";
import type { Atsc3Report, AtscReport, DtmbReport, DvbsReport, Dvbt2Report, DvbtReport, TsService, TsSummary, TvSystem } from "./radio/protocol.ts";

const VIDEO = ["HEVC", "H.264", "MPEG-2", "AVS", "VVC"];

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

const SOUND = ["AC-3", "E-AC-3", "MPEG audio", "AAC"];

/** A radio station that can be played: with a sound we or the browser decode, not scrambled. */
export function audible(s: TsService): boolean {
  return !s.scrambled && isRadio(s) && s.streams.some((v) => SOUND.includes(v));
}

/** The programmes to list: those with a name. Some multiplexes send no names, and the first look at any may miss them;
 *  what can be watched is listed then too. */
export function programmesOf(ts: TsSummary | undefined): TsService[] {
  const all = ts?.services ?? [];
  const named = all.filter((s) => s.name);
  return named.length ? named : all.filter(watchable);
}

/** What to call a programme that may have no name. */
export const programmeName = (s: Pick<TsService, "id" | "name">): string => s.name ?? tr("Programme {n}", { n: s.id });

/** A multiplex whose programmes can be watched: its system, its channel's width and what its transport stream said. */
export type Multiplex = { system: TvSystem; widthHz: number; ts: TsSummary | undefined };

/** The band a DVB-S or DVB-S2 carrier takes: its filter's edges come on top of the symbol rate. */
export const dvbsWidth = (d: DvbsReport): number => d.symbol_rate * (1 + (d.roll_off ?? 0.35));

/** The multiplex that the decoders found in a signal. */
export function multiplexOf(id: { dvbt2?: Dvbt2Report; dvbt?: DvbtReport; atsc?: AtscReport; dtmb?: DtmbReport; dvbs?: DvbsReport } | null | undefined): Multiplex | null {
  if (id?.dvbs) return { system: `dvbs:${Math.round(id.dvbs.symbol_rate)}`, widthHz: dvbsWidth(id.dvbs), ts: id.dvbs.ts };
  if (id?.dvbt2) return { system: "dvbt2", widthHz: id.dvbt2.bandwidth_mhz * 1e6, ts: id.dvbt2.data?.ts };
  if (id?.dvbt) return { system: "dvbt", widthHz: id.dvbt.bandwidth_mhz * 1e6, ts: id.dvbt.data?.ts };
  if (id?.atsc) return { system: "atsc", widthHz: 6e6, ts: id.atsc.data?.ts };
  if (id?.dtmb) return { system: "dtmb", widthHz: id.dtmb.bandwidth_mhz * 1e6, ts: id.dtmb.data?.ts };
  return null;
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

/** The same for ATSC 3.0: a weak one may give L1-Basic only now and then. */
export function mergeAtsc3(old: Atsc3Report | undefined, now: Atsc3Report): Atsc3Report {
  return old ? { ...now, frame_ms: now.frame_ms ?? old.frame_ms, l1: now.l1 ?? old.l1 } : now;
}

/** The same for DTMB. */
export function mergeDtmb(old: DtmbReport | undefined, now: DtmbReport): DtmbReport {
  if (!old) return now;
  if (!now.data) return { ...now, data: old.data ?? null };
  return { ...now, data: { ...now.data, ts: mergeTs(old.data?.ts, now.data.ts) } };
}

/** The same for DVB-S and DVB-S2. */
export function mergeDvbs(old: DvbsReport | undefined, now: DvbsReport): DvbsReport {
  // another transmitter took the frequency, as amateurs do in turn
  if (!old || old.system !== now.system || Math.abs(old.symbol_rate / now.symbol_rate - 1) > 0.01) return now;
  return { ...now, roll_off: now.roll_off ?? old.roll_off, ts: now.ts ? mergeTs(old.ts, now.ts) : old.ts };
}

/** The number viewers know a channel by, the one the broadcaster gives it: 7, or 10.2 in ATSC. DVB's 0 is none. */
export function channelNumber(s: TsService): string | null {
  if (!s.lcn) return null;
  return s.minor != null ? `${s.lcn}.${s.minor}` : String(s.lcn);
}
