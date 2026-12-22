<script setup>
import { t } from "../i18n/index.js";
import { computed, inject, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  ArrowLeft,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Maximize2,
  Minimize2,
  RotateCcw,
  Search,
  TriangleAlert,
} from "lucide-vue-next";
import {
  loadFullComparisonToCompletion,
  useBatchComparisonFullRows,
} from "../composables/useBatchComparisonFullRows.js";
import { useBatchComparisonSearch } from "../composables/useBatchComparisonSearch.js";
import {
  applyExitFullscreen,
  applyTableSelectionToFullscreen,
  createTableComparisonFullscreen,
  isTableFullscreenFocused,
  isTableStage as readTableStage,
  resetTableComparisonFullscreen,
  toggleGlobalFullscreen,
  toggleTableFullscreen as nextTableFullscreen,
} from "../composables/tableComparisonFullscreen.js";
import BatchImportDiffGrid from "./BatchImportDiffGrid.vue";
import SegmentedControl from "./SegmentedControl.vue";
import ToolbarSplitButton from "./ToolbarSplitButton.vue";
import { rowStateLabel } from "../utils/comparisonLabels.js";
import {
  COMPARISON_TABLE_NAV_WIDTH_STORAGE_KEY,
  DEFAULT_COMPARISON_PANE_RATIO,
  MAX_COMPARISON_TABLE_NAV_WIDTH,
  MIN_COMPARISON_TABLE_NAV_WIDTH,
  clampComparisonTableNavWidth,
  comparisonTableNavGridStyle,
  comparisonTableNavResizerStyle,
  comparisonTableNavWidthFromClientX,
  comparisonTableNavWidthFromKey,
  readStoredComparisonTableNavWidth,
} from "../utils/comparisonPaneSplit.js";

const props = defineProps({
  comparison: { type: Object, required: true },
});

const emit = defineEmits(["fullscreen-change"]);
const theme = inject("theme", ref("light"));

const viewMode = ref("differences");
const showPrimaryKeys = ref(true);
const fullscreen = ref(createTableComparisonFullscreen());
const isFullscreen = computed(() => fullscreen.value.isFullscreen);
const isTableStage = computed(() => readTableStage(fullscreen.value));
const activeFilter = ref("all");
const activeTable = ref("");
const widthResetToken = ref(0);
const searchInputRef = ref(null);
const searchModeMenuOpen = ref(false);
const comparisonBodyRef = ref(null);
const detailsRef = ref(null);
const tableNavWidth = ref(readStoredComparisonTableNavWidth(null));
const tableNavHostWidth = ref(0);
const isTableNavResizing = ref(false);
const paneRatio = ref(DEFAULT_COMPARISON_PANE_RATIO);
let removeTableNavDragListeners = null;
let stackedScrollTop = 0;

const viewModes = computed(() => [
  { value: "all", label: t('m_5ba072f49bd5') },
  { value: "differences", label: t('m_222ac5d1aeaa') },
]);
// How many there are of each kind in what is shown. Rows that stay as they are
// can only be listed among all rows, and nobody needs to read that no row failed.
const filterOptions = computed(() => {
  const states = ["inserted", "updated", "deleted"];
  if (viewMode.value === "all") states.push("unchanged");
  if (Number(props.comparison.summary.errors || 0)) states.push("error");
  return [
    { value: "all", label: t("search.kind.all") },
    ...states.map((value) => ({
      value,
      label: rowStateLabel(value),
      icon: value === "error" ? TriangleAlert : undefined,
    })),
  ].map((option) => ({ ...option, count: filterCount(option.value) }));
});

const tableBySheet = computed(() =>
  new Map((props.comparison.tables || []).map((table) => [table.sheetName, table])),
);
const selectedTable = computed(() => tableBySheet.value.get(activeTable.value) || null);
const searchScopeTable = computed(() => (
  selectedTable.value
  || ((props.comparison.tables || []).length === 1 ? props.comparison.tables[0] : null)
));
const canSearchCurrentTable = computed(() => Boolean(searchScopeTable.value));
const { loadMore: loadFullRows, stateFor: fullStateFor } = useBatchComparisonFullRows(
  () => props.comparison,
);
const currentFullState = computed(() => (
  selectedTable.value ? fullStateFor(selectedTable.value) : null
));

