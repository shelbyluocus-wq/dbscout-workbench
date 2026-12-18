import {
  CONNECTION_KINDS,
  buildConnectionUrl,
  isMongoConnectionString,
  normalizeConnectionKind,
} from "./connectionKinds.js";
import { savedConnectionKey } from "./connectionIdentity.js";
import { CONNECTION_GROUP_NAME_MAX_LENGTH } from "../composables/connectionGroupStore.js";
import { TABLE_FOLDER_NAME_MAX_LENGTH, USER_FOLDER_KIND } from "../composables/tableFolderStore.js";

const IMPORTABLE_KINDS = new Set(["mysql", "mongodb"]);

function flattenNavicatLabel(value, maxLength) {
  const parts = [];
  for (const segment of String(value || "").split(/[\\/]/)) {
    const trimmed = segment.trim();
    if (trimmed) parts.push(trimmed);
  }
  if (!parts.length || maxLength <= 0) return "";
  const joined = parts.join(" / ");
  const chars = Array.from(joined);
  const sliced = chars.length > maxLength ? chars.slice(0, maxLength).join("") : joined;
  return sliced.replace(/[\s/]+$/, "").trim();
}

export function normalizeNavicatGroupName(value) {
  return flattenNavicatLabel(value, CONNECTION_GROUP_NAME_MAX_LENGTH);
}

export function normalizeNavicatTableFolderName(value) {
  return flattenNavicatLabel(value, TABLE_FOLDER_NAME_MAX_LENGTH);
}

export function normalizeNavicatTableFolders(list) {
  if (!Array.isArray(list)) return [];
  const merged = new Map();
  for (const raw of list) {
    const database = String(raw?.database || "").trim();
    const name = normalizeNavicatTableFolderName(raw?.name);
    if (!database || !name) continue;
    const rawTables = Array.isArray(raw?.tableNames) ? raw.tableNames : [];
    const uniqueTables = [...new Set(rawTables.map((t) => String(t || "").trim()).filter(Boolean))];
    if (!uniqueTables.length) continue;
    const key = `${database.toLocaleLowerCase()}\u001f${name.toLocaleLowerCase()}`;
    const existing = merged.get(key);
    if (existing) {
      existing.tableNames = [...new Set([...existing.tableNames, ...uniqueTables])];
    } else {
      merged.set(key, { database, name, tableNames: uniqueTables });
    }
  }
  return [...merged.values()];
}

export function normalizeNavicatSqlQueries(list) {
  if (!Array.isArray(list)) return [];
  const seen = new Set();
  const normalized = [];
  for (const raw of list) {
    const sql = String(raw?.sql || "");
    if (!sql.trim()) continue;
    const title = String(raw?.title || "").trim().slice(0, 120) || "Query";
    const database = String(raw?.database || "").trim();
    const filePath = String(raw?.filePath || "").trim();
    const sig = filePath
      ? `path:${filePath.toLocaleLowerCase()}`
      : `inline:${database.toLocaleLowerCase()}\u001f${title.toLocaleLowerCase()}\u001f${sql}`;
    if (seen.has(sig)) continue;
    seen.add(sig);
    normalized.push({ title, database, sql, filePath });
  }
  return normalized;
}

export function hasNavicatExtras(item) {
  return Boolean(
    normalizeNavicatGroupName(item?.groupName)
    || normalizeNavicatTableFolders(item?.tableFolders).length > 0
    || (normalizeConnectionKind(item?.kind, item?.url) === "mysql" && normalizeNavicatSqlQueries(item?.sqlQueries).length > 0),
  );
}

export function summarizeNavicatExtras(items = []) {
  const groupKeys = new Set();
  let tableFolderCount = 0;
  let sqlQueryCount = 0;
  for (const item of Array.isArray(items) ? items : []) {
    const groupName = normalizeNavicatGroupName(item?.groupName);
    if (groupName) groupKeys.add(groupName.toLocaleLowerCase());
    tableFolderCount += normalizeNavicatTableFolders(item?.tableFolders).length;
    if (normalizeConnectionKind(item?.kind, item?.url) === "mysql") {
      sqlQueryCount += normalizeNavicatSqlQueries(item?.sqlQueries).length;
    }
  }
  return {
    groupCount: groupKeys.size,
    tableFolderCount,
    sqlQueryCount,
  };
}

function fileBasename(filePath) {
  const text = String(filePath || "").trim();
  if (!text) return "";
  const parts = text.split(/[\\/]/);
  return parts[parts.length - 1] || "";
}

