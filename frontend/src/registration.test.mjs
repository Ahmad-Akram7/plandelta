import test from "node:test";
import assert from "node:assert/strict";
import { estimateTranslation } from "./registration.ts";

function makeRaster(width, height) {
  const pixels = new Uint8Array(width * height).fill(255);
  for (let y = 12; y < height - 12; y += 1) {
    for (let x = 15; x < width - 15; x += 1) {
      if ((x * 17 + y * 31) % 23 < 3 || (x > 55 && x < 61 && y > 24 && y < 94)) {
        pixels[y * width + x] = 0;
      }
    }
  }
  return pixels;
}

function translate(source, width, height, dx, dy) {
  const target = new Uint8Array(width * height).fill(255);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const sourceX = x - dx;
      const sourceY = y - dy;
      if (sourceX >= 0 && sourceX < width && sourceY >= 0 && sourceY < height) {
        target[y * width + x] = source[sourceY * width + sourceX];
      }
    }
  }
  return target;
}

test("estimates a small translation and rejects an unchanged page", () => {
  const width = 200;
  const height = 120;
  const reference = makeRaster(width, height);
  const moving = translate(reference, width, height, 3, -1);
  const shifted = estimateTranslation(reference, moving, width, height);
  assert.equal(shifted.dx, 3);
  assert.equal(shifted.dy, -1);
  assert.ok(shifted.improvement > 0.01);

  const unchanged = estimateTranslation(reference, reference, width, height);
  assert.equal(unchanged.dx, 0);
  assert.equal(unchanged.dy, 0);
  assert.equal(unchanged.improvement, 0);
});

test("rejects mismatched raster dimensions", () => {
  assert.throws(() => estimateTranslation(new Uint8Array(3), new Uint8Array(4), 2, 2));
});
