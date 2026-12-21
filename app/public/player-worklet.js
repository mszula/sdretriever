// Plays audio chunks posted from the main thread: mono, or interleaved stereo (`channels` 2). A ring buffer per
// channel absorbs the jitter of USB transfers; when it runs dry the output is silent instead of repeating, and when
// it overfills the oldest audio is dropped.
class Player extends AudioWorkletProcessor {
  constructor() {
    super();
    this.left = new Float32Array(sampleRate * 4);
    this.right = new Float32Array(sampleRate * 4);
    this.read = 0;
    this.write = 0;
    this.filled = 0;
    this.started = false;
    this.port.onmessage = (e) => {
      const { samples: s, channels } = e.data;
      const stereo = channels === 2;
      const n = stereo ? s.length >> 1 : s.length;
      const len = this.left.length;
      for (let i = 0; i < n; i++) {
        const l = stereo ? s[2 * i] : s[i];
        this.left[this.write] = l;
        this.right[this.write] = stereo ? s[2 * i + 1] : l;
        this.write = (this.write + 1) % len;
      }
      this.filled = Math.min(len, this.filled + n);
      if (this.filled === len) this.read = this.write;
    };
  }

  process(_inputs, outputs) {
    const out = outputs[0][0];
    const right = outputs[0][1];
    // wait for ~400 ms of audio before starting, so the jitter of USB transfers does not stutter
    if (!this.started && this.filled < sampleRate * 0.4) return true;
    this.started = true;
    for (let i = 0; i < out.length; i++) {
      if (this.filled > 0) {
        out[i] = this.left[this.read];
        if (right) right[i] = this.right[this.read];
        this.read = (this.read + 1) % this.left.length;
        this.filled--;
      } else {
        out[i] = 0;
        if (right) right[i] = 0;
        this.started = false;
      }
    }
    for (let c = 2; c < outputs[0].length; c++) outputs[0][c].set(out);
    return true;
  }
}

registerProcessor("sdretriever-player", Player);
