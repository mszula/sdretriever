// The colours of the waterfalls.
let ramp: Uint8Array | null = null;
/** From quiet to loud through the six colours of the tokens (the same in both themes). */
export function heat(el: Element): Uint8Array {
  if (ramp) return ramp;
  const css = getComputedStyle(el);
  const stops = Array.from({ length: 6 }, (_, i) => {
    const n = parseInt(css.getPropertyValue(`--heat-${i}`).trim().slice(1), 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  });
  if (stops.some((s) => s.some(Number.isNaN))) return new Uint8Array(256 * 3); // the styles are still loading
  ramp = new Uint8Array(256 * 3);
  for (let i = 0; i < 256; i++) {
    const t = (i / 255) * 5;
    const k = Math.min(4, Math.floor(t));
    for (let c = 0; c < 3; c++) ramp[i * 3 + c] = Math.round(stops[k][c] + (stops[k + 1][c] - stops[k][c]) * (t - k));
  }
  return ramp;
}
