import { computeInlineDiff, normalizeCellDisplay } from "./tableChangeHistory.js";

export function normalizeSnapshotColumns(rawColumns = [], primaryKeys = []) {
  const pkLower = new Set((Array.isArray(primaryKeys) ? primaryKeys : []).map((k) => String(k || "").toLowerCase()));
  const list = [];
  for (const col of Array.isArray(rawColumns) ? rawColumns : []) {
    if (!col) continue;
    const name = typeof col === "string"
      ? col
      : String(col.columnName ?? col.column_name ?? col.name ?? "").trim();
    if (!name) continue;
    const comment = typeof col === "string"
      ? ""
      : String(col.columnComment ?? col.column_comment ?? col.comment ?? "").trim();
    const isPk = typeof col === "object"
      ? Boolean(col.isPrimaryKey ?? col.is_primary_key ?? col.primaryKey ?? pkLower.has(name.toLowerCase()))
      : pkLower.has(name.toLowerCase());
    const isGenerated = typeof col === "object"
      ? Boolean(col.isGenerated ?? col.is_generated)
      : false;
    list.push({ name, comment, primaryKey: isPk, isGenerated });
  }
  return list;
}

export function restoreNullCellsOnRows(rows = [], nullCells = []) {
  const safeRows = Array.isArray(rows) ? rows : [];
  if (!Array.isArray(nullCells) || !nullCells.length) {
    return safeRows.map((row) => ({ ...row }));
  }
  return safeRows.map((row, index) => {
    const copy = { ...row };
    const nulls = nullCells[index];
    if (Array.isArray(nulls) && nulls.length) {
      for (const col of nulls) {
        copy[col] = null;
      }
    }
    return copy;
  });
}

function buildColumnNameMap(columns, primaryKeys) {
  const map = new Map();
  for (const col of Array.isArray(columns) ? columns : []) {
    const name = typeof col === "string"
      ? col
      : String(col?.name ?? col?.columnName ?? col?.column_name ?? "").trim();
    if (name) map.set(name.toLowerCase(), name);
  }
  for (const pk of Array.isArray(primaryKeys) ? primaryKeys : []) {
    const lower = String(pk || "").toLowerCase();
    if (lower && !map.has(lower)) map.set(lower, pk);
  }
  return map;
}

function resolveColumnName(rawName, colNameMap) {
  const trimmed = String(rawName || "").trim();
  if (!trimmed) return "";
  return colNameMap.get(trimmed.toLowerCase()) || trimmed;
}

export function buildIdentityKey(primaryKeys, valuesObj) {
  return JSON.stringify(
    primaryKeys.map((pk) => [pk, String(valuesObj?.[pk] ?? "").trim()]),
  );
}

/**
 * Extract canonical primary-key identity for an audit item.
 * Falls back to extracting PK fields from `rowFields` for INSERT/DELETE items
 * when `rowIdentity` was omitted (e.g. legacy server entries).
 */
export function normalizeItemRowIdentity(item, primaryKeys = [], colNameMap = new Map()) {
  const map = {};
  const rawIdentity = item?.rowIdentity;
  if (Array.isArray(rawIdentity)) {
    for (const pair of rawIdentity) {
      if (!pair?.key) continue;
      const canonical = resolveColumnName(pair.key, colNameMap);
      map[canonical] = pair.value === "NULL" || pair.value == null ? "" : String(pair.value);
    }
  } else if (rawIdentity && typeof rawIdentity === "object") {
    for (const [k, v] of Object.entries(rawIdentity)) {
      const canonical = resolveColumnName(k, colNameMap);
      map[canonical] = v == null ? "" : String(v);
    }
  }

  // Fallback for INSERT / DELETE: extract PK columns from rowFields JSON payload
  if (
    (item?.operation === "INSERT" || item?.operation === "DELETE")
    && Array.isArray(item?.rowFields)
    && item.rowFields.length
  ) {
    const pkSet = new Set(primaryKeys);
    for (const fieldEntry of item.rowFields) {
      if (!fieldEntry?.field) continue;
      const canonical = resolveColumnName(fieldEntry.field, colNameMap);
      if (pkSet.has(canonical) && !(canonical in map)) {
        map[canonical] = fieldEntry.value?.isNull ? "" : String(fieldEntry.value?.text ?? "");
      }
    }
  }

  const complete = primaryKeys.length > 0 && primaryKeys.every((pk) => Object.hasOwn(map, pk) && map[pk] !== "");
  const key = complete ? buildIdentityKey(primaryKeys, map) : "";
  return { key, map, complete };
}

