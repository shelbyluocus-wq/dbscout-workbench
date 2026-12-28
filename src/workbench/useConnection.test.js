import test from "node:test";
import assert from "node:assert/strict";
import { reactive, watch } from "vue";
import { createWorkspaceState, openDatabaseHomeTab, buildSchemaSearchResults } from "./workspaceState.js";
import { SOURCE_SELECTION, describeConnectionError, isAuthenticationError, useConnection } from "./composables/useConnection.js";

function installLocalStorage(initial = {}) {
  const store = { ...initial };
  globalThis.localStorage = {
    getItem(key) {
      return Object.hasOwn(store, key) ? store[key] : null;
    },
    setItem(key, value) {
      store[key] = String(value);
    },
  };
  return store;
}

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

function flushAsync() {
  return new Promise((resolve) => setImmediate(resolve));
}

async function flushUntil(predicate, maxTurns = 200) {
  for (let turn = 0; turn < maxTurns; turn += 1) {
    await flushAsync();
    if (predicate()) return;
  }
  assert.fail("condition was not met before async flush limit");
}

function tableNames(list) {
  return list.map((table) => table.table_name || table.tableName);
}

test("schema search covers all 280 tables while a cold foreground open bypasses background loading", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const pending = deferred();
  const batches = [];
  const tables = Array.from({ length: 280 }, (_, i) => ({ table_name: `table_${i}` }));
  const schema = (name) => ({ table_name: name, columns: [{ column_name: "OpenCond", column_comment: "conditionplatprop" }] });
  const conn = useConnection(workspace, async (command, payload = {}) => {
    if (command === "select_database") return { tables };
    if (command === "get_table_schemas") {
      batches.push(payload.tableNames);
      if (batches.length === 1) await pending.promise;
      return payload.tableNames.map(schema);
    }
    return {};
  });
  try {
    await conn.selectDatabase({ connectionId: "mysql-5", database: "newsg_4cfg" });
    assert.equal(conn.busy.value, false);
    await conn.ensureTableSchema("table_279");
    assert.equal(workspace.schema[279].columns[0].column_comment, "conditionplatprop");
    pending.resolve();
    await flushUntil(() => workspace.schema.every((table) => table.schemaLoaded));
    assert.equal(buildSchemaSearchResults(workspace.schema, "conditionplatprop", { includedKinds: ["columnComment"] }).length, 280);
    assert.ok(batches.every((batch) => batch.length <= 80));
  } finally {
    pending.resolve();
    conn.dispose();
  }
});

test("late background and ordinary schema responses cannot restore a comment saved by a forced refresh", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const pending = deferred();
  const schema = (comment) => ({ table_name: "shopprop", table_comment: comment, columns: [{ column_name: "OpenCond", column_comment: comment }] });
  const conn = useConnection(workspace, async (command, payload = {}) => {
    if (command === "select_database") return { tables: [{ table_name: "shopprop" }] };
    if (command === "get_table_schemas") return payload.force ? [schema("conditionopencondprop")] : pending.promise;
    return {};
  });
  try {
    await conn.selectDatabase({ connectionId: "mysql-5", database: "newsg_4cfg" });
    const ordinary = conn.ensureTableSchema("shopprop");
    await flushAsync();
    await conn.ensureTableSchema("shopprop", { force: true });
    pending.resolve([schema("conditionplatprop")]);
    const late = await ordinary;
    await flushAsync();
    assert.equal(workspace.schema[0].columns[0].column_comment, "conditionopencondprop");
    assert.equal(workspace.schema[0].table_comment, "conditionopencondprop");
    assert.equal(workspace.tables[0].table_comment, "conditionopencondprop");
    assert.equal(late.columns[0].column_comment, "conditionopencondprop");
  } finally {
    pending.resolve([]);
    conn.dispose();
  }
});

test("live table comments survive cached schema loads and forced refresh updates both lists", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  let comment = "Original";
  let background = deferred();
  const conn = useConnection(workspace, async (command, payload = {}) => {
    if (command === "select_database") return { tables: [{ table_name: "items", table_comment: comment }] };
    if (command === "list_tables") return [{ table_name: "items", table_comment: comment }];
    if (command === "get_table_schemas") return payload.force
      ? [{ table_name: "items", table_comment: comment, columns: [{ column_name: "id" }] }]
      : background.promise;
    return {};
  });
  try {
    await conn.selectDatabase({ connectionId: "mysql-1", database: "game" });
    background.resolve([{ table_name: "items", table_comment: "Cached", columns: [{ column_name: "id" }] }]);
    await flushUntil(() => workspace.schema[0]?.schemaLoaded);
    assert.equal(workspace.schema[0].table_comment, "Original");
    for (const updated of ["External", ""]) {
      comment = updated;
      background = deferred();
      await conn.loadTables();
      assert.equal(workspace.schema[0].table_comment, updated);
      background.resolve([{ table_name: "items", table_comment: "Cached", columns: [{ column_name: "id" }] }]);
      await flushUntil(() => workspace.schema[0]?.schemaLoaded);
      await conn.ensureTableSchema("items");
      assert.equal(workspace.schema[0].table_comment, updated);
      assert.equal(workspace.schema[0].tableComment, updated);
    }
    for (const updated of ["Forced external", ""]) {
      comment = updated;
      await conn.ensureTableSchema("items", { force: true });
      assert.equal(workspace.schema[0].table_comment, updated);
      assert.equal(workspace.tables[0].table_comment, updated);
      assert.equal(workspace.tables[0].tableComment, updated);
    }
  } finally {
    background.resolve([]);
    conn.dispose();
  }
});

test("switching databases stops the remaining background schema batches", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const oldBatch = deferred();
  const calls = [];
  const conn = useConnection(workspace, async (command, payload = {}) => {
    if (command === "select_database") return {
      tables: Array.from({ length: payload.database === "old" ? 280 : 1 }, (_, i) => ({ table_name: `table_${i}` })),
    };
    if (command === "get_table_schemas") {
      calls.push(payload);
      if (payload.database === "old") return oldBatch.promise;
      return payload.tableNames.map((table_name) => ({ table_name, columns: [{ column_name: "fresh" }] }));
    }
    return {};
  });
  try {
    await conn.selectDatabase({ connectionId: "mysql-5", database: "old" });
    await flushAsync();
    await conn.selectDatabase({ connectionId: "mysql-5", database: "new" });
    oldBatch.resolve(calls[0].tableNames.map((table_name) => ({ table_name, columns: [{ column_name: "old" }] })));
    await flushUntil(() => workspace.schema[0]?.schemaLoaded);
    assert.equal(calls.filter((call) => call.database === "old").length, 1);
    assert.equal(workspace.schema.length, 1);
    assert.equal(workspace.schema[0].columns[0].column_name, "fresh");
  } finally {
    oldBatch.resolve([]);
    conn.dispose();
  }
});

test("restores saved MySQL connections after restart", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      {
        host: "127.0.0.1",
        port: "3307",
        username: "root",
        password: "secret",
      },
    ]),
  });
  const calls = [];
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_connections") {
      const restored = calls.some((call) => call.command === "restore_connection");
      return restored
        ? [
            { id: "demo", label: "Demo", host: "demo", port: 3306, username: "root", database: "game_db", connected: true },
            { id: "mysql-1", label: "MySQL 1", host: "configured", port: 3306, username: "mysql", database: null, connected: true },
          ]
        : [{ id: "demo", label: "Demo", host: "demo", port: 3306, username: "root", database: "game_db", connected: true }];
    }
    if (command === "restore_connection") return ["analytics"];
    if (command === "list_databases") return payload.connectionId === "mysql-1" ? ["analytics"] : ["game_db"];
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return {};
  };
  const conn = useConnection(workspace, invoke);

  await conn.loadConnections();

  assert.ok(calls.some((call) => call.command === "restore_connection" && call.payload.url === "mysql://root:secret@127.0.0.1:3307"));
  assert.ok(conn.connections.value.some((connection) => connection.host === "127.0.0.1" && connection.connected));
  assert.equal(conn.selectedConnectionId.value, "mysql-1");
  assert.equal(conn.selectedDatabase.value, "analytics");
  assert.ok(calls.some((call) => call.command === "select_database" && call.payload.connectionId === "mysql-1" && call.payload.database === "analytics"));
});

test("restores saved ClickHouse connections with their database kind", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      {
        kind: "clickhouse",
        host: "127.0.0.1",
        port: "8123",
        username: "default",
        password: "secret",
        url: "http://default:secret@127.0.0.1:8123",
      },
    ]),
  });
  const calls = [];
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_connections") {
      const restored = calls.some((call) => call.command === "restore_connection");
      return restored
        ? [
            { id: "clickhouse-1", kind: "clickhouse", label: "ClickHouse 1", host: "configured", port: 8123, username: "clickhouse", database: null, connected: true, readOnly: true },
          ]
        : [];
    }
    if (command === "restore_connection") return ["analytics"];
    if (command === "list_databases") return ["analytics"];
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return {};
  };
  const conn = useConnection(workspace, invoke);

  await conn.loadConnections();

  assert.ok(calls.some((call) => call.command === "restore_connection" && call.payload.kind === "clickhouse" && call.payload.url === "http://default:secret@127.0.0.1:8123"));
  assert.ok(conn.connections.value.some((connection) => connection.kind === "clickhouse" && connection.host === "127.0.0.1" && connection.readOnly));
  assert.equal(conn.selectedConnectionId.value, "clickhouse-1");
  assert.equal(conn.selectedDatabase.value, "analytics");
});

test("restores saved MongoDB connections without treating them as MySQL", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      {
        kind: "mongodb",
        host: "127.0.0.1",
        port: "27017",
        username: "",
        password: "",
        url: "mongodb://127.0.0.1:27017",
      },
    ]),
  });
  const calls = [];
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_connections") {
      const restored = calls.some((call) => call.command === "restore_connection");
      return restored
        ? [
            { id: "mongodb-1", kind: "mongodb", label: "MongoDB 1", host: "configured", port: 27017, username: "", database: null, connected: true, readOnly: false },
          ]
        : [];
    }
    if (command === "restore_connection") return ["game_db"];
    if (command === "list_databases") return ["game_db"];
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return {};
  };
  const conn = useConnection(workspace, invoke);

  await conn.loadConnections();

  assert.ok(calls.some((call) => call.command === "restore_connection" && call.payload.kind === "mongodb" && call.payload.url === "mongodb://127.0.0.1:27017"));
  assert.ok(conn.connections.value.some((connection) => connection.kind === "mongodb" && connection.host === "127.0.0.1" && !connection.readOnly));
  assert.equal(conn.connectionCapability("mongodb-1", "gridEdit"), true);
  assert.equal(conn.connectionCapability("mongodb-1", "sqlConsole"), false);
  assert.equal(conn.selectedConnectionId.value, "mongodb-1");
  assert.equal(conn.selectedDatabase.value, "game_db");
});

test("loadConnections keeps an empty connection state when the backend has no connections", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const calls = [];
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_connections") return [];
    assert.fail(`unexpected command: ${command}`);
  };
  const conn = useConnection(workspace, invoke);

  await conn.loadConnections();

  assert.deepEqual(conn.connections.value, []);
  assert.equal(conn.selectedConnectionId.value, "");
  assert.equal(conn.selectedDatabase.value, "");
  assert.deepEqual(conn.databases.value, []);
  assert.match(conn.statusText.value, /新建数据库连接/);
  assert.deepEqual(calls, [{ command: "list_connections", payload: {} }]);
});

