// New versions of the app. The service worker keeps one whole version offline. When a new one takes over, the files of the
// old are gone, and a page that still runs it can't load the rest of itself: the workers of its radios don't start. So a
// new version waits until no page has a radio, and then comes in with a reload: when the app opens, when it is out of
// sight, or when the user asks for it at the bottom of the page. Closing every page lets it in too.
import { useSyncExternalStore } from "react";

/** What this page's radios do: a reload would interrupt "working", and only the user may ask for it at "idle". */
export type RadioUse = "none" | "idle" | "working";
/** `elsewhere`: the update was asked for, but another page has a radio. */
export type UpdateState = { waiting: boolean; radio: RadioUse; elsewhere: boolean };

/** What of the browser this needs, so that the tests can stand in for it. */
export type Env = {
  workers?: Pick<ServiceWorkerContainer, "getRegistration" | "register" | "addEventListener"> & { readonly controller: unknown };
  locks: Pick<LockManager, "request">;
  /** The files of the version this page runs are still kept offline. */
  kept(): Promise<boolean>;
  hidden(): boolean;
  onHidden(f: () => void): void;
  /** The page is here by a reload, so another one would not help. */
  reloaded(): boolean;
  reload(): void;
};

/** Held by every page with a radio, shared between them. */
const LOCK = "sdretriever.radio";
const CHECK_MS = 3600e3;
/** A page goes out of sight just when another opens, and that one needs its files to load. */
const HIDDEN_MS = 60e3;
/** Chrome lets the new version in within a second, or after half a minute when it was asked in the middle of a download. */
const TAKEOVER_MS = 60e3;
/** How long the app may put off opening for that. */
const OPENING_MS = 2000;

export class Updates {
  private state: UpdateState = { waiting: false, radio: "none", elsewhere: false };
  private listeners = new Set<() => void>();
  private reg?: ServiceWorkerRegistration;
  private lock: { free: () => void; freed: Promise<unknown> } | null = null;
  /** The browser gives a lock back a moment after it is freed, and asking for it earlier would be in vain. */
  private freed: Promise<unknown> = Promise.resolve();
  private taking = false;
  private reloading = false;
  /** Another page let the new version in, so this one runs without its files. */
  private left = false;
  private env: () => Env;

  constructor(env: () => Env) {
    this.env = env;
  }

  subscribe = (f: () => void) => {
    this.listeners.add(f);
    return () => void this.listeners.delete(f);
  };
  now = () => this.state;

  private set(patch: Partial<UpdateState>) {
    this.state = { ...this.state, ...patch };
    for (const f of this.listeners) f();
  }

  /** Called before the page opens a radio. True: a version that waited is coming in, and the page is about to reload. */
  async start(): Promise<boolean> {
    const { workers, onHidden, kept, reloaded } = this.env();
    if (!workers) return false;
    let had = !!workers.controller;
    workers.addEventListener("controllerchange", () => {
      const first = !had;
      had = true;
      if (first) return;
      this.left = true;
      if (this.state.radio === "none") this.reload();
      else this.set({ waiting: true });
    });
    onHidden(() => setTimeout(() => this.settle(), HIDDEN_MS));
    this.reg = await workers.getRegistration();
    const { active } = this.reg ?? {};
    if (active?.state === "activating") await new Promise((r) => active.addEventListener("statechange", r, { once: true }));
    // the new version came in while this page was loading, before it could notice
    if (workers.controller && !this.left && !(await kept())) {
      this.left = true;
      if (!reloaded()) {
        this.reload();
        return true;
      }
      this.set({ waiting: true });
    }
    await Promise.race([this.take(), new Promise((r) => setTimeout(r, OPENING_MS))]);
    return this.reloading;
  }

  /** Registers the service worker and keeps looking for new versions. */
  async register(url: string) {
    const reg = await this.env().workers?.register(url);
    if (!reg) return;
    this.reg = reg;
    const watch = (next: ServiceWorker | null) =>
      next?.addEventListener("statechange", () => {
        // without an active one it is the first version, not a new one
        if (next.state === "installed" && reg.active) this.found();
      });
    watch(reg.installing);
    reg.addEventListener("updatefound", () => watch(reg.installing));
    if (reg.waiting) this.found();
    setInterval(() => void reg.update().catch(() => {}), CHECK_MS); // offline it fails, and the next one may not
  }

  private found() {
    this.set({ waiting: true });
    this.settle();
  }

  /** What the radios of this page do now. */
  radio(use: RadioUse) {
    if (use === this.state.radio) return;
    this.set({ radio: use, elsewhere: false });
    if (use === "none") this.free();
    else this.hold();
    this.settle();
  }

  /** Lets a waiting version in when nobody would notice. */
  private settle() {
    if (!this.state.waiting || this.state.radio !== "none" || !this.env().hidden()) return;
    if (this.left) this.reload();
    else void this.take();
  }

  /** The user asks for the new version. */
  async update() {
    if (this.state.radio === "working") return;
    if (this.left) this.reload();
    else await this.take(() => this.set({ elsewhere: true }));
  }

  private reload() {
    if (this.reloading) return;
    this.reloading = true;
    this.env().reload();
  }

  private hold() {
    if (this.lock) return;
    let free!: () => void;
    const held = new Promise<void>((r) => (free = r));
    this.lock = { free, freed: this.env().locks.request(LOCK, { mode: "shared" }, () => held) };
  }

  private free() {
    if (!this.lock) return;
    this.lock.free();
    this.freed = this.lock.freed;
    this.lock = null;
  }

  /** Lets the waiting version in and reloads, unless a page has a radio. */
  private async take(refused?: () => void) {
    const next = this.reg?.waiting;
    if (!next || this.taking) return;
    this.taking = true;
    try {
      this.free();
      await this.freed;
      const taken = await this.env().locks.request(LOCK, { ifAvailable: true }, async (lock) => {
        if (!lock) {
          refused?.();
          return false;
        }
        const active = new Promise<boolean>((done) => {
          next.addEventListener("statechange", () => next.state === "activated" && done(true));
          setTimeout(() => done(false), TAKEOVER_MS);
        });
        next.postMessage({ type: "SKIP_WAITING" });
        return active;
      });
      if (taken) this.reload();
    } finally {
      this.taking = false;
      if (this.state.radio !== "none") this.hold();
    }
  }
}

export const updates = new Updates(() => ({
  workers: navigator.serviceWorker,
  locks: navigator.locks,
  kept: async () => !!(await caches.match(import.meta.url)),
  hidden: () => document.hidden,
  onHidden: (f) => document.addEventListener("visibilitychange", () => document.hidden && f()),
  reloaded: () => (performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined)?.type === "reload",
  reload: () => location.reload(),
}));

/** The build draws the landing page with nothing waiting, and the first render in the browser has to be the same. */
const NOTHING: UpdateState = { waiting: false, radio: "none", elsewhere: false };
export const useUpdates = () => useSyncExternalStore(updates.subscribe, updates.now, () => NOTHING);
