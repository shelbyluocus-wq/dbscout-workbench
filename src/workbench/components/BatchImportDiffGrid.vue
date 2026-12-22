<script setup>
import { t } from "../i18n/index.js";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, toRef, watch } from "vue";
import { TriangleAlert, X } from "lucide-vue-next";
import BatchImportDiffRow from "./BatchImportDiffRow.vue";
import { useVirtualRows } from "../composables/useVirtualRows.js";
import { firstRealChange, isFormatOnlyChange } from "../utils/changeSemantics.js";
import {
  claimComparisonGridIfIdle,
  clearActiveComparisonGrid,
  comparisonArrowDelta,
  comparisonColumnNames,
  moveComparisonCell,
  nearestScrollStart,
  setActiveComparisonGrid,
  shouldHandleComparisonCellNavigation,
} from "../utils/comparisonCellNavigation.js";
import { describeRow, rowIdentityText, rowStateLabel } from "../utils/comparisonLabels.js";
import { highlightSearchText, matchSearchText } from "../utils/searchMatch.js";
import { normalizeTableFilterMode } from "../utils/tableFilterMode.js";
import { buildPlaceholderLabelIndices } from "../utils/tableHistoryLayout.js";
import { comparisonCellSearchText } from "../composables/useBatchComparisonSearch.js";
import {
  COMPARISON_DETAIL_HEIGHT_STORAGE_KEY,
  COMPARISON_PANE_RATIO_STORAGE_KEY,
  DEFAULT_COMPARISON_PANE_RATIO,
  comparisonPaneRatioFromClientX,
  comparisonPaneRatioFromKey,
  comparisonPaneResizerStyle,
  comparisonSplitGridStyle,
  readStoredComparisonPaneRatio,
} from "../utils/comparisonPaneSplit.js";

const props = defineProps({
  tableName: { type: String, default: "" },
  columnWidthKey: { type: String, default: "" },
  columns: { type: Array, default: () => [] },
  rows: { type: Array, default: () => [] },
  // One of several tables under each other: as high as its first rows, and the
  // detail of a cell only once one is picked.
  stacked: { type: Boolean, default: false },
  fullscreen: { type: Boolean, default: false },
  showPrimaryKeys: { type: Boolean, default: true },
  widthResetToken: { type: Number, default: 0 },
  searchQuery: { type: String, default: "" },
  searchMode: { type: String, default: "continuous" },
  activeSearchMatch: { type: Object, default: null },
});
// Tables under each other share one split, so that their sides stand in line.
const paneRatio = defineModel("paneRatio", { type: Number, default: DEFAULT_COMPARISON_PANE_RATIO });

const SIDES = ["after", "before"];
const PAGE_SIZE = 200;
const DEFAULT_COL_WIDTH = 130;
const MIN_COL_WIDTH = 80;
const MAX_COL_WIDTH = 600;
// A row, and the column names above the rows; `.wb-batch-diff-row` in workbench.css.
const ROW_HEIGHT = 29;
const STATE_WIDTH = 29;
const DISPLAY_LIMIT = 1000;
const visibleCount = ref(PAGE_SIZE);
const columnWidths = ref({});

const normalizedColumns = computed(() =>
  (props.columns || [])
    .map((column) =>
      typeof column === "string"
        ? { name: column, primaryKey: false }
        : { name: String(column?.name || ""), primaryKey: Boolean(column?.primaryKey) },
    )
    .filter((column) => column.name),
);
const frozenColumns = computed(() => (
  props.showPrimaryKeys ? normalizedColumns.value.filter((column) => column.primaryKey) : []
));
const scrollColumns = computed(() => normalizedColumns.value.filter((column) => !column.primaryKey));

function clampWidth(width) {
  return Math.max(MIN_COL_WIDTH, Math.min(MAX_COL_WIDTH, Math.round(Number(width) || DEFAULT_COL_WIDTH)));
}

function widthFor(column) {
  return clampWidth(columnWidths.value[column] || DEFAULT_COL_WIDTH);
}

const tracks = (columns) => columns.map((column) => `${widthFor(column.name)}px`).join(" ");

