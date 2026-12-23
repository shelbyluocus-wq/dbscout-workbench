import { computed, ref } from "vue";
import { t } from "../i18n/index.js";

/**
 * Searching and ticking tables in a function window (batch export, send).
 * "Select all" stands for every table, or for the results while a search is
 * active, and then leaves only those ticked.
 *
 * @param {{
 *   tables: import("vue").Ref<{ name: string, comment: string }[]>,
 *   isChosen: (name: string) => boolean,
 *   choose: (names: string[]) => void,
 * }} options
 */
export function useTableChoice({ tables, isChosen, choose }) {
  const query = ref("");
  const needle = computed(() => query.value.trim().toLowerCase());
  const searching = computed(() => Boolean(needle.value));

  const foundTables = computed(() => {
    if (!needle.value) return tables.value;
    return tables.value.filter((table) => (
      table.name.toLowerCase().includes(needle.value) || table.comment.toLowerCase().includes(needle.value)
    ));
  });

  const chosenAmongFound = computed(() => (
    foundTables.value.reduce((count, table) => count + (isChosen(table.name) ? 1 : 0), 0)
  ));
  const allChosen = computed({
    get: () => foundTables.value.length > 0 && chosenAmongFound.value === foundTables.value.length,
    set: (chosen) => choose(chosen ? foundTables.value.map((table) => table.name) : []),
  });
  const partlyChosen = computed(() => chosenAmongFound.value > 0 && !allChosen.value);

  const chooseAllLabel = computed(() => (
    searching.value
      ? t("batch.selectSearchResults", { count: foundTables.value.length })
      : t("batch.selectAll")
  ));

  return { query, searching, foundTables, allChosen, partlyChosen, chooseAllLabel };
}
