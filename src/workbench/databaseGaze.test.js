import assert from "node:assert/strict";
import { test } from "node:test";

import { seenTables, useDatabaseGaze } from "./composables/databaseGaze.js";

test("pointing on either side is shared and says where it came from", () => {
  const list = useDatabaseGaze();
  const eye = useDatabaseGaze();
  list.present({ id: "home-1", name: "game_db" });
  assert.equal(eye.portrait.value.name, "game_db");
  list.lookAt("hero", "list");
  assert.deepEqual({ ...eye.gaze }, { table: "hero", from: "list" });
  eye.lookAt("skill", "eye");
  assert.deepEqual({ ...list.gaze }, { table: "skill", from: "eye" });
  eye.lookAt("", "eye");
  assert.deepEqual({ ...list.gaze }, { table: "", from: "" });
  list.withdraw("home-1");
});

test("another home in front looks away from the last table; the same home refreshed does not", () => {
  const { portrait, gaze, present, withdraw, lookAt } = useDatabaseGaze();
  present({ id: "home-1", tables: [] });
  lookAt("hero", "list");
  present({ id: "home-1", tables: [{ tableName: "hero" }] });
  assert.equal(gaze.table, "hero");
  present({ id: "home-2", tables: [] });
  assert.equal(gaze.table, "");
  // The home that left the front unmounts after its successor has presented.
  withdraw("home-1");
  assert.equal(portrait.value.id, "home-2");
  withdraw("home-2");
  assert.equal(portrait.value, null);
});

test("a database looked at once keeps its eye away from its home", () => {
  const { present, withdraw } = useDatabaseGaze();
  const tables = [{ tableName: "hero" }];
  present({ id: "home-3", connectionId: "s1", name: "game_db", tables });
  withdraw("home-3");
  assert.equal(seenTables("s1", "game_db"), tables);
  // The same name on another server is another database.
  assert.deepEqual(seenTables("s2", "game_db"), []);
  // Only so many are kept; the one looked at longest ago goes first.
  for (let i = 0; i < 24; i += 1) present({ id: `home-x${i}`, connectionId: "s1", name: `db_${i}`, tables });
  assert.deepEqual(seenTables("s1", "game_db"), []);
  assert.equal(seenTables("s1", "db_0"), tables);
  withdraw("home-x23");
});
