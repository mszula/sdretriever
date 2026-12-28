// The version of a build, for example 0.1.136: the first two numbers are from package.json and raised by hand, the third
// is the number of commits. So every push to main has a number of its own, and nobody has to raise it. The footer shows
// it (src/version.ts), and version.json says which version an address serves.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

import type { Plugin } from "vite";

import type { Version } from "../src/version.ts";

const git = (...args: string[]) => execFileSync("git", args, { cwd: import.meta.dirname, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();

/** `preview`: which preview it is, for example pr.12, so that nobody takes it for the published version. */
function versionNow(preview?: string): Version {
  const { version } = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")) as { version: string };
  const base = version.split(".").slice(0, 2).join(".");
  try {
    // a shallow clone has only some of the commits, so counting them would give a wrong number
    if (git("rev-parse", "--is-shallow-repository") !== "false") return { version: base, commit: "", date: "" };
    const changed = git("status", "--porcelain", "--untracked-files=no") !== "";
    return {
      version: `${base}.${git("rev-list", "--count", "HEAD")}${preview ? `-${preview}` : ""}${changed ? "+local" : ""}`,
      commit: git("rev-parse", "HEAD"),
      date: git("show", "--no-patch", "--format=%cs", "HEAD"),
    };
  } catch {
    return { version: base, commit: "", date: "" }; // the code without its repository
  }
}

export function appVersion(preview?: string): Plugin {
  let now: Version;
  return {
    name: "sdretriever-version",
    config(_, { command }) {
      // the dev server runs for days, and its number would be the one from its start
      now = command === "serve" ? { version: "dev", commit: "", date: "" } : versionNow(preview);
      return { define: { __VERSION__: JSON.stringify(now) } };
    },
    generateBundle() {
      this.emitFile({ type: "asset", fileName: "version.json", source: `${JSON.stringify(now)}\n` });
    },
  };
}
