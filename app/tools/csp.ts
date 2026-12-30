// The Content-Security-Policy of the published app. Everything SDRetriever shows was received from the air, so if a name
// ever got into the page as markup, the policy is what keeps it from running. It allows the app's own files, the one
// script written into index.html (by its hash), the tiles of the maps, the orbits of satellites, and Umami when the build
// counts visits.
//
// The build adds it to dist/_headers, which Cloudflare reads, and `npm run preview` sends the same. The dev server sends
// none, because Vite puts scripts of its own into the page.
import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

import type { Plugin } from "vite";

import { ORBITS, TILES } from "../src/project.ts";

const NAME = "Content-Security-Policy";

/** The policy for a page with this HTML; `counter` is the address of the script that counts visits. */
export function policy(html: string, counter?: string): string {
  // scripts with a type other than "module" are data for search engines, which the browser never runs
  const inline = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map(([, text]) => `'sha256-${createHash("sha256").update(text).digest("base64")}'`);
  if (!inline.length) throw new Error("index.html has no script of its own to allow");
  const visits = counter ? [new URL(counter).origin] : [];
  const rules: Record<string, string[]> = {
    "default-src": ["'self'"],
    "script-src": ["'self'", "'wasm-unsafe-eval'", ...inline, ...visits],
    // the landing page is drawn at build time with style attributes; <style> elements stay out
    "style-src": ["'self'"],
    "style-src-attr": ["'unsafe-inline'"],
    // pictures and sounds the app received or recorded are kept as blobs and data addresses
    "img-src": ["'self'", "data:", "blob:", new URL(TILES).origin],
    "media-src": ["'self'", "blob:"],
    "connect-src": ["'self'", new URL(ORBITS).origin, ...visits],
    "object-src": ["'none'"],
    "base-uri": ["'none'"],
    "form-action": ["'none'"],
    "frame-ancestors": ["'none'"],
  };
  return Object.entries(rules)
    .map(([name, from]) => `${name} ${from.join(" ")}`)
    .join("; ");
}

export function csp(counter?: string): Plugin {
  let dist = "";
  return {
    name: "sdretriever-csp",
    configResolved({ root, build }) {
      dist = resolve(root, build.outDir);
    },
    writeBundle() {
      const file = join(dist, "_headers");
      // the last rule in public/_headers is the one for every address
      writeFileSync(file, `${readFileSync(file, "utf8").trimEnd()}\n  ${NAME}: ${policy(readFileSync(join(dist, "index.html"), "utf8"), counter)}\n`);
    },
    configurePreviewServer(server) {
      const file = join(dist, "_headers");
      const value = existsSync(file) && readFileSync(file, "utf8").match(new RegExp(`^ *${NAME}: (.*)$`, "m"))?.[1];
      if (!value) return;
      server.middlewares.use((_, res, next) => {
        res.setHeader(NAME, value);
        next();
      });
    },
  };
}
