import { McpServer } from "@modelcontextprotocol/server";
import { serveStdio } from "@modelcontextprotocol/server/stdio";
import { readFile } from "node:fs/promises";
import { serveHttp } from "./mcpHttp.mjs";
import { z } from "zod";

import { appExecutableFromArgs, ControlClient } from "./controlClient.mjs";
import { runUiActionBatch } from "./uiActionBatch.mjs";
import { executeExternalImport, previewExternalImport } from "./externalImport.mjs";
import { createPreviewStore } from "./previewStore.mjs";
import { registerRelationTools } from "./relationTools.mjs";
import { hiddenGroups, permissionsFile, toolsOf, TOOL_GROUPS, watchPermissions } from "./toolVisibility.mjs";

const control = new ControlClient({ appExecutable: appExecutableFromArgs() });
const toolRegistrations = [];
const previews = createPreviewStore();
const PERMISSIONS_FILE = permissionsFile();

// Sent once when a client connects, so tool descriptions need not repeat it.
const INSTRUCTIONS = `黑猫是用户桌面上的数据库工具，这些工具直接操作它的连接、数据和界面。
- 开始：get_workbench_context 看用户当前打开的库表和权限；跨连接先 list_connections，不猜 connectionId。省略 connectionId/database 表示用户当前所在的库。
- 找表：数据库整体情况用 get_database_profile；按名称或注释找表和字段用 search_schema；按内容找用 search_values。
- 读数据：单表用 read_table_page（filters、sort、columns 只取需要的）；统计和联表用 run_read_query。可同时发多个读取，慢查询不会挡住其他请求。
- 改数据：preview_write_query 看会改哪些行 → 把行数和改动前后给用户确认 → run_write_query 传 expectedRows，行数不符会自动撤销 → refresh_table 更新界面。
- 撤销：用户要撤销 AI 的修改时，用 run_write_query 返回的 undoId 调 undo_ai_write；没有 undoId 就先用 list_ai_writes 找到那次修改并向用户核对。
- 改结构：get_table_design → preview_table_design_change（新表用 preview_create_table）→ 用户确认 → 用 previewId 应用。
- confirmed=true 只在用户已同意这次具体操作后传，预览成功不等于用户同意。
- 界面：open_table、focus_cell 把表或单元格展示给用户，连续动作用 run_ui_actions。
- 转表：先用 list_table_transfer_templates 查“决胜1”“决胜2”等模板和路径；确认后用 run_table_transfer 按模板名或 ID 转表。
- 游戏配置表的引用关系先看 get_relation_overview。候选命中不是引用证明；保存规则需用户确认。
- 权限关闭的工具不会列出，或提示 disabled。需要时用 get_mcp_capabilities 查看 hidden，请用户在 更多 → 黑猫 MCP 中打开，不要绕过。`;

const readOnlyAnnotations = {
  readOnlyHint: true,
  destructiveHint: false,
  idempotentHint: true,
  openWorldHint: false,
};
const uiAnnotations = {
  readOnlyHint: false,
  destructiveHint: false,
  idempotentHint: true,
  openWorldHint: false,
};

function asToolResult(data) {
  return {
    content: [{ type: "text", text: JSON.stringify(data) }],
  };
}

function register(name, config, handler) {
  toolRegistrations.push({
    name,
    config,
    handler: async (args) => {
      try {
        return asToolResult(await handler(args || {}));
      } catch (error) {
        return {
          isError: true,
          content: [{ type: "text", text: String(error?.message || error) }],
        };
      }
    },
  });
}

function dbTool(name, description, inputSchema) {
  register(
    name,
    { description, inputSchema, annotations: readOnlyAnnotations },
    (args) => control.request("db_tool", { func: name, args })
  );
}

// Tools that return rows ask for the compact layout: column names once, then
// one array per row. An older desktop ignores the flag and answers per record.
function rowsTool(name, description, inputSchema, prepare = (args) => args) {
  register(
    name,
    { description, inputSchema, annotations: readOnlyAnnotations },
    async (args) => control.request("db_tool", {
      func: name, args: { ...(await prepare(args)), layout: "compact" },
    })
  );
}

// An older desktop would ignore these arguments and return unfiltered rows.
async function requireTableQuery(args) {
  if ((args.filters?.length || args.sort || args.columns) && !(await control.supports("table_query"))) {
    throw new Error("当前黑猫版本不支持读表筛选、排序和选字段，请更新黑猫；或改用 run_read_query。");
  }
  return args;
}