const hasColumns = computed(() => frozenColumns.value.length + scrollColumns.value.length > 0);
const columnGroups = computed(() => {
  const cells = { name: "cells", columns: scrollColumns.value };
  const pinned = { name: "pinned", columns: frozenColumns.value };
  return {
    after: [{ ...pinned, hasState: true }, cells],
    before: frozenColumns.value.length ? [pinned, cells] : [cells],
  };
});
const paneTracks = computed(() => {
  const keys = tracks(frozenColumns.value);
  const cells = tracks(scrollColumns.value);
  return {
    after: { "--wb-diff-pinned": `${STATE_WIDTH}px ${keys}`, "--wb-diff-cells": cells },
    before: { "--wb-diff-pinned": keys, "--wb-diff-cells": cells },
  };
});

function sideLabel(side) {
  return side === "after" ? t('m_1118de4dafc8') : t('m_a9b6c69f91f2');
}

function widthStorageKey() {
  const identity = props.columnWidthKey || props.tableName;
  return `dbscout_batch_compare_widths_v1:${encodeURIComponent(identity)}`;
}

function loadStoredWidths() {
  try {
    const parsed = JSON.parse(globalThis.localStorage?.getItem(widthStorageKey()) || "{}");
    columnWidths.value = Object.fromEntries(
      Object.entries(parsed || {}).map(([column, width]) => [column, clampWidth(width)]),
    );
  } catch {
    columnWidths.value = {};
  }
}

function saveStoredWidths() {
  try {
    globalThis.localStorage?.setItem(widthStorageKey(), JSON.stringify(columnWidths.value));
  } catch {
    // Width persistence is optional; resizing still works for this view.
  }
}

function resetStoredWidths() {
  columnWidths.value = {};
  try {
    globalThis.localStorage?.removeItem(widthStorageKey());
  } catch {
    // Keep the in-memory reset when storage is unavailable.
  }
}

let resizeState = null;

function onColumnResizeMove(event) {
  if (!resizeState) return;
  const width = clampWidth(resizeState.startWidth + event.clientX - resizeState.startX);
  columnWidths.value = { ...columnWidths.value, [resizeState.column]: width };
}

function finishColumnResize() {
  if (!resizeState) return;
  resizeState = null;
  window.removeEventListener("pointermove", onColumnResizeMove);
  window.removeEventListener("pointerup", finishColumnResize);
  document.body.classList.remove("wb-is-column-resizing");
  saveStoredWidths();
}

function beginColumnResize(column, event) {
  finishColumnResize();
  event.currentTarget?.focus?.();
  resizeState = {
    column,
    startX: event.clientX,
    startWidth: widthFor(column),
  };
  document.body.classList.add("wb-is-column-resizing");
  window.addEventListener("pointermove", onColumnResizeMove);
  window.addEventListener("pointerup", finishColumnResize, { once: true });
}

function setColumnWidth(column, width) {
  columnWidths.value = { ...columnWidths.value, [column]: clampWidth(width) };
  saveStoredWidths();
}

function resizeColumnWithKeyboard(column, event) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  event.preventDefault();
  setColumnWidth(column, widthFor(column) + (event.key === "ArrowRight" ? 10 : -10));
}

function autoFitColumn(column) {
  const canvas = document.createElement("canvas");
  const context = canvas.getContext("2d");
  if (context) context.font = getComputedStyle(document.body).font || "12px sans-serif";
  let width = context?.measureText(column).width || column.length * 7;
  for (const row of (props.rows || []).slice(0, 500)) {
    for (const side of ["before", "after"]) {
      const text = formatValue(row?.[side]?.[column]);
      width = Math.max(width, context?.measureText(text).width || text.length * 7);
    }
  }
  setColumnWidth(column, width + 30);
}

const DETAIL_MIN_HEIGHT = 96;
const DETAIL_MAX_FALLBACK_HEIGHT = 480;
const DETAIL_RESERVE_HEIGHT = 220;
const DETAIL_KEYBOARD_STEP = 12;
const rootRef = ref(null);
const splitHostRef = ref(null);
const detailRef = ref(null);
const detailHeight = ref(null);
const isPaneResizing = ref(false);

const splitGridStyle = computed(() => comparisonSplitGridStyle(paneRatio.value));
const paneResizerStyle = computed(() => comparisonPaneResizerStyle(paneRatio.value));

