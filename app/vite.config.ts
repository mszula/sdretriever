import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { VitePWA } from "vite-plugin-pwa";

import { staticLanding } from "./tools/static-landing.ts";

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
// licences they refer to, the font's, and the packages of the main bundle, which Vite writes there first (build.license)
const LICENCES = "licences.txt";
const licences: Plugin = {
  name: "sdretriever-licences",
  apply: "build",
  writeBundle({ dir }) {
    const root = resolve(__dirname, "..");
    const out = join(dir!, LICENCES);
    const parts = [
      ...["THIRD-PARTY-NOTICES.md", "LICENSE", ...readdirSync(join(root, "LICENSES")).map((f) => `LICENSES/${f}`)].map((f) => [f, join(root, f)]),
      ["Radio Canada, the typeface", resolve(__dirname, "node_modules/@fontsource-variable/radio-canada/LICENSE")],
      ["Packages", out],
    ];
    const line = "=".repeat(80);
    writeFileSync(out, parts.map(([name, file]) => `${line}\n${name}\n${line}\n\n${readFileSync(file, "utf8").trim()}\n`).join("\n\n"));
  },
};

export default defineConfig({
  plugins: [
    react(),
    dumps,
    licences,
    staticLanding(process.env.SITE_URL?.replace(/\/+$/, "")),
    VitePWA({
      registerType: "autoUpdate",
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
        maximumFileSizeToCacheInBytes: 8_000_000,
        // the service worker answers every other address with the app
        navigateFallbackDenylist: [/\/licences\.txt$/],
      },
    }),
  ],
  server: { port: 5180, headers: isolation },
  preview: { port: 5180, headers: isolation },
  worker: { format: "es" },
  build: { target: "es2022", license: { fileName: LICENCES } },
});