/**
 * Decide whether the selected revision (or revision slice) can be rendered as
 * an accurate full-table before/after comparison without fabricating row placement.
 */
export function canReconstructRevision(revision, primaryKeys = [], columns = []) {
  if (revision?.isExternal) {
    return { ok: false, reason: "external-change" };
  }
  if (revision?.isNoNetChange) {
    return { ok: false, reason: "no-net-change" };
  }
  if (!Array.isArray(primaryKeys) || primaryKeys.length === 0) {
    return { ok: false, reason: "no-primary-key" };
  }
  const items = Array.isArray(revision?.items) ? revision.items : [];
  if (!items.length) {
    return { ok: false, reason: "empty" };
  }
  const colNameMap = buildColumnNameMap(columns, primaryKeys);
  let rowMutationCount = 0;
  let noopCount = 0;
  for (const item of items) {
    const op = String(item?.operation || "").toUpperCase();
    if (op === "NOOP") {
      noopCount += 1;
      continue;
    }
    if (op === "DDL") continue;
    rowMutationCount += 1;
    const identity = normalizeItemRowIdentity(item, primaryKeys, colNameMap);
    if (!identity.complete) {
      return { ok: false, reason: "missing-row-identity" };
    }
  }
  if (rowMutationCount === 0) {
    return { ok: false, reason: noopCount > 0 ? "no-net-change" : "ddl-only" };
  }
  return { ok: true, reason: "" };
}

function rowFieldsToObject(rowFields = [], colNameMap = new Map()) {
  const obj = {};
  for (const fieldEntry of Array.isArray(rowFields) ? rowFields : []) {
    if (!fieldEntry?.field) continue;
    const canonical = resolveColumnName(fieldEntry.field, colNameMap);
    obj[canonical] = fieldEntry.value?.isNull ? null : String(fieldEntry.value?.text ?? "");
  }
  return obj;
}

function rawValueFromDiffPart(part) {
  if (!part) return null;
  return part.isNull ? null : String(part.text ?? "");
}

function cellValuesDiffer(beforeVal, afterVal) {
  const bNull = beforeVal === null || beforeVal === undefined;
  const aNull = afterVal === null || afterVal === undefined;
  if (bNull !== aNull) return true;
  if (bNull && aNull) return false;
  return String(beforeVal) !== String(afterVal);
}

/**
 * Reconstruct exact Before and After full-table states for `revisions[startIndex .. endIndex]`
 * (defaulting to the single revision at `targetIndex`) by inverse-replaying newer
 * revisions (`0 .. startIndex - 1`) onto `liveRows`, then inverse-applying the
 * target range (`startIndex .. endIndex`) to compute the aligned net diff.
 */
