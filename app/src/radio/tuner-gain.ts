// The gain of a radio without a hardware sweep: set by hand, or automatic, chosen for each step of the sweep from how
// loud the step was and for a capture or a stream from short probes.
import type { GainScale, Tuner } from "./tuner.ts";

/** Streaming level aimed at, RMS of the u8 samples around 127.5: about -16 dBFS, as HackRF's captures. */
export const TARGET_RMS = 20;
/** For pulses between long quiet stretches (aircraft, sensors, APRS, DMR, sondes): noise this low leaves them 20 dB
 *  of headroom. */
export const PULSE_RMS = 6;
/** Clipped samples a level probe tolerates. */
const CLIP = 0.002;
/** Clipping hides how loud it really is: down by at least this much, dB. */
const CLIPPED_DB = 7;
/** Room for bursts remembered at most: one loud burst must not leave every later capture there a few levels high
 *  (noise 20 dB under TARGET_RMS still spans several of the 8 bits' levels). */
const MAX_ROOM_DB = 20;
/** Automatic sweep: a step goes up a notch when it stayed under this RMS (a notch of an RTL-SDR is 1.5× the RMS, so it
 *  lands well short of clipping and the gain settles instead of see-sawing). */
const RAISE_BELOW_RMS = 15;

export class TunerGain {
  /** The scan's gain setting: dB, or null for automatic. */
  setting: number | null = null;
  private readonly scale: GainScale;
  /** The automatic sweep's gain wherever nothing is too loud; raised after a pass whose loudest step had plenty of
   *  room. */
  private auto: number;
  /** Steps of the automatic sweep with a gain of their own, lower: a strong transmitter clipped them (DVB-T, LTE next
   *  door). Keyed by the step's centre in 100 kHz. One loud band no longer deafens the whole sweep. */
  private readonly steps = new Map<number, number>();
  /** The loudest RMS of a step at `auto` in this pass. */
  private passRms = 0;
  /** Streaming gain that worked, and the highest one that did not clip, per 10 MHz. */
  private readonly memory = new Map<number, number>();
  private readonly ceiling = new Map<number, number>();
  /** How far under the target samples finer than 8 bits are brought for bursts that clipped, dB, per 10 MHz. */
  private readonly room = new Map<number, number>();
  /** The same for the stream running now. */
  private roomNow = 0;

  constructor(scale: GainScale) {
    this.scale = scale;
    this.auto = scale.reference;
  }

  private quant(g: number): number {
    const { step, max } = this.scale;
    return Math.max(0, Math.min(max, Math.round(g / step) * step));
  }

  // ---------- sweep ----------

  /** The gain of the sweep's step at `hz`. */
  step(hz: number): number {
    return this.setting ?? this.steps.get(Math.round(hz / 1e5)) ?? this.auto;
  }

  /** How far something received at `g` is above the scale of the sweep's rows: they are at the reference gain
   *  (automatic) or at the gain set by hand. */
  above(g: number): number {
    return g - (this.setting ?? this.scale.reference);
  }

  /** The sweep's gain around `hz`: a streaming probe starts from it. */
  private near(hz: number): number {
    if (this.setting !== null) return this.setting;
    for (const [k, g] of this.steps) if (Math.abs(k * 1e5 - hz) < 1e6) return g;
    return this.auto;
  }

  /** A step of the automatic sweep measured at `g`, for its next pass: down where it clipped (to about the streaming
   *  level, at least two notches of an RTL-SDR), back up a notch at a time once there is room, never above the sweep's
   *  gain. */
  measured(hz: number, g: number, rms: number, clip: number) {
    const key = Math.round(hz / 1e5);
    if (g === this.auto) this.passRms = Math.max(this.passRms, rms);
    let next = g;
    if (clip > CLIP) next = this.quant(Math.min(g - CLIPPED_DB, g + 20 * Math.log10(TARGET_RMS / rms)));
    else if (g < this.auto && rms < RAISE_BELOW_RMS) next = g + this.scale.step;
    if (next >= this.auto) this.steps.delete(key);
    else this.steps.set(key, next);
  }

