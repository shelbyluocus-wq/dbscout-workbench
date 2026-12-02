import test from "node:test";
import assert from "node:assert/strict";
import * as XLSX from "xlsx";
import { useExport } from "./composables/useExport.js";
import { useBatchTransfer } from "./composables/useBatchTransfer.js";

function exportFixture(total, { maxPageSize = 10000, changePage } = {}) {
  const requests = [];
  const files = [];
  const closed = [];
  async function invoke(command, payload) {
    if (command === "open_table_session" || command === "fetch_table_page") {
      const request = payload.options ?? payload.request;
      requests.push(request);
      const pageSize = Math.min(request.pageSize, maxPageSize);
      const offset = request.offset ?? (request.page - 1) * pageSize;
      const length = Math.max(0, Math.min(total - offset, pageSize));
      const page = {
        sessionId: "export-session", tableName: "items", columns: [{ column_name: "id" }],
        page: request.page, pageSize, totalRows: offset + length, totalRowsExact: false,
        hasMore: length === pageSize,
        rows: Array.from({ length }, (_, index) => ({ id: String(offset + index + 1).padStart(6, "0") })),
      };
      return changePage ? changePage(page) : page;
    }
    if (command === "close_table_session") { closed.push(payload.sessionId); return; }
    if (command === "save_export_file") files.push(payload);
    else if (command === "save_export_files") files.push(...payload.files);
    else throw new Error(`unexpected command: ${command}`);
    return "fixture-output";
  }
  return { invoke, requests, files, closed };
}

const source = { connectionId: "fixture", database: "db", tableName: "items" };

for (const mode of ["single", "workbook", "separate"]) {
  test(`${mode} export writes all 10,017 rows when the first page reports only 10,000`, async () => {
    const fixture = exportFixture(10017);
    const statusText = { value: "" };
    if (mode === "single") {
      await useExport(fixture.invoke, { statusText }).exportTable(source);
    } else {
      const transfer = useBatchTransfer({ invokeWorkbench: fixture.invoke, statusText, scheduleYield: async () => {} });
      transfer.openBatchExport({ ...source, tables: [{ table_name: "items" }] });
      transfer.setBatchExportMode(mode);
      await transfer.executeBatchExport();
      assert.equal(transfer.batchExport.status, "succeeded");
    }
    assert.equal(fixture.files.length, 1);
    const workbook = XLSX.read(Uint8Array.from(fixture.files[0].data), { type: "array" });
    const rows = XLSX.utils.sheet_to_json(workbook.Sheets.items, { header: 1 });
    assert.equal(rows.length - 1, 10017);
    assert.deepEqual(rows[0], ["id"]);
    assert.ok(rows.slice(1).every(([id], index) => id === String(index + 1).padStart(6, "0")));
    assert.match(statusText.value, /10017 行/);
    assert.deepEqual(fixture.requests.map(request => request.page), [1, 2]);
    assert.deepEqual(fixture.closed, ["export-session"]);
  });
}

test("an exact multiple of the backend page size reads the terminal empty page once", async () => {
  const fixture = exportFixture(6, { maxPageSize: 2 });
  const statusText = { value: "" };
  await useExport(fixture.invoke, { statusText }).exportTable(source);
  assert.deepEqual(fixture.requests.map(({ page, pageSize }) => [page, pageSize]), [[1, 10000], [2, 2], [3, 2], [4, 2]]);
  assert.match(statusText.value, /已导出 6 行/);
  assert.deepEqual(fixture.closed, ["export-session"]);
});

test("an explicitly final full page does not trigger an extra fetch", async () => {
  const fixture = exportFixture(4, { maxPageSize: 2, changePage: page => ({ ...page, hasMore: page.page === 1 }) });
  await useExport(fixture.invoke, { statusText: { value: "" } }).exportTable(source);
  assert.deepEqual(fixture.requests.map(request => request.page), [1, 2]);
});

test("an empty page claiming more rows fails instead of looping or saving a partial table", async () => {
  const fixture = exportFixture(2, { maxPageSize: 2, changePage: page => ({ ...page, hasMore: true }) });
  const statusText = { value: "" };
  await assert.rejects(useExport(fixture.invoke, { statusText }).exportTable(source), /分页|完整/);
  assert.equal(fixture.files.length, 0);
  assert.match(statusText.value, /失败/);
  assert.deepEqual(fixture.closed, ["export-session"]);
});

test("without a hasMore flag a non-exact lower bound still requires probing full pages", async () => {
  const fixture = exportFixture(5, {
    maxPageSize: 2,
    changePage: ({ hasMore, ...rest }) => rest,
  });
  const statusText = { value: "" };
  await useExport(fixture.invoke, { statusText }).exportTable(source);
  assert.deepEqual(fixture.requests.map(request => request.page), [1, 2, 3]);
  assert.match(statusText.value, /已导出 5 行/);
});

test("a table which exceeds Excel's worksheet limit is not silently truncated", async () => {
  const fixture = exportFixture(1, { changePage: page => ({ ...page, rows: new Array(1048576) }) });
  await assert.rejects(useExport(fixture.invoke, { statusText: { value: "" } }).exportTable(source), /Excel.*上限/);
  assert.equal(fixture.files.length, 0);
  assert.deepEqual(fixture.closed, ["export-session"]);
});

for (const mode of ["workbook", "separate"]) {
  test(`${mode} export never includes a partially read table alongside a complete one`, async () => {
    const fixture = exportFixture(1);
    const transfer = useBatchTransfer({
      async invokeWorkbench(command, payload) {
        if (command === "open_table_session" && payload.tableName === "broken") return {
          columns: [{ column_name: "id" }], sessionId: "broken-session", rows: [{ id: "first page only" }],
          page: 1, pageSize: 1, hasMore: true, totalRowsExact: false, totalRows: 1,
        };
        if (command === "fetch_table_page") throw new Error("读取下一页失败");
        return fixture.invoke(command, payload);
      },
      scheduleYield: async () => {},
    });
    transfer.openBatchExport({ ...source, tables: [{ table_name: "broken" }, { table_name: "items" }] });
    transfer.setBatchExportMode(mode);
    const result = await transfer.executeBatchExport();
    assert.equal(transfer.batchExport.status, "partial");
    assert.equal(result.rowCount, 1);
    assert.deepEqual(result.errors.map(entry => entry.tableName), ["broken"]);
    assert.equal(fixture.files.length, 1);
    const workbook = XLSX.read(Uint8Array.from(fixture.files[0].data), { type: "array" });
    assert.deepEqual(workbook.SheetNames, ["items"]);
    assert.deepEqual(fixture.closed, ["broken-session", "export-session"]);
  });
}
