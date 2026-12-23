// Draws Blackcat's own wallpaper pair, "Night Coat" and "Snow Coat": one cat
// lying across the window, its coat seen twice. At night the fur is sleek: every
// strand is noise smeared along the lay of the coat (line integral convolution),
// and light catches the strands where that lay turns across it. By day it is
// long and white: tufts of hair painted one over the next, each tip resting on
// the roots beyond it and leaving them in its shade.
//
//   node scripts/build-coat-wallpapers.mjs                 # public/wallpapers
//   node scripts/build-coat-wallpapers.mjs --width 1280 --out /tmp/coat --png
//
// Deterministic for a given seed. Uses Playwright's Chromium to encode.
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const args = process.argv.slice(2);
const option = (name, fallback) => {
  const index = args.indexOf(`--${name}`);
  return index < 0 ? fallback : args[index + 1];
};
const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = resolve(option("out", join(root, "public", "wallpapers")));
const width = Number(option("width", 2560));
const height = Math.round(width * 9 / 16);
const seed = Number(option("seed", 58));
const only = option("only", "");
const asPng = args.includes("--png");
const scale = width / 1280;

function randomSource(start) {
  let state = start >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let value = Math.imul(state ^ (state >>> 15), 1 | state);
    value = (value + Math.imul(value ^ (value >>> 7), 61 | value)) ^ value;
    return ((value ^ (value >>> 14)) >>> 0) / 4294967296;
  };
}
const random = randomSource(seed);
const normal = (source) => () => Math.sqrt(-2 * Math.log(1 - source())) * Math.cos(2 * Math.PI * source());
const gaussian = normal(random);
const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
const smooth = (low, high, value) => {
  const t = clamp((value - low) / (high - low), 0, 1);
  return t * t * (3 - 2 * t);
};
const bump = (value, center, spread) => Math.exp(-(((value - center) / spread) ** 2));

