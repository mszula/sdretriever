// Owns the HackRF: WebUSB transfers and sweep assembly (Rust/WASM) run here, off the UI thread.
import init, { HackrfSweep, fft_size, sweep_range_mhz } from "../dsp/pkg/eter_dsp.js";
import { HackRF, SWEEP } from "./hackrf.ts";
import { scope } from "./scope.ts";
import { findDevice, type FromRadio, type ScanSettings, type ToRadio } from "./protocol.ts";

const ready = init();
let radio: HackRF | null = null;
let assembler: HackrfSweep | null = null;
let sweep = 0;

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

async function open(vendorId: number, productId: number, serial: string) {
  await ready;
  radio = await HackRF.open(await findDevice(vendorId, productId, serial));
  const [board, firmware] = await Promise.all([radio.board(), radio.firmware()]);
  post({ type: "opened", name: board, detail: firmware, minHz: 1e6, maxHz: 6000e6 });
}

async function scan(s: ScanSettings) {
  if (!radio) throw new Error("HackRF is not open");
  const r = radio;
  const [lo, hi] = sweep_range_mhz(Math.max(1, Math.floor(s.loMhz)), Math.min(6000, Math.ceil(s.hiMhz)), 20);
  assembler?.free();
  const asm = new HackrfSweep(lo, hi, fft_size(SWEEP.sampleRate, s.binHz), SWEEP.sampleRate);
  assembler = asm;
  post({ type: "grid", grid: { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() } });
  let lastT = performance.now();
  let lastBytes = 0;
  await r.startSweep([[lo, hi]], s.hackrf, (d) => {
    if (assembler !== asm) return;
    if (asm.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength)) === 0) return;
    const row = asm.take_row();
    if (!row) return;
    const now = performance.now();
    const mbps = (r.bytes - lastBytes) / (now - lastT) / 1000;
    post({ type: "row", row, partial: false, sweep: ++sweep, sweepMs: now - lastT, mbps }, [row.buffer]);
    lastT = now;
    lastBytes = r.bytes;
  });
  r.done().catch((e) => post({ type: "error", message: `HackRF: ${e?.message ?? e}` }));
}

onmessage = async (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  try {
    if (m.type === "open") await open(m.vendorId, m.productId, m.serial);
    else if (m.type === "scan") await scan(m.settings);
    else if (m.type === "stop") {
      await radio?.stop();
      post({ type: "stopped" });
    } else if (m.type === "close") {
      await radio?.close();
      radio = null;
      post({ type: "closed" });
    }
  } catch (err) {
    post({ type: "error", message: err instanceof Error ? err.message : String(err) });
  }
};
