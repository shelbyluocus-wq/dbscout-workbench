import { computed, ref, shallowRef } from "vue";
import { columnName } from "../utils/normalize.js";
import { remapColumnIndex } from "../utils/columnOrder.js";
import { displayCellValue, storedCellValue } from "../utils/cellDisplay.js";
import { tabRows } from "../rowStore.js";
import { createSearchPredicate, matchSearchText } from "../utils/searchMatch.js";
import { getEditMutationVersion } from "../editState.js";
import { buildRowKey } from "../utils/rowIdentity.js";
import { createRowIndex } from "../utils/rowIndex.js";
import { normalizeTableFilterMode } from "../utils/tableFilterMode.js";

export function cellMatchesSearch(value, query, mode = "fuzzy") {
  return matchSearchText(value, query, { mode }).matched;
}

const searchCacheByTab = new WeakMap();

function traceTableSearchPhase(phase) {
  const trace = globalThis.__DBSCOUT_TABLE_SEARCH_TRACE__;
  if (!Array.isArray(trace)) return;
  trace.push({ phase, at: globalThis.performance?.now?.() ?? Date.now() });
}

function searchColumnNames(tab) {
  return (Array.isArray(tab?.columns) ? tab.columns : []).map(columnName);
}

export function resolveSearchMatchColumnIndex(tab, match, fallbackNames = []) {
  const names = searchColumnNames(tab);
  const named = String(match?.columnName || match?.column || "").trim();
  if (named) {
    const index = names.indexOf(named);
    if (index >= 0) return index;
  }
  const previousNames = Array.isArray(fallbackNames) && fallbackNames.length ? fallbackNames : names;
  const mapped = remapColumnIndex(previousNames, names, Number(match?.columnIndex));
  if (mapped >= 0) return mapped;
  const fallback = Number(match?.columnIndex);
  return Number.isInteger(fallback) && fallback >= 0 ? fallback : 0;
}

function searchCacheSignature(editState, tab, query, mode, columns) {
  return [
    tab?.id || "",
    tab?.tableKey || tab?.tableName || "",
    query,
    mode,
    columns.join("\u001f"),
    getEditMutationVersion(editState),
    Math.max(0, Math.floor(Number(tab?.rowWindowOffset) || 0)),
  ].join("\u001e");
}

function prepareScan(editState, tab, query, displayValue = displayCellValue) {
  const rows = tabRows(tab);
  const columns = searchColumnNames(tab);
  const mode = normalizeTableFilterMode(tab.filterMode);
  const signature = searchCacheSignature(editState, tab, query, mode, columns);
  const prefix = tab.rowStore.prefixGeneration ?? tab.dataVersion;
  let cache = searchCacheByTab.get(tab);
  if (cache?.signature !== signature || cache.rows !== rows || cache.prefix !== prefix
      || cache.displayValue !== displayValue || cache.scannedRows > rows.length) {
    cache = { signature, rows, prefix, displayValue, scannedRows: 0, matches: [], test: createSearchPredicate(query, mode) };
    searchCacheByTab.set(tab, cache);
  }

  const custom = displayValue !== displayCellValue;
  const optimistic = !custom && editState?.optimisticValues?.size > 0;
  const chunkRows = Math.max(1, Math.floor(4096 / Math.max(1, columns.length)));
  function scan(end) {
    for (let rowIndex = cache.scannedRows; rowIndex < end; rowIndex += 1) {
      const row = rows[rowIndex];
      const key = optimistic ? buildRowKey(tab, row) : null;
      for (let columnIndex = 0; columnIndex < columns.length; columnIndex += 1) {
        const column = columns[columnIndex];
        const value = custom ? displayValue(editState || {}, tab, row, column)
          : optimistic ? displayCellValue(editState, tab, row, column, key)
            : storedCellValue(row, column);
        if (cache.test(value)) cache.matches.push({ rowIndex, columnIndex });
      }
    }
    cache.scannedRows = end;
  }
  return { cache, scan, chunkRows };
}

function scanAll(editState, tab, query, displayValue) {
  const { cache, scan } = prepareScan(editState, tab, query, displayValue);
  if (cache.scannedRows < cache.rows.length) scan(cache.rows.length);
  // New rows are visited in table order, so no sort is required.
  return cache.matches;
}

