// Recordings of IQ kept in this browser, as SigMF archives (sigmf.ts): the ones made by hand, and, if the user wants them,
// one of each kind of signal from when a decoder first read it. They have a database of their own, which may be large, and
// belong to no visit: they are files to use elsewhere, not results.
import { openDB, type DBSchema, type IDBPDatabase } from "idb";

export type Kept = {
  id: number;
  /** What the signal was then. */
  name: string;
  /** The kind it stands for (kinds.ts); only of those that were kept by themselves. */
  kind?: string;
  hz: number;
  /** When its first sample was received, ms since the epoch. */
  at: number;
  seconds: number;
  file: string;
  blob: Blob;
};

interface Schema extends DBSchema {
  recordings: { key: number; value: Kept };
}

/** The bytes to keep of a session's stream when it first reads a kind: five seconds or more of most
 *  monitors'. FT8 and JS8 take a slot of 15 s, FT4 half of it, and a satellite's channel to aircraft is found over a few
 *  frames of 2 s; of the other slow ones as many seconds would hold nothing to read. */
const FIRST_BYTES = 24e6;
const FIRST_BYTES_OF: Record<string, number> = { ft8: 96e6, ft4: 48e6, js8: 96e6, aero: 64e6, wspr: 0, navtex: 0, safetynet: 0, fax: 0, timecode: 0 };

export const firstBytes = (kind: string): number => FIRST_BYTES_OF[kind] ?? FIRST_BYTES;

/** Whether so many bytes more fit in the browser's storage. The signals and their names are in there too, so recordings
 *  leave them half of it. */
export function fits(bytes: number, { usage = 0, quota = 0 }: StorageEstimate): boolean {
  return usage + bytes <= quota / 2;
}

export class KeptRecordings {
  private db: IDBPDatabase<Schema> | null = null;

  /** All there are, the newest first. */
  async open(): Promise<Kept[]> {
    this.db = await openDB<Schema>("sdretriever-recordings", 1, { upgrade: (db) => void db.createObjectStore("recordings", { keyPath: "id" }) });
    return (await this.db.getAll("recordings")).sort((a, b) => b.at - a.at);
  }

  /** False when there is no room for it, or they were not opened. */
  async add(k: Kept): Promise<boolean> {
    if (!this.db || !fits(k.blob.size, await navigator.storage.estimate())) return false;
    try {
      await this.db.put("recordings", k);
      return true;
    } catch (err) {
      console.error("the recording could not be kept", err);
      return false;
    }
  }

  async remove(id: number) {
    await this.db?.delete("recordings", id);
  }
}
