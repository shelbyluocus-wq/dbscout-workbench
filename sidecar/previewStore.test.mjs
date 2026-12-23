import assert from "node:assert/strict";
import test from "node:test";
import { createPreviewStore } from "./previewStore.mjs";

const target = { connectionId: "c", database: "db", table: "items" };

test("a preview is recalled only for its own kind and target", () => {
  const store = createPreviewStore();
  const id = store.remember("create", target, { draft: 1 });
  assert.deepEqual(store.recall("create", id, { ...target, confirmed: true }), { draft: 1 });
  assert.throws(() => store.recall("design", id, target), /重新预览/);
  assert.throws(() => store.recall("create", id, { ...target, table: "other" }), /table 与预览时不一致/);
  assert.throws(() => store.recall("create", "unknown", target), /重新预览/);
  store.forget(id);
  assert.throws(() => store.recall("create", id, target), /重新预览/);
});

test("previews expire and the store stays bounded", () => {
  let time = 0;
  const store = createPreviewStore(() => time);
  const first = store.remember("create", target, 1);
  const last = Array.from({ length: 50 }, () => store.remember("create", target, 2)).at(-1);
  assert.throws(() => store.recall("create", first, target), /重新预览/);
  assert.equal(store.recall("create", last, target), 2);
  time = 15 * 60 * 1000;
  assert.throws(() => store.recall("create", last, target), /已过期/);
});
