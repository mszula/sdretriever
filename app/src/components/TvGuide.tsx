// What a TV channel shows in the coming days, day by day.
import { byDay, onNow, type GuideEvent } from "../epg.ts";
import { clock } from "../i18n.ts";
import { More } from "./ui.tsx";

export function TvGuideDays({ events, now }: { events: GuideEvent[]; now: number }) {
  const on = onNow(events, now);
  return (
    <div className="guide">
      {byDay(events, now).map((d, i) => (
        <More key={d.day} title={d.day} open={i === 0}>
          <ol>
            {d.events.map((e) => (
              <li key={e.at} aria-current={e === on || undefined}>
                <time dateTime={new Date(e.at).toISOString()}>{clock(e.at)}</time>
                <span>{e.title}</span>
              </li>
            ))}
          </ol>
        </More>
      ))}
    </div>
  );
}
