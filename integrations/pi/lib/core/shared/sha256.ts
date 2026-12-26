// Made by scripts/share-link.mjs from web/src/sha256.ts. Don't edit: change it there, and run the script.

// SHA-256, as hex: a browser page served over plain HTTP has no crypto.subtle. Piece by piece, so that what
// comes over the link is hashed while it comes (net/streams.ts) and the page never stops for a large one.

const K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
  0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
  0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
  0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);
const START = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
const W = new Uint32Array(64);
const ror = (x: number, r: number) => (x >>> r) | (x << (32 - r));

export class Sha256 {
  private readonly h = new Uint32Array(START);
  private readonly part = new Uint8Array(64); // what isn't a whole block yet
  private length = 0;

  add(bytes: Uint8Array): this {
    let at = 0;
    const filled = this.length % 64;
    this.length += bytes.length;
    if (filled) {
      at = Math.min(64 - filled, bytes.length);
      this.part.set(bytes.subarray(0, at), filled);
      if (filled + at < 64) return this;
      this.block(this.part, 0);
    }
    for (; at + 64 <= bytes.length; at += 64) this.block(bytes, at);
    this.part.set(bytes.subarray(at));
    return this;
  }

  // Once: nothing can be added after it.
  hex(): string {
    const { length } = this;
    const end = new Uint8Array(length % 64 < 56 ? 64 - (length % 64) : 128 - (length % 64));
    end[0] = 0x80;
    const dv = new DataView(end.buffer);
    dv.setUint32(end.length - 8, Math.floor(length / 0x20000000));
    dv.setUint32(end.length - 4, (length * 8) >>> 0);
    this.add(end);
    return Array.from(this.h, (x) => x.toString(16).padStart(8, "0")).join("");
  }

  private block(from: Uint8Array, o: number): void {
    const H = this.h;
    for (let i = 0; i < 16; i++, o += 4) W[i] = (from[o] << 24) | (from[o + 1] << 16) | (from[o + 2] << 8) | from[o + 3];
    for (let i = 16; i < 64; i++) {
      const a = W[i - 15];
      const b = W[i - 2];
      W[i] = W[i - 16] + (ror(a, 7) ^ ror(a, 18) ^ (a >>> 3)) + W[i - 7] + (ror(b, 17) ^ ror(b, 19) ^ (b >>> 10));
    }
    let [a, b, c, d, e, f, g, h] = H;
    for (let i = 0; i < 64; i++) {
      const t1 = (h + (ror(e, 6) ^ ror(e, 11) ^ ror(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + W[i]) >>> 0;
      const t2 = ((ror(a, 2) ^ ror(a, 13) ^ ror(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d + t1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) >>> 0;
    }
    H[0] += a;
    H[1] += b;
    H[2] += c;
    H[3] += d;
    H[4] += e;
    H[5] += f;
    H[6] += g;
    H[7] += h;
  }
}

// Of a text's UTF-8 bytes.
export const sha256Hex = (text: string): string => new Sha256().add(new TextEncoder().encode(text)).hex();
