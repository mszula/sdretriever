// IQ recordings as SigMF (sigmf.org): a ".sigmf" archive is a tar holding a directory with the samples
// ("<name>.sigmf-data", here HackRF's signed 8-bit I/Q, datatype ci8) and their description ("<name>.sigmf-meta",
// JSON). GNU Radio, inspectrum, SDRangel and the sigmf Python package open it.

export type RecordingInfo = {
  /** File name without extension: frequency and time, no spaces. */
  name: string;
  sampleRate: number;
  centerHz: number;
  /** The signal's own frequency (the capture may be centred beside it). */
  signalHz: number;
  /** When the first sample was taken. */
  start: Date;
  hw: string;
  /** The recorded signal's edges, Hz. */
  lowerHz: number;
  upperHz: number;
  /** What it was recognised as, and why (annotation label and comment). */
  label?: string;
  comment?: string;
  /** Where, if the user turned location on. */
  geo?: { lat: number; lon: number; altitude?: number };
};

export function sigmfMeta(info: RecordingInfo, samples: number): object {
  const global: Record<string, unknown> = {
    "core:datatype": "ci8",
    "core:sample_rate": info.sampleRate,
    "core:version": "1.0.0",
    "core:hw": info.hw,
    "core:recorder": "SDRetriever",
    "core:description": `${info.label ? `${info.label}, ` : ""}${(info.signalHz / 1e6).toFixed(4)} MHz`,
  };
  if (info.geo) {
    global["core:geolocation"] = {
      type: "Point",
      coordinates: info.geo.altitude !== undefined ? [info.geo.lon, info.geo.lat, info.geo.altitude] : [info.geo.lon, info.geo.lat],
    };
  }
  const annotation: Record<string, unknown> = {
    "core:sample_start": 0,
    "core:sample_count": samples,
    "core:freq_lower_edge": Math.round(info.lowerHz),
    "core:freq_upper_edge": Math.round(info.upperHz),
  };
  if (info.label) annotation["core:label"] = info.label;
  if (info.comment) annotation["core:comment"] = info.comment;
  return {
    global,
    captures: [{ "core:sample_start": 0, "core:frequency": Math.round(info.centerHz), "core:datetime": info.start.toISOString() }],
    annotations: [annotation],
  };
}

const enc = new TextEncoder();

/** One ustar header block for a regular file or directory. */
function header(name: string, size: number, dir: boolean, mtime: number): Uint8Array<ArrayBuffer> {
  const h = new Uint8Array(512);
  const put = (off: number, len: number, s: string) => h.set(enc.encode(s).subarray(0, len), off);
  const octal = (v: number, len: number) => v.toString(8).padStart(len - 1, "0") + "\0";
  put(0, 100, name);
  put(100, 8, dir ? "0000755\0" : "0000644\0");
  put(108, 8, "0000000\0");
  put(116, 8, "0000000\0");
  put(124, 12, octal(size, 12));
  put(136, 12, octal(Math.floor(mtime / 1000), 12));
  put(148, 8, "        "); // checksum is computed with this field as spaces
  put(156, 1, dir ? "5" : "0");
  put(257, 6, "ustar\0");
  put(263, 2, "00");
  const sum = h.reduce((a, b) => a + b, 0);
  put(148, 8, sum.toString(8).padStart(6, "0") + "\0 ");
  return h;
}

/** A tar of directories and files (names up to 100 bytes). */
export function tar(entries: { name: string; data?: Uint8Array<ArrayBuffer> }[], mtime = Date.now()): Blob {
  const parts: BlobPart[] = [];
  for (const e of entries) {
    const dir = e.data === undefined;
    const size = e.data?.length ?? 0;
    parts.push(header(e.name, size, dir, mtime));
    if (e.data) {
      parts.push(e.data);
      const pad = (512 - (size % 512)) % 512;
      if (pad) parts.push(new Uint8Array(pad));
    }
  }
  parts.push(new Uint8Array(1024)); // end of archive
  return new Blob(parts, { type: "application/x-tar" });
}

/** The ".sigmf" archive of a cs8 capture. */
export function sigmfArchive(info: RecordingInfo, cs8: ArrayBuffer): { file: string; blob: Blob; meta: object } {
  const meta = sigmfMeta(info, cs8.byteLength / 2);
  const blob = tar(
    [
      { name: `${info.name}/` },
      { name: `${info.name}/${info.name}.sigmf-meta`, data: enc.encode(JSON.stringify(meta, null, 2)) },
      { name: `${info.name}/${info.name}.sigmf-data`, data: new Uint8Array(cs8) },
    ],
    info.start.getTime(),
  );
  return { file: `${info.name}.sigmf`, blob, meta };
}

/** "sdretriever_433.920MHz_20261203T184512Z": frequency and UTC time, safe as a file name. */
export function recordingName(centerHz: number, start: Date): string {
  const t = start.toISOString().replace(/[-:]/g, "").replace(/\.\d+Z$/, "Z");
  return `sdretriever_${(centerHz / 1e6).toFixed(3)}MHz_${t}`;
}
