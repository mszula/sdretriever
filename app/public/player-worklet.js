// Plays audio chunks posted from the main thread. A ring buffer absorbs the jitter of USB transfers; when it runs
// dry the output is silent instead of repeating, and when it overfills the oldest audio is dropped.
class Player extends AudioWorkletProcessor {
  constructor() {
    super();
    this.buf = new Float32Array(sampleRate * 4);
    this.read = 0;
    this.write = 0;
    this.filled = 0;
    this.started = false;
    this.port.onmessage = (e) => {
      const s = e.data;
      for (let i = 0; i < s.length; i++) {
        this.buf[this.write] = s[i];
        this.write = (this.write + 1) % this.buf.length;
      }
      this.filled = Math.min(this.buf.length, this.filled + s.length);
      if (this.filled === this.buf.length) this.read = this.write;
    };
  }

  process(_inputs, outputs) {
    const out = outputs[0][0];
    // wait for ~400 ms of audio before starting, so the jitter of USB transfers does not stutter
    if (!this.started && this.filled < sampleRate * 0.4) return true;
    this.started = true;
    for (let i = 0; i < out.length; i++) {
      if (this.filled > 0) {
        out[i] = this.buf[this.read];
        this.read = (this.read + 1) % this.buf.length;
        this.filled--;
      } else {
        out[i] = 0;
        this.started = false;
      }
    }
    for (let c = 1; c < outputs[0].length; c++) outputs[0][c].set(out);
    return true;
  }
}

registerProcessor("eter-player", Player);
