export type TranslationEstimate = {
  dx: number;
  dy: number;
  baselineError: number;
  registeredError: number;
  improvement: number;
};

function meanAbsoluteError(
  reference: Uint8Array,
  moving: Uint8Array,
  width: number,
  height: number,
  dx: number,
  dy: number,
): number {
  const left = Math.max(0, -dx);
  const top = Math.max(0, -dy);
  const right = Math.min(width, width - dx);
  const bottom = Math.min(height, height - dy);
  let total = 0;
  let samples = 0;

  for (let y = top; y < bottom; y += 1) {
    const referenceRow = y * width;
    const movingRow = (y + dy) * width;
    for (let x = left; x < right; x += 1) {
      total += Math.abs(reference[referenceRow + x] - moving[movingRow + x + dx]);
      samples += 1;
    }
  }

  return samples ? total / samples : Number.POSITIVE_INFINITY;
}

/** Estimates a small translation of the moving raster relative to the reference. */
export function estimateTranslation(
  reference: Uint8Array,
  moving: Uint8Array,
  width: number,
  height: number,
): TranslationEstimate {
  if (width < 1 || height < 1 || reference.length !== width * height || moving.length !== width * height) {
    throw new Error("Registration rasters must have matching, non-empty dimensions.");
  }

  const maxX = Math.max(1, Math.round(width * 0.02));
  const maxY = Math.max(1, Math.round(height * 0.02));
  const baselineError = meanAbsoluteError(reference, moving, width, height, 0, 0);
  let best = { dx: 0, dy: 0, error: baselineError };

  for (let dy = -maxY; dy <= maxY; dy += 1) {
    for (let dx = -maxX; dx <= maxX; dx += 1) {
      if (dx === 0 && dy === 0) continue;
      const error = meanAbsoluteError(reference, moving, width, height, dx, dy);
      if (
        error < best.error - 0.001 ||
        (Math.abs(error - best.error) <= 0.001 && dx * dx + dy * dy < best.dx * best.dx + best.dy * best.dy)
      ) {
        best = { dx, dy, error };
      }
    }
  }

  const improvement = baselineError > 0 ? (baselineError - best.error) / baselineError : 0;
  const hitSearchLimit = Math.abs(best.dx) === maxX || Math.abs(best.dy) === maxY;
  if (improvement < 0.01 || hitSearchLimit) {
    return { dx: 0, dy: 0, baselineError, registeredError: baselineError, improvement: 0 };
  }

  return {
    dx: best.dx,
    dy: best.dy,
    baselineError,
    registeredError: best.error,
    improvement,
  };
}