// An older desktop would run the write without looking at the expected rows.
async function requireWriteCheck() {
  await requireCapability("write_check", "写入前核对");
}

async function requireCapability(capability, feature) {
  if (!(await control.supports(capability))) {
    throw new Error(`当前黑猫版本不支持${feature}，请更新黑猫。`);
  }
}

const contextFields = {
  connectionId: z.string().min(1).optional().describe("省略则用当前连接"),
  database: z.string().min(1).optional().describe("省略则用当前数据库"),
};

register(
  "get_workbench_context",
  {
    title: "获取黑猫当前界面",
    description: "获取黑猫当前界面（current context）：连接、数据库、打开的标签、筛选排序、选中单元格、可见行列、加载状态和权限。",
    inputSchema: z.object({}),
    annotations: readOnlyAnnotations,
  },
  () => control.request("get_context")
);

register(
  "list_connections",
  {
    title: "列出黑猫连接",
    description: "列出黑猫已配置的数据库连接：connectionId、名称、引擎、主机和端口；不返回密码，不切换界面。",
    inputSchema: z.object({}),
    annotations: readOnlyAnnotations,
  },
  () => control.request("get_connections")
);

register(
  "get_mcp_capabilities",
  {
    title: "黑猫 MCP 能力与使用入口",
    description: "查看黑猫 MCP 有哪些工具、使用说明、当前版本与权限。找不到工具、调用失败或升级后使用；传 tools 可取指定工具的完整参数说明。",
    inputSchema: z.object({
      tools: z.array(z.string().min(1)).max(10).optional().describe("需要完整参数说明的工具名"),
    }),
    annotations: readOnlyAnnotations,
  },
  async ({ tools: requested = [] }) => {
    const unknown = requested.filter((name) => !toolRegistrations.some((tool) => tool.name === name));
    if (unknown.length) throw new Error(`没有这些工具：${unknown.join("、")}`);
    const groups = await hiddenGroups(PERMISSIONS_FILE);
    const hidden = toolsOf(groups);
    return {
      context: await control.request("get_context"),
      instructions: INSTRUCTIONS,
      tools: toolRegistrations
        .filter(({ name }) => !hidden.has(name) || requested.includes(name))
        .map(({ name, config }) => (requested.includes(name)
          ? { name, description: config.description, inputSchema: z.toJSONSchema(config.inputSchema) }
          : { name, ...(config.title ? { title: config.title } : {}) })),
      hidden: groups.map((group) => ({ permission: TOOL_GROUPS[group].label, tools: TOOL_GROUPS[group].tools })),
    };
  }
);

