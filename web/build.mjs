// Builds Deckhand's browser client into web/dist/: index.html, manifest.webmanifest,
// apple-touch-icon.png, app.<hash>.js (one bundle), app.<hash>.css (one stylesheet),
// icon.<hash>.svg, and icon-192/512.<hash>.png, each with a .gz copy when smaller. The core
// serves index.html at /, manifest.webmanifest and apple-touch-icon.png at root (no-cache, an
// ETag), and the hashed assets at /assets/<name> (immutable, gzip when taken).
// Nothing comes from a CDN; xterm.js is bundled from node_modules (pinned in package-lock.json).
// Vite bundles and Tailwind v4 writes the styles; naming and hashing are done here, so the same
// sources give the same bytes.
//
//   npm ci && npm run build        (from web/)

import tailwindcss from "@tailwindcss/vite";
import { build } from "vite";
import { copyFileSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { gzipSync } from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { DEFAULT, readThemes, write } from "./tools/theme.mjs";

const web = dirname(fileURLToPath(import.meta.url));
const dist = join(web, "dist");

write(); // src/theme.gen.css and .ts from window/defaults/themes/*.json

rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });

const pkg = (name) => JSON.parse(readFileSync(join(web, "node_modules", name, "package.json"), "utf8")).version;

await build({
  root: web,
  configFile: false,
  envDir: false,
  publicDir: false,
  logLevel: "warn",
  mode: "production",
  plugins: [tailwindcss()],
  oxc: { jsx: { runtime: "automatic", importSource: "preact" } },
  build: {
    outDir: dist,
    emptyOutDir: false,
    target: ["es2020", "safari15", "chrome100", "firefox100"],
    cssCodeSplit: false,
    assetsInlineLimit: 1 << 20, // the drawn icons go in the bundle
    modulePreload: false,
    sourcemap: false,
    reportCompressedSize: false,
    chunkSizeWarningLimit: 1024,
    rolldownOptions: {
      input: { app: join(web, "src/main.ts") },
      output: {
        format: "es",
        entryFileNames: "app.js",
        assetFileNames: "app.[ext]",
        codeSplitting: false,
        banner: `/*! Deckhand browser client. Bundles xterm.js ${pkg("@xterm/xterm")} and @xterm/addon-fit ${pkg("@xterm/addon-fit")} (MIT, the xterm.js authors), Preact ${pkg("preact")} (MIT, Jason Miller) and Zustand ${pkg("zustand")} (MIT, Paul Henschel): see THIRD_PARTY_NOTICES.md */`,
      },
    },
  },
});

copyFileSync(join(web, "..", "assets", "icon", "Mark.svg"), join(dist, "icon.svg")); // the tab's icon: the app's Skipper, drawn for 16-32 px
copyFileSync(join(web, "public", "apple-touch-icon.png"), join(dist, "apple-touch-icon.png"));
copyFileSync(join(web, "public", "icon-192.png"), join(dist, "icon-192.png"));
copyFileSync(join(web, "public", "icon-512.png"), join(dist, "icon-512.png"));
copyFileSync(join(web, "public", "sw.js"), join(dist, "sw.js"));

// each hashed asset named by its content's hash (base.<10 hex>.ext)
const names = [];
const hashed = new Map();
const hashAsset = (f) => {
  const data = readFileSync(join(dist, f));
  const dot = f.lastIndexOf(".");
  const name = `${f.slice(0, dot)}.${createHash("sha256").update(data).digest("hex").slice(0, 10)}${f.slice(dot)}`;
  renameSync(join(dist, f), join(dist, name));
  hashed.set(f, name);
  names.push(name);
  if (!f.endsWith(".png")) {
    const gz = gzipSync(data, { level: 9 });
    if (gz.length < data.length) {
      writeFileSync(join(dist, name + ".gz"), gz);
      names.push(name + ".gz");
    }
  }
  return name;
};

let html = readFileSync(join(web, "index.html"), "utf8");
for (const f of ["app.js", "app.css", "icon.svg"]) {
  const name = hashAsset(f);
  if (!html.includes(`/assets/${f}"`)) throw new Error(`index.html does not name /assets/${f}`);
  html = html.replace(`/assets/${f}"`, `/assets/${name}"`);
}
writeFileSync(join(dist, "index.html"), html);

const icon192 = hashAsset("icon-192.png");
copyFileSync(join(web, "public", "icon-192.png"), join(dist, "icon-192.png")); // stable root path for sw.js notification icon/badge
const icon512 = hashAsset("icon-512.png");
const splash = readThemes()[DEFAULT].dark.bg.base; // a fresh install's look
const manifest = {
  name: "Deckhand",
  short_name: "Deckhand",
  start_url: "/",
  scope: "/",
  display: "standalone",
  background_color: splash,
  theme_color: splash,
  icons: [
    { src: `/assets/${icon192}`, sizes: "192x192", type: "image/png", purpose: "any maskable" },
    { src: `/assets/${icon512}`, sizes: "512x512", type: "image/png", purpose: "any maskable" },
  ],
};
writeFileSync(join(dist, "manifest.webmanifest"), JSON.stringify(manifest, null, 2) + "\n");

for (const f of ["index.html", "manifest.webmanifest", "apple-touch-icon.png", "icon-192.png", "sw.js", ...names]) {
  const n = statSync(join(dist, f)).size;
  console.log(`dist/${f}  ${(n / 1024).toFixed(1)} KiB`);
}
