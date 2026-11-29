import { test } from "node:test";
import assert from "node:assert/strict";
import { fromBase64, imageCaption, imageDimensions, isImagePath, isSvgPath, notAnImage, oneAtATime, sizeText, svgDataUrl } from "../src/app/image.ts";

test("which file tabs show a picture", () => {
  for (const p of ["/p/a.png", "/p/B.JPG", "/p/c.jpeg", "/p/d.gif", "/p/e.bmp", "/p/f.webp"]) assert.ok(isImagePath(p), p);
  for (const p of ["/p/a.svg", "/p/.png", "/p/png", "/p/a.png.txt", "/p/x.tiff", "/p.png/readme"]) assert.ok(!isImagePath(p), p);
  assert.ok(isSvgPath("/p/logo.SVG") && !isSvgPath("/p/.svg") && !isSvgPath("/p/a.svgz"));
});

test("bytes, sizes and the caption", () => {
  assert.deepEqual([...fromBase64("iVBORw==")], [0x89, 0x50, 0x4e, 0x47]);
  assert.equal(sizeText(512), "512 B");
  assert.equal(sizeText(3 * 1024 + 400), "3.4 KB");
  assert.equal(sizeText(12 << 20), "12.0 MB");
  assert.equal(imageCaption("image/png", 2048), "PNG · 2.0 KB");
  assert.equal(imageCaption("image/jpeg", 100, 640, 480), "JPEG · 640 × 480 px · 100 B");
  assert.equal(imageCaption("image/svg+xml", 10, 24, 24), "SVG · 24 × 24 px · 10 B");
});

test("embedded image dimensions cover the supported headers and refuse truncated or mismatched ones", () => {
  const vectors: [string, string, number, number][] = [
    ["png", "89504e470d0a1a0a0000000d494844520000200000002000080600000000000000", 8192, 8192],
    ["jpeg", "ffd8ffe000040102ffffc2000b080020004001011100", 64, 32],
    ["gif", "4749463839614000200000000021f90400000000002c00000000400020000002003b", 64, 32],
    ["bmp", "424d00000000000000001a0000000c0000004000200001001800", 64, 32],
    ["bmp", "424d0000000000000000360000002800000040000000e0ffffff01001800000000000000000000000000000000000000000000000000", 64, 32],
    ["webp", "524946461600000057454250565038200a0000001000009d012a40002000", 64, 32],
    ["webp", "5249464612000000574542505650384c050000002f3fc0070000", 64, 32],
    ["webp", "524946461600000057454250565038580a000000000000003f00001f0000", 64, 32],
  ];
  for (const [type, hex, w, h] of vectors) {
    const data = Buffer.from(hex, "hex");
    assert.deepEqual(imageDimensions(data, `image/${type}`), [w, h], type);
    for (let n = 0; n < data.length; n++) assert.equal(imageDimensions(data.subarray(0, n), `image/${type}`), null, `${type} at ${n}`);
    assert.equal(imageDimensions(data, type === "gif" ? "image/png" : "image/gif"), null);
  }
  assert.equal(imageDimensions(Buffer.from("ffd8ffe0ffff00", "hex"), "image/jpeg"), null);
  assert.equal(imageDimensions(Buffer.from("474946383961400020000000002c00000000ff7f20000002003b", "hex"), "image/gif"), null, "an out-of-canvas frame cannot bypass the budget");
  const huge = Buffer.from(vectors[0][1], "hex");
  assert.equal(imageDimensions(huge, "image/png", 32_000_000), null);
  const gif = Buffer.from(vectors[2][1], "hex");
  assert.deepEqual(imageDimensions(gif, "image/gif", 2048), [64, 32]);
  assert.equal(imageDimensions(gif, "image/gif", 2047), null, "the remaining document budget applies to each embed");
});

test("one image read at a time, in order, a failure not stopping the next", async () => {
  const one = oneAtATime();
  let running = 0, most = 0;
  const order: number[] = [];
  const job = (n: number, fail = false) => async () => {
    running++;
    most = Math.max(most, running);
    await new Promise((r) => setTimeout(r, 5));
    running--;
    order.push(n);
    if (fail) throw new Error("x");
    return n;
  };
  const r = await Promise.allSettled([one(job(1)), one(job(2, true)), one(job(3))]);
  assert.equal(most, 1);
  assert.deepEqual(order, [1, 2, 3]);
  assert.deepEqual(r.map((x) => x.status), ["fulfilled", "rejected", "fulfilled"]);
});

test("an SVG preview is a data: URL of its UTF-8 text", () => {
  const u = svgDataUrl("<svg>é</svg>");
  assert.ok(u.startsWith("data:image/svg+xml;base64,"));
  assert.equal(Buffer.from(u.slice(u.indexOf(",") + 1), "base64").toString("utf8"), "<svg>é</svg>");
});

test("a reply that says text, not an image: the tab falls back to text", () => {
  assert.ok(notAnImage({ ok: false, error: "not an image Deckhand shows (PNG, JPEG, GIF, BMP, WebP)" }));
  assert.ok(notAnImage({ ok: true, data: JSON.stringify({ path: "/a.png", text: "hi" }) })); // a core without image reads
  assert.ok(!notAnImage({ ok: false, error: "too large to open in a browser" }));
  assert.ok(!notAnImage({ ok: true, data: JSON.stringify({ same: true }) }));
  assert.ok(!notAnImage({ ok: true, data: { image: "image/png", base64: "AA==" } }));
});