register(
  "get_database_profile",
  {
    title: "数据库概览",
    description: "数据库知识概览：全部表的职责、字段结构和按命名推测的关系。库很大时不要读全部：传 table 只看一张表及可能相关的表，传 keyword 按业务概念搜索。结构变过可传 refresh=true 重新扫描（只读）。关系仅为线索，配置表引用以 get_table_relations 为准。",
    inputSchema: z.object({
      ...contextFields,
      table: z.string().min(1).optional(),
      keyword: z.string().min(1).optional(),
      refresh: z.boolean().optional(),
    }).refine((value) => !(value.table && value.keyword), "table 和 keyword 只能传一个"),
    annotations: readOnlyAnnotations,
  },
  async ({ keyword, refresh, table, ...scope }) => {
    const ask = (func, args = scope) => control.request("db_tool", { func, args });
    const refreshed = refresh ? await ask("refresh_database_profile") : null;
    if (keyword) return ask("search_database_profile", { ...scope, keyword });
    if (table) return ask("get_database_profile", { ...scope, table });
    return refreshed ?? ask("get_database_profile");
  }
);
dbTool(
  "list_databases",
  "列出当前连接可访问的数据库。",
  z.object({ connectionId: contextFields.connectionId })
);
rowsTool(
  "list_tables",
  "不截断地列出数据库中的全部表和表注释；rows 每行按 columns 顺序。",
  z.object(contextFields)
);
dbTool(
  "describe_table",
  "返回表字段、类型、主键、可空性和注释。",
  z.object({ ...contextFields, table: z.string().min(1) })
);
const filterValue = z.union([z.string(), z.number(), z.boolean()]);
rowsTool(
  "read_table_page",
  "分页读取表数据，可筛选、排序、只取需要的字段；看样本就传较小的 limit。rows 每行按 columns 顺序，null 为空值，主键字段总会返回，可用作 rowIdentity。hasMore=true 时用 nextOffset 继续，并保持筛选和排序不变，直到 hasMore=false 才算读完。大表按主键或索引精确查询用 run_read_query 更快。",
  z.object({
    ...contextFields,
    table: z.string().min(1),
    columns: z.array(z.string().min(1)).min(1).optional().describe("只返回这些字段；省略则返回全部"),
    filters: z.array(z.object({
      column: z.string().min(1),
      op: z.enum(["eq", "neq", "in", "contains", "notContains", "startsWith", "gt", "gte", "lt", "lte", "isEmpty", "isNotEmpty", "isNull"]),
      value: filterValue.optional().describe("in、isEmpty、isNotEmpty、isNull 以外必填；大整数用字符串"),
      values: z.array(filterValue.nullable()).optional().describe("仅 in 使用，可含 null"),
    })).max(20).optional().describe("多个条件须同时满足；仅 MySQL 和演示库。isEmpty 含 null 和空字符串，neq、notContains 也会返回 null 行"),
    sort: z.object({ column: z.string().min(1), descending: z.boolean().optional() }).optional().describe("省略则按主键"),
    offset: z.number().int().nonnegative().max(Number.MAX_SAFE_INTEGER).optional().default(0),
    limit: z.number().int().min(1).max(1000).optional().default(200),
  }),
  requireTableQuery
);
dbTool(
  "search_schema",
  "按名称或注释搜索表和字段。",
  z.object({ ...contextFields, keyword: z.string().min(1) })
);
rowsTool(
  "search_values",
  "在表数据中搜索关键字，可限制到指定表。",
  z.object({
    ...contextFields,
    keyword: z.string().min(1),
    table: z.string().min(1).optional(),
    limit: z.number().int().min(1).max(500).optional().default(20),
  })
);
rowsTool(
  "run_read_query",
  "执行单条只读 SELECT，适合统计、联表和按索引精确查询。rows 每行按 columns 顺序，null 才是空值；小数和超大整数以字符串返回以保留精度，重名字段加 #2。truncated=true 表示还有更多行未返回，不能当作完整结果。名称含 update、create、delete 等关键字的字段须加反引号，如 `update_time`。",
  z.object({
    ...contextFields,
    sql: z.string().min(1),
    limit: z.number().int().min(1).max(1000).optional().default(200),
  })
);

const explicitContextFields = {
  connectionId: z.string().min(1),
  database: z.string().min(1),
};
const confirmedField = z.literal(true).describe("用户已授权本次具体操作时传 true");
const designDraft = z.object({
  tableComment: z.string(),
  columns: z.array(z.object({
    originalName: z.string().describe("现有字段原名；新增字段传空字符串"),
    name: z.string().min(1),
    type: z.string().min(1).describe("如 int、int unsigned"),
    unsigned: z.boolean().optional().describe("省略则保留现有属性，新字段默认有符号；不要与 type 冲突"),
    length: z.number().int().nonnegative().nullable().optional(),
    scale: z.number().int().nonnegative().nullable().optional(),
    nullable: z.boolean(),
    primaryKey: z.boolean(),
    primaryKeyOrdinal: z.number().int().positive().nullable().optional(),
    defaultMode: z.string().describe("沿用 get_table_design 返回的 defaultMode"),
    defaultValue: z.string().nullable().optional(),
    comment: z.string(),
  })).min(1).describe("完整目标字段列表；省略现有字段表示删除该字段"),
});

const createDraft = designDraft.extend({
  tableComment: z.string().max(2048),
  columns: z.array(designDraft.shape.columns.element.extend({
    originalName: z.literal("").describe("新字段必须传空字符串"),
    name: z.string().regex(/^[A-Za-z_][A-Za-z0-9_]{0,63}$/),
    defaultMode: z.enum(["none", "null", "value", "expression"]),
    comment: z.string().max(1024),
  }).strict()).min(1).max(256),
}).strict();

const writeAnnotations = {
  readOnlyHint: false,
  destructiveHint: true,
  idempotentHint: false,
  openWorldHint: false,
};

