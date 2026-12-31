// Watching a TV programme live, in a radio worker: the channel's stream is cut into frames (TvCutter: DVB-T2's own, of
// the other systems stretches that overlap), each decoded in one of a few workers of its own (tv-frame.worker.ts), since
// one core does not keep up with a multiplex, the frames joined again in their order (TvWatch) into the multiplex's
// streams, and the programme's video sent on to the main thread, which decodes and shows it, with its sound: AC-3 and
// E-AC-3 decoded here, as no browser does, MPEG audio and AAC as they came.
import { TvCutter, TvWatch } from "../dsp/pkg/sdretriever_dsp.js";
import { FrameOrder } from "./frame-order.ts";
import type { FromRadio, TvGuideNews, TvSoundCodec, TvStatus, TvSystem } from "./protocol.ts";
import type { FromTvFrame, ToTvFrame } from "./tv-frame.worker.ts";

const STATUS_MS = 500;
/** The guide comes in small pieces for a minute or two, and each is written down with the whole visit. */
const GUIDE_MS = 4000;
/** Frames each worker may have waiting: past that a frame is dropped, so that the picture stays live when the computer
 *  does not keep up. */
const DEPTH = 2;
const EMPTY = new Uint8Array(0);

/** Workers for the frames: all cores but those the page and the radio take, at least two. */
const workerCount = () => Math.max(2, Math.min(6, (globalThis.navigator?.hardwareConcurrency ?? 4) - 2));

type FrameWorker = { worker: Worker; busy: number };

type Post = (m: FromRadio, t?: Transferable[]) => void;

/** What comes of a multiplex joined together: the programme's video and sound, and how it goes. */
class Programme {
  protected readonly watch: TvWatch;
  protected readonly post: Post;
  private lastStatus = 0;
  private lastGuide = performance.now() - GUIDE_MS / 2;
  service: number | null;

  constructor(watch: TvWatch, service: number | null, post: Post) {
    this.watch = watch;
    this.service = service;
    this.post = post;
    watch.select(service ?? -1);
  }

  /** Another programme of the multiplex: the stream goes on. */
  select(service: number | null) {
    this.service = service;
    this.watch.select(service ?? -1);
  }

  /** Twice a second. */
  protected tell(decodeMs: number | null, frameMs: number | null, workers: number) {
    const now = performance.now();
    if (now - this.lastStatus <= STATUS_MS) return;
    this.lastStatus = now;
    if (now - this.lastGuide > GUIDE_MS) {
      this.lastGuide = now;
      const news = this.watch.take_guide() as TvGuideNews | null;
      if (news?.channels.length) this.post({ type: "tvGuide", news });
    }
    this.post({ type: "tvStatus", status: this.watch.status() as TvStatus, decodeMs, frameMs, workers });
  }

  /** What is new of the programme. */
  protected pass() {
    const samples = this.watch.take_sound();
    if (samples.length) {
      const meta = this.watch.sound_meta();
      this.post({ type: "tvAudio", service: this.service, samples, meta }, [samples.buffer, meta.buffer]);
    }
    const coded = this.watch.take_coded();
    if (coded.length) {
      const [meta, codec] = [this.watch.coded_meta(), this.watch.sound_codec() as TvSoundCodec];
      this.post({ type: "tvCoded", service: this.service, data: coded.buffer as ArrayBuffer, meta, codec }, [coded.buffer, meta.buffer]);
    }
    const cells = this.watch.take_pages();
    if (cells.length) {
      const meta = this.watch.page_meta();
      this.post({ type: "tvPages", service: this.service, cells, meta }, [cells.buffer, meta.buffer]);
    }
    const cues = this.watch.take_cues();
    const cue = this.watch.cue_meta();
    if (cue.length) this.post({ type: "tvCues", service: this.service, data: cues.buffer as ArrayBuffer, meta: cue }, [cues.buffer, cue.buffer]);
    const data = this.watch.take_units();
    if (!data.length) return;
    const meta = this.watch.unit_meta();
    const [codec, interlaced] = [this.watch.codec() ?? null, this.watch.interlaced()];
    this.post({ type: "tvVideo", service: this.service, data: data.buffer as ArrayBuffer, meta, codec, interlaced }, [data.buffer, meta.buffer]);
  }

  free() {
    this.watch.free();
  }
}

/** The same from a radio that demodulates DVB-T itself: its transport stream, cut anywhere. */
export class TvPackets extends Programme {
  constructor(service: number | null, post: Post) {
    super(TvWatch.of_packets(), service, post);
  }

  push(stream: Uint8Array, merDb: number | null) {
    this.watch.push_packets(stream, merDb ?? Number.NaN);
    this.pass();
    this.tell(null, null, 0);
  }
}

export class TvChain extends Programme {
  private cutter: TvCutter;
  private workers: FrameWorker[] = [];
  private order = new FrameOrder<Uint8Array>();
  /** Where the frames not joined yet start in the stream (samples), in their order. */
  private starts: number[] = [];
  private seq = 0;
  /** A frame's decoding on average, and the time a frame stands for, ms. */
  private decodeMs: number | null = null;
  private frameMs: number | null = null;
  private lastStart: number | null = null;
  private readonly fs: number;
  readonly system: TvSystem;
  readonly freqHz: number;

  constructor(system: TvSystem, fs: number, freqHz: number, service: number | null, post: Post) {
    super(new TvWatch(system), service, post);
    this.system = system;
    this.fs = fs;
    this.freqHz = freqHz;
    this.cutter = new TvCutter(system, fs);
    for (let i = 0; i < workerCount(); i++) {
      const w: FrameWorker = { worker: new Worker(new URL("./tv-frame.worker.ts", import.meta.url), { type: "module" }), busy: 0 };
      w.worker.onmessage = (e: MessageEvent<FromTvFrame>) => this.back(w, e.data);
      this.workers.push(w);
    }
  }

  push(cs8: Uint8Array) {
    const n = this.cutter.push(cs8);
    for (let i = 0; i < n; i++) {
      const cs = this.cutter.take();
      if (!cs) break;
      const meta = this.cutter.meta();
      const start = meta[0];
      if (this.lastStart !== null && start > this.lastStart) this.frameMs = ((start - this.lastStart) / this.fs) * 1000;
      this.lastStart = start;
      this.starts.push(start);
      this.send({ seq: this.seq++, system: this.system, fs: this.fs, cs8: cs, meta });
    }
    this.tell(this.decodeMs, this.frameMs, this.workers.length);
  }

  override free() {
    for (const w of this.workers) w.worker.terminate();
    this.workers = [];
    this.cutter.free();
    super.free();
  }

  /** To the least busy worker, or lost when all have enough waiting. */
  private send(m: ToTvFrame) {
    const w = this.workers.reduce((a, b) => (b.busy < a.busy ? b : a));
    if (w.busy >= DEPTH) return this.joined(this.order.done(m.seq, null));
    w.busy++;
    w.worker.postMessage(m, [m.cs8.buffer]);
  }

  private back(w: FrameWorker, m: FromTvFrame) {
    w.busy--;
    this.decodeMs = this.decodeMs === null ? m.ms : this.decodeMs * 0.9 + m.ms * 0.1;
    this.joined(this.order.done(m.seq, m.frame));
  }

  private joined(frames: (Uint8Array | null)[]) {
    if (!frames.length) return;
    for (const f of frames) this.watch.push(f ?? EMPTY, this.starts.shift()!);
    this.pass();
  }
}
