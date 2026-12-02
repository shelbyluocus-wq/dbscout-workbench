import { columnName } from "./normalize.js";
import { rowToClampedCells } from "./xlsxLimit.js";

export const EXPORT_PAGE_SIZE = 10000;
const MAX_SHEET_DATA_ROWS = 1048575;
const MAX_SHEET_COLUMNS = 16384;

function positiveInt(value, fallback) {
  return Number.isSafeInteger(Number(value)) && Number(value) > 0 ? Number(value) : fallback;
}

function hasNextExportPage(page, written, pageSize) {
  const more = page.hasMore ?? page.has_more;
  const exact = page.totalRowsExact ?? page.total_rows_exact;
  const total = page.totalRows ?? page.total_rows;
  if (exact === true && Number.isSafeInteger(total) && (written > total || (more === false && written !== total))) {
    throw new Error("已读取的行数与总数不符，不能完整导出，请重试");
  }
  if (typeof more === "boolean") return more;
  if (exact !== false && Number.isSafeInteger(total) && total >= 0) return written < total;
  return page.rows.length >= pageSize;
}

export async function readTableExportSheet(XLSX, invokeWorkbench, {
  connectionId, database, tableName, sort, pageSize = EXPORT_PAGE_SIZE,
  selectColumns = columns => columns, isCancelled = () => false,
}) {
  let size = positiveInt(pageSize, EXPORT_PAGE_SIZE);
  const request = (page, offset) => ({ page, pageSize: size, ...(sort && { sort }), ...(offset != null && { offset }) });
  let sessionId;
  try {
    let page = await invokeWorkbench("open_table_session", { connectionId, database, tableName, options: request(1) });
    sessionId = page?.sessionId ?? page?.session_id;
    if (isCancelled()) return { cancelled: true };
    size = positiveInt(page?.pageSize ?? page?.page_size, size);
    const columns = selectColumns(page?.columns ?? []);
    const header = columns.map(columnName).filter(Boolean);
    if (header.length > MAX_SHEET_COLUMNS) throw new Error("字段超过 Excel 单张工作表的 16,384 列上限，不能完整导出");
    const sheet = XLSX.utils.aoa_to_sheet([header], { dense: true });
    const name = page?.tableName || page?.table_name || tableName;
    let rowCount = 0;
    let pageNumber = 1;
    for (;;) {
      if (!Array.isArray(page?.rows) || (page.page != null && Number(page.page) !== pageNumber)) {
        throw new Error("收到的分页数据不完整，请重新导出");
      }
      const nextCount = rowCount + page.rows.length;
      if (nextCount > MAX_SHEET_DATA_ROWS) throw new Error("数据超过 Excel 单张工作表的 1,048,575 行上限（另有一行表头），不能完整导出");
      if (page.rows.length) {
        if (!header.length) throw new Error("未读取到字段，不能完整导出");
        XLSX.utils.sheet_add_aoa(sheet, page.rows.map(row => rowToClampedCells(row, header)), { origin: rowCount + 1 });
      }
      rowCount = nextCount;
      if (!hasNextExportPage(page, rowCount, size)) return { sheet, columns, rowCount, tableName: name };
      if (!page.rows.length || !sessionId) throw new Error("分页读取中断，不能完整导出，请重试");
      pageNumber += 1;
      const offset = rowCount !== (pageNumber - 1) * size ? rowCount : undefined;
      page = await invokeWorkbench("fetch_table_page", { sessionId, request: request(pageNumber, offset) });
      if (isCancelled()) return { cancelled: true };
    }
  } finally {
    if (sessionId) {
      try { await invokeWorkbench("close_table_session", { sessionId }); } catch {}
    }
  }
}

export function writeExportBytes(XLSX, workbook) {
  return XLSX.write(workbook, { bookType: "xlsx", type: "buffer", compression: true });
}