// Once a table is there as a whole, nothing needs to be said about loading it.
const stillLoading = computed(() => (
  viewMode.value === "all"
  && Boolean(currentFullState.value)
  && (!currentFullState.value.complete || Boolean(currentFullState.value.error || searchError.value))
));

const changeCount = computed(() =>
  Number(props.comparison.summary.inserted || 0)
  + Number(props.comparison.summary.updated || 0)
  + Number(props.comparison.summary.deleted || 0)
);
const statusNote = computed(() => {
  const cancelled = props.comparison.status === "cancelled";
  if (props.comparison.stale) return t(cancelled ? "comparison.staleCancelled" : "comparison.stale");
  return cancelled ? t("comparison.cancelled") : "";
});

function tableTotal(table, includeUnchanged = false) {
  const statuses = includeUnchanged
    ? ["inserted", "updated", "deleted", "unchanged", "errors"]
    : ["inserted", "updated", "deleted", "errors"];
  return statuses.reduce((sum, status) => sum + Number(table?.[status] || 0), 0);
}

const modeRows = computed(() => {
  if (viewMode.value === "differences") return props.comparison.rows || [];
  const table = selectedTable.value;
  if (!table) return [];
  const loaded = currentFullState.value?.rows || [];
  const errors = (props.comparison.rows || []).filter(
    (row) => row.sheetName === table.sheetName && row.status === "error",
  );
  return [...loaded, ...errors];
});

// By table, so that choosing a table or filling the window hands the grids the
// same lists again and they stay where they are.
const rowsBySheet = computed(() => {
  const groups = new Map();
  for (const row of modeRows.value) {
    if (activeFilter.value !== "all" && row.status !== activeFilter.value) continue;
    if (!groups.has(row.sheetName)) groups.set(row.sheetName, []);
    groups.get(row.sheetName).push(row);
  }
  return groups;
});

const searchScopeRows = computed(() => (
  rowsBySheet.value.get(searchScopeTable.value?.sheetName) || []
));
const searchScopeColumns = computed(() => searchScopeTable.value?.columns || []);
const searchScopeKey = computed(() => [
  props.comparison.runId,
  viewMode.value,
  searchScopeTable.value?.sheetName || "",
  activeFilter.value,
].join("\x1f"));

async function ensureCurrentSearchScopeComplete() {
  if (viewMode.value !== "all") {
    return { complete: !props.comparison.truncated, error: "" };
  }
  const table = searchScopeTable.value;
  if (!table) return { complete: true, error: "" };
  const searchText = query.value.trim();
  const sheetName = table.sheetName;
  const state = await loadFullComparisonToCompletion(
    table,
    loadFullRows,
    fullStateFor,
    () => (
      Boolean(searchText)
      && query.value.trim() === searchText
      && viewMode.value === "all"
      && searchScopeTable.value?.sheetName === sheetName
    ),
  );
  return { complete: state.complete, error: state.error };
}

const {
  query,
  mode: searchMode,
  activeSearchMatch,
  hasSearchMatches,
  searchHitSummary,
  searching: searchInProgress,
  error: searchError,
  runSearchNow,
  setMode: setSearchMode,
  goToNextSearchMatch,
  goToPreviousSearchMatch,
} = useBatchComparisonSearch({
  rows: searchScopeRows,
  columns: searchScopeColumns,
  showPrimaryKeys,
  scopeKey: searchScopeKey,
  canSearch: canSearchCurrentTable,
  prepareSearch: ensureCurrentSearchScopeComplete,
});

const searchModeItems = computed(() => [
  { id: "continuous", label: t('m_53b333e7b09d'), hint: t('m_93fe28912909') },
  { id: "exact", label: t('m_235532a9c16b'), hint: t('m_6b3862236d51') },
  { id: "fuzzy", label: t('m_36bab7a3de7f'), hint: t('m_518505e811fe') },
].map((item) => ({ ...item, checkable: true, checked: item.id === searchMode.value })));
const searchModeLabel = computed(() => (
  searchModeItems.value.find((item) => item.checked)?.label || ""
));

function filterCount(status) {
  const table = activeTable.value ? selectedTable.value : null;
  if (viewMode.value === "all") {
    if (!table) return 0;
    if (status === "all") return tableTotal(table, true);
    if (status === "error") return Number(table.errors || 0);
    return Number(table[status] || 0);
  }
  const summary = table || props.comparison.summary;
  if (status === "all") return tableTotal(summary, false);
  if (status === "error") return Number(summary.errors || 0);
  return Number(summary[status] || 0);
}

