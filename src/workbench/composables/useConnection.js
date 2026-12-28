import { computed, customRef, reactive, ref, watch } from "vue";
import { t } from "../i18n/index.js";
import { normalizeTableName } from "../utils/normalize.js";
import { loadWorkspaceSnapshot } from "../utils/workspacePersistence.js";
import { markPerf, measureAsync } from "../utils/performanceMarks.js";
import { filterVisibleConnections } from "../utils/connectionDisplay.js";
import { syncDatabaseHomeTabs } from "../workspaceState.js";
import { useAliases } from "./aliasStore.js";
import { useDatabaseDecorations } from "./databaseDecorationStore.js";
import { useConnectionGroupStore } from "./connectionGroupStore.js";
import { useTableFolderStore } from "./tableFolderStore.js";
import { useSqlQueryDocumentStore } from "./sqlQueryDocumentStore.js";
import { useSchemaMetadata } from "./useSchemaMetadata.js";
import { mergeTableModifiedTimes } from "./tableModifiedTimeRefresh.js";
import {
  CONNECTION_KINDS,
  buildConnectionUrl,
  connectionCapabilities,
  connectionHasCapability,
  connectionKindBadge,
  connectionKindLabel,
  isConnFormComplete,
  isConnTestReady,
  isReadOnlyKind,
  isSupportedConnectionKind,
  isWorkspaceConnectionKind,
  normalizeConnectionKind,
} from "../utils/connectionKinds.js";
import { isPlaceholderConnectionId, savedConnectionKey } from "../utils/connectionIdentity.js";
import {
  applyNavicatExtras,
  buildImportedConnectionRecord,
  hasConnectableCredentials,
  injectPasswordIntoConnectionUrl,
} from "../utils/navicatImport.js";

export { normalizeAliasInput, resolveDatabaseAlias, resolveConnectionAlias } from "./aliasStore.js";
export {
  CONNECTION_KINDS,
  buildConnectionUrl,
  connectionCapabilities,
  connectionHasCapability,
  connectionKindBadge,
  connectionKindLabel,
  isConnFormComplete,
  isConnTestReady,
  isReadOnlyKind,
  isSupportedConnectionKind,
  normalizeConnectionKind,
};

const SAVED_CONNECTIONS_KEY = "dbscout_connections";
const CONNECTION_ORDER_KEY = "dbscout_connection_order";
const DATABASE_ORDER_KEY = "dbscout_database_order";
// Per-saved-connection cached database lists (keyed by savedConnectionKey) so
// restarts show known databases immediately while live refreshes run in background.
const CACHED_DATABASES_KEY = "dbscout_cached_databases";
// Saved connections the user closed, by savedConnectionKey: they are not
// connected at startup until the user opens them again.
const CLOSED_CONNECTIONS_KEY = "dbscout_closed_connections";
const SCHEMA_LOAD_BATCH_SIZE = 80;
const CONNECTION_TEST_TIMEOUT_MS = 4000;
const OPS_CONNECTION_TEST_TIMEOUT_MS = 12000;
const STARTUP_RESTORE_CONCURRENCY = 6;
// Status writes kept until the notice watcher drains them after each task.
const STATUS_JOURNAL_LIMIT = 20;

// How a request to change the selected source ended. `superseded` means a
// newer request took over while this one waited: the source is no longer this
// request's to touch, so its caller must not finish the switch by itself.
export const SOURCE_SELECTION = Object.freeze({
  selected: "selected",
  superseded: "superseded",
  failed: "failed",
});

function readSavedConnections() {
  try {
    const parsed = JSON.parse(localStorage.getItem(SAVED_CONNECTIONS_KEY) || "[]");
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function readJsonStorage(key, fallback) {
  try {
    const parsed = JSON.parse(localStorage.getItem(key) || "null");
    return parsed == null ? fallback : parsed;
  } catch {
    return fallback;
  }
}

function writeJsonStorage(key, value) {
  localStorage.setItem(key, JSON.stringify(value));
}

function applyStoredOrder(items, order, identity) {
  const byId = new Map(items.map((item) => [identity(item), item]));
  const ordered = [];
  for (const id of Array.isArray(order) ? order : []) {
    if (!byId.has(id)) continue;
    ordered.push(byId.get(id));
    byId.delete(id);
  }
  return [...ordered, ...byId.values()];
}

function moveItem(items, sourceId, targetId, identity, position = "before") {
  if (!sourceId || !targetId || sourceId === targetId) return items;
  const next = [...items];
  const sourceIndex = next.findIndex((item) => identity(item) === sourceId);
  if (sourceIndex < 0) return items;
  const [source] = next.splice(sourceIndex, 1);
  const targetIndex = next.findIndex((item) => identity(item) === targetId);
  if (targetIndex < 0) return items;
  const insertIndex = position === "after" ? targetIndex + 1 : targetIndex;
  next.splice(insertIndex, 0, source);
  return next;
}

function readClosedConnectionKeys() {
  const stored = readJsonStorage(CLOSED_CONNECTIONS_KEY, []);
  return new Set((Array.isArray(stored) ? stored : []).map(String).filter(Boolean));
}

function readCachedDatabasesMap() {
  const stored = readJsonStorage(CACHED_DATABASES_KEY, {});
  return stored && typeof stored === "object" && !Array.isArray(stored) ? stored : {};
}

function getPersistedDatabases(connection, runtimeId = "") {
  if (connection?.saved || (connection?.host && connection.host !== "configured")) {
    const key = savedConnectionKey(connection);
    const cached = readCachedDatabasesMap()[key];
    if (Array.isArray(cached) && cached.length > 0) {
      return cached.map(String).filter(Boolean);
    }
  }
  if (runtimeId && !isPlaceholderConnectionId(runtimeId)) {
    const orderMap = readJsonStorage(DATABASE_ORDER_KEY, {});
    const ordered = orderMap[databaseOrderKey(runtimeId)];
    if (Array.isArray(ordered) && ordered.length > 0) {
      return ordered.map(String).filter(Boolean);
    }
  }
  return [];
}

function rememberPersistedDatabases(connection, list) {
  if (!connection || !Array.isArray(list)) return;
  if (!connection.saved && (!connection.host || connection.host === "configured")) return;
  const key = savedConnectionKey(connection);
  if (!key) return;
  const normalized = list.map(String).filter(Boolean);
  const map = readCachedDatabasesMap();
  const previous = Array.isArray(map[key]) ? map[key] : null;
  if (
    previous
    && previous.length === normalized.length
    && previous.every((item, index) => item === normalized[index])
  ) {
    return;
  }
  map[key] = normalized;
  writeJsonStorage(CACHED_DATABASES_KEY, map);
}

function forgetPersistedDatabases(connection) {
  if (!connection) return;
  const key = savedConnectionKey(connection);
  if (!key) return;
  const map = readCachedDatabasesMap();
  if (!Object.hasOwn(map, key)) return;
  delete map[key];
  writeJsonStorage(CACHED_DATABASES_KEY, map);
}

// Strict classification of genuine authentication/credential errors so timeouts,
// pool contention, and transient network failures NEVER open the password dialog.
export function isAuthenticationError(error) {
  const message = String(error?.message || error || "").trim();
  if (!message) return false;
  const lower = message.toLowerCase();
  if (
    /timed?\s*out|timeout|连接超时|connection refused|actively refused|no route to host|network is unreachable|host is unreachable|operation not permitted|broken pipe|connection reset|pool timed out|server selection|unknown host|failed to lookup|name or service not known|连接不存在|连接资源已关闭/i.test(lower)
  ) {
    return false;
  }
  return (
    /access denied|authentication|auth failed|bad auth|unauthorized|invalid credentials|missing password|wrong password|using password|认证失败|用户名或密码错误|请输入密码|需要密码|密码错误/.test(lower)
    || /\b(401|403|1045|1044|1698)\b/.test(lower)
    || /code:\s*516\b/.test(lower)
  );
}

function urlHasEmbeddedPassword(rawUrl) {
  const text = String(rawUrl || "").trim();
  if (!text) return false;
  try {
    const parsed = new URL(text);
    return Boolean(parsed.password);
  } catch {
    return false;
  }
}

function hasSavedCredentials(saved) {
  if (!saved) return false;
  const kind = normalizeConnectionKind(saved.kind, saved.url);
  if (
    kind === CONNECTION_KINDS.mongodb.kind
    || kind === CONNECTION_KINDS.clickhouse.kind
    || kind === CONNECTION_KINDS.redis.kind
  ) {
    return true;
  }
  if (kind === CONNECTION_KINDS.ssh.kind) {
    return Boolean(
      String(saved.password ?? "").length > 0
      || String(saved.sshPrivateKey ?? "").trim().length > 0
      || urlHasEmbeddedPassword(saved.url),
    );
  }
  return Boolean(String(saved.password ?? "").length > 0 || urlHasEmbeddedPassword(saved.url));
}

async function runWithBoundedConcurrency(items, limit, worker) {
  const list = Array.isArray(items) ? items : [];
  if (!list.length) return [];
  const results = new Array(list.length);
  let cursor = 0;
  const workerCount = Math.min(Math.max(1, Number(limit) || 1), list.length);
  const runners = Array.from({ length: workerCount }, async () => {
    while (cursor < list.length) {
      const index = cursor;
      cursor += 1;
      results[index] = await worker(list[index], index);
    }
  });
  await Promise.all(runners);
  return results;
}

function rememberConnectionClosed(connection, closed) {
  if (!connection?.saved) return;
  const key = savedConnectionKey(connection);
  const keys = readClosedConnectionKeys();
  if (closed === keys.has(key)) return;
  if (closed) keys.add(key);
  else keys.delete(key);
  writeJsonStorage(CLOSED_CONNECTIONS_KEY, [...keys]);
}

// Saving a connection again (after an edit, a new password or an import) keeps
// its place in the list and the runtime id it was given, so the settings keyed
// by that id stay with it. `replaces` is its saved identity before an edit.
function writeSavedConnection(connection, { replaces = null } = {}) {
  const next = { ...connection, host: String(connection.host || "").trim(), port: String(connection.port || "").trim() };
  const replacedKey = savedConnectionKey(replaces || next);
  const keys = new Set([savedConnectionKey(next), replacedKey]);
  const existing = readSavedConnections();
  const previous = existing.find((item) => savedConnectionKey(item) === replacedKey)
    || existing.find((item) => keys.has(savedConnectionKey(item)));
  if (previous?.connectionId) next.connectionId = previous.connectionId;
  const list = [];
  let placed = false;
  for (const item of existing) {
    if (!keys.has(savedConnectionKey(item))) list.push(item);
    else if (!placed) {
      list.push(next);
      placed = true;
    }
  }
  if (!placed) list.push(next);
  localStorage.setItem(SAVED_CONNECTIONS_KEY, JSON.stringify(list));
}

// Records the runtime id each saved connection was registered under, so the
// next start can hand it back. `keep` leaves an id it already has untouched.
function rememberSavedConnectionIds(assignments, { keep = false } = {}) {
  const idsByKey = new Map();
  for (const [savedConn, connectionId] of assignments) {
    const id = String(connectionId || "");
    if (id && !isPlaceholderConnectionId(id)) idsByKey.set(savedConnectionKey(savedConn), id);
  }
  if (!idsByKey.size) return;
  let changed = false;
  const next = readSavedConnections().map((item) => {
    const id = idsByKey.get(savedConnectionKey(item));
    if (!id || item.connectionId === id || (keep && item.connectionId)) return item;
    changed = true;
    return { ...item, connectionId: id };
  });
  if (changed) writeJsonStorage(SAVED_CONNECTIONS_KEY, next);
}

function removeSavedConnection(connection) {
  const next = readSavedConnections().filter((item) => !savedConnectionMatches(connection, item) && savedConnectionKey(item) !== savedConnectionKey(connection));
  writeJsonStorage(SAVED_CONNECTIONS_KEY, next);
}

function savedConnectionMatches(connection, saved) {
  if (!connection?.host || connection.host === "configured") return false;
  return savedConnectionKey(connection) === savedConnectionKey(saved);
}

function applySavedMetadata(connection, saved) {
  const kind = normalizeConnectionKind(saved.kind || connection.kind);
  const defaultUser = CONNECTION_KINDS[kind].defaultUser;
  connection.kind = kind;
  connection.readOnly = Boolean(saved.readOnly ?? connection.readOnly ?? isReadOnlyKind(kind));
  const username = saved.username || defaultUser;
  connection.label = saved.label || (username ? `${username}@${saved.host}:${saved.port}` : `${saved.host}:${saved.port}`);
  connection.host = saved.host;
  connection.port = saved.port;
  connection.username = username;
  connection.url = saved.url || connection.url;
  if (kind === CONNECTION_KINDS.redis.kind) {
    connection.redisMode = saved.redisMode === "single" ? "single" : "cluster";
  }
  if (kind === CONNECTION_KINDS.ssh.kind) {
    connection.sshAuthType = saved.sshAuthType === "privateKey" ? "privateKey" : "password";
    connection.sshCharset = saved.sshCharset === "gbk" ? "gbk" : "utf8";
  }
  connection.saved = true;
  return connection;
}

function sameSource(leftConnectionId, leftDatabase, rightConnectionId, rightDatabase) {
  return String(leftConnectionId || "") === String(rightConnectionId || "") && String(leftDatabase || "") === String(rightDatabase || "");
}

function databaseOrderKey(connectionId) {
  return String(connectionId || "default");
}

function schemaPlaceholder(table, connectionId, database, readOnly = false) {
  const columns = Array.isArray(table?.columns) ? table.columns : [];
  return {
    ...table,
    table_name: table?.table_name || table?.tableName || "",
    table_comment: table?.table_comment || table?.tableComment || "",
    connectionId: connectionId || "",
    database: database || "",
    readOnly: Boolean(readOnly || table?.readOnly),
    column_count: table?.column_count ?? table?.columnCount ?? null,
    columnCount: table?.columnCount ?? table?.column_count ?? null,
    schemaLoaded: columns.length > 0 || table?.schemaLoaded === true,
    columns,
  };
}

function sourcedSchema(schema, connectionId, database, readOnly = false, tableMetadata = null, force = false) {
  const columnCount = Array.isArray(schema?.columns) ? schema.columns.length : (schema?.columnCount ?? schema?.column_count ?? null);
  // The table list is live; ordinary schema reads may still come from cache.
  const schemaComment = schema?.table_comment ?? schema?.tableComment;
  const tableComment = tableMetadata?.table_comment ?? tableMetadata?.tableComment;
  const comment = (force ? schemaComment ?? tableComment : tableComment ?? schemaComment) ?? "";
  return {
    ...(tableMetadata || {}),
    ...schema,
    table_comment: comment,
    tableComment: comment,
    connectionId: connectionId || "",
    database: database || "",
    readOnly: Boolean(readOnly || schema?.readOnly),
    column_count: columnCount,
    columnCount,
    schemaLoaded: true,
  };
}

function buildOpsConnectionOptions(kind, source) {
  const normalizedKind = normalizeConnectionKind(kind, source?.url);
  if (normalizedKind === CONNECTION_KINDS.redis.kind) {
    return {
      redisMode: source?.redisMode === "single" ? "single" : "cluster",
    };
  }
  if (normalizedKind === CONNECTION_KINDS.ssh.kind) {
    const authType = source?.sshAuthType === "privateKey" ? "privateKey" : "password";
    return {
      sshAuthType: authType,
      sshPrivateKey: authType === "privateKey" ? String(source?.sshPrivateKey || "") : undefined,
      sshPassphrase: authType === "privateKey" && source?.sshPassphrase
        ? String(source.sshPassphrase)
        : undefined,
      sshCharset: source?.sshCharset === "gbk" ? "gbk" : "utf8",
    };
  }
  return undefined;
}

function withConnectionTestTimeout(promise, timeoutMs = CONNECTION_TEST_TIMEOUT_MS) {
  let timer = null;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(
      () => reject(new Error("连接超时：请检查网络或防火墙设置")),
      timeoutMs,
    );
  });
  return Promise.race([promise, timeout]).finally(() => {
    if (timer) clearTimeout(timer);
  });
}

