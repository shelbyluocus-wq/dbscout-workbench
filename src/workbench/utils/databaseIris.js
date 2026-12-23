// A database drawn as a cat's eye, for people who switch the eyes on. Every
// bundle of strands is one table, by name clockwise from the top. The nearer the
// rim a bundle ends, the more data it holds, and the tables changed last glow
// amber. The finer fibres underneath grow from the database's name, so two
// databases never share an eye.
//
// Everything here is pure and draws one finished, still picture. Who draws it,
// and when, is `irisPainter.js`.
import { hexToOklch, oklchCss } from "./oklch.js";

const TURN = Math.PI * 2;
const STRANDS = 640;
const MAX_TABLE_STRANDS = 1400;
const MAX_STRANDS_PER_TABLE = 96;
const FRESH_LIMIT = 6;
const FRESH_SHARE = 0.2;
// Strands drawn between two chances to pause.
const STRANDS_PER_STEP = 48;
// The colours cats' eyes come in, as OKLCH hues: teal, green, gold, copper, blue.
export const IRIS_HUES = Object.freeze([178, 150, 104, 62, 218]);

const mix = (from, to, amount) => from + (to - from) * amount;
const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
const byName = new Intl.Collator(undefined, { sensitivity: "base", numeric: true });

function hashStep(hash, value) {
  return Math.imul(hash ^ value, 16777619);
}
function hashText(text, hash = 2166136261) {
  for (let index = 0; index < text.length; index += 1) hash = hashStep(hash, text.charCodeAt(index));
  return hash >>> 0;
}

