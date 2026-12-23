/** Puts back in order what comes back out of order from workers: each item has its number, and an item is handed on
 *  only once all before it were. One that is lost (null) keeps its place, so whoever takes them knows of the gap. */
export class FrameOrder<T> {
  private next = 0;
  private waiting = new Map<number, T | null>();

  /** Item `seq` came back (null: lost); what can be handed on now, in order. */
  done(seq: number, item: T | null): (T | null)[] {
    if (seq < this.next) return [];
    this.waiting.set(seq, item);
    const out: (T | null)[] = [];
    while (this.waiting.has(this.next)) {
      out.push(this.waiting.get(this.next) ?? null);
      this.waiting.delete(this.next);
      this.next++;
    }
    return out;
  }

  /** How many came back early and wait for one before them. */
  get held(): number {
    return this.waiting.size;
  }
}