// null keeps the CSS default (176px, or the table-stage override); once the
// user drags, an explicit pixel height takes over until they reset it.
const detailPanelStyle = computed(() => (
  detailHeight.value ? { height: `${detailHeight.value}px` } : null
));

function maxDetailHeight() {
  const height = rootRef.value?.getBoundingClientRect?.().height;
  if (!Number.isFinite(height) || height <= 0) return DETAIL_MAX_FALLBACK_HEIGHT;
  return Math.max(DETAIL_MIN_HEIGHT, Math.floor(height - DETAIL_RESERVE_HEIGHT));
}

function clampDetailHeight(height) {
  return Math.max(DETAIL_MIN_HEIGHT, Math.min(maxDetailHeight(), Math.round(height)));
}

function currentDetailHeight() {
  const rendered = detailRef.value?.getBoundingClientRect?.().height;
  return Number.isFinite(rendered) && rendered > 0 ? rendered : 176;
}

let removeDetailDragListeners = null;

function finishDetailResize() {
  removeDetailDragListeners?.();
  removeDetailDragListeners = null;
  if (globalThis.document?.body?.style) {
    globalThis.document.body.style.cursor = "";
    globalThis.document.body.style.userSelect = "";
  }
}

function onDetailResizerMouseDown(event) {
  if (event.button !== 0) return;
  event.preventDefault();
  finishDetailResize();

  const startY = event.clientY;
  const startHeight = clampDetailHeight(currentDetailHeight());
  detailHeight.value = startHeight;

  if (globalThis.document?.body?.style) {
    globalThis.document.body.style.cursor = "row-resize";
    globalThis.document.body.style.userSelect = "none";
  }

  const onMove = (moveEvent) => {
    detailHeight.value = clampDetailHeight(startHeight + startY - moveEvent.clientY);
  };
  const onUp = () => {
    finishDetailResize();
    saveDetailHeight();
  };

  globalThis.window?.addEventListener("mousemove", onMove);
  globalThis.window?.addEventListener("mouseup", onUp);
  removeDetailDragListeners = () => {
    globalThis.window?.removeEventListener("mousemove", onMove);
    globalThis.window?.removeEventListener("mouseup", onUp);
  };
}

function resetDetailHeight() {
  detailHeight.value = null;
  saveDetailHeight();
}

function loadDetailHeight() {
  try {
    const stored = Number(globalThis.localStorage?.getItem(COMPARISON_DETAIL_HEIGHT_STORAGE_KEY));
    detailHeight.value = Number.isFinite(stored) && stored > 0 ? clampDetailHeight(stored) : null;
  } catch {
    detailHeight.value = null;
  }
}

function saveDetailHeight() {
  try {
    if (detailHeight.value) {
      globalThis.localStorage?.setItem(COMPARISON_DETAIL_HEIGHT_STORAGE_KEY, String(detailHeight.value));
    } else {
      globalThis.localStorage?.removeItem(COMPARISON_DETAIL_HEIGHT_STORAGE_KEY);
    }
  } catch {
    // Height persistence is optional; dragging still works for this view.
  }
}

function loadPaneRatio() {
  try {
    paneRatio.value = readStoredComparisonPaneRatio(
      globalThis.localStorage?.getItem(COMPARISON_PANE_RATIO_STORAGE_KEY),
    );
  } catch {
    paneRatio.value = DEFAULT_COMPARISON_PANE_RATIO;
  }
}

function savePaneRatio() {
  try {
    globalThis.localStorage?.setItem(COMPARISON_PANE_RATIO_STORAGE_KEY, String(paneRatio.value));
  } catch {
    // Width persistence is optional; dragging still works for this view.
  }
}

function resetPaneRatio() {
  paneRatio.value = DEFAULT_COMPARISON_PANE_RATIO;
  savePaneRatio();
}

let removePaneDragListeners = null;

function finishPaneResize() {
  removePaneDragListeners?.();
  removePaneDragListeners = null;
  isPaneResizing.value = false;
  globalThis.document?.body?.classList?.remove("wb-is-pane-resizing");
  if (globalThis.document?.body?.style) {
    globalThis.document.body.style.cursor = "";
    globalThis.document.body.style.userSelect = "";
  }
}