const visibleSections = computed(() => {
  const focusedSheet = isTableStage.value ? fullscreen.value.focusedSheet : "";
  const sections = [];
  for (const table of props.comparison.tables || []) {
    if (focusedSheet && table.sheetName !== focusedSheet) continue;
    if (!focusedSheet && activeTable.value && table.sheetName !== activeTable.value) continue;
    const rows = rowsBySheet.value.get(table.sheetName) || [];
    if (!rows.length && !focusedSheet) continue;
    sections.push({
      sheetName: table.sheetName,
      tableName: table.tableName || table.sheetName,
      columns: Array.isArray(table.columns) ? table.columns : [],
      columnWidthKey: [
        table.fullComparison?.connectionId,
        table.fullComparison?.database,
        table.tableName || table.sheetName,
      ].filter(Boolean).join("\x1f"),
      rows,
    });
  }
  return sections;
});

const focusedTable = computed(() =>
  tableBySheet.value.get(fullscreen.value.focusedSheet) || selectedTable.value,
);
const focusedTableName = computed(() =>
  focusedTable.value?.tableName || focusedTable.value?.sheetName || "",
);
const tableStageList = computed(() => props.comparison.tables || []);
const tableStageIndex = computed(() =>
  tableStageList.value.findIndex((table) => table.sheetName === fullscreen.value.focusedSheet),
);
// A list of one table would only repeat what is beside it.
const showsTableNav = computed(() => (
  !isTableStage.value && (props.comparison.tables || []).length > 1
));
const isStacked = computed(() => visibleSections.value.length > 1);

const visibleTableNavWidth = computed(() => (
  clampComparisonTableNavWidth(tableNavWidth.value, tableNavHostWidth.value)
));
const tableNavBodyStyle = computed(() => (
  showsTableNav.value
    ? comparisonTableNavGridStyle(visibleTableNavWidth.value)
    : undefined
));
const tableNavResizerStyle = computed(() => (
  comparisonTableNavResizerStyle(visibleTableNavWidth.value)
));

function currentTableNavHostWidth() {
  const width = comparisonBodyRef.value?.getBoundingClientRect?.().width;
  return Number.isFinite(width) && width > 0 ? width : tableNavHostWidth.value;
}

function syncTableNavHostWidth() {
  tableNavHostWidth.value = currentTableNavHostWidth();
}

function loadTableNavWidth() {
  try {
    tableNavWidth.value = readStoredComparisonTableNavWidth(
      globalThis.localStorage?.getItem(COMPARISON_TABLE_NAV_WIDTH_STORAGE_KEY),
    );
  } catch {
    tableNavWidth.value = readStoredComparisonTableNavWidth(null);
  }
}

function saveTableNavWidth() {
  try {
    globalThis.localStorage?.setItem(
      COMPARISON_TABLE_NAV_WIDTH_STORAGE_KEY,
      String(tableNavWidth.value),
    );
  } catch {
    // Width persistence is optional; dragging still works for this view.
  }
}

function finishTableNavResize() {
  removeTableNavDragListeners?.();
  removeTableNavDragListeners = null;
  isTableNavResizing.value = false;
  globalThis.document?.body?.classList?.remove("wb-is-pane-resizing");
  if (globalThis.document?.body?.style) {
    globalThis.document.body.style.cursor = "";
    globalThis.document.body.style.userSelect = "";
  }
}

function onTableNavResizerPointerDown(event) {
  if (event.button !== 0) return;
  event.preventDefault();
  finishTableNavResize();
  syncTableNavHostWidth();

  const rect = comparisonBodyRef.value?.getBoundingClientRect?.();
  if (!rect || rect.width <= 0) return;

  isTableNavResizing.value = true;
  globalThis.document?.body?.classList?.add("wb-is-pane-resizing");
  if (globalThis.document?.body?.style) {
    globalThis.document.body.style.cursor = "col-resize";
    globalThis.document.body.style.userSelect = "none";
  }

  const onMove = (moveEvent) => {
    tableNavWidth.value = comparisonTableNavWidthFromClientX(moveEvent.clientX, rect);
  };
  const onUp = () => {
    finishTableNavResize();
    saveTableNavWidth();
  };

  globalThis.window?.addEventListener("pointermove", onMove);
  globalThis.window?.addEventListener("pointerup", onUp, { once: true });
  removeTableNavDragListeners = () => {
    globalThis.window?.removeEventListener("pointermove", onMove);
    globalThis.window?.removeEventListener("pointerup", onUp);
  };
}

