import { readonly, ref } from "vue";

// Whether databases and empty pages show cat's eyes. Off unless somebody turns
// them on; while they are off, nothing about them is loaded or painted.
export const CAT_EYES_STORAGE_KEY = "dbscout_cat_eyes";

function readPreference() {
  try {
    return globalThis.localStorage?.getItem(CAT_EYES_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

const catEyes = ref(readPreference());

// Other windows of the workbench follow.
globalThis.addEventListener?.("storage", (event) => {
  if (event.key === CAT_EYES_STORAGE_KEY || event.key === null) catEyes.value = readPreference();
});

function setCatEyes(on) {
  catEyes.value = Boolean(on);
  try {
    globalThis.localStorage?.setItem(CAT_EYES_STORAGE_KEY, on ? "1" : "0");
  } catch {
    // Persistence blocked: it still applies to this session.
  }
}

export function useCatEyes() {
  return { catEyes: readonly(catEyes), setCatEyes };
}
