import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { VitePWA } from "vite-plugin-pwa";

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

// The picture a pasted link shows (public/social.png) needs a full address, which only the build knows: SITE_URL, for
// example https://sdretriever.example. Without it a link shows the name and the description.
const site = process.env.SITE_URL?.replace(/\/+$/, "");
const social: Plugin = {
  name: "sdretriever-social",
  transformIndexHtml: () => {
    if (!site) return [];
    const meta = (attrs: Record<string, string>) => ({ tag: "meta", attrs, injectTo: "head" as const });
    return [
      meta({ property: "og:url", content: `${site}/` }),
      meta({ property: "og:image", content: `${site}/social.png` }),
      meta({ property: "og:image:width", content: "1200" }),
      meta({ property: "og:image:height", content: "630" }),
      meta({ property: "og:image:alt", content: "The SDRetriever logo under a dial with the names of radio signals" }),
      meta({ name: "twitter:card", content: "summary_large_image" }),
    ];
  },
};

export default defineConfig({
  plugins: [
    react(),
    social,
    dumps,
    licences,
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
