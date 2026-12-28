// The landing page as ready HTML: the build draws it in every language (src/prerender.tsx) into a copy of index.html, so
// that it shows before any script runs and search engines read it whole. English is /index.html, which is also what the
// server sends for the addresses of the app; index.html hides the page there. The others are /de/index.html and so on.
//
// What needs a full address (canonical links, the links between the languages, the picture a pasted link shows and the
// sitemap) is there only when the build knows it: SITE_URL, for example https://sdretriever.example.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { build, type Plugin, type ResolvedConfig } from "vite";

import type { Drawn } from "../src/prerender.tsx";
import { AUTHOR, REPO } from "../src/project.ts";

const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");
const tag = (name: string, attrs: Record<string, string>) =>
  `<${name} ${Object.entries(attrs)
    .map(([k, v]) => `${k}="${escape(v)}"`)
    .join(" ")} />`;

/** Puts `by` where index.html has `what`; without it the page would silently go out with the wrong text. */
function put(html: string, what: RegExp, by: string): string {
  if (!what.test(html)) throw new Error(`index.html has no ${what}`);
  return html.replace(what, () => by);
}

async function drawAll({ root, base, define }: ResolvedConfig): Promise<Drawn[]> {
  const dir = mkdtempSync(join(tmpdir(), "sdretriever-landing-"));
  try {
    await build({
      configFile: false,
      root,
      base,
      define,
      publicDir: false,
      logLevel: "warn",
      ssr: { noExternal: true },
      build: {
        ssr: "src/prerender.tsx",
        outDir: dir,
        emptyOutDir: true,
        rollupOptions: { output: { entryFileNames: "prerender.mjs", chunkFileNames: "[name]-[hash].mjs" } },
      },
    });
    const page = (await import(pathToFileURL(join(dir, "prerender.mjs")).href)) as typeof import("../src/prerender.tsx");
    return await page.drawAll();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** What only a page at a known address can say. */
function addresses(page: Drawn, pages: Drawn[], site: string): string[] {
  return [
    tag("link", { rel: "canonical", href: site + page.path }),
    ...pages.map((p) => tag("link", { rel: "alternate", hreflang: p.lang, href: site + p.path })),
    tag("link", { rel: "alternate", hreflang: "x-default", href: site + pages[0].path }),
    tag("meta", { property: "og:url", content: site + page.path }),
    tag("meta", { property: "og:image", content: `${site}/social.png` }),
    tag("meta", { property: "og:image:width", content: "1200" }),
    tag("meta", { property: "og:image:height", content: "630" }),
    tag("meta", { property: "og:image:alt", content: "The SDRetriever logo under a dial with the names of radio signals" }),
    tag("meta", { name: "twitter:card", content: "summary_large_image" }),
  ];
}

/** For search engines: a free web app, by whom and under which licence. */
function facts(page: Drawn, site?: string): string {
  const data = {
    "@context": "https://schema.org",
    "@type": "WebApplication",
    name: "SDRetriever",
    description: page.text,
    ...(site && { url: site + page.path, image: `${site}/social.png` }),
    inLanguage: page.lang,
    applicationCategory: "UtilitiesApplication",
    operatingSystem: "Any",
    browserRequirements: "WebUSB, WebAssembly",
    isAccessibleForFree: true,
    offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
    author: { "@type": "Person", name: AUTHOR },
    license: "https://www.gnu.org/licenses/gpl-3.0.html",
    sameAs: REPO,
  };
  return `<script type="application/ld+json">${JSON.stringify(data).replace(/</g, "\\u003c")}</script>`;
}

const sitemap = (pages: Drawn[], site: string) => `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">
${pages
  .map(
    (page) => `  <url>
    <loc>${site}${page.path}</loc>
${pages.map((p) => `    <xhtml:link rel="alternate" hreflang="${p.lang}" href="${site}${p.path}" />`).join("\n")}
  </url>`,
  )
  .join("\n")}
</urlset>
`;

export function staticLanding(site?: string): Plugin {
  let config: ResolvedConfig;
  return {
    name: "sdretriever-static-landing",
    apply: "build",
    configResolved(c) {
      config = c;
    },
    async writeBundle({ dir }) {
      const shell = readFileSync(join(dir!, "index.html"), "utf8");
      const pages = await drawAll(config);
      for (const page of pages) {
        let html = put(shell, /<html lang="en">/, `<html lang="${page.lang}">`);
        html = put(html, /<title>.*?<\/title>/, `<title>${escape(page.title)}</title>`);
        html = put(html, /<meta name="description".*?>/, tag("meta", { name: "description", content: page.text }));
        html = put(html, /<meta property="og:title".*?>/, tag("meta", { property: "og:title", content: page.title }));
        html = put(html, /<meta property="og:description".*?>/, tag("meta", { property: "og:description", content: page.text }));
        const more = [
          tag("meta", { property: "og:site_name", content: "SDRetriever" }),
          tag("meta", { property: "og:locale", content: page.locale.replace("-", "_") }),
          ...(site ? addresses(page, pages, site) : []),
          facts(page, site),
        ];
        html = put(html, /<\/head>/, `  ${more.join("\n    ")}\n  </head>`);
        html = put(html, /<div id="root"><\/div>/, `<div id="root">${page.html}</div>`);
        const folder = join(dir!, page.path.slice(config.base.length));
        mkdirSync(folder, { recursive: true });
        writeFileSync(join(folder, "index.html"), html);
      }
      writeFileSync(join(dir!, "robots.txt"), `User-agent: *\nAllow: /\n${site ? `\nSitemap: ${site}/sitemap.xml\n` : ""}`);
      if (site) writeFileSync(join(dir!, "sitemap.xml"), sitemap(pages, site));
    },
  };
}