test("does not expose the default database list while restoring the startup connection", async () => {
  installLocalStorage({
    dbscout_workspace: JSON.stringify({ connectionId: "mysql-1", database: "analytics", tabs: [], activeTabId: "" }),
  });
  const workspace = createWorkspaceState();
  const observedDatabaseLists = [];
  const invoke = async (command, payload = {}) => {
    if (command === "list_connections") {
      return [
        { id: "demo", label: "Demo", host: "demo", port: 3306, username: "root", database: "game_db", connected: true },
        { id: "mysql-1", label: "MySQL 1", host: "configured", port: 3306, username: "mysql", database: null, connected: true },
      ];
    }
    if (command === "list_databases") return payload.connectionId === "mysql-1" ? ["analytics"] : ["game_db"];
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return {};
  };
  const conn = useConnection(workspace, invoke);
  const stopWatching = watch(
    () => conn.databases.value.map(String).join(""),
    () => observedDatabaseLists.push([...conn.databases.value]),
    { flush: "sync" },
  );

  await conn.loadConnections();
  stopWatching();

  assert.deepEqual(observedDatabaseLists, [["analytics"]]);
});

test("restores multiple saved MySQL connections", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      { host: "127.0.0.1", port: "3307", username: "root", password: "a" },
      { host: "127.0.0.1", port: "3308", username: "report", password: "b" },
    ]),
  });
  const calls = [];
  const workspace = createWorkspaceState();
  const restoredUrls = [];
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_connections") {
      return [
        { id: "demo", label: "Demo", host: "demo", port: 3306, username: "root", database: "game_db", connected: true },
        ...restoredUrls.map((url, index) => ({ id: `mysql-${index + 1}`, label: `MySQL ${index + 1}`, host: "configured", port: 3306, username: "mysql", database: null, connected: true, url })),
      ];
    }
    if (command === "restore_connection") {
      restoredUrls.push(payload.url);
      return ["game_db"];
    }
    if (command === "list_databases") return ["game_db"];
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return {};
  };
  const conn = useConnection(workspace, invoke);

  await conn.loadConnections();

  assert.equal(calls.filter((call) => call.command === "restore_connection").length, 2);
  assert.equal(conn.connections.value.filter((connection) => connection.host === "127.0.0.1").length, 2);
});

test("selecting a saved disconnected connection asks for password when restore fails", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([{ host: "127.0.0.1", port: "3309", username: "root" }]),
  });
  const workspace = createWorkspaceState();
  const invoke = async (command) => {
    if (command === "restore_connection") throw new Error("missing password");
    return [];
  };
  const conn = useConnection(workspace, invoke);
  conn.connections.value = [{ id: "saved-127.0.0.1:3309:root", label: "root@127.0.0.1:3309", host: "127.0.0.1", port: "3309", username: "root", connected: false, saved: true }];

  await conn.selectConnection("saved-127.0.0.1:3309:root");

  assert.equal(conn.connDialog.open, true);
  assert.equal(conn.connDialog.host, "127.0.0.1");
  assert.match(conn.connDialog.error, /重新输入密码/);
});

test("startup reports a saved connection failure without querying a placeholder runtime id", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([{ host: "127.0.0.1", port: "3309", username: "root" }]),
  });
  const calls = [];
  const conn = useConnection(createWorkspaceState(), async (command) => {
    calls.push(command);
    if (command === "list_connections") return [];
    if (command === "restore_connection") throw new Error("connection refused");
    assert.fail(`unexpected command: ${command}`);
  });
  try {
    await conn.loadConnections();
    assert.equal(conn.connections.value[0].connected, false);
    assert.deepEqual(conn.databases.value, []);
    assert.equal(conn.statusText.value, "无法连接到服务器：请检查主机和端口是否正确");
    assert.equal(conn.statusError.value, true);
    assert.equal(calls.includes("list_databases"), false);
  } finally {
    conn.dispose();
  }
});

test("refreshing a disconnected saved connection restores it before listing databases", async () => {
  const saved = { kind: "mysql", host: "127.0.0.1", port: "3309", username: "root", password: "secret" };
  installLocalStorage({ dbscout_connections: JSON.stringify([saved]) });
  let restored = false;
  const conn = useConnection(createWorkspaceState(), async (command, payload = {}) => {
    if (command === "restore_connection") { restored = true; return ["analytics"]; }
    if (command === "list_connections") return [{ ...saved, id: "mysql-1", connected: true }];
    if (command === "list_databases") {
      assert.equal(restored, true);
      assert.equal(payload.connectionId, "mysql-1");
      return ["analytics"];
    }
    if (command === "select_database") return { tables: [] };
    return [];
  });
  const id = "saved-mysql:127.0.0.1:3309:root";
  conn.connections.value = [{ ...saved, id, connected: false, saved: true }];
  conn.selectedConnectionId.value = id;
  try {
    assert.deepEqual(await conn.refreshDatabases({ connectionId: id }), ["analytics"]);
    assert.equal(conn.selectedConnectionId.value, "mysql-1");
    assert.equal(conn.selectedDatabase.value, "analytics");
  } finally {
    conn.dispose();
  }
});

test("startup retries a transient missing LAN route and restores the saved database", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([{ host: "127.0.0.1", port: "3309", username: "root" }]),
  });
  let attempts = 0;
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "restore_connection") {
      if (++attempts < 3) throw new Error("No route to host (os error 65)");
      return ["analytics"];
    }
    if (command === "list_connections") return attempts < 3 ? [] : [{ id: "mysql-1", connected: true }];
    if (command === "list_databases") return ["analytics"];
    if (command === "select_database") return { tables: [] };
    return [];
  });
  try {
    await conn.loadConnections();
    assert.equal(attempts, 3);
    assert.equal(conn.selectedConnectionId.value, "mysql-1");
    assert.equal(conn.selectedDatabase.value, "analytics");
    assert.equal(conn.connDialog.open, false);
  } finally {
    conn.dispose();
  }
});

test("startup bounds LAN route retries and never retries authentication failures", async () => {
  for (const [message, expectedAttempts, status] of [
    ["No route to host (os error 65)", 3, "无法连接到服务器：请检查网络是否可达"],
    ["Access denied", 1, "认证失败：用户名或密码错误"],
  ]) {
    installLocalStorage({
      dbscout_connections: JSON.stringify([{ host: "127.0.0.1", port: "3309", username: "root" }]),
    });
    let attempts = 0;
    const conn = useConnection(createWorkspaceState(), async (command) => {
      if (command === "list_connections") return [];
      if (command === "restore_connection") {
        attempts += 1;
        throw new Error(message);
      }
      assert.fail(`unexpected command: ${command}`);
    });
    try {
      await conn.loadConnections();
      assert.equal(attempts, expectedAttempts);
      assert.equal(conn.connections.value[0].connected, false);
      assert.equal(conn.statusText.value, status);
    } finally {
      conn.dispose();
    }
  }
});

test("submitConnDialog deduplicates saved localStorage entries", async () => {
  const store = installLocalStorage({
    dbscout_connections: JSON.stringify([{ host: "127.0.0.1", port: "3307", username: "root", password: "old" }]),
  });
  const workspace = createWorkspaceState();
  const invoke = async (command) => {
    if (command === "add_connection") return ["game_db"];
    if (command === "list_connections") return [{ id: "mysql-1", label: "MySQL 1", connected: true }];
    return [];
  };
  const conn = useConnection(workspace, invoke);
  conn.connDialog.host = "127.0.0.1";
  conn.connDialog.port = "3307";
  conn.connDialog.username = "root";
  conn.connDialog.password = "new";

  await conn.submitConnDialog();

  const saved = JSON.parse(store.dbscout_connections);
  assert.equal(saved.length, 1);
  assert.equal(saved[0].password, "new");
});

test("successful saved-connection restore replaces its placeholder with the runtime connection", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([{ kind: "mysql", host: "127.0.0.1", port: "3309", username: "root", password: "secret" }]),
  });
  const workspace = createWorkspaceState();
  const calls = [];
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "restore_connection") return ["analytics"];
    if (command === "list_connections") return [{ id: "mysql-1", kind: "mysql", label: "MySQL 1", host: "configured", port: 3306, username: "mysql", connected: true }];
    if (command === "list_databases") return ["analytics"];
    if (command === "select_database") return { tables: [] };
    return [];
  };
  const conn = useConnection(workspace, invoke);
  conn.connections.value = [{ id: "saved-mysql:127.0.0.1:3309:root", kind: "mysql", label: "root@127.0.0.1:3309", host: "127.0.0.1", port: "3309", username: "root", connected: false, saved: true }];

  await conn.selectConnection("saved-mysql:127.0.0.1:3309:root");

  assert.deepEqual(conn.connections.value.map((connection) => connection.id), ["mysql-1"]);
  assert.equal(conn.connections.value[0].host, "127.0.0.1");
  assert.equal(conn.selectedConnectionId.value, "mysql-1");
});

test("saved placeholder binds to an already restored runtime connection without reconnecting", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([{ kind: "mysql", host: "127.0.0.1", port: "3309", username: "root", password: "secret" }]),
  });
  const workspace = createWorkspaceState();
  const calls = [];
  const invoke = async (command) => {
    calls.push(command);
    if (command === "list_databases") return ["analytics"];
    if (command === "select_database") return { tables: [] };
    return [];
  };
  const conn = useConnection(workspace, invoke);
  const placeholderId = "saved-mysql:127.0.0.1:3309:root";
  conn.connections.value = [
    { id: "mysql-1", kind: "mysql", label: "root@127.0.0.1:3309", host: "127.0.0.1", port: "3309", username: "root", connected: true },
    { id: placeholderId, kind: "mysql", label: "root@127.0.0.1:3309", host: "127.0.0.1", port: "3309", username: "root", connected: false, saved: true },
  ];

  await conn.selectConnection(placeholderId);

  assert.equal(calls.includes("restore_connection"), false);
  assert.deepEqual(conn.connections.value.map((connection) => connection.id), ["mysql-1"]);
  assert.equal(conn.selectedConnectionId.value, "mysql-1");
});

test("concurrent saved-connection selections share one restore request", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([{ kind: "mysql", host: "127.0.0.1", port: "3309", username: "root", password: "secret" }]),
  });
  const workspace = createWorkspaceState();
  const restoreGate = deferred();
  let restoreCount = 0;
  const invoke = async (command) => {
    if (command === "restore_connection") {
      restoreCount += 1;
      return restoreGate.promise;
    }
    if (command === "list_connections") return [{ id: "mysql-1", kind: "mysql", label: "MySQL 1", host: "configured", port: 3306, username: "mysql", connected: true }];
    if (command === "list_databases") return ["analytics"];
    if (command === "select_database") return { tables: [] };
    return [];
  };
  const conn = useConnection(workspace, invoke);
  const placeholder = { id: "saved-mysql:127.0.0.1:3309:root", kind: "mysql", label: "root@127.0.0.1:3309", host: "127.0.0.1", port: "3309", username: "root", connected: false, saved: true };
  conn.connections.value = [placeholder];

  const first = conn.selectConnection(placeholder.id);
  const second = conn.selectConnection(placeholder.id);
  await flushUntil(() => restoreCount === 1);
  restoreGate.resolve(["analytics"]);
  await Promise.all([first, second]);

  assert.equal(restoreCount, 1);
  assert.deepEqual(conn.connections.value.map((connection) => connection.id), ["mysql-1"]);
});

