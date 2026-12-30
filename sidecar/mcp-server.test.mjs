import assert from "node:assert/strict";
import path from "node:path";
import net from "node:net";
import os from "node:os";
import { mkdtemp, rename, rm, writeFile } from "node:fs/promises";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { toolsOf, TOOL_GROUPS } from "./toolVisibility.mjs";

import { Client as ModernClient } from "@modelcontextprotocol/client";
import { StdioClientTransport as ModernStdioClientTransport } from "@modelcontextprotocol/client/stdio";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { ToolListChangedNotificationSchema } from "@modelcontextprotocol/sdk/types.js";

const directory = path.dirname(fileURLToPath(import.meta.url));
const serverPath = process.env.DBSCOUT_MCP_SERVER_PATH
  ? path.resolve(process.env.DBSCOUT_MCP_SERVER_PATH)
  : path.join(directory, "mcp-server.mjs");
const everyPermission = { enabled: true, permissions: Object.fromEntries(Object.keys(TOOL_GROUPS).map((group) => [group, true])) };
// A settings folder of its own, with every permission on: the catalogue tests
// must not depend on the desktop installed on this computer.
const settings = await mkdtemp(path.join(os.tmpdir(), "blackcat-mcp-settings-"));
await writeFile(path.join(settings, "control-config.json"), JSON.stringify(everyPermission));
test.after(() => rm(settings, { recursive: true, force: true }));
const serverOptions = {
  command: process.execPath,
  args: [serverPath],
  stderr: "pipe",
  env: { ...process.env, DBSCOUT_CONTROL_ENDPOINT: path.join(settings, "endpoint.json") },
};