export function applyNavicatExtras({
  items = [],
  groupOrder = [],
  connectionIdByKey = new Map(),
  connectionGroups = null,
  tableFolders = null,
  sqlDocuments = null,
} = {}) {
  const summary = {
    groupsCreated: 0,
    connectionsGrouped: 0,
    tableFoldersCreated: 0,
    tableFoldersMerged: 0,
    tablesAdded: 0,
    sqlQueriesAdded: 0,
  };
  const list = Array.isArray(items) ? items : [];
  if (!list.length) return summary;

  // 1. Connection groups (preserve Navicat group order, never overwrite manual groups).
  if (connectionGroups) {
    const canonicalByLower = new Map();
    for (const item of list) {
      const groupName = normalizeNavicatGroupName(item?.groupName);
      if (!groupName) continue;
      const lower = groupName.toLocaleLowerCase();
      if (!canonicalByLower.has(lower)) canonicalByLower.set(lower, groupName);
    }

    const orderedNames = [];
    const seenNames = new Set();
    for (const rawOrderName of Array.isArray(groupOrder) ? groupOrder : []) {
      const normalized = normalizeNavicatGroupName(rawOrderName);
      const lower = normalized.toLocaleLowerCase();
      if (!normalized || !canonicalByLower.has(lower) || seenNames.has(lower)) continue;
      seenNames.add(lower);
      orderedNames.push(canonicalByLower.get(lower));
    }
    for (const [lower, canonical] of canonicalByLower.entries()) {
      if (!seenNames.has(lower)) {
        seenNames.add(lower);
        orderedNames.push(canonical);
      }
    }

    const groupIdByLower = new Map();
    for (const existing of connectionGroups.state?.value?.groups || []) {
      groupIdByLower.set(String(existing.name || "").trim().toLocaleLowerCase(), existing.id);
    }
    for (const name of orderedNames) {
      const lower = name.toLocaleLowerCase();
      if (groupIdByLower.has(lower)) continue;
      const created = connectionGroups.createGroup(name);
      if (created?.ok && created.group?.id) {
        groupIdByLower.set(lower, created.group.id);
        summary.groupsCreated += 1;
      }
    }

    for (const item of list) {
      const groupName = normalizeNavicatGroupName(item?.groupName);
      if (!groupName) continue;
      const groupId = groupIdByLower.get(groupName.toLocaleLowerCase());
      if (!groupId) continue;
      const record = buildImportedConnectionRecord(item);
      if (!record.host) continue;
      const memberKey = `saved:${savedConnectionKey(record)}`;
      if (connectionGroups.groupOf(memberKey)) continue;
      if (connectionGroups.assign(memberKey, groupId)) {
        summary.connectionsGrouped += 1;
      }
    }
  }

  // 2. Per-database table folders and 3. MySQL saved SQL queries.
  for (const item of list) {
    const record = buildImportedConnectionRecord(item);
    if (!record.host) continue;
    const key = savedConnectionKey(record);
    const connectionId = String(connectionIdByKey?.get?.(key) || "").trim();
    if (!connectionId) continue;

    if (tableFolders) {
      const folders = normalizeNavicatTableFolders(item?.tableFolders);
      for (const folder of folders) {
        const scoped = tableFolders.foldersFor(connectionId, folder.database);
        const existing = scoped.find((candidate) => (
          candidate.kind === USER_FOLDER_KIND
          && String(candidate.name || "").trim().toLocaleLowerCase() === folder.name.toLocaleLowerCase()
        ));
        if (existing) {
          const result = tableFolders.addTables(existing.id, folder.tableNames);
          const added = Number(result?.added || 0);
          if (added > 0) {
            summary.tableFoldersMerged += 1;
            summary.tablesAdded += added;
          }
        } else {
          const created = tableFolders.createFolder({
            connectionId,
            database: folder.database,
            name: folder.name,
            tableNames: folder.tableNames,
          });
          if (created?.ok) {
            summary.tableFoldersCreated += 1;
            summary.tablesAdded += folder.tableNames.length;
          }
        }
      }
    }

    if (sqlDocuments && record.kind === "mysql") {
      const queries = normalizeNavicatSqlQueries(item?.sqlQueries);
      for (const query of queries) {
        if (query.filePath && sqlDocuments.findByFilePath(query.filePath)) continue;
        const duplicate = (sqlDocuments.documents?.value || []).some((doc) => (
          String(doc.connectionId || "") === connectionId
          && String(doc.database || "") === query.database
          && String(doc.title || "") === query.title
          && String(doc.sql || "") === query.sql
        ));
        if (duplicate) continue;
        const created = sqlDocuments.createDocument({
          title: query.title,
          sql: query.sql,
          savedSql: query.sql,
          dirty: false,
          filePath: query.filePath,
          fileName: fileBasename(query.filePath),
          connectionId,
          database: query.database,
        });
        if (created) summary.sqlQueriesAdded += 1;
      }
    }
  }

  return summary;
}

export function isNavicatNcxFileName(fileName) {
  return /\.ncx$/i.test(String(fileName || "").trim());
}

export function isImportableNavicatKind(kind) {
  return IMPORTABLE_KINDS.has(normalizeConnectionKind(kind));
}

