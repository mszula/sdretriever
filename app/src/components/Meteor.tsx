// A Meteor-M satellite on its card: what the captures heard, and the picture of a pass followed, live or the latest
// one saved.
import { ago, clock, tr, trn } from "../i18n.ts";
import type { LrptHeard, MeteorHeard } from "../satellites.ts";
import { store, useStore } from "../store.ts";
import { Reads } from "./parts.tsx";
import { LivePicture, SavedPicture } from "./Received.tsx";
import { Facts, JobKey } from "./ui.tsx";

export function MeteorBlock({ freq, emitterId, heard, saved, canFollow }: { freq: number; emitterId?: number; heard?: MeteorHeard; saved?: LrptHeard; canFollow: boolean }) {
  const snap = useStore();
  const me = snap.meteor && Math.abs(snap.meteor.freqHz - freq) < 50e3 ? snap.meteor : null;
  const lines = me?.summary?.lines ?? 0;
  return (
    <Reads title="Meteor-M LRPT">
      <Facts
        rows={[
          !!heard?.apids.length && [tr("Instrument channels"), heard.apids.join(", ")],
          !!heard && [tr("Last heard"), clock(heard.at)],
        ]}
      />
      {me?.picture ? (
        <LivePicture picture={me.picture} alt={ALT()} />
      ) : (
        !me && saved && (
          <SavedPicture image={saved.image} width={saved.width} height={saved.height} alt={ALT()} name="meteor" at={saved.startedAt}>
            {ago(saved.startedAt)}
          </SavedPicture>
        )
      )}
      <p className="muted">
        {me
          ? me.live
            ? lines > 0
              ? trn(lines, "{n} line in {seconds} s. Scan paused.", "{n} lines in {seconds} s. Scan paused.", { seconds: Math.round(me.summary?.seconds ?? 0) })
              : tr("Waiting {seconds} s for the satellite.", { seconds: Math.round(me.summary?.seconds ?? 0) })
            : tr("Tuning…")
          : tr("A Russian weather satellite. It sends pictures of the Earth as it passes over.")}
      </p>
      {(me || canFollow) && (
        <JobKey running={!!me} start={tr("Receive pictures")} end={tr("Stop receiving")} onStart={() => store.followMeteor(freq, emitterId)} onEnd={() => store.endMeteor()} />
      )}
    </Reads>
  );
}

const ALT = () => tr("Picture from a weather satellite");
