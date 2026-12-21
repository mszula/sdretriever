// Signatures: each kind of signal drawn the way it looks on a waterfall. Across is frequency, down is time. The
// colour says the family (inks.ts), the shape says the kind.
import type { Ink, SignatureKind } from "../inks.ts";

type R = [x: number, y: number, w: number, h: number];

const bars = (cx: number, widths: number[], step: number, h: number): R[] => widths.map((w, i) => [cx - w / 2, 1 + i * step, w, h]);
const dashes = (x: number, w: number, list: [number, number][]): R[] => list.map(([y, h]) => [x, y, w, h]);

const RECTS: Partial<Record<SignatureKind, R[]>> = {
  dab: [[2, 1, 20, 6], [2, 9, 20, 6], [2, 17, 20, 6]],
  lte: [
    [1, 1, 4, 4], [7, 1, 4, 4], [13, 1, 4, 4],
    [7, 7, 4, 4], [13, 7, 4, 4], [19, 7, 4, 4],
    [1, 13, 4, 4], [7, 13, 4, 4], [13, 13, 4, 4], [19, 13, 4, 4],
    [7, 19, 4, 4], [13, 19, 4, 4],
  ],
  gsm: [...dashes(4, 6, [[1, 2], [4, 2], [7, 2], [10, 2], [13, 2], [16, 2], [19, 2], [22, 1]]), ...dashes(14, 6, [[1, 2], [7, 2], [10, 2], [16, 2], [22, 1]])],
  wifi: [[1, 1, 22, 7], [1, 10, 22, 2], [1, 14, 22, 5], [1, 21, 22, 2]],
  ble: [[2, 1, 4, 4], [15, 4, 4, 4], [8, 8, 4, 4], [19, 11, 4, 4], [3, 14, 4, 4], [12, 19, 4, 4]],
  adsb: [2, 10.5, 19].flatMap((y, k) => [1, 4, 9, 12, 16, 21].map((x, i): R => [x + ((i * 2 + k) % 3 === 0 ? 1 : 0), y, 2, 3])),
  vor: [[10.5, 1, 3, 22], [2, 1, 1.5, 22], [20.5, 1, 1.5, 22]],
  ils: [[10.5, 1, 3, 22], [5, 1, 3, 22], [17, 1, 1.5, 22]],
  am: [[11, 1, 2, 22], ...bars(12, [8, 14, 5, 11, 18, 9, 4, 12], 3, 1.6)],
  tetra: [[6, 1, 12, 4.75], [6, 6.75, 12, 4.75], [6, 12.5, 12, 4.75], [6, 18.25, 12, 4.75]],
  dmr: [...dashes(6, 5, [[1, 3.5], [9, 3.5], [17, 3.5]]), ...dashes(13, 5, [[5, 3.5], [13, 3.5], [20.5, 2.5]])],
  dect: [...dashes(2, 3, [[3, 3], [15, 3]]), ...dashes(8, 3, [[3, 3], [9, 3], [15, 3], [21, 2]]), ...dashes(14, 3, [[9, 3], [21, 2]]), ...dashes(20, 3, [[3, 3], [15, 3]])],
  sensor: dashes(8, 8, [[1, 3], [5, 1.5], [8, 3], [12, 1.5], [15, 1.5], [18, 3], [22, 1]]),
  vdl2: dashes(7, 10, [[2, 3], [9, 7], [20, 2]]),
  cw: dashes(10.5, 3, [[1, 2], [5, 6], [13, 2], [17, 6]]),
  carrier: [[10.5, 1, 3, 22]],
};
const UNKNOWN: R[] = [[1, 1, 7, 2], [1, 1, 2, 7], [16, 1, 7, 2], [21, 1, 2, 7], [1, 21, 7, 2], [1, 16, 2, 7], [16, 21, 7, 2], [21, 16, 2, 7], [10.5, 10.5, 3, 3]];
const TV = "M1 1h22v22H1z" + [4, 9, 14, 19].flatMap((y, j) => [4, 10, 16].map((x) => `M${x + (j % 3) * 1.8} ${y - 0.5}h2v2h-2z`)).join("");

/** Without `ink` it prints in the colour of the text: nothing was recognised yet, or the ground is not the page. */
export function Signature({ kind, ink, size = 24, title }: { kind: SignatureKind; ink?: Ink; size?: number; title?: string }) {
  return (
    <svg className="sig" data-fam={ink} width={size} height={size} viewBox="0 0 24 24" role={title ? "img" : undefined} aria-label={title} aria-hidden={title ? undefined : true}>
      {kind === "tv" ? (
        <path fillRule="evenodd" d={TV} />
      ) : kind === "fm" ? (
        <path className="ln" strokeWidth="4.6" d="M13 .5C21 2.5 21.5 6.5 12.5 9.2S3 15 12 17.5c6 1.6 7.5 3.5 7 6" />
      ) : kind === "lora" ? (
        <path className="ln" strokeWidth="2.6" d="M2 1.5L22 8M2 8.7L22 15.3M2 16L22 22.5" />
      ) : kind === "sonde" ? (
        <path d="M3 1h6l2.5 9.5h-6zM6 12.5h6L14.5 22.5h-6z" />
      ) : (
        (RECTS[kind] ?? UNKNOWN).map(([x, y, w, h], i) => <rect key={i} x={x} y={y} width={w} height={h} />)
      )}
    </svg>
  );
}
