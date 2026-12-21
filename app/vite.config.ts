import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { VitePWA } from "vite-plugin-pwa";

// Cross-origin isolation: needed later for SharedArrayBuffer ring buffers between workers. "credentialless"
// rather than "require-corp", so map tiles (served without CORP headers) still load, just without cookies.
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

export default defineConfig({
  plugins: [
    react(),
    dumps,
    VitePWA({
      registerType: "autoUpdate",
      manifest: {
        name: "SDRetriever",
        short_name: "SDRetriever",
        description: "See what transmits around you, with a HackRF, RTL-SDR or Airspy in the browser",
        lang: "en",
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
        globIgnores: ["**/radio-canada-{canadian-aboriginal,vietnamese}-*"],
        maximumFileSizeToCacheInBytes: 8_000_000,
      },
    }),
  ],
  server: { port: 5180, headers: isolation },
  preview: { port: 5180, headers: isolation },
  worker: { format: "es" },
  // .vite/license.md: the licences of everything bundled, to publish along with the app
  build: { target: "es2022", license: true },
});