function onPaneResizerPointerDown(event) {
  if (event.button !== 0) return;
  event.preventDefault();
  finishPaneResize();

  const rect = splitHostRef.value?.getBoundingClientRect?.();
  if (!rect || rect.width <= 0) return;

  isPaneResizing.value = true;
  globalThis.document?.body?.classList?.add("wb-is-pane-resizing");
  if (globalThis.document?.body?.style) {
    globalThis.document.body.style.cursor = "col-resize";
    globalThis.document.body.style.userSelect = "none";
  }

  const onMove = (moveEvent) => {
    paneRatio.value = comparisonPaneRatioFromClientX(moveEvent.clientX, rect);
  };
  const onUp = () => {
    finishPaneResize();
    savePaneRatio();
  };

  globalThis.window?.addEventListener("pointermove", onMove);
  globalThis.window?.addEventListener("pointerup", onUp, { once: true });
  removePaneDragListeners = () => {
    globalThis.window?.removeEventListener("pointermove", onMove);
    globalThis.window?.removeEventListener("pointerup", onUp);
  };
}

function onPaneResizerKeydown(event) {
  if (event.key === "Home") {
    event.preventDefault();
    resetPaneRatio();
    return;
  }
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  event.preventDefault();
  paneRatio.value = comparisonPaneRatioFromKey(paneRatio.value, event.key, { shift: event.shiftKey });
  savePaneRatio();
}

function onDetailResizerKeydown(event) {
  if (event.key === "Home") {
    event.preventDefault();
    resetDetailHeight();
    return;
  }
  if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
  event.preventDefault();
  const direction = event.key === "ArrowUp" ? 1 : -1;
  const step = event.shiftKey ? DETAIL_KEYBOARD_STEP * 3 : DETAIL_KEYBOARD_STEP;
  detailHeight.value = clampDetailHeight(currentDetailHeight() + direction * step);
  saveDetailHeight();
}

const labelledRows = computed(() => new Set(
  [...buildPlaceholderLabelIndices(props.rows, 8)].map((index) => props.rows[index]),
));
// Rows without columns to show them in are messages, listed as they are.
const plainRows = computed(() => props.rows.slice(0, visibleCount.value));
const hiddenCount = computed(() => Math.max(0, props.rows.length - visibleCount.value));
const {
  viewportRef: afterMainRef,
  visibleRows,
  roomStyle,
  onScroll: followRows,
  readScroll: readRows,
} = useVirtualRows(toRef(props, "rows"), { rowHeight: ROW_HEIGHT, spare: 8 });
const beforeMainRef = ref(null);
const selectedCell = ref(null);
const hasSearchQuery = computed(() => Boolean(props.searchQuery.trim()));
let searchOrigin = null;

function activateGrid() {
  setActiveComparisonGrid(rootRef.value);
}

function selectCell(row, column, side) {
  if (row.status === "error" || !hasSide(row, side)) return;
  activateGrid();
  const current = selectedCell.value;
  if (current && current.row.id === row.id && current.column === column) {
    selectedCell.value = null;
    return;
  }
  selectedCell.value = { row, column };
}

function setPaneRef(side, element) {
  (side === "after" ? afterMainRef : beforeMainRef).value = element;
}

// The sides scroll as one, so one scrollbar at the far right is enough. That of
// the left side, which would stand in the middle, is pushed out of its pane.
const scrollbarWidth = ref(0);
const leftPaneStyle = computed(() => (
  scrollbarWidth.value ? { marginRight: `${-scrollbarWidth.value}px` } : undefined
));
watch(beforeMainRef, (element) => {
  if (element) scrollbarWidth.value = element.offsetWidth - element.clientWidth;
}, { flush: "post" });

// Where the other side was last put. Its own scroll event for that comes a frame
// later and must not pull back the side that has been scrolled on since.
const placed = new WeakMap();
const placeOf = (element) => `${element.scrollTop},${element.scrollLeft}`;

function place(element, { top, left }) {
  if (!element) return;
  const before = placeOf(element);
  if (top !== undefined) element.scrollTop = top;
  if (left !== undefined) element.scrollLeft = left;
  if (placeOf(element) !== before) placed.set(element, placeOf(element));
}