test("testConnDialog calls backend without saving connection", async () => {
  const store = installLocalStorage();
  const workspace = createWorkspaceState();
  const calls = [];
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "test_connection") return null;
    return [];
  };
  const conn = useConnection(workspace, invoke);
  conn.connDialog.host = "127.0.0.1";
  conn.connDialog.port = "3306";
  conn.connDialog.username = "root";
  conn.connDialog.password = "secret";

  await conn.testConnDialog();

  assert.equal(calls.length, 1);
  assert.deepEqual(calls[0], {
    command: "test_connection",
    payload: { kind: "mysql", url: "mysql://root:secret@127.0.0.1:3306" },
  });
  assert.equal(conn.connDialog.testPassed, true);
  assert.equal(conn.connDialog.error, "");
  assert.equal(JSON.parse(store.dbscout_connections || "[]").length, 0);
});

test("testConnDialog rejects empty password without calling backend", async () => {
  const workspace = createWorkspaceState();
  const calls = [];
  const invoke = async (command) => {
    calls.push(command);
    return null;
  };
  const conn = useConnection(workspace, invoke);
  conn.connDialog.host = "127.0.0.1";
  conn.connDialog.port = "3306";
  conn.connDialog.username = "root";
  conn.connDialog.password = "";

  await conn.testConnDialog();

  assert.equal(calls.length, 0);
  assert.equal(conn.connDialog.error, "请输入密码后再测试连接");
  assert.equal(conn.connTestBusy.value, false);
});

test("testConnDialog resets success state when connection fields change", async () => {
  const workspace = createWorkspaceState();
  const invoke = async (command) => {
    if (command === "test_connection") return null;
    return [];
  };
  const conn = useConnection(workspace, invoke);
  conn.connDialog.host = "127.0.0.1";
  conn.connDialog.port = "3306";
  conn.connDialog.username = "root";
  conn.connDialog.password = "secret";

  await conn.testConnDialog();
  assert.equal(conn.connDialog.testPassed, true);

  conn.onConnDialogFieldChange();
  assert.equal(conn.connDialog.testPassed, false);
});

test("testConnDialog surfaces friendly Chinese errors", async () => {
  const workspace = createWorkspaceState();
  const invoke = async (command) => {
    if (command === "test_connection") throw new Error("Access denied for user 'root'@'localhost'");
    return [];
  };
  const conn = useConnection(workspace, invoke);
  conn.connDialog.host = "127.0.0.1";
  conn.connDialog.port = "3306";
  conn.connDialog.username = "root";
  conn.connDialog.password = "wrong";

  await conn.testConnDialog();

  assert.equal(conn.connDialog.testPassed, false);
  assert.equal(conn.connDialog.error, "认证失败：用户名或密码错误");
});

test("submitConnDialog can add and persist a ClickHouse read-only connection", async () => {
  const store = installLocalStorage();
  const workspace = createWorkspaceState();
  const calls = [];
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "add_connection") return ["analytics"];
    if (command === "list_connections") {
      return [{ id: "clickhouse-1", kind: "clickhouse", label: "ClickHouse 1", connected: true, readOnly: true }];
    }
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return [];
  };
  const conn = useConnection(workspace, invoke);
  conn.connDialog.kind = "clickhouse";
  conn.connDialog.host = "ch.local";
  conn.connDialog.port = "8123";
  conn.connDialog.username = "default";
  conn.connDialog.password = "secret";

  await conn.submitConnDialog();

  assert.deepEqual(calls.find((call) => call.command === "add_connection"), {
    command: "add_connection",
    payload: { kind: "clickhouse", url: "http://default:secret@ch.local:8123" },
  });
  const saved = JSON.parse(store.dbscout_connections);
  assert.equal(saved[0].kind, "clickhouse");
  assert.equal(saved[0].url, "http://default:secret@ch.local:8123");
  assert.equal(conn.connections.value[0].readOnly, true);
});

test("submitConnDialog can add a MongoDB connection without username or password", async () => {
  const store = installLocalStorage();
  const workspace = createWorkspaceState();
  const calls = [];
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "add_connection") return ["game_db"];
    if (command === "list_connections") {
      return [{ id: "mongodb-1", kind: "mongodb", label: "MongoDB 1", connected: true, readOnly: false }];
    }
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return [];
  };
  const conn = useConnection(workspace, invoke);
  conn.connDialog.kind = "mongodb";
  conn.connDialog.host = "127.0.0.1";
  conn.connDialog.port = "27017";
  conn.connDialog.username = "";
  conn.connDialog.password = "";

  await conn.submitConnDialog();

  assert.deepEqual(calls.find((call) => call.command === "add_connection"), {
    command: "add_connection",
    payload: { kind: "mongodb", url: "mongodb://127.0.0.1:27017" },
  });
  const saved = JSON.parse(store.dbscout_connections);
  assert.equal(saved[0].kind, "mongodb");
  assert.equal(saved[0].url, "mongodb://127.0.0.1:27017");
  assert.equal(conn.connections.value[0].kind, "mongodb");
  assert.equal(conn.connections.value[0].readOnly, false);
  assert.match(conn.statusText.value, /已连接 MongoDB/);
});

test("applyConnConfigImport fills the dialog and submit prefers imported database", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const calls = [];
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "add_connection") return ["analytics", "edota_3cfg"];
    if (command === "list_connections") return [{ id: "mysql-1", label: "MySQL 1", connected: true }];
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return [];
  };
  const conn = useConnection(workspace, invoke);

  conn.applyConnConfigImport({
    kind: "mysql",
    host: "192.168.1.223",
    port: "8306",
    username: "root",
    password: "secret",
    database: "edota_3cfg",
  });

  assert.equal(conn.connDialog.open, true);
  assert.equal(conn.connDialog.host, "192.168.1.223");
  assert.equal(conn.connDialog.port, "8306");
  assert.equal(conn.connDialog.username, "root");
  assert.equal(conn.connDialog.password, "secret");
  assert.equal(conn.connDialog.importedDatabase, "edota_3cfg");
  assert.equal(conn.connDialog.error, "");

  await conn.submitConnDialog();

  assert.deepEqual(calls.find((call) => call.command === "select_database"), {
    command: "select_database",
    payload: { connectionId: "mysql-1", database: "edota_3cfg" },
  });
});

test("applyConnConfigImport defaults kind-specific blank fields", () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const conn = useConnection(workspace, async () => []);

  conn.applyConnConfigImport({
    kind: "clickhouse",
    host: "analytics.local",
  });

  assert.equal(conn.connDialog.kind, "clickhouse");
  assert.equal(conn.connDialog.host, "analytics.local");
  assert.equal(conn.connDialog.port, "8123");
  assert.equal(conn.connDialog.username, "default");
});

test("reorders MySQL connections and persists the preferred order", () => {
  const store = installLocalStorage();
  const workspace = createWorkspaceState();
  const conn = useConnection(workspace, async () => []);
  conn.connections.value = [
    { id: "demo", label: "Demo" },
    { id: "mysql-1", label: "First" },
    { id: "mysql-2", label: "Second" },
  ];

  conn.reorderConnections("mysql-2", "demo");

  assert.deepEqual(conn.connections.value.map((connection) => connection.id), ["mysql-2", "demo", "mysql-1"]);
  assert.deepEqual(JSON.parse(store.dbscout_connection_order), ["mysql-2", "demo", "mysql-1"]);

  conn.reorderConnections("mysql-2", "mysql-1", { position: "after" });

  assert.deepEqual(conn.connections.value.map((connection) => connection.id), ["demo", "mysql-1", "mysql-2"]);
  assert.deepEqual(JSON.parse(store.dbscout_connection_order), ["demo", "mysql-1", "mysql-2"]);
});

test("refreshDatabases reloads database list and drops removed databases from stored order", async () => {
  const store = installLocalStorage();
  store.dbscout_database_order = JSON.stringify({
    "mysql-1": ["shopflow_test", "edota_3cfg", "test"],
  });
  const workspace = createWorkspaceState();
  const conn = useConnection(workspace, async (command) => {
    if (command === "list_databases") return ["edota_3cfg", "test"];
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return {};
  });
  conn.selectedConnectionId.value = "mysql-1";
  conn.selectedDatabase.value = "shopflow_test";
  conn.databases.value = ["shopflow_test", "edota_3cfg", "test"];

  const refreshed = await conn.refreshDatabases({ connectionId: "mysql-1" });

  assert.deepEqual(refreshed, ["edota_3cfg", "test"]);
  assert.deepEqual(conn.databases.value, ["edota_3cfg", "test"]);
  assert.equal(conn.selectedDatabase.value, "edota_3cfg");
  assert.deepEqual(JSON.parse(store.dbscout_database_order), {
    "mysql-1": ["edota_3cfg", "test"],
  });
});

test("reorders databases per selected MySQL connection and persists the preferred order", () => {
  const store = installLocalStorage();
  const workspace = createWorkspaceState();
  const conn = useConnection(workspace, async () => []);
  conn.selectedConnectionId.value = "mysql-1";
  conn.databases.value = ["game_db", "analytics", "logs"];

  conn.reorderDatabases("logs", "analytics");

  assert.deepEqual(conn.databases.value, ["game_db", "logs", "analytics"]);
  assert.deepEqual(JSON.parse(store.dbscout_database_order), {
    "mysql-1": ["game_db", "logs", "analytics"],
  });

  conn.reorderDatabases("game_db", "analytics", { position: "after" });

  assert.deepEqual(conn.databases.value, ["logs", "analytics", "game_db"]);
  assert.deepEqual(JSON.parse(store.dbscout_database_order), {
    "mysql-1": ["logs", "analytics", "game_db"],
  });
});

test("selects a database for the requested connection", async () => {
  installLocalStorage();
  const calls = [];
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_tables") return [];
    return {};
  };
  const conn = useConnection(workspace, invoke);

  await conn.selectDatabase({ connectionId: "mysql-second", database: "analytics" });

  assert.deepEqual(calls[0], {
    command: "select_database",
    payload: { connectionId: "mysql-second", database: "analytics" },
  });
  assert.deepEqual(calls[1], {
    command: "list_tables",
    payload: { connectionId: "mysql-second", database: "analytics" },
  });
  assert.equal(conn.selectedConnectionId.value, "mysql-second");
  assert.equal(conn.selectedDatabase.value, "analytics");
  assert.equal(workspace.database, "analytics");
});

test("selecting a connection can go directly to a requested database", async () => {
  installLocalStorage();
  const calls = [];
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_databases") return ["default_db", "analytics"];
    if (command === "select_database") return { tables: [] };
    return {};
  };
  const conn = useConnection(workspace, invoke);
  conn.connections.value = [{ id: "mysql-second", label: "Second", connected: true }];

  await conn.selectConnection("mysql-second", { preferredDatabase: "analytics" });

  assert.equal(conn.selectedDatabase.value, "analytics");
  assert.deepEqual(
    calls.filter((call) => call.command === "select_database"),
    [{ command: "select_database", payload: { connectionId: "mysql-second", database: "analytics" } }],
  );
});

