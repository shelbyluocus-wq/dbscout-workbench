import assert from "node:assert/strict";
import { test } from "node:test";

import {
  IRIS_HUES, IRIS_OPENNESS, irisColumns, irisHand, irisJob, irisPupil, irisRadius, irisTableAt, irisTone,
  measureTables, paintIris, planIris,
} from "./databaseIris.js";

const table = (tableName, dataSizeBytes, modifiedAt = null) => ({ tableName, dataSizeBytes, modifiedAt });
const plan = ({ tables = [], ...options } = {}) => planIris({ ...options, columns: irisColumns(tables) });
const day = (number) => `2026-07-${String(number).padStart(2, "0")} 08:00:00`;

// The tables as the eye shows them, clockwise from the top.
function measured(tables, seed) {
  const columns = irisColumns(tables);
  const { order, size, fresh } = measureTables(columns, seed);
  return [...order].map((index, place) => ({ name: columns.names[index], size: size[place], fresh: fresh[place] }));
}
const freshNames = (tables) => measured(tables).filter(({ fresh }) => fresh)
  .sort((first, second) => second.fresh - first.fresh).map(({ name }) => name);

// Records what a 2D context is asked to do and rejects anything not a number.
function recordingContext() {
  const strokes = [];
  const finite = (...values) => values.forEach((value) => assert.ok(Number.isFinite(value), `not a number: ${value}`));
  const gradient = () => ({ addColorStop(at, color) { finite(at); assert.match(color, /^rgba?\(\d+, \d+, \d+/); } });
  return {
    strokes,
    save() {}, restore() {}, beginPath() {}, fill() {}, clip() {},
    setTransform: finite, translate: finite, scale: finite, fillRect: finite, ellipse: finite, arc: finite,
    moveTo: finite, lineTo: finite, quadraticCurveTo: finite,
    createRadialGradient: (...values) => { finite(...values); return gradient(); },
    createLinearGradient: (...values) => { finite(...values); return gradient(); },
    stroke() { finite(this.lineWidth, this.globalAlpha ?? 1); strokes.push(this.strokeStyle); },
  };
}
function paint(job) {
  const context = recordingContext();
  const steps = paintIris(context, job);
  let pauses = 0;
  let step = steps.next();
  for (; !step.done; step = steps.next()) pauses += 1;
  return { ...step.value, pauses, strokes: context.strokes };
}

test("an eye belongs to its database: the same input draws the same eye, another name another one", () => {
  const tables = [table("hero", 900), table("skill", 400), table("item", 1200)];
  assert.deepEqual(plan({ name: "game_db", tables }), plan({ name: "game_db", tables }));
  assert.notDeepEqual(plan({ name: "game_db", tables }).strands, plan({ name: "log_db", tables }).strands);
});

test("the signature follows the tables: any change to what is drawn gives another one", () => {
  const tables = [table("hero", 900, day(1)), table("skill", 400, day(2))];
  const { signature } = irisColumns(tables);
  assert.equal(irisColumns(tables.map((entry) => ({ ...entry, tableComment: "not drawn" }))).signature, signature);
  for (const changed of [
    [table("hero", 901, day(1)), tables[1]],
    [table("hero", 900, day(3)), tables[1]],
    [table("heroes", 900, day(1)), tables[1]],
    [tables[0]],
    [table("hero", null, day(1)), tables[1]],
  ]) assert.notEqual(irisColumns(changed).signature, signature);
});

test("tables reach by size and only the last few changed are fresh", () => {
  const tables = Array.from({ length: 40 }, (_, index) => table(`t${index}`, 1024 * 2 ** (index % 12), day((index % 28) + 1)));
  const eye = measured(tables, "game_db");
  const reach = (name) => eye.find((entry) => entry.name === name).size;
  assert.equal(reach("t0"), 0);
  assert.equal(reach("t11"), 1);
  assert.ok(reach("t5") > reach("t4"));
  assert.equal(freshNames(tables).length, 6);
  assert.equal(freshNames(tables)[0], "t27");
});

test("tables that changed at the same moment are fresh together or not at all", () => {
  const tables = Array.from({ length: 20 }, (_, index) => table(`t${index}`, 10, index % 3 ? day(index + 1) : ""));
  assert.deepEqual(freshNames(tables), ["t19", "t17", "t16", "t14"]);
  // The fourth and fifth changed at the same moment: neither is shown as newer.
  assert.deepEqual(freshNames(tables.map((entry) => (entry.tableName === "t13" ? { ...entry, modifiedAt: day(15) } : entry))), ["t19", "t17", "t16"]);
  // An import touched everything: none of it is news.
  assert.deepEqual(freshNames(tables.map((entry) => ({ ...entry, modifiedAt: day(15) }))), []);
  assert.deepEqual(freshNames([table("a", 1)]), []);
});

test("tables stand clockwise by name, numbers as numbers", () => {
  const names = measured(["user", "stage10", "Hero", "stage2"].map((name) => table(name, 10))).map(({ name }) => name);
  assert.deepEqual(names, ["Hero", "stage2", "stage10", "user"]);
});

test("both field spellings are read, and unknown sizes still give every table a place", () => {
  assert.deepEqual(irisColumns([{ table_name: "hero", data_size_bytes: 10, modified_at: day(1) }]), irisColumns([table("hero", 10, day(1))]));
  const unknown = measured([table("a", null), table("b", undefined), { comment: "nameless" }], "db");
  assert.deepEqual(unknown.map(({ name }) => name), ["a", "b"]);
  assert.ok(unknown.every(({ size }) => size > 0.3 && size < 0.8));
  assert.deepEqual(measured(null), []);
});

test("equal tables end equally near the rim all the way round, larger ones nearer", () => {
  const tables = [table("a", 1), ...Array.from({ length: 11 }, (_, index) => table(`b${String(index).padStart(2, "0")}`, 5000)), table("z", 90000000)];
  const eye = plan({ name: "db", tables });
  const end = (index) => {
    const [from, to] = [index, index + 1].map((slot) => -Math.PI / 2 + slot * eye.slot);
    return Math.max(...eye.strands.filter((strand) => strand.layer === "table" && strand.angle >= from && strand.angle < to).map(({ to: tip }) => tip));
  };
  const equal = Array.from({ length: 11 }, (_, index) => end(index + 1));
  assert.ok(Math.max(...equal) - Math.min(...equal) < 0.03, equal.join(" "));
  assert.ok(end(0) < Math.min(...equal));
  assert.ok(end(12) > Math.max(...equal));
  // Even the emptiest table shows beyond the slit's tip, where it points.
  assert.ok(end(0) > irisPupil(1).height);
});

test("pointing at a bundle names its table; the pupil and the outside name none", () => {
  const openness = IRIS_OPENNESS.dark;
  for (let index = 0; index < 27; index += 1) {
    const { angle, from } = irisHand(27, openness, index);
    assert.equal(irisTableAt(27, openness, Math.cos(angle) * 0.8, Math.sin(angle) * 0.8), index);
    assert.equal(irisTableAt(27, openness, Math.cos(angle) * from * 0.95, Math.sin(angle) * from * 0.95), -1, "still in the pupil");
  }
  assert.equal(irisTableAt(27, openness, 0, -1.2), -1);
  assert.equal(irisTableAt(0, openness, 0.8, 0), -1);
});

test("an eye costs about the same for thirty tables and for five thousand", () => {
  const strands = (count) => plan({ name: "db", tables: Array.from({ length: count }, (_, index) => table(`t${index}`, index)) }).strands.length;
  const few = strands(30);
  const many = strands(5000);
  assert.ok(few > 1200 && few < 3200, `few ${few}`);
  assert.ok(many < 3200, `many ${many}`);
  assert.ok(plan({ name: "db", detail: 0.3 }).strands.length < plan({ name: "db" }).strands.length / 3);
});

test("the pupil is a slit by day and wide at night, and the fibres beneath stay the same", () => {
  assert.ok(irisPupil(IRIS_OPENNESS.light).width < irisPupil(IRIS_OPENNESS.dark).width / 1.8);
  const roots = (openness) => plan({ name: "db", openness }).strands.filter(({ layer }) => layer === "deep").map(({ from }) => from);
  assert.deepEqual(roots(IRIS_OPENNESS.light), roots(IRIS_OPENNESS.dark));
  assert.equal(irisJob({ size: 20, dark: true }).openness, IRIS_OPENNESS.dark);
  assert.equal(irisJob({ size: 20, dark: true, openness: 0 }).openness, 0);
});

test("a chosen colour decides the eye, a grey one makes it smoky, the name decides otherwise", () => {
  const teal = irisTone("game_db", "#14a090");
  assert.ok(teal.hue > 170 && teal.hue < 195 && teal.vivid === 1);
  assert.ok(irisTone("game_db", "#808080").vivid < 0.2);
  assert.ok(IRIS_HUES.includes(irisTone("game_db").hue));
  assert.deepEqual(irisTone("game_db"), irisTone("game_db", "not a colour"));
});

test("painting draws every strand once, marks the tables on a large eye and pauses often enough", () => {
  const tables = [table("hero", 900, day(1)), table("skill", 400), table("item", 0)];
  for (const dark of [true, false]) {
    const job = irisJob({ name: "game_db", tables, dark, size: 208, ratio: 2 });
    const { strands } = planIris({ ...job, detail: 1 });
    const large = paint(job);
    assert.equal(large.strokes.length, strands.length + tables.length);
    // A thread that has other things to do gets a turn every few dozen strands.
    assert.ok(large.pauses > strands.length / 60, `${large.pauses} pauses for ${strands.length} strands`);
    assert.equal(large.reach.length, tables.length);
    assert.deepEqual([...large.order].map((index) => job.columns.names[index]), ["hero", "item", "skill"]);
    const small = paint(irisJob({ name: "game_db", tables, dark, size: 20 }));
    assert.ok(small.strokes.length < strands.length / 3, `${small.strokes.length} strokes for a tiny eye`);
  }
  assert.ok(irisRadius(208) < 104);
});

test("what a painter gets is plain data that can be handed to another thread", () => {
  const job = irisJob({ name: "game_db", tables: [table("hero", 900, day(1))], size: 208, ratio: 2 });
  assert.deepEqual(structuredClone(job), job);
});
