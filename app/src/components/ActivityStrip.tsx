// The air at a glance: every signal heard as a bar in its group's colour on the same log axis as the spectrum,
// over the band plan's allocations in pale tints. A click opens the spectrum page.
import { useEffect, useRef, useState } from "react";

import { bands, CATEGORIES } from "../bands.ts";
import { num, tr } from "../i18n.ts";
import type { Entry } from "../signals.ts";
import { DEFAULT_VIEW } from "./SpectrumMap.tsx";

const H = 46;
const AXIS = 18;
const TICKS = [50e6, 100e6, 200e6, 500e6, 1e9, 2e9, 5e9];

export function ActivityStrip({ entries, onOpen, version }: { entries: Entry[]; onOpen: () => void; version: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [width, setWidth] = useState(0);

  useEffect(() => {
    const el = ref.current!;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const el = ref.current;
    if (!el || !width) return;
    const dpr = window.devicePixelRatio || 1;
    el.width = Math.round(width * dpr);
    el.height = Math.round((H + AXIS) * dpr);
    const ctx = el.getContext("2d")!;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const { lo, hi } = DEFAULT_VIEW;
    const x = (hz: number) => (Math.log(hz / lo) / Math.log(hi / lo)) * width;
    ctx.clearRect(0, 0, width, H + AXIS);
    // allocations, faint
    for (const b of bands()) {
      const x0 = x(b.lo * 1e6);
      const x1 = x(b.hi * 1e6);
      if (x1 < 0 || x0 > width) continue;
      ctx.globalAlpha = 0.13;
      ctx.fillStyle = CATEGORIES[b.category].color;
      ctx.fillRect(x0, 0, Math.max(1, x1 - x0), H);
    }
    ctx.globalAlpha = 1;
    // signals: recognised ones full height, the rest shorter
    for (const e of entries) {
      if (e.spur) continue;
      const x0 = x(e.s.freq_lo);
      const w = Math.max(2, x(e.s.freq_hi) - x0);
      const tall = e.identity && e.family !== "unknown";
      ctx.fillStyle = e.color;
      ctx.fillRect(x0, tall ? 4 : H * 0.45, w, tall ? H - 8 : H * 0.5);
    }
    ctx.fillStyle = "#7b8698";
    ctx.font = "500 11px 'Barlow Condensed', sans-serif";
    ctx.textAlign = "center";
    for (const t of TICKS) {
      const tx = x(t);
      ctx.fillRect(tx, H, 1, 4);
      ctx.fillText(t >= 1e9 ? `${num(t / 1e9)} GHz` : `${num(t / 1e6)} MHz`, Math.min(Math.max(tx, 24), width - 24), H + 15);
    }
  }, [width, entries, version]);

  return (
    <button className="strip" onClick={onOpen} title={tr("Open the spectrum")} aria-label={tr("Open the spectrum")}>
      <canvas ref={ref} style={{ height: H + AXIS }} aria-hidden="true" />
    </button>
  );
}
