import { readFile } from "node:fs/promises";
import { unwatchFile, watchFile } from "node:fs";
import path from "node:path";

import { controlEndpointCandidates } from "./controlClient.mjs";

// The permission groups of the 黑猫 MCP dialog and the tools that are of no use
// without them. The desktop checks every request itself; this only decides which
// tools an AI has to read about.
export const TOOL_GROUPS = Object.freeze({
  navigate: { label: "操作黑猫界面", tools: ["open_table", "select_database", "open_sql", "select_range", "scroll_table", "focus_cell", "run_ui_actions"] },
  writeData: { label: "修改数据", tools: ["preview_write_query", "run_write_query", "list_ai_writes", "undo_ai_write", "preview_import_xlsx", "import_table_xlsx"] },
  schema: { label: "修改表结构", tools: ["preview_create_table", "create_table", "preview_table_design_change", "apply_table_design_change"] },
  manageTables: { label: "复制、重命名和删除表", tools: ["copy_tables", "rename_table", "drop_tables"] },
  tableTransfer: { label: "一键转表", tools: ["list_table_transfer_templates", "run_table_transfer"] },
  readProject: { label: "读取绑定项目代码", tools: ["read_relation_code", "search_relation_code"] },
  scanRelations: { label: "后台关联扫描", tools: ["start_reference_scan", "get_reference_scan", "control_reference_scan", "preview_relation_rule"] },
  editRelations: { label: "修改本地关联规则", tools: ["apply_relation_rule"] },
});

// What the desktop assumes for a group its settings file does not mention.
const OFF_BY_DEFAULT = new Set(["readProject", "scanRelations", "editRelations"]);
const WATCH_INTERVAL_MS = 1_000;

export function permissionsFile(env = process.env) {
  return path.join(path.dirname(controlEndpointCandidates(env)[0]), "control-config.json");
}

/** The switched-off groups. Settings that cannot be read hide nothing. */
export async function hiddenGroups(file) {
  let permissions = {};
  try {
    permissions = JSON.parse(await readFile(file, "utf8"))?.permissions ?? {};
  } catch (error) {
    if (error?.code !== "ENOENT") return [];
  }
  return Object.keys(TOOL_GROUPS).filter((group) => (
    typeof permissions[group] === "boolean" ? !permissions[group] : OFF_BY_DEFAULT.has(group)
  ));
}

export function toolsOf(groups) {
  return new Set(groups.flatMap((group) => TOOL_GROUPS[group].tools));
}

// Polled, because the file may not exist yet and is replaced when it is saved.
export function watchPermissions(file, onChange) {
  watchFile(file, { interval: WATCH_INTERVAL_MS, persistent: false }, onChange);
  return () => unwatchFile(file, onChange);
}