export function reconstructRevisionFullTable({
  columns: rawColumns = [],
  primaryKeys: rawPrimaryKeys = [],
  liveRows = [],
  revisions = [],
  targetIndex = 0,
  targetRange = null,
} = {}) {
  const startIndex = targetRange && Number.isInteger(targetRange.startIndex)
    ? targetRange.startIndex
    : targetIndex;
  const endIndex = targetRange && Number.isInteger(targetRange.endIndex)
    ? Math.max(startIndex, targetRange.endIndex)
    : startIndex;

  const primaryKeys = Array.isArray(rawPrimaryKeys) ? rawPrimaryKeys.filter(Boolean) : [];
  const columns = normalizeSnapshotColumns(rawColumns, primaryKeys);
  const targetSlice = revisions.slice(startIndex, endIndex + 1).filter(Boolean);
  const headRevision = targetSlice[0] || null;
  if (headRevision?.isExternal && targetSlice.length === 1) {
    return {
      mode: "external",
      reason: "external-change",
      columns,
      primaryKeys,
      rows: [],
      changedRowIndices: [],
      totalRows: 0,
      changedCount: 0,
      partialReplayWarning: false,
      hasSynthesizedRows: false,
    };
  }
  const combinedTarget = targetSlice.length === 1
    ? headRevision
    : {
        isExternal: false,
        isNoNetChange: targetSlice.every((rev) => Boolean(rev?.isNoNetChange)),
        items: targetSlice.flatMap((rev) => rev?.items || []),
      };
  const check = canReconstructRevision(combinedTarget, primaryKeys, columns);
  if (!check.ok) {
    return {
      mode: check.reason === "no-net-change" ? "noop" : "field-diff",
      reason: check.reason,
      columns,
      primaryKeys,
      rows: [],
      changedRowIndices: [],
      totalRows: 0,
      changedCount: 0,
      partialReplayWarning: false,
      hasSynthesizedRows: false,
    };
  }

  const colNameMap = buildColumnNameMap(columns, primaryKeys);
  const currentMap = new Map();
  const order = [];
  const orderSet = new Set();
  const orderPkNum = new Map();

  const singleNumericPk = primaryKeys.length === 1 ? primaryKeys[0] : "";
  const parseNumericPk = (rowObj) => {
    if (!singleNumericPk || !rowObj) return Number.NaN;
    const raw = String(rowObj[singleNumericPk] ?? "").trim();
    if (!raw || !/^-?\d+(?:\.\d+)?$/.test(raw)) return Number.NaN;
    return Number(raw);
  };

  let liveAscendingNumeric = Boolean(singleNumericPk);
  let prevLivePkNum = Number.NEGATIVE_INFINITY;
  let needsNumericOrderSort = false;

  const ensureInOrder = (idKey, rowObj = null, { sortedInsert = false } = {}) => {
    if (orderSet.has(idKey)) return;
    orderSet.add(idKey);
    const num = parseNumericPk(rowObj);
    if (Number.isFinite(num)) orderPkNum.set(idKey, num);
    if (sortedInsert && liveAscendingNumeric && Number.isFinite(num)) {
      needsNumericOrderSort = true;
    }
    order.push(idKey);
  };

  for (const rawRow of Array.isArray(liveRows) ? liveRows : []) {
    const row = {};
    for (const [k, v] of Object.entries(rawRow || {})) {
      const canonical = resolveColumnName(k, colNameMap);
      row[canonical] = v === undefined ? null : v;
    }
    const idKey = buildIdentityKey(primaryKeys, row);
    currentMap.set(idKey, row);
    if (liveAscendingNumeric) {
      const num = parseNumericPk(row);
      if (!Number.isFinite(num) || num < prevLivePkNum) {
        liveAscendingNumeric = false;
      } else {
        prevLivePkNum = num;
      }
    }
    ensureInOrder(idKey, row);
  }

  let partialReplayWarning = false;

  // Phase A: rewind revisions newer than startIndex (0 .. startIndex - 1).
  // Revisions are sorted newest-first; items inside a revision are also newest-first.
  for (let revIdx = 0; revIdx < startIndex; revIdx += 1) {
    const rev = revisions[revIdx];
    if (rev?.isExternal) {
      partialReplayWarning = true;
      continue;
    }
    if (rev?.isNoNetChange) {
      continue;
    }
    for (const item of rev?.items || []) {
      const op = String(item?.operation || "").toUpperCase();
      if (op === "NOOP") continue;
      if (op === "DDL") {
        partialReplayWarning = true;
        continue;
      }
      const identity = normalizeItemRowIdentity(item, primaryKeys, colNameMap);
      if (!identity.complete) {
        partialReplayWarning = true;
        continue;
      }
      if (op === "INSERT") {
        currentMap.delete(identity.key);
      } else if (op === "DELETE") {
        const restored = { ...identity.map, ...rowFieldsToObject(item.rowFields, colNameMap) };
        currentMap.set(identity.key, restored);
        ensureInOrder(identity.key, restored, { sortedInsert: true });
      } else {
        // UPDATE: rewind changed fields to their `before` values
        const existing = currentMap.get(identity.key);
        if (existing) {
          for (const change of item.changes || []) {
            if (!change?.field) continue;
            const canonical = resolveColumnName(change.field, colNameMap);
            existing[canonical] = rawValueFromDiffPart(change.before);
          }
        }
      }
    }
  }

  // Phase B: snapshot `afterMap` and rewind `combinedTarget` into `beforeMap`.
  const afterMap = new Map();
  const beforeMap = new Map();
  for (const [idKey, row] of currentMap.entries()) {
    afterMap.set(idKey, { ...row });
    beforeMap.set(idKey, { ...row });
  }

  const touchedKeys = new Set();
  const touchedColsByKey = new Map();
  const synthesizedKeys = new Set();
  const handledInTarget = new Set();
  const identityMapByKey = new Map();

  const recordTouchedCol = (idKey, colName) => {
    if (!touchedColsByKey.has(idKey)) touchedColsByKey.set(idKey, new Set());
    if (colName) touchedColsByKey.get(idKey).add(colName);
  };

  for (const item of combinedTarget.items || []) {
    const op = String(item?.operation || "").toUpperCase();
    if (op === "DDL" || op === "NOOP") continue;
    const identity = normalizeItemRowIdentity(item, primaryKeys, colNameMap);
    if (!identity.complete) continue;

    const idKey = identity.key;
    const alreadyHandled = handledInTarget.has(idKey);
    handledInTarget.add(idKey);
    touchedKeys.add(idKey);
    identityMapByKey.set(idKey, identity.map);

    if (op === "INSERT") {
      // Before this INSERT, the row did not exist
      beforeMap.delete(idKey);
      // Only synthesize into afterMap if no newer item inside this same target
      // range already acted on this key (e.g. INSERT followed by DELETE in one session).
      if (!alreadyHandled && !afterMap.has(idKey)) {
        const synthesized = { ...identity.map, ...rowFieldsToObject(item.rowFields, colNameMap) };
        afterMap.set(idKey, synthesized);
        synthesizedKeys.add(idKey);
        ensureInOrder(idKey, synthesized, { sortedInsert: true });
      }
    } else if (op === "DELETE") {
      // Only delete from afterMap when DELETE is the newest action on this key in the range.
      if (!alreadyHandled) {
        afterMap.delete(idKey);
      }
      // Before this DELETE, the row existed with its full old values
      const restoredBefore = { ...identity.map, ...rowFieldsToObject(item.rowFields, colNameMap) };
      beforeMap.set(idKey, restoredBefore);
      ensureInOrder(idKey, restoredBefore, { sortedInsert: true });
      // If a newer INSERT re-created the same PK in this range, mark all fields for diffing.
      if (afterMap.has(idKey)) {
        const afterRow = afterMap.get(idKey);
        for (const k of Object.keys(restoredBefore)) recordTouchedCol(idKey, k);
        for (const k of Object.keys(afterRow || {})) recordTouchedCol(idKey, k);
      }
    } else {
      // UPDATE
      let beforeRow = beforeMap.get(idKey);
      let afterRow = afterMap.get(idKey);
      if (!beforeRow && !alreadyHandled) {
        // Row was deleted externally or outside live row cap — synthesize partial row
        afterRow = { ...identity.map };
        beforeRow = { ...identity.map };
        afterMap.set(idKey, afterRow);
        beforeMap.set(idKey, beforeRow);
        synthesizedKeys.add(idKey);
        ensureInOrder(idKey, afterRow, { sortedInsert: true });
      }
      if (!beforeRow) continue;
      for (const change of item.changes || []) {
        if (!change?.field) continue;
        const canonical = resolveColumnName(change.field, colNameMap);
        recordTouchedCol(idKey, canonical);
        if (afterRow && synthesizedKeys.has(idKey) && !Object.hasOwn(afterRow, canonical)) {
          afterRow[canonical] = rawValueFromDiffPart(change.after);
        }
        beforeRow[canonical] = rawValueFromDiffPart(change.before);
      }
    }
  }

  // Phase C: build aligned comparison rows in stable table order.
  if (needsNumericOrderSort && liveAscendingNumeric && order.length > 1) {
    const originalRank = new Map(order.map((key, idx) => [key, idx]));
    order.sort((a, b) => {
      const aNum = orderPkNum.get(a);
      const bNum = orderPkNum.get(b);
      const aFinite = Number.isFinite(aNum);
      const bFinite = Number.isFinite(bNum);
      if (aFinite && bFinite && aNum !== bNum) return aNum - bNum;
      return (originalRank.get(a) || 0) - (originalRank.get(b) || 0);
    });
  }
  const rows = [];
  const changedRowIndices = [];

  for (const idKey of order) {
    const beforeRow = beforeMap.get(idKey) || null;
    const afterRow = afterMap.get(idKey) || null;
    if (!beforeRow && !afterRow) continue;

    const refRow = afterRow || beforeRow || {};
    const identityObj = identityMapByKey.get(idKey)
      || Object.fromEntries(primaryKeys.map((pk) => [pk, String(refRow?.[pk] ?? "")]));

    let status = "unchanged";
    const changedCols = [];
    const cellDiffs = {};

    if (!beforeRow && afterRow) {
      status = "inserted";
    } else if (beforeRow && !afterRow) {
      status = "deleted";
    } else if (touchedKeys.has(idKey)) {
      const candidateCols = touchedColsByKey.get(idKey) || new Set();
      for (const col of columns) {
        if (!candidateCols.has(col.name)) continue;
        const bVal = Object.hasOwn(beforeRow, col.name) ? beforeRow[col.name] : undefined;
        const aVal = Object.hasOwn(afterRow, col.name) ? afterRow[col.name] : undefined;
        if (cellValuesDiffer(bVal, aVal)) {
          changedCols.push(col.name);
          cellDiffs[col.name] = computeInlineDiff(bVal, aVal);
        }
      }
      // Also include any touched columns not present in current live schema (e.g. dropped column)
      for (const colName of candidateCols) {
        if (changedCols.includes(colName)) continue;
        const bVal = Object.hasOwn(beforeRow, colName) ? beforeRow[colName] : undefined;
        const aVal = Object.hasOwn(afterRow, colName) ? afterRow[colName] : undefined;
        if (cellValuesDiffer(bVal, aVal)) {
          changedCols.push(colName);
          cellDiffs[colName] = computeInlineDiff(bVal, aVal);
        }
      }
      status = changedCols.length > 0 ? "updated" : "unchanged";
    }

    const rowIndex = rows.length;
    if (status !== "unchanged") {
      changedRowIndices.push(rowIndex);
    }

    rows.push({
      id: idKey,
      rowIndex,
      identity: identityObj,
      status,
      synthetic: synthesizedKeys.has(idKey),
      before: beforeRow,
      after: afterRow,
      changedCols,
      cellDiffs,
    });
  }

  return {
    mode: "full-table",
    reason: "",
    columns,
    primaryKeys,
    rows,
    changedRowIndices,
    totalRows: rows.length,
    changedCount: changedRowIndices.length,
    partialReplayWarning,
    hasSynthesizedRows: synthesizedKeys.size > 0,
  };
}

