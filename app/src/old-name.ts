// The app was called "eter" until December 2026, and browsers hold signals and settings saved under that name.
// main.tsx imports this file before anything else, so the settings have moved by the time the other modules read
// them; the database is copied when the inventory opens its own for the first time.
import { openDB, type DBSchema, type OpenDBCallbacks, type StoreNames, type StoreValue } from "idb";

const OLD = "eter";
const NEW = "sdretriever";

/** What a copy of the inventory says it is (copy.ts), under either name, with its version. */
export const COPY_FORMAT = new RegExp(`^(?:${NEW}|${OLD})-inventory/(\\d+)$`);

/** Moves the settings. One already set under the new name stays as it is. */
export function moveSettings(storage: Storage) {
  const keys = Array.from({ length: storage.length }, (_, i) => storage.key(i)!);
  for (const key of keys) {
    if (!key.startsWith(`${OLD}.`)) continue;
    const to = NEW + key.slice(OLD.length);
    if (storage.getItem(to) === null) storage.setItem(to, storage.getItem(key)!);
    storage.removeItem(key);
  }
}

if (typeof window !== "undefined") moveSettings(localStorage);

/** What the database under the old name holds, brought up to `version`, if there is one and it was not copied yet.
 *  It stays where it was, as a backup. */
export async function rowsUnderOldName<S extends DBSchema>(
  version: number,
  upgrade: NonNullable<OpenDBCallbacks<S>["upgrade"]>,
): Promise<[StoreNames<S>, StoreValue<S, StoreNames<S>>[]][]> {
  const names = (await indexedDB.databases?.())?.map((d) => d.name) ?? [];
  if (names.includes(NEW) || !names.includes(OLD)) return [];
  const db = await openDB<S>(OLD, version, { upgrade });
  try {
    return await Promise.all([...db.objectStoreNames].map(async (name): Promise<[StoreNames<S>, StoreValue<S, StoreNames<S>>[]]> => [name, await db.getAll(name)]));
  } finally {
    db.close();
  }
}
