import { reactive, readonly, shallowReadonly, shallowRef } from "vue";

// The eye beside a database's table list and the list itself look at the same
// thing. The home in front publishes its portrait here; whichever side is
// pointed at names the table, and the other side answers. One per window.
const portrait = shallowRef(null);
const gaze = reactive({ table: "", from: "" });

// The tables each database had when its home was last in front, so that its eye
// is the same one where it opens away from its home (the label on a switch).
const seen = new Map();
const SEEN_LIMIT = 24;
const seenKey = (connectionId, database) => `${connectionId ?? ""}\u001f${database ?? ""}`;

function remember({ connectionId, name, tables }) {
  const key = seenKey(connectionId, name);
  seen.delete(key);
  seen.set(key, tables || []);
  if (seen.size > SEEN_LIMIT) seen.delete(seen.keys().next().value);
}

/** Tables of a database whose home has been looked at in this window. */
export function seenTables(connectionId, database) {
  return seen.get(seenKey(connectionId, database)) || [];
}

/**
 * portrait: { id, connectionId, name, title, tables, freshNames, color,
 * select(name) } of the home in front, or null. gaze.table is the table being
 * pointed at, gaze.from says where ("list" or "eye"), so a side can ignore its
 * own pointing.
 */
export function useDatabaseGaze() {
  return {
    portrait: shallowReadonly(portrait),
    gaze: readonly(gaze),
    present(next) {
      if (portrait.value?.id !== next?.id) lookAway();
      portrait.value = next;
      if (next) remember(next);
    },
    // A home that has left the front must not take down its successor.
    withdraw(id) {
      if (portrait.value?.id !== id) return;
      lookAway();
      portrait.value = null;
    },
    lookAt(table, from) {
      gaze.table = table || "";
      gaze.from = gaze.table ? from : "";
    },
  };
}

function lookAway() {
  gaze.table = "";
  gaze.from = "";
}
