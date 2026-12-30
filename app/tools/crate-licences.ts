// The licences of the Rust crates that are compiled into the DSP module, as text for licences.txt. Vite collects those of
// the npm packages and knows nothing of these. Cargo says which crates they are and where their sources lie.
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";

type Metadata = {
  packages: { id: string; name: string; version: string; license: string | null; manifest_path: string; targets: { kind: string[] }[] }[];
  resolve: { root: string; nodes: { id: string; deps: { pkg: string; dep_kinds: { kind: string | null }[] }[] }[] };
};

export function crateLicences(): string {
  const args = ["metadata", "--format-version", "1", "--locked", "--filter-platform", "wasm32-unknown-unknown"];
  const cwd = join(import.meta.dirname, "../../dsp");
  const { packages, resolve } = JSON.parse(execFileSync("cargo", args, { cwd, encoding: "utf8", maxBuffer: 2 ** 26 })) as Metadata;
  const crates = new Map(packages.map((p) => [p.id, p]));
  const deps = new Map(resolve.nodes.map((n) => [n.id, n.deps]));

  // what the module is linked from: not the crates of tests and build scripts, nor macros, which run in the compiler
  const linked = new Set<string>();
  const follow = (id: string) => {
    for (const { pkg, dep_kinds } of deps.get(id) ?? []) {
      const macro = crates.get(pkg)!.targets.some((t) => t.kind.includes("proc-macro"));
      if (linked.has(pkg) || macro || !dep_kinds.some((k) => k.kind === null)) continue;
      linked.add(pkg);
      follow(pkg);
    }
  };
  follow(resolve.root);

  // crates of one project share a text, so each text comes once, under all their names
  const texts = new Map<string, string[]>();
  for (const id of linked) {
    const { name, version, license, manifest_path } = crates.get(id)!;
    const dir = dirname(manifest_path);
    const files = readdirSync(dir).filter((f) => /^(licen[cs]e|copying|notice|unlicense)/i.test(f));
    // of "MIT OR Apache-2.0" we take MIT
    const chosen = files.some((f) => /mit/i.test(f)) ? files.filter((f) => !/apache/i.test(f)) : files;
    if (chosen.length === 0) throw new Error(`The crate ${name} ${version} (${license}) has no licence file, add its text to LICENSES/`);
    const text = chosen.sort().map((f) => readFileSync(join(dir, f), "utf8").trim()).join("\n\n");
    texts.set(text, [...(texts.get(text) ?? []), `${name} ${version} (${license})`]);
  }
  return [...texts]
    .map(([text, names]) => [names.sort().join(", "), text] as const)
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([names, text]) => `## ${names}\n\n${text}`)
    .join("\n\n");
}