// Gaussian lattice values joined by a cubic B-spline: smooth at any scale.
function noise(w, h, cellsX, cellsY, draw = gaussian) {
  const columns = cellsX + 4;
  const lattice = Float32Array.from({ length: columns * (cellsY + 4) }, draw);
  const field = new Float32Array(w * h);
  const weights = (t) => {
    const t2 = t * t, t3 = t2 * t;
    return [(1 - 3 * t + 3 * t2 - t3) / 6, (4 - 6 * t2 + 3 * t3) / 6, (1 + 3 * t + 3 * t2 - 3 * t3) / 6, t3 / 6];
  };
  const across = Array.from({ length: w }, (_, x) => {
    const at = (x / w) * cellsX;
    return [Math.floor(at), weights(at - Math.floor(at))];
  });
  const row = new Float32Array(columns);
  for (let y = 0; y < h; y += 1) {
    const at = (y / h) * cellsY;
    const top = Math.floor(at);
    const down = weights(at - top);
    for (let c = 0; c < columns; c += 1) {
      row[c] = down[0] * lattice[top * columns + c] + down[1] * lattice[(top + 1) * columns + c]
        + down[2] * lattice[(top + 2) * columns + c] + down[3] * lattice[(top + 3) * columns + c];
    }
    for (let x = 0; x < w; x += 1) {
      const [left, wx] = across[x];
      field[y * w + x] = wx[0] * row[left] + wx[1] * row[left + 1] + wx[2] * row[left + 2] + wx[3] * row[left + 3];
    }
  }
  return field;
}
function layered(w, h, cellsX, cellsY, octaves, gain, draw = gaussian) {
  const sum = new Float32Array(w * h);
  for (let octave = 0, weight = 1; octave < octaves; octave += 1, weight *= gain) {
    const layer = noise(w, h, cellsX * 2 ** octave, cellsY * 2 ** octave, draw);
    for (let index = 0; index < sum.length; index += 1) sum[index] += layer[index] * weight;
  }
  return standardise(sum);
}
function standardise(field) {
  let mean = 0;
  for (const value of field) mean += value;
  mean /= field.length;
  let spread = 0;
  for (const value of field) spread += (value - mean) ** 2;
  spread = Math.sqrt(spread / field.length) || 1;
  for (let index = 0; index < field.length; index += 1) field[index] = (field[index] - mean) / spread;
  return field;
}
function sample(field, w, h, x, y) {
  const px = clamp(x, 0, w - 1.001), py = clamp(y, 0, h - 1.001);
  const left = px | 0, top = py | 0, fx = px - left, fy = py - top, at = top * w + left;
  return (field[at] * (1 - fx) + field[at + 1] * fx) * (1 - fy)
    + (field[at + w] * (1 - fx) + field[at + w + 1] * fx) * fy;
}
function resize(field, w, h, toW, toH) {
  if (w === toW && h === toH) return field;
  const result = new Float32Array(toW * toH);
  for (let y = 0; y < toH; y += 1) {
    for (let x = 0; x < toW; x += 1) result[y * toW + x] = sample(field, w, h, ((x + 0.5) * w) / toW - 0.5, ((y + 0.5) * h) / toH - 0.5);
  }
  return result;
}
function blur(field, w, h, radius) {
  let from = field;
  for (let pass = 0; pass < 3; pass += 1) {
    for (const [stride, step, lines, length] of [[w, 1, h, w], [1, w, w, h]]) {
      const to = new Float32Array(from.length);
      for (let line = 0; line < lines; line += 1) {
        const start = line * stride;
        let sum = 0;
        for (let k = -radius; k <= radius; k += 1) sum += from[start + clamp(k, 0, length - 1) * step];
        for (let i = 0; i < length; i += 1) {
          to[start + i * step] = sum / (radius * 2 + 1);
          sum += from[start + Math.min(length - 1, i + radius + 1) * step] - from[start + Math.max(0, i - radius) * step];
        }
      }
      from = to;
    }
  }
  return from;
}
// Smears `texture` along the lay of the coat, `reach` pixels to either side.
function comb(texture, w, h, lay, reach, step = 1) {
  const result = new Float32Array(w * h);
  const steps = Math.max(1, Math.round(reach / step));
  const window = Float32Array.from({ length: steps }, (_, i) => 0.5 + 0.5 * Math.cos((Math.PI * i) / steps));
  let total = 0;
  for (const weight of window) total += weight * 2;
  for (let y = 0; y < h; y += 1) {
    for (let x = 0; x < w; x += 1) {
      let sum = 0;
      for (const way of [step, -step]) {
        let px = x, py = y;
        for (let i = 0; i < steps; i += 1) {
          const ix = clamp(px, 0, w - 1.001), iy = clamp(py, 0, h - 1.001);
          const left = ix | 0, top = iy | 0, fx = ix - left, fy = iy - top, at = top * w + left;
          sum += window[i] * ((texture[at] * (1 - fx) + texture[at + 1] * fx) * (1 - fy)
            + (texture[at + w] * (1 - fx) + texture[at + w + 1] * fx) * fy);
          px += way * lay.x[at];
          py += way * lay.y[at];
        }
      }
      result[y * w + x] = sum / total;
    }
  }
  return standardise(result);
}

// ── The lay of the coat ─────────────────────────────────────────────────────
const fold = layered(width, height, 3, 2, 3, 0.45);
const ripple = layered(width, height, 9, 6, 2, 0.5);
const angle = new Float32Array(width * height);
for (let y = 0; y < height; y += 1) {
  for (let x = 0; x < width; x += 1) {
    const u = x / width, v = y / height, at = y * width + x;
    angle[at] = 0.42 + 0.34 * Math.sin(2.1 * u + 1.2 * v + 0.6) + 0.19 * fold[at] + 0.15 * ripple[at];
  }
}

// ── The night coat: sleek strands ───────────────────────────────────────────
const layAt = (w, h) => {
  const turned = resize(angle, width, height, w, h);
  return { x: Float32Array.from(turned, Math.cos), y: Float32Array.from(turned, Math.sin) };
};
function strands(divisor, cell, reach, step) {
  const w = Math.round(width / divisor), h = Math.round(height / divisor);
  const texture = cell ? noise(w, h, Math.round(1280 / cell), Math.round(720 / cell))
    : Float32Array.from({ length: w * h }, gaussian);
  return resize(comb(texture, w, h, layAt(w, h), (reach * scale) / divisor, step), w, h, width, height);
}
const combed = () => ({
  fine: strands(1, 0, 46, 1),
  middle: strands(scale >= 1.5 ? 2 : 1, 3.2, 70, 1),
  locks: strands(scale >= 1.5 ? 4 : 2, 13, 110, 1.2),
});