test("selecting a connection ignores a restored database that no longer exists", async () => {
  installLocalStorage();
  const calls = [];
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_databases") return ["newsgcfg"];
    if (command === "select_database") return { tables: [] };
    return {};
  };
  const conn = useConnection(workspace, invoke);
  conn.connections.value = [{
    id: "mysql-main",
    label: "Main",
    connected: true,
    database: "edota_15cfg",
  }];

  await conn.selectConnection("mysql-main");

  assert.equal(conn.selectedDatabase.value, "newsgcfg");
  assert.deepEqual(
    calls.filter((call) => call.command === "select_database"),
    [{ command: "select_database", payload: { connectionId: "mysql-main", database: "newsgcfg" } }],
  );
});

test("switching MySQL connections retargets an existing homepage for the same database name", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState({ connectionId: "mysql-old", database: "game" });
  const home = openDatabaseHomeTab(workspace);
  home.query = "old search";
  home.selectedTableNames = ["old_table"];
  const conn = useConnection(workspace, async (command) => {
    if (command === "select_database") {
      return {
        tables: [{ table_name: "new_table", columns: [{ column_name: "id" }], schemaLoaded: true }],
      };
    }
    return {};
  });
  conn.selectedConnectionId.value = "mysql-old";
  conn.selectedDatabase.value = "game";

  await conn.selectDatabase({ connectionId: "mysql-new", database: "game" });

  assert.equal(home.connectionId, "mysql-new");
  assert.equal(home.databaseKey, "mysql-new\u001fgame");
  assert.equal(home.tabKey, "home\u001fmysql-new\u001fgame");
  assert.equal(home.query, "");
  assert.deepEqual(home.selectedTableNames, []);
  assert.deepEqual(tableNames(workspace.schema), ["new_table"]);
});

test("select_database owns the table list without an immediate list_tables duplicate", async () => {
  installLocalStorage();
  const calls = [];
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "select_database") {
      return {
        tableCount: 2,
        columnCount: 0,
        tables: [{ table_name: "hero" }, { table_name: "item" }],
      };
    }
    if (command === "list_tables") throw new Error("duplicate table list");
    if (command === "get_table_schemas") {
      return payload.tableNames.map((tableName) => ({ table_name: tableName, columns: [] }));
    }
    return {};
  };
  const conn = useConnection(workspace, invoke);

  await conn.selectDatabase({ connectionId: "mysql-1", database: "game" });
  await flushAsync();

  assert.deepEqual(tableNames(workspace.tables), ["hero", "item"]);
  assert.equal(calls.filter((call) => call.command === "select_database").length, 1);
  assert.equal(calls.filter((call) => call.command === "list_tables").length, 0);
  assert.equal(calls.filter((call) => call.command === "get_table_schemas").length, 1);
});

test("select_database keeps complete schemas supplied with the table list", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const columns = [{ column_name: "id" }, { column_name: "display_name" }];
  const calls = [];
  const conn = useConnection(workspace, async (command) => {
    calls.push(command);
    if (command === "select_database") {
      return {
        tableCount: 1,
        columnCount: columns.length,
        tables: [{ table_name: "hero", columns, schemaLoaded: true }],
      };
    }
    if (command === "get_table_schemas") return [];
    return {};
  });

  await conn.selectDatabase({ connectionId: "mysql-1", database: "game" });

  assert.equal(workspace.schema[0].schemaLoaded, true);
  assert.deepEqual(workspace.schema[0].columns, columns);
  assert.equal(calls.includes("get_table_schemas"), false);
});

test("explicit schema consumers coalesce through the shared metadata coordinator", async () => {
  installLocalStorage();
  const calls = [];
  const pending = deferred();
  const workspace = createWorkspaceState({ connectionId: "mysql-1", database: "game" });
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "get_table_schemas") return pending.promise;
    return {};
  };
  const conn = useConnection(workspace, invoke);

  const first = conn.ensureTableSchema("hero", { connectionId: "mysql-1", database: "game" });
  const second = conn.ensureTableSchema("hero", { connectionId: "mysql-1", database: "game" });
  await flushAsync();

  assert.equal(calls.filter((call) => call.command === "get_table_schemas").length, 1);
  pending.resolve([{ table_name: "hero", columns: [{ column_name: "id" }] }]);
  const [firstSchema, secondSchema] = await Promise.all([first, second]);
  assert.strictEqual(firstSchema, secondSchema);
});

test("shows table names before background schemas finish and merges schemas once they complete", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const schemaRequest = deferred();
  const schemaRequests = [];
  const invoke = async (command, payload = {}) => {
    if (command === "select_database") return {};
    if (command === "list_tables") {
      return [
        { table_name: "accounts", table_comment: "Accounts", data_size_bytes: 1024, modified_at: "2026-07-11 10:00:00" },
        { table_name: "orders", table_comment: "Orders", data_size_bytes: 2048, modified_at: "2026-07-12 10:00:00" },
        { table_name: "events", table_comment: "Events", data_size_bytes: 4096, modified_at: null },
      ];
    }
    if (command === "get_table_schemas") {
      schemaRequests.push(payload);
      return schemaRequest.promise;
    }
    return {};
  };
  const conn = useConnection(workspace, invoke);
  const selecting = conn.selectDatabase({ connectionId: "mysql-main", database: "app" });

  try {
    await flushAsync();

    assert.deepEqual(tableNames(workspace.schema), ["accounts", "orders", "events"]);
    assert.deepEqual(workspace.schema.map((table) => table.columns), [[], [], []]);
    assert.equal(conn.busy.value, false);
    assert.equal(schemaRequests.length, 1);
    assert.deepEqual(schemaRequests[0].tableNames, ["accounts", "orders", "events"]);

    schemaRequest.resolve(
      schemaRequests[0].tableNames.map((tableName) => ({
        table_name: tableName,
        columns: [{ column_name: "id" }],
      })),
    );
    await flushUntil(() => workspace.schema.every((table) => table.columns.length === 1));

    assert.deepEqual(workspace.schema.map((table) => [tableNames([table])[0], table.columns.length]), [
      ["accounts", 1],
      ["orders", 1],
      ["events", 1],
    ]);
    assert.deepEqual(workspace.schema.map((table) => [table.data_size_bytes, table.modified_at]), [
      [1024, "2026-07-11 10:00:00"],
      [2048, "2026-07-12 10:00:00"],
      [4096, null],
    ]);
  } finally {
    schemaRequest.resolve([]);
    await selecting;
  }
});

test("silent modified-time refresh preserves loaded schema and ignores other table metadata", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState({ connectionId: "mysql-main", database: "app" });
  const columns = [{ column_name: "id", is_primary_key: true }];
  workspace.tables = [{
    table_name: "accounts",
    table_comment: "Current comment",
    data_size_bytes: 1024,
    modified_at: "2026-07-15 10:00:00",
  }];
  workspace.schema = [{
    ...workspace.tables[0],
    columns,
    schemaLoaded: true,
  }];
  const invoke = async (command, payload = {}) => {
    assert.equal(command, "list_tables");
    assert.equal(payload.priority, "background");
    return [{
      table_name: "accounts",
      table_comment: "External comment",
      data_size_bytes: 4096,
      modified_at: "2026-07-15 10:01:00",
    }];
  };
  const conn = useConnection(workspace, invoke);
  conn.selectedConnectionId.value = "mysql-main";
  conn.selectedDatabase.value = "app";

  const result = await conn.refreshTableModifiedTimes();

  assert.deepEqual(result, { updatedCount: 1, stale: false });
  assert.equal(workspace.schema[0].modified_at, "2026-07-15 10:01:00");
  assert.equal(workspace.tables[0].modified_at, "2026-07-15 10:01:00");
  assert.equal(workspace.schema[0].table_comment, "Current comment");
  assert.equal(workspace.schema[0].data_size_bytes, 1024);
  assert.strictEqual(workspace.schema[0].columns, columns);
  assert.equal(workspace.schema[0].schemaLoaded, true);
  assert.equal(conn.busy.value, false);
  assert.equal(conn.statusText.value, "");
});

test("silent modified-time refresh drops a response after the active database changes", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState({ connectionId: "mysql-main", database: "first" });
  workspace.tables = [{ table_name: "accounts", modified_at: "2026-07-15 10:00:00" }];
  workspace.schema = [{ ...workspace.tables[0], columns: [] }];
  const pending = deferred();
  const conn = useConnection(workspace, async (command) => {
    if (command === "list_tables") return pending.promise;
    return {};
  });
  conn.selectedConnectionId.value = "mysql-main";
  conn.selectedDatabase.value = "first";

  const refresh = conn.refreshTableModifiedTimes();
  workspace.database = "second";
  conn.selectedDatabase.value = "second";
  pending.resolve([{ table_name: "accounts", modified_at: "2026-07-15 10:02:00" }]);

  assert.deepEqual(await refresh, { updatedCount: 0, stale: true });
  assert.equal(workspace.schema[0].modified_at, "2026-07-15 10:00:00");
});

test("live modified-time update event patches active database tables immediately and ignores other databases", () => {
  installLocalStorage();
  const workspace = createWorkspaceState({ connectionId: "mysql-2", database: "newsg_4cfg" });
  workspace.tables = [{ table_name: "goodsprop", modified_at: null }];
  workspace.schema = [{ ...workspace.tables[0], columns: [] }];
  const conn = useConnection(workspace, async () => ({}));

  assert.deepEqual(
    conn.applyTableModifiedUpdates({
      connectionId: "mysql-2",
      database: "other_db",
      updates: [{ tableName: "goodsprop", modifiedAt: "2026-11-23 17:30:00", modifiedSource: "blackcat" }],
    }),
    { updatedCount: 0 },
  );
  assert.equal(workspace.tables[0].modified_at, null);

  assert.deepEqual(
    conn.applyTableModifiedUpdates({
      connectionId: "mysql-2",
      database: "NEWSG_4CFG",
      updates: [{
        tableName: "goodsprop",
        modifiedAt: "2026-11-23 17:30:00",
        modifiedSource: "blackcat",
        modifiedActor: "Alice",
      }],
    }),
    { updatedCount: 1 },
  );
  assert.equal(workspace.tables[0].modified_at, "2026-11-23 17:30:00");
  assert.equal(workspace.tables[0].modified_source, "blackcat");
  assert.equal(workspace.tables[0].modified_actor, "Alice");
  assert.equal(workspace.schema[0].modified_at, "2026-11-23 17:30:00");
});

test("selecting a large database does not republish the visible schema for every background table schema", async () => {
  installLocalStorage();
  const workspace = reactive(createWorkspaceState());
  const tableCount = 80;
  const tables = Array.from({ length: tableCount }, (_, index) => ({
    table_name: `table_${String(index + 1).padStart(3, "0")}`,
    table_comment: `Table ${index + 1}`,
  }));
  const invoke = async (command, payload = {}) => {
    if (command === "select_database") return {};
    if (command === "list_tables") return tables;
    if (command === "get_table_schemas") {
      return payload.tableNames.map((tableName) => ({
        table_name: tableName,
        table_comment: `Loaded ${tableName}`,
        columns: [{ column_name: "id", is_primary_key: true }],
      }));
    }
    return {};
  };
  const conn = useConnection(workspace, invoke);
  let visibleSchemaUpdates = 0;
  const stopWatching = watch(
    () => workspace.schema.map((table) => `${table.table_name}:${(table.columns || []).length}`).join("|"),
    () => {
      visibleSchemaUpdates += 1;
    },
    { flush: "sync" },
  );

  try {
    await conn.selectDatabase({ connectionId: "mysql-main", database: "large_app" });
    await flushUntil(() => workspace.schema.every((table) => (table.columns || []).length === 1));
  } finally {
    stopWatching();
  }

  assert.equal(workspace.schema.length, tableCount);
  assert.ok(
    visibleSchemaUpdates <= 2,
    `expected one table-list publish plus one background merge, got ${visibleSchemaUpdates} visible schema updates`,
  );
});