export function navicatConnectionKey(connection) {
  const kind = normalizeConnectionKind(connection?.kind, connection?.url);
  const defaults = CONNECTION_KINDS[kind];
  const host = String(connection?.host || "").trim();
  const port = String(connection?.port || defaults.defaultPort).trim();
  const username = String(connection?.username ?? "").trim() || defaults.defaultUser;
  return [kind, host, port, username].join(":");
}

export function injectPasswordIntoConnectionUrl(rawUrl, { username = "", password = "" } = {}) {
  const text = String(rawUrl || "").trim();
  if (!text) return "";
  try {
    const parsed = new URL(text);
    const trimmedUser = String(username || "").trim();
    if (trimmedUser && !parsed.username) parsed.username = trimmedUser;
    if (parsed.username) {
      parsed.password = String(password ?? "");
    }
    return parsed.toString();
  } catch {
    return text;
  }
}

export function buildImportedConnectionRecord(item, { passwordOverride } = {}) {
  const kind = normalizeConnectionKind(item?.kind, item?.url);
  const defaults = CONNECTION_KINDS[kind];
  const host = String(item?.host || "").trim();
  const port = String(item?.port || defaults.defaultPort).trim() || defaults.defaultPort;
  const username = String(item?.username ?? "").trim() || defaults.defaultUser;
  const hasOverride = passwordOverride !== undefined && passwordOverride !== null;
  const password = hasOverride ? String(passwordOverride) : String(item?.password ?? "");
  const database = String(item?.database || "").trim();
  const alias = String(item?.name || item?.alias || "").trim();

  let url = String(item?.url || "").trim();
  if (url) {
    if (hasOverride || (password && kind === "mongodb")) {
      url = injectPasswordIntoConnectionUrl(url, { username, password });
    }
  } else {
    url = buildConnectionUrl({ kind, host, port, username, password });
  }

  return {
    kind,
    host,
    port,
    username,
    password,
    database,
    alias,
    readOnly: false,
    url,
  };
}

export function hasConnectableCredentials(record) {
  const kind = normalizeConnectionKind(record?.kind, record?.url);
  if (!String(record?.host || "").trim()) return false;
  if (kind === "mongodb") {
    if (isMongoConnectionString(record?.url) || isMongoConnectionString(record?.host)) return true;
    return Boolean(String(record?.port || "").trim());
  }
  return Boolean(
    String(record?.port || "").trim() &&
    String(record?.username || "").trim() &&
    String(record?.password ?? "").length > 0,
  );
}

export function formatNavicatAddress(item) {
  const host = String(item?.host || "").trim();
  const port = String(item?.port || "").trim();
  const username = String(item?.username || "").trim();
  const endpoint = port ? `${host}:${port}` : host;
  return username ? `${username}@${endpoint}` : endpoint;
}

export function annotateNavicatCandidates(candidates = [], existingConnections = [], savedConnections = []) {
  const existingByKey = new Map();
  for (const saved of Array.isArray(savedConnections) ? savedConnections : []) {
    if (!saved?.host || saved.host === "configured") continue;
    existingByKey.set(navicatConnectionKey(saved), { id: "", connected: false });
  }
  for (const conn of Array.isArray(existingConnections) ? existingConnections : []) {
    if (!conn?.host || conn.host === "configured") continue;
    existingByKey.set(navicatConnectionKey(conn), {
      id: String(conn.id || ""),
      connected: Boolean(conn.connected),
    });
  }

  const seenBatchKeys = new Set();
  const result = [];
  for (const raw of Array.isArray(candidates) ? candidates : []) {
    const kind = normalizeConnectionKind(raw?.kind, raw?.url);
    if (!IMPORTABLE_KINDS.has(kind)) continue;
    const host = String(raw?.host || "").trim();
    if (!host) continue;
    const key = navicatConnectionKey({ ...raw, kind });
    const existing = existingByKey.get(key) || null;
    const duplicateInBatch = seenBatchKeys.has(key);
    seenBatchKeys.add(key);

    const groupName = normalizeNavicatGroupName(raw?.groupName);
    const tableFolders = normalizeNavicatTableFolders(raw?.tableFolders);
    const sqlQueries = kind === "mysql" ? normalizeNavicatSqlQueries(raw?.sqlQueries) : [];

    result.push({
      ...raw,
      kind,
      host,
      port: String(raw?.port || CONNECTION_KINDS[kind].defaultPort),
      username: String(raw?.username ?? ""),
      password: String(raw?.password ?? ""),
      database: String(raw?.database || ""),
      url: String(raw?.url || ""),
      warnings: Array.isArray(raw?.warnings) ? [...raw.warnings] : [],
      groupName,
      tableFolders,
      sqlQueries,
      hasExtras: Boolean(groupName || tableFolders.length > 0 || sqlQueries.length > 0),
      key,
      addressLabel: formatNavicatAddress(raw),
      alreadyExists: Boolean(existing),
      existingConnectionId: existing?.id || "",
      existingConnected: Boolean(existing?.connected),
      duplicateInBatch,
      defaultSelected: !existing && !duplicateInBatch,
    });
  }
  return result;
}
