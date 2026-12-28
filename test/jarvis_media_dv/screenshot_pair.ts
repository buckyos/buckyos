import { Buffer } from "node:buffer";
import { crc32, deflateSync } from "node:zlib";

export const PAIR_CASE = "deepseek_flash_1214";
export const PAIR_ASSETS = ["screen_first", "screen_second"] as const;
export type ScreenAsset = typeof PAIR_ASSETS[number];

export function isScreenAsset(asset: string): asset is ScreenAsset {
  return PAIR_ASSETS.some((key) => key === asset);
}

const codes = new Set<string>();
while (codes.size < 4) {
  codes.add(String(100000 + crypto.getRandomValues(new Uint32Array(1))[0] % 900000));
}
export const [firstTop, secondTop, firstBottom, secondBottom] = codes;

const digits = [
  [14, 17, 17, 17, 17, 17, 14], [4, 12, 4, 4, 4, 4, 14],
  [14, 17, 1, 2, 4, 8, 31], [30, 1, 1, 14, 1, 1, 30],
  [2, 6, 10, 18, 31, 2, 2], [31, 16, 16, 30, 1, 1, 30],
  [14, 16, 16, 30, 17, 17, 14], [31, 1, 2, 4, 8, 8, 8],
  [14, 17, 17, 14, 17, 17, 14], [14, 17, 17, 15, 1, 1, 14],
];

function chunk(name: string, data: Buffer): Buffer {
  const result = Buffer.alloc(data.length + 12);
  result.writeUInt32BE(data.length);
  result.write(name, 4);
  data.copy(result, 8);
  result.writeUInt32BE(crc32(result.subarray(4, -4)), result.length - 4);
  return result;
}

export function screenshotPng(asset: ScreenAsset): Uint8Array<ArrayBuffer> {
  const rows = asset === "screen_first" ? [firstTop, firstBottom] : [secondTop, secondBottom];
  const width = 480, height = 320, stride = width + 1;
  const pixels = Buffer.alloc(height * stride, 245);
  for (let y = 0; y < height; y++) {
    pixels[y * stride] = 0;
    if (y < 32 || y === 176) pixels.fill(90, y * stride + 1, (y + 1) * stride);
  }
  rows.forEach((code, row) => {
    for (let i = 0; i < code.length; i++) {
      const glyph = digits[Number(code[i])];
      for (let y = 0; y < 84; y++) {
        for (let x = 0; x < 5; x++) {
          if (!(glyph[Math.floor(y / 12)] & (16 >> x))) continue;
          const offset = (62 + row * 144 + y) * stride + 31 + 72 * i + 12 * x;
          pixels.fill(18, offset, offset + 12);
        }
      }
    }
  });
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  return new Uint8Array(Buffer.concat([
    Buffer.from("89504e470d0a1a0a", "hex"),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(pixels)),
    chunk("IEND", Buffer.alloc(0)),
  ]));
}
