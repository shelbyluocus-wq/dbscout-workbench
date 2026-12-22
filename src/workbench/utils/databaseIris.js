// A database drawn as a cat's eye. Every bundle of strands is one table, by
// name clockwise from the top, so going down the list goes round the eye. The
// nearer the rim a bundle ends, the more data it holds, and the tables changed
// last glow amber. The finer fibres underneath grow from the database's name, so
// two databases never share an eye.
//
// Everything here is pure: `planIris` turns a table list into geometry and
// `paintIris` puts that geometry on a 2D context. Nothing animates by itself.
import { compareNatural } from "./naturalOrder.js";
import { hexToOklch, oklchCss } from "./oklch.js";

const TURN = Math.PI * 2;
const STRANDS = 640;
const MAX_TABLE_STRANDS = 1400;
const MAX_STRANDS_PER_TABLE = 96;
const FRESH_LIMIT = 6;
const FRESH_SHARE = 0.2;
// The colours cats' eyes come in, as OKLCH hues: teal, green, gold, copper, blue.
export const IRIS_HUES = Object.freeze([178, 150, 104, 62, 218]);

const mix = (from, to, amount) => from + (to - from) * amount;
const clamp = (value, low, high) => Math.min(high, Math.max(low, value));

export function hashText(text) {
  let hash = 2166136261;
  for (const char of String(text ?? "")) {
    hash ^= char.codePointAt(0);
    hash = Math.imul(hash, 16777619);
  }
  return hash >>> 0;
}

export function seededRandom(seed) {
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
  return { hue: IRIS_HUES[hashText(name) % IRIS_HUES.length], vivid: 1 };
}

const numeric = (value) => {
  if (value === null || value === undefined || value === "") return null;
  const number = Number(value);
  return Number.isFinite(number) && number >= 0 ? number : null;
};
const tableName = (table) => String(table?.tableName ?? table?.table_name ?? "");
const tableBytes = (table) => numeric(table?.dataSizeBytes ?? table?.data_size_bytes);
function tableTime(table) {
  if (Number.isFinite(table?.modifiedTimestamp)) return table.modifiedTimestamp;
  const text = String(table?.modifiedAt ?? table?.modified_at ?? "").trim();
  const time = text ? Date.parse(text.replace(" ", "T")) : NaN;
  return Number.isFinite(time) ? time : null;
}

/**
 * Names of the last few tables that changed, latest first: the amber ones.
 * Tables that changed at the same moment stand or fall together, so after an
 * import that touched everything none of them is news.
 */
export function freshTableNames(tables) {
  const list = (Array.isArray(tables) ? tables : []).filter((table) => tableName(table));
  const latest = list
    .map((table) => ({ name: tableName(table), time: tableTime(table) }))
    .filter(({ time }) => time !== null)
    .sort((first, second) => second.time - first.time || compareNatural(first.name, second.name));
  const limit = Math.min(FRESH_LIMIT, Math.ceil(list.length * FRESH_SHARE));
  const cut = latest[limit]?.time;
  return latest.slice(0, limit).filter(({ time }) => time !== cut).map(({ name }) => name);
}

/**
 * The tables by name, with how much each holds (0–1, on a logarithmic scale
 * within this database) and how recently it changed compared with its
 * neighbours (0–1; only the last few tables score at all).
 */
export function measureTables(tables, seed = "") {
  const list = (Array.isArray(tables) ? tables : []).filter((table) => tableName(table))
    .sort((first, second) => compareNatural(tableName(first), tableName(second)));
  const weights = list.map((table) => {
    const size = tableBytes(table);
    return size === null ? null : Math.log1p(size);
  });
  const known = weights.filter((weight) => weight !== null);
  const low = Math.min(...known);
  const high = Math.max(...known);
  const latest = freshTableNames(list);
  const freshness = new Map(latest.map((name, rank) => [name, 1 - (rank / latest.length) * 0.5]));
  return list.map((table, index) => {
    const name = tableName(table);
    const weight = weights[index];
    // Without a size to go by, tables still differ, by name.
    const guess = 0.34 + 0.4 * seededRandom(hashText(`${seed}/${name}`))();
    const size = weight === null ? guess : high > low ? (weight - low) / (high - low) : 0.62;
    return { name, size, sized: weight !== null, fresh: freshness.get(name) || 0 };
  });
}