function handlePaneScroll(event) {
  const source = event.currentTarget;
  if (placed.get(source) === placeOf(source)) return;
  placed.delete(source);
  place(source === afterMainRef.value ? beforeMainRef.value : afterMainRef.value, {
    top: source.scrollTop,
    left: source.scrollLeft,
  });
  followRows();
  markPointedRow();
}

function putPanes(top, left) {
  // The first side says how far it goes; the other one follows it.
  place(afterMainRef.value, { top, left });
  place(beforeMainRef.value, { top: afterMainRef.value?.scrollTop ?? top, left });
  readRows();
}

// The row under the pointer is marked on both sides by a bar that moves. Telling
// the rows about it would draw them anew with every move of the pointer.
const pointedRow = ref(-1);
const pointedRowStyle = computed(() => (
  pointedRow.value >= 0 && pointedRow.value < props.rows.length
    ? { transform: `translateY(${pointedRow.value * ROW_HEIGHT}px)` }
    : { opacity: 0 }
));
let pointer = null;

function pointAtRow(event) {
  pointer = event ? { strip: event.currentTarget, y: event.clientY } : null;
  markPointedRow();
}

function markPointedRow() {
  pointedRow.value = pointer
    ? Math.floor((pointer.y - pointer.strip.getBoundingClientRect().top) / ROW_HEIGHT)
    : -1;
}

function horizontalOffset(columnName) {
  let offset = 0;
  for (const column of scrollColumns.value) {
    if (column.name === columnName) break;
    offset += widthFor(column.name);
  }
  return offset;
}

function scrollToCell(row, rowIndex, columnName, { align = "start", select = true } = {}) {
  if (!row || rowIndex < 0 || !columnName) return false;
  if (select) {
    activateGrid();
    selectedCell.value = { row, column: columnName };
  }
  nextTick(() => {
    const main = afterMainRef.value;
    if (!main) return;
    const rowTop = rowIndex * ROW_HEIGHT;
    const top = align === "nearest"
      ? nearestScrollStart(main.scrollTop, main.clientHeight - ROW_HEIGHT, rowTop, ROW_HEIGHT)
      : rowTop;
    let left;
    if (scrollColumns.value.some((column) => column.name === columnName)) {
      left = horizontalOffset(columnName);
      if (align === "nearest") {
        left = nearestScrollStart(main.scrollLeft, columnRoom(), left, widthFor(columnName));
      }
    }
    putPanes(top, left);
  });
  return true;
}

// What the narrower side has left for the columns that scroll.
function columnRoom() {
  const keys = frozenColumns.value.reduce((sum, column) => sum + widthFor(column.name), 0);
  return Math.min(
    (afterMainRef.value?.clientWidth || 0) - keys - STATE_WIDTH,
    (beforeMainRef.value?.clientWidth || 0) - keys,
  );
}

function scrollToFirstChange() {
  const rows = props.rows || [];
  const target = firstRealChange(rows);
  if (!target) {
    selectedCell.value = null;
    nextTick(() => putPanes(0, 0));
    return;
  }
  const { row, rowIndex, columnName } = target;
  scrollToCell(row, rowIndex, columnName, { select: !props.stacked });
}

function searchMatchRowIndex(match) {
  if (!match) return -1;
  const byReference = props.rows.indexOf(match.row);
  if (byReference >= 0) return byReference;
  return props.rows.findIndex((row) => row.id === match.rowId);
}

function scrollToSearchMatch(match = props.activeSearchMatch) {
  const rowIndex = searchMatchRowIndex(match);
  if (rowIndex < 0) return false;
  return scrollToCell(props.rows[rowIndex], rowIndex, match.columnName);
}

function captureSearchOrigin() {
  if (searchOrigin) return;
  searchOrigin = {
    selectedRowId: selectedCell.value?.row?.id,
    selectedColumn: selectedCell.value?.column || "",
    scrollTop: afterMainRef.value?.scrollTop ?? 0,
    scrollLeft: afterMainRef.value?.scrollLeft ?? 0,
  };
}