function assertCuratedTools(tools) {
  const names = tools.map((tool) => tool.name);
  assert.ok(names.includes("open_table"));
  for (const name of ["get_workbench_context", "get_mcp_capabilities", "list_connections", "scroll_table", "run_ui_actions"]) {
    assert.ok(names.includes(name), `${name} must be discoverable`);
  }
  const batch = tools.find((tool) => tool.name === "run_ui_actions");
  for (const name of ["get_relation_overview", "get_table_relations", "get_record_relations", "read_reference_rows", "get_relation_rules", "read_relation_code", "search_relation_code", "start_reference_scan", "get_reference_scan", "control_reference_scan", "preview_relation_rule", "apply_relation_rule"]) {
    const relationTool = tools.find((tool) => tool.name === name);
    assert.ok(relationTool, name);
    assert.ok(relationTool.inputSchema.required.includes("connectionId"), name);
    assert.ok(relationTool.inputSchema.required.includes("database"), name);
  }
  assert.ok(tools.find((tool) => tool.name === "apply_relation_rule").inputSchema.required.includes("confirmed"));
  assert.equal(batch.inputSchema.properties.mode.default, "fast");
  assert.equal(batch.inputSchema.properties.detail.default, "compact");
  assert.ok(names.includes("export_table_xlsx"));
  assert.ok(names.includes("preview_import_xlsx"));
  assert.ok(names.includes("import_table_xlsx"));
  assert.ok(names.includes("list_table_transfer_templates"));
  assert.ok(names.includes("run_table_transfer"));
  assert.equal(tools.find((tool) => tool.name === "list_table_transfer_templates")?.annotations?.readOnlyHint, true);
  const runTransfer = tools.find((tool) => tool.name === "run_table_transfer");
  assert.equal(runTransfer?.annotations?.destructiveHint, true);
  assert.ok(runTransfer.inputSchema.required.includes("template"));
  assert.ok(runTransfer.inputSchema.required.includes("confirmed"));
  assert.equal(runTransfer.inputSchema.properties.scriptPath, undefined);
  assert.equal(runTransfer.inputSchema.properties.projectRoot, undefined);
  assert.ok(names.includes("run_read_query"));
  assert.ok(names.includes("read_table_page"));
  for (const name of ["run_write_query", "undo_ai_write", "apply_table_design_change", "create_table", "copy_tables", "rename_table", "drop_tables"]) {
    const tool = tools.find((entry) => entry.name === name);
    assert.ok(tool, `${name} must be exposed`);
    assert.equal(tool.annotations.readOnlyHint, false);
    assert.equal(tool.annotations.destructiveHint, true);
    assert.ok(tool.inputSchema.required.includes("confirmed"));
    assert.ok(tool.inputSchema.required.includes(name === "copy_tables" ? "targetDatabase" : "database"));
    assert.ok(tool.inputSchema.required.includes(name === "copy_tables" ? "targetConnectionId" : "connectionId"));
  }
  for (const name of ["list_ai_writes", "get_table_design", "preview_table_design_change", "preview_create_table"]) {
    assert.equal(tools.find((tool) => tool.name === name)?.annotations?.readOnlyHint, true);
  }
  const column = tools.find((tool) => tool.name === "preview_table_design_change").inputSchema.properties.draft.properties.columns.items;
  assert.equal(column.properties.unsigned.type, "boolean");
  assert.ok(!column.required.includes("unsigned"));
  for (const name of ["create_table", "apply_table_design_change"]) {
    const { properties, required } = tools.find((tool) => tool.name === name).inputSchema;
    assert.ok(required.includes("previewId"), name);
    assert.equal(properties.draft, undefined, `${name} must not ask for the draft again`);
  }
  assert.ok(tools.find((tool) => tool.name === "run_write_query").inputSchema.required.includes("expectedRows"));
  // Folded into the tools that already did the same.
  for (const name of ["sample_rows", "find_related_tables", "refresh_database_profile", "search_database_profile", "focus_row", "focus_column", "reveal_workbench", "test_relation_rule_page"]) {
    assert.ok(!names.includes(name), name);
  }
  // Every AI client reads the whole catalogue before it does anything.
  assert.ok(tools.length <= 48, `${tools.length} tools`);
  assert.ok(JSON.stringify(tools).length < 38_500, `${JSON.stringify(tools).length} characters`);
  assert.ok(names.includes("refresh_table"));
  assert.equal(
    tools.find((tool) => tool.name === "import_table_xlsx")?.annotations?.destructiveHint,
    true
  );
  const pageTool = tools.find((tool) => tool.name === "read_table_page");
  assert.equal(pageTool?.inputSchema?.properties?.limit?.maximum, 1000);
  assert.equal(pageTool?.inputSchema?.properties?.offset?.minimum, 0);
  for (const name of ["filters", "sort", "columns"]) {
    assert.ok(pageTool.inputSchema.properties[name], name);
    assert.ok(!pageTool.inputSchema.required?.includes(name), name);
  }
}

test("external MCP remains compatible with a 2025-era client", async () => {
  const transport = new StdioClientTransport(serverOptions);
  const client = new Client({ name: "blackcat-legacy-test", version: "1.0.0" });
  try {
    await client.connect(transport);
    const { tools } = await client.listTools();
    assertCuratedTools(tools);
  } finally {
    await client.close();
  }
});

test("external MCP supports a client pinned to the 2026-07-28 protocol", async () => {
  const transport = new ModernStdioClientTransport(serverOptions);
  const client = new ModernClient(
    { name: "blackcat-modern-test", version: "1.0.0" },
    { versionNegotiation: { mode: { pin: "2026-07-28" } } }
  );
  try {
    await client.connect(transport);
    assert.equal(client.getProtocolEra(), "modern");
    const { tools } = await client.listTools();
    assertCuratedTools(tools);
  } finally {
    await client.close();
  }
});

test("external MCP is selected as modern during automatic protocol negotiation", async () => {
  const transport = new ModernStdioClientTransport(serverOptions);
  const client = new ModernClient(
    { name: "blackcat-auto-negotiation-test", version: "1.0.0" },
    { versionNegotiation: { mode: "auto" } }
  );
  try {
    await client.connect(transport);
    assert.equal(client.getProtocolEra(), "modern");
    const { tools } = await client.listTools();
    assertCuratedTools(tools);
  } finally {
    await client.close();
  }
});

