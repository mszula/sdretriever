// Passes of satellites on the Aviation screen: when the next ones come and how high, the reception of one that is on, and
// the pictures that Meteor's passes brought.
import { useEffect, useState } from "react";

import { clock, num, tr, trn } from "../i18n.ts";
import { compass } from "../locate.ts";
import { freqText } from "../names.ts";
import { FRESH_MS, HEARD_DEG, lookNow, readPlace, REST_MS, STALE_MS, type SatellitePass } from "../passes.ts";
import { store, useStore } from "../store.ts";
import { Gallery } from "./HeardPictures.tsx";
import { PageLink, Rows, type Row } from "./parts.tsx";
import { LivePicture } from "./Received.tsx";
import { Button, Field, Key, LinkButton, More, Part, Switch, Why } from "./ui.tsx";

const LISTED = 6;

/** Now, every few seconds. */
function useNow(everyMs: number): number {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(timer);
  }, [everyMs]);
  return now;
}

/** "in 25 min", "in 3 h". */
function wait(ms: number): string {
  const min = Math.max(1, Math.round(ms / 60_000));
  return min < 60 ? tr("in {n} min", { n: min }) : tr("in {n} h", { n: Math.round(min / 60) });
}

const USES = {
  get pictures() { return tr("pictures of the Earth"); },
  get packets() { return tr("radio amateurs' packets"); },
  get voice() { return tr("radio amateurs talking"); },
  get sstv() { return tr("pictures sent as sound"); },
};
/** What a radio has to be able to do for each, and the look of its row. */
const NEEDS = { pictures: "meteor", packets: "aprs", voice: "listen", sstv: "sstv" } as const;
const KINDS = { pictures: "tetra", packets: "sensor", voice: "am", sstv: "tetra" } as const;

function Where() {
  const { geo, passes } = useStore();
  const [text, setText] = useState(passes.place);
  const known = readPlace(text) !== null;
  return (
    <div className="stack">
      {!passes.place && <p>{tr("When a satellite passes depends on where you are. It stays in this browser.")}</p>}
      <div className="line">
        <Field
          label={tr("Coordinates or a locator")}
          width={270}
          value={text}
          placeholder="51.5, 0"
          error={text.trim() && !known ? tr("For example 51.5, 0 or JO01.") : null}
          onChange={(e) => {
            setText(e.target.value);
            // passes of a place that the field no longer shows would mislead
            store.setPassPlace(readPlace(e.target.value) ? e.target.value.trim() : "");
          }}
        />
        {geo.status !== "waiting" && <LinkButton onClick={() => store.geo.start()}>{tr("Turn on location")}</LinkButton>}
      </div>
    </div>
  );
}

function PassList({ now }: { now: number }) {
  const snap = useStore();
  const place = store.passPlace()!;
  const passes = store.passesAhead(now);
  const passing = store.passingNow();
  const rowOf = (p: SatellitePass): Row => {
    const s = p.satellite;
    const on = passing?.id === s.id && p.rise < now;
    const look = p.rise < now ? lookNow(snap.passes.elements, s.id, place, now) : null;
    return {
      key: `${s.id}-${Math.round(p.top / 600_000)}`,
      kind: KINDS[s.use],
      ink: "air",
      now: on,
      name: s.name,
      sub: look
        ? tr("now {deg}° high to the {direction}, sets at {time}", { deg: num(Math.max(0, look.el)), direction: compass(look.az), time: clock(p.set) })
        : [`${clock(p.rise)}–${clock(p.set)}`, tr("{from} → {to}, up to {deg}°", { from: compass(p.riseAz), to: compass(p.setAz), deg: num(p.el) }), USES[s.use]].join(", "),
      side: look ? freqText(s.hz) : wait(p.rise - now),
      lead: look && look.el > HEARD_DEG && (on || store.canDo(NEEDS[s.use], s.hz)) && (
        <Key light on={on} icon={on ? "stop" : "play"} className="lead-key" aria-label={on ? tr("Stop receiving") : tr("Receive {name}", { name: s.name })} onClick={() => (on ? store.endPass() : store.followPass(p))} />
      ),
    };
  };
  if (!passes.length) return <p className="muted">{tr("No good pass in the next 24 hours.")}</p>;
  return (
    <>
      <Rows items={passes.slice(0, LISTED).map(rowOf)} />
      {passes.length > LISTED && (
        <More title={trn(passes.length - LISTED, "{n} later pass", "{n} later passes")}>
          <Rows items={passes.slice(LISTED).map(rowOf)} />
        </More>
      )}
    </>
  );
}

export function PassesSection() {
  const snap = useStore();
  const now = useNow(5000);
  const { on, auto, elements, at, fetching, failed } = snap.passes;
  const pictures = store.meteorPictures();
  const me = snap.meteor;
  // the page asks for newer orbits only while somebody looks at them
  useEffect(() => {
    void store.freshOrbits();
  }, [Math.floor(now / 600_000)]);
  // a recording was made some other day
  if (snap.playback) return null;
  const place = store.passPlace();
  const fresh = elements.length > 0 && now - at < STALE_MS;
  const resting = failed?.refused && now - failed.at < REST_MS ? tr("CelesTrak refused. Try again after {time}.", { time: clock(failed.at + REST_MS) }) : null;
  const passing = store.passingNow();
  return (
    <Part title={tr("Satellite passes")} id="passes">
      {(!on || !fresh) && (
        <div className="stack">
          <p>
            {fetching
              ? tr("Fetching the orbits…")
              : failed
                ? tr("The orbits could not be fetched.")
                : tr("When the weather satellites, the space station and radio amateurs' satellites pass over you. The orbits come from celestrak.org.")}
          </p>
          <Why reason={resting}>
            <Button disabled={fetching || !!resting} onClick={() => store.showPasses()}>
              {failed ? tr("Try again") : tr("Show passes")}
            </Button>
          </Why>
        </div>
      )}
      {on && fresh && (
        <>
          {snap.geo.status !== "ok" && <Where />}
          {place && <PassList now={now} />}
          {place && (
            <Switch checked={auto} onChange={(e) => store.setPassAuto(e.target.checked)} hint={tr("The radio leaves the scan for each pass and then goes back to it. Keep this page open.")}>
              {tr("Receive Meteor's pictures by itself")}
            </Switch>
          )}
          {now - at > 3 * FRESH_MS && <p className="t-small muted">{tr("The orbits are {n} days old, so the times may be a minute off.", { n: Math.floor((now - at) / FRESH_MS) })}</p>}
        </>
      )}
      {passing && snap.aprs?.radio === passing.radio && (
        <p>
          {trn(snap.aprs.packets, "{n} packet:", "{n} packets:")} <PageLink id="voice" />
        </p>
      )}
      {passing && snap.sstv?.radio === passing.radio && (
        <p>
          {trn(snap.sstv.summary.pictures.length, "{n} picture:", "{n} pictures:")} <PageLink id="voice" />
        </p>
      )}
      {me?.picture && <LivePicture picture={me.picture} alt={tr("Picture from a weather satellite")} />}
      {me && !me.picture && passing?.radio === me.radio && <p className="muted">{tr("Waiting for the first lines of the picture.")}</p>}
      <Gallery saved={pictures} label={(p) => tr("Picture from {name}", { name: p.from ?? "Meteor-M" })} foot={(p) => p.from ?? "Meteor-M"} file="meteor" earlier={(n) => trn(n, "{n} earlier picture", "{n} earlier pictures")} />
    </Part>
  );
}
