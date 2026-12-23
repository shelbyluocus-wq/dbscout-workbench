import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { frostPixels, frostWallpaper, shrinkWallpaper } from "./wallpaperFrost.js";

function picture(width, height, colorAt) {
  const pixels = new Uint8ClampedArray(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) pixels.set([...colorAt(x, y), 255], (y * width + x) * 4);
  }
  return pixels;
}
const channel = (pixels, index = 0) => pixels.filter((_, at) => at % 4 === index);
const mean = (values) => values.reduce((sum, value) => sum + value, 0) / values.length;
const spread = (values) => Math.max(...values) - Math.min(...values);

test("an even picture stays as it is, up to its border", () => {
  const even = frostPixels(picture(24, 16, () => [18, 40, 38]), 24, 16, 4);
  assert.deepEqual([spread(channel(even, 0)), spread(channel(even, 1)), spread(channel(even, 2))], [0, 0, 0]);
  assert.deepEqual([...even.slice(0, 4)], [18, 40, 38, 255]);
});

test("detail disappears while light and colour stay", () => {
  const hairs = picture(48, 32, (x) => (x % 2 ? [90, 120, 110] : [10, 20, 22]));
  const soft = frostPixels(hairs, 48, 32, 5);
  // The outermost columns repeat the border pixel; everywhere else is even.
  const inside = channel(soft).filter((_, index) => index % 48 >= 15 && index % 48 < 33);
  assert.ok(spread(inside) <= 1, `left over ${spread(inside)}`);
  assert.ok(Math.abs(mean(channel(soft, 1)) - mean(channel(hairs, 1))) < 2);
  const halves = frostPixels(picture(48, 32, (x) => (x < 24 ? [0, 0, 0] : [200, 200, 200])), 48, 32, 3);
  assert.equal(halves[0], 0);
  assert.equal(halves[47 * 4], 200);
});

test("a share of the original can stay in the soft copy", () => {
  const hairs = picture(48, 32, (x) => (x % 2 ? [110, 110, 110] : [10, 10, 10]));
  const inside = channel(frostPixels(hairs, 48, 32, 5, 0.18)).filter((_, index) => index % 48 >= 15 && index % 48 < 33);
  assert.ok(Math.abs(spread(inside) - 18) <= 1, `kept ${spread(inside)} of 100`);
});

test("slow gradients are dithered instead of banded", () => {
  const dusk = frostPixels(picture(64, 4, (x) => [10 + Math.floor(x / 32), 10, 10]), 64, 4, 6);
  const middle = [...channel(dusk)].slice(24, 40);
  assert.ok(middle.includes(10) && middle.includes(11));
});

test("a picture that cannot be read yields nothing and never throws", () => {
  const tainted = { createElement: () => ({ getContext: () => ({ drawImage() {}, getImageData() { throw new Error("tainted"); } }) }) };
  assert.equal(frostWallpaper({ naturalWidth: 100, naturalHeight: 50 }, { document: tainted }), "");
  assert.equal(frostWallpaper({}, { document: tainted }), "");
  assert.equal(frostWallpaper(null, { document: null }), "");
  assert.equal(shrinkWallpaper(null, { document: null }), null);
  assert.equal(shrinkWallpaper({ naturalWidth: 0, naturalHeight: 0 }), null);
});

test("a large picture is drawn whole only once; its small copy serves every reading", () => {
  const drawn = [];
  const document = { createElement: () => {
    const canvas = { getContext: () => ({
      drawImage: (media, x, y, width, height) => drawn.push([media, width, height]), putImageData() {},
      getImageData: (x, y, width, height) => ({ data: new Uint8ClampedArray(width * height * 4) }),
    }), toDataURL: () => `data:${canvas.width}x${canvas.height}` };
    return canvas;
  } };
  const photo = { naturalWidth: 8000, naturalHeight: 5000 };
  const small = shrinkWallpaper(photo, { document });
  assert.deepEqual([small.width, small.height], [320, 200]);
  assert.equal(frostWallpaper(small, { document }), "data:320x200");
  assert.deepEqual(drawn.map(([media]) => media), [photo, small]);
  // Bundled pictures are read from their thumbnails and never drawn whole.
  const canvas = readFileSync(new URL("./components/WallpaperCanvas.vue", import.meta.url), "utf8");
  assert.match(canvas, /const sample = small \|\| shrinkWallpaper\(picture\);/);
  assert.match(canvas, /measureWallpaperCeilings\(sample\)[\s\S]*?frostWallpaper\(sample\)/);
});

test("the soft copy is small and keeps the picture's proportions", () => {
  const canvas = {
    getContext: () => ({
      drawImage() {}, putImageData() {},
      getImageData: (x, y, width, height) => ({ data: new Uint8ClampedArray(width * height * 4) }),
    }),
    toDataURL: (type) => `data:${type},${canvas.width}x${canvas.height}`,
  };
  const document = { createElement: () => canvas };
  assert.equal(frostWallpaper({ naturalWidth: 3840, naturalHeight: 2160 }, { document }), "data:image/png,320x180");
  assert.equal(frostWallpaper({ videoWidth: 200, videoHeight: 100 }, { document }), "data:image/png,200x100");
});
