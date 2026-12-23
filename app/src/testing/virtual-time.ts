// A clock for tests of the radio workers: timers and performance.now() run on made-up time, so minutes of a radio's
// work take seconds and always happen in the same order. Only between two events does real time pass, for promises to
// settle.
type Event = { at: number; seq: number; fn: () => void; timer?: number };

export class VirtualTime {
  now = 0;
  private events: Event[] = [];
  private seq = 0;
  private cancelled = new Set<number>();
  private readonly immediate = setImmediate;

  /** Puts itself in the place of the global timers and clocks. */
  install() {
    const g = globalThis as unknown as Record<string, unknown>;
    const every = (fn: () => void, ms: number, id: number) => {
      this.add(ms, () => {
        if (this.cancelled.has(id)) return;
        fn();
        every(fn, ms, id);
      }, id);
    };
    const cancel = (id?: number) => {
      if (id !== undefined) this.cancelled.add(id);
    };
    g.setTimeout = (fn: () => void, ms = 0) => {
      const id = ++this.seq;
      this.add(ms, () => this.cancelled.has(id) || fn(), id);
      return id;
    };
    g.setInterval = (fn: () => void, ms = 0) => {
      const id = ++this.seq;
      every(fn, ms, id);
      return id;
    };
    g.clearTimeout = cancel;
    g.clearInterval = cancel;
    // from a date in 2023, as Date.now() goes into messages
    Date.now = () => 1.7e12 + Math.round(this.now);
    performance.now = () => this.now;
  }

  /** `fn` in `ms` from now; `timer`: the id it can be cancelled by. */
  add(ms: number, fn: () => void, timer?: number) {
    this.events.push({ at: this.now + Math.max(0, ms), seq: ++this.seq, fn, timer });
  }

  /** How much is still to happen: timers that were not cancelled, and what the devices are at. */
  get pending(): number {
    return this.events.filter((e) => e.timer === undefined || !this.cancelled.has(e.timer)).length;
  }

  /** Promises that are ready to go on do. */
  settle(): Promise<void> {
    return new Promise((r) => this.immediate(() => r()));
  }

  /** Lets `ms` pass, or less once `until` holds; whether it did. */
  async run(ms: number, until?: () => boolean): Promise<boolean> {
    const end = this.now + ms;
    await this.settle();
    while (!until?.()) {
      let next = -1;
      for (let i = 0; i < this.events.length; i++) {
        const e = this.events[i];
        const n = this.events[next];
        if (e.at <= end && (!n || e.at < n.at || (e.at === n.at && e.seq < n.seq))) next = i;
      }
      if (next < 0) {
        this.now = end;
        return false;
      }
      const [e] = this.events.splice(next, 1);
      this.now = Math.max(this.now, e.at);
      e.fn();
      await this.settle();
    }
    return true;
  }
}