async function withDesktop(hello, run, answer = () => ({ columns: ["id"], rows: [["1"]] })) {
  const requests = [];
  const sockets = new Set();
  const listener = net.createServer((socket) => {
    sockets.add(socket);
    createInterface({ input: socket }).on("line", (line) => {
      const request = JSON.parse(line);
      if (request.op !== "hello") requests.push(request);
      const reply = request.op === "hello"
        ? { ok: true, protocolVersion: 1, ...hello }
        : { id: request.id, ok: true, data: answer(request) };
      socket.write(`${JSON.stringify(reply)}\n`);
    });
  });
  await new Promise((resolve) => listener.listen(0, "127.0.0.1", resolve));
  const temp = await mkdtemp(path.join(os.tmpdir(), "blackcat-mcp-read-test-"));
  const discovery = path.join(temp, "endpoint.json");
  await writeFile(discovery, JSON.stringify({
    port: listener.address().port, token: "test", pid: process.pid, protocolVersion: 1,
  }));
  await writeFile(path.join(temp, "control-config.json"), JSON.stringify(everyPermission));
  const client = new Client({ name: "read-test", version: "1.0.0" });
  try {
    await client.connect(new StdioClientTransport({
      ...serverOptions, env: { ...process.env, DBSCOUT_CONTROL_ENDPOINT: discovery },
    }));
    await run(client, requests, path.join(temp, "control-config.json"));
  } finally {
    await client.close();
    for (const socket of sockets) socket.destroy();
    await new Promise((resolve) => listener.close(resolve));
    await rm(temp, { recursive: true, force: true });
  }
}

const filteredRead = {
  table: "player",
  columns: ["name"],
  filters: [{ column: "level", op: "gte", value: 10 }, { column: "name", op: "in", values: ["", null] }],
  sort: { column: "level", descending: true },
};

test("row tools ask for the compact layout and answer without padding", async () => {
  await withDesktop({ capabilities: ["table_query"] }, async (client, requests) => {
    const page = await client.callTool({ name: "read_table_page", arguments: filteredRead });
    assert.equal(page.content[0].text, '{"columns":["id"],"rows":[["1"]]}');
    assert.deepEqual(requests.at(-1).args, { ...filteredRead, offset: 0, limit: 200, layout: "compact" });
    for (const [name, args] of [["list_tables", {}], ["search_values", { keyword: "a" }], ["run_read_query", { sql: "SELECT 1" }]]) {
      await client.callTool({ name, arguments: args });
      assert.equal(requests.at(-1).func, name);
      assert.equal(requests.at(-1).args.layout, "compact");
    }
    const sent = requests.length;
    const unknown = { ...filteredRead, filters: [{ column: "level", op: "like", value: "1" }] };
    assert.equal((await client.callTool({ name: "read_table_page", arguments: unknown })).isError, true);
    assert.equal(requests.length, sent);
  });
});

test("an older desktop is never asked for a filter it would ignore", async () => {
  await withDesktop({}, async (client, requests) => {
    const refused = await client.callTool({ name: "read_table_page", arguments: filteredRead });
    assert.equal(refused.isError, true);
    assert.match(refused.content[0].text, /请更新黑猫/);
    assert.equal(requests.length, 0);
    const plain = await client.callTool({ name: "read_table_page", arguments: { table: "player" } });
    assert.notEqual(plain.isError, true);
  });
});

const write = { connectionId: "c", database: "db", sql: "DELETE FROM items WHERE level < 5" };