/**
 * Search across visible comparison rows (PKs, before/after cell values, and
 * column names / Chinese column comments). Returns deterministic match targets
 * for amber highlighting and Up/Down/Enter jumping.
 */
export function searchFullTableComparisonRows(displayRows = [], columns = [], rawQuery = "") {
  const query = String(rawQuery || "").trim().toLowerCase();
  const empty = {
    query: "",
    matches: [],
    matchedRowIds: new Set(),
    matchedCellKeys: new Set(),
    matchedHeaderCols: new Set(),
  };
  if (!query) return empty;

  const matchedHeaderCols = new Set();
  for (const col of columns) {
    const nameMatch = String(col?.name || "").toLowerCase().includes(query);
    const commentMatch = String(col?.comment || "").toLowerCase().includes(query);
    if (nameMatch || commentMatch) {
      matchedHeaderCols.add(col.name);
    }
  }

  const matches = [];
  const matchedRowIds = new Set();
  const matchedCellKeys = new Set();

  for (let displayIndex = 0; displayIndex < displayRows.length; displayIndex += 1) {
    const row = displayRows[displayIndex];
    for (let colIndex = 0; colIndex < columns.length; colIndex += 1) {
      const col = columns[colIndex];
      const beforeVal = row.before && Object.hasOwn(row.before, col.name)
        ? normalizeCellDisplay(row.before[col.name]).text
        : "";
      const afterVal = row.after && Object.hasOwn(row.after, col.name)
        ? normalizeCellDisplay(row.after[col.name]).text
        : "";

      const hitBefore = beforeVal.toLowerCase().includes(query);
      const hitAfter = afterVal.toLowerCase().includes(query);
      if (hitBefore || hitAfter) {
        const cellKey = `${row.id}\x1f${col.name}`;
        matchedRowIds.add(row.id);
        matchedCellKeys.add(cellKey);
        matches.push({
          displayIndex,
          rowId: row.id,
          colName: col.name,
          colIndex,
          side: hitAfter && !hitBefore ? "after" : "both",
          kind: "cell",
        });
      }
    }
  }

  // If query matched column headers (field name or Chinese comment), also allow
  // jumping to changed cells in those columns (or row 0 if no changed cell exists).
  if (matchedHeaderCols.size > 0) {
    for (const colName of matchedHeaderCols) {
      const colIndex = columns.findIndex((c) => c.name === colName);
      if (colIndex < 0) continue;
      let addedForCol = false;
      for (let displayIndex = 0; displayIndex < displayRows.length; displayIndex += 1) {
        const row = displayRows[displayIndex];
        if (row.status === "unchanged") continue;
        if (row.status === "updated" && !row.changedCols.includes(colName)) continue;
        const cellKey = `${row.id}\x1f${colName}`;
        if (!matchedCellKeys.has(cellKey)) {
          matchedRowIds.add(row.id);
          matchedCellKeys.add(cellKey);
          matches.push({
            displayIndex,
            rowId: row.id,
            colName,
            colIndex,
            side: "both",
            kind: "column",
          });
        }
        addedForCol = true;
      }
      if (!addedForCol && displayRows.length > 0 && matches.length === 0) {
        const row = displayRows[0];
        matches.push({
          displayIndex: 0,
          rowId: row.id,
          colName,
          colIndex,
          side: "both",
          kind: "header",
        });
      }
    }
  }

  return {
    query,
    matches,
    matchedRowIds,
    matchedCellKeys,
    matchedHeaderCols,
  };
}