function formatConnectionTestError(error) {
  const message = String(error?.message || error || "").trim();
  if (!message) return "连接测试失败：请检查连接参数后重试";
  if (/^认证失败|^权限不足|^无法连接|^连接超时|^无法解析|^数据库不存在|^安全连接失败|^连接失败|^连接测试失败|^该实例|^私钥|^SSH/.test(message)) {
    return message;
  }
  if (/command\s+test_connection\s+not\s+found/i.test(message)) {
    return "测试连接功能不可用，请重启应用后重试";
  }
  const lower = message.toLowerCase();
  if (lower.includes("cluster support disabled")) {
    return "该 Redis 实例未开启 Cluster 集群模式，请切换为单机 Single";
  }
  if (lower.includes("decrypt") || lower.includes("passphrase")) {
    return "私钥解密失败：请检查私钥或口令是否正确";
  }
  if (lower.includes("publickey") || lower.includes("私钥")) {
    return "认证失败：用户名、密码或私钥错误";
  }
  if (
    lower.includes("access denied")
    || lower.includes("authentication")
    || lower.includes("wrongpass")
    || lower.includes("noauth")
    || lower.includes("invalid password")
  ) {
    return "认证失败：用户名或密码错误";
  }
  if (lower.includes("connection refused") || lower.includes("failed to connect")) {
    return "无法连接到服务器：请检查主机和端口是否正确";
  }
  if (lower.includes("timeout") || lower.includes("timed out")) {
    return "连接超时：请检查网络或防火墙设置";
  }
  if (lower.includes("unknown host") || lower.includes("dns")) {
    return "无法解析主机名：请检查主机地址是否正确";
  }
  if (lower.includes("401") || lower.includes("403") || lower.includes("unauthorized")) {
    return "认证失败：用户名或密码错误";
  }
  return message;
}

// Drivers word a failure their own way ("pool timed out while waiting for an
// open connection") and Windows words socket errors in the system language,
// so the socket error code is read as well. Unrecognised messages stay as
// they are.
const CONNECTION_ERROR_MEANINGS = [
  [/wrongpass|noauth|invalid password|access denied|authentication failed|auth failed|bad auth|unauthorized|\b(401|403|1045|1698)\b/, "认证失败：用户名或密码错误"],
  [/connection refused|actively refused|os error (10061|111|61)\b/, "无法连接到服务器：请检查主机和端口是否正确"],
  [/no route to host|host is unreachable|network is unreachable|os error (10065|10051|113|101|65|51)\b/, "无法连接到服务器：请检查网络是否可达"],
  [/unknown host|failed to lookup|name or service not known|nodename nor servname|no such host|os error (11001|11004)\b/, "无法解析主机名：请检查主机地址是否正确"],
  [/timed?\s*out|timeout|os error (10060|110|60)\b/, "连接超时：请检查网络或防火墙设置"],
];

export function describeConnectionError(error, fallback = "无法连接服务器") {
  const message = String(error?.message || error || "").trim();
  if (!message) return fallback;
  if (/^(认证失败|权限不足|无法连接|连接超时|无法解析|数据库不存在|安全连接失败|连接失败|连接测试失败|需重新输入密码)/.test(message)) return message;
  const lower = message.toLowerCase();
  return CONNECTION_ERROR_MEANINGS.find(([pattern]) => pattern.test(lower))?.[1] || message;
}

async function invokeWithTransientLanRetry(invokeWorkbench, command, payload) {
  const retryDelays = [250, 750];
  for (let attempt = 0; ; attempt += 1) {
    try {
      return await invokeWorkbench(command, payload);
    } catch (error) {
      // macOS can briefly reject LAN routes while registering a cold app launch.
      const message = String(error?.message || error || "");
      if (attempt >= retryDelays.length || !/no route to host|network is unreachable|host is unreachable|operation not permitted|os error (10065|10051|113|101|65|51)\b/i.test(message)) throw error;
      await new Promise((resolve) => setTimeout(resolve, retryDelays[attempt]));
    }
  }
}

async function restoreRuntimeConnection(invokeWorkbench, payload) {
  return invokeWithTransientLanRetry(invokeWorkbench, "restore_connection", payload);
}

async function openRuntimeConnection(invokeWorkbench, payload) {
  return invokeWithTransientLanRetry(invokeWorkbench, "open_connection", payload);
}


