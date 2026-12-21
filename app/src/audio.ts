// Audio out for listening. The context runs at the demodulator's rate (e.g. 45.6 kHz) and Chrome resamples
// to the sound card, so the worker never has to.

export class AudioPlayer {
  private ctx: AudioContext | null = null;
  private node: AudioWorkletNode | null = null;
  private gain: GainNode | null = null;
  private rate = 0;
  private starting: Promise<void> | null = null;
  volume = 0.8;

  /** Must follow a click once (browsers only start audio after a user gesture). */
  async start(rate: number) {
    if (this.ctx && this.rate === rate) return;
    await this.stop();
    this.rate = rate;
    const ctx = new AudioContext({ sampleRate: rate });
    await ctx.audioWorklet.addModule("/player-worklet.js");
    const node = new AudioWorkletNode(ctx, "sdretriever-player", { outputChannelCount: [2] });
    const gain = ctx.createGain();
    gain.gain.value = this.volume;
    node.connect(gain).connect(ctx.destination);
    await ctx.resume();
    this.ctx = ctx;
    this.node = node;
    this.gain = gain;
  }

  /** Lazily starts at the rate of the first chunk; the click that asked to listen already unlocked audio.
   *  `channels`: 2 for interleaved stereo. */
  push(samples: Float32Array, rate: number, channels = 1) {
    if (!this.ctx || this.rate !== rate) {
      this.starting ??= this.start(rate).finally(() => (this.starting = null));
      return;
    }
    this.node?.port.postMessage({ samples, channels }, [samples.buffer]);
  }

  setVolume(v: number) {
    this.volume = v;
    if (this.gain) this.gain.gain.value = v;
  }

  async stop() {
    const ctx = this.ctx;
    this.ctx = null;
    this.node = null;
    this.gain = null;
    this.rate = 0;
    await ctx?.close();
  }
}