function onComparisonKeydown(event) {
  const root = rootRef.value;
  if (!shouldHandleComparisonCellNavigation(event, root)) return;
  const delta = comparisonArrowDelta(event);
  if (!delta) return;
  event.preventDefault();
  const next = moveComparisonCell({
    rows: props.rows,
    columnNames: comparisonColumnNames(normalizedColumns.value, props.showPrimaryKeys),
    selected: selectedCell.value
      ? { rowId: selectedCell.value.row.id, column: selectedCell.value.column }
      : null,
    ...delta,
  });
  if (!next) return;
  scrollToCell(next.row, next.rowIndex, next.column, { align: "nearest" });
}

function restoreSearchOrigin() {
  const origin = searchOrigin;
  searchOrigin = null;
  if (!origin) return;
  const rowIndex = props.rows.findIndex((row) => row.id === origin.selectedRowId);
  selectedCell.value = rowIndex >= 0 && origin.selectedColumn
    ? { row: props.rows[rowIndex], column: origin.selectedColumn }
    : null;
  nextTick(() => putPanes(origin.scrollTop, origin.scrollLeft));
}

onMounted(() => {
  loadStoredWidths();
  loadPaneRatio();
  claimComparisonGridIfIdle(rootRef.value);
  window.addEventListener("keydown", onComparisonKeydown);
  scrollToFirstChange();
  nextTick(() => {
    loadDetailHeight();
    if (!hasSearchQuery.value) return;
    captureSearchOrigin();
    scrollToSearchMatch();
  });
});

function isRowInView(rowIndex) {
  const { scrollTop = 0, clientHeight = 0 } = afterMainRef.value || {};
  const top = rowIndex * ROW_HEIGHT - scrollTop;
  return rowIndex >= 0 && top > -ROW_HEIGHT && top < clientHeight - ROW_HEIGHT;
}

// More rows of the table were read, or it got more or less room, maybe in
// another place of the page, which would forget how far it was scrolled. The
// picked cell, else the first change, stays in view if it was.
function keepPlace(stacked, wasStacked) {
  const { scrollTop, scrollLeft } = afterMainRef.value || {};
  const first = firstRealChange(props.rows);
  const target = selectedCell.value || (first && { row: first.row, column: first.columnName });
  const rowIndex = target ? props.rows.findIndex((row) => row.id === target.row.id) : -1;
  const inView = isRowInView(rowIndex);
  if (stacked && !wasStacked) selectedCell.value = null;
  // On its own, a table shows the detail of that cell at once.
  if (!stacked && wasStacked && inView) selectedCell.value = target;
  nextTick(() => {
    putPanes(scrollTop, scrollLeft);
    if (inView) scrollToCell(target.row, rowIndex, target.column, { align: "nearest", select: false });
  });
}

watch(
  [() => props.rows, () => props.stacked, () => props.fullscreen],
  ([rows, stacked], [previousRows, wasStacked]) => {
    const goesOn = rows === previousRows
      || (previousRows.length > 0 && rows.length > previousRows.length && rows[0] === previousRows[0]);
    if (goesOn) {
      keepPlace(stacked, wasStacked);
      return;
    }
    visibleCount.value = PAGE_SIZE;
    if (hasSearchQuery.value) {
      const selectedRowId = selectedCell.value?.row?.id;
      const nextSelectedRow = props.rows.find((row) => row.id === selectedRowId);
      selectedCell.value = nextSelectedRow && selectedCell.value
        ? { row: nextSelectedRow, column: selectedCell.value.column }
        : null;
      scrollToSearchMatch();
    } else {
      selectedCell.value = null;
      scrollToFirstChange();
    }
  },
);
watch(() => props.columnWidthKey || props.tableName, loadStoredWidths);
watch(() => props.widthResetToken, resetStoredWidths);
watch(
  () => props.searchQuery.trim(),
  (nextQuery, previousQuery) => {
    if (nextQuery && !previousQuery) captureSearchOrigin();
    else if (!nextQuery && previousQuery) restoreSearchOrigin();
  },
);
watch(
  () => props.activeSearchMatch,
  (match) => {
    if (hasSearchQuery.value && match) scrollToSearchMatch(match);
  },
  { flush: "post" },
);

onBeforeUnmount(() => {
  finishColumnResize();
  finishDetailResize();
  finishPaneResize();
  window.removeEventListener("keydown", onComparisonKeydown);
  clearActiveComparisonGrid(rootRef.value);
});