test("selecting a very large database loads all schemas in bounded batches", async () => {
  installLocalStorage();
  const workspace = reactive(createWorkspaceState());
  const tableCount = 240;
  const tables = Array.from({ length: tableCount }, (_, index) => ({
    table_name: `wide_table_${String(index + 1).padStart(3, "0")}`,
    table_comment: `Wide table ${index + 1}`,
  }));
  const schemaCalls = [];
  const batchSizes = [];
  const invoke = async (command, payload = {}) => {
    if (command === "select_database") return {};
    if (command === "list_tables") return tables;
    if (command === "get_table_schemas") {
      batchSizes.push(payload.tableNames.length);
      schemaCalls.push(...payload.tableNames);
      return payload.tableNames.map((tableName) => ({
        table_name: tableName,
        table_comment: `Loaded ${tableName}`,
        columns: [{ column_name: "id", is_primary_key: true }],
      }));
    }
    return {};
  };
  const conn = useConnection(workspace, invoke);

  await conn.selectDatabase({ connectionId: "mysql-main", database: "very_large_app" });
  await flushUntil(() => workspace.schema.every((table) => table.schemaLoaded));

  assert.equal(workspace.schema.length, tableCount);
  assert.equal(new Set(schemaCalls).size, tableCount);
  assert.deepEqual(batchSizes, [80, 80, 80]);
  conn.dispose();
});

test("ignores stale table loads when databases are switched quickly", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const listTables = new Map([
    ["first", deferred()],
    ["second", deferred()],
  ]);
  const invoke = async (command, payload = {}) => {
    if (command === "select_database") return {};
    if (command === "list_tables") return listTables.get(payload.database).promise;
    if (command === "get_table_schema") return { table_name: payload.tableName, columns: [{ column_name: "id" }] };
    return {};
  };
  const conn = useConnection(workspace, invoke);

  const first = conn.selectDatabase({ connectionId: "mysql-main", database: "first" });
  await flushAsync();
  const second = conn.selectDatabase({ connectionId: "mysql-main", database: "second" });
  listTables.get("second").resolve([{ table_name: "second_table", table_comment: "Second" }]);
  await second;
  listTables.get("first").resolve([{ table_name: "first_table", table_comment: "First" }]);
  await first;
  await flushAsync();

  assert.equal(conn.selectedDatabase.value, "second");
  assert.equal(workspace.database, "second");
  assert.deepEqual(tableNames(workspace.schema), ["second_table"]);
});

test("keeps the last selected connection when an earlier database list resolves later", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState({ connectionId: "mysql-old", database: "old" });
  workspace.schema = [{ table_name: "old_table", columns: [] }];
  const pendingDatabases = new Map([
    ["mysql-first", deferred()],
    ["mysql-second", deferred()],
  ]);
  const invoke = async (command, payload = {}) => {
    if (command === "list_databases") return pendingDatabases.get(payload.connectionId).promise;
    if (command === "select_database") return {};
    if (command === "list_tables") return [{ table_name: `${payload.database}_table` }];
    if (command === "get_table_schema") return { table_name: payload.tableName, columns: [] };
    return {};
  };
  const conn = useConnection(workspace, invoke);
  conn.connections.value = [
    { id: "mysql-first", label: "First", connected: true },
    { id: "mysql-second", label: "Second", connected: true },
  ];

  const first = conn.selectConnection("mysql-first");
  await flushAsync();
  assert.deepEqual(conn.databases.value, []);
  assert.deepEqual(tableNames(workspace.schema), []);

  const second = conn.selectConnection("mysql-second");
  pendingDatabases.get("mysql-second").resolve(["second"]);
  assert.equal(await second, SOURCE_SELECTION.selected);
  pendingDatabases.get("mysql-first").resolve(["first"]);
  // The caller of the earlier switch learns it lost, so it does not go on to
  // select a database of a server whose list was never loaded.
  assert.equal(await first, SOURCE_SELECTION.superseded);

  assert.equal(conn.selectedConnectionId.value, "mysql-second");
  assert.equal(conn.selectedDatabase.value, "second");
  assert.deepEqual(conn.databases.value, ["second"]);
  assert.equal(workspace.database, "second");
  assert.deepEqual(tableNames(workspace.schema), ["second_table"]);
});

test("a database selection overtaken by a newer one reports that it was superseded", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState({ connectionId: "mysql-main", database: "old" });
  const pendingSelections = new Map([
    ["first", deferred()],
    ["second", deferred()],
  ]);
  const invoke = async (command, payload = {}) => {
    if (command === "select_database") return pendingSelections.get(payload.database).promise;
    if (command === "list_tables") return [{ table_name: `${payload.database}_table` }];
    return {};
  };
  const conn = useConnection(workspace, invoke);
  conn.selectedConnectionId.value = "mysql-main";
  conn.selectedDatabase.value = "old";

  const first = conn.selectDatabase({ connectionId: "mysql-main", database: "first" });
  const second = conn.selectDatabase({ connectionId: "mysql-main", database: "second" });
  pendingSelections.get("first").resolve({});
  assert.equal(await first, SOURCE_SELECTION.superseded);
  pendingSelections.get("second").resolve({});
  assert.equal(await second, SOURCE_SELECTION.selected);
  assert.equal(conn.selectedDatabase.value, "second");
});

test("restores the prior visible source when selecting a database fails", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState({ connectionId: "mysql-main", database: "old" });
  workspace.tables = [{ table_name: "old_table" }];
  workspace.schema = [{ table_name: "old_table", columns: [] }];
  const invoke = async (command) => {
    if (command === "select_database") throw new Error("no access");
    return {};
  };
  const conn = useConnection(workspace, invoke);
  conn.selectedConnectionId.value = "mysql-main";
  conn.selectedDatabase.value = "old";

  assert.equal(
    await conn.selectDatabase({ connectionId: "mysql-main", database: "new" }),
    SOURCE_SELECTION.failed,
  );

  assert.equal(conn.selectedDatabase.value, "old");
  assert.equal(workspace.database, "old");
  assert.deepEqual(tableNames(workspace.schema), ["old_table"]);
});

test("keeps table placeholders when background schema loading fails", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    if (command === "select_database") return {};
    if (command === "list_tables") {
      return [
        { table_name: "healthy", table_comment: "Healthy" },
        { table_name: "broken", table_comment: "Broken" },
      ];
    }
    if (command === "get_table_schemas") {
      return payload.tableNames.includes("healthy")
        ? [{ table_name: "healthy", table_comment: "Healthy", columns: [{ column_name: "id" }] }]
        : [];
    }
    return {};
  };
  const conn = useConnection(workspace, invoke);

  await conn.selectDatabase({ connectionId: "mysql-main", database: "app" });
  await flushAsync();

  assert.deepEqual(tableNames(workspace.schema), ["healthy", "broken"]);
  assert.deepEqual(workspace.schema.map((table) => table.columns.length), [1, 0]);
});

test("does not let stale explicit schema refresh mutate the active tree", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState({ connectionId: "mysql-main", database: "current" });
  workspace.schema = [{ table_name: "current_table", columns: [] }];
  const invoke = async (command, payload = {}) => {
    if (command === "get_table_schemas") {
      return payload.tableNames.map((tableName) => ({
        table_name: tableName,
        columns: [{ column_name: "stale_id" }],
      }));
    }
    return {};
  };
  const conn = useConnection(workspace, invoke);
  conn.selectedConnectionId.value = "mysql-main";
  conn.selectedDatabase.value = "current";

  const schema = await conn.ensureTableSchema("old_table", { connectionId: "mysql-main", database: "old" });

  assert.deepEqual(schema.columns, [{ column_name: "stale_id" }]);
  assert.deepEqual(tableNames(workspace.schema), ["current_table"]);
});

test("visibleConnections hides demo connections when a real connection exists", () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const conn = useConnection(workspace, async () => []);
  conn.connections.value = [
    { id: "demo", label: "Demo", host: "demo", connected: true },
    { id: "mysql-1", label: "Prod", host: "127.0.0.1", connected: true },
  ];

  assert.deepEqual(
    conn.visibleConnections.value.map((connection) => connection.id),
    ["mysql-1"],
  );
});

test("removeConnection removes runtime and saved connection metadata", async () => {
  const store = installLocalStorage({
    dbscout_connections: JSON.stringify([
      {
        kind: "mysql",
        host: "127.0.0.1",
        port: "3307",
        username: "root",
        password: "secret",
        url: "mysql://root:secret@127.0.0.1:3307",
      },
    ]),
    dbscout_connection_order: JSON.stringify(["demo", "mysql-1"]),
  });
  const calls = [];
  const workspace = createWorkspaceState({ connectionId: "mysql-1", database: "analytics" });
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "remove_connection") return {};
    if (command === "list_databases") return ["analytics"];
    if (command === "select_database") return {};
    if (command === "list_tables") return [];
    return {};
  };
  const conn = useConnection(workspace, invoke);
  conn.connections.value = [
    { id: "demo", label: "Demo", host: "demo", connected: true, database: "game_db" },
    {
      id: "mysql-1",
      label: "root@127.0.0.1:3307",
      host: "127.0.0.1",
      port: "3307",
      username: "root",
      connected: true,
      saved: true,
      database: "analytics",
    },
  ];
  conn.selectedConnectionId.value = "mysql-1";
  conn.selectedDatabase.value = "analytics";

  const removed = await conn.removeConnection("mysql-1");

  assert.equal(removed, true);
  assert.deepEqual(calls[0], { command: "remove_connection", payload: { connectionId: "mysql-1" } });
  assert.deepEqual(conn.connections.value.map((connection) => connection.id), ["demo"]);
  assert.equal(conn.selectedConnectionId.value, "demo");
  assert.deepEqual(JSON.parse(store.dbscout_connections), []);
  assert.deepEqual(JSON.parse(store.dbscout_connection_order), ["demo"]);
});

function twoSavedServersHarness({ slowSecond }) {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      { host: "10.0.0.1", port: "3306", username: "root", password: "a" },
      { host: "10.0.0.2", port: "3306", username: "root", password: "b" },
    ]),
    dbscout_workspace: JSON.stringify({ version: 2, connectionId: "mysql-1", database: "analytics", tabs: [] }),
  });
  const calls = [];
  const runtime = [];
  const workspace = createWorkspaceState();
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_connections") return runtime.map((item) => ({ ...item }));
    if (command === "restore_connection") {
      if (payload.url.includes("10.0.0.2")) await slowSecond.promise;
      // Runtime ids follow restore completion order, like the backend.
      runtime.push({ id: `mysql-${runtime.length + 1}`, label: "MySQL", host: "configured", port: 3306, username: "mysql", connected: true });
      return ["analytics", "billing"];
    }
    if (command === "list_databases") return ["analytics", "billing"];
    if (command === "select_database") return { tables: [] };
    if (command === "add_connection") {
      runtime.push({ id: `mysql-${runtime.length + 1}`, label: "MySQL", host: "configured", port: 3306, username: "mysql", connected: true });
      return ["fresh"];
    }
    return {};
  };
  return { calls, runtime, workspace, invoke };
}

