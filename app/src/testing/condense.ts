// A worker's record (worker-host.ts) made short enough to keep: runs of USB traffic as their number and a digest, and
// messages without what the DSP found, which may change with it.
import { createHash } from "node:crypto";

const USB = /^(open|close|claim|release|clearHalt|out|in|bulk)\b/;

/** A message with its own numbers and texts: samples as how many bytes, anything nested as "…". */
function outline(json: string): string {
  const m = JSON.parse(json) as Record<string, unknown>;
  return Object.entries(m)
    .map(([k, v]) => {
      if (typeof v === "number") return `${k}=${Number.isInteger(v) ? v : v.toPrecision(4)}`;
      const samples = typeof v === "string" && /^(\w+ \d+) [0-9a-f]{12}$/.exec(v);
      if (samples) return `${k}=[${samples[1]}]`;
      return `${k}=${typeof v === "object" && v !== null ? "…" : v}`;
    })
    .join(" ");
}

/** `lines`: "<ms> <what happened>", or "== <a part of the script>". */
export function condense(lines: string[]): string[] {
  const out: string[] = [];
  let usb: string[] = [];
  let since = "";
  const flush = () => {
    if (!usb.length) return;
    const bulk = usb.filter((l) => l.startsWith("bulk")).length;
    const hash = createHash("sha1").update(usb.join("\n")).digest("hex").slice(0, 10);
    out.push(`${since} usb: ${usb.length - bulk} commands, ${bulk} reads, ${hash}`);
    usb = [];
  };
  for (const line of lines) {
    const space = line.indexOf(" ");
    const [at, what] = [line.slice(0, space), line.slice(space + 1)];
    if (at !== "==" && USB.test(what)) {
      if (!usb.length) since = at;
      usb.push(what);
      continue;
    }
    flush();
    const json = what.indexOf("{");
    out.push(at === "==" || json < 0 || what.startsWith("send") ? line : `${at} ${what.slice(0, json)}${outline(what.slice(json))}`);
  }
  flush();
  return out;
}
