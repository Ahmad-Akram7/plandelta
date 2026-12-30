export type RegistrationEstimate = {
  dx: number;
  dy: number;
  scale: number;
  rotationDegrees: number;
  baselineError: number;
  registeredError: number;
  improvement: number;
};

function transformedError(
  reference: Uint8Array,
  moving: Uint8Array,
  width: number,
  height: number,
  dx: number,
  dy: number,
  scale: number,
  rotationDegrees: number,
): number {
  const radians = rotationDegrees * Math.PI / 180;
  const cosine = Math.cos(radians) * scale;
  const sine = Math.sin(radians) * scale;
  const centerX = (width - 1) / 2;
  const centerY = (height - 1) / 2;
  let total = 0;

  for (let y = 0; y < height; y += 1) {
    const centeredY = y - centerY;
    for (let x = 0; x < width; x += 1) {
      const centeredX = x - centerX;
      const movingX = Math.round(centerX + cosine * centeredX - sine * centeredY + dx);
      const movingY = Math.round(centerY + sine * centeredX + cosine * centeredY + dy);
      const movingValue =
        movingX >= 0 && movingX < width && movingY >= 0 && movingY < height
          ? moving[movingY * width + movingX]
          : 255;
      total += Math.abs(reference[y * width + x] - movingValue);
    }
  }

  return total / (width * height);
}

/**
 * Estimates a bounded page similarity transform.
 * dx/dy, scale and rotation map reference sample coordinates into the moving raster.
 * It deliberately rejects estimates at the configured search limits.
 */
export function estimateRegistration(
  reference: Uint8Array,
  moving: Uint8Array,
  width: number,
  height: number,
): RegistrationEstimate {
  if (width < 1 || height < 1 || reference.length !== width * height || moving.length !== width * height) {
    throw new Error("Registration rasters must have matching, non-empty dimensions.");
  }

  const maxX = Math.max(1, Math.round(width * 0.02));
  const maxY = Math.max(1, Math.round(height * 0.02));
  const translationsX = Array.from({ length: maxX * 2 + 1 }, (_, index) => index - maxX);
  const translationsY = Array.from({ length: maxY * 2 + 1 }, (_, index) => index - maxY);
  const scales = [0.98, 0.99, 1, 1.01, 1.02];
  const rotations = [-2, -1, 0, 1, 2];
  const baselineError = transformedError(reference, moving, width, height, 0, 0, 1, 0);
  let best = { dx: 0, dy: 0, scale: 1, rotationDegrees: 0, error: baselineError };

  for (const rotationDegrees of rotations) {
    for (const scale of scales) {
      for (const dy of translationsY) {
        for (const dx of translationsX) {
          if (dx === 0 && dy === 0 && scale === 1 && rotationDegrees === 0) continue;
          const error = transformedError(reference, moving, width, height, dx, dy, scale, rotationDegrees);
          const maxDimension = Math.max(width, height);
          const distance =
            dx * dx + dy * dy +
            Math.pow((scale - 1) * maxDimension, 2) +
            Math.pow(rotationDegrees * Math.PI / 180 * maxDimension / 2, 2);
          const bestDistance =
            best.dx * best.dx + best.dy * best.dy +
            Math.pow((best.scale - 1) * maxDimension, 2) +
            Math.pow(best.rotationDegrees * Math.PI / 180 * maxDimension / 2, 2);
          if (error < best.error - 0.001 || (Math.abs(error - best.error) <= 0.001 && distance < bestDistance)) {
            best = { dx, dy, scale, rotationDegrees, error };
          }
        }
      }
    }
  }

  const improvement = baselineError > 0 ? (baselineError - best.error) / baselineError : 0;
  const atTranslationLimit = Math.abs(best.dx) === maxX || Math.abs(best.dy) === maxY;
  const atScaleLimit = best.scale === scales[0] || best.scale === scales[scales.length - 1];
  const atRotationLimit = Math.abs(best.rotationDegrees) === 2;
  if (improvement < 0.01 || atTranslationLimit || atScaleLimit || atRotationLimit) {
    return {
      dx: 0,
      dy: 0,
      scale: 1,
      rotationDegrees: 0,
      baselineError,
      registeredError: baselineError,
      improvement: 0,
    };
  }

  return {
    dx: best.dx,
    dy: best.dy,
    scale: best.scale,
    rotationDegrees: best.rotationDegrees,
    baselineError,
    registeredError: best.error,
    improvement,
  };
}

/** Backwards-compatible translation-only entry point. */
export function estimateTranslation(
  reference: Uint8Array,
  moving: Uint8Array,
  width: number,
  height: number,
): RegistrationEstimate {
  return estimateRegistration(reference, moving, width, height);
}
