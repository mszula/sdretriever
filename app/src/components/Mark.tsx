// The retriever with the dial in its mouth, and the name beside it. The same paths make the files in public/ and
// docs/logo; here the colours come from the tokens.
import { useId, type ReactNode } from "react";

import { INKS } from "../inks.ts";
import { href, linkTo } from "../router.ts";

export const EAR = "M-9 -20.5C-16 -24 -23.5 -19 -25.5 -10C-27 -2.5 -24.5 5 -20.5 5.2C-16.5 5.2 -13.5 -1 -12 -8Z";
export const HEAD =
  "M0 -22C9.5 -22 15.5 -18.5 16 -10C16.4 -3 16 3 13.5 8C10.8 13.5 6 16 0 16C-6 16 -10.8 13.5 -13.5 8C-16 3 -16.4 -3 -16 -10C-15.5 -18.5 -9.5 -22 0 -22Z";
export const CHIN = "M-8 10C-8 19.5 -4.5 22.5 0 22.5C4.5 22.5 8 19.5 8 10Z";
export const MUZZLE =
  "M0 -5.5C3 -5.5 5 -4 7 -2C11.5 1 13.4 4.6 12.4 8C11.2 11.8 4 13.2 0 9.2C-4 13.2 -11.2 11.8 -12.4 8C-13.4 4.6 -11.5 1 -7 -2C-5 -4 -3 -5.5 0 -5.5Z";
export const NOSE = "M-5.6 -1.2C-5.6 -3.4 -2.7 -4 0 -4C2.7 -4 5.6 -3.4 5.6 -1.2C5.6 1.6 2.4 4.6 0 4.6C-2.4 4.6 -5.6 1.6 -5.6 -1.2Z";
/** Where the inks start on the stick, in INKS order; the ends are wider, because the muzzle hides the middle. */
const EDGES = [-28, -18.5, -11, -3.5, 3.5, 11, 18.5, 28];

/** `tile`: on its dark badge, for the lit glass. The ticks of the dial show from 96 px up. */
export function Mark({ size = 40, tile, title }: { size?: number; tile?: boolean; title?: string }) {
  const id = useId();
  return (
    <svg className="mark" width={size} height={size} viewBox="0 0 64 64" role={title ? "img" : undefined} aria-label={title} aria-hidden={title ? undefined : true}>
      {tile && <rect className="dark" width="64" height="64" rx={size >= 96 ? 6 : 8} />}
      <g transform={`translate(32 32) scale(${tile ? 0.98 : 1.1})`}>
        <path className="ear" d={EAR} />
        <path className="ear" d={EAR} transform="scale(-1 1)" />
        <path className="head" d={HEAD} />
        <path className="chin" d={CHIN} />
        <clipPath id={id}>
          <rect x="-28" y="9" width="56" height="7.6" rx="2" />
        </clipPath>
        <g clipPath={`url(#${id})`}>
          {INKS.map((ink, i) => (
            <rect key={ink} className={`ink-${ink}`} x={EDGES[i]} y="9" width={EDGES[i + 1] - EDGES[i] + 0.2} height="7.6" />
          ))}
          {size >= 96 && Array.from({ length: 27 }, (_, i) => <rect key={i} className="dark" x={-26.3 + i * 2} y="9" width="0.6" height={i % 5 === 3 ? 3.6 : 2} />)}
        </g>
        <path className="muzzle" d={MUZZLE} />
        <path className="dark" d={NOSE} />
        <circle className="dark" cx="-7.8" cy="-8" r="2.6" />
        <circle className="dark" cx="7.8" cy="-8" r="2.6" />
      </g>
    </svg>
  );
}

/** The mark and the name, leading to the landing page. `bare`: without the badge, on a dark ground. */
export function Logo({ size = 44, bare, children }: { size?: number; bare?: boolean; children?: ReactNode }) {
  return (
    <a className="logo" href={href("landing")} onClick={linkTo("landing")}>
      <Mark size={size} tile={!bare} />
      <span>SDRetriever</span>
      {children}
    </a>
  );
}