test("startup proceeds once the last-used connection is ready while later ones restore in order", async () => {
  const slowSecond = deferred();
  const { calls, runtime, workspace, invoke } = twoSavedServersHarness({ slowSecond });
  const conn = useConnection(workspace, invoke);

  await conn.loadConnections();

  assert.equal(conn.selectedConnectionId.value, "mysql-1");
  assert.equal(conn.selectedDatabase.value, "analytics");
  assert.deepEqual(runtime.map((item) => item.id), ["mysql-1"], "the slow second server has not blocked startup");
  const restores = calls.filter((call) => call.command === "restore_connection").map((call) => call.payload.url);
  assert.equal(restores.length, 2);
  assert.ok(restores[0].includes("10.0.0.1") && restores[1].includes("10.0.0.2"), "restores keep saved order");
  assert.equal(calls.filter((call) => call.command === "list_databases").length, 0, "restore's database list is reused");

  slowSecond.resolve();
  await conn.whenConnectionsRestored();
  assert.deepEqual(runtime.map((item) => item.id), ["mysql-1", "mysql-2"]);
  assert.ok(conn.connections.value.some((item) => item.id === "mysql-2" && item.connected));
});

test("adding a connection waits for background restoration so runtime ids keep their order", async () => {
  const slowSecond = deferred();
  const { calls, runtime, workspace, invoke } = twoSavedServersHarness({ slowSecond });
  const conn = useConnection(workspace, invoke);
  await conn.loadConnections();

  Object.assign(conn.connDialog, { kind: "mysql", host: "10.0.0.3", port: "3306", username: "root", password: "c" });
  const adding = conn.submitConnDialog();
  await flushAsync();
  assert.equal(calls.some((call) => call.command === "add_connection"), false);

  slowSecond.resolve();
  await adding;
  assert.deepEqual(runtime.map((item) => item.id), ["mysql-1", "mysql-2", "mysql-3"]);
  const order = calls.map((call) => call.command);
  assert.ok(order.lastIndexOf("restore_connection") < order.indexOf("add_connection"));
});

test("status writes are journaled so repeats and same-tick overwrites stay visible", () => {
  installLocalStorage();
  const conn = useConnection(createWorkspaceState(), async () => ({}));
  conn.drainStatusJournal();

  conn.statusText.value = "剪贴板为空，未修改数据";
  conn.statusText.value = "剪贴板为空，未修改数据";
  conn.setStatus("读取分页失败：timeout", { error: true });
  conn.statusText.value = "已打开表：hero";

  assert.deepEqual(conn.drainStatusJournal(), [
    { text: "剪贴板为空，未修改数据", explicitError: false },
    { text: "剪贴板为空，未修改数据", explicitError: false },
    { text: "读取分页失败：timeout", explicitError: true },
    { text: "已打开表：hero", explicitError: false },
  ]);
  assert.deepEqual(conn.drainStatusJournal(), []);
  assert.equal(conn.statusText.value, "已打开表：hero");
  assert.equal(conn.statusRevision.value >= 4, true);
});

test("revisiting a connection displays its cached database list while refreshing live", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  const pendingRefresh = deferred();
  let mainListCalls = 0;
  const invoke = async (command, payload = {}) => {
    if (command === "list_databases") {
      if (payload.connectionId === "mysql-main") {
        mainListCalls += 1;
        if (mainListCalls === 1) return ["game_db", "analytics"];
        return pendingRefresh.promise;
      }
      return ["other_db"];
    }
    if (command === "select_database") return { tables: [] };
    return {};
  };
  const conn = useConnection(workspace, invoke);
  conn.connections.value = [
    { id: "mysql-main", label: "Main", connected: true },
    { id: "mysql-other", label: "Other", connected: true },
  ];

  await conn.selectConnection("mysql-main");
  assert.deepEqual(conn.databases.value, ["game_db", "analytics"]);

  await conn.selectConnection("mysql-other");
  assert.deepEqual(conn.databases.value, ["other_db"]);

  const switchingBack = conn.selectConnection("mysql-main");
  // Stale-while-revalidate: revisiting a cached connection completes immediately
  // without blocking on the background live list_databases refresh.
  assert.equal(await switchingBack, SOURCE_SELECTION.selected);
  assert.deepEqual(conn.databases.value, ["game_db", "analytics"]);

  pendingRefresh.resolve(["game_db", "analytics", "events"]);
  await flushAsync();
  assert.deepEqual(conn.databases.value, ["game_db", "analytics", "events"]);
});

test("restoreDisconnectedSavedConnections recovers saved servers in order after a failed cold start", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      { kind: "mysql", host: "192.168.1.223", port: "8306", username: "root", password: "a" },
      { kind: "mysql", host: "192.168.1.243", port: "8306", username: "root", password: "b" },
    ]),
  });
  let allowNetwork = false;
  const runtime = [];
  const invoke = async (command, payload = {}) => {
    if (command === "list_connections") return runtime.map((item) => ({ ...item }));
    if (command === "restore_connection") {
      if (!allowNetwork) throw new Error("Operation not permitted (os error 1)");
      const id = `mysql-${runtime.length + 1}`;
      runtime.push({ id, kind: "mysql", label: `MySQL ${runtime.length + 1}`, host: "configured", port: 3306, username: "mysql", connected: true });
      return payload.url.includes("243") ? ["newsg_4cfg"] : ["edota_15cfg"];
    }
    return [];
  };
  const conn = useConnection(createWorkspaceState(), invoke);
  try {
    await conn.loadConnections();
    assert.equal(conn.selectedDatabase.value, "");
    assert.equal(conn.connections.value.every((item) => item.saved && !item.connected), true);

    allowNetwork = true;
    const recovered = await conn.restoreDisconnectedSavedConnections({ targetConnectionId: "mysql-2" });
    assert.equal(recovered, true);
    assert.deepEqual(conn.connections.value.map((item) => item.id), ["mysql-1", "mysql-2"]);
    assert.equal(conn.connections.value[1].host, "192.168.1.243");
    assert.deepEqual(conn.databasesByConnection["mysql-1"], ["edota_15cfg"]);
    assert.deepEqual(conn.databasesByConnection["mysql-2"], ["newsg_4cfg"]);
  } finally {
    conn.dispose();
  }
});

test("caches per-database table lists across switches and reorders non-selected connections cleanly", async () => {
  const store = installLocalStorage();
  const workspace = createWorkspaceState();
  const conn = useConnection(workspace, async (command, payload = {}) => {
    if (command === "select_database") {
      return {
        tables: payload.database === "edota_3cfg"
          ? [{ table_name: "heroprop" }, { table_name: "skillprop" }]
          : [{ table_name: "goodsprop" }],
      };
    }
    if (command === "get_table_schemas") {
      return payload.tableNames.map((table_name) => ({ table_name, columns: [{ column_name: "ID" }] }));
    }
    return [];
  });
  try {
    conn.selectedConnectionId.value = "mysql-1";
    conn.databases.value = ["edota_3cfg", "edota_8cfg"];
    conn.databasesByConnection["mysql-1"] = ["edota_3cfg", "edota_8cfg"];
    conn.databasesByConnection["mysql-2"] = ["newsg_4cfg", "newsg_17cfg", "newsggm"];

    // Reordering databases in mysql-2 does not overwrite mysql-1's active database list:
    conn.reorderDatabases("newsggm", "newsg_4cfg", { connectionId: "mysql-2", position: "before" });
    assert.deepEqual(conn.databases.value, ["edota_3cfg", "edota_8cfg"]);
    assert.deepEqual(conn.databasesByConnection["mysql-2"], ["newsggm", "newsg_4cfg", "newsg_17cfg"]);
    assert.deepEqual(JSON.parse(store.dbscout_database_order)["mysql-2"], ["newsggm", "newsg_4cfg", "newsg_17cfg"]);

    await conn.selectDatabase({ connectionId: "mysql-1", database: "edota_3cfg" });
    await conn.selectDatabase({ connectionId: "mysql-2", database: "newsg_4cfg" });
    assert.deepEqual(tableNames(conn.getCachedTables("mysql-1", "edota_3cfg")), ["heroprop", "skillprop"]);
    assert.deepEqual(tableNames(conn.getCachedTables("mysql-2", "newsg_4cfg")), ["goodsprop"]);
  } finally {
    conn.dispose();
  }
});

test("isAuthenticationError distinguishes real auth errors from timeouts and network failures", () => {
  assert.equal(isAuthenticationError("Access denied for user 'root'@'localhost' (using password: YES)"), true);
  assert.equal(isAuthenticationError("ClickHouse 查询失败: Code: 516. Authentication failed"), true);
  assert.equal(isAuthenticationError("认证失败：用户名或密码错误"), true);
  assert.equal(isAuthenticationError("missing password"), true);
  assert.equal(isAuthenticationError("HTTP 401 Unauthorized"), true);

  assert.equal(isAuthenticationError("pool timed out while waiting for an open connection"), false);
  assert.equal(isAuthenticationError("connection timed out"), false);
  assert.equal(isAuthenticationError("连接超时：请检查网络或防火墙设置"), false);
  assert.equal(isAuthenticationError("No route to host (os error 65)"), false);
  assert.equal(isAuthenticationError("connection refused"), false);
  assert.equal(isAuthenticationError("连接 MySQL 失败: Connection reset by peer"), false);
});

test("connection failures are explained instead of shown in the driver's words", () => {
  assert.equal(describeConnectionError(new Error("连接 MySQL 失败: pool timed out while waiting for an open connection")), "连接超时：请检查网络或防火墙设置");
  assert.equal(describeConnectionError("连接 MySQL 失败: error communicating with database: 由于连接方在一段时间后没有正确答复或连接的主机没有反应，连接尝试失败。 (os error 10060)"), "连接超时：请检查网络或防火墙设置");
  assert.equal(describeConnectionError("Kind: Server selection timeout: No available servers. Error: Kind: I/O error: 由于目标计算机积极拒绝，无法连接。 (os error 10061)"), "无法连接到服务器：请检查主机和端口是否正确");
  assert.equal(describeConnectionError("error communicating with database: 不知道这样的主机。 (os error 11001)"), "无法解析主机名：请检查主机地址是否正确");
  assert.equal(describeConnectionError("No route to host (os error 65)"), "无法连接到服务器：请检查网络是否可达");
  assert.equal(describeConnectionError("error returned from database: 1045 (28000): Access denied for user 'root'@'10.0.0.2'"), "认证失败：用户名或密码错误");

  assert.equal(describeConnectionError("认证失败：用户名或密码错误"), "认证失败：用户名或密码错误");
  assert.equal(describeConnectionError("读取数据库列表失败: SHOW DATABASES denied"), "读取数据库列表失败: SHOW DATABASES denied");
  assert.equal(describeConnectionError("", "加载失败"), "加载失败");
});

test("a saved server that cannot be reached explains why on its row", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      { kind: "mysql", host: "127.0.0.1", port: "13306", username: "root", password: "secret" },
    ]),
  });
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "restore_connection") throw new Error("连接 MySQL 失败: pool timed out while waiting for an open connection");
    return [];
  });
  const id = "saved-mysql:127.0.0.1:13306:root";
  conn.connections.value = [
    { id, kind: "mysql", label: "root@127.0.0.1:13306", host: "127.0.0.1", port: "13306", username: "root", connected: false, saved: true },
  ];
  try {
    assert.equal(await conn.selectConnection(id), SOURCE_SELECTION.failed);
    assert.deepEqual(conn.databaseFetchErrors[id], { message: "连接超时：请检查网络或防火墙设置", needsReconnect: false });
  } finally {
    conn.dispose();
  }
});

