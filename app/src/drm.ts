// DRM on the long, medium and short waves (dsp/src/drm.rs): the multiplex and its services, kept over captures. A
// capture holds an SDC block or two, and a station that says more than fits in one spreads it over several, so what
// each capture adds to a service's label and audio coding is kept.
import { ptyName } from "./classes.ts";
import { playsUsac } from "./element-sound.ts";
import { locale, tr } from "./i18n.ts";
import type { DrmReport, DrmService } from "./radio/protocol.ts";

/** The multiplex as last heard, with each service and when it was last heard (ms). */
export type DrmHeard = Pick<DrmReport, "mode" | "occupancy" | "bandwidth_hz" | "msc" | "sdc" | "long_interleaving" | "audio_services" | "data_services"> & {
  services: (DrmService & { seen: number })[];
  at: number;
};

/** Adds a capture to what was heard here before. A service keeps what an earlier capture read and this one did not;
 *  the multiplex keeps as many services as its FAC says it has, those heard last. */
export function mergeDrm(old: DrmHeard | undefined, r: DrmReport, now: number): DrmHeard {
  const by = new Map((old?.services ?? []).map((s) => [s.id, s]));
  for (const s of r.services) {
    const was = by.get(s.id);
    by.set(s.id, {
      ...s,
      label: s.label ?? was?.label ?? null,
      codec: s.codec ?? was?.codec ?? null,
      stereo: s.stereo ?? was?.stereo ?? null,
      sample_rate: s.sample_rate ?? was?.sample_rate ?? null,
      seen: now,
    });
  }
  const count = Math.max(1, r.audio_services + r.data_services);
  const services = [...by.values()]
    .sort((a, b) => b.seen - a.seen)
    .slice(0, count)
    .sort((a, b) => a.short_id - b.short_id);
  const { mode, occupancy, bandwidth_hz, msc, sdc, long_interleaving, audio_services, data_services } = r;
  return { mode, occupancy, bandwidth_hz, msc, sdc, long_interleaving, audio_services, data_services, services, at: now };
}

let languages: { locale: string; of: Intl.DisplayNames } | null = null;

/** A language by its ISO 639 code, of two letters or three. */
export function languageName(code: string): string {
  if (languages?.locale !== locale()) languages = { locale: locale(), of: new Intl.DisplayNames([locale()], { type: "language" }) };
  return languages.of.of(code) ?? code;
}

/** A service by its label, or by its identifier while no SDC has given one. */
export const serviceName = (s: DrmService) => s.label ?? `ID ${s.id.toString(16).toUpperCase().padStart(6, "0")}`;

/** "HE-AAC v2, stereo, English, news": how it is coded, its language and its programme type. */
export function drmFacts(s: DrmService): string[] {
  return [
    s.audio ? s.codec : tr("data"),
    s.audio && s.stereo !== null && (s.stereo ? tr("stereo") : tr("mono")),
    s.language && languageName(s.language),
    // 30 and 31 are a warning and a skip indicator, not programme types
    s.audio && s.descriptor > 0 && s.descriptor < 30 && ptyName(s.descriptor, false),
    s.scrambled && tr("scrambled"),
  ].filter((v): v is string => !!v);
}

/** Why nobody hears a service in this browser; null: it plays. */
export function whySilent(s: DrmService): string | null {
  if (s.scrambled) return tr("scrambled");
  return s.codec === "xHE-AAC" && !playsUsac() ? tr("This browser can't play xHE-AAC.") : null;
}

/** The services that can be played, in the order given. */
export const drmPlayable = <S extends DrmService>(services: S[]): S[] => services.filter((s) => s.audio && !whySilent(s));

/** The name of the station: its first audio service's label. */
export function drmName(d: DrmHeard): string | null {
  return (d.services.find((s) => s.audio && s.label) ?? d.services.find((s) => s.label))?.label ?? null;
}