function resetTableNavWidth() {
  tableNavWidth.value = readStoredComparisonTableNavWidth(null);
  saveTableNavWidth();
}

function onTableNavResizerKeydown(event) {
  if (event.key === "Home") {
    event.preventDefault();
    resetTableNavWidth();
    return;
  }
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  event.preventDefault();
  syncTableNavHostWidth();
  tableNavWidth.value = comparisonTableNavWidthFromKey(
    visibleTableNavWidth.value,
    event.key,
    { shift: event.shiftKey, hostWidth: tableNavHostWidth.value },
  );
  saveTableNavWidth();
}

function sectionSummaryText(table) {
  return [["inserted"], ["updated"], ["deleted"], ["unchanged"], ["error", "errors"]]
    .map(([state, field = state]) => [state, Number(table?.[field] || 0)])
    .filter(([state, count]) => count && (state !== "unchanged" || viewMode.value === "all"))
    .map(([state, count]) => `${rowStateLabel(state)} ${count}`)
    .join(" · ");
}

function switchMode(mode) {
  viewMode.value = mode;
  activeFilter.value = "all";
  if (mode === "all" && !activeTable.value) {
    activeTable.value = props.comparison.tables?.[0]?.sheetName || "";
  }
}

function selectTable(sheetName) {
  activeTable.value = sheetName;
  activeFilter.value = "all";
  fullscreen.value = applyTableSelectionToFullscreen(fullscreen.value, sheetName);
}

function applyFullscreenResult(result) {
  // Back among all tables, one stands where one left.
  if (isStacked.value) stackedScrollTop = detailsRef.value?.scrollTop || 0;
  nextTick(() => {
    if (isStacked.value && detailsRef.value) detailsRef.value.scrollTop = stackedScrollTop;
  });
  if (result.restoreTable !== null) activeTable.value = result.restoreTable;
  else if (result.state.focusedSheet) activeTable.value = result.state.focusedSheet;
  fullscreen.value = result.state;
}

function isTableFocused(sheetName) {
  return isTableFullscreenFocused(fullscreen.value, sheetName);
}

function selectSearchMode(mode) {
  setSearchMode(mode);
  searchModeMenuOpen.value = false;
}

function focusComparisonSearch() {
  if (!canSearchCurrentTable.value) return;
  searchInputRef.value?.focus();
  searchInputRef.value?.select?.();
}

function onSearchShortcut(event) {
  if (!(event.ctrlKey || event.metaKey) || event.altKey || String(event.key).toLowerCase() !== "f") return;
  event.preventDefault();
  event.stopImmediatePropagation();
  focusComparisonSearch();
}

async function loadSelectedFullRows() {
  const table = selectedTable.value;
  if (!table) return;
  await loadFullRows(table);
  if (query.value.trim()) await runSearchNow();
}

function toggleFullscreen() {
  applyFullscreenResult(toggleGlobalFullscreen(fullscreen.value));
}

function toggleTableFullscreen(sheetName) {
  applyFullscreenResult(nextTableFullscreen(fullscreen.value, sheetName, activeTable.value));
}

function exitTableStage() {
  applyFullscreenResult(applyExitFullscreen(fullscreen.value));
}

function focusAdjacentTable(delta) {
  const next = tableStageList.value[tableStageIndex.value + delta];
  if (!next) return;
  selectTable(next.sheetName);
}

function onFullscreenKeydown(event) {
  if (!isFullscreen.value || event.key !== "Escape") return;
  event.preventDefault();
  event.stopImmediatePropagation();
  applyFullscreenResult(applyExitFullscreen(fullscreen.value));
}

watch(isFullscreen, (open) => {
  document.documentElement.classList.toggle("wb-comparison-fullscreen-open", open);
  if (open) window.addEventListener("keydown", onFullscreenKeydown, true);
  else window.removeEventListener("keydown", onFullscreenKeydown, true);
  emit("fullscreen-change", open);
  nextTick(syncTableNavHostWidth);
});

