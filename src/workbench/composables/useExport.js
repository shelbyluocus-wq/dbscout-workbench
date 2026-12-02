import { applyColumnOrder, preferredColumnOrder } from "../utils/columnOrder.js";
import { readTableExportSheet, writeExportBytes } from "../utils/tableExport.js";
import { safeExcelFileStem, safeExcelSheetName } from "../utils/xlsxWorkbook.js";

export function useExport(invokeWorkbench, { statusText, onSuccessFeedback, exportPageSize } = {}) {
  async function exportTable(tab) {
    if (!tab?.tableName) return;
    statusText.value = `正在导出 ${tab.tableName}…`;
    try {
      const XLSX = await import("xlsx");
      const { sheet, rowCount, tableName } = await readTableExportSheet(XLSX, invokeWorkbench, {
        connectionId: tab.connectionId || tab.connection_id || "",
        database: tab.database || "",
        tableName: tab.tableName,
        sort: tab.sort,
        pageSize: exportPageSize,
        selectColumns: columns => applyColumnOrder(columns.length ? columns : tab.columns, preferredColumnOrder(tab)),
      });
      if (!rowCount) {
        statusText.value = `${tableName} 没有可导出的数据`;
        return;
      }
      const workbook = XLSX.utils.book_new();
      XLSX.utils.book_append_sheet(workbook, sheet, safeExcelSheetName(tableName));
      const savedPath = await invokeWorkbench("save_export_file", {
        fileName: `${safeExcelFileStem(tableName, "table")}.xlsx`,
        data: Array.from(writeExportBytes(XLSX, workbook)),
      });
      statusText.value = `已导出 ${rowCount} 行 → ${savedPath}`;
      onSuccessFeedback?.("导出成功");
    } catch (error) {
      if (String(error).includes("取消了保存")) {
        statusText.value = "已取消导出";
        return;
      }
      statusText.value = `导出失败：${error?.message || error}`;
      throw error;
    }
  }

  return { exportTable };
}
