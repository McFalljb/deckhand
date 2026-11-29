// Images in file tabs (ImageView.tsx), pure parts. Which tabs show a picture: the extensions
// src/core/image_file.odin's image_ext names (change both together); the core reads the bytes
// (file_read with image: their type from their first bytes, else refused). An SVG is text: its
// tab is the editor, with a preview of that text as an image (never as markup).

const IMAGE_EXTS = ["png", "jpg", "jpeg", "gif", "bmp", "webp"];

// Whether a file tab of this path shows a picture (by its extension, any case).
export function isImagePath(path: string): boolean {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 && IMAGE_EXTS.includes(name.slice(dot + 1).toLowerCase());
}

export function isSvgPath(path: string): boolean {
  return /[^/]\.svg$/i.test(path);
}

// base64 (file_read's) to bytes.
export function fromBase64(b64: string): Uint8Array {
  const s = atob(b64);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

// Read raster dimensions without asking the browser to decode an image. Require the MIME
// supplied by file_read to match the signature, and check every length before reading a field.
export function imageDimensions(bytes: Uint8Array, mime: string, pixelsLeft = Infinity): [number, number] | null {
  const n = bytes.length;
  const v = new DataView(bytes.buffer, bytes.byteOffset, n);
  const is = (at: number, sig: string) => at + sig.length <= n && [...sig].every((c, i) => bytes[at + i] === c.charCodeAt(0));
  const dims = (w: number, h: number): [number, number] | null =>
    w > 0 && h > 0 && w <= Math.floor(pixelsLeft / h) ? [w, h] : null;
  const u24 = (i: number) => bytes[i] | (bytes[i + 1] << 8) | (bytes[i + 2] << 16);
  switch (mime) {
    case "image/png":
      if (n >= 33 && is(0, "\x89PNG\r\n\x1a\n") && v.getUint32(8) === 13 && is(12, "IHDR")) {
        return dims(v.getUint32(16), v.getUint32(20));
      }
      break;
    case "image/jpeg":
      if (!is(0, "\xff\xd8")) break;
      for (let i = 2; i < n && bytes[i++] === 0xff;) {
        while (bytes[i] === 0xff) i++; // marker fill bytes
        const marker = bytes[i++];
        if (!marker || marker === 0xda || marker === 0xd9 || i + 2 > n) break; // before scan data
        const size = v.getUint16(i);
        if (size < 2 || size > n - i) break;
        // Start of frame (not DHT, JPG or DAC).
        if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
          if (size >= 11 && size === 8 + 3 * bytes[i + 7]) return dims(v.getUint16(i + 5), v.getUint16(i + 3));
          break;
        }
        i += size;
      }
      break;
    case "image/gif": {
      if (n < 13 || (!is(0, "GIF87a") && !is(0, "GIF89a"))) break;
      const canvas = dims(v.getUint16(6, true), v.getUint16(8, true));
      if (!canvas) break;
      // Some decoders expand the canvas if a frame exceeds the logical screen. Check the
      // frame rectangles, skipping palettes and compressed sub-blocks without decoding.
      const palette = (flags: number) => flags & 0x80 ? 3 << ((flags & 7) + 1) : 0;
      let i = 13 + palette(bytes[10]), frame = false;
      while (i < n) {
        const kind = bytes[i++];
        if (kind === 0x3b) return frame ? canvas : null; // trailer
        if (kind === 0x21) { // extension with a one-byte label, then sub-blocks
          if (i++ >= n) break;
        } else if (kind === 0x2c && i + 9 <= n) {
          const left = v.getUint16(i, true), top = v.getUint16(i + 2, true);
          const w = v.getUint16(i + 4, true), h = v.getUint16(i + 6, true);
          if (!w || !h || left + w > canvas[0] || top + h > canvas[1]) break;
          i += 10 + palette(bytes[i + 8]); // descriptor, palette and LZW code size
          frame = true;
        } else break;
        while (i < n && bytes[i] !== 0) i += 1 + bytes[i];
        if (i++ >= n) break;
      }
      break;
    }
    case "image/bmp": {
      if (n < 26 || !is(0, "BM")) break;
      const dib = v.getUint32(14, true);
      if (dib > n - 14) break;
      if (dib === 12) return dims(v.getUint16(18, true), v.getUint16(20, true));
      if ([40, 52, 56, 64, 108, 124].includes(dib)) return dims(v.getInt32(18, true), Math.abs(v.getInt32(22, true)));
      break;
    }
    case "image/webp": {
      if (n < 20 || !is(0, "RIFF") || !is(8, "WEBP")) break;
      const end = v.getUint32(4, true) + 8, size = v.getUint32(16, true);
      if (end > n || 20 + size + (size % 2) > end) break;
      if (size === 10 && is(12, "VP8X")) return dims(u24(24) + 1, u24(27) + 1);
      if (size >= 10 && is(12, "VP8 ") && (bytes[20] & 1) === 0 && is(23, "\x9d\x01\x2a")) {
        return dims(v.getUint16(26, true) & 0x3fff, v.getUint16(28, true) & 0x3fff);
      }
      if (size >= 5 && is(12, "VP8L") && bytes[20] === 0x2f) {
        const bits = v.getUint32(21, true);
        if (bits >>> 29 === 0) return dims((bits & 0x3fff) + 1, ((bits >>> 14) & 0x3fff) + 1);
      }
      break;
    }
  }
  return null;
}

// A file's size for people: 512 B, 3.4 KB, 12.0 MB (as the window's image_size_text).
export function sizeText(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1 << 20) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1 << 20)).toFixed(1)} MB`;
}

// The caption under a picture: its type, pixels (once loaded) and size.
export function imageCaption(mime: string, size: number, w = 0, h = 0): string {
  const kind = mime === "image/svg+xml" ? "SVG" : mime.replace(/^image\//, "").toUpperCase();
  return [kind, w > 0 && h > 0 ? `${w} × ${h} px` : "", sizeText(size)].filter(Boolean).join(" · ");
}

// Runs one job at a time, in the order asked (a failed job does not stop the next). An image read
// answers up to ~11 MB of base64: one at a time per page, so several tabs on a slow link never
// queue more than the link's backlog allows.
export function oneAtATime() {
  let last: Promise<unknown> = Promise.resolve();
  return <T>(job: () => Promise<T>): Promise<T> => {
    const p = last.then(job, job);
    last = p.catch(() => {});
    return p;
  };
}

// An SVG's text as a data: URL (an <img> of it, opened in a new tab, has an opaque origin).
export function svgDataUrl(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return "data:image/svg+xml;base64," + btoa(bin);
}

// An image read's reply that means "this is text, not an image": the core's refusal of a file
// whose first bytes are no image, or a core without image reads answering with its text. The tab
// shows the text instead.
export function notAnImage(r: { ok: boolean; error?: string; data?: unknown }): boolean {
  if (!r.ok) return (r.error ?? "").startsWith("not an image");
  const d = typeof r.data === "string" ? JSON.parse(r.data) : (r.data ?? {});
  return typeof d.text === "string" && typeof d.base64 !== "string";
}
