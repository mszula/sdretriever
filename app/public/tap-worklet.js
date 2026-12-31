// Hands what a media element plays back to the page as samples, 100 ms at a time: mono, or interleaved stereo. Nothing
// goes on to the speakers from here (element-sound.ts).
class Tap extends AudioWorkletProcessor {
  constructor({ processorOptions }) {
    super();
    this.channels = processorOptions.channels;
    this.chunk = new Float32Array(this.channels * Math.round(sampleRate / 10));
    this.filled = 0;
  }

  process([input], [output]) {
    // without a channel there is silence, and it counts too
    const n = output[0].length;
    for (let i = 0; i < n; i++) {
      for (let c = 0; c < this.channels; c++) this.chunk[this.filled++] = (input[c] ?? input[0])?.[i] ?? 0;
      if (this.filled === this.chunk.length) {
        this.port.postMessage(this.chunk);
        this.filled = 0;
      }
    }
    return true;
  }
}

registerProcessor("sdretriever-tap", Tap);
