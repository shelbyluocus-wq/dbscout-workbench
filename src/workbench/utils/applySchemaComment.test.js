import test from "node:test";
import assert from "node:assert/strict";
import { applySchemaComment } from "./applySchemaComment.js";
import { mockWorkbenchInvoke } from "../mock/mockBackend.js";

const source = { database: "game_db", tableName: "player" };
const nickname = { kind: "column", columnName: "nickname", comment: "昵称" };

test("field save sends just the comment and both signatures, preserving the rest of the table", async () => {
  const calls = [];
  const edited = await applySchemaComment(async (command, payload) => {
    calls.push({ command, payload });
    return mockWorkbenchInvoke(command, payload);
  }, source, nickname, "玩家昵称");
  try {
    assert.equal(edited.status, "applied");
    assert.deepEqual(calls.map((c) => c.command), ["preview_table_design_change", "apply_table_design_change"]);
    assert.deepEqual(calls[1].payload.draft, { columnName: "nickname", expectedComment: "昵称", comment: "玩家昵称" });
    assert.ok(calls[1].payload.schemaSignature);
    assert.ok(calls[1].payload.previewSignature);
    assert.equal(edited.preview.statements.length, 1);
    assert.equal(edited.schema.columns.find((c) => c.column_name === "nickname").column_comment, "玩家昵称");
    assert.equal(edited.schema.columns.find((c) => c.column_name === "username").column_comment, "用户名");
    assert.equal(edited.schema.table_comment, "玩家账号表");
  } finally {
    await applySchemaComment(mockWorkbenchInvoke, source, { ...nickname, comment: "玩家昵称" }, "昵称");
  }
});

test("table save can clear the comment without changing any column", async () => {
  const before = await mockWorkbenchInvoke("get_table_design", source);
  const target = { kind: "table", comment: before.table_comment };
  const edited = await applySchemaComment(mockWorkbenchInvoke, source, target, "");
  try {
    assert.equal(edited.status, "applied");
    assert.equal(edited.schema.table_comment, "");
    assert.deepEqual(edited.schema.columns, before.columns);
    assert.equal(edited.preview.statements.length, 1);
  } finally {
    await applySchemaComment(mockWorkbenchInvoke, source, { ...target, comment: "" }, target.comment);
  }
});

test("no-op, missing, conflicting or unverifiable edits never reach apply", async () => {
  for (const [target, comment, status] of [
    [nickname, "昵称", "unchanged"],
    [{ ...nickname, columnName: "missing_field" }, "新备注", "missing-column"],
    [{ ...nickname, comment: "older" }, "新备注", "stale"],
  ]) {
    const outcome = await applySchemaComment((command, payload) => {
      assert.equal(command, "preview_table_design_change");
      return mockWorkbenchInvoke(command, payload);
    }, source, target, comment);
    assert.equal(outcome.status, status);
  }
  for (const preview of [{ statements: ["ALTER TABLE"] }, {}, { conflicts: ["schema changed"] }]) {
    const outcome = await applySchemaComment((command) => {
      assert.equal(command, "preview_table_design_change");
      return preview;
    }, source, nickname, "新备注");
    assert.equal(outcome.status, preview.conflicts ? "conflict" : "invalid-preview");
  }
});
