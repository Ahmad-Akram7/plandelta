import test from "node:test";
import assert from "node:assert/strict";
import { estimateRegistration, estimateTranslation } from "./registration.ts";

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

function transformRaster(source, width, height, dx, dy, scale, rotationDegrees) {
  const target = new Uint8Array(width * height).fill(255);
  const angle = rotationDegrees * Math.PI / 180;
  const cosine = Math.cos(angle) * scale;
  const sine = Math.sin(angle) * scale;
  const centerX = (width - 1) / 2;
  const centerY = (height - 1) / 2;
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const centeredX = x - centerX;
      const centeredY = y - centerY;
      const targetX = Math.round(centerX + cosine * centeredX - sine * centeredY + dx);
      const targetY = Math.round(centerY + sine * centeredX + cosine * centeredY + dy);
      if (targetX >= 0 && targetX < width && targetY >= 0 && targetY < height) {
        if (source[y * width + x] < 255) target[targetY * width + targetX] = 0;
      }
    }
  }
  return target;
}

test("estimates bounded rotation and uniform scale", () => {
  const width = 160;
  const height = 120;
  const reference = makeRaster(width, height);
  const moving = transformRaster(reference, width, height, 1, -1, 1.01, 1);
  const result = estimateRegistration(reference, moving, width, height);

  assert.equal(result.dx, 1);
  assert.equal(result.dy, -1);
  assert.equal(result.scale, 1.01);
  assert.equal(result.rotationDegrees, 1);
  assert.ok(result.improvement > 0.01);
});

test("rejects registration when no material fit improvement exists", () => {
  const width = 160;
  const height = 120;
  const reference = makeRaster(width, height);
  const result = estimateRegistration(reference, reference, width, height);

  assert.equal(result.dx, 0);
  assert.equal(result.dy, 0);
  assert.equal(result.scale, 1);
  assert.equal(result.rotationDegrees, 0);
  assert.equal(result.improvement, 0);
});