/**
 * Build a unified side-by-side comparison table (`columns` + `rows`) for a
 * fallback revision (e.g. legacy teammate UPDATE lacking row primary-key
 * identity, or no-PK table) so UPDATE/INSERT/DELETE revisions share the exact
 * same Before/After split-table visual structure as full-table comparison.
 */
export function buildFallbackComparisonTable(revision, rawColumns = [], rawPrimaryKeys = []) {
  const items = Array.isArray(revision?.items) ? revision.items : [];
  const primaryKeys = Array.isArray(rawPrimaryKeys) ? rawPrimaryKeys.filter(Boolean) : [];
  const normalizedCols = normalizeSnapshotColumns(rawColumns, primaryKeys);
  const colByLower = new Map();
  const colOrder = new Map();
  normalizedCols.forEach((col, idx) => {
    colByLower.set(col.name.toLowerCase(), col);
    colOrder.set(col.name.toLowerCase(), idx);
  });

  const ddlItems = [];
  const rows = [];
  const columnMap = new Map();

  const registerCol = (rawName, forcePk = false) => {
    const name = String(rawName || "").trim();
    if (!name) return "";
    const lower = name.toLowerCase();
    const known = colByLower.get(lower);
    const canonical = known?.name || name;
    if (!columnMap.has(lower)) {
      columnMap.set(lower, {
        name: canonical,
        comment: known?.comment || "",
        primaryKey: Boolean(forcePk || known?.primaryKey),
      });
    } else if (forcePk) {
      columnMap.get(lower).primaryKey = true;
    }
    return canonical;
  };

  items.forEach((item, index) => {
    const op = String(item?.operation || "UPDATE").toUpperCase();
    if (op === "DDL") {
      ddlItems.push(item);
      return;
    }

    const before = {};
    const after = {};
    const cellDiffs = {};
    const changedCols = [];
    const identity = {};

    for (const pair of Array.isArray(item.rowIdentity) ? item.rowIdentity : []) {
      if (!pair?.key) continue;
      const col = registerCol(pair.key, true);
      const val = pair.value === "NULL" ? null : pair.value;
      identity[col] = val;
      before[col] = val;
      after[col] = val;
    }

    if (op === "INSERT") {
      for (const rf of Array.isArray(item.rowFields) ? item.rowFields : []) {
        const col = registerCol(rf.field || "Value");
        if (!col) continue;
        after[col] = rf.value?.isNull ? null : String(rf.value?.text ?? "");
        changedCols.push(col);
      }
      if (!changedCols.length && Object.keys(identity).length === 0) {
        if (item.forwardSql || item.notes) {
          ddlItems.push(item);
        }
        return;
      }
      rows.push({
        id: `fb-${item.id ?? index}-${index}`,
        rowIndex: rows.length,
        identity,
        status: "inserted",
        before: null,
        after,
        changedCols,
        cellDiffs,
        operation: op,
      });
      return;
    }

    if (op === "DELETE") {
      for (const rf of Array.isArray(item.rowFields) ? item.rowFields : []) {
        const col = registerCol(rf.field || "Value");
        if (!col) continue;
        before[col] = rf.value?.isNull ? null : String(rf.value?.text ?? "");
        changedCols.push(col);
      }
      if (!changedCols.length && Object.keys(identity).length === 0) {
        if (item.forwardSql || item.notes) {
          ddlItems.push(item);
        }
        return;
      }
      rows.push({
        id: `fb-${item.id ?? index}-${index}`,
        rowIndex: rows.length,
        identity,
        status: "deleted",
        before,
        after: null,
        changedCols,
        cellDiffs,
        operation: op,
      });
      return;
    }

    for (const change of Array.isArray(item.changes) ? item.changes : []) {
      const col = registerCol(change.field || "Value");
      if (!col) continue;
      before[col] = change.before?.isNull ? null : String(change.before?.text ?? "");
      after[col] = change.after?.isNull ? null : String(change.after?.text ?? "");
      changedCols.push(col);
      cellDiffs[col] = {
        before: change.before,
        after: change.after,
      };
    }

    if (!changedCols.length && Object.keys(identity).length === 0) {
      if (item.forwardSql || item.notes) {
        ddlItems.push(item);
      }
      return;
    }

    rows.push({
      id: `fb-${item.id ?? index}-${index}`,
      rowIndex: rows.length,
      identity,
      status: "updated",
      before,
      after,
      changedCols,
      cellDiffs,
      operation: op,
    });
  });

  const columns = [...columnMap.values()].sort((a, b) => {
    if (a.primaryKey !== b.primaryKey) return a.primaryKey ? -1 : 1;
    const oa = colOrder.has(a.name.toLowerCase()) ? colOrder.get(a.name.toLowerCase()) : Number.MAX_SAFE_INTEGER;
    const ob = colOrder.has(b.name.toLowerCase()) ? colOrder.get(b.name.toLowerCase()) : Number.MAX_SAFE_INTEGER;
    return oa - ob;
  });

  return {
    columns,
    rows,
    ddlItems,
    hasTabularRows: rows.length > 0,
  };
}

/**
 * Split a text string into alternating plain and matched segments for inline
 * search highlighting without raw HTML injection.
 */
export function splitSearchHighlight(text, rawQuery) {
  const source = String(text ?? "");
  const query = String(rawQuery || "").trim();
  if (!query || !source) {
    return [{ text: source, match: false }];
  }
  const lowerSource = source.toLowerCase();
  const lowerQuery = query.toLowerCase();
  const parts = [];
  let cursor = 0;
  while (cursor < source.length) {
    const found = lowerSource.indexOf(lowerQuery, cursor);
    if (found < 0) {
      parts.push({ text: source.slice(cursor), match: false });
      break;
    }
    if (found > cursor) {
      parts.push({ text: source.slice(cursor, found), match: false });
    }
    parts.push({ text: source.slice(found, found + query.length), match: true });
    cursor = found + query.length;
  }
  return parts;
}