export function useConnection(
  workspace,
  invokeWorkbench,
  {
    schemaMetadata: providedSchemaMetadata = null,
    connectionGroups: providedConnectionGroups = null,
    tableFolders: providedTableFolders = null,
    sqlDocuments: providedSqlDocuments = null,
  } = {},
) {
  // A forced read follows a schema edit. Older background/jump reads must
  // neither publish their old comments nor return them to their callers.
  const schemaRefreshes = new Map();
  let disposed = false;
  const schemaKey = (connectionId, database, tableName) =>
    [connectionId, database, tableName].map((value) => String(value || "").toLowerCase()).join("\u001f");
  const schemaMetadata = providedSchemaMetadata || useSchemaMetadata(invokeWorkbench);
  let activeTableFoldersStore = providedTableFolders;
  let activeSqlDocumentsStore = providedSqlDocuments;
  const connections = ref([]);
  const visibleConnections = computed(() => filterVisibleConnections(connections.value));
  const databases = ref([]);
  const aliases = useAliases();
  const databaseDecorations = useDatabaseDecorations();
  const {
    databaseAliases,
    connectionAliases,
    getDatabaseAlias,
    databaseLabel,
    setDatabaseAlias,
    getConnectionAlias,
    connectionLabel,
    setConnectionAlias,
  } = aliases;
  const selectedConnectionId = ref("");
  const selectedDatabase = ref("");
  const connDialog = reactive({
    open: false,
    mode: "add",
    kind: CONNECTION_KINDS.mysql.kind,
    host: "127.0.0.1",
    port: CONNECTION_KINDS.mysql.defaultPort,
    username: CONNECTION_KINDS.mysql.defaultUser,
    password: "",
    redisMode: "cluster",
    sshAuthType: "password",
    sshPrivateKey: "",
    sshPassphrase: "",
    sshCharset: "utf8",
    importedDatabase: "",
    reconnectPlaceholderId: "",
    reconnectConnectionId: "",
    reconnectAlias: "",
    reconnectUrl: "",
    editOriginalIdentity: null,
    error: "",
    testPassed: false,
  });
  const busy = ref(false);
  const connTestBusy = ref(false);
  let connTestSuccessTimer = null;
  // 结构化错误标志：与 statusText 配合使用。调用 setStatus(text, { error: true })
  // 时置为 true，成功/中性消息置为 false。比纯正则判断更可靠，逐步替换历史赋值点。
  const statusError = ref(false);
  // Revision at which setStatus() last flagged an error. Direct statusText
  // assignments leave statusError untouched, so the flag only describes the
  // message written by that same setStatus() call.
  const statusErrorRevision = ref(-1);
  // Every assignment is journaled and bumps statusRevision, even when the text
  // is unchanged, so a repeated failure is announced again and a message
  // overwritten within the same tick is not lost. Consumers drain the journal.
  const statusRevision = ref(0);
  const statusJournal = [];
  const statusText = customRef((track, trigger) => {
    let value = "";
    return {
      get() {
        track();
        return value;
      },
      set(next) {
        value = next ?? "";
        statusRevision.value += 1;
        statusJournal.push({
          text: value,
          explicitError: statusError.value && statusErrorRevision.value === statusRevision.value,
        });
        if (statusJournal.length > STATUS_JOURNAL_LIMIT) statusJournal.splice(0, statusJournal.length - STATUS_JOURNAL_LIMIT);
        trigger();
      },
    };
  });

  function drainStatusJournal() {
    return statusJournal.splice(0);
  }
  let tableLoadToken = 0;
  let connectionSelectionToken = 0;
  const savedRestoreRequests = new Map();
  const inFlightOpenRequests = new Map();
  let reconcileChain = Promise.resolve();
  // Database lists returned by restore_connection/open_connection during startup, by runtime id.
  const restoredDatabaseLists = new Map();

  // 统一状态写入入口：同时设置文案与错误标志。鼓励新代码用这个替代直接赋值。
  function setStatus(text, { error = false } = {}) {
    // Flags first: synchronous observers of statusText then see a consistent pair.
    statusError.value = Boolean(error);
    statusErrorRevision.value = error ? statusRevision.value + 1 : -1;
    statusText.value = text ?? "";
  }

  function applyConnectionOrder(list) {
    return applyStoredOrder(list, readJsonStorage(CONNECTION_ORDER_KEY, []), (connection) => connection.id);
  }

  function applyDatabaseOrder(connectionId, list) {
    const orderMap = readJsonStorage(DATABASE_ORDER_KEY, {});
    return applyStoredOrder(list, orderMap[databaseOrderKey(connectionId)] || [], (database) => database);
  }

  function reorderConnections(sourceId, targetId, { position = "before" } = {}) {
    connections.value = moveItem(connections.value, sourceId, targetId, (connection) => connection.id, position);
    writeJsonStorage(CONNECTION_ORDER_KEY, connections.value.map((connection) => connection.id));
  }

  function reorderDatabases(sourceDatabase, targetDatabase, { connectionId = selectedConnectionId.value, position = "before" } = {}) {
    const resolvedId = String(connectionId || selectedConnectionId.value || "");
    const isSelectedConn = resolvedId === String(selectedConnectionId.value || "");
    const baseList = isSelectedConn && databases.value.length > 0
      ? databases.value
      : (databasesByConnection[resolvedId] || databases.value);
    const nextList = moveItem(baseList, sourceDatabase, targetDatabase, (database) => database, position);
    if (isSelectedConn) {
      databases.value = nextList;
    }
    if (resolvedId) databasesByConnection[resolvedId] = [...nextList];
    const orderMap = readJsonStorage(DATABASE_ORDER_KEY, {});
    orderMap[databaseOrderKey(resolvedId)] = [...nextList];
    writeJsonStorage(DATABASE_ORDER_KEY, orderMap);
  }

  function pruneStoredDatabaseOrder(connectionId, databaseNames) {
    const orderMap = readJsonStorage(DATABASE_ORDER_KEY, {});
    const key = databaseOrderKey(connectionId);
    const allowed = new Set(databaseNames);
    if (!Array.isArray(orderMap[key])) return;
    orderMap[key] = orderMap[key].filter((name) => allowed.has(name));
    writeJsonStorage(DATABASE_ORDER_KEY, orderMap);
  }

  async function refreshDatabases({ connectionId } = {}) {
    const resolvedConnectionId = String(connectionId || selectedConnectionId.value || "").trim();
    if (!resolvedConnectionId) return [];
    const connection = connectionById(resolvedConnectionId);
    if (connection?.saved && !connection.connected) {
      await selectConnection(resolvedConnectionId);
      if (connDialog.open || !connectionById(selectedConnectionId.value)?.connected) return [];
      return [...databases.value];
    }
    const dbList = await measureAsync(
      "database.list",
      () => invokeWorkbench("list_databases", { connectionId: resolvedConnectionId }),
      { connectionId: resolvedConnectionId },
    );
    const ordered = applyDatabaseOrder(resolvedConnectionId, Array.isArray(dbList) ? dbList : []);
    databases.value = ordered;
    databasesByConnection[resolvedConnectionId] = ordered;
    rememberPersistedDatabases(connection, ordered);
    delete databaseFetchErrors[resolvedConnectionId];
    pruneStoredDatabaseOrder(resolvedConnectionId, ordered);
    aliases.pruneDatabaseAliases(resolvedConnectionId, ordered);
    databaseDecorations.pruneDatabaseDecorations(resolvedConnectionId, ordered);
    markPerf("database.refreshed", { connectionId: resolvedConnectionId, count: ordered.length });

    if (selectedConnectionId.value === resolvedConnectionId && selectedDatabase.value && !ordered.includes(selectedDatabase.value)) {
      const nextDatabase = ordered[0] || "";
      if (nextDatabase) {
        await selectDatabase({ connectionId: resolvedConnectionId, database: nextDatabase });
      } else {
        selectedDatabase.value = "";
        workspace.connectionId = resolvedConnectionId;
        workspace.database = "";
        workspace.tables = [];
        workspace.schema = [];
        statusText.value = "当前连接下没有可用数据库";
      }
    }

    return ordered;
  }

  // ── 跨连接数据库缓存（供 Ctrl+P 浮层「连接 → 库」级联使用）──────────────
  // databases.value 只承载当前连接的库列表；这里另立一份按 connectionId 索引的
  // 缓存，供浮层在不停留切换连接的前提下预览/切换其它连接的库。
  const databasesByConnection = reactive({});
  // 失败连接的错误信息：{ [connectionId]: { message, needsReconnect } }
  // needsReconnect=true 表示该连接是未恢复的 saved 连接，需要走 prefillConnDialog。
  const databaseFetchErrors = reactive({});
  // 进行中的请求 token，避免同一连接并发重复拉取，并供侧栏按连接显示加载态。
  const inFlightConnections = new Set();
  const loadingConnectionIds = reactive(new Set());
  const tablesByDatabase = reactive({});

  function sourceCacheKey(connectionId, database) {
    const cid = String(connectionId || "").trim();
    const db = String(database || "").trim().toLowerCase();
    return cid && db ? `${cid}\u001f${db}` : "";
  }

  function rememberCachedTables(connectionId, database, list) {
    const key = sourceCacheKey(connectionId, database);
    if (!key || !Array.isArray(list)) return;
    tablesByDatabase[key] = list;
  }

  function getCachedTables(connectionId, database) {
    const key = sourceCacheKey(connectionId, database);
    return key && Array.isArray(tablesByDatabase[key]) ? tablesByDatabase[key] : [];
  }

  function clearCachedTablesForConnection(connectionId) {
    const prefix = `${String(connectionId || "").trim()}\u001f`;
    if (prefix === "\u001f") return;
    for (const key of Object.keys(tablesByDatabase)) {
      if (key.startsWith(prefix)) delete tablesByDatabase[key];
    }
  }

  watch(
    () => [workspace.connectionId, workspace.database, workspace.tables],
    ([connectionId, database, tables]) => {
      if (connectionId && database && Array.isArray(tables)) {
        rememberCachedTables(connectionId, database, tables);
      }
    },
  );

  async function refreshConnectionDatabasesInBackground(connectionId) {
    const resolvedId = String(connectionId || "").trim();
    if (!resolvedId || isPlaceholderConnectionId(resolvedId)) return;
    if (connectionById(resolvedId)?.closed) return;
    if (inFlightConnections.has(resolvedId)) return;
    inFlightConnections.add(resolvedId);
    try {
      const list = await invokeWorkbench("list_databases", { connectionId: resolvedId });
      if (disposed) return;
      const current = connectionById(resolvedId);
      if (!current || current.closed) return;
      const ordered = applyDatabaseOrder(resolvedId, Array.isArray(list) ? list : []);
      databasesByConnection[resolvedId] = ordered;
      rememberPersistedDatabases(current, ordered);
      if (selectedConnectionId.value === resolvedId) {
        databases.value = ordered;
      }
      delete databaseFetchErrors[resolvedId];
      markPerf("database.refreshed-bg", { connectionId: resolvedId, count: ordered.length });
    } catch (error) {
      // Background refresh must never disconnect a working connection, wipe its
      // cached database list, or pop a password modal on transient failures.
      if (isAuthenticationError(error)) {
        databaseFetchErrors[resolvedId] = {
          message: String(error?.message || error || "认证失败，请重新输入密码"),
          needsReconnect: true,
        };
      }
    } finally {
      inFlightConnections.delete(resolvedId);
    }
  }

  async function fetchDatabasesForConnection(connectionId) {
    const resolvedId = String(connectionId || "").trim();
    if (!resolvedId) return [];
    // Background and bulk listings never open a connection the user closed.
    if (connectionById(resolvedId)?.closed) return [];
    if (inFlightConnections.has(resolvedId)) return databasesByConnection[resolvedId] || [];
    inFlightConnections.add(resolvedId);
    loadingConnectionIds.add(resolvedId);
    try {
      const connection = connections.value.find((item) => item.id === resolvedId);
      let runtimeId = resolvedId;
      // 未连接的 saved 连接：尝试恢复 runtime，仅在确认为认证错误或缺少凭据时标记 needsReconnect。
      if (connection && !connection.connected && connection.saved) {
        const saved = readSavedConnections().find((item) => savedConnectionMatches(connection, item));
        const runtime = !isPlaceholderConnectionId(resolvedId)
          ? await connectRegisteredConnection(connection, saved)
          : (saved ? await ensureSavedConnectionRuntime(saved) : null);
        if (!runtime?.connected) {
          const detail = runtime?.restoreError || connection.restoreError || "";
          const authFailure = isAuthenticationError(detail) || !hasSavedCredentials(saved);
          databaseFetchErrors[resolvedId] = {
            message: authFailure ? "需重新输入密码" : (detail || "无法连接服务器"),
            needsReconnect: authFailure,
          };
          return databasesByConnection[resolvedId] || [];
        }
        runtimeId = runtime.id;
        if (Array.isArray(databasesByConnection[runtimeId]) && databasesByConnection[runtimeId].length > 0) {
          delete databaseFetchErrors[resolvedId];
          delete databaseFetchErrors[runtimeId];
          return databasesByConnection[runtimeId];
        }
      }
      const list = await invokeWorkbench("list_databases", { connectionId: runtimeId });
      const ordered = applyDatabaseOrder(runtimeId, Array.isArray(list) ? list : []);
      databasesByConnection[resolvedId] = ordered;
      if (runtimeId !== resolvedId) databasesByConnection[runtimeId] = ordered;
      rememberPersistedDatabases(connectionById(runtimeId) || connection, ordered);
      delete databaseFetchErrors[resolvedId];
      if (runtimeId !== resolvedId) delete databaseFetchErrors[runtimeId];
      markPerf("database.cached", { connectionId: resolvedId, count: ordered.length });
      return ordered;
    } catch (error) {
      databaseFetchErrors[resolvedId] = {
        message: describeConnectionError(error, "加载失败"),
        needsReconnect: isAuthenticationError(error),
      };
      // Preserve any cached databases rather than blanking the tree on transient errors.
      return databasesByConnection[resolvedId] || [];
    } finally {
      inFlightConnections.delete(resolvedId);
      loadingConnectionIds.delete(resolvedId);
    }
  }

  async function fetchAllConnectionsDatabases() {
    const targets = visibleConnections.value
      .filter((connection) => !connection?.closed)
      .map((connection) => connection?.id)
      .filter(Boolean)
      .filter((id) => !inFlightConnections.has(String(id)));
    if (!targets.length) return;
    await Promise.allSettled(targets.map((id) => fetchDatabasesForConnection(id)));
  }

  function connectionById(connectionId) {
    return connections.value.find((connection) => connection.id === connectionId);
  }

  function isReadOnlyConnection(connectionId) {
    const connection = connectionById(connectionId);
    return Boolean(connection?.readOnly || isReadOnlyKind(connection?.kind));
  }

  function connectionCapability(connectionId, name) {
    const connection = connectionById(connectionId);
    return connectionHasCapability(connection?.kind, name);
  }

  // Startup restores all saved connections immediately into the tree (using
  // zero-network batch registration on real Tauri or immediate placeholders on
  // test mocks), then connects open servers in bounded parallel while keeping
  // deterministic saved-order runtime ids. Startup only waits until the
  // last-used connection is ready; the rest finish concurrently in background.
  let connectionsRestored = Promise.resolve();

  function whenConnectionsRestored() {
    return connectionsRestored;
  }

  function hydrateCachedDatabasesFor(connection) {
    if (!connection?.id || connection.closed) return;
    if (Array.isArray(databasesByConnection[connection.id]) && databasesByConnection[connection.id].length > 0) {
      return;
    }
    const cached = getPersistedDatabases(connection, connection.id);
    if (cached.length > 0) {
      databasesByConnection[connection.id] = applyDatabaseOrder(connection.id, cached);
    }
  }

  function canUseBatchSavedRegistration() {
    return (
      typeof globalThis?.__TAURI_INTERNALS__?.invoke === "function"
      || invokeWorkbench?._supportsBatchRegister === true
    );
  }

  async function tryRegisterSavedConnections(saved, closedKeys) {
    if (!saved.length || !canUseBatchSavedRegistration()) return null;
    const entries = saved.map((savedConn) => {
      const kind = normalizeConnectionKind(savedConn.kind, savedConn.url);
      const url = savedConn.url || buildConnectionUrl({ ...savedConn, kind });
      const options = buildOpsConnectionOptions(kind, savedConn);
      return {
        kind,
        url: String(url || ""),
        closed: closedKeys.has(savedConnectionKey(savedConn)),
        id: savedConn.connectionId || undefined,
        ...(options ? { options } : {}),
      };
    });
    try {
      const ids = await invokeWorkbench("register_saved_connections", { entries });
      if (Array.isArray(ids) && ids.length === saved.length && ids.some(Boolean)) {
        const assigned = ids.map((id) => String(id || ""));
        rememberSavedConnectionIds(saved.map((savedConn, index) => [savedConn, assigned[index]]));
        return assigned;
      }
      return null;
    } catch {
      return null;
    }
  }

  function connectRegisteredConnection(connection, savedConn = null) {
    const id = String(connection?.id || "");
    if (!id || isPlaceholderConnectionId(id)) return Promise.resolve(connection || null);
    if (connection.connected) return Promise.resolve(connection);
    if (inFlightOpenRequests.has(id)) return inFlightOpenRequests.get(id);

    const request = (async () => {
      loadingConnectionIds.add(id);
      try {
        const list = await openRuntimeConnection(invokeWorkbench, { connectionId: id });
        const target = connectionById(id) || connection;
        if (savedConn) applySavedMetadata(target, savedConn);
        target.connected = true;
        target.closed = false;
        delete target.restoreError;
        const ordered = applyDatabaseOrder(id, Array.isArray(list) ? list : []);
        restoredDatabaseLists.set(id, Array.isArray(list) ? list : []);
        databasesByConnection[id] = ordered;
        rememberPersistedDatabases(target, ordered);
        delete databaseFetchErrors[id];
        return target;
      } catch (error) {
        const target = connectionById(id) || connection;
        const message = describeConnectionError(error);
        if (!target.connected) {
          target.restoreError = message;
          databaseFetchErrors[id] = {
            message,
            needsReconnect: isAuthenticationError(error) || (savedConn ? !hasSavedCredentials(savedConn) : false),
          };
        }
        return target;
      } finally {
        loadingConnectionIds.delete(id);
      }
    })().finally(() => inFlightOpenRequests.delete(id));

    inFlightOpenRequests.set(id, request);
    return request;
  }

  function prehydrateSavedConnectionsFromStorage(saved, closedKeys) {
    if (!saved.length) return;
    let changed = false;
    for (const savedConn of saved) {
      const key = savedConnectionKey(savedConn);
      const placeholderId = `saved-${key}`;
      const existing = connections.value.find((connection) => (
        connection.id === placeholderId || savedConnectionMatches(connection, savedConn)
      ));
      const closed = closedKeys.has(key);
      if (existing) {
        applySavedMetadata(existing, savedConn);
        if (!existing.connected) existing.closed = closed;
        hydrateCachedDatabasesFor(existing);
      } else {
        const placeholder = upsertSavedConnectionPlaceholder(savedConn, false);
        placeholder.closed = closed;
        hydrateCachedDatabasesFor(placeholder);
        changed = true;
      }
    }
    if (changed) {
      connections.value = applyConnectionOrder(connections.value);
    }
  }

  function restoreRegisteredConnections(saved, assignedIds, closedKeys, { priorityConnectionId = "", readyWhen = () => false } = {}) {
    const byId = new Map(connections.value.map((connection) => [connection.id, connection]));
    const openTargets = [];

    saved.forEach((savedConn, index) => {
      const key = savedConnectionKey(savedConn);
      const placeholderId = `saved-${key}`;
      const closed = closedKeys.has(key);
      const runtimeId = assignedIds[index] || placeholderId;
      const existing = byId.get(runtimeId)
        || [...byId.values()].find((item) => item.id !== placeholderId && savedConnectionMatches(item, savedConn));
      const kind = normalizeConnectionKind(savedConn.kind, savedConn.url);
      const entry = existing || {
        id: runtimeId,
        kind,
        database: savedConn.database || null,
        connected: false,
        closed,
        readOnly: isReadOnlyKind(kind),
      };
      applySavedMetadata(entry, savedConn);
      if (!entry.connected) entry.closed = closed;
      if (runtimeId !== placeholderId) {
        migratePlaceholderAlias(placeholderId, runtimeId, savedConn.alias);
        migratePlaceholderConnectionMetadata(placeholderId, runtimeId);
        replaceConnectionOrderId(placeholderId, runtimeId);
        byId.delete(placeholderId);
      } else if (savedConn.alias && !aliases.getConnectionAlias(entry.id)) {
        aliases.setConnectionAlias(entry.id, savedConn.alias);
      }
      byId.set(entry.id, entry);
      if (!entry.closed) {
        hydrateCachedDatabasesFor(entry);
        if (!entry.connected && !isPlaceholderConnectionId(entry.id)) {
          openTargets.push({ entry, savedConn });
        }
      }
    });

    connections.value = applyConnectionOrder([...byId.values()]);

    if (priorityConnectionId) {
      const idx = openTargets.findIndex((item) => item.entry.id === priorityConnectionId);
      if (idx > 0) {
        const [priority] = openTargets.splice(idx, 1);
        openTargets.unshift(priority);
      }
    }

    let readyResolved = false;
    let resolveReady;
    const readyPromise = new Promise((resolve) => { resolveReady = resolve; });
    const checkReady = () => {
      if (!readyResolved && readyWhen()) {
        readyResolved = true;
        resolveReady();
      }
    };
    checkReady();

    const allDone = runWithBoundedConcurrency(
      openTargets,
      STARTUP_RESTORE_CONCURRENCY,
      async ({ entry, savedConn }) => {
        await connectRegisteredConnection(entry, savedConn);
        checkReady();
      },
    ).then(() => {
      restoredDatabaseLists.clear();
      connections.value = applyConnectionOrder(connections.value);
      markPerf("connection.all-restored", { count: connections.value.length });
      if (!readyResolved) {
        readyResolved = true;
        resolveReady();
      }
    });

    connectionsRestored = allDone;
    return readyPromise;
  }

  async function restoreDisconnectedSavedConnections({ targetConnectionId = "" } = {}) {
    await connectionsRestored;
    const requestedId = String(targetConnectionId || "").trim();
    if (requestedId && connections.value.some((item) => item.id === requestedId && item.connected)) {
      return true;
    }
    const disconnected = connections.value.filter((item) => item?.saved && !item.connected && !item.closed);
    if (!disconnected.length) return false;
    const saved = readSavedConnections();
    if (!saved.length) return false;

    const registeredDisconnected = disconnected.filter((item) => !isPlaceholderConnectionId(item.id));
    if (registeredDisconnected.length === disconnected.length) {
      const orderedTargets = [...registeredDisconnected];
      if (requestedId) {
        const idx = orderedTargets.findIndex((item) => item.id === requestedId);
        if (idx > 0) {
          const [priority] = orderedTargets.splice(idx, 1);
          orderedTargets.unshift(priority);
        }
      }
      await runWithBoundedConcurrency(orderedTargets, STARTUP_RESTORE_CONCURRENCY, async (connection) => {
        const savedConn = saved.find((item) => savedConnectionMatches(connection, item)) || null;
        await connectRegisteredConnection(connection, savedConn);
      });
      connections.value = applyConnectionOrder(connections.value);
      return requestedId
        ? connections.value.some((item) => item.id === requestedId && item.connected)
        : connections.value.some((item) => item.connected);
    }

    await restoreSavedConnectionsInOrder(saved, {
      readyWhen: () => Boolean(requestedId) && connections.value.some((item) => (
        item.id === requestedId && item.connected
      )),
    });
    connections.value = applyConnectionOrder(connections.value);
    return requestedId
      ? connections.value.some((item) => item.id === requestedId && item.connected)
      : connections.value.some((item) => item.connected);
  }

  function restoreSavedConnectionsInOrder(saved, { readyWhen = () => false } = {}) {
    const closedKeys = readClosedConnectionKeys();
    prehydrateSavedConnectionsFromStorage(saved, closedKeys);

    let readyResolved = false;
    let resolveReady;
    const readyPromise = new Promise((resolve) => { resolveReady = resolve; });
    const checkReady = () => {
      if (!readyResolved && readyWhen()) {
        readyResolved = true;
        resolveReady();
      }
    };
    checkReady();

    // Group contiguous open entries so they connect in parallel while preserving
    // exact register_connection ordering around any closed entries.
    const segments = [];
    for (const savedConn of saved) {
      const closed = closedKeys.has(savedConnectionKey(savedConn));
      if (closed) {
        segments.push({ closed: true, items: [savedConn] });
      } else {
        const last = segments[segments.length - 1];
        if (last && !last.closed) last.items.push(savedConn);
        else segments.push({ closed: false, items: [savedConn] });
      }
    }

    const allDone = (async () => {
      for (const segment of segments) {
        if (segment.closed) {
          await ensureSavedConnectionRuntime(segment.items[0]).catch(() => null);
          checkReady();
        } else {
          await runWithBoundedConcurrency(
            segment.items,
            STARTUP_RESTORE_CONCURRENCY,
            async (savedConn) => {
              await ensureSavedConnectionRuntime(savedConn).catch(() => null);
              checkReady();
            },
          );
        }
      }
    })().then(() => {
      restoredDatabaseLists.clear();
      connections.value = applyConnectionOrder(connections.value);
      markPerf("connection.all-restored", { count: connections.value.length });
      if (!readyResolved) {
        readyResolved = true;
        resolveReady();
      }
    });

    connectionsRestored = allDone;
    return readyPromise;
  }

  async function loadConnections() {
    connections.value = applyConnectionOrder(await measureAsync("connection.list", () => invokeWorkbench("list_connections")));
    const saved = readSavedConnections();
    const closedKeys = readClosedConnectionKeys();
    const snapshot = loadWorkspaceSnapshot();
    const lastUsedConnectionId = String(snapshot?.connectionId || "");
    const readyWhen = () => Boolean(lastUsedConnectionId) && connections.value.some((item) => (
      item.id === lastUsedConnectionId && item.connected
    ));

    const registeredIds = await tryRegisterSavedConnections(saved, closedKeys);
    if (registeredIds) {
      await restoreRegisteredConnections(saved, registeredIds, closedKeys, {
        priorityConnectionId: lastUsedConnectionId,
        readyWhen,
      });
    } else {
      await restoreSavedConnectionsInOrder(saved, { readyWhen });
    }
    connections.value = applyConnectionOrder(connections.value);
    markPerf("connection.loaded", { count: connections.value.length });
    let selectedConnection;

    if (snapshot?.connectionId) {
      const visibleIds = new Set(visibleConnections.value.map((item) => item.id));
      const allowSnapshotId = visibleIds.size === 0 || visibleIds.has(snapshot.connectionId);
      if (allowSnapshotId) {
        selectedConnection =
          connections.value.find((item) => item.id === snapshot.connectionId && item.connected) ||
          connections.value.find((item) => item.id === snapshot.connectionId && !item.closed) ||
          null;
      }
    }
    if (!selectedConnection) {
      selectedConnection = chooseInitialConnection();
    }

    if (!selectedConnection) {
      statusText.value = connections.value.length ? "连接都已关闭，单击连接即可打开" : "请先新建数据库连接";
      return;
    }
    selectedConnectionId.value = selectedConnection.id;
    if (!selectedConnection.connected && selectedConnection.saved) {
      databases.value = [];
      const savedEntry = saved.find((item) => savedConnectionMatches(selectedConnection, item));
      const detail = selectedConnection.restoreError || "";
      const fallbackMsg = isAuthenticationError(detail) || !hasSavedCredentials(savedEntry)
        ? "请重新输入密码以恢复连接"
        : "无法连接服务器，请检查网络或单击重试";
      setStatus(detail || fallbackMsg, { error: true });
      return;
    }
    try {
      // The restore that just connected already read this server's database
      // list; reuse it instead of a second identical round trip.
      const restoredList = restoredDatabaseLists.get(selectedConnection.id);
      restoredDatabaseLists.delete(selectedConnection.id);
      const cachedList = databasesByConnection[selectedConnection.id];
      const hasPreloaded = Array.isArray(restoredList) || (Array.isArray(cachedList) && cachedList.length > 0 && selectedConnection.connected && !selectedConnection.saved);
      databases.value = applyDatabaseOrder(
        selectedConnection.id,
        Array.isArray(restoredList)
          ? restoredList
          : hasPreloaded
            ? cachedList
            : await measureAsync(
              "database.list",
              () => invokeWorkbench("list_databases", { connectionId: selectedConnection.id }),
              { connectionId: selectedConnection.id },
            ),
      );
      databasesByConnection[selectedConnection.id] = databases.value;
      rememberPersistedDatabases(selectedConnection, databases.value);
      markPerf("database.loaded", { connectionId: selectedConnection.id, count: databases.value.length });
    } catch (error) {
      databases.value = [];
      setStatus(`切换连接失败：${String(error)}`, { error: true });
      return;
    }

    let targetDatabase;
    if (snapshot?.database && snapshot.connectionId === selectedConnection.id) {
      const dbExists = databases.value.some(
        (db) => String(db) === String(snapshot.database),
      );
      if (dbExists) targetDatabase = snapshot.database;
    }
    if (!targetDatabase) {
      targetDatabase = selectedConnection.database || databases.value[0] || "";
    }
    if (targetDatabase) await selectDatabase({ connectionId: selectedConnection.id, database: targetDatabase });
    else statusText.value = "请选择数据库";
  }

  function chooseInitialConnection({ excludeId = "" } = {}) {
    const candidates = connections.value.filter((item) => !item.closed && item.id !== excludeId);
    return (
      candidates.find((item) => item.connected && item.host && item.host !== "demo") ||
      candidates.find((item) => item.database) ||
      candidates[0]
    );
  }

  function migratePlaceholderAlias(placeholderId, runtimeId, fallbackAlias = "") {
    if (!runtimeId) return;
    const placeholderAlias = placeholderId ? aliases.getConnectionAlias(placeholderId) : "";
    const existingAlias = aliases.getConnectionAlias(runtimeId);
    const nextAlias = existingAlias || placeholderAlias || String(fallbackAlias || "").trim();
    if (!existingAlias && nextAlias) {
      aliases.setConnectionAlias(runtimeId, nextAlias);
    }
    if (placeholderId && placeholderId !== runtimeId && placeholderAlias) {
      aliases.removeConnectionAliases(placeholderId);
    }
  }

  function migratePlaceholderConnectionMetadata(placeholderId, runtimeId) {
    if (!placeholderId || !runtimeId || placeholderId === runtimeId) return;
    databaseDecorations.migrateConnectionId(placeholderId, runtimeId);
    (activeTableFoldersStore || useTableFolderStore()).migrateConnectionId(placeholderId, runtimeId);
    (activeSqlDocumentsStore || useSqlQueryDocumentStore()).migrateConnectionId(placeholderId, runtimeId);
  }

  function replaceConnectionOrderId(previousId, nextId) {
    if (!previousId || !nextId || previousId === nextId) return;
    const order = readJsonStorage(CONNECTION_ORDER_KEY, []);
    if (!Array.isArray(order) || !order.includes(previousId)) return;
    const nextOrder = [];
    for (const id of order) {
      const mapped = id === previousId ? nextId : id;
      if (!nextOrder.includes(mapped)) nextOrder.push(mapped);
    }
    writeJsonStorage(CONNECTION_ORDER_KEY, nextOrder);
  }

  function runReconcileStep(task) {
    const run = reconcileChain.then(task, task);
    reconcileChain = run.catch(() => null);
    return run;
  }

  async function restoreSavedConnectionRuntime(savedConn) {
    const placeholderId = `saved-${savedConnectionKey(savedConn)}`;
    const existing = connections.value.find((connection) => (
      connection.id !== placeholderId && savedConnectionMatches(connection, savedConn)
    ));
    if (existing?.connected || existing?.closed) {
      applySavedMetadata(existing, savedConn);
      migratePlaceholderAlias(placeholderId, existing.id, savedConn.alias);
      migratePlaceholderConnectionMetadata(placeholderId, existing.id);
      replaceConnectionOrderId(placeholderId, existing.id);
      connections.value = connections.value.filter((connection) => connection.id !== placeholderId);
      return existing;
    }
    const kind = normalizeConnectionKind(savedConn.kind, savedConn.url);
    const url = savedConn.url || buildConnectionUrl({ ...savedConn, kind });
    const closed = readClosedConnectionKeys().has(savedConnectionKey(savedConn));
    if (!url) {
      const placeholder = upsertSavedConnectionPlaceholder(savedConn, false);
      placeholder.closed = closed;
      return closed ? placeholder : null;
    }
    try {
      // A connection the user closed only reserves its id: no network.
      let restoredDatabases = null;
      let registeredId = "";
      const options = buildOpsConnectionOptions(kind, savedConn);
      const reqPayload = options ? { kind, url, options } : { kind, url };
      if (closed) {
        registeredId = String((await invokeWorkbench("register_connection", reqPayload)) || "");
      } else {
        restoredDatabases = await restoreRuntimeConnection(invokeWorkbench, reqPayload);
      }
      return await runReconcileStep(async () => {
        const previousConnections = connections.value;
        const claimedIds = new Set(
          previousConnections
            .filter((connection) => connection.id !== placeholderId && (connection.saved || (connection.host && connection.host !== "configured")))
            .map((connection) => connection.id),
        );
        const merged = mergeConnections(previousConnections, await invokeWorkbench("list_connections"));
        const restored =
          (registeredId ? merged.find((connection) => connection.id === registeredId) : null) ||
          merged.find((connection) => connection.id !== placeholderId && savedConnectionMatches(connection, savedConn)) ||
          merged.find((connection) => (
            !claimedIds.has(connection.id)
            && connection.id !== placeholderId
            && !connection.saved
            && normalizeConnectionKind(connection.kind) === kind
          )) ||
          merged.find((connection) => !claimedIds.has(connection.id) && connection.id !== placeholderId && !connection.saved);
        if (restored) {
          applySavedMetadata(restored, savedConn);
          // Restored without its saved id: a new connection keeps the one it got,
          // but an id the next start can hand back again is not replaced.
          rememberSavedConnectionIds([[savedConn, restored.id]], { keep: true });
          if (Array.isArray(restoredDatabases)) {
            restoredDatabaseLists.set(restored.id, restoredDatabases);
            const ordered = applyDatabaseOrder(restored.id, restoredDatabases);
            databasesByConnection[restored.id] = ordered;
            rememberPersistedDatabases(restored, ordered);
          } else if (Array.isArray(databasesByConnection[placeholderId]) && !Array.isArray(databasesByConnection[restored.id])) {
            databasesByConnection[restored.id] = databasesByConnection[placeholderId];
          }
          if (placeholderId !== restored.id) {
            delete databasesByConnection[placeholderId];
            delete databaseFetchErrors[placeholderId];
          }
          migratePlaceholderAlias(placeholderId, restored.id, savedConn.alias);
          migratePlaceholderConnectionMetadata(placeholderId, restored.id);
          replaceConnectionOrderId(placeholderId, restored.id);
          if (selectedConnectionId.value === placeholderId) {
            selectedConnectionId.value = restored.id;
          }
          restored.connected = !closed;
          restored.closed = closed;
          delete restored.restoreError;
          delete databaseFetchErrors[restored.id];
          connections.value = applyConnectionOrder(merged.filter((connection) => connection.id !== placeholderId));
          return restored;
        }
        connections.value = applyConnectionOrder(merged);
        const placeholder = upsertSavedConnectionPlaceholder(savedConn, !closed);
        placeholder.closed = closed;
        return placeholder;
      });
    } catch (error) {
      const placeholder = upsertSavedConnectionPlaceholder(savedConn, false);
      placeholder.closed = closed;
      if (!closed && !placeholder.connected) {
        placeholder.restoreError = describeConnectionError(error);
      }
      return placeholder;
    }
  }

  function ensureSavedConnectionRuntime(savedConn) {
    const key = savedConnectionKey(savedConn);
    if (savedRestoreRequests.has(key)) return savedRestoreRequests.get(key);
    const request = restoreSavedConnectionRuntime(savedConn)
      .finally(() => savedRestoreRequests.delete(key));
    savedRestoreRequests.set(key, request);
    return request;
  }

  function mergeConnections(previousConnections, nextConnections) {
    const byId = new Map(nextConnections.map((connection) => [connection.id, connection]));
    for (const connection of previousConnections) {
      if (!connection.saved) continue;
      if (byId.has(connection.id)) {
        const next = byId.get(connection.id);
        const nextClosed = Boolean(next.closed);
        // Never downgrade a live connected runtime entry to disconnected from a
        // racing `list_connections` snapshot while its pool is still attaching.
        const nextConnected = nextClosed ? false : Boolean(next.connected || connection.connected);
        Object.assign(next, connection, { connected: nextConnected, closed: nextClosed });
      } else byId.set(connection.id, connection);
    }
    return [...byId.values()];
  }

  function upsertSavedConnectionPlaceholder(savedConn, connected) {
    const id = `saved-${savedConnectionKey(savedConn)}`;
    const existing = connections.value.find((connection) => connection.id === id || savedConnectionMatches(connection, savedConn));
    if (existing && !isPlaceholderConnectionId(existing.id) && existing.connected && !connected) {
      return existing;
    }
    const placeholder = applySavedMetadata(existing || { id, database: savedConn.database || null }, savedConn);
    placeholder.connected = connected;
    if (savedConn.alias && !aliases.getConnectionAlias(placeholder.id)) {
      aliases.setConnectionAlias(placeholder.id, savedConn.alias);
    }
    if (!existing) connections.value.push(placeholder);
    return placeholder;
  }

  async function selectConnection(connectionId, { preferredDatabase = "" } = {}) {
    if (!connectionId) return SOURCE_SELECTION.failed;
    const connection = connections.value.find((item) => item.id === connectionId);
    if (!connection) return SOURCE_SELECTION.failed;
    const selectionToken = ++connectionSelectionToken;
    busy.value = true;
    try {
      let runtimeConnection = connection;
      // Choosing a closed connection is an explicit request to open it.
      let openedDatabases = null;
      if (connection.closed) {
        const opened = await openConnection(connectionId);
        if (!opened.ok) return SOURCE_SELECTION.failed;
        connectionId = opened.connectionId;
        runtimeConnection = connectionById(connectionId) || connection;
        openedDatabases = opened.databases;
      } else if (!connection.connected && connection.saved) {
        const saved = readSavedConnections().find((item) => savedConnectionMatches(connection, item));
        runtimeConnection = !isPlaceholderConnectionId(connectionId)
          ? await connectRegisteredConnection(connection, saved)
          : (saved ? await ensureSavedConnectionRuntime(saved) : null);
        if (!runtimeConnection?.connected) {
          const detail = runtimeConnection?.restoreError || connection.restoreError || "";
          const authFailure = isAuthenticationError(detail) || !hasSavedCredentials(saved);
          if (authFailure) {
            prefillConnDialog(connection, detail ? `请重新输入密码以恢复连接：${detail}` : "请重新输入密码以恢复连接");
            setStatus(connDialog.error, { error: true });
          } else {
            databaseFetchErrors[connectionId] = {
              message: detail || "无法连接服务器",
              needsReconnect: false,
            };
            setStatus(detail ? `连接失败：${detail}` : "无法连接服务器，请检查网络后重试", { error: true });
          }
          return SOURCE_SELECTION.failed;
        }
        connectionId = runtimeConnection.id;
        if (Array.isArray(restoredDatabaseLists.get(connectionId))) {
          openedDatabases = applyDatabaseOrder(connectionId, restoredDatabaseLists.get(connectionId));
          restoredDatabaseLists.delete(connectionId);
        }
      }
      if (selectionToken !== connectionSelectionToken) return SOURCE_SELECTION.superseded;

      const cachedDatabases = Array.isArray(databasesByConnection[connectionId])
        ? applyDatabaseOrder(connectionId, databasesByConnection[connectionId])
        : [];
      const preferredMissingFromCache = Boolean(
        preferredDatabase
        && cachedDatabases.length > 0
        && !cachedDatabases.some((db) => String(db) === String(preferredDatabase)),
      );

      // Fast path (stale-while-revalidate): when switching to an already-connected
      // server with cached databases, land on the target database immediately
      // without clearing selectedDatabase or blocking on a live list_databases RTT.
      if (!openedDatabases && cachedDatabases.length > 0 && !preferredMissingFromCache) {
        selectedConnectionId.value = connectionId;
        databases.value = cachedDatabases;
        delete databaseFetchErrors[connectionId];
        void refreshConnectionDatabasesInBackground(connectionId);
        const requestedDatabase = cachedDatabases.find((database) => (
          String(database) === String(preferredDatabase || "")
        ));
        const restoredDatabase = cachedDatabases.find((database) => (
          String(database) === String(runtimeConnection?.database || "")
        ));
        const database = requestedDatabase || restoredDatabase || cachedDatabases[0] || "";
        if (database) {
          return await selectDatabase({ connectionId, database }, { connectionSelectionToken: selectionToken });
        }
        selectedDatabase.value = "";
        return SOURCE_SELECTION.selected;
      }

      selectedConnectionId.value = connectionId;
      selectedDatabase.value = "";
      databases.value = cachedDatabases;
      workspace.connectionId = connectionId || "";
      workspace.database = "";
      workspace.tables = [];
      workspace.schema = [];
      ++tableLoadToken;
      const nextDatabases = openedDatabases || applyDatabaseOrder(
        connectionId,
        await measureAsync(
          "database.list",
          () => invokeWorkbench("list_databases", { connectionId }),
          { connectionId },
        ),
      );
      if (selectionToken !== connectionSelectionToken) return SOURCE_SELECTION.superseded;
      databases.value = nextDatabases;
      databasesByConnection[connectionId] = nextDatabases;
      rememberPersistedDatabases(runtimeConnection, nextDatabases);
      delete databaseFetchErrors[connectionId];
      markPerf("database.loaded", { connectionId, count: databases.value.length });
      const requestedDatabase = databases.value.find((database) => (
        String(database) === String(preferredDatabase || "")
      ));
      const restoredDatabase = databases.value.find((database) => (
        String(database) === String(runtimeConnection?.database || "")
      ));
      const database = requestedDatabase || restoredDatabase || databases.value[0] || "";
      if (database) return await selectDatabase({ connectionId, database }, { connectionSelectionToken: selectionToken });
      selectedDatabase.value = "";
      return SOURCE_SELECTION.selected;
    } catch (error) {
      if (selectionToken !== connectionSelectionToken) return SOURCE_SELECTION.superseded;
      const detail = String(error?.message || error || "");
      if (isAuthenticationError(error)) {
        prefillConnDialog(connection, detail ? `认证失败，请重新输入密码：${detail}` : "认证失败，请重新输入密码");
      } else {
        databaseFetchErrors[connectionId] = {
          message: describeConnectionError(error, "加载数据库列表失败"),
          needsReconnect: false,
        };
      }
      setStatus(`切换连接失败：${describeConnectionError(error, String(error))}`, { error: true });
      return SOURCE_SELECTION.failed;
    } finally {
      if (selectionToken === connectionSelectionToken) busy.value = false;
    }
  }

  function prefillConnDialog(connection, message) {
    resetConnTestState();
    const kind = normalizeConnectionKind(connection.kind);
    const defaults = CONNECTION_KINDS[kind];
    const id = String(connection.id || "");
    connDialog.mode = "reconnect";
    connDialog.kind = kind;
    connDialog.host = String(connection.host || "127.0.0.1");
    connDialog.port = String(connection.port || defaults.defaultPort);
    connDialog.username = connection.username || defaults.defaultUser;
    connDialog.password = "";
    connDialog.redisMode = connection.redisMode === "single" ? "single" : "cluster";
    connDialog.sshAuthType = connection.sshAuthType === "privateKey" ? "privateKey" : "password";
    connDialog.sshPrivateKey = "";
    connDialog.sshPassphrase = "";
    connDialog.sshCharset = connection.sshCharset === "gbk" ? "gbk" : "utf8";
    connDialog.importedDatabase = String(connection.database || "").trim();
    connDialog.reconnectPlaceholderId = isPlaceholderConnectionId(id) ? id : "";
    connDialog.reconnectConnectionId = id && !isPlaceholderConnectionId(id) ? id : "";
    connDialog.reconnectAlias = aliases.getConnectionAlias(connection.id) || "";
    connDialog.reconnectUrl = kind === CONNECTION_KINDS.mongodb.kind ? String(connection.url || "") : "";
    connDialog.editOriginalIdentity = null;
    connDialog.error = message;
    connDialog.open = true;
  }

  function openEditConnectionDialog(connectionId) {
    const id = String(connectionId || "");
    const connection = connectionById(id);
    if (!connection || connection.sampleData) return false;
    resetConnTestState();
    const kind = normalizeConnectionKind(connection.kind);
    const defaults = CONNECTION_KINDS[kind];
    const saved = readSavedConnections().find((item) => savedConnectionMatches(connection, item));
    connDialog.mode = "edit";
    connDialog.kind = kind;
    connDialog.host = String(connection.host || saved?.host || "127.0.0.1");
    connDialog.port = String(connection.port || saved?.port || defaults.defaultPort);
    connDialog.username = connection.username ?? saved?.username ?? defaults.defaultUser;
    connDialog.password = String(saved?.password ?? "");
    connDialog.redisMode = (connection.redisMode || saved?.redisMode) === "single" ? "single" : "cluster";
    connDialog.sshAuthType = (connection.sshAuthType || saved?.sshAuthType) === "privateKey" ? "privateKey" : "password";
    connDialog.sshPrivateKey = String(saved?.sshPrivateKey ?? "");
    connDialog.sshPassphrase = String(saved?.sshPassphrase ?? "");
    connDialog.sshCharset = (connection.sshCharset || saved?.sshCharset) === "gbk" ? "gbk" : "utf8";
    connDialog.importedDatabase = "";
    connDialog.reconnectPlaceholderId = isPlaceholderConnectionId(id) ? id : "";
    connDialog.reconnectConnectionId = id && !isPlaceholderConnectionId(id) ? id : "";
    connDialog.reconnectAlias = aliases.getConnectionAlias(connection.id) || saved?.alias || "";
    connDialog.reconnectUrl = kind === CONNECTION_KINDS.mongodb.kind ? String(saved?.url || connection.url || "") : "";
    connDialog.editOriginalIdentity = {
      kind,
      host: String(connection.host || saved?.host || ""),
      port: String(connection.port || saved?.port || ""),
      username: String(connection.username || saved?.username || ""),
    };
    connDialog.error = "";
    connDialog.open = true;
    return true;
  }

  function isCurrentTableLoad(token, connectionId, database) {
    return token === tableLoadToken && sameSource(selectedConnectionId.value, selectedDatabase.value, connectionId, database);
  }

  async function selectDatabase(selection, { connectionSelectionToken: owningConnectionToken = null } = {}) {
    const database = typeof selection === "string" ? selection : selection?.database;
    const connectionId =
      typeof selection === "string"
        ? selectedConnectionId.value
        : selection?.connectionId || selectedConnectionId.value;
    if (!database) return SOURCE_SELECTION.failed;
    if (owningConnectionToken === null) connectionSelectionToken += 1;
    else if (owningConnectionToken !== connectionSelectionToken) return SOURCE_SELECTION.superseded;
    const previousSource = {
      selectedConnectionId: selectedConnectionId.value,
      selectedDatabase: selectedDatabase.value,
      workspaceConnectionId: workspace.connectionId,
      workspaceDatabase: workspace.database,
      tables: workspace.tables,
      schema: workspace.schema,
    };
    const token = ++tableLoadToken;
    busy.value = true;
    selectedConnectionId.value = connectionId || "";
    selectedDatabase.value = database;
    try {
      if (!sameSource(previousSource.selectedConnectionId, previousSource.selectedDatabase, connectionId, database)) {
        schemaMetadata.cancelSource({
          connectionId: previousSource.selectedConnectionId,
          database: previousSource.selectedDatabase,
        });
      }
      const selectionResult = await invokeWorkbench("select_database", { connectionId, database });
      if (!isCurrentTableLoad(token, connectionId, database)) return SOURCE_SELECTION.superseded;
      workspace.connectionId = connectionId || "";
      workspace.database = database;
      if (Array.isArray(selectionResult?.tables)) {
        publishTables(selectionResult.tables, { connectionId, database, token });
      } else {
        await loadTables({ connectionId, database, token });
      }
      if (isCurrentTableLoad(token, connectionId, database)) {
        syncDatabaseHomeTabs(workspace, {
          connectionId,
          database,
          readOnly: isReadOnlyConnection(connectionId),
        });
        statusText.value = `已连接数据库：${databaseLabel(connectionId, database)}`;
        return SOURCE_SELECTION.selected;
      }
      return SOURCE_SELECTION.superseded;
    } catch (error) {
      if (isCurrentTableLoad(token, connectionId, database)) {
        selectedConnectionId.value = previousSource.selectedConnectionId;
        selectedDatabase.value = previousSource.selectedDatabase;
        workspace.connectionId = previousSource.workspaceConnectionId;
        workspace.database = previousSource.workspaceDatabase;
        workspace.tables = previousSource.tables;
        workspace.schema = previousSource.schema;
        statusText.value = `切换数据库失败：${String(error)}`;
        return SOURCE_SELECTION.failed;
      }
      return SOURCE_SELECTION.superseded;
    } finally {
      if (
        token === tableLoadToken &&
        (isCurrentTableLoad(token, connectionId, database) ||
          sameSource(selectedConnectionId.value, selectedDatabase.value, previousSource.selectedConnectionId, previousSource.selectedDatabase))
      ) {
        busy.value = false;
      }
    }
  }

  async function loadTables({ connectionId = selectedConnectionId.value || null, database = selectedDatabase.value || null, token = null } = {}) {
    const isSelected = sameSource(selectedConnectionId.value, selectedDatabase.value, connectionId, database);
    const effectiveToken = token ?? (isSelected ? ++tableLoadToken : null);
    const tables = await invokeWorkbench("list_tables", {
      connectionId,
      database,
    });
    const normalizedTables = Array.isArray(tables) ? tables : [];
    if (!sameSource(selectedConnectionId.value, selectedDatabase.value, connectionId, database)) {
      if (!disposed && connectionId && database) {
        rememberCachedTables(connectionId, database, normalizedTables);
      }
      return normalizedTables;
    }
    return publishTables(normalizedTables, {
      connectionId,
      database,
      token: effectiveToken ?? ++tableLoadToken,
    });
  }

  function invalidateDatabaseSchemas({ connectionId = selectedConnectionId.value || null, database = selectedDatabase.value || null } = {}) {
    if (!connectionId || !database) return;
    schemaMetadata.cancelSource({ connectionId, database });
    const prefix = `${String(connectionId).toLowerCase()}\u001f${String(database).toLowerCase()}\u001f`;
    for (const key of schemaRefreshes.keys()) {
      if (key.startsWith(prefix)) schemaRefreshes.delete(key);
    }
  }

  async function refreshTableModifiedTimes({ connectionId = selectedConnectionId.value || null, database = selectedDatabase.value || null } = {}) {
    if (!connectionId || !database) return { updatedCount: 0, stale: false };
    const loadTokenAtStart = tableLoadToken;
    // Silent periodic refresh: background priority so it never takes a
    // foreground database permit from the user's own actions.
    const tables = await invokeWorkbench("list_tables", { connectionId, database, priority: "background" });
    if (
      loadTokenAtStart !== tableLoadToken
      || !sameSource(workspace.connectionId, workspace.database, connectionId, database)
    ) {
      return { updatedCount: 0, stale: true };
    }

    const tableMerge = mergeTableModifiedTimes(workspace.tables, tables);
    const schemaMerge = mergeTableModifiedTimes(workspace.schema, tables);
    if (tableMerge.updatedCount > 0) workspace.tables = tableMerge.tables;
    if (schemaMerge.updatedCount > 0) workspace.schema = schemaMerge.tables;
    const updatedCount = Math.max(tableMerge.updatedCount, schemaMerge.updatedCount);
    markPerf("tables.modified-time-refreshed", { connectionId, database, updatedCount });
    return { updatedCount, stale: false };
  }

  function applyTableModifiedUpdates(payload = {}) {
    const connectionId = String(payload?.connectionId || "").trim();
    const database = String(payload?.database || "").trim();
    const updates = Array.isArray(payload?.updates) ? payload.updates : [];
    if (!connectionId || !database || !updates.length) return { updatedCount: 0 };
    if (
      String(workspace.connectionId || "").trim() !== connectionId
      || String(workspace.database || "").trim().toLowerCase() !== database.toLowerCase()
    ) {
      return { updatedCount: 0 };
    }
    const tableMerge = mergeTableModifiedTimes(workspace.tables, updates);
    const schemaMerge = mergeTableModifiedTimes(workspace.schema, updates);
    if (tableMerge.updatedCount > 0) workspace.tables = tableMerge.tables;
    if (schemaMerge.updatedCount > 0) workspace.schema = schemaMerge.tables;
    return { updatedCount: Math.max(tableMerge.updatedCount, schemaMerge.updatedCount) };
  }

  function publishTables(tables, { connectionId, database, token }) {
    if (!isCurrentTableLoad(token, connectionId, database)) return [];
    workspace.tables = Array.isArray(tables) ? tables : [];
    rememberCachedTables(connectionId, database, workspace.tables);
    markPerf("tables.loaded", { connectionId, database, count: workspace.tables.length });
    const readOnly = isReadOnlyConnection(connectionId);
    workspace.schema = workspace.tables.map((table) => schemaPlaceholder(table, connectionId, database, readOnly));
    void loadTableSchemasInBackground(workspace.tables, { connectionId, database, token });
    return workspace.tables;
  }

  function nowTimestampMs() {
    return typeof globalThis.performance?.now === "function" ? globalThis.performance.now() : Date.now();
  }

  function yieldToBrowserFrame() {
    return new Promise((resolve) => setTimeout(resolve, 0));
  }

  async function loadTableSchemasInBackground(tables, { connectionId, database, token }) {
    const unloadedTables = tables.filter((table) => (
      table?.schemaLoaded !== true
      && !(Array.isArray(table?.columns) && table.columns.length > 0)
    ));
    let sliceStart = nowTimestampMs();
    // Publish every batch as it arrives, and continue until the whole database
    // is searchable. Foreground table opens remain independent of this work.
    for (let offset = 0; offset < unloadedTables.length; offset += SCHEMA_LOAD_BATCH_SIZE) {
      if (disposed || !isCurrentTableLoad(token, connectionId, database)) return;
      await loadSchemaBatch(unloadedTables.slice(offset, offset + SCHEMA_LOAD_BATCH_SIZE), { connectionId, database, token });
      if (offset + SCHEMA_LOAD_BATCH_SIZE < unloadedTables.length && nowTimestampMs() - sliceStart >= 8) {
        await yieldToBrowserFrame();
        sliceStart = nowTimestampMs();
      }
    }
  }

  async function loadSchemaBatch(tables, { connectionId, database, token }) {
    const loadedSchemas = new Map();
    const requests = tables
      .map((table) => normalizeTableName(table))
      .filter(Boolean)
      .map((tableName) => ({
        tableName,
        refresh: schemaRefreshes.get(schemaKey(connectionId, database, tableName)),
        promise: schemaMetadata.request({
          connectionId,
          database,
          tableName,
          priority: "background",
        }),
      }));
    const results = await Promise.allSettled(requests.map((request) => request.promise));
    const existingByName = new Map();
    for (const item of workspace.schema) {
      const name = normalizeTableName(item);
      if (name) existingByName.set(name, item);
    }
    const batchByName = new Map();
    for (const item of tables) {
      const name = normalizeTableName(item);
      if (name) batchByName.set(name, item);
    }
    const readOnly = isReadOnlyConnection(connectionId);
    for (let index = 0; index < results.length; index += 1) {
      const result = results[index];
      if (result.status !== "fulfilled") continue;
      const tableName = requests[index].tableName;
      if (requests[index].refresh !== schemaRefreshes.get(schemaKey(connectionId, database, tableName))) continue;
      loadedSchemas.set(
        tableName,
        sourcedSchema(
          result.value,
          connectionId,
          database,
          readOnly,
          existingByName.get(tableName) || batchByName.get(tableName),
        ),
      );
    }
    if (disposed || !loadedSchemas.size || !isCurrentTableLoad(token, connectionId, database)) return;
    workspace.schema = workspace.schema.map((table) => loadedSchemas.get(normalizeTableName(table)) || table);
  }

  async function ensureTableSchema(
    tableName,
    {
      connectionId = selectedConnectionId.value || null,
      database = selectedDatabase.value || null,
      force = false,
      priority = "visible",
    } = {},
  ) {
    const key = schemaKey(connectionId, database, tableName);
    const request = schemaMetadata.request({
      connectionId,
      database,
      tableName,
      force,
      priority,
    });
    if (force) schemaRefreshes.set(key, request);
    const refresh = schemaRefreshes.get(key);
    const schema = await request;
    if (refresh !== schemaRefreshes.get(key)) return schemaRefreshes.get(key);
    if (!disposed && sameSource(workspace.connectionId, workspace.database, connectionId, database)) {
      const index = workspace.schema.findIndex(
        (item) => normalizeTableName(item) === tableName,
      );
      const nextSchema = sourcedSchema(
        schema,
        connectionId,
        database,
        isReadOnlyConnection(connectionId),
        index >= 0 ? workspace.schema[index] : null,
        force,
      );
      if (index >= 0) workspace.schema[index] = nextSchema;
      else workspace.schema.push(nextSchema);
      if (force) {
        workspace.tables = workspace.tables.map((table) => normalizeTableName(table) === tableName
          ? { ...table, table_comment: nextSchema.table_comment, tableComment: nextSchema.table_comment }
          : table);
      }
    }
    return schema;
  }

  function dispose() {
    disposed = true;
    schemaMetadata.dispose();
  }

  function clearConnTestSuccessTimer() {
    if (connTestSuccessTimer) {
      clearTimeout(connTestSuccessTimer);
      connTestSuccessTimer = null;
    }
  }

  function resetConnTestState() {
    clearConnTestSuccessTimer();
    connDialog.testPassed = false;
  }

  function clearConnDialogReconnectMeta() {
    connDialog.mode = "add";
    connDialog.reconnectPlaceholderId = "";
    connDialog.reconnectConnectionId = "";
    connDialog.reconnectAlias = "";
    connDialog.reconnectUrl = "";
    connDialog.editOriginalIdentity = null;
  }

  function openConnDialog() {
    resetConnTestState();
    clearConnDialogReconnectMeta();
    connDialog.error = "";
    connDialog.kind = connDialog.kind || CONNECTION_KINDS.mysql.kind;
    connDialog.importedDatabase = "";
    connDialog.open = true;
  }

  function cancelConnDialog() {
    connDialog.open = false;
    resetConnTestState();
    clearConnDialogReconnectMeta();
    connDialog.error = "";
    connDialog.importedDatabase = "";
  }

  function applyConnConfigImport(config = {}) {
    resetConnTestState();
    clearConnDialogReconnectMeta();
    const kind = normalizeConnectionKind(config.kind);
    const defaults = CONNECTION_KINDS[kind];
    connDialog.kind = kind;
    if (config.host) connDialog.host = String(config.host);
    connDialog.port = String(config.port || defaults.defaultPort);
    connDialog.username = String(config.username || defaults.defaultUser);
    connDialog.password = String(config.password ?? "");
    connDialog.importedDatabase = String(config.database || "").trim();
    connDialog.error = "";
    connDialog.open = true;
  }

  function rejectConnConfigImport(error) {
    resetConnTestState();
    connDialog.error = String(error?.message || error || "导入配置失败");
    connDialog.open = true;
  }

  async function testConnDialog() {
    if (!isConnFormComplete(connDialog)) {
      const normalized = normalizeConnectionKind(connDialog.kind);
      if (normalized === CONNECTION_KINDS.mongodb.kind) {
        connDialog.error = "请填写主机和端口，或粘贴 MongoDB 连接串";
      } else if (normalized === CONNECTION_KINDS.redis.kind) {
        connDialog.error = t("ops.conn.redisMissing");
      } else if (normalized === CONNECTION_KINDS.ssh.kind && connDialog.sshAuthType === "privateKey" && !String(connDialog.sshPrivateKey || "").trim()) {
        connDialog.error = t("ops.conn.sshMissingKey");
      } else {
        connDialog.error = "请填写主机、端口和用户名";
      }
      return;
    }
    if (!isConnTestReady(connDialog)) {
      connDialog.error = normalizeConnectionKind(connDialog.kind) === CONNECTION_KINDS.ssh.kind
        ? t("ops.conn.sshMissingAuth")
        : "请输入密码后再测试连接";
      return;
    }
    const normalizedKind = normalizeConnectionKind(connDialog.kind);
    const url = buildConnectionUrl({
      kind: normalizedKind,
      host: connDialog.host,
      port: connDialog.port,
      username: connDialog.username,
      password: connDialog.password,
    });
    connTestBusy.value = true;
    connDialog.error = "";
    resetConnTestState();
    const options = buildOpsConnectionOptions(normalizedKind, connDialog);
    const timeoutMs = isWorkspaceConnectionKind(normalizedKind)
      ? OPS_CONNECTION_TEST_TIMEOUT_MS
      : CONNECTION_TEST_TIMEOUT_MS;
    try {
      await withConnectionTestTimeout(
        invokeWithTransientLanRetry(
          invokeWorkbench,
          "test_connection",
          options ? { kind: normalizedKind, url, options } : { kind: normalizedKind, url },
        ),
        timeoutMs,
      );
      connDialog.testPassed = true;
      connTestSuccessTimer = setTimeout(() => {
        if (connDialog.testPassed) connDialog.testPassed = false;
        connTestSuccessTimer = null;
      }, 2000);
    } catch (error) {
      connDialog.testPassed = false;
      connDialog.error = formatConnectionTestError(error);
    } finally {
      connTestBusy.value = false;
    }
  }

  function onConnDialogFieldChange() {
    resetConnTestState();
  }

  async function removeConnection(connectionId) {
    if (!connectionId) return false;
    // Runtime ids are allocated by count: never add/remove mid-restore.
    await whenConnectionsRestored();
    const connection = connectionById(connectionId);
    if (!connection) return false;
    try {
      await invokeWorkbench("remove_connection", { connectionId });
    } catch (error) {
      statusText.value = `移除连接失败：${String(error)}`;
      return false;
    }
    removeSavedConnection(connection);
    forgetPersistedDatabases(connection);
    rememberConnectionClosed(connection, false);
    aliases.removeConnectionAliases(connectionId);
    databaseDecorations.removeConnectionDecorations(connectionId);
    forgetConnectionCaches(connectionId);
    connections.value = connections.value.filter((item) => item.id !== connectionId);
    writeJsonStorage(CONNECTION_ORDER_KEY, connections.value.map((item) => item.id));
    const orderMap = readJsonStorage(DATABASE_ORDER_KEY, {});
    delete orderMap[databaseOrderKey(connectionId)];
    writeJsonStorage(DATABASE_ORDER_KEY, orderMap);
    if (selectedConnectionId.value === connectionId) {
      await selectFallbackSource();
    }
    statusText.value = `已移除连接 ${connectionLabel(connectionId, connection.label || connectionId)}`;
    return true;
  }

  function clearSelectedSource() {
    selectedConnectionId.value = "";
    selectedDatabase.value = "";
    databases.value = [];
    workspace.connectionId = "";
    workspace.database = "";
    workspace.tables = [];
    workspace.schema = [];
  }

  // After the selected connection went away: the given source when it is on
  // an open connection, otherwise the first open connection, otherwise none.
  async function selectFallbackSource({ connectionId: preferredId = "", database = "", excludeId = "" } = {}) {
    const preferred = preferredId && preferredId !== excludeId ? connectionById(preferredId) : null;
    const next = preferred && !preferred.closed ? preferred : chooseInitialConnection({ excludeId });
    if (next) {
      await selectConnection(next.id, { preferredDatabase: next === preferred ? database : "" });
      return;
    }
    clearSelectedSource();
    statusText.value = connections.value.length ? "连接都已关闭，单击连接即可打开" : "请先新建数据库连接";
  }

  function forgetConnectionCaches(connectionId) {
    delete databasesByConnection[connectionId];
    delete databaseFetchErrors[connectionId];
    loadingConnectionIds.delete(connectionId);
    restoredDatabaseLists.delete(connectionId);
    clearCachedTablesForConnection(connectionId);
  }

  // Closes the connection to the server but keeps it in the tree: its id,
  // alias, order and group stay, and a saved one is not reconnected at
  // startup until it is opened again. `fallback` is the source to show when
  // the closed connection was the selected one (the tab that becomes active).
  async function closeConnection(connectionId, { fallback = null } = {}) {
    const connection = connectionById(connectionId);
    if (!connection || connection.closed || connection.sampleData) return false;
    if (!isPlaceholderConnectionId(connectionId)) {
      try {
        await invokeWorkbench("close_connection", { connectionId });
      } catch (error) {
        setStatus(`关闭连接失败：${String(error?.message || error)}`, { error: true });
        return false;
      }
    }
    connection.connected = false;
    connection.closed = true;
    delete connection.restoreError;
    rememberConnectionClosed(connection, true);
    forgetConnectionCaches(connectionId);
    if (selectedConnectionId.value === connectionId) {
      schemaMetadata.cancelSource({ connectionId, database: selectedDatabase.value });
      const preferredId = fallback?.connectionId && fallback.connectionId !== connectionId
        ? fallback.connectionId
        : "";
      const preferred = preferredId ? connectionById(preferredId) : null;
      if (preferred && !preferred.closed) {
        await selectConnection(preferred.id, { preferredDatabase: fallback?.database || "" });
      } else {
        clearSelectedSource();
      }
    }
    statusText.value = `已关闭连接 ${connectionLabel(connectionId, connection.label || connectionId)}`;
    return true;
  }

  // Connects a closed connection again under its own id. Returns the id it
  // now runs under (a saved one that never reached the server gets a new
  // one) and its databases.
  async function openConnection(connectionId) {
    const connection = connectionById(connectionId);
    if (!connection) return { ok: false };
    if (!connection.closed) {
      return { ok: true, connectionId, databases: databasesByConnection[connectionId] || [] };
    }
    loadingConnectionIds.add(connectionId);
    delete databaseFetchErrors[connectionId];
    try {
      let runtimeId = connectionId;
      let list;
      if (isPlaceholderConnectionId(connectionId)) {
        rememberConnectionClosed(connection, false);
        connection.closed = false;
        const saved = readSavedConnections().find((item) => savedConnectionMatches(connection, item));
        const runtime = saved ? await ensureSavedConnectionRuntime(saved) : null;
        if (!runtime?.connected) {
          throw new Error(runtime?.restoreError || connection.restoreError || "无法连接服务器");
        }
        runtimeId = runtime.id;
        list = restoredDatabaseLists.get(runtimeId)
          || await invokeWorkbench("list_databases", { connectionId: runtimeId });
        restoredDatabaseLists.delete(runtimeId);
      } else {
        list = await measureAsync(
          "connection.open",
          () => openRuntimeConnection(invokeWorkbench, { connectionId }),
          { connectionId },
        );
      }
      const opened = connectionById(runtimeId) || connection;
      opened.connected = true;
      opened.closed = false;
      delete opened.restoreError;
      rememberConnectionClosed(opened, false);
      const ordered = applyDatabaseOrder(runtimeId, Array.isArray(list) ? list : []);
      databasesByConnection[runtimeId] = ordered;
      rememberPersistedDatabases(opened, ordered);
      delete databaseFetchErrors[runtimeId];
      statusText.value = `已打开连接 ${connectionLabel(runtimeId, opened.label || runtimeId)}`;
      return { ok: true, connectionId: runtimeId, databases: ordered };
    } catch (error) {
      const message = describeConnectionError(error);
      if (isPlaceholderConnectionId(connectionId) && connectionById(connectionId)) {
        connection.closed = true;
        rememberConnectionClosed(connection, true);
      }
      databaseFetchErrors[connectionId] = { message, needsReconnect: false };
      setStatus(`打开连接失败：${message}`, { error: true });
      return { ok: false, error: message };
    } finally {
      loadingConnectionIds.delete(connectionId);
    }
  }

  async function submitConnDialog() {
    const { kind, host, port, username, password } = connDialog;
    if (!isConnFormComplete(connDialog)) {
      const normalized = normalizeConnectionKind(kind);
      if (normalized === CONNECTION_KINDS.mongodb.kind) {
        connDialog.error = "请填写主机和端口，或粘贴 MongoDB 连接串";
      } else if (normalized === CONNECTION_KINDS.redis.kind) {
        connDialog.error = t("ops.conn.redisMissing");
      } else if (normalized === CONNECTION_KINDS.ssh.kind && connDialog.sshAuthType === "privateKey" && !String(connDialog.sshPrivateKey || "").trim()) {
        connDialog.error = t("ops.conn.sshMissingKey");
      } else {
        connDialog.error = "请填写主机、端口和用户名";
      }
      return;
    }
    const normalizedKind = normalizeConnectionKind(kind);
    const isEditMode = connDialog.mode === "edit";
    const editOriginalIdentity = connDialog.editOriginalIdentity ? { ...connDialog.editOriginalIdentity } : null;
    const reconnectPlaceholderId = connDialog.reconnectPlaceholderId;
    const reconnectConnectionId = connDialog.reconnectConnectionId;
    const reconnectAlias = connDialog.reconnectAlias;
    const url =
      normalizedKind === CONNECTION_KINDS.mongodb.kind && connDialog.reconnectUrl && !isEditMode
        ? injectPasswordIntoConnectionUrl(connDialog.reconnectUrl, { username, password })
        : buildConnectionUrl({ kind: normalizedKind, host, port, username, password });
    busy.value = true;
    connDialog.error = "";
    try {
      // Runtime ids are allocated by count: never add/remove mid-restore.
      await whenConnectionsRestored();
      const existingRuntimeTarget = reconnectConnectionId ? connectionById(reconnectConnectionId) : null;
      let dbList;
      let newConnection;
      const options = buildOpsConnectionOptions(normalizedKind, connDialog);
      if (existingRuntimeTarget && !isPlaceholderConnectionId(reconnectConnectionId)) {
        // Re-authenticating an existing runtime connection updates it in place
        // so its runtime id, aliases, decorations and rail pins never duplicate.
        dbList = await invokeWithTransientLanRetry(
          invokeWorkbench,
          "update_connection_credentials",
          options
            ? { connectionId: reconnectConnectionId, kind: normalizedKind, url, options }
            : { connectionId: reconnectConnectionId, kind: normalizedKind, url },
        );
        newConnection = connectionById(reconnectConnectionId) || existingRuntimeTarget;
      } else {
        const previousIds = new Set(connections.value.map((connection) => connection.id));
        dbList = await invokeWithTransientLanRetry(
          invokeWorkbench,
          "add_connection",
          options ? { kind: normalizedKind, url, options } : { kind: normalizedKind, url },
        );
        connections.value = applyConnectionOrder(
          mergeConnections(connections.value, await invokeWorkbench("list_connections")),
        );
        newConnection =
          connections.value.find((connection) => !previousIds.has(connection.id) && connection.id !== reconnectPlaceholderId) ||
          connections.value[connections.value.length - 1];
      }
      if (newConnection) selectedConnectionId.value = newConnection.id;
      const orderedNewDatabases = applyDatabaseOrder(newConnection?.id || selectedConnectionId.value, Array.isArray(dbList) ? dbList : []);
      databases.value = orderedNewDatabases;
      if (newConnection?.id) databasesByConnection[newConnection.id] = orderedNewDatabases;
      connDialog.open = false;
      clearConnDialogReconnectMeta();
      if (newConnection) {
        applySavedMetadata(newConnection, {
          host: connDialog.host.trim(),
          port: connDialog.port.trim(),
          username: connDialog.username,
          kind: normalizedKind,
          readOnly: isReadOnlyKind(normalizedKind),
          url,
          redisMode: normalizedKind === CONNECTION_KINDS.redis.kind ? connDialog.redisMode : undefined,
          sshAuthType: normalizedKind === CONNECTION_KINDS.ssh.kind ? connDialog.sshAuthType : undefined,
          sshCharset: normalizedKind === CONNECTION_KINDS.ssh.kind ? connDialog.sshCharset : undefined,
        });
        migratePlaceholderAlias(reconnectPlaceholderId, newConnection.id, reconnectAlias);
        migratePlaceholderConnectionMetadata(reconnectPlaceholderId, newConnection.id);
        newConnection.connected = true;
        newConnection.closed = false;
        delete newConnection.restoreError;
        delete databaseFetchErrors[newConnection.id];
        rememberPersistedDatabases(newConnection, orderedNewDatabases);
        if (reconnectPlaceholderId && reconnectPlaceholderId !== newConnection.id) {
          connections.value = connections.value.filter((connection) => connection.id !== reconnectPlaceholderId);
        }
      }
      const nextSavedIdentity = { kind: normalizedKind, host: connDialog.host.trim(), port: connDialog.port.trim(), username: connDialog.username };
      const replacedIdentity = isEditMode && editOriginalIdentity
        && savedConnectionKey(editOriginalIdentity) !== savedConnectionKey(nextSavedIdentity)
        ? editOriginalIdentity
        : null;
      if (replacedIdentity) rememberConnectionClosed({ saved: true, ...replacedIdentity }, false);
      rememberConnectionClosed({ saved: true, ...nextSavedIdentity }, false);
      writeSavedConnection({
        ...nextSavedIdentity,
        password: connDialog.password,
        redisMode: normalizedKind === CONNECTION_KINDS.redis.kind ? connDialog.redisMode : undefined,
        sshAuthType: normalizedKind === CONNECTION_KINDS.ssh.kind ? connDialog.sshAuthType : undefined,
        sshPrivateKey: normalizedKind === CONNECTION_KINDS.ssh.kind && connDialog.sshAuthType === "privateKey" ? connDialog.sshPrivateKey : undefined,
        sshPassphrase: normalizedKind === CONNECTION_KINDS.ssh.kind && connDialog.sshAuthType === "privateKey" ? connDialog.sshPassphrase : undefined,
        sshCharset: normalizedKind === CONNECTION_KINDS.ssh.kind ? connDialog.sshCharset : undefined,
        alias: reconnectAlias || undefined,
        readOnly: isReadOnlyKind(normalizedKind),
        url,
        connectionId: newConnection && !isPlaceholderConnectionId(newConnection.id) ? newConnection.id : undefined,
      }, { replaces: replacedIdentity });
      if (isWorkspaceConnectionKind(normalizedKind)) {
        statusText.value = isEditMode
          ? `已更新连接 ${connectionKindLabel(normalizedKind)}`
          : `已连接 ${connectionKindLabel(normalizedKind)}`;
      } else {
        const importedDatabase = String(connDialog.importedDatabase || "").trim();
        const database =
          (importedDatabase && dbList.includes(importedDatabase) ? importedDatabase : "") ||
          newConnection?.database ||
          dbList[0] ||
          "";
        if (newConnection && database) await selectDatabase({ connectionId: newConnection.id, database });
        statusText.value = isEditMode
          ? `已更新连接 ${connectionKindLabel(normalizedKind)}，共 ${dbList.length} 个数据库`
          : `已连接 ${connectionKindLabel(normalizedKind)}，共 ${dbList.length} 个数据库`;
      }
    } catch (error) {
      connDialog.error = describeConnectionError(error, String(error));
      statusText.value = `连接失败：${connDialog.error}`;
    } finally {
      busy.value = false;
    }
  }

  function listSavedConnections() {
    return readSavedConnections();
  }

  async function importNavicatConnections(
    items,
    {
      onFirstConnected = null,
      migrateSettings = true,
      groupOrder = [],
      connectionGroups = null,
      tableFolders = null,
      sqlDocuments = null,
    } = {},
  ) {
    const list = Array.isArray(items) ? items : [];
    const emptyExtras = {
      groupsCreated: 0,
      connectionsGrouped: 0,
      tableFoldersCreated: 0,
      tableFoldersMerged: 0,
      tablesAdded: 0,
      sqlQueriesAdded: 0,
    };
    if (!list.length) return { added: 0, updated: 0, skipped: 0, total: 0, ...emptyExtras };

    await whenConnectionsRestored();

    const hadConnectedServer = connections.value.some((connection) => connection?.connected);
    const seenKeys = new Set();
    const toRestore = [];
    const importedItems = [];
    const connectionIdByKey = new Map();
    let added = 0;
    let updated = 0;
    let skipped = 0;

    for (const rawItem of list) {
      const record = buildImportedConnectionRecord(rawItem);
      if (!record.host) {
        skipped += 1;
        continue;
      }
      const key = savedConnectionKey(record);
      if (seenKeys.has(key)) {
        skipped += 1;
        continue;
      }
      seenKeys.add(key);

      const existingConn = connections.value.find((connection) => savedConnectionMatches(connection, record));
      const existingSaved = readSavedConnections().find((saved) => savedConnectionKey(saved) === key);
      const mergedRecord = {
        ...record,
        alias: record.alias || existingSaved?.alias || "",
        database: record.database || existingSaved?.database || "",
      };

      writeSavedConnection(mergedRecord);

      let targetConnId = "";
      if (existingConn || existingSaved) {
        updated += 1;
        if (existingConn) {
          targetConnId = existingConn.id;
          if (mergedRecord.alias && !aliases.getConnectionAlias(existingConn.id)) {
            aliases.setConnectionAlias(existingConn.id, mergedRecord.alias);
          }
          if (!existingConn.connected) {
            applySavedMetadata(existingConn, mergedRecord);
            if (hasConnectableCredentials(mergedRecord)) toRestore.push(mergedRecord);
          }
        } else {
          const placeholder = upsertSavedConnectionPlaceholder(mergedRecord, false);
          targetConnId = placeholder.id;
          if (hasConnectableCredentials(mergedRecord)) toRestore.push(mergedRecord);
        }
      } else {
        added += 1;
        const placeholder = upsertSavedConnectionPlaceholder(mergedRecord, false);
        targetConnId = placeholder.id;
        if (hasConnectableCredentials(mergedRecord)) toRestore.push(mergedRecord);
      }
      if (targetConnId) connectionIdByKey.set(key, targetConnId);
      importedItems.push(rawItem);
    }

    writeJsonStorage(CONNECTION_ORDER_KEY, connections.value.map((connection) => connection.id));

    let extrasSummary = { ...emptyExtras };
    if (migrateSettings !== false && importedItems.length > 0) {
      const resolvedConnectionGroups = connectionGroups || providedConnectionGroups || useConnectionGroupStore();
      const resolvedTableFolders = tableFolders || providedTableFolders || useTableFolderStore();
      const resolvedSqlDocuments = sqlDocuments || providedSqlDocuments || useSqlQueryDocumentStore();
      activeTableFoldersStore = resolvedTableFolders;
      activeSqlDocumentsStore = resolvedSqlDocuments;
      extrasSummary = applyNavicatExtras({
        items: importedItems,
        groupOrder,
        connectionIdByKey,
        connectionGroups: resolvedConnectionGroups,
        tableFolders: resolvedTableFolders,
        sqlDocuments: resolvedSqlDocuments,
      });
    }

    if (toRestore.length > 0) {
      const restorePromise = restoreSavedConnectionsInOrder(toRestore, { readyWhen: () => true });
      void restorePromise
        .then(() => connectionsRestored)
        .then(async () => {
          if (disposed || hadConnectedServer) return;
          const firstConnected = connections.value.find((connection) => connection?.connected);
          if (!firstConnected) return;
          if (!selectedConnectionId.value || String(selectedConnectionId.value).startsWith("saved-")) {
            await selectConnection(firstConnected.id);
            if (typeof onFirstConnected === "function") {
              await onFirstConnected(firstConnected);
            }
          }
        })
        .catch(() => null);
    }

    const extrasParts = [];
    if (extrasSummary.groupsCreated > 0 || extrasSummary.connectionsGrouped > 0) {
      extrasParts.push(
        extrasSummary.groupsCreated > 0
          ? `${extrasSummary.groupsCreated} 个连接分组`
          : `${extrasSummary.connectionsGrouped} 个分组归类`,
      );
    }
    const folderTouchCount = extrasSummary.tableFoldersCreated + extrasSummary.tableFoldersMerged;
    if (folderTouchCount > 0) {
      extrasParts.push(`${folderTouchCount} 个表文件夹`);
    }
    if (extrasSummary.sqlQueriesAdded > 0) {
      extrasParts.push(`${extrasSummary.sqlQueriesAdded} 个查询`);
    }
    const extrasSuffix = extrasParts.length ? `，同步 ${extrasParts.join("、")}` : "";

    const total = added + updated;
    if (added > 0 && updated > 0) {
      statusText.value = `已从 Navicat 导入 ${added} 个新连接，更新 ${updated} 个已有连接${extrasSuffix}`;
    } else if (added > 0) {
      statusText.value = `已从 Navicat 导入 ${added} 个连接${extrasSuffix}`;
    } else if (updated > 0) {
      statusText.value = `已更新 ${updated} 个 Navicat 连接${extrasSuffix}`;
    }
    return { added, updated, skipped, total, ...extrasSummary };
  }

  return {
    connections,
    whenConnectionsRestored,
    restoreDisconnectedSavedConnections,
    visibleConnections,
    databases,
    databasesByConnection,
    databaseFetchErrors,
    loadingConnectionIds,
    getCachedTables,
    fetchDatabasesForConnection,
    fetchAllConnectionsDatabases,
    databaseAliases,
    connectionAliases,
    getDatabaseAlias,
    setDatabaseAlias,
    databaseLabel,
    getConnectionAlias,
    setConnectionAlias,
    connectionLabel,
    databaseDecorations: databaseDecorations.decorations,
    getDatabaseDecoration: databaseDecorations.getDatabaseDecoration,
    setDatabaseDecoration: databaseDecorations.setDatabaseDecoration,
    selectedConnectionId,
    selectedDatabase,
    connDialog,
    busy,
    connTestBusy,
    statusText,
    statusRevision,
    statusError,
    drainStatusJournal,
    setStatus,
    loadConnections,
    selectConnection,
    selectDatabase,
    reorderConnections,
    reorderDatabases,
    refreshDatabases,
    loadTables,
    invalidateDatabaseSchemas,
    refreshTableModifiedTimes,
    applyTableModifiedUpdates,
    ensureTableSchema,
    buildConnectionUrl,
    isReadOnlyConnection,
    connectionCapability,
    connectionCapabilities,
    isConnFormComplete,
    isConnTestReady,
    openConnDialog,
    openEditConnectionDialog,
    cancelConnDialog,
    applyConnConfigImport,
    rejectConnConfigImport,
    testConnDialog,
    onConnDialogFieldChange,
    submitConnDialog,
    removeConnection,
    closeConnection,
    openConnection,
    listSavedConnections,
    importNavicatConnections,
    dispose,
  };
}