function writeTool(name, description, inputSchema, prepare = (args) => args) {
  register(name, { description, inputSchema, annotations: writeAnnotations },
    async (args) => control.request("db_tool", { func: name, args: await prepare(args) }));
}

const SIGNATURES = ["schemaSignature", "sourceSignature", "previewSignature", "signature"];

// A preview tool and the tool that applies exactly what was previewed.
function previewedChange({ preview, apply, table, draft }) {
  const target = { ...explicitContextFields, table };
  register(preview.name, {
    description: preview.description,
    inputSchema: z.object({ ...target, draft }), annotations: readOnlyAnnotations,
  }, async (args) => {
    const answer = await control.request("db_tool", { func: preview.name, args });
    const signatures = Object.fromEntries(
      apply.signatures.map((field) => [field, answer?.[field]]).filter(([, value]) => value)
    );
    const shown = Object.fromEntries(Object.entries(answer ?? {}).filter(([field]) => !SIGNATURES.includes(field)));
    // Without every signature the desktop has nothing it would let through.
    if (Object.keys(signatures).length < apply.signatures.length) return shown;
    const { connectionId, database, table: name } = args;
    const previewId = previews.remember(apply.name, { connectionId, database, table: name }, { ...args, ...signatures });
    return { ...shown, previewId };
  });
  register(apply.name, {
    description: apply.description,
    inputSchema: z.object({ ...target, previewId: z.string().min(1), confirmed: confirmedField }),
    annotations: writeAnnotations,
  }, async ({ previewId, confirmed, ...scope }) => {
    const request = previews.recall(apply.name, previewId, scope);
    const answer = await control.request("db_tool", { func: apply.name, args: { ...request, confirmed } });
    previews.forget(previewId);
    return answer;
  });
}

