// Icons (lucide) for families and states, so the same thing looks the same everywhere.
import {
  AudioWaveform,
  Binary,
  CircleDashed,
  CircleHelp,
  Clock,
  LoaderCircle,
  Mic,
  Plane,
  Radio,
  RadioTower,
  Tv,
  Wifi,
  type LucideIcon,
} from "lucide-react";

import type { Family } from "./classes.ts";
import { tr } from "./i18n.ts";

export const FAMILY_ICONS: Record<Family, LucideIcon> = {
  broadcast: Radio,
  tv: Tv,
  cellular: RadioTower,
  wifi: Wifi,
  aviation: Plane,
  data: Binary,
  voice: Mic,
  carrier: AudioWaveform,
  unknown: CircleHelp,
  pending: CircleDashed,
};

/** Where a signal is in recognition: being recorded or analysed now, waiting, or done (its family). */
export type RecognitionState = "now" | "waiting" | "done" | "never";

export function StateIcon({ state, family, color }: { state: RecognitionState; family: Family; color: string }) {
  if (state === "now") return <LoaderCircle className="icon spin" size={16} aria-label={tr("recognising")} />;
  if (state === "waiting") return <Clock className="icon muted" size={16} aria-label={tr("queued for recognition")} />;
  const Icon = FAMILY_ICONS[family];
  return <Icon className="icon" size={16} style={{ color: state === "done" ? color : undefined }} aria-hidden="true" />;
}