watch(
  [viewMode, activeTable, () => props.comparison.runId],
  async ([mode, sheetName]) => {
    if (mode !== "all" || !sheetName) return;
    await nextTick();
    const table = selectedTable.value;
    if (table && !fullStateFor(table).rows.length) loadFullRows(table);
  },
);

onMounted(() => {
  loadTableNavWidth();
  nextTick(syncTableNavHostWidth);
  window.addEventListener("keydown", onSearchShortcut, true);
  window.addEventListener("resize", syncTableNavHostWidth);
});

watch(
  () => props.comparison.runId,
  () => {
    viewMode.value = "differences";
    showPrimaryKeys.value = true;
    fullscreen.value = resetTableComparisonFullscreen();
    activeFilter.value = "all";
    activeTable.value = "";
    query.value = "";
    searchModeMenuOpen.value = false;
    widthResetToken.value += 1;
  },
);

onBeforeUnmount(() => {
  finishTableNavResize();
  document.documentElement.classList.remove("wb-comparison-fullscreen-open");
  window.removeEventListener("keydown", onFullscreenKeydown, true);
  window.removeEventListener("keydown", onSearchShortcut, true);
  window.removeEventListener("resize", syncTableNavHostWidth);
  if (isFullscreen.value) emit("fullscreen-change", false);
});
</script>