dbTool(
  "get_table_design",
  "读取完整表设计：字段类型、长度、默认值、主键和注释。修改结构前先读取。",
  z.object({ ...explicitContextFields, table: z.string().min(1) })
);
previewedChange({
  table: z.string().regex(/^[A-Za-z_][A-Za-z0-9_]{0,63}$/),
  draft: createDraft,
  preview: {
    name: "preview_create_table",
    description: "预览在 MySQL 新建空表：校验字段、主键和同名表，返回 SQL、警告和 15 分钟内有效的 previewId，不写数据库。不支持自增、外键和普通索引。把目标库、表名、字段和警告展示给用户确认。",
  },
  apply: {
    name: "create_table",
    signatures: ["previewSignature"],
    description: "创建已预览并经用户同意的空表。同名表或视图会拒绝，绝不覆盖。",
  },
});
previewedChange({
  table: z.string().min(1),
  draft: designDraft,
  preview: {
    name: "preview_table_design_change",
    description: "预览表结构修改，返回 SQL、冲突、警告和 15 分钟内有效的 previewId，不修改数据库。draft 是修改后的完整设计，漏写的字段会被删除。conflicts 须为空，并向用户说明删除字段等影响。",
  },
  apply: {
    name: "apply_table_design_change",
    signatures: ["schemaSignature", "sourceSignature", "previewSignature"],
    description: "应用已预览并经用户同意的表结构修改。预览后表又变过会拒绝。结构修改不能撤销，重要数据先备份。",
  },
});
register(
  "preview_write_query",
  {
    title: "预览数据修改",
    description: "试执行一条 INSERT/UPDATE/DELETE/REPLACE 后立即撤销，返回 affectedRows（会影响的行数）和最多 20 行的改动前后。执行期间会短暂锁住相关行；自增编号可能跳号。previewed=false 表示该表无法撤销，没有试执行。",
    inputSchema: z.object({ ...explicitContextFields, sql: z.string().min(1) }),
    annotations: { ...readOnlyAnnotations, idempotentHint: false },
  },
  async (args) => {
    await requireWriteCheck();
    return control.request("db_tool", { func: "preview_write_query", args });
  }
);
writeTool(
  "run_write_query",
  "执行单条 INSERT/UPDATE/DELETE/REPLACE。影响行数与 expectedRows 不符时自动撤销并报错，数据不变。返回改动前后；有 undoId 时可用 undo_ai_write 撤销，auditMode=manual 则只能手动还原。改表结构用 preview_table_design_change。",
  z.object({
    ...explicitContextFields,
    sql: z.string().min(1),
    expectedRows: z.number().int().nonnegative().nullable()
      .describe("用户同意的影响行数，取 preview_write_query 的 affectedRows；仅当预览返回 previewed=false 且用户知情同意时传 null，不核对"),
    confirmed: confirmedField,
  }),
  async (args) => {
    if (args.expectedRows !== null) await requireWriteCheck();
    return args;
  }
);
register(
  "list_ai_writes",
  {
    title: "列出 AI 做过的修改",
    description: "列出 AI 在指定库最近 20 次数据修改（时间、表、增改删行数、能否撤销），新的在前。传 undoId 则返回那次修改的改动前后，最多 20 行。",
    inputSchema: z.object({ ...explicitContextFields, undoId: z.string().min(1).optional() }),
    annotations: readOnlyAnnotations,
  },
  async (args) => {
    await requireCapability("write_undo", "撤销 AI 的修改");
    return control.request("db_tool", { func: "list_ai_writes", args });
  }
);
writeTool(
  "undo_ai_write",
  "撤销 AI 用 run_write_query 做的一次修改，整次一起恢复。只要有一行后来又被改过就全部不撤，并说明是哪一行，不要改用写入语句强行覆盖。导入、改表结构、删表等不能用它撤销。",
  z.object({ ...explicitContextFields, undoId: z.string().min(1), confirmed: confirmedField }),
  async (args) => {
    await requireCapability("write_undo", "撤销 AI 的修改");
    return args;
  }
);
writeTool(
  "copy_tables",
  "复制表结构和数据到指定连接及数据库。copy 模式重名自动加后缀；overwrite 模式覆盖目标同名表，需明确授权覆盖。逐表检查失败项。",
  z.object({
    sourceConnectionId: z.string().min(1),
    sourceDatabase: z.string().min(1),
    tables: z.array(z.string().min(1)).min(1),
    targetConnectionId: z.string().min(1),
    targetDatabase: z.string().min(1),
    mode: z.enum(["copy", "overwrite"]).default("copy"),
    confirmed: confirmedField,
  })
);
writeTool(
  "rename_table",
  "重命名指定表，保留结构与数据；必须取得用户授权。",
  z.object({
    ...explicitContextFields,
    table: z.string().min(1),
    newName: z.string().min(1),
    confirmed: confirmedField,
  })
);
writeTool(
  "drop_tables",
  "删除指定表及其中全部数据。必须取得用户明确授权；不能一键撤销，重要数据应先备份。逐表检查 dropped 和 failed。",
  z.object({
    ...explicitContextFields,
    tables: z.array(z.string().min(1)).min(1),
    confirmed: confirmedField,
  })
);
register(
  "refresh_table",
  {
    title: "刷新黑猫中的表",
    description: "修改数据或结构后刷新黑猫中的目标表。",
    inputSchema: z.object({ ...explicitContextFields, table: z.string().min(1) }),
    annotations: uiAnnotations,
  },
  (args) => control.request("ui_action", { action: "refresh_table", args })
);