test("writes state the rows they expect, and an older desktop is not trusted with it", async () => {
  await withDesktop({ capabilities: ["write_check"] }, async (client, requests) => {
    const call = (name, args) => client.callTool({ name, arguments: args });
    assert.notEqual((await call("preview_write_query", write)).isError, true);
    assert.equal(requests.at(-1).func, "preview_write_query");
    const sent = requests.length;
    for (const expectedRows of [undefined, -1, 1.5, "3"]) {
      assert.equal((await call("run_write_query", { ...write, expectedRows, confirmed: true })).isError, true);
    }
    assert.equal(requests.length, sent);
    for (const expectedRows of [0, 12, null]) {
      await call("run_write_query", { ...write, expectedRows, confirmed: true });
      assert.deepEqual(requests.at(-1).args, { ...write, expectedRows, confirmed: true });
    }
  });
  await withDesktop({}, async (client, requests) => {
    for (const [name, args] of [["preview_write_query", write], ["run_write_query", { ...write, expectedRows: 12, confirmed: true }]]) {
      const refused = await client.callTool({ name, arguments: args });
      assert.equal(refused.isError, true);
      assert.match(refused.content[0].text, /请更新黑猫/);
    }
    assert.equal(requests.length, 0);
  });
});

test("merged tools reach the desktop under its own operation names", async () => {
  await withDesktop({}, async (client, requests) => {
    const sent = async (name, args) => {
      const before = requests.length;
      assert.notEqual((await client.callTool({ name, arguments: args })).isError, true);
      return requests.slice(before).map((request) => request.func || request.action);
    };
    assert.deepEqual(await sent("focus_cell", { table: "t", column: "name" }), ["focus_column"]);
    assert.deepEqual(await sent("focus_cell", { table: "t", rowIdentity: { id: "1" } }), ["focus_row"]);
    assert.deepEqual(await sent("focus_cell", { table: "t", column: "name", rowKey: "id=1" }), ["focus_cell"]);
    assert.equal((await client.callTool({ name: "focus_cell", arguments: { table: "t" } })).isError, true);
    assert.deepEqual(await sent("get_database_profile", {}), ["get_database_profile"]);
    assert.deepEqual(await sent("get_database_profile", { table: "t" }), ["get_database_profile"]);
    assert.equal(requests.at(-1).args.table, "t");
    assert.deepEqual(await sent("get_database_profile", { keyword: "抽卡" }), ["search_database_profile"]);
    assert.deepEqual(await sent("get_database_profile", { refresh: true }), ["refresh_database_profile"]);
    assert.deepEqual(await sent("get_database_profile", { refresh: true, keyword: "抽卡" }), ["refresh_database_profile", "search_database_profile"]);
    const capabilities = await client.callTool({ name: "get_mcp_capabilities", arguments: { tools: ["no_such_tool"] } });
    assert.equal(capabilities.isError, true);
    assert.match(client.getInstructions(), /expectedRows/);
  });
});

test("undoing goes by the id of a write, on a desktop that can undo", async () => {
  const scope = { connectionId: "c", database: "db" };
  await withDesktop({ capabilities: ["write_undo"] }, async (client, requests) => {
    for (const args of [scope, { ...scope, undoId: "undo-1" }]) {
      assert.notEqual((await client.callTool({ name: "list_ai_writes", arguments: args })).isError, true);
      assert.deepEqual(requests.at(-1).args, args);
    }
    const sent = requests.length;
    assert.equal((await client.callTool({ name: "undo_ai_write", arguments: { ...scope, confirmed: true } })).isError, true);
    assert.equal(requests.length, sent);
  });
  await withDesktop({}, async (client, requests) => {
    for (const [name, args] of [["list_ai_writes", scope], ["undo_ai_write", { ...scope, undoId: "undo-1", confirmed: true }]]) {
      assert.match((await client.callTool({ name, arguments: args })).content[0].text, /请更新黑猫/);
    }
    assert.equal(requests.length, 0);
  });
});

