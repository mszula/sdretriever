import { createHash } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { VitePWA } from "vite-plugin-pwa";

import { crateLicences } from "./tools/crate-licences.ts";
import { csp } from "./tools/csp.ts";
import { staticLanding } from "./tools/static-landing.ts";
import { appVersion } from "./tools/version.ts";

// Cross-origin isolation: needed later for SharedArrayBuffer ring buffers between workers. "credentialless"
// rather than "require-corp", so map tiles (served without CORP headers) still load, just without cookies.
// The published app gets the same from public/_headers.
const isolation = {
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Embedder-Policy": "credentialless",
};

// Dev only: the app's recent IQ captures to ../skany/dumps (store.dumpCaptures()), for looking at them natively
const dumps: Plugin = {
  name: "sdretriever-dumps",
  configureServer(server) {
    const dir = resolve(__dirname, "../skany/dumps");
    server.middlewares.use("/__dump", (req, res) => {
      if (req.method !== "POST") {
        res.statusCode = 405;
        res.end();
        return;
      }
      const name = (new URL(req.url ?? "", "http://x").searchParams.get("name") ?? "capture.cs8").replace(/[^\w.-]/g, "_");
      const chunks: Buffer[] = [];
      req.on("data", (c: Buffer) => chunks.push(c));
      req.on("end", () => {
        mkdirSync(dir, { recursive: true });
        writeFileSync(join(dir, name), Buffer.concat(chunks));
        res.end(join(dir, name));
      });
    });
  },
};

// The licences go out with the app as one text file, linked from the settings: ours, the third-party notices with the
// licences they refer to, the font's, the Rust crates of the DSP module, and the packages of the main bundle, which Vite
// writes there first (build.license)
const LICENCES = "licences.txt";
const licences: Plugin = {
  name: "sdretriever-licences",
  apply: "build",
  writeBundle({ dir }) {
    const root = resolve(__dirname, "..");
    const out = join(dir!, LICENCES);
    const read = (file: string) => readFileSync(file, "utf8");
    const parts = [
      ...["THIRD-PARTY-NOTICES.md", "LICENSE", ...readdirSync(join(root, "LICENSES")).map((f) => `LICENSES/${f}`)].map((f) => [f, read(join(root, f))]),
      ["Radio Canada, the typeface", read(resolve(__dirname, "node_modules/@fontsource-variable/radio-canada/LICENSE"))],
      ["Rust crates", crateLicences()],
      ["Packages", read(out)],
    ];
    const line = "=".repeat(80);
    writeFileSync(out, parts.map(([name, text]) => `${line}\n${name}\n${line}\n\n${text.trim()}\n`).join("\n\n"));
  },
};

// Visits to the published app are counted with Umami when the build knows where: UMAMI_SCRIPT is the address of its
// script, UMAMI_WEBSITE_ID the site there. Only visits to SITE_URL count, not a preview or a copy of the build. The
// address goes without its query, because an open signal card (?s=) has a frequency in it, and those tell where the
// listener is. Async, so that the page never waits for the script.
function visits(site?: string): Plugin {
  const { UMAMI_SCRIPT: src, UMAMI_WEBSITE_ID: id } = process.env;
  if ((src || id) && !(src && id && site)) throw new Error("Umami needs UMAMI_SCRIPT, UMAMI_WEBSITE_ID and SITE_URL together");
  return {
    name: "sdretriever-visits",
    apply: "build",
    // the page says that it counts (components/About.tsx)
    config: () => ({ define: { __COUNTS_VISITS__: JSON.stringify(!!src) } }),
    transformIndexHtml() {
      if (!src || !id || !site) return;
      const attrs = {
        async: true,
        src,
        "data-website-id": id,
        "data-domains": new URL(site).hostname,
        "data-exclude-search": "true",
        "data-exclude-hash": "true",
      };
      return [{ tag: "script", attrs, injectTo: "head" }];
    },
  };
}

// Where the build goes, for the hashes of the files kept offline
let dist = "";
const outDir: Plugin = {
  name: "sdretriever-out-dir",
  configResolved({ root, build }) {
    dist = resolve(root, build.outDir);
  },
};

const site = process.env.SITE_URL?.replace(/\/+$/, "");

export default defineConfig({
  plugins: [
    react(),
    dumps,
    appVersion(process.env.PREVIEW),
    licences,
    visits(site),
    staticLanding(site),
    csp(process.env.UMAMI_SCRIPT),
    outDir,
    VitePWA({
      // a new version waits for the right moment, and src/updates.ts registers the service worker
      registerType: "prompt",
      injectRegister: false,
      manifest: {
        name: "SDRetriever",
        short_name: "SDRetriever",
        description: "See what transmits around you, with a HackRF, RTL-SDR or Airspy in the browser",
        lang: "en",
        // installed, it opens the app; the id is the address it had before the landing page took it
        id: "/",
        start_url: "/app",
        display: "standalone",
        background_color: "#f3f0f5",
        theme_color: "#d8d0de",
        icons: [
          { src: "icon.svg", sizes: "any", type: "image/svg+xml", purpose: "any" },
          { src: "icon-512.png", sizes: "512x512", type: "image/png", purpose: "any" },
          { src: "icon-maskable.svg", sizes: "any", type: "image/svg+xml", purpose: "maskable" },
        ],
      },
      workbox: {
        globPatterns: ["**/*.{js,css,html,wasm,woff2,svg}"],
        // the font's scripts that no translation uses load only when a network's name needs them
        // the landing page in other languages is for whoever comes from a search: offline, index.html stands in for it
        globIgnores: ["**/radio-canada-{canadian-aboriginal,vietnamese}-*", "*/index.html"],
        // the DSP's module is the largest: 8.6 MB, 3.1 of them on the way
        maximumFileSizeToCacheInBytes: 16_000_000,
        // from the first visit on, so that a version published meanwhile takes no files away from it
        clientsClaim: true,
        // for a file that isn't there, as in the middle of publishing, the server sends index.html and says it is fine.
        // Kept in place of a translation, it would leave the interface in English at every visit until the next version.
        // With its hash known, the service worker refuses it, and the next visit tries again
        manifestTransforms: [
          (files) => ({
            manifest: files.map((f) =>
              f.url.startsWith("assets/") ? { ...f, integrity: `sha256-${createHash("sha256").update(readFileSync(join(dist, f.url))).digest("base64")}` } : f,
            ),
          }),
        ],
        // the service worker answers every address with the app, except a file's (the sitemap, the licences, a picture):
        // those have a dot in the last part of the path. The query, which the expression is given too, doesn't count
        navigateFallbackDenylist: [/^[^?]*\.[^/?]+(\?|$)/],
      },
    }),
  ],
  server: { port: 5180, headers: isolation },
  preview: { port: 5180, headers: isolation },
  worker: { format: "es" },
  build: { target: "es2022", license: { fileName: LICENCES } },
});