const changedColumnCache = new WeakMap();
function changedColumns(row) {
  let set = changedColumnCache.get(row);
  if (!set) {
    set = new Set(
      (row.changes || [])
        .filter((change) => !isFormatOnlyChange(change))
        .map((change) => change.columnName),
    );
    changedColumnCache.set(row, set);
  }
  return set;
}

function formatValue(value) {
  if (value === null || value === undefined) return "NULL";
  const text = String(value);
  return text.length > DISPLAY_LIMIT ? `${text.slice(0, DISPLAY_LIMIT)}…` : text;
}

function cell(row, column, side) {
  const source = side === "after" ? row.after : row.before;
  if (!source || !Object.hasOwn(source, column)) return { changed: false, text: "" };
  return {
    changed: row.status === "inserted" || row.status === "deleted" || changedColumns(row).has(column),
    text: formatValue(source[column]),
  };
}

let searchCellCache = new WeakMap();
let searchCellCacheSignature = "";

function cellSearchResult(row, column, side) {
  const query = props.searchQuery.trim();
  const mode = normalizeTableFilterMode(props.searchMode);
  const signature = `${query}\x1f${mode}`;
  if (signature !== searchCellCacheSignature) {
    searchCellCacheSignature = signature;
    searchCellCache = new WeakMap();
  }
  let rowCache = searchCellCache.get(row);
  if (!rowCache) {
    rowCache = new Map();
    searchCellCache.set(row, rowCache);
  }
  const key = `${side}\x1f${column}`;
  if (rowCache.has(key)) return rowCache.get(key);

  const source = row?.[side];
  const hasValue = Boolean(source && Object.hasOwn(source, column));
  const fullText = hasValue ? comparisonCellSearchText(source[column]) : "";
  const displayText = hasValue ? cell(row, column, side).text : "";
  const match = query && hasValue
    ? matchSearchText(fullText, query, { mode })
    : { matched: false, ranges: [] };
  const result = {
    matched: match.matched,
    html: query ? highlightSearchText(displayText, query, { mode }) : highlightSearchText(displayText, ""),
    fullHtml: query ? highlightSearchText(fullText, query, { mode }) : highlightSearchText(fullText, ""),
  };
  rowCache.set(key, result);
  return result;
}

function describeCell(row, column, side) {
  const { html, matched } = cellSearchResult(row, column, side);
  const { changed, text } = cell(row, column, side);
  return { html, matched, changed, title: text };
}

function currentMatchColumn(row) {
  const match = props.activeSearchMatch;
  return match && (match.row === row || match.rowId === row.id) ? match.columnName : "";
}

function hasSide(row, side) {
  if (side === "after") return row.status !== "deleted";
  return row.status !== "inserted";
}
</script>

