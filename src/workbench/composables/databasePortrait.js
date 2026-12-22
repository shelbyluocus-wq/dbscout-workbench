import { shallowReadonly, shallowRef } from "vue";

// The database whose home is in front, for the eye the inspector shows beside it
// (cat eyes switched on). One per window.
const portrait = shallowRef(null);

/** portrait: { id, place, name, title, tables, color, select(name) } or null. */
export function useDatabasePortrait() {
  return {
    portrait: shallowReadonly(portrait),
    present(next) {
      portrait.value = next;
    },
    // A home that has left the front must not take down its successor.
    withdraw(id) {
      if (portrait.value?.id === id) portrait.value = null;
    },
  };
}