register(
  "open_table",
  {
    title: "在黑猫中打开表",
    description: "打开指定表，隐藏窗口仅被动显示、不抢焦点；成功表示首屏数据可用，不代表动画播放完成。支持筛选排序。",
    inputSchema: z.object({
      ...contextFields,
      table: z.string().min(1),
      filter: z.string().optional().describe("打开后应用的筛选关键字；空字符串清除筛选"),
      filterMode: z.enum(["exact", "continuous", "fuzzy"]).optional().describe("筛选匹配方式，缺省沿用黑猫当前设置"),
      sort: z.object({ column: z.string(), descending: z.boolean().optional() }).optional().describe("打开后应用的排序"),
    }),
    annotations: uiAnnotations,
  },
  (args) => control.request("ui_action", { action: "open_table", args })
);
register(
  "select_database",
  {
    title: "切换黑猫当前数据库",
    description: "把黑猫界面切到指定连接的数据库，等同于在侧栏选择该库。",
    inputSchema: z.object({
      connectionId: z.string().min(1).optional().describe("连接 ID；省略时使用当前连接"),
      database: z.string().min(1),
    }),
    annotations: uiAnnotations,
  },
  (args) => control.request("ui_action", { action: "select_database", args })
);
register(
  "open_sql",
  {
    title: "在黑猫中打开 SQL 查询",
    description: "新建 SQL 查询标签并预填 SQL。run=true 时直接执行，仅限只读查询（写操作请用 run_write_query）。",
    inputSchema: z.object({
      ...contextFields,
      sql: z.string().min(1),
      run: z.boolean().optional().describe("true 时执行只读查询并返回状态与行数"),
    }),
    annotations: uiAnnotations,
  },
  (args) => control.request("ui_action", { action: "open_sql", args })
);
register(
  "select_range",
  {
    title: "在黑猫表中选中区域",
    description: "打开表并选中起止行列构成的矩形区域；行必须在已加载页内。",
    inputSchema: z.object({
      ...contextFields,
      table: z.string().min(1),
      startRowKey: z.string().optional(),
      startRowIdentity: z.record(z.string(), z.union([z.string(), z.number(), z.null()])).optional(),
      endRowKey: z.string().optional(),
      endRowIdentity: z.record(z.string(), z.union([z.string(), z.number(), z.null()])).optional(),
      startColumn: z.string().min(1),
      endColumn: z.string().optional(),
    }),
    annotations: uiAnnotations,
  },
  (args) => control.request("ui_action", { action: "select_range", args })
);
register(
  "scroll_table",
  {
    title: "滚动黑猫表格",
    description: "真实滚动表格：上下左右一屏或多屏、首行/末行；必要时加载目标窗口，不改变筛选排序。返回实际可见范围。",
    inputSchema: z.object({
      ...contextFields,
      table: z.string().min(1),
      direction: z.enum(["up", "down", "left", "right", "top", "bottom"]),
      screens: z.number().int().min(1).max(5).optional().default(1),
    }),
    annotations: uiAnnotations,
  },
  (args) => control.request("ui_action", { action: "scroll_table", args })
);
register(
  "run_ui_actions",
  {
    title: "批量执行黑猫界面动作",
    description: "按顺序执行 1-20 个界面动作：open_table、focus_column、focus_row、focus_cell、scroll_table、select_database、open_sql、select_range、refresh_table，以及只显示黑猫窗口的 reveal_window。遇错即停，不回滚已完成动作。demo 逐步停留，fast 不等待。",
    inputSchema: z.object({
      steps: z.array(z.object({
        action: z.string().min(1),
        args: z.record(z.string(), z.unknown()).optional().default({}),
      })).min(1).max(20),
      mode: z.enum(["fast", "demo"]).optional().default("fast"),
      pauseMs: z.number().int().min(100).max(3000).optional().default(600),
      detail: z.enum(["compact", "full"]).optional().default("compact"),
    }),
    annotations: uiAnnotations,
  },
  async ({ steps, ...options }) => runUiActionBatch(control, steps, options)
);
register(
  "focus_cell",
  {
    title: "在黑猫中定位行、字段或单元格",
    description: "打开表并定位：只传 column 定位字段，只传行定位整行，都传定位单元格。行用完整主键 rowIdentity（复合主键须齐全）；MySQL/演示库中未加载的行会在独立筛选标签中打开，不影响原标签。其他引擎和 rowKey 仅限已加载的行。",
    inputSchema: z.object({
      ...contextFields,
      table: z.string().min(1),
      column: z.string().min(1).optional(),
      rowKey: z.string().min(1).optional(),
      rowIdentity: z.record(z.string(), z.union([z.string(), z.number(), z.null()])).optional(),
    }).refine((value) => value.column || value.rowKey || value.rowIdentity, "必须提供 column、rowKey 或 rowIdentity"),
    annotations: uiAnnotations,
  },
  (args) => {
    const hasRow = args.rowKey || args.rowIdentity;
    const action = !hasRow ? "focus_column" : args.column ? "focus_cell" : "focus_row";
    return control.request("ui_action", { action, args });
  }
);

register(
  "export_table_xlsx",
  {
    title: "导出表为 XLSX",
    description: "只读提取整张表，并在黑猫 Agent Files 目录新建 XLSX，不覆盖已有文件。",
    inputSchema: z.object({ ...contextFields, table: z.string().min(1) }),
    annotations: {
      readOnlyHint: false,
      destructiveHint: false,
      idempotentHint: false,
      openWorldHint: false,
    },
  },
  (args) => control.request("export_table", { args })
);

