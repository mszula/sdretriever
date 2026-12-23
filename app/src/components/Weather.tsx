// Weather for pilots from the ground stations of UAT, as they send it: the code is what a pilot reads.
import type { HeardBulletin } from "../bulletins.ts";
import { clock } from "../i18n.ts";
import { Rows } from "./parts.tsx";

export function WeatherList({ weather }: { weather: HeardBulletin[] | undefined }) {
  if (!weather?.length) return null;
  return <Rows items={weather.map((w) => ({ key: `${w.kind} ${w.place}`, name: `${w.kind} ${w.place}`, sub: w.text, side: clock(w.at) }))} />;
}