// One list of tables is drawn at several sizes (home header, portrait, switch
// label), and putting thousands of names in order costs more than painting a
// small eye. A list is replaced, never changed, when its database is read again.
const measured = new WeakMap();
function measureOnce(tables, seed) {
  if (!Array.isArray(tables)) return measureTables(tables, seed);
  const known = measured.get(tables);
  if (known?.seed === seed) return known.list;
  const list = Object.freeze(measureTables(tables, seed));
  measured.set(tables, { seed, list });
  return list;
}

// The slit: tall and narrow in daylight, wide open at night. Fibres always
// grow from the daylight slit, so the pupil can widen over them at any time.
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

/**
 * Geometry on a unit circle. `detail` (0–1) thins the strands for small sizes.
 */
export function planIris({ name = "", tables = [], openness = IRIS_OPENNESS.dark, detail = 1 } = {}) {
  const random = seededRandom(hashText(name));
  const pupil = irisPupil(openness);
  const list = measureOnce(tables, name);
  const count = list.length;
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
    const table = list[index];
    // Each table's bundle tapers to a soft tip instead of ending on a line.
    const across = ((at % perTable) + 0.2 + random() * 0.6) / perTable;
    const crown = perTable < 3 ? 1 : (1 - (2 * across - 1) ** 2) ** 0.62;
    const angle = -Math.PI / 2 + (index + 0.03 + across * 0.94) * slot;
    const from = pupilEdge(angle, SLIT) * 1.02;
    const root = pupilEdge(angle, pupil);
    const reach = root + (tableReach(table) - root) * (0.42 + 0.58 * crown) * (0.8 + 0.2 * random() ** 0.6);
    strand(table.fresh ? "fresh" : "table", angle, from, reach, (random() - 0.5) * 0.03,
      0.5 + random() * 0.85, (0.3 + 0.52 * crown) * (table.fresh ? 0.78 + 0.22 * table.fresh : 1));
  }
  return { name, tables: list, slot, pupil, strands };
}

// Where a table's longest strand ends, from the centre. Even the smallest clears
// the tip of the slit, so equal tables end equally near the rim all the way round.
const REACH = Object.freeze({ least: SLIT.height + 0.07, most: 0.975 });
const tableReach = (table) => mix(REACH.least, REACH.most, clamp(table.size, 0, 1));