// ── The snow coat: long tufts ───────────────────────────────────────────────
// Returns how much light reaches every pixel, from 0 (deep between two tufts)
// to 1 (a lit tip). Lengths are in pixels of the 1280-pixel-wide drawing.
const TUFT = Object.freeze({ length: 180, width: 26, along: 39, across: 13.5, hairs: 88, shade: 0.115, strays: 7000 });
const DAYLIGHT = Object.freeze([-0.55, -0.83]);
function tufted() {
  const source = randomSource(seed + 2);
  const draw = normal(source);
  // Where the coat parts into locks and where it lies smooth.
  const parting = layered(320, 180, 5, 3, 2, 0.5, draw);
  const light = new Float32Array(width * height).fill(0.45);
  const lay = (x, y) => sample(angle, width, height, x, y);

  // One soft dot of a hair, spread over the four pixels it touches.
  const dab = (x, y, value, alpha) => {
    const left = Math.floor(x), top = Math.floor(y);
    if (left < 0 || top < 0 || left >= width - 1 || top >= height - 1) return;
    const fx = x - left, fy = y - top, at = top * width + left;
    light[at] += (value - light[at]) * alpha * (1 - fx) * (1 - fy);
    light[at + 1] += (value - light[at + 1]) * alpha * fx * (1 - fy);
    light[at + width] += (value - light[at + width]) * alpha * (1 - fx) * fy;
    light[at + width + 1] += (value - light[at + width + 1]) * alpha * fx * fy;
  };
  const shade = (cx, cy, radius, amount) => {
    const bottom = Math.min(height - 1, Math.ceil(cy + radius)), right = Math.min(width - 1, Math.ceil(cx + radius));
    for (let y = Math.max(0, Math.floor(cy - radius)); y <= bottom; y += 1) {
      for (let x = Math.max(0, Math.floor(cx - radius)); x <= right; x += 1) {
        const away = ((x - cx) ** 2 + (y - cy) ** 2) / (radius * radius);
        if (away < 1) light[y * width + x] *= 1 - amount * (1 - away) ** 2;
      }
    }
  };

  // Tufts sit on a loose grid along the coat and are painted from its far end
  // back, so every tip ends up on top of the roots it covers.
  const along = TUFT.along * scale, across = TUFT.across * scale;
  const [cos, sin] = [Math.cos(0.62), Math.sin(0.62)];
  const half = Math.hypot(width, height) / 2 + TUFT.length * scale;
  const tufts = [];
  for (let a = -half; a < half; a += along) {
    for (let b = -half; b < half; b += across) {
      const x = width / 2 + cos * a - sin * b + (source() - 0.5) * along * 1.7;
      const y = height / 2 + sin * a + cos * b + (source() - 0.5) * across * 2.6;
      const tuft = { x, y, order: a + (source() - 0.5) * along * 2.2, size: source(), turn: draw(), curl: draw(), shine: draw() };
      const reach = TUFT.length * 1.4 * scale;
      if (x > -reach && y > -reach && x < width + 20 && y < height + 20) tufts.push(tuft);
    }
  }
  tufts.sort((first, second) => second.order - first.order);

  const girth = (t) => (t < 0.3 ? 0.72 + 0.28 * smooth(0, 0.3, t) : 0.04 + 0.96 * (1 - ((t - 0.3) / 0.7) ** 1.35));
  for (const tuft of tufts) {
    const length = TUFT.length * scale * (0.72 + 0.62 * tuft.size);
    const radius = (TUFT.width * scale * (0.7 + 0.7 * tuft.size)) / 2;
    const steps = Math.ceil(length / 0.6);
    const step = length / steps;
    const spine = [];
    for (let i = 0, x = tuft.x, y = tuft.y; i <= steps; i += 1) {
      const way = lay(x, y) + 0.13 * tuft.turn + 0.2 * tuft.curl * (i / steps - 0.35);
      const dx = Math.cos(way), dy = Math.sin(way);
      spine.push([x, y, -dy, dx]);
      x += dx * step;
      y += dy * step;
    }
    const parted = 0.35 + smooth(-1.1, 1.3, sample(parting, 320, 180, (tuft.x * 320) / width, (tuft.y * 180) / height));
    const stride = Math.max(1, Math.round((3 * scale) / step));
    for (let i = Math.round(steps * 0.28); i <= steps; i += stride) {
      const reach = (radius * girth(i / steps) * 1.15 + 1.6 * scale) * 1.5;
      shade(spine[i][0] + 0.3 * radius + 0.7 * scale, spine[i][1] + 0.55 * radius + 1.3 * scale, reach, TUFT.shade * parted * (stride * step) / (3.4 * scale));
    }
    const turned = lay(tuft.x, tuft.y);
    const sheen = clamp(bump(turned, 0.56, 0.24) + 0.7 * bump(turned, 0.2, 0.18), 0, 1);
    const lit = 0.52 + 0.27 * sheen + 0.05 * tuft.shine;
    const middle = spine[steps >> 1];
    const facing = Math.sign(middle[2] * DAYLIGHT[0] + middle[3] * DAYLIGHT[1]) || 1;
    const hairs = Math.round(TUFT.hairs * (0.7 + 0.6 * tuft.size));
    for (let hair = 0; hair < hairs; hair += 1) {
      const side = clamp(draw() * 0.42, -1, 1);
      const end = Math.round(steps * clamp(1.02 - 0.34 * Math.abs(side) ** 1.2 - 0.2 * source() ** 2, 0.4, 1));
      const tone = 0.095 * draw() + 0.11 * side * facing, stray = 0.1 * draw(), weight = 0.85 + 0.75 * source();
      for (let i = 0; i <= end; i += 1) {
        const t = i / steps, run = i / end;
        const [x, y, nx, ny] = spine[i];
        const off = (side * girth(t) + stray * t * t) * radius;
        const value = lit * (0.69 + 0.43 * smooth(0.05, 0.72, t)) + tone + 0.1 * smooth(0.7, 1, run);
        const alpha = clamp(weight * (0.3 + 0.5 * smooth(0, 0.18, run)) * (1 - 0.8 * smooth(0.62, 1, run)) * step, 0, 0.96);
        dab(x + nx * off, y + ny * off, value, alpha * 0.8);
        if (scale >= 1.5) dab(x + nx * (off + 0.6), y + ny * (off + 0.6), value, alpha * 0.55);
      }
    }
  }
  // Single long hairs lying across the tufts.
  for (let hair = 0; hair < TUFT.strays; hair += 1) {
    const steps = Math.round((35 + 60 * source()) * scale / 0.6);
    const value = 0.86 + 0.16 * source(), turn = 0.12 * draw();
    for (let i = 0, x = source() * width, y = source() * height; i < steps; i += 1) {
      const t = i / steps, way = lay(x, y) + turn * (0.4 + t);
      dab(x, y, value, 0.36 * Math.sin(Math.PI * Math.min(1, t * 1.05)) ** 0.7);
      x += Math.cos(way) * 0.6;
      y += Math.sin(way) * 0.6;
    }
  }
  return light;
}

