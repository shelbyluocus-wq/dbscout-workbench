import { randomUUID } from "node:crypto";

const TTL_MS = 15 * 60 * 1000;
const MAX_ENTRIES = 50;

// Keeps what was previewed, so that applying it takes an id instead of the whole
// draft again. The desktop still receives the exact draft and signatures, and
// still refuses them when the table has changed since.
export function createPreviewStore(now = Date.now) {
  const entries = new Map();

  function sweep() {
    for (const [id, entry] of entries) {
      if (entry.expiresAt <= now()) entries.delete(id);
    }
    while (entries.size > MAX_ENTRIES) entries.delete(entries.keys().next().value);
  }

  return {
    remember(kind, target, request) {
      const previewId = randomUUID();
      entries.set(previewId, { kind, target, request, expiresAt: now() + TTL_MS });
      sweep();
      return previewId;
    },
    // The caller names the target again: an id mixed up between two previews
    // must not change the wrong table.
    recall(kind, previewId, target) {
      sweep();
      const entry = entries.get(previewId);
      if (!entry || entry.kind !== kind) throw new Error("预览不存在或已过期，请重新预览并向用户确认");
      for (const [field, value] of Object.entries(entry.target)) {
        if (target[field] !== value) throw new Error(`${field} 与预览时不一致，请重新预览并向用户确认`);
      }
      return entry.request;
    },
    forget: (previewId) => entries.delete(previewId),
  };
}