<template>
  <Teleport to="body" :disabled="!isFullscreen">
    <section
      class="wb-batch-comparison"
      :class="{
        'is-fullscreen': isFullscreen && !isTableStage,
        'is-table-stage': isTableStage,
        'wb-floating-themed': isFullscreen,
      }"
      :data-theme="isFullscreen ? theme : undefined"
      :aria-label="isTableStage ? t('comparison.ofTable', { table: focusedTableName }) : t('m_d268438c2df3')"
    >
      <header v-if="isTableStage" class="wb-table-stage-bar" data-tauri-drag-region>
        <button type="button" class="wb-table-stage-back" @click="exitTableStage">
          <ArrowLeft :size="14" aria-hidden="true" /> {{ t('m_19a3c62feaa8') }} </button>
        <div class="wb-table-stage-identity" data-tauri-drag-region>
          <strong>{{ focusedTableName }}</strong>
        </div>
        <div v-if="tableStageList.length > 1" class="wb-table-stage-switch" role="group" :aria-label="t('m_eaef9afa35d7')">
          <button
            type="button"
            class="wb-dialog-icon-button"
            :disabled="tableStageIndex <= 0"
            :aria-label="t('m_874968d08de3')"
            :title="t('m_874968d08de3')"
            @click="focusAdjacentTable(-1)"
          >
            <ChevronLeft :size="15" aria-hidden="true" />
          </button>
          <span>{{ tableStageIndex + 1 }} / {{ tableStageList.length }}</span>
          <button
            type="button"
            class="wb-dialog-icon-button"
            :disabled="tableStageIndex >= tableStageList.length - 1"
            :aria-label="t('m_0518896c5d71')"
            :title="t('m_0518896c5d71')"
            @click="focusAdjacentTable(1)"
          >
            <ChevronRight :size="15" aria-hidden="true" />
          </button>
        </div>
      </header>

      <div class="wb-dialog-toolbar wb-batch-comparison-toolbar" :data-tauri-drag-region="isFullscreen || undefined">
        <SegmentedControl
          :model-value="viewMode"
          :options="viewModes"
          :label="t('m_a71d3d253f7c')"
          @update:model-value="switchMode"
        />
        <SegmentedControl
          v-model="activeFilter"
          class="wb-batch-comparison-filters"
          :options="filterOptions"
          :label="t('m_17a7acd935b4')"
        />
        <span v-if="viewMode === 'differences' && filterCount('unchanged')" class="wb-dialog-count">
          {{ rowStateLabel("unchanged") }} {{ filterCount("unchanged") }}
        </span>
        <label class="wb-dialog-check">
          <input v-model="showPrimaryKeys" type="checkbox" />
          <span>{{ t('m_0588473ca74a') }}</span>
        </label>

        <div class="wb-batch-comparison-tools">
          <div
            class="wb-table-search-field wb-batch-comparison-search"
            :class="{
              'has-matches': hasSearchMatches,
              'is-searching': searchInProgress,
              'is-mode-open': searchModeMenuOpen,
            }"
          >
            <Search class="wb-table-search-field-icon" :size="15" aria-hidden="true" />
            <input
              ref="searchInputRef"
              v-model="query"
              type="search"
              class="wb-table-search-field-input"
              :disabled="!canSearchCurrentTable"
              :placeholder="isTableStage ? t('m_afa8c38c8722') : t('m_ec5bc63d86be')"
              :title="canSearchCurrentTable || isTableStage ? '' : t('m_96da20d125f4')"
              :aria-label="t('comparison.searchField', { mode: searchModeLabel })"
              @keydown.enter.prevent="goToNextSearchMatch"
            />
            <div class="wb-search-aux" aria-live="polite">
              <span v-if="searchInProgress" class="wb-batch-comparison-searching">{{ t('m_e3f404a27945') }}</span>
              <span v-else-if="hasSearchMatches" class="wb-search-nav-inline" role="group" :aria-label="t('m_8ca869f0b453')">
                <button
                  type="button"
                  class="wb-search-nav-icon"
                  :aria-label="t('m_64d57ad378df')"
                  :title="t('m_64d57ad378df')"
                  @click="goToPreviousSearchMatch"
                >
                  <ChevronUp :size="18" :stroke-width="2" aria-hidden="true" />
                </button>
                <button
                  type="button"
                  class="wb-search-nav-icon"
                  :aria-label="t('m_84cb6a31b9f5')"
                  :title="t('m_84cb6a31b9f5')"
                  @click="goToNextSearchMatch"
                >
                  <ChevronDown :size="18" :stroke-width="2" aria-hidden="true" />
                </button>
              </span>
              <span
                v-if="searchHitSummary.label && !searchInProgress"
                class="wb-search-hit-count"
                :title="t('comparison.hits', { hits: searchHitSummary.label })"
              >{{ searchHitSummary.label }}</span>
            </div>
            <ToolbarSplitButton
              class="wb-search-mode-control"
              :label="searchModeLabel"
              :menu-label="t('m_6ff93bc2bb48')"
              menu-class="wb-batch-comparison-search-menu"
              primary-opens-menu
              single-trigger
              :primary-disabled="!canSearchCurrentTable"
              :menu-disabled="!canSearchCurrentTable"
              :open="searchModeMenuOpen"
              :items="searchModeItems"
              @toggle="searchModeMenuOpen = !searchModeMenuOpen"
              @close="searchModeMenuOpen = false"
              @select="selectSearchMode"
            />
          </div>
          <button
            type="button"
            class="wb-dialog-icon-button"
            :title="t('m_95902143ec62')"
            :aria-label="t('m_95902143ec62')"
            @click="widthResetToken += 1"
          >
            <RotateCcw :size="15" aria-hidden="true" />
          </button>
          <button
            v-if="!isTableStage"
            type="button"
            class="wb-dialog-icon-button"
            :title="isFullscreen ? t('m_0f1505b6ad3f') : t('m_9216be4724a9')"
            :aria-label="isFullscreen ? t('m_0f1505b6ad3f') : t('m_9216be4724a9')"
            @click="toggleFullscreen"
          >
            <Minimize2 v-if="isFullscreen" :size="15" aria-hidden="true" />
            <Maximize2 v-else :size="15" aria-hidden="true" />
          </button>
        </div>
      </div>

      <div
        ref="comparisonBodyRef"
        class="wb-batch-comparison-body"
        :class="{ 'is-table-nav-resizing': isTableNavResizing }"
        :style="tableNavBodyStyle"
      >
        <nav v-if="showsTableNav" class="wb-batch-comparison-tables" :aria-label="t('m_2b76cec42b33')">
          <button
            v-if="viewMode === 'differences'"
            type="button"
            class="wb-dialog-row"
            :class="{ 'is-chosen': activeTable === '' }"
            :aria-pressed="activeTable === ''"
            @click="selectTable('')"
          >
            <span class="wb-dialog-row-name">{{ t('m_5b3cada47ef8') }}</span>
            <span class="wb-dialog-count">{{ comparison.detailTotal }}</span>
          </button>
          <button
            v-for="table in comparison.tables"
            :key="table.sheetName"
            type="button"
            class="wb-dialog-row"
            :class="{ 'is-chosen': activeTable === table.sheetName }"
            :aria-pressed="activeTable === table.sheetName"
            :title="table.tableName"
            @click="selectTable(table.sheetName)"
          >
            <span class="wb-dialog-row-name">{{ table.tableName }}</span>
            <span class="wb-dialog-count">{{ tableTotal(table, viewMode === "all") }}</span>
          </button>
        </nav>
        <div
          v-if="showsTableNav"
          class="wb-batch-comparison-table-resizer"
          :style="tableNavResizerStyle"
          role="separator"
          tabindex="0"
          aria-orientation="vertical"
          :aria-label="t('m_9271fcdc3e87')"
          :aria-valuemin="MIN_COMPARISON_TABLE_NAV_WIDTH"
          :aria-valuemax="MAX_COMPARISON_TABLE_NAV_WIDTH"
          :aria-valuenow="visibleTableNavWidth"
          :title="t('m_7b46cfaadaaa')"
          @pointerdown.stop.prevent="onTableNavResizerPointerDown"
          @dblclick.stop.prevent="resetTableNavWidth"
          @keydown="onTableNavResizerKeydown"
        ></div>

        <div ref="detailsRef" class="wb-batch-comparison-details" :class="{ 'is-stacked': isStacked }">
          <p v-if="statusNote" class="wb-dialog-hint is-warning" role="status">{{ statusNote }}</p>
          <p v-if="viewMode === 'differences' && comparison.truncated" class="wb-dialog-hint is-warning" role="status">
            {{ t("comparison.truncated", { shown: comparison.rows.length, total: comparison.detailTotal }) }}
          </p>
          <p v-if="viewMode !== 'all' && searchError" class="wb-dialog-hint is-problem" role="status">
            {{ searchError }}
          </p>
          <div v-if="stillLoading" class="wb-batch-comparison-load-state" role="status">
            <span>{{ t("comparison.loaded", { shown: currentFullState.rows.length, total: currentFullState.total }) }}</span>
            <span v-if="query && searchInProgress && !currentFullState.complete">{{ t('m_e75a8e933fad') }}</span>
            <span v-if="currentFullState.error" class="is-problem">{{ currentFullState.error }}</span>
            <span v-else-if="searchError" class="is-problem">{{ searchError }}</span>
            <button
              v-if="!currentFullState.complete"
              type="button"
              class="wb-dialog-link"
              :disabled="currentFullState.loading"
              @click="loadSelectedFullRows"
            >
              {{ currentFullState.loading ? t('m_21bd738e0d71') : (currentFullState.error ? t('m_b8784c8dd563') : t('m_31274b7ae0f9')) }}
            </button>
          </div>
          <template v-if="visibleSections.length">
            <section
              v-for="section in visibleSections"
              :key="section.sheetName"
              class="wb-batch-diff-section"
              :class="{ 'is-table-fullscreen': isTableFocused(section.sheetName) }"
            >
              <header v-if="!isTableStage" class="wb-dialog-section-head wb-batch-diff-section-header">
                <strong>{{ section.tableName }}</strong>
                <span v-if="isStacked">{{ sectionSummaryText(tableBySheet.get(section.sheetName)) }}</span>
                <button
                  type="button"
                  class="wb-dialog-icon-button wb-batch-diff-section-expand"
                  :title="t('m_b8b2c74d49e7')"
                  :aria-label="t('comparison.viewTable', { table: section.tableName })"
                  @click="toggleTableFullscreen(section.sheetName)"
                >
                  <Maximize2 :size="14" aria-hidden="true" />
                </button>
              </header>
              <BatchImportDiffGrid
                v-model:pane-ratio="paneRatio"
                :table-name="section.tableName"
                :column-width-key="section.columnWidthKey"
                :columns="section.columns"
                :rows="section.rows"
                :stacked="isStacked"
                :fullscreen="isFullscreen"
                :show-primary-keys="showPrimaryKeys"
                :width-reset-token="widthResetToken"
                :search-query="query"
                :search-mode="searchMode"
                :active-search-match="activeSearchMatch"
              />
            </section>
          </template>
          <div v-else class="wb-dialog-empty">
            <span v-if="viewMode === 'all' && currentFullState?.loading">{{ t('m_4a96c2a8690d') }}</span>
            <span v-else>{{ changeCount || comparison.summary.errors || viewMode === "all" ? t('m_21c45450d03a') : t('m_45392bc56566') }}</span>
          </div>
        </div>
      </div>
    </section>
  </Teleport>
</template>