// ── The light ───────────────────────────────────────────────────────────────
const oklch = (L, C, hue) => oklab(L, C * Math.cos((hue * Math.PI) / 180), C * Math.sin((hue * Math.PI) / 180));
function oklab(L, a, b) {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
}
const encode = (value) => {
  const c = clamp(value, 0, 1);
  return 255 * (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);
};
function render(shade) {
  const pixels = new Uint8Array(width * height * 3);
  const grain = randomSource(seed + 1);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const at = y * width + x;
      const colour = shade(x / width, y / height, at, x, y);
      for (let c = 0; c < 3; c += 1) pixels[at * 3 + c] = clamp(Math.round(encode(colour[c]) + grain() - 0.5), 0, 255);
    }
  }
  return pixels;
}
const slopeAt = (relief, x, y, at) => {
  const gain = width / 14;
  return [
    -(relief[at + (x < width - 1 ? 1 : 0)] - relief[at - (x > 0 ? 1 : 0)]) * gain,
    -(relief[at + (y < height - 1 ? width : 0)] - relief[at - (y > 0 ? width : 0)]) * gain,
  ];
};

const paintings = {
  // Black fur by night: ink, with cool light from the upper left running along
  // the strands and a few warm glints where it is brightest.
  "night-coat": () => {
    const { fine, middle, locks } = combed();
    const relief = blur(Float32Array.from(fold, (value, index) => 0.55 * value + 0.3 * locks[index]), width, height, Math.max(1, Math.round(width / 320)));
    return render((u, v, at, x, y) => {
      const [nx, ny] = slopeAt(relief, x, y, at);
      const strand = 0.46 * fine[at] + 0.34 * middle[at] + 0.36 * locks[at];
      const turn = angle[at] + 0.10 * locks[at] + 0.05 * middle[at];
      const light = 1 - smooth(0.05, 1.2, Math.hypot(u * 1.2, v * 1.0));
      const far = 0.55 * (1 - smooth(0.0, 0.75, Math.hypot((1 - u) * 1.1, (1 - v) * 0.9)));
      const reach = Math.max(light, far);
      const sheen = 0.9 * bump(turn, 0.56, 0.17) + 0.5 * bump(turn, 0.28, 0.10);
      const face = clamp(0.5 + 0.55 * (nx * -0.6 + ny * -0.8), 0, 1.6);
      const L = 0.135 + 0.030 * strand
        + (0.055 * face + 0.19 * sheen * (0.35 + 0.65 * reach)) * (0.30 + 0.70 * reach) * clamp(1 + 0.62 * strand, 0.05, 2.4);
      const warmth = far > light ? 1 : 0;
      const colour = oklch(clamp(L, 0.075, 0.5), 0.012 + 0.032 * sheen * reach + 0.005 * clamp(strand, 0, 2), 186 + 26 * smooth(0, 1, u) - 10 * warmth * far);
      const glint = clamp((strand - 1.15) * sheen * reach * 0.16, 0, 0.3);
      const gold = oklch(0.8, 0.12, 82);
      return colour.map((value, c) => value + gold[c] * glint);
    });
  },
  // The same cat in snow, in soft daylight from the upper left: ivory on the
  // tips, cool shade between the tufts, and no other colour.
  "snow-coat": () => {
    const light = tufted();
    const ivory = [0.0006, 0.0074], shadow = [-0.0118, -0.0112];
    return render((u, v, at) => {
      const lit = clamp(light[at], 0, 1.06), cool = clamp(1 - lit, 0, 1);
      return oklab(0.834 + 0.146 * lit, ivory[0] + (shadow[0] - ivory[0]) * cool, ivory[1] + (shadow[1] - ivory[1]) * cool);
    });
  },
};

