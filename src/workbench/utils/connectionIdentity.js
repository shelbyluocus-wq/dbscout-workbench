import { CONNECTION_KINDS, normalizeConnectionKind } from "./connectionKinds.js";

// A saved connection is identified by kind, address and user. Its runtime id
// (`mysql-3`) is saved with it and handed back at startup, but a connection
// restored without it, or whose id another one holds, gets a new one, so
// settings that must survive that use this key.
export function savedConnectionKey(connection) {
  const kind = normalizeConnectionKind(connection?.kind);
  const defaultUser = CONNECTION_KINDS[kind].defaultUser;
  return [kind, connection?.host, connection?.port, connection?.username || defaultUser]
    .map((part) => String(part ?? "").trim())
    .join(":");
}

function hasSavedAddress(connection) {
  const host = String(connection?.host || "").trim();
  return Boolean(connection?.saved && host && host !== "configured");
}

// Stable identity of a sidebar connection: its saved address when it has one,
// otherwise its runtime id (connections configured outside the app).
export function connectionIdentityKey(connection) {
  if (!connection) return "";
  if (hasSavedAddress(connection)) return `saved:${savedConnectionKey(connection)}`;
  const id = String(connection.id || "").trim();
  return id ? `id:${id}` : "";
}

// Until the backend has registered a saved connection, it is listed under a
// `saved-…` stand-in rather than its runtime id.
export function isPlaceholderConnectionId(connectionId) {
  return String(connectionId || "").startsWith("saved-");
}

// Whether an id missing from the list may still belong to a saved connection
// waiting to be registered, rather than to one that no longer exists.
export function awaitingSavedConnections(connections) {
  return Array.isArray(connections) && connections.some((connection) => isPlaceholderConnectionId(connection?.id));
}