/** The table under a point given in unit-circle coordinates, or -1. */
export function irisTableAt(plan, x, y) {
  const count = plan?.tables?.length || 0;
  const radius = Math.hypot(x, y);
  if (!count || radius > 1.08) return -1;
  const angle = Math.atan2(y, x);
  if (radius < pupilEdge(angle, plan.pupil)) return -1;
  const turned = (angle + Math.PI / 2 + TURN) % TURN;
  return Math.min(count - 1, Math.floor(turned / plan.slot));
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

// The daylight-independent slit in a 100-unit box, at the pupil's full width
// (openness 1); narrower pupils are this path scaled across.
export const IRIS_SLIT_PATH = (() => {
  // A quadratic edge peaks at half its control point's offset.
  const tall = SLIT.height * 50;
  const wide = 0.4 * 100;
  return `M50 ${50 - tall}Q${50 + wide} 50 50 ${50 + tall}Q${50 - wide} 50 50 ${50 - tall}Z`;
})();
export const irisPupilScale = (openness) => irisPupil(openness).width / 0.4;

const RIM = 0.885;
/** Radius of the eye itself inside a square of `size`; the rest is its rim. */
export const irisRadius = (size) => (size / 2) * RIM;

/**
 * Paints a plan into a square of `size` CSS pixels at the context's origin:
 * everything behind the pupil. The pupil and the reflection are separate
 * shapes (`IRIS_SLIT_PATH`), so they can move without repainting a fibre.
 */
export function paintIris(context, plan, { size, tone = irisTone(plan.name), dark = true, rim = size >= 96 } = {}) {
  const center = size / 2;
  const radius = rim ? irisRadius(size) : center - 0.5;
  const ink = inks(context, center, radius, tone, dark);
  const thickness = clamp(radius / 110, 0.42, 1.5);
  context.clearRect(0, 0, size, size);
  context.lineCap = "round";
  context.fillStyle = ink.body;
  context.beginPath();
  context.arc(center, center, radius, 0, TURN);
  context.fill();
  for (const strand of plan.strands) {
    context.globalAlpha = strand.alpha;
    context.lineWidth = strand.weight * thickness;
    context.strokeStyle = ink[strand.layer];
    strokeStrand(context, center, radius, strand);
  }
  context.globalAlpha = 1;

  // The dark ring that closes every eye, and the lid's shadow from above.
  const ring = context.createRadialGradient(center, center, radius * 0.72, center, center, radius);
  ring.addColorStop(0, ink.shade[0]);
  ring.addColorStop(0.62, ink.shade[1]);
  ring.addColorStop(1, ink.shade[2]);
  context.fillStyle = ring;
  context.beginPath();
  context.arc(center, center, radius, 0, TURN);
  context.fill();
  const lid = context.createLinearGradient(0, center - radius, 0, center);
  lid.addColorStop(0, ink.lid);
  lid.addColorStop(1, "rgba(0, 0, 0, 0)");
  context.fillStyle = lid;
  context.fill();

  if (!rim || !plan.tables.length) return;
  // One tick per table around the rim, like the marks on a dial.
  const marks = Math.min(plan.tables.length, 360);
  const every = plan.tables.length / marks;
  context.lineCap = "butt";
  for (let mark = 0; mark < marks; mark += 1) {
    const table = plan.tables[Math.floor(mark * every)];
    const angle = -Math.PI / 2 + (Math.floor(mark * every) + 0.5) * plan.slot;
    const outer = radius * (table.fresh ? 1.095 : 1.065);
    context.strokeStyle = table.fresh ? ink.rimFresh : ink.rim;
    context.lineWidth = table.fresh ? 1.6 : 1;
    context.beginPath();
    context.moveTo(center + Math.cos(angle) * radius * 1.035, center + Math.sin(angle) * radius * 1.035);
    context.lineTo(center + Math.cos(angle) * outer, center + Math.sin(angle) * outer);
    context.stroke();
  }
}

/** Lights one table's bundle on an otherwise empty overlay. */
export function paintIrisHighlight(context, plan, index, { size, dark = true } = {}) {
  context.clearRect(0, 0, size, size);
  if (!plan.tables[index]) return;
  const center = size / 2;
  const radius = irisRadius(size);
  const middle = -Math.PI / 2 + (index + 0.5) * plan.slot;
  // Hair-thin slots are widened so one table among hundreds can be seen.
  const spread = Math.max(plan.slot * 0.46, 0.022);
  const from = pupilEdge(middle, plan.pupil) * 1.02;
  const to = tableReach(plan.tables[index]);
  const glow = context.createRadialGradient(center, center, radius * from, center, center, radius);
  const [near, far] = dark ? ["rgba(255, 250, 236, 0.98)", "rgba(255, 244, 214, 0.55)"] : ["rgba(6, 26, 25, 0.95)", "rgba(6, 26, 25, 0.6)"];
  glow.addColorStop(0, near);
  glow.addColorStop(1, far);
  context.strokeStyle = glow;
  context.lineCap = "round";
  const lines = clamp(Math.round((spread * 2 * radius) / 1.6), 3, 40);
  const random = seededRandom(hashText(plan.tables[index].name));
  for (let line = 0; line < lines; line += 1) {
    const across = lines === 1 ? 0 : line / (lines - 1) - 0.5;
    const crown = Math.cos(across * Math.PI * 0.82);
    context.globalAlpha = 0.4 + 0.5 * crown;
    context.lineWidth = 0.7 + random() * 0.6;
    strokeStrand(context, center, radius, {
      angle: middle + across * 2 * spread, from, to: mix(from + 0.06, to, 0.72 + 0.28 * crown), bend: (random() - 0.5) * 0.02,
    });
  }
  context.globalAlpha = 1;
  context.lineWidth = 2;
  context.beginPath();
  context.moveTo(center + Math.cos(middle) * radius * 1.03, center + Math.sin(middle) * radius * 1.03);
  context.lineTo(center + Math.cos(middle) * radius * 1.12, center + Math.sin(middle) * radius * 1.12);
  context.stroke();
}