// ── Encoding ────────────────────────────────────────────────────────────────
// Pale hairs are the first thing a hard compression smooths away.
const QUALITY = { "night-coat": 0.86, "snow-coat": 0.92 };
const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  await page.setContent("<canvas></canvas>");
  await mkdir(join(outDir, "thumbnails"), { recursive: true });
  for (const [name, paint] of Object.entries(paintings)) {
    if (only && only !== name) continue;
    const started = Date.now();
    const base64 = Buffer.from(paint()).toString("base64");
    console.log(`${name}: painted ${width}×${height} in ${((Date.now() - started) / 1000).toFixed(1)}s`);
    const files = await page.evaluate(async ({ base64: text, w, h, png, quality }) => {
      const bytes = Uint8Array.from(atob(text), (char) => char.charCodeAt(0));
      const image = new ImageData(w, h);
      for (let i = 0; i < w * h; i += 1) {
        image.data[i * 4] = bytes[i * 3];
        image.data[i * 4 + 1] = bytes[i * 3 + 1];
        image.data[i * 4 + 2] = bytes[i * 3 + 2];
        image.data[i * 4 + 3] = 255;
      }
      const source = new OffscreenCanvas(w, h);
      source.getContext("2d").putImageData(image, 0, 0);
      const read = async (canvas, type, quality) => {
        const buffer = new Uint8Array(await (await canvas.convertToBlob({ type, quality })).arrayBuffer());
        let result = "";
        for (let i = 0; i < buffer.length; i += 32768) result += String.fromCharCode(...buffer.subarray(i, i + 32768));
        return btoa(result);
      };
      const small = new OffscreenCanvas(320, 180);
      const context = small.getContext("2d");
      context.imageSmoothingQuality = "high";
      context.drawImage(source, 0, 0, 320, 180);
      return [await read(source, png ? "image/png" : "image/webp", quality), await read(small, "image/webp", 0.82)];
    }, { base64, w: width, h: height, png: asPng, quality: QUALITY[name] });
    const [full, thumbnail] = files.map((file) => Buffer.from(file, "base64"));
    await writeFile(join(outDir, `${name}.${asPng ? "png" : "webp"}`), full);
    await writeFile(join(outDir, "thumbnails", `${name}.webp`), thumbnail);
    console.log(`${name}: ${(full.length / 1024).toFixed(0)} KB, thumbnail ${(thumbnail.length / 1024).toFixed(1)} KB`);
  }
} finally {
  await browser.close();
}