<template>
  <div ref="rootRef" class="wb-batch-diff" :class="{ 'is-stacked': stacked }" @pointerdown="activateGrid">
    <div
      v-if="hasColumns"
      ref="splitHostRef"
      class="wb-batch-diff-split-host"
      :class="{ 'is-pane-resizing': isPaneResizing }"
    >
      <div class="wb-batch-diff-body" :style="splitGridStyle">
        <div
          v-for="side in SIDES"
          :key="side"
          class="wb-batch-diff-pane"
          :class="`is-${side}`"
          :style="paneTracks[side]"
        >
          <div class="wb-batch-diff-caption">{{ sideLabel(side) }}</div>
          <div
            :ref="(element) => setPaneRef(side, element)"
            class="wb-batch-diff-main"
            :style="side === 'after' ? leftPaneStyle : undefined"
            @scroll.passive="handlePaneScroll"
          >
            <div class="wb-batch-diff-sheet">
              <div class="wb-batch-diff-headrow">
                <div v-for="group in columnGroups[side]" :key="group.name" :class="`wb-batch-diff-${group.name}`">
                  <span v-if="group.hasState" aria-hidden="true"></span>
                  <span v-for="column in group.columns" :key="column.name" class="wb-batch-diff-col" :title="column.name">
                    {{ column.name }}
                    <i
                      role="separator"
                      tabindex="0"
                      aria-orientation="vertical"
                      :aria-label="t('comparison.resizeColumn', { column: column.name })"
                      :aria-valuemin="MIN_COL_WIDTH"
                      :aria-valuemax="MAX_COL_WIDTH"
                      :aria-valuenow="widthFor(column.name)"
                      :title="t('m_3d2777fc846a')"
                      @pointerdown.stop.prevent="beginColumnResize(column.name, $event)"
                      @dblclick.stop.prevent="autoFitColumn(column.name)"
                      @keydown="resizeColumnWithKeyboard(column.name, $event)"
                    ></i>
                  </span>
                </div>
              </div>
              <div
                class="wb-batch-diff-strip"
                :style="roomStyle"
                @pointermove="pointAtRow"
                @pointerleave="pointAtRow(null)"
              >
                <BatchImportDiffRow
                  v-for="row in visibleRows"
                  :key="row.id"
                  :row="row"
                  :side="side"
                  :groups="columnGroups[side]"
                  :labelled="row.status === 'error' || labelledRows.has(row)"
                  :selected-column="selectedCell?.row.id === row.id ? selectedCell.column : ''"
                  :current-column="currentMatchColumn(row)"
                  :describe-cell="describeCell"
                  @select="selectCell(row, $event, side)"
                />
                <i class="wb-batch-diff-pointed" :style="pointedRowStyle" aria-hidden="true"></i>
              </div>
            </div>
          </div>
        </div>
      </div>

      <div v-if="!stacked || selectedCell" ref="detailRef" class="wb-batch-diff-detail" :style="detailPanelStyle">
        <div
          class="wb-batch-diff-detail-resizer"
          role="separator"
          aria-orientation="horizontal"
          :aria-label="t('m_1c4a2e14f068')"
          :title="t('m_745b1e3652e8')"
          tabindex="0"
          @mousedown="onDetailResizerMouseDown"
          @dblclick="resetDetailHeight"
          @keydown="onDetailResizerKeydown"
        ></div>
        <template v-if="selectedCell">
          <header class="wb-dialog-section-head wb-batch-diff-detail-header">
            <strong>{{ selectedCell.column }}</strong>
            <span>{{ describeRow(selectedCell.row, { state: false }) }}</span>
            <button
              type="button"
              class="wb-dialog-icon-button"
              :aria-label="t('m_4c881b28045b')"
              :title="t('m_4c881b28045b')"
              @click="selectedCell = null"
            >
              <X :size="14" aria-hidden="true" />
            </button>
          </header>
          <div class="wb-batch-diff-detail-panes" :style="splitGridStyle">
            <section v-for="side in SIDES.filter((name) => hasSide(selectedCell.row, name))" :key="side">
              <label>{{ sideLabel(side) }}</label>
              <pre v-html="cellSearchResult(selectedCell.row, selectedCell.column, side).fullHtml"></pre>
            </section>
          </div>
        </template>
        <p v-else class="wb-dialog-empty wb-batch-diff-detail-hint">{{ t('m_dd1843e49dd2') }}</p>
      </div>
      <div
        class="wb-batch-diff-pane-resizer"
        :style="paneResizerStyle"
        role="separator"
        tabindex="0"
        aria-orientation="vertical"
        :aria-label="t('m_2602e5c4fad3')"
        :aria-valuemin="20"
        :aria-valuemax="80"
        :aria-valuenow="Math.round(paneRatio * 100)"
        :title="t('m_0b53f39d2f29')"
        @pointerdown.stop.prevent="onPaneResizerPointerDown"
        @dblclick.stop.prevent="resetPaneRatio"
        @keydown="onPaneResizerKeydown"
      ></div>
    </div>

    <p v-else-if="normalizedColumns.length" class="wb-dialog-empty">{{ t('m_3b9cfdf1328e') }}</p>

    <template v-else>
      <ul class="wb-batch-diff-messages">
        <li v-for="row in plainRows" :key="row.id">
          <TriangleAlert v-if="row.status === 'error'" :size="13" aria-hidden="true" />
          <strong>{{ rowStateLabel(row.status) }}</strong>
          <span>{{ row.status === "error" ? row.error : rowIdentityText(row) }}</span>
        </li>
      </ul>
      <button v-if="hiddenCount" type="button" class="wb-dialog-link wb-batch-diff-more" @click="visibleCount += PAGE_SIZE">
        {{ t("comparison.showMore", { count: hiddenCount }) }}
      </button>
    </template>
  </div>
</template>