test("table transfer lists and runs configured templates on capable desktops", async () => {
  await withDesktop({ capabilities: ["table_transfer"] }, async (client, requests) => {
    assert.notEqual((await client.callTool({ name: "list_table_transfer_templates", arguments: {} })).isError, true);
    assert.deepEqual(requests.at(-1), { op: "table_transfer", id: requests.at(-1).id, action: "list" });

    const before = requests.length;
    for (const bad of [
      { template: "决胜2" },
      { template: "决胜2", confirmed: false },
      { template: "", confirmed: true },
      { template: "决胜2", conflictStrategy: "bogus", confirmed: true },
    ]) {
      assert.equal((await client.callTool({ name: "run_table_transfer", arguments: bad })).isError, true);
    }
    assert.equal(requests.length, before);

    const run = await client.callTool({
      name: "run_table_transfer",
      arguments: { template: "决胜2", skipSvnUpdate: true, conflictStrategy: "mine", confirmed: true },
    });
    assert.notEqual(run.isError, true);
    assert.deepEqual(requests.at(-1), {
      op: "table_transfer",
      id: requests.at(-1).id,
      action: "run",
      args: { template: "决胜2", skipSvnUpdate: true, conflictStrategy: "mine", confirmed: true },
    });
    assert.match(client.getInstructions(), /list_table_transfer_templates/);
  });
  await withDesktop({}, async (client, requests) => {
    for (const [name, args] of [
      ["list_table_transfer_templates", {}],
      ["run_table_transfer", { template: "决胜1", confirmed: true }],
    ]) {
      const refused = await client.callTool({ name, arguments: args });
      assert.equal(refused.isError, true);
      assert.match(refused.content[0].text, /请更新黑猫/);
    }
    assert.equal(requests.length, 0);
  });
});

test("tools of a switched-off permission are left out, and follow the switch", async () => {
  await withDesktop({}, async (client, requests, configFile) => {
    const listed = async () => new Set((await client.listTools()).tools.map(({ name }) => name));
    const all = await listed();
    for (const name of toolsOf(Object.keys(TOOL_GROUPS))) assert.ok(all.has(name), `${name} is not a tool`);
    const waiters = [];
    client.setNotificationHandler(ToolListChangedNotificationSchema, () => waiters.shift()?.());
    const switchTo = async (permissions) => {
      const noticed = new Promise((resolve) => waiters.push(resolve));
      // The way the desktop saves: a new file takes the place of the old one.
      await writeFile(`${configFile}.tmp`, JSON.stringify({ enabled: true, permissions }));
      await rename(`${configFile}.tmp`, configFile);
      await noticed;
      return listed();
    };
    // Groups the file does not name keep the desktop's defaults.
    const fewer = await switchTo({ writeData: false });
    const expected = toolsOf(["writeData", "readProject", "scanRelations", "editRelations"]);
    assert.deepEqual([...all].filter((name) => !fewer.has(name)).sort(), [...expected].sort());
    assert.ok(fewer.has("read_table_page") && fewer.has("refresh_table"));

    const refused = await client.callTool({ name: "run_write_query", arguments: { ...write, expectedRows: 1, confirmed: true } })
      .then((result) => result.isError, () => true);
    assert.equal(refused, true);
    assert.equal(requests.length, 0);
    const capabilities = JSON.parse((await client.callTool({ name: "get_mcp_capabilities", arguments: {} })).content[0].text);
    assert.ok(!capabilities.tools.some(({ name }) => expected.has(name)));
    assert.deepEqual(capabilities.hidden.map(({ permission }) => permission), ["修改数据", "读取绑定项目代码", "后台关联扫描", "修改本地关联规则"]);
    assert.deepEqual(await switchTo(everyPermission.permissions), all);
  });
});

const SIGNED = { statements: ["SQL"], warnings: [], signature: "all", schemaSignature: "schema", sourceSignature: "source", previewSignature: "preview" };

