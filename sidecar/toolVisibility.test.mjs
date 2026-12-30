import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { hiddenGroups, permissionsFile, toolsOf } from "./toolVisibility.mjs";

test("the desktop's settings decide which groups are hidden", async () => {
  const folder = await mkdtemp(path.join(os.tmpdir(), "blackcat-permissions-"));
  const file = permissionsFile({ DBSCOUT_CONTROL_ENDPOINT: path.join(folder, "control-endpoint.json") });
  try {
    assert.equal(file, path.join(folder, "control-config.json"));
    const defaults = ["readProject", "scanRelations", "editRelations"];
    assert.deepEqual(await hiddenGroups(file), defaults);
    for (const [saved, hidden] of [
      ['{"enabled":true}', defaults],
      ['{"permissions":{"navigate":false,"scanRelations":true}}', ["navigate", "readProject", "editRelations"]],
      ['{"permissions":{"tableTransfer":false}}', ["tableTransfer", "readProject", "scanRelations", "editRelations"]],
      // Unreadable settings hide nothing: the desktop still checks each request.
      ["{", []],
    ]) {
      await writeFile(file, saved);
      assert.deepEqual(await hiddenGroups(file), hidden, saved);
    }
    assert.ok(toolsOf(["scanRelations"]).has("start_reference_scan"));
    assert.ok(toolsOf(["tableTransfer"]).has("list_table_transfer_templates"));
    assert.ok(toolsOf(["tableTransfer"]).has("run_table_transfer"));
  } finally {
    await rm(folder, { recursive: true, force: true });
  }
});