register(
  "preview_import_xlsx",
  {
    title: "预览 XLSX 整表导入",
    description: "读取本地 XLSX、校验字段和主键并生成 15 分钟有效的预览，不修改数据库。必须先预览才能导入。",
    inputSchema: z.object({
      ...contextFields,
      table: z.string().min(1),
      sourcePath: z.string().min(1),
      sheet: z.string().min(1).optional(),
    }),
    annotations: readOnlyAnnotations,
  },
  (args) => previewExternalImport(control, args)
);
register(
  "import_table_xlsx",
  {
    title: "确认 XLSX 整表导入",
    description: "执行已预览的整表覆盖。必须 confirmReplace=true；黑猫会先生成原表数据的 XLSX 备份，备份失败则不会修改数据库。",
    inputSchema: z.object({
      previewId: z.string().uuid(),
      confirmReplace: z.boolean().describe("用户明确确认整表覆盖后必须为 true"),
    }),
    annotations: {
      readOnlyHint: false,
      destructiveHint: true,
      idempotentHint: false,
      openWorldHint: false,
    },
  },
  (args) => executeExternalImport(control, args)
);

const TABLE_TRANSFER_TIMEOUT_MS = 600_000;

register(
  "list_table_transfer_templates",
  {
    title: "列出转表模板",
    description: "列出黑猫「一键转表」模板（含决胜1、决胜2及自定义模板）的 id、名称、脚本和工程路径、冲突策略、是否就绪，以及当前是否在转表。",
    inputSchema: z.object({}),
    annotations: readOnlyAnnotations,
  },
  async () => {
    await requireCapability("table_transfer", "一键转表");
    return control.request("table_transfer", { action: "list" });
  }
);

register(
  "run_table_transfer",
  {
    title: "一键转表",
    description: "按黑猫已配模板执行一键转表（跑脚本 → 找产出 → SVN 更新工程 → 覆盖进 assets）。template 传模板名或 ID（如“决胜2”“决胜1”“juesheng-2”“juesheng-1”），不接受任意外部脚本路径。",
    inputSchema: z.object({
      template: z.string().min(1).describe("模板名或 ID，如 决胜2、决胜1、juesheng-2、juesheng-1"),
      skipSvnUpdate: z.boolean().optional().describe("true 时跳过 SVN 更新，仅跑脚本并拷贝产出"),
      conflictStrategy: z.enum(["theirs", "mine", "manual"]).optional().describe("临时覆盖本次 SVN 冲突策略"),
      confirmed: confirmedField,
    }),
    annotations: writeAnnotations,
  },
  async (args) => {
    await requireCapability("table_transfer", "一键转表");
    return control.request("table_transfer", { action: "run", args }, { timeoutMs: TABLE_TRANSFER_TIMEOUT_MS });
  }
);

registerRelationTools(register, control);

// Built per connection over stdio and per request over HTTP.
async function createServer() {
  const server = new McpServer({ name: "blackcat", version: "1.0.0" }, {
    instructions: INSTRUCTIONS,
    // One notice for a change of permissions, however many tools it switches.
    debouncedNotificationMethods: ["notifications/tools/list_changed"],
  });
  const hidden = toolsOf(await hiddenGroups(PERMISSIONS_FILE));
  const tools = new Map(toolRegistrations.map(({ name, config, handler }) => [
    name, server.registerTool(name, config, handler),
  ]));
  for (const name of hidden) tools.get(name).disable();
  if (httpConfigIndex < 0) stdioTools.push(tools);
  return server;
}

async function applyPermissions() {
  const hidden = toolsOf(await hiddenGroups(PERMISSIONS_FILE));
  for (const tools of stdioTools) {
    for (const [name, tool] of tools) {
      if (tool.enabled === hidden.has(name)) tool.update({ enabled: !hidden.has(name) });
    }
  }
  transportServer.toolsChanged?.();
}

const stdioTools = [];

const httpConfigIndex = process.argv.indexOf("--http-config");
const transportServer = httpConfigIndex < 0
  ? serveStdio(createServer)
  : await serveHttp(createServer, JSON.parse(await readFile(process.argv[httpConfigIndex + 1], "utf8")));

const stopWatching = watchPermissions(PERMISSIONS_FILE, applyPermissions);

if (httpConfigIndex >= 0) {
  process.stdout.write("ready\n");
  process.stdin.resume();
  process.stdin.once("end", () => process.exit(0));
}

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.once(signal, async () => {
    stopWatching();
    control.close();
    await transportServer.close();
    process.exit(0);
  });
}