test("transient list_databases timeout on a connected server never opens password dialog or drops state", async () => {
  installLocalStorage();
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "list_databases") throw new Error("pool timed out while waiting for an open connection");
    return {};
  });
  conn.connections.value = [
    { id: "clickhouse-1", kind: "clickhouse", label: "CH", host: "127.0.0.1", port: "18123", username: "default", connected: true, saved: true },
  ];
  try {
    const outcome = await conn.selectConnection("clickhouse-1");
    assert.equal(outcome, SOURCE_SELECTION.failed);
    assert.equal(conn.connDialog.open, false);
    assert.equal(conn.connections.value[0].connected, true);
    assert.equal(conn.databaseFetchErrors["clickhouse-1"].needsReconnect, false);
  } finally {
    conn.dispose();
  }
});

test("transient restore timeout on a saved server with credentials never opens password dialog", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      { kind: "mysql", host: "127.0.0.1", port: "13306", username: "root", password: "secret" },
    ]),
  });
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "restore_connection") throw new Error("connection timed out");
    return [];
  });
  conn.connections.value = [
    { id: "saved-mysql:127.0.0.1:13306:root", kind: "mysql", label: "root@127.0.0.1:13306", host: "127.0.0.1", port: "13306", username: "root", connected: false, saved: true },
  ];
  try {
    const outcome = await conn.selectConnection("saved-mysql:127.0.0.1:13306:root");
    assert.equal(outcome, SOURCE_SELECTION.failed);
    assert.equal(conn.connDialog.open, false);
    assert.equal(conn.databaseFetchErrors["saved-mysql:127.0.0.1:13306:root"].needsReconnect, false);
  } finally {
    conn.dispose();
  }
});

test("authentic auth failure opens reconnect dialog and updates existing runtime connection in place", async () => {
  const store = installLocalStorage({
    dbscout_connections: JSON.stringify([
      { kind: "mysql", host: "127.0.0.1", port: "13306", username: "root", password: "old" },
    ]),
  });
  const calls = [];
  const conn = useConnection(createWorkspaceState(), async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "list_databases") throw new Error("Access denied for user 'root'@'127.0.0.1' (using password: YES)");
    if (command === "update_connection_credentials") return ["game_db"];
    if (command === "select_database") return { tables: [] };
    return [];
  });
  conn.connections.value = [
    { id: "mysql-1", kind: "mysql", label: "root@127.0.0.1:13306", host: "127.0.0.1", port: "13306", username: "root", connected: true, saved: true },
  ];
  conn.setConnectionAlias("mysql-1", "决胜1");
  try {
    const outcome = await conn.selectConnection("mysql-1");
    assert.equal(outcome, SOURCE_SELECTION.failed);
    assert.equal(conn.connDialog.open, true);
    assert.equal(conn.connDialog.reconnectConnectionId, "mysql-1");

    conn.connDialog.password = "new_secret";
    await conn.submitConnDialog();

    assert.equal(calls.some((c) => c.command === "add_connection"), false, "never allocates duplicate id");
    assert.equal(calls.some((c) => c.command === "update_connection_credentials" && c.payload.connectionId === "mysql-1"), true);
    assert.deepEqual(conn.connections.value.map((item) => item.id), ["mysql-1"]);
    assert.equal(conn.getConnectionAlias("mysql-1"), "决胜1");
    assert.equal(JSON.parse(store.dbscout_connections)[0].password, "new_secret");
  } finally {
    conn.dispose();
  }
});

test("cold start hydrates all saved connections and cached databases immediately and connects in parallel", async () => {
  const saved = Array.from({ length: 8 }, (_, index) => ({
    kind: index < 3 ? "mysql" : index < 6 ? "mongodb" : "clickhouse",
    host: `127.0.0.${index + 1}`,
    port: index < 3 ? "13306" : index < 6 ? "27117" : "18123",
    username: index < 6 && index >= 3 ? "" : "root",
    password: "secret",
    alias: `Conn ${index + 1}`,
  }));
  installLocalStorage({
    dbscout_connections: JSON.stringify(saved),
    dbscout_closed_connections: JSON.stringify(["clickhouse:127.0.0.8:18123:root"]),
    dbscout_cached_databases: JSON.stringify({
      "mysql:127.0.0.1:13306:root": ["cached_db_1"],
      "mongodb:127.0.0.4:27117:": ["cached_mongo_1"],
    }),
    dbscout_workspace: JSON.stringify({ version: 2, connectionId: "mysql-1", database: "cached_db_1", tabs: [] }),
  });

  const openGates = new Map();
  const openedOrder = [];
  const invoke = async (command, payload = {}) => {
    if (command === "list_connections") return [];
    if (command === "register_saved_connections") {
      return payload.entries.map((entry, idx) => `${entry.kind}-${idx + 1}`);
    }
    if (command === "open_connection") {
      openedOrder.push(payload.connectionId);
      const gate = deferred();
      openGates.set(payload.connectionId, gate);
      return gate.promise;
    }
    if (command === "select_database") return { tables: [] };
    return [];
  };
  invoke._supportsBatchRegister = true;

  const conn = useConnection(createWorkspaceState(), invoke);
  try {
    const loading = conn.loadConnections();
    await flushUntil(() => openGates.size >= 6);

    // Every saved connection and its cached databases appear immediately before any network call completes.
    assert.equal(conn.connections.value.length, 8);
    assert.deepEqual(
      conn.connections.value.map((item) => item.id),
      ["mysql-1", "mysql-2", "mysql-3", "mongodb-4", "mongodb-5", "mongodb-6", "clickhouse-7", "clickhouse-8"],
    );
    assert.equal(conn.connections.value[7].closed, true);
    assert.equal(openedOrder.includes("clickhouse-8"), false, "closed connection is never opened");
    assert.deepEqual(conn.databasesByConnection["mysql-1"], ["cached_db_1"]);
    assert.deepEqual(conn.databasesByConnection["mongodb-4"], ["cached_mongo_1"]);
    assert.equal(conn.getConnectionAlias("mongodb-4"), "Conn 4");

    // Even if mysql-2 resolves before mysql-1, deterministic ids never shift.
    openGates.get("mysql-2").resolve(["live_db_2"]);
    await flushAsync();
    assert.equal(conn.connections.value.find((item) => item.id === "mysql-2").connected, true);

    // Resolving lastUsedConnectionId unblocks loadConnections while remaining servers are still connecting.
    openGates.get("mysql-1").resolve(["cached_db_1", "live_db_1"]);
    await loading;
    assert.equal(conn.selectedConnectionId.value, "mysql-1");
    assert.equal(conn.selectedDatabase.value, "cached_db_1");

    // Finish remaining servers (one fails transiently — must not open password dialog or lose cached DBs).
    openGates.get("mongodb-4").reject(new Error("connection timed out"));
    for (const [id, gate] of openGates.entries()) {
      if (id !== "mysql-1" && id !== "mysql-2" && id !== "mongodb-4") gate.resolve([`db_${id}`]);
    }
    await flushUntil(() => openGates.has("clickhouse-7"));
    openGates.get("clickhouse-7").resolve(["db_ch_7"]);
    await conn.whenConnectionsRestored();

    assert.equal(conn.connDialog.open, false);
    assert.deepEqual(conn.databasesByConnection["mongodb-4"], ["cached_mongo_1"], "transient startup failure preserves cached DB list");
    assert.equal(conn.databaseFetchErrors["mongodb-4"].needsReconnect, false);
    assert.equal(conn.connections.value.find((item) => item.id === "clickhouse-7").connected, true);
  } finally {
    conn.dispose();
  }
});

test("startup hands saved connections the ids they had and remembers the ids it gives out", async () => {
  const store = installLocalStorage({
    dbscout_connections: JSON.stringify([
      { kind: "mysql", host: "10.0.0.1", port: "3306", username: "root", password: "a", connectionId: "mysql-1" },
      { kind: "clickhouse", host: "10.0.0.3", port: "8123", username: "reader", password: "b", connectionId: "clickhouse-3" },
      { kind: "mysql", host: "10.0.0.9", port: "3306", username: "root", password: "c" },
    ]),
  });
  const requestedIds = [];
  const invoke = async (command, payload = {}) => {
    if (command === "list_connections") return [];
    if (command === "register_saved_connections") {
      requestedIds.push(...payload.entries.map((entry) => entry.id));
      return ["mysql-1", "clickhouse-3", "mysql-4"];
    }
    if (command === "select_database") return { tables: [] };
    return [];
  };
  invoke._supportsBatchRegister = true;
  const conn = useConnection(createWorkspaceState(), invoke);
  try {
    await conn.loadConnections();
    await conn.whenConnectionsRestored();
    assert.deepEqual(requestedIds, ["mysql-1", "clickhouse-3", undefined]);
    assert.deepEqual(conn.connections.value.map((item) => item.id).sort(), ["clickhouse-3", "mysql-1", "mysql-4"]);
    assert.deepEqual(JSON.parse(store.dbscout_connections).map((item) => item.connectionId), ["mysql-1", "clickhouse-3", "mysql-4"]);
  } finally {
    conn.dispose();
  }
});

function twoSavedRuntimeConnections(invoke) {
  const store = installLocalStorage({
    dbscout_connections: JSON.stringify([
      { kind: "mysql", host: "10.0.0.1", port: "3306", username: "root", password: "old", connectionId: "mysql-1" },
      { kind: "mysql", host: "10.0.0.2", port: "3306", username: "root", password: "b", connectionId: "mysql-2" },
    ]),
  });
  const conn = useConnection(createWorkspaceState(), invoke);
  conn.connections.value = [
    { id: "mysql-1", kind: "mysql", label: "root@10.0.0.1:3306", host: "10.0.0.1", port: "3306", username: "root", connected: true, saved: true },
    { id: "mysql-2", kind: "mysql", label: "root@10.0.0.2:3306", host: "10.0.0.2", port: "3306", username: "root", connected: true, saved: true },
  ];
  const savedList = () => JSON.parse(store.dbscout_connections).map((item) => [item.host, item.connectionId, item.password]);
  return { conn, savedList };
}

test("re-entering a password keeps the connection's place and id in the saved list", async () => {
  const { conn, savedList } = twoSavedRuntimeConnections(async (command) => {
    if (command === "list_databases") throw new Error("Access denied for user 'root'@'10.0.0.1' (using password: YES)");
    if (command === "update_connection_credentials") return ["game_db"];
    if (command === "select_database") return { tables: [] };
    return [];
  });
  try {
    await conn.selectConnection("mysql-1");
    assert.equal(conn.connDialog.reconnectConnectionId, "mysql-1");
    conn.connDialog.password = "new";
    await conn.submitConnDialog();
    assert.deepEqual(savedList(), [["10.0.0.1", "mysql-1", "new"], ["10.0.0.2", "mysql-2", "b"]]);
  } finally {
    conn.dispose();
  }
});

test("editing a connection's address keeps its place and id in the saved list", async () => {
  const { conn, savedList } = twoSavedRuntimeConnections(async (command) => {
    if (command === "update_connection_credentials") return ["game_db"];
    if (command === "select_database") return { tables: [] };
    return [];
  });
  try {
    conn.openEditConnectionDialog("mysql-1");
    conn.connDialog.host = "10.0.0.11";
    await conn.submitConnDialog();
    assert.deepEqual(savedList(), [["10.0.0.11", "mysql-1", "old"], ["10.0.0.2", "mysql-2", "b"]]);
  } finally {
    conn.dispose();
  }
});

