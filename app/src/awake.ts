// Keeps the computer awake while a radio works through the night. The browser allows it only to a page in front, and
// takes it back when the page goes out of sight, so it is asked for again when the page returns.

/** Whether this browser can. */
export const canStayAwake = (): boolean => typeof navigator !== "undefined" && "wakeLock" in navigator;

export class Awake {
  private lock: WakeLockSentinel | null = null;
  private asking = false;
  private wanted = false;
  private refused = false;
  private onRefused: (refused: boolean) => void;

  /** `onRefused`: the browser said no (a battery running low, for one), or no longer does. */
  constructor(onRefused: (refused: boolean) => void) {
    this.onRefused = onRefused;
    if (typeof document !== "undefined") document.addEventListener("visibilitychange", () => void this.settle());
  }

  want(on: boolean) {
    if (on === this.wanted) return;
    this.wanted = on;
    void this.settle();
  }

  private say(refused: boolean) {
    if (refused === this.refused) return;
    this.refused = refused;
    this.onRefused(refused);
  }

  private async settle(): Promise<void> {
    if (!canStayAwake() || this.asking) return;
    if (!this.wanted) {
      const { lock } = this;
      this.lock = null;
      this.say(false);
      await lock?.release();
      return;
    }
    if (this.lock || document.visibilityState !== "visible") return;
    this.asking = true;
    const lock = await navigator.wakeLock.request("screen").catch(() => null);
    this.asking = false;
    this.lock = lock;
    lock?.addEventListener("release", () => {
      if (this.lock === lock) this.lock = null;
    });
    // called off meanwhile
    if (!this.wanted) return this.settle();
    // a page that went out of sight meanwhile gets another chance when it returns
    this.say(!lock && document.visibilityState === "visible");
  }
}