function seededRandom(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let value = Math.imul(state ^ (state >>> 15), 1 | state);
    value = (value + Math.imul(value ^ (value >>> 7), 61 | value)) ^ value;
    return ((value ^ (value >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * The colour someone chose wins, a grey one giving a smoky eye; otherwise the
 * name decides. `vivid` (0–1) scales how saturated the fibres are.
 */
export function irisTone(name, color = "") {
  const chosen = hexToOklch(color);
  if (chosen) return { hue: chosen.hue, vivid: clamp(chosen.chroma / 0.09, 0.14, 1) };
  return { hue: IRIS_HUES[hashText(String(name ?? "")) % IRIS_HUES.length], vivid: 1 };
}

const numeric = (value) => {
  const number = value === null || value === undefined || value === "" ? NaN : Number(value);
  return number >= 0 ? number : NaN;
};
const tableName = (table) => String(table?.tableName ?? table?.table_name ?? "");
function tableTime(table) {
  if (Number.isFinite(table?.modifiedTimestamp)) return table.modifiedTimestamp;
  const text = String(table?.modifiedAt ?? table?.modified_at ?? "").trim();
  return text ? Date.parse(text.replace(" ", "T")) : NaN;
}

/**
 * What an eye needs to know about each table, in columns that are cheap to hand
 * to another thread (NaN: unknown), and a signature that changes with them.
 */
export function irisColumns(tables) {
  const list = (Array.isArray(tables) ? tables : []).filter((table) => tableName(table));
  const names = list.map(tableName);
  const sizes = Float64Array.from(list, (table) => numeric(table.dataSizeBytes ?? table.data_size_bytes));
  const times = Float64Array.from(list, tableTime);
  let signature = 2166136261;
  for (let index = 0; index < names.length; index += 1) {
    signature = hashText(names[index], hashStep(signature, 31));
    signature = hashStep(hashStep(signature, sizes[index] % 4294967296), times[index] / 1000);
  }
  return { names, sizes, times, signature: `${names.length}:${signature >>> 0}` };
}

/** Places of the last few tables that changed, latest first: the amber ones.
 *  Tables that changed at the same moment stand or fall together, so after an
 *  import that touched everything none of them is news. */
function freshTables({ names, times }) {
  const latest = [...times.keys()].filter((index) => !Number.isNaN(times[index]))
    .sort((first, second) => times[second] - times[first] || byName.compare(names[first], names[second]));
  const limit = Math.min(FRESH_LIMIT, Math.ceil(names.length * FRESH_SHARE));
  const cut = times[latest[limit]];
  return latest.slice(0, limit).filter((index) => times[index] !== cut);
}

/**
 * The tables by name: `order` (their places in the columns), how much each holds
 * (0–1, on a logarithmic scale within this database) and how recently it changed
 * (0–1; only the last few score at all).
 */
export function measureTables(columns, seed = "") {
  const { names, sizes } = columns;
  const order = Uint32Array.from(names.keys()).sort((first, second) => byName.compare(names[first], names[second]));
  const known = Float64Array.from(sizes, Math.log1p).filter((weight) => !Number.isNaN(weight));
  const low = known.reduce((least, weight) => Math.min(least, weight), Infinity);
  const high = known.reduce((most, weight) => Math.max(most, weight), -Infinity);
  const latest = freshTables(columns);
  const freshness = new Map(latest.map((index, rank) => [index, 1 - (rank / latest.length) * 0.5]));
  return {
    order,
    size: Float32Array.from(order, (index) => {
      // Without a size to go by, tables still differ, by name.
      if (Number.isNaN(sizes[index])) return 0.34 + 0.4 * seededRandom(hashText(`${seed}/${names[index]}`))();
      return high > low ? (Math.log1p(sizes[index]) - low) / (high - low) : 0.62;
    }),
    fresh: Float32Array.from(order, (index) => freshness.get(index) || 0),
  };
}

// The slit: tall and narrow in daylight, wide open at night.
const SLIT = Object.freeze({ height: 0.61, width: 0.085 });
export const IRIS_OPENNESS = Object.freeze({ light: 0.13, dark: 0.56 });
export function irisPupil(openness) {
  return { height: SLIT.height, width: mix(SLIT.width, 0.4, clamp(openness, 0, 1)) };
}
// How far the slit's edge lies from the centre in a direction (unit radius).
function pupilEdge(angle, { height, width }) {
  const rise = Math.abs(Math.sin(angle));
  const run = Math.abs(Math.cos(angle));
  let low = 0;
  let high = height;
  for (let step = 0; step < 12; step += 1) {
    const middle = (low + high) / 2;
    const y = (middle * rise) / height;
    if (middle * run <= width * (1 - y * y) && y <= 1) low = middle;
    else high = middle;
  }
  return low;
}

// Where a table's longest strand ends, from the centre. Even the smallest clears
// the tip of the slit, so equal tables end equally near the rim all the way round.
const REACH = Object.freeze({ least: SLIT.height + 0.07, most: 0.975 });
const tableReach = (size) => mix(REACH.least, REACH.most, clamp(size, 0, 1));

/** Geometry on a unit circle. `detail` (0–1) thins the strands for small sizes. */
export function planIris({ name = "", columns, openness = IRIS_OPENNESS.dark, detail = 1 }) {
  const random = seededRandom(hashText(name));
  const pupil = irisPupil(openness);
  const { order, size, fresh } = measureTables(columns, name);
  const count = order.length;
  const slot = TURN / Math.max(1, count);
  const strands = [];
  const strand = (layer, angle, from, to, bend, weight, alpha) => {
    strands.push({ layer, angle, from, to, bend, weight, alpha });
  };

  const under = Math.round(STRANDS * 1.25 * detail);
  const wave = [random() * TURN, random() * TURN];
  for (let index = 0; index < under; index += 1) {
    const angle = ((index + random() * 0.9) / under) * TURN;
    const rim = 0.955 + 0.02 * Math.sin(angle * 5 + wave[0]) + 0.012 * Math.sin(angle * 13 + wave[1]);
    strand(random() < 0.55 ? "deep" : "mid", angle, pupilEdge(angle, SLIT) * 1.01, rim - random() ** 3 * 0.3,
      (random() - 0.5) * 0.1, 0.5 + random() * 0.8, 0.3 + random() * 0.45);
  }
  // The frill where the pupil ends.
  const collar = Math.round(STRANDS * 0.5 * detail);
  for (let index = 0; index < collar; index += 1) {
    const angle = random() * TURN;
    const from = pupilEdge(angle, pupil);
    const frill = 0.05 + 0.022 * Math.sin(angle * 11 + wave[1]) + 0.016 * Math.sin(angle * 27 + wave[0]) + random() * 0.09;
    strand("collar", angle, from, from + frill, (random() - 0.5) * 0.06, 0.5 + random() * 0.7, 0.25 + random() * 0.4);
  }
  // Very large databases are thinned evenly; every table keeps its place.
  const perTable = clamp(Math.round((STRANDS * 1.15 * detail) / Math.max(1, count)), 1, MAX_STRANDS_PER_TABLE);
  const step = Math.max(1, (count * perTable) / (MAX_TABLE_STRANDS * Math.max(0.2, detail)));
  for (let position = 0; position < count * perTable; position += step) {
    const at = Math.floor(position);
    const index = Math.floor(at / perTable);
    // Each table's bundle tapers to a soft tip instead of ending on a line.
    const across = ((at % perTable) + 0.2 + random() * 0.6) / perTable;
    const crown = perTable < 3 ? 1 : (1 - (2 * across - 1) ** 2) ** 0.62;
    const angle = -Math.PI / 2 + (index + 0.03 + across * 0.94) * slot;
    const from = pupilEdge(angle, SLIT) * 1.02;
    const root = pupilEdge(angle, pupil);
    const reach = root + (tableReach(size[index]) - root) * (0.42 + 0.58 * crown) * (0.8 + 0.2 * random() ** 0.6);
    strand(fresh[index] ? "fresh" : "table", angle, from, reach, (random() - 0.5) * 0.03,
      0.5 + random() * 0.85, (0.3 + 0.52 * crown) * (fresh[index] ? 0.78 + 0.22 * fresh[index] : 1));
  }
  return { order, fresh, reach: size.map(tableReach), slot, pupil, strands };
}

function inks(context, center, radius, { hue, vivid }, dark) {
  const rays = (stops, strength) => {
    const gradient = context.createRadialGradient(center, center, 0, center, center, radius);
    for (const [at, lightness, chroma, tint] of stops) gradient.addColorStop(at, oklchCss(lightness, chroma * strength, tint));
    return gradient;
  };
  const ray = (stops) => rays(stops, vivid);
  // What changed lately is amber in every eye, however muted the rest is.
  const amber = (stops) => rays(stops, 1);
  // Near the slit an eye turns toward gold, whatever its colour.
  const core = mix(hue, 96, 0.72);
  const inner = mix(hue, 110, 0.36);
  return dark ? {
    body: ray([[0, 0.3, 0.06, core], [0.36, 0.3, 0.062, inner], [0.7, 0.24, 0.05, hue], [0.93, 0.155, 0.032, hue], [1, 0.11, 0.02, hue]]),
    deep: ray([[0.1, 0.42, 0.08, core], [0.45, 0.34, 0.07, inner], [0.8, 0.26, 0.055, hue], [1, 0.16, 0.03, hue]]),
    mid: ray([[0.1, 0.62, 0.115, core], [0.42, 0.6, 0.11, inner], [0.75, 0.48, 0.09, hue], [1, 0.27, 0.05, hue]]),
    collar: ray([[0.1, 0.72, 0.13, 88], [0.3, 0.8, 0.13, 98], [0.6, 0.7, 0.11, inner]]),
    table: ray([[0.12, 0.72, 0.125, core], [0.4, 0.82, 0.125, inner], [0.72, 0.77, 0.115, hue], [1, 0.6, 0.1, hue]]),
    fresh: amber([[0.12, 0.8, 0.13, 86], [0.42, 0.87, 0.135, 82], [0.75, 0.8, 0.15, 72], [1, 0.68, 0.14, 60]]),
    rim: oklchCss(0.62, 0.05, hue, 0.5),
    rimFresh: oklchCss(0.82, 0.15, 74, 0.95),
    shade: [oklchCss(0.1, 0.02, hue, 0), oklchCss(0.09, 0.02, hue, 0.46), oklchCss(0.09, 0.02, hue, 0.8)],
    lid: "rgba(2, 6, 6, 0.42)",
  } : {
    body: ray([[0, 0.93, 0.05, core], [0.36, 0.945, 0.04, inner], [0.7, 0.95, 0.026, hue], [0.93, 0.92, 0.034, hue], [1, 0.86, 0.045, hue]]),
    deep: ray([[0.1, 0.6, 0.1, core], [0.45, 0.66, 0.085, inner], [0.8, 0.64, 0.075, hue], [1, 0.5, 0.065, hue]]),
    mid: ray([[0.1, 0.76, 0.12, core], [0.42, 0.8, 0.09, inner], [0.75, 0.79, 0.075, hue], [1, 0.64, 0.075, hue]]),
    collar: ray([[0.1, 0.62, 0.13, 74], [0.3, 0.68, 0.13, 84], [0.6, 0.62, 0.11, inner]]),
    table: ray([[0.12, 0.56, 0.115, core], [0.4, 0.55, 0.11, inner], [0.72, 0.5, 0.1, hue], [1, 0.42, 0.08, hue]]),
    fresh: amber([[0.12, 0.66, 0.14, 76], [0.42, 0.7, 0.155, 70], [0.75, 0.64, 0.16, 58], [1, 0.54, 0.14, 50]]),
    rim: oklchCss(0.45, 0.04, hue, 0.42),
    rimFresh: oklchCss(0.62, 0.16, 58, 0.95),
    shade: [oklchCss(0.3, 0.05, hue, 0), oklchCss(0.25, 0.05, hue, 0.16), oklchCss(0.22, 0.045, hue, 0.66)],
    lid: "rgba(12, 32, 32, 0.12)",
  };
}

function strokeStrand(context, center, radius, { angle, from, to, bend }) {
  const half = angle + bend * 0.6;
  const end = angle + bend;
  const middle = ((from + to) / 2) * radius;
  context.beginPath();
  context.moveTo(center + Math.cos(angle) * from * radius, center + Math.sin(angle) * from * radius);
  context.quadraticCurveTo(center + Math.cos(half) * middle, center + Math.sin(half) * middle,
    center + Math.cos(end) * to * radius, center + Math.sin(end) * to * radius);
  context.stroke();
}

// Large eyes carry a rim of marks around them and a wet dome over them.
const hasRim = (size) => size >= 96;
/** Radius of the eye itself inside a square of `size`; the rest is its rim. */
export const irisRadius = (size) => (hasRim(size) ? (size / 2) * 0.885 : size / 2 - 0.5);

// One mark per table around the rim, like the marks on a dial.
function paintRim(context, center, radius, { order, fresh, slot }, ink) {
  const marks = Math.min(order.length, 360);
  const every = order.length / marks;
  context.lineCap = "butt";
  for (let mark = 0; mark < marks; mark += 1) {
    const index = Math.floor(mark * every);
    const angle = -Math.PI / 2 + (index + 0.5) * slot;
    const outer = radius * (fresh[index] ? 1.095 : 1.065);
    context.strokeStyle = fresh[index] ? ink.rimFresh : ink.rim;
    context.lineWidth = fresh[index] ? 1.6 : 1;
    context.beginPath();
    context.moveTo(center + Math.cos(angle) * radius * 1.035, center + Math.sin(angle) * radius * 1.035);
    context.lineTo(center + Math.cos(angle) * outer, center + Math.sin(angle) * outer);
    context.stroke();
  }
}

function paintPupil(context, center, radius, { height, width }) {
  // A quadratic edge peaks at half its control point's offset.
  const tall = height * radius;
  const wide = width * radius * 2;
  context.fillStyle = "#040808";
  context.beginPath();
  context.moveTo(center, center - tall);
  context.quadraticCurveTo(center + wide, center, center, center + tall);
  context.quadraticCurveTo(center - wide, center, center, center - tall);
  context.fill();
}

// One clean light, broad in a tiny eye, small in a portrait, where it must not
// take the colour from any table's bundle.
function paintGlint(context, center, radius, size) {
  const spread = clamp(54 / size, 0.62, 1) * radius;
  context.fillStyle = "rgba(255, 255, 255, 0.92)";
  context.beginPath();
  context.ellipse(center - 0.27 * radius, center - 0.37 * radius, 0.192 * spread, 0.094 * spread, -0.593, 0, TURN);
  context.fill();
}

// The wet dome: a broad sheen from above, and that light coming out again on
// the far side.
function paintDome(context, center, radius) {
  context.save();
  context.beginPath();
  context.arc(center, center, radius, 0, TURN);
  context.clip();
  for (const [x, y, wide, tall, light] of [[-0.28, -0.68, 1.24, 0.92, 0.2], [0.32, 0.56, 0.76, 0.6, 0.13]]) {
    context.save();
    context.translate(center + x * radius, center + y * radius);
    context.scale(wide * radius, tall * radius);
    const sheen = context.createRadialGradient(0, 0, 0, 0, 0, 1);
    sheen.addColorStop(0, `rgba(255, 255, 255, ${light})`);
    sheen.addColorStop(1, "rgba(255, 255, 255, 0)");
    context.fillStyle = sheen;
    context.fillRect(-1, -1, 2, 2);
    context.restore();
  }
  context.restore();
}

/**
 * Draws the picture a job asks for at the context's origin, `job.ratio` device
 * pixels to one CSS pixel. A generator: it stops wherever a thread that has
 * other things to do may want to pause, and returns where each table lies.
 */
export function* paintIris(context, { name, columns, tone, dark, size, ratio, openness }) {
  const rim = hasRim(size);
  const plan = planIris({ name, columns, openness, detail: rim ? 1 : Math.max(0.16, size / 96) });
  yield;
  const center = size / 2;
  const radius = irisRadius(size);
  const ink = inks(context, center, radius, tone, dark);
  const thickness = clamp(radius / 110, 0.42, 1.5);
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  context.lineCap = "round";
  context.fillStyle = ink.body;
  context.beginPath();
  context.arc(center, center, radius, 0, TURN);
  context.fill();
  for (let index = 0; index < plan.strands.length; index += 1) {
    const strand = plan.strands[index];
    context.globalAlpha = strand.alpha;
    context.lineWidth = strand.weight * thickness;
    context.strokeStyle = ink[strand.layer];
    strokeStrand(context, center, radius, strand);
    if (index % STRANDS_PER_STEP === STRANDS_PER_STEP - 1) yield;
  }
  context.globalAlpha = 1;

  // The dark ring that closes every eye, and the lid's shadow from above.
  const ring = context.createRadialGradient(center, center, radius * 0.72, center, center, radius);
  ring.addColorStop(0, ink.shade[0]);
  ring.addColorStop(0.62, ink.shade[1]);
  ring.addColorStop(1, ink.shade[2]);
  const lid = context.createLinearGradient(0, center - radius, 0, center);
  lid.addColorStop(0, ink.lid);
  lid.addColorStop(1, "rgba(0, 0, 0, 0)");
  context.beginPath();
  context.arc(center, center, radius, 0, TURN);
  for (const shade of [ring, lid]) {
    context.fillStyle = shade;
    context.fill();
  }
  if (rim && plan.order.length) paintRim(context, center, radius, plan, ink);
  paintPupil(context, center, radius, plan.pupil);
  paintGlint(context, center, radius, size);
  if (rim) paintDome(context, center, radius);
  return { order: plan.order, reach: plan.reach };
}

/** Everything a painter needs to know, small enough to send to another thread. */
export function irisJob({ name = "", tables = [], color = "", dark = false, size, ratio = 1, openness = null }) {
  return {
    name: String(name ?? ""),
    columns: irisColumns(tables),
    tone: irisTone(name, color),
    dark,
    size,
    ratio,
    openness: openness ?? (dark ? IRIS_OPENNESS.dark : IRIS_OPENNESS.light),
  };
}

/**
 * Which table (by its place clockwise from the top) lies under a point given in
 * unit-circle coordinates, or -1. The pupil and the outside belong to none.
 */
export function irisTableAt(count, openness, x, y) {
  const radius = Math.hypot(x, y);
  if (!count || radius > 1.08) return -1;
  const angle = Math.atan2(y, x);
  if (radius < pupilEdge(angle, irisPupil(openness))) return -1;
  return Math.min(count - 1, Math.floor(((angle + Math.PI / 2 + TURN) % TURN) / (TURN / count)));
}

/** The line that points out a table: its angle, and where along it the pupil ends. */
export function irisHand(count, openness, index) {
  const angle = -Math.PI / 2 + (index + 0.5) * (TURN / count);
  return { angle, from: pupilEdge(angle, irisPupil(openness)) };
}