test("a connection added through the dialog saves the runtime id it was given", async () => {
  const store = installLocalStorage({});
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "add_connection") return ["game_db"];
    if (command === "list_connections") return [{ id: "mysql-5", kind: "mysql", label: "MySQL 5", connected: true }];
    if (command === "select_database") return { tables: [] };
    return [];
  });
  try {
    Object.assign(conn.connDialog, { host: "10.0.0.5", port: "3306", username: "root", password: "x" });
    await conn.submitConnDialog();
    assert.equal(JSON.parse(store.dbscout_connections)[0].connectionId, "mysql-5");
  } finally {
    conn.dispose();
  }
});

test("restoring a saved connection on its own records its new id but keeps one it already had", async () => {
  for (const [previousId, expectedId] of [[undefined, "mysql-1"], ["mysql-7", "mysql-7"]]) {
    const store = installLocalStorage({
      dbscout_connections: JSON.stringify([
        { kind: "mysql", host: "127.0.0.1", port: "3309", username: "root", password: "secret", connectionId: previousId },
      ]),
    });
    const conn = useConnection(createWorkspaceState(), async (command) => {
      if (command === "restore_connection") return ["analytics"];
      if (command === "list_connections") return [{ id: "mysql-1", kind: "mysql", label: "MySQL 1", host: "configured", port: 3306, username: "mysql", connected: true }];
      if (command === "list_databases") return ["analytics"];
      if (command === "select_database") return { tables: [] };
      return [];
    });
    try {
      conn.connections.value = [{ id: "saved-mysql:127.0.0.1:3309:root", kind: "mysql", label: "root@127.0.0.1:3309", host: "127.0.0.1", port: "3309", username: "root", connected: false, saved: true }];
      await conn.selectConnection("saved-mysql:127.0.0.1:3309:root");
      assert.equal(conn.connections.value.find((item) => item.id === "mysql-1")?.connected, true);
      assert.equal(JSON.parse(store.dbscout_connections)[0].connectionId, expectedId);
    } finally {
      conn.dispose();
    }
  }
});

test("openEditConnectionDialog pre-fills saved credentials and updates entry without duplication when identity changes", async () => {
  const store = installLocalStorage({
    dbscout_connections: JSON.stringify([
      { kind: "mysql", host: "127.0.0.1", port: "13306", username: "root", password: "old_password", alias: "旧服", color: "blue", icon: "db" },
    ]),
  });
  const calls = [];
  const invoke = async (command, payload = {}) => {
    calls.push({ command, payload });
    if (command === "update_connection_credentials") return ["new_db"];
    if (command === "select_database") return { tables: [] };
    return [];
  };
  const conn = useConnection(createWorkspaceState(), invoke);
  conn.connections.value = [
    { id: "mysql-1", kind: "mysql", label: "root@127.0.0.1:13306", host: "127.0.0.1", port: "13306", username: "root", connected: true, saved: true },
  ];
  conn.setConnectionAlias("mysql-1", "旧服");
  try {
    conn.openEditConnectionDialog("mysql-1");
    assert.equal(conn.connDialog.open, true);
    assert.equal(conn.connDialog.mode, "edit");
    assert.equal(conn.connDialog.reconnectConnectionId, "mysql-1");
    assert.equal(conn.connDialog.host, "127.0.0.1");
    assert.equal(conn.connDialog.password, "old_password");
    assert.equal(conn.connDialog.reconnectAlias, "旧服");

    conn.connDialog.host = "127.0.0.2";
    conn.connDialog.port = "13307";
    conn.connDialog.username = "admin";
    conn.connDialog.password = "new_password";
    conn.connDialog.reconnectAlias = "新服";
    await conn.submitConnDialog();

    assert.equal(calls.some((c) => c.command === "add_connection"), false, "updates runtime connection in place without duplicating");
    assert.equal(calls.some((c) => c.command === "update_connection_credentials" && c.payload.connectionId === "mysql-1"), true);
    assert.deepEqual(conn.connections.value.map((item) => item.id), ["mysql-1"]);
    const saved = JSON.parse(store.dbscout_connections);
    assert.equal(saved.length, 1);
    assert.equal(saved[0].host, "127.0.0.2");
    assert.equal(saved[0].port, "13307");
    assert.equal(saved[0].username, "admin");
    assert.equal(saved[0].password, "new_password");
    assert.equal(saved[0].alias, "新服");
  } finally {
    conn.dispose();
  }
});

test("submitConnDialog retries add_connection on transient LAN error and fails immediately on auth errors", async () => {
  installLocalStorage();
  let transientAttempts = 0;
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "add_connection") {
      transientAttempts += 1;
      if (transientAttempts < 3) throw new Error("No route to host (os error 65)");
      return [];
    }
    if (command === "list_connections") {
      return [{ id: "redis-1", kind: "redis", label: "192.168.1.243:7701", host: "192.168.1.243", port: 7701, connected: true }];
    }
    return [];
  });
  try {
    conn.connDialog.kind = "redis";
    conn.connDialog.redisMode = "cluster";
    conn.connDialog.host = "192.168.1.243";
    conn.connDialog.port = "7701";
    conn.connDialog.password = "secret";
    await conn.submitConnDialog();
    assert.equal(transientAttempts, 3);
    assert.equal(conn.connDialog.open, false);
    assert.equal(conn.connDialog.error, "");
  } finally {
    conn.dispose();
  }

  let authAttempts = 0;
  const authConn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "add_connection") {
      authAttempts += 1;
      throw new Error("WRONGPASS invalid username-password pair");
    }
    return [];
  });
  try {
    authConn.connDialog.kind = "redis";
    authConn.connDialog.redisMode = "cluster";
    authConn.connDialog.host = "192.168.1.243";
    authConn.connDialog.port = "7701";
    authConn.connDialog.password = "wrong";
    await authConn.submitConnDialog();
    assert.equal(authAttempts, 1);
    assert.equal(authConn.connDialog.error, "认证失败：用户名或密码错误");
  } finally {
    authConn.dispose();
  }
});

test("submitConnDialog retries update_connection_credentials on transient LAN error", async () => {
  installLocalStorage({
    dbscout_connections: JSON.stringify([
      { kind: "redis", host: "192.168.1.243", port: "7701", username: "", password: "old", redisMode: "cluster" },
    ]),
  });
  let attempts = 0;
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "update_connection_credentials") {
      attempts += 1;
      if (attempts < 3) throw new Error("No route to host (os error 65)");
      return [];
    }
    return [];
  });
  conn.connections.value = [
    { id: "redis-1", kind: "redis", label: "192.168.1.243:7701", host: "192.168.1.243", port: "7701", username: "", connected: true, saved: true },
  ];
  try {
    conn.openEditConnectionDialog("redis-1");
    conn.connDialog.password = "new";
    await conn.submitConnDialog();
    assert.equal(attempts, 3);
    assert.equal(conn.connDialog.open, false);
    assert.equal(conn.connDialog.error, "");
  } finally {
    conn.dispose();
  }
});

test("testConnDialog retries test_connection on transient LAN error and fails immediately on auth errors", async () => {
  let transientAttempts = 0;
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "test_connection") {
      transientAttempts += 1;
      if (transientAttempts < 3) throw new Error("No route to host (os error 65)");
    }
    return [];
  });
  try {
    conn.connDialog.kind = "redis";
    conn.connDialog.redisMode = "cluster";
    conn.connDialog.host = "192.168.1.243";
    conn.connDialog.port = "7701";
    conn.connDialog.password = "secret";
    await conn.testConnDialog();
    assert.equal(transientAttempts, 3);
    assert.equal(conn.connDialog.testPassed, true);
    assert.equal(conn.connDialog.error, "");
  } finally {
    conn.dispose();
  }

  let authAttempts = 0;
  const authConn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "test_connection") {
      authAttempts += 1;
      throw new Error("WRONGPASS invalid password");
    }
    return [];
  });
  try {
    authConn.connDialog.kind = "redis";
    authConn.connDialog.redisMode = "cluster";
    authConn.connDialog.host = "192.168.1.243";
    authConn.connDialog.port = "7701";
    authConn.connDialog.password = "wrong";
    await authConn.testConnDialog();
    assert.equal(authAttempts, 1);
    assert.equal(authConn.connDialog.testPassed, false);
    assert.equal(authConn.connDialog.error, "认证失败：用户名或密码错误");
  } finally {
    authConn.dispose();
  }
});

test("openConnection retries open_connection on transient LAN error", async () => {
  installLocalStorage();
  let attempts = 0;
  const conn = useConnection(createWorkspaceState(), async (command) => {
    if (command === "open_connection") {
      attempts += 1;
      if (attempts < 3) throw new Error("No route to host (os error 65)");
      return ["app_db"];
    }
    return [];
  });
  conn.connections.value = [
    { id: "mysql-1", kind: "mysql", label: "MySQL 1", host: "192.168.1.243", port: 3306, username: "root", connected: false, closed: true },
  ];
  try {
    const result = await conn.openConnection("mysql-1");
    assert.equal(attempts, 3);
    assert.equal(result.ok, true);
    assert.equal(conn.connections.value[0].connected, true);
    assert.equal(conn.connections.value[0].closed, false);
  } finally {
    conn.dispose();
  }
});

test("loadTables refreshes unselected target cache without disturbing current database and invalidateDatabaseSchemas bumps schema requests", async () => {
  installLocalStorage();
  const workspace = createWorkspaceState();
  let schemaCalls = 0;
  const conn = useConnection(workspace, async (command, payload = {}) => {
    if (command === "select_database") {
      return { tables: [{ table_name: "source_tbl" }] };
    }
    if (command === "list_tables") {
      return payload.database === "other_db"
        ? [{ table_name: "fresh_target_tbl" }]
        : [{ table_name: "source_tbl" }];
    }
    if (command === "get_table_schemas") {
      schemaCalls += 1;
      return payload.tableNames.map((table_name) => ({ table_name, columns: [{ column_name: `col_${schemaCalls}` }] }));
    }
    return [];
  });
  try {
    conn.connections.value = [{ id: "mysql-1", kind: "mysql", label: "MySQL 1", connected: true }];
    await conn.selectDatabase({ connectionId: "mysql-1", database: "current_db" });
    assert.deepEqual(tableNames(workspace.tables), ["source_tbl"]);

    const refreshed = await conn.loadTables({ connectionId: "mysql-1", database: "other_db" });
    assert.deepEqual(tableNames(refreshed), ["fresh_target_tbl"]);
    assert.deepEqual(tableNames(conn.getCachedTables("mysql-1", "other_db")), ["fresh_target_tbl"]);
    assert.deepEqual(tableNames(workspace.tables), ["source_tbl"]);

    const stalePromise = conn.ensureTableSchema("fresh_target_tbl", { connectionId: "mysql-1", database: "other_db" });
    conn.invalidateDatabaseSchemas({ connectionId: "mysql-1", database: "other_db" });
    await assert.rejects(() => stalePromise, (error) => error?.code === "SCHEMA_REQUEST_CANCELLED");

    const freshSchema = await conn.ensureTableSchema("fresh_target_tbl", { connectionId: "mysql-1", database: "other_db" });
    assert.equal(freshSchema.columns[0].column_name, "col_2");
  } finally {
    conn.dispose();
  }
});