for (const transport of ["stdio", "http"]) {
test(`${transport} mutation calls preserve explicit targets and reject missing confirmation before dispatch`, async () => {
  const requests = [];
  const sockets = new Set();
  const listener = net.createServer((socket) => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
    socket.setEncoding("utf8");
    let buffer = "";
    socket.on("data", (chunk) => {
      buffer += chunk;
      while (buffer.includes("\n")) {
        const newline = buffer.indexOf("\n");
        const request = JSON.parse(buffer.slice(0, newline));
        buffer = buffer.slice(newline + 1);
        if (request.op === "hello") {
          socket.write(`${JSON.stringify({ ok: true, protocolVersion: 1, capabilities: ["write_check", "write_undo"] })}\n`);
        } else {
          requests.push(request);
          const data = /^preview_/.test(request.func) ? SIGNED : { accepted: true };
          socket.write(`${JSON.stringify({ id: request.id, ok: true, data })}\n`);
        }
      }
    });
  });
  await new Promise((resolve) => listener.listen(0, "127.0.0.1", resolve));
  const temp = await mkdtemp(path.join(os.tmpdir(), "blackcat-mcp-write-test-"));
  const discovery = path.join(temp, "endpoint.json");
  await writeFile(discovery, JSON.stringify({
    port: listener.address().port, token: "test", pid: process.pid, protocolVersion: 1,
  }));
  await writeFile(path.join(temp, "control-config.json"), JSON.stringify(everyPermission));
  const client = new Client({ name: "write-routing-test", version: "1.0.0" });
  let child;
  try {
    if (transport === "http") {
      const config = path.join(temp, "http.json");
      const reservation = net.createServer();
      await new Promise((resolve) => reservation.listen(0, "127.0.0.1", resolve));
      const port = reservation.address().port;
      await new Promise((resolve) => reservation.close(resolve));
      const token = "b".repeat(64);
      await writeFile(config, JSON.stringify({ port, token }));
      child = spawn(process.execPath, [serverPath, "--http-config", config], {
        env: { ...process.env, DBSCOUT_CONTROL_ENDPOINT: discovery }, stdio: ["pipe", "pipe", "inherit"],
      });
      const lines = createInterface({ input: child.stdout });
      await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("HTTP startup timed out")), 10000);
        lines.once("line", (line) => { clearTimeout(timer); line === "ready" ? resolve() : reject(new Error(line)); });
        child.once("error", (error) => { clearTimeout(timer); reject(error); });
      });
      await client.connect(new StreamableHTTPClientTransport(new URL(`http://127.0.0.1:${port}/mcp`), {
        requestInit: { headers: { authorization: `Bearer ${token}` } },
      }));
      const { tools } = await client.listTools();
      assertCuratedTools(tools);
      const configFile = path.join(temp, "control-config.json");
      await writeFile(configFile, JSON.stringify({ permissions: { ...everyPermission.permissions, manageTables: false } }));
      const fewer = new Set((await client.listTools()).tools.map(({ name }) => name));
      assert.deepEqual(tools.map(({ name }) => name).filter((name) => !fewer.has(name)), TOOL_GROUPS.manageTables.tools);
      await writeFile(configFile, JSON.stringify(everyPermission));
    } else {
    await client.connect(new StdioClientTransport({
      ...serverOptions,
      env: { ...process.env, DBSCOUT_CONTROL_ENDPOINT: discovery },
    }));
    }
    const context = { connectionId: "mysql-explicit", database: "explicit_db" };
    const capabilities = await client.callTool({ name: "get_mcp_capabilities", arguments: { tools: ["scroll_table"] } });
    assert.notEqual(capabilities.isError, true);
    const capabilityCatalog = JSON.parse(capabilities.content[0].text);
    assert.ok(capabilityCatalog.tools.some((tool) => tool.name === "scroll_table" && tool.inputSchema.properties.direction));
    assert.equal(requests.at(-1).op, "get_context");
    await client.callTool({ name: "list_connections", arguments: {} });
    assert.equal(requests.at(-1).op, "get_connections");
    await client.callTool({ name: "scroll_table", arguments: { ...context, table: "items", direction: "down" } });
    assert.equal(requests.at(-1).action, "scroll_table");
    assert.equal(requests.at(-1).args.screens, 1);
    const calls = [
      ["run_write_query", { ...context, sql: "UPDATE items SET label='new' WHERE id=1", expectedRows: 1 }],
      ["undo_ai_write", { ...context, undoId: "undo-1" }],
      ["rename_table", { ...context, table: "items", newName: "items_old" }],
      ["drop_tables", { ...context, tables: ["items"] }],
      ["copy_tables", {
        sourceConnectionId: "source", sourceDatabase: "source_db", tables: ["items"],
        targetConnectionId: "target", targetDatabase: "target_db", mode: "overwrite",
      }],
    ];
    for (const [name, args] of calls) {
      const before = requests.length;
      for (const confirmed of [undefined, false, "true"]) {
        const rejected = await client.callTool({ name, arguments: { ...args, confirmed } });
        assert.equal(rejected.isError, true);
      }
      assert.equal(requests.length, before);
      const result = await client.callTool({ name, arguments: { ...args, confirmed: true } });
      assert.notEqual(result.isError, true);
      assert.equal(requests.length, before + 1);
      assert.equal(requests.at(-1).op, "db_tool");
      assert.equal(requests.at(-1).func, name);
      assert.deepEqual(requests.at(-1).args, { ...args, confirmed: true });
    }
    const createArgs = {
      ...context, table: "new_items",
      draft: { tableComment: "empty table", columns: [{ originalName: "", name: "id", type: "int", nullable: false, primaryKey: true, defaultMode: "none", comment: "" }] },
    };
    const designArgs = {
      ...context, table: "items",
      draft: { tableComment: "", columns: [{ originalName: "id", name: "id", type: "int", nullable: false, primaryKey: true, defaultMode: "none", comment: "", unsigned: true }] },
    };
    const call = (name, args) => client.callTool({ name, arguments: args });
    let before = requests.length;
    for (const args of [
      { ...createArgs, connectionId: undefined },
      { ...createArgs, table: "bad;DROP" },
      { ...createArgs, draft: { ...createArgs.draft, columns: [{ ...createArgs.draft.columns[0], originalName: "id" }] } },
      { ...createArgs, draft: { ...createArgs.draft, columns: [{ ...createArgs.draft.columns[0], autoIncrement: true }] } },
    ]) {
      assert.equal((await call("preview_create_table", args)).isError, true);
    }
    assert.equal(requests.length, before);
    const signedDesign = structuredClone(designArgs);
    signedDesign.draft.columns[0].unsigned = false;
    for (const [preview, apply, args, signatures] of [
      ["preview_create_table", "create_table", createArgs, ["previewSignature"]],
      ["preview_table_design_change", "apply_table_design_change", designArgs, ["schemaSignature", "sourceSignature", "previewSignature"]],
      ["preview_table_design_change", "apply_table_design_change", signedDesign, ["schemaSignature", "sourceSignature", "previewSignature"]],
    ]) {
      const previewed = await call(preview, args);
      assert.notEqual(previewed.isError, true);
      assert.deepEqual(requests.at(-1).args, args);
      const { previewId, ...shown } = JSON.parse(previewed.content[0].text);
      assert.deepEqual(shown, { statements: ["SQL"], warnings: [] });
      const target = { ...context, table: args.table, previewId };
      before = requests.length;
      for (const wrong of [
        target,
        { ...target, confirmed: false },
        { ...target, confirmed: "true" },
        { ...target, confirmed: true, previewId: undefined },
        { ...target, confirmed: true, previewId: "made-up" },
        { ...target, confirmed: true, database: "other_db" },
        { ...target, confirmed: true, table: "other_table" },
      ]) {
        assert.equal((await call(apply, wrong)).isError, true);
      }
      assert.equal(requests.length, before);
      assert.notEqual((await call(apply, { ...target, confirmed: true })).isError, true);
      // The desktop gets the whole previewed draft and its signatures, as before.
      assert.equal(requests.at(-1).func, apply);
      assert.deepEqual(requests.at(-1).args, {
        ...args, ...Object.fromEntries(signatures.map((field) => [field, SIGNED[field]])), confirmed: true,
      });
      before = requests.length;
      assert.equal((await call(apply, { ...target, confirmed: true })).isError, true);
      assert.equal(requests.length, before);
    }
  } finally {
    await client.close();
    if (child) {
      const exited = new Promise((resolve) => child.once("exit", resolve));
      child.stdin.end();
      await exited;
    }
    for (const socket of sockets) socket.destroy();
    await new Promise((resolve) => listener.close(resolve));
    await rm(temp, { recursive: true, force: true });
  }
});
}