export function findSearchMatches(editState, tab, options = {}) {
  const query = String(options.query ?? tab?.filter ?? "").trim();
  if (!tab || !query) return [];
  return scanAll(editState, tab, query, options.displayCellValue)
    .map(({ rowIndex, columnIndex }) => ({ rowIndex, columnIndex }));
}

function yieldForInput() {
  return globalThis.scheduler?.yield?.() ?? new Promise((resolve) => setTimeout(resolve, 0));
}

export function findFirstSearchMatch(editState, tab) {
  return findSearchMatches(editState, tab)[0] || null;
}

function navigationMatches(tab, editState) {
  const query = String(tab?.searchQuery || tab?.filter || "").trim();
  if (!tab || !query) return [];
  if (tab.searchResultMode && Array.isArray(tab.searchResultMatches)) {
    return tab.searchResultMatches.map((match) => ({
      rowIndex: Number(match.rowIndex) || 0,
      columnIndex: resolveSearchMatchColumnIndex(tab, match),
    }));
  }
  return scanAll(editState, tab, query).slice();
}

export function useTableSearch(activeTab, {
  editState = {},
  loadNextPage,
  loadSearchResultPage,
  loadNextSearchResultPage,
  cancelSearchResultPage,
  onSearchFilterChange,
  selectCellAt,
  statusText,
  isEditing = () => false,
  getSelectedPosition = () => null,
  searchDebounceMs = 150,
  yieldSearch = yieldForInput,
  searchSliceMs = 6,
  scheduleSearch = (callback, delay) => setTimeout(callback, delay),
  cancelScheduledSearch = (timer) => clearTimeout(timer),
}) {
  const searchInputRef = ref(null);
  const searchMatches = ref([]);
  const activeSearchMatchIndex = ref(0);
  const ordinarySearchInProgress = shallowRef(null);
  const activeSearchQuery = computed(() => String(activeTab.value?.searchQuery || activeTab.value?.filter || "").trim());
  const hasSearchMatches = computed(() => searchMatches.value.length > 0);
  const hasSearchQuery = computed(() => Boolean(activeSearchQuery.value));
  const searchHitSummary = computed(() => {
    if (!hasSearchQuery.value) return { current: 0, total: 0, label: "" };
    if (ordinarySearchInProgress.value?.tab === activeTab.value) {
      return { current: 0, total: 0, label: "" };
    }
    const total = searchMatches.value.length;
    if (!total) return { current: 0, total: 0, label: "0/0" };
    const current = Math.max(0, Math.min(total - 1, activeSearchMatchIndex.value)) + 1;
    const tab = activeTab.value;
    const partial = tab?.searchResultMode
      ? tab.searchResultComplete !== true
      : !tab?.fullyLoaded;
    return { current, total, label: `${current}/${total}${partial ? "+" : ""}` };
  });
  const savedSelectionByTab = new WeakMap();
  let searchRunId = 0;
  let scheduledSearchId = null;
  let scheduledSearchResolve = null;
  let disposed = false;
  const ordinaryPageLoads = new WeakMap();

  function loadNextOrdinaryPage(tab) {
    if (!ordinaryPageLoads.has(tab)) {
      const pending = Promise.resolve(loadNextPage?.(tab)).finally(() => {
        ordinaryPageLoads.delete(tab);
      });
      ordinaryPageLoads.set(tab, pending);
    }
    return ordinaryPageLoads.get(tab);
  }

  function focusTableSearch() {
    searchInputRef.value?.focus();
    searchInputRef.value?.select?.();
  }

  function resetSearchMatches() {
    searchMatches.value = [];
    activeSearchMatchIndex.value = 0;
  }

  function refreshSearchMatches(tab) {
    searchMatches.value = navigationMatches(tab, editState);
    if (activeSearchMatchIndex.value >= searchMatches.value.length) {
      activeSearchMatchIndex.value = Math.max(0, searchMatches.value.length - 1);
    }
    return searchMatches.value;
  }

  function refreshCurrentSearchMatches({ select = false } = {}) {
    const tab = activeTab.value;
    if (ordinarySearchInProgress.value?.tab === tab) return searchMatches.value;
    const matches = refreshSearchMatches(tab);
    if (select && matches.length) selectSearchMatch(tab, preferredMatchIndex(tab, 0));
    return matches;
  }

  async function resumeCurrentSearchResults({ select = false } = {}) {
    const tab = activeTab.value;
    if (!tab) return [];
    if (!tab.searchResultMode) {
      const query = String(tab.searchQuery || tab.filter || "").trim();
      if (!query) return [];
      const runId = ++searchRunId;
      cancelScheduled({ stale: true });
      const result = await executeOrdinarySearch(tab, query, runId, {
        select,
        skipSearchFilterRefresh: true,
      });
      return result?.ok ? searchMatches.value : [];
    }
    const runId = ++searchRunId;
    cancelScheduled({ stale: true });
    if (!(await continueUntilFirstMatch(tab, runId))) return [];
    const matches = refreshSearchMatches(tab);
    if (select && matches.length) selectSearchMatch(tab, preferredMatchIndex(tab, 0));
    return matches;
  }

  function selectedPositionFor(tab) {
    return getSelectedPosition() || savedSelectionByTab.get(tab) || null;
  }

  function preferredMatchIndex(tab, fallback = 0) {
    const matches = searchMatches.value;
    if (!matches.length) return fallback;
    const position = selectedPositionFor(tab);
    if (!position) return fallback;
    const rowKeys = Array.isArray(tab?.searchResultRowKeys) ? tab.searchResultRowKeys : [];
    const selectedIndex = matches.findIndex((match, index) => {
      const named = tab.searchResultMatches?.[index]?.columnName || match.columnName || match.column;
      const sameColumn = (named && position.column)
        ? named === position.column
        : match.columnIndex === position.columnIndex;
      if (!sameColumn) return false;
      if (position.rowKey && rowKeys[match.rowIndex]) return rowKeys[match.rowIndex] === position.rowKey;
      return match.rowIndex === position.rowIndex;
    });
    return selectedIndex >= 0 ? selectedIndex : fallback;
  }

  function selectSearchMatch(tab, matchIndex) {
    const matches = searchMatches.value;
    if (!matches.length) return false;
    activeSearchMatchIndex.value = ((matchIndex % matches.length) + matches.length) % matches.length;
    const match = matches[activeSearchMatchIndex.value];
    if (!isEditing()) selectCellAt(tab, match.rowIndex, match.columnIndex);
    const backendMatch = tab?.searchResultMatches?.[activeSearchMatchIndex.value];
    const sourceRow = Number.isFinite(Number(backendMatch?.sourceRowIndex))
      ? Number(backendMatch.sourceRowIndex) + 1
      : match.rowIndex + 1;
    if (statusText) statusText.value = `搜索命中第 ${sourceRow} 行`;
    return true;
  }

  function cancelScheduled({ stale = true } = {}) {
    if (scheduledSearchId != null) cancelScheduledSearch(scheduledSearchId);
    scheduledSearchId = null;
    const resolve = scheduledSearchResolve;
    scheduledSearchResolve = null;
    if (resolve) resolve(stale ? { ok: false, stale: true } : { ok: false, cancelled: true });
  }

  async function continueUntilFirstMatch(tab, runId) {
    refreshSearchMatches(tab);
    while (
      runId === searchRunId
      && activeTab.value === tab
      && !searchMatches.value.length
      && tab.searchResultMode
      && tab.searchResultComplete !== true
    ) {
      const loaded = await loadNextSearchResultPage?.(tab);
      if (runId !== searchRunId || activeTab.value !== tab || loaded?.stale) return false;
      refreshSearchMatches(tab);
      if (!loaded?.ok) break;
    }
    return runId === searchRunId && activeTab.value === tab;
  }

  async function executeBackendSearch(tab, query, runId) {
    if (typeof loadSearchResultPage !== "function") {
      if (statusText) statusText.value = "当前搜索服务不可用";
      return { ok: false };
    }
    const loaded = await loadSearchResultPage(tab, query);
    if (runId !== searchRunId || activeTab.value !== tab || loaded?.stale) return { ok: false, stale: true };
    if (!loaded?.ok) return loaded || { ok: false };
    tab.filter = query;
    tab.searchQuery = query;
    if (!(await continueUntilFirstMatch(tab, runId))) return { ok: false, stale: true };
    if (searchMatches.value.length) {
      selectSearchMatch(tab, preferredMatchIndex(tab, 0));
    } else if (tab.searchResultComplete && statusText) {
      statusText.value = "当前表未找到匹配内容";
    }
    return loaded;
  }

  async function executeOrdinarySearch(tab, query, runId, { select = true, skipSearchFilterRefresh = false } = {}) {
    if (tab.searchResultMode || tab.searchResultJobId) {
      const restored = await loadSearchResultPage?.(tab, "");
      if (runId !== searchRunId || activeTab.value !== tab || restored?.stale) {
        return { ok: false, stale: true };
      }
      if (restored?.ok === false) return restored;
    }

    ordinarySearchInProgress.value = { tab, runId };
    try {
      tab.filter = query;
      tab.searchQuery = query;
      if (!skipSearchFilterRefresh && tab.searchFilterActive && typeof onSearchFilterChange === "function") {
        const filtered = await onSearchFilterChange(tab);
        if (runId !== searchRunId || activeTab.value !== tab || filtered?.stale) {
          return { ok: false, stale: true };
        }
      }
      while (runId === searchRunId && activeTab.value === tab && (tab.loading || !tab.fullyLoaded)) {
        const previousRowCount = tabRows(tab).length;
        const loaded = await loadNextOrdinaryPage(tab);
        if (runId !== searchRunId || activeTab.value !== tab) return { ok: false, stale: true };
        if (!loaded && tabRows(tab).length <= previousRowCount && !tab.fullyLoaded) break;
      }
      if (runId !== searchRunId || activeTab.value !== tab) return { ok: false, stale: true };

      // Leave a large scan cancellable. Reacquire its cache after yielding:
      // a pending edit or page replacement may have invalidated the prefix.
      for (;;) {
        const { cache, scan, chunkRows } = prepareScan(editState, tab, query);
        const started = performance.now();
        while (cache.scannedRows < cache.rows.length) {
          scan(Math.min(cache.rows.length, cache.scannedRows + chunkRows));
          if (performance.now() - started >= searchSliceMs) break;
        }
        if (cache.scannedRows >= cache.rows.length) break;
        await yieldSearch();
        if (runId !== searchRunId || activeTab.value !== tab || tab.searchResultMode) {
          return { ok: false, stale: true };
        }
      }
      const matches = refreshSearchMatches(tab);
      if (select && matches.length) {
        selectSearchMatch(tab, preferredMatchIndex(tab, 0));
      } else if (!matches.length && tab.fullyLoaded && statusText) {
        statusText.value = "当前表未找到匹配内容";
      }
      return { ok: true, tab, complete: Boolean(tab.fullyLoaded) };
    } finally {
      if (ordinarySearchInProgress.value?.runId === runId) {
        ordinarySearchInProgress.value = null;
      }
    }
  }

  function rememberSelection(tab) {
    if (!tab || savedSelectionByTab.has(tab)) return;
    const position = getSelectedPosition();
    if (position) savedSelectionByTab.set(tab, { ...position });
  }

  async function clearSearch(tab, runId) {
    cancelScheduled({ stale: false });
    let restored = { ok: true };
    if (tab.searchResultMode || tab.searchResultJobId) {
      restored = await loadSearchResultPage?.(tab, "") || restored;
    }
    if (runId !== searchRunId || activeTab.value !== tab) return { ok: false, stale: true };
    const wasSearchFilterActive = Boolean(tab.searchFilterActive);
    tab.filter = "";
    tab.searchQuery = "";
    tab.searchFilterActive = false;
    if (wasSearchFilterActive && typeof onSearchFilterChange === "function") {
      restored = await onSearchFilterChange(tab) || restored;
      if (runId !== searchRunId || activeTab.value !== tab) return { ok: false, stale: true };
    }
    resetSearchMatches();
    const saved = savedSelectionByTab.get(tab);
    savedSelectionByTab.delete(tab);
    if (saved && !isEditing()) {
      let rowIndex = saved.rowIndex;
      if (saved.rowKey) {
        const restoredIndex = createRowIndex(tab, { buildRowKey }).indexOfKey(saved.rowKey);
        if (restoredIndex >= 0) rowIndex = restoredIndex;
      }
      selectCellAt(tab, rowIndex, resolveSearchMatchColumnIndex(tab, saved));
    }
    return restored || { ok: true };
  }

  function runTableSearch(query, options = {}) {
    traceTableSearchPhase("frontend:run:start");
    const tab = activeTab.value;
    if (!tab || disposed) return Promise.resolve({ ok: false });
    const text = String(query ?? "");
    const runId = ++searchRunId;
    cancelScheduled();
    resetSearchMatches();
    if (!text.trim()) return clearSearch(tab, runId);
    rememberSelection(tab);
    traceTableSearchPhase("frontend:selection-saved");
    return new Promise((resolve) => {
      scheduledSearchResolve = resolve;
      scheduledSearchId = scheduleSearch(() => {
        scheduledSearchId = null;
        scheduledSearchResolve = null;
        const execute = options.preferBackendResultPage
          ? executeBackendSearch(tab, text.trim(), runId)
          : executeOrdinarySearch(tab, text.trim(), runId);
        void execute.then(resolve, (error) => {
          if (runId === searchRunId && statusText) statusText.value = `全表搜索失败：${String(error?.message || error)}`;
          resolve({ ok: false, error });
        });
      }, searchDebounceMs);
      traceTableSearchPhase("frontend:scheduled");
    });
  }

  async function goToNextSearchMatch() {
    const tab = activeTab.value;
    if (!tab) return false;
    if (!tab.searchResultMode && (tab.loading || !tab.fullyLoaded) && String(tab.searchQuery || tab.filter || "").trim()) {
      const hadMatches = searchMatches.value.length > 0;
      const targetIndex = hadMatches ? activeSearchMatchIndex.value + 1 : 0;
      const matches = await resumeCurrentSearchResults({ select: false });
      if (!matches.length) return false;
      return selectSearchMatch(tab, targetIndex);
    }
    const runId = ++searchRunId;
    refreshSearchMatches(tab);
    if (!searchMatches.value.length) return false;
    const nextIndex = activeSearchMatchIndex.value + 1;
    if (nextIndex < searchMatches.value.length) return selectSearchMatch(tab, nextIndex);
    while (tab.searchResultMode && !tab.searchResultComplete) {
      const loaded = await loadNextSearchResultPage?.(tab);
      if (runId !== searchRunId || activeTab.value !== tab || loaded?.stale) return false;
      refreshSearchMatches(tab);
      if (searchMatches.value.length > nextIndex) return selectSearchMatch(tab, nextIndex);
      if (!loaded?.ok) break;
    }
    if (runId !== searchRunId || activeTab.value !== tab) return false;
    if (Number(tab.searchResultDroppedRows || 0) > 0) {
      const query = tab.searchResultQuery || tab.searchQuery || tab.filter || "";
      const loaded = await loadSearchResultPage?.(tab, query);
      if (!loaded?.ok || runId !== searchRunId || activeTab.value !== tab) return false;
      refreshSearchMatches(tab);
    }
    return selectSearchMatch(tab, 0);
  }

  async function goToPreviousSearchMatch() {
    const tab = activeTab.value;
    if (!tab) return false;
    if (!tab.searchResultMode && (tab.loading || !tab.fullyLoaded) && String(tab.searchQuery || tab.filter || "").trim()) {
      const hadMatches = searchMatches.value.length > 0;
      const previousIndex = activeSearchMatchIndex.value - 1;
      const matches = await resumeCurrentSearchResults({ select: false });
      if (!matches.length) return false;
      return selectSearchMatch(tab, hadMatches && previousIndex >= 0 ? previousIndex : matches.length - 1);
    }
    const runId = ++searchRunId;
    refreshSearchMatches(tab);
    if (!searchMatches.value.length) return false;
    const previousIndex = activeSearchMatchIndex.value - 1;
    if (previousIndex >= 0) return selectSearchMatch(tab, previousIndex);
    while (tab.searchResultMode && !tab.searchResultComplete) {
      const loaded = await loadNextSearchResultPage?.(tab);
      if (runId !== searchRunId || activeTab.value !== tab || loaded?.stale) return false;
      refreshSearchMatches(tab);
      if (!loaded?.ok) break;
    }
    if (runId !== searchRunId || activeTab.value !== tab) return false;
    return selectSearchMatch(tab, searchMatches.value.length - 1);
  }

  async function dispose() {
    if (disposed) return;
    disposed = true;
    searchRunId += 1;
    cancelScheduled({ stale: false });
    await cancelSearchResultPage?.(activeTab.value);
  }

  function handleTableFindKeydown(event) {
    const key = String(event.key || "").toLowerCase();
    if (!(event.ctrlKey || event.metaKey) || key !== "f" || !activeTab.value) return false;
    event.preventDefault();
    event.stopPropagation();
    focusTableSearch();
    return true;
  }

  return {
    searchInputRef,
    searchMatches,
    activeSearchQuery,
    hasSearchMatches,
    searchHitSummary,
    refreshCurrentSearchMatches,
    resumeCurrentSearchResults,
    focusTableSearch,
    runTableSearch,
    goToNextSearchMatch,
    goToPreviousSearchMatch,
    handleTableFindKeydown,
    dispose,
  };
}
