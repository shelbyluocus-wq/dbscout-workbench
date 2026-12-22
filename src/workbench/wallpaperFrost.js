// The content sheet shows the wallpaper as frosted paper would: its broad light
// and colour come through, its detail stays outside with the frame. A CSS blur
// this wide would be recomputed whenever the page above it repaints, so the
// soft copy is made once, small, when the picture has loaded, and is painted
// from then on like any other image.
const FROST_WIDTH = 320;
// Fraction of the picture's width each of the three passes reaches.
const FROST_REACH = 0.022;
// How much of the unblurred picture stays: too little to read as texture, but
// it keeps wide dark gradients from showing their steps.
const FROST_DETAIL = 0.18;

function blurLine(source, target, start, step, length, radius) {
  const span = radius * 2 + 1;
  const last = length - 1;
  for (let channel = 0; channel < 3; channel += 1) {
    const at = (index) => source[start + Math.min(last, Math.max(0, index)) * step + channel];
    let sum = 0;
    for (let offset = -radius; offset <= radius; offset += 1) sum += at(offset);
    for (let index = 0; index < length; index += 1) {
      target[start + index * step + channel] = sum / span;
      sum += at(index + radius + 1) - at(index - radius);
    }
  }
}

/**
 * Three box passes (close to a Gaussian) over opaque RGBA pixels. Edges repeat
 * their outermost pixel, so the picture does not darken towards its border.
 * Works in floating point: rounding between passes would band dark pictures.
 * `detail` (0–1) is the share of the original mixed back in.
 */
export function frostPixels(pixels, width, height, radius, detail = 0) {
  let source = Float32Array.from(pixels);
  let target = new Float32Array(source.length);
  const reach = Math.max(1, Math.round(radius));
  for (let pass = 0; pass < 3; pass += 1) {
    for (let y = 0; y < height; y += 1) blurLine(source, target, y * width * 4, 4, width, reach);
    [source, target] = [target, source];
    for (let x = 0; x < width; x += 1) blurLine(source, target, x * 4, width * 4, height, reach);
    [source, target] = [target, source];
  }
  // Ordered dithering spreads the last rounding step, which a wide, dark
  // gradient would otherwise show as contour lines once it is scaled up.
  const result = new Uint8ClampedArray(source.length);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const index = (y * width + x) * 4;
      const threshold = (BAYER[(y % 4) * 4 + (x % 4)] + 0.5) / 16;
      for (let channel = 0; channel < 3; channel += 1) {
        const soft = source[index + channel];
        result[index + channel] = Math.floor(soft + (pixels[index + channel] - soft) * detail + threshold);
      }
      result[index + 3] = 255;
    }
  }
  return result;
}
const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

/**
 * A canvas with a loaded <img>, <canvas> or <video> frame, no larger than the
 * soft copy needs; null when it cannot be drawn. Never throws. Drawing decodes
 * the whole picture on the main thread, so read a large one through this once.
 */
export function shrinkWallpaper(media, { document = globalThis.document } = {}) {
  try {
    const fullWidth = media.naturalWidth || media.videoWidth || media.width;
    const fullHeight = media.naturalHeight || media.videoHeight || media.height;
    if (!fullWidth || !fullHeight) return null;
    const canvas = document.createElement("canvas");
    canvas.width = Math.min(FROST_WIDTH, fullWidth);
    canvas.height = Math.max(1, Math.round(canvas.width * fullHeight / fullWidth));
    const context = canvas.getContext("2d", { willReadFrequently: true });
    context.imageSmoothingQuality = "high";
    context.drawImage(media, 0, 0, canvas.width, canvas.height);
    return canvas;
  } catch {
    return null;
  }
}

/**
 * A soft copy of a loaded <img>, <canvas> or <video> frame as a data URL with
 * the same proportions, or "" when it cannot be read back. Never throws.
 */
export function frostWallpaper(media, { document = globalThis.document } = {}) {
  try {
    const canvas = shrinkWallpaper(media, { document });
    if (!canvas) return "";
    const { width, height } = canvas;
    const context = canvas.getContext("2d");
    const image = context.getImageData(0, 0, width, height);
    image.data.set(frostPixels(image.data, width, height, width * FROST_REACH, FROST_DETAIL));
    context.putImageData(image, 0, 0);
    return canvas.toDataURL("image/png");
  } catch {
    return "";
  }
}
