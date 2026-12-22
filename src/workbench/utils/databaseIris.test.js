import assert from "node:assert/strict";
import { test } from "node:test";

import {
  freshTableNames, IRIS_HUES, IRIS_OPENNESS, irisPupil, irisPupilScale, irisRadius, irisTableAt, irisTone,
  measureTables, paintIris, paintIrisHighlight, planIris,
} from "./databaseIris.js";

const table = (tableName, dataSizeBytes, modifiedAt = null) => ({ tableName, dataSizeBytes, modifiedAt });
const middleOf = (plan, index) => -Math.PI / 2 + (index + 0.5) * plan.slot;

// Records what a 2D context is asked to do and rejects anything not a number.
function recordingContext() {
  const strokes = [];
  const finite = (...values) => values.forEach((value) => assert.ok(Number.isFinite(value), `not a number: ${value}`));
  const gradient = () => ({ addColorStop(at, color) { finite(at); assert.match(color, /^rgba?\(\d+, \d+, \d+/); } });
  return {
    strokes,
    clearRect: finite, beginPath() {}, fill() {}, arc: finite,
    moveTo: finite, lineTo: finite, quadraticCurveTo: finite,
    createRadialGradient: (...values) => { finite(...values); return gradient(); },
    createLinearGradient: (...values) => { finite(...values); return gradient(); },
    stroke() { finite(this.lineWidth, this.globalAlpha ?? 1); strokes.push(this.lineWidth); },
  };
}

test("one list of tables is put in order once for all the sizes it is drawn at", () => {
  const tables = [table("hero", 900), table("skill", 400), table("item", 1200)];
  const portrait = planIris({ name: "game_db", tables });
  assert.equal(planIris({ name: "game_db", tables, detail: 0.3 }).tables, portrait.tables);
  // A database that was read again comes with another list, and with its changes.
  const again = planIris({ name: "game_db", tables: [...tables, table("buff", 10)] });
  assert.deepEqual(again.tables.map(({ name }) => name), ["buff", "hero", "item", "skill"]);
  assert.notEqual(planIris({ name: "log_db", tables }).tables, portrait.tables);
});

test("an eye belongs to its database: the same input draws the same eye, another name another one", () => {
  const tables = [table("hero", 900), table("skill", 400), table("item", 1200)];
  assert.deepEqual(planIris({ name: "game_db", tables }), planIris({ name: "game_db", tables }));
  assert.notDeepEqual(planIris({ name: "game_db", tables }).strands, planIris({ name: "log_db", tables }).strands);
});

test("tables reach by size and only the last few changed are fresh", () => {
  const tables = Array.from({ length: 40 }, (_, index) => table(`t${index}`, 1024 * 2 ** (index % 12), `2026-07-${String((index % 28) + 1).padStart(2, "0")} 10:30:00`));
  const measured = measureTables(tables, "game_db");
  const reach = (name) => measured.find((entry) => entry.name === name).size;
  assert.equal(reach("t0"), 0);
  assert.equal(reach("t11"), 1);
  assert.ok(reach("t5") > reach("t4"));
  const fresh = measured.filter((entry) => entry.fresh);
  assert.equal(fresh.length, 6);
  assert.equal(fresh.find((entry) => entry.fresh === 1).name, "t27");
  assert.ok(fresh.every((entry) => entry.fresh >= 0.5));
});

test("going down the list goes round the eye: tables stand by name, numbers as numbers", () => {
  const plan = planIris({ name: "db", tables: ["user", "stage10", "Hero", "stage2"].map((name) => table(name, 10)) });
  assert.deepEqual(plan.tables.map(({ name }) => name), ["Hero", "stage2", "stage10", "user"]);
});

test("equal tables end equally near the rim all the way round, larger ones nearer", () => {
  const ends = (index, tables) => {
    const plan = planIris({ name: "db", tables });
    const [from, to] = [index, index + 1].map((slot) => -Math.PI / 2 + slot * plan.slot);
    return Math.max(...plan.strands.filter((strand) => strand.layer === "table" && strand.angle >= from && strand.angle < to).map(({ to: end }) => end));
  };
  const tables = [table("a", 1), ...Array.from({ length: 11 }, (_, index) => table(`b${String(index).padStart(2, "0")}`, 5000)), table("z", 90000000)];
  const equal = Array.from({ length: 11 }, (_, index) => ends(index + 1, tables));
  assert.ok(Math.max(...equal) - Math.min(...equal) < 0.03, equal.join(" "));
  assert.ok(ends(0, tables) < Math.min(...equal));
  assert.ok(ends(12, tables) > Math.max(...equal));
  // Even the emptiest table shows beyond the slit's tip, where it points.
  assert.ok(ends(0, tables) > irisPupil(1).height);
});

test("the tables a list may call fresh are the ones the eye paints amber", () => {
  const tables = Array.from({ length: 20 }, (_, index) => table(`t${index}`, 10, index % 3 ? `2026-07-${String(index + 1).padStart(2, "0")} 08:00:00` : ""));
  const fresh = freshTableNames(tables);
  assert.deepEqual(fresh, ["t19", "t17", "t16", "t14"]);
  assert.deepEqual(measureTables(tables).filter((entry) => entry.fresh).map(({ name }) => name).sort(), [...fresh].sort());
  // The fourth and fifth changed at the same moment: neither is shown as newer.
  const tied = tables.map((entry) => (entry.tableName === "t13" ? { ...entry, modifiedAt: "2026-07-15 08:00:00" } : entry));
  assert.deepEqual(freshTableNames(tied), ["t19", "t17", "t16"]);
  assert.deepEqual(freshTableNames(tables.map((entry) => ({ ...entry, modifiedAt: "2026-07-15 08:00:00" }))), []);
  assert.deepEqual(freshTableNames([table("a", 1)]), []);
  assert.deepEqual(freshTableNames(null), []);
});

test("both field spellings are read, and unknown sizes still give every table a place", () => {
  const [snake] = measureTables([{ table_name: "hero", data_size_bytes: 10, modified_at: "2026-07-01 10:00:00" }]);
  assert.deepEqual([snake.name, snake.sized, snake.fresh], ["hero", true, 1]);
  const unknown = measureTables([table("a", null), table("b", undefined), { comment: "nameless" }], "db");
  assert.deepEqual(unknown.map(({ name, sized }) => [name, sized]), [["a", false], ["b", false]]);
  assert.ok(unknown.every(({ size }) => size > 0.3 && size < 0.8));
  assert.deepEqual(unknown, measureTables([table("a", null), table("b", undefined)], "db"));
  assert.deepEqual(measureTables(null), []);
});

test("pointing at a bundle names its table; the pupil and the outside name none", () => {
  const plan = planIris({ name: "game_db", tables: Array.from({ length: 27 }, (_, index) => table(`t${index}`, index + 1)) });
  for (let index = 0; index < 27; index += 1) {
    const angle = middleOf(plan, index);
    assert.equal(irisTableAt(plan, Math.cos(angle) * 0.8, Math.sin(angle) * 0.8), index);
  }
  assert.equal(irisTableAt(plan, 0, 0), -1);
  assert.equal(irisTableAt(plan, 0, -1.2), -1);
  assert.equal(irisTableAt(planIris({ name: "empty" }), 0.8, 0), -1);
});

test("an eye costs about the same for thirty tables and for five thousand", () => {
  const strands = (count) => planIris({ name: "db", tables: Array.from({ length: count }, (_, index) => table(`t${index}`, index)) }).strands.length;
  const few = strands(30);
  const many = strands(5000);
  assert.ok(few > 1200 && few < 3200, `few ${few}`);
  assert.ok(many < 3200, `many ${many}`);
  assert.ok(planIris({ name: "db", detail: 0.3 }).strands.length < planIris({ name: "db" }).strands.length / 3);
});

test("the pupil is a slit by day and wide at night, and may widen over the fibres at any time", () => {
  assert.ok(irisPupil(IRIS_OPENNESS.light).width < irisPupil(IRIS_OPENNESS.dark).width / 1.8);
  assert.ok(irisPupilScale(IRIS_OPENNESS.light) < irisPupilScale(IRIS_OPENNESS.dark));
  assert.equal(irisPupilScale(1), 1);
  const day = planIris({ name: "db", openness: IRIS_OPENNESS.light });
  const night = planIris({ name: "db", openness: IRIS_OPENNESS.dark });
  const roots = (plan) => plan.strands.filter(({ layer }) => layer === "deep").map(({ from }) => from);
  assert.deepEqual(roots(day), roots(night));
});

test("a chosen colour decides the eye, a grey one makes it smoky, the name decides otherwise", () => {
  const teal = irisTone("game_db", "#14a090");
  assert.ok(teal.hue > 170 && teal.hue < 195 && teal.vivid === 1);
  const grey = irisTone("game_db", "#808080");
  assert.ok(grey.vivid < 0.2);
  assert.ok(IRIS_HUES.includes(irisTone("game_db").hue));
  assert.deepEqual(irisTone("game_db"), irisTone("game_db", "not a colour"));
});

test("painting draws every strand once, marks each table on the rim and lights one on request", () => {
  const plan = planIris({ name: "game_db", tables: [table("hero", 900, "2026-07-01 10:00:00"), table("skill", 400), table("item", 0)] });
  for (const dark of [true, false]) {
    const full = recordingContext();
    paintIris(full, plan, { size: 232, dark });
    assert.equal(full.strokes.length, plan.strands.length + plan.tables.length);
    const small = recordingContext();
    paintIris(small, plan, { size: 32, dark });
    assert.equal(small.strokes.length, plan.strands.length);
    const lit = recordingContext();
    paintIrisHighlight(lit, plan, 1, { size: 232, dark });
    assert.ok(lit.strokes.length > 3);
    const dimmed = recordingContext();
    paintIrisHighlight(dimmed, plan, -1, { size: 232, dark });
    assert.equal(dimmed.strokes.length, 0);
  }
  assert.ok(irisRadius(232) < 116);
});