  /** After a pass of the automatic sweep: its gain up a notch if even the loudest step at it had plenty of room (a weak
   *  antenna, a quiet place); loud steps have their own. Lowered steps side by side (one DVB-T multiplex, a band of
   *  LTE carriers) share the lowest gain among them: a tuner's notches are not quite what they say (3.5 dB on the
   *  R820T), so steps of one wide transmitter at different gains make a staircase the detector cuts into pieces. */
  passed(stepHz: number) {
    if (this.setting === null && this.passRms > 0 && this.passRms < RAISE_BELOW_RMS && this.auto < this.scale.sweepMax) {
      this.auto = this.quant(this.auto + this.scale.step);
    }
    this.passRms = 0;
    const keys = [...this.steps.keys()].sort((a, b) => a - b);
    const next = stepHz / 1e5 + 1;
    for (let i = 0; i < keys.length; ) {
      let j = i + 1;
      while (j < keys.length && keys[j] - keys[j - 1] <= next) j++;
      const run = keys.slice(i, j);
      const low = Math.min(...run.map((k) => this.steps.get(k)!));
      for (const k of run) this.steps.set(k, low);
      i = j;
    }
  }

  // ---------- streaming ----------

  /** The gain that brings what is at `centerHz` to about `target` RMS without clipping, from a few short probes; the
   *  radio must be tuned and at its rate. Starts from what worked here before and stays under the highest gain that
   *  did not clip here (a capture that clipped lowered it). `bursts`: what counts comes and goes, so samples finer than
   *  8 bits get their noise at PULSE_RMS. By their level now they would have no room for what begins later, or stay
   *  too quiet for good if something was on the air during the probes. */
  async forStream(t: Tuner, centerHz: number, target = TARGET_RMS, bursts = false): Promise<number> {
    const key = Math.round(centerHz / 10e6);
    const { step, max, streamMax, enoughRms } = this.scale;
    const ceiling = Math.min(this.ceiling.get(key) ?? max, streamMax);
    // where any gain without clipping will do, from the top: nothing would bring back up one set low for the sweep
    let g = Math.min(ceiling, this.quant(enoughRms ? max : (this.memory.get(key) ?? this.near(centerHz))));
    await t.flush();
    for (let i = 0; i < 4; i++) {
      await t.setGain(g);
      const { rms, clip } = await t.probe();
      const off = 20 * Math.log10(target / Math.max(rms, 0.5));
      // within a notch of the target is close enough: the notches are uneven, closer see-saws between two of them
      if (clip <= CLIP && (Math.abs(off) <= step || (enoughRms && rms < enoughRms))) break;
      let next = g + off;
      if (clip > CLIP) next = Math.min(next, g - CLIPPED_DB);
      next = Math.min(ceiling, this.quant(next));
      if (next === g) break;
      g = next;
      if (i === 3) await t.setGain(g);
    }
    this.roomNow = this.room.get(key) ?? 0;
    await t.fit?.((bursts ? PULSE_RMS : target) / 10 ** (this.roomNow / 20), bursts);
    this.memory.set(key, g);
    return g;
  }

  /** A capture clipped at `g` here (`clip`: the share of its samples): lowers what is used here from now on, for the
   *  next try too. Returns its gain. */
  async backOff(t: Tuner, centerHz: number, g: number, clip: number): Promise<number> {
    const key = Math.round(centerHz / 10e6);
    const down = (share: number) => (share > 0.2 ? 3 : share > 0.02 ? 2 : 1) * CLIPPED_DB;
    // finer samples may have fitted the radio and not the 8 bits made of them: its gain stays then
    const inRadio = t.clipped?.() ?? clip;
    const next = inRadio > CLIP ? this.quant(g - down(inRadio)) : g;
    this.ceiling.set(key, next);
    this.memory.set(key, next);
    await t.setGain(next);
    if (t.fit) {
      this.roomNow += Math.max(down(clip), t.overDb?.() ?? 0);
      this.room.set(key, Math.min(this.roomNow, MAX_ROOM_DB));
      await t.fit(TARGET_RMS / 10 ** (this.roomNow / 20), false);
    }
    return next;
  }
}
