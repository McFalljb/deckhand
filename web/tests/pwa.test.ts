// Built PWA shell: manifest.webmanifest, Home Screen meta tags, and PNG icon assets.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const webDir = dirname(dirname(fileURLToPath(import.meta.url)));
const distDir = join(webDir, "dist");

function pngDimensions(buf: Buffer): { width: number; height: number } {
  assert.equal(buf.subarray(0, 8).toString("hex"), "89504e470d0a1a0a", "valid PNG signature");
  assert.equal(buf.subarray(12, 16).toString("ascii"), "IHDR", "PNG starts with IHDR");
  return { width: buf.readUInt32BE(16), height: buf.readUInt32BE(20) };
}

test("built web/dist has valid manifest.webmanifest, Home Screen meta tags, and PNG icons", () => {
  // Always run build.mjs so this test checks the current index.html and build output even before `npm run build`.
  execFileSync(process.execPath, [join(webDir, "build.mjs")], { cwd: webDir, stdio: "pipe" });

  const manifestRaw = readFileSync(join(distDir, "manifest.webmanifest"), "utf8");
  const manifest = JSON.parse(manifestRaw);
  assert.equal(manifest.name, "Deckhand");
  assert.equal(manifest.short_name, "Deckhand");
  assert.equal(manifest.display, "standalone");
  assert.equal(manifest.start_url, "/");
  assert.match(manifest.background_color, /^#[0-9a-f]{6}$/i);
  assert.match(manifest.theme_color, /^#[0-9a-f]{6}$/i);
  assert.ok(Array.isArray(manifest.icons) && manifest.icons.length >= 2);

  const seenSizes = new Set<string>();
  for (const icon of manifest.icons) {
    assert.equal(icon.type, "image/png");
    assert.ok(typeof icon.src === "string" && icon.src.startsWith("/assets/"), `icon src under /assets/: ${icon.src}`);
    const file = icon.src.slice("/assets/".length);
    const filePath = join(distDir, file);
    assert.ok(existsSync(filePath), `referenced icon exists in web/dist: ${file}`);
    const { width, height } = pngDimensions(readFileSync(filePath));
    assert.equal(`${width}x${height}`, icon.sizes);
    seenSizes.add(icon.sizes);
  }
  assert.ok(seenSizes.has("192x192"), "192x192 icon present");
  assert.ok(seenSizes.has("512x512"), "512x512 icon present");

  const appleTouchPath = join(distDir, "apple-touch-icon.png");
  assert.ok(existsSync(appleTouchPath), "apple-touch-icon.png exists in web/dist");
  const ati = pngDimensions(readFileSync(appleTouchPath));
  assert.deepEqual(ati, { width: 180, height: 180 });

  const html = readFileSync(join(distDir, "index.html"), "utf8");
  assert.ok(html.includes('<link rel="manifest" href="/manifest.webmanifest"'));
  assert.ok(html.includes('<link rel="apple-touch-icon" sizes="180x180" href="/apple-touch-icon.png"'));
  assert.ok(html.includes('name="theme-color"') && html.includes("(prefers-color-scheme: dark)") && html.includes("(prefers-color-scheme: light)"));
  assert.ok(html.includes('<meta name="apple-mobile-web-app-capable" content="yes"'));
  assert.ok(html.includes('<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent"'));

  const swPath = join(distDir, "sw.js");
  assert.ok(existsSync(swPath), "sw.js exists in web/dist");
  const sw = readFileSync(swPath, "utf8");
  assert.ok(sw.includes('addEventListener("push"'), "sw.js handles push events");
  assert.ok(sw.includes('addEventListener("notificationclick"'), "sw.js handles notificationclick events");
  assert.ok(!sw.includes('addEventListener("fetch"') && !sw.includes("addEventListener('fetch'"), "sw.js registers no fetch caching handler");

  const rootIcon192 = join(distDir, "icon-192.png");
  assert.ok(existsSync(rootIcon192), "root icon-192.png exists in web/dist for sw.js notifications");
  assert.deepEqual(pngDimensions(readFileSync(rootIcon192)), { width: 192, height: 192 });
});
