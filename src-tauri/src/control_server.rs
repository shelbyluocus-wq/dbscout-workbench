//! Local control endpoint for the external MCP server (`mcp-server.mjs`).
//!
//! Listens on a random loopback TCP port speaking JSON-lines (same style as
//! the agent sidecar stdio protocol). Every connection must authenticate with
//! the per-launch random token before any request is served. The endpoint
//! address + token are published through a discovery file at
//! `<app_data_dir>/control-endpoint.json` so the MCP server can find the
//! running app.
//!
//! Database tools are allowlisted at this endpoint. Mutations require explicit
//! targets and confirmation; table design reuses the preview signature checks.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex, RwLock, Semaphore};
use tokio::time::timeout;

use crate::agent::AgentContext;
use crate::control_lanes::{self, write_line, Lane};
use crate::types::{AppState, RuntimeConnection};
use crate::window_reveal;

/// Window event consumed by the frontend (mirrors the sidecar
/// `workbench_action` payload contract handled in useAgent.js).
pub const CONTROL_WORKBENCH_ACTION_EVENT: &str = "control-workbench-action";

const DISCOVERY_FILE_NAME: &str = "control-endpoint.json";
const CONFIG_FILE_NAME: &str = "control-config.json";
const CONTROL_PROTOCOL_VERSION: u32 = 1;
const UI_ACTION_TIMEOUT: Duration = Duration::from_secs(30);
const READ_DB_TOOL_TIMEOUT: Duration = Duration::from_secs(90);
const EXPORT_TABLE_TIMEOUT: Duration = Duration::from_secs(180);
const FRONTEND_READY_TIMEOUT: Duration = Duration::from_secs(45);
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_IMPORT_ROWS: usize = 50_000;
/// Reads all AI clients together may have running. A database pool holds five
/// connections, which the person's own browsing uses too.
static AI_READS: Semaphore = Semaphore::const_new(3);

/// Read-only DB tools the endpoint is allowed to forward to `db_bridge`.
const READ_ONLY_DB_TOOLS: &[&str] = &[
    "get_database_profile",
    "refresh_database_profile",
    "search_database_profile",
    "find_related_tables",
    "list_databases",
    "list_tables",
    "describe_table",
    "sample_rows",
    "read_table_page",
    "search_schema",
    "search_values",
    "run_read_query",
];

/// UI actions forwarded to the frontend as `control-workbench-action` events.
const UI_ACTIONS: &[&str] = &[
    "open_table",
    "focus_column",
    "focus_row",
    "focus_cell",
    "reveal_window",
    "refresh_table",
    "select_database",
    "open_sql",
    "select_range",
    "scroll_table",
    "get_view_state",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct EndpointInfo {
    port: u16,
    token: String,
    pid: u32,
    version: String,
    protocol_version: u32,
}

fn default_true() -> bool {
    true
}

/// Coarse permission groups for the external MCP, toggled from the 黑猫 MCP
/// dialog. Reading is always allowed while the master switch is on; every
/// group defaults to true so older config files keep today's behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPermissions {
    #[serde(default)]
    pub read_project: bool,
    #[serde(default)]
    pub scan_relations: bool,
    #[serde(default)]
    pub edit_relations: bool,
    #[serde(default = "default_true")]
    pub navigate: bool,
    #[serde(default = "default_true")]
    pub write_data: bool,
    #[serde(default = "default_true")]
    pub schema: bool,
    #[serde(default = "default_true")]
    pub manage_tables: bool,
    #[serde(default = "default_true")]
    pub table_transfer: bool,
}

impl Default for McpPermissions {
    fn default() -> Self {
        Self {
            read_project: false,
            scan_relations: false,
            edit_relations: false,
            navigate: true,
            write_data: true,
            schema: true,
            manage_tables: true,
            table_transfer: true,
        }
    }
}

/// A permission group that can gate a control request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpPermission {
    ReadProject,
    ScanRelations,
    EditRelations,
    Navigate,
    WriteData,
    Schema,
    ManageTables,
    TableTransfer,
}

impl McpPermission {
    fn label(self) -> &'static str {
        match self {
            McpPermission::ReadProject => "读取绑定项目代码",
            McpPermission::ScanRelations => "后台关联扫描",
            McpPermission::EditRelations => "修改本地关联规则",
            McpPermission::Navigate => "操作黑猫界面",
            McpPermission::WriteData => "修改数据",
            McpPermission::Schema => "修改表结构",
            McpPermission::ManageTables => "复制、重命名和删除表",
            McpPermission::TableTransfer => "一键转表",
        }
    }

    fn granted(self, permissions: &McpPermissions) -> bool {
        match self {
            McpPermission::ReadProject => permissions.read_project,
            McpPermission::ScanRelations => permissions.scan_relations,
            McpPermission::EditRelations => permissions.edit_relations,
            McpPermission::Navigate => permissions.navigate,
            McpPermission::WriteData => permissions.write_data,
            McpPermission::Schema => permissions.schema,
            McpPermission::ManageTables => permissions.manage_tables,
            McpPermission::TableTransfer => permissions.table_transfer,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalMcpStatus {
    http: HttpMcpStatus,
    enabled: bool,
    running: bool,
    connected_clients: usize,
    protocol_version: u32,
    endpoint_file: String,
    node_path: String,
    server_path: String,
    app_path: String,
    install_command: String,
    codex_install_command: String,
    permissions: McpPermissions,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct HttpMcpStatus {
    url: String,
    token: String,
    error: String,
}

pub struct ControlServerState {
    http_status: RwLock<HttpMcpStatus>,
    http_child: Mutex<Option<tokio::process::Child>>,
    enabled: AtomicBool,
    permissions: RwLock<McpPermissions>,
    ui_ready: AtomicBool,
    active_clients: AtomicUsize,
    activity: ActivityTracker,
    endpoint: RwLock<Option<EndpointInfo>>,
    ui_context: RwLock<Value>,
    queued_ui_actions: Mutex<Vec<Value>>,
    pending_ui_actions: Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>,
}

impl Default for ControlServerState {
    fn default() -> Self {
        Self {
            http_status: RwLock::new(HttpMcpStatus::default()),
            http_child: Mutex::new(None),
            enabled: AtomicBool::new(true),
            permissions: RwLock::new(McpPermissions::default()),
            ui_ready: AtomicBool::new(false),
            active_clients: AtomicUsize::new(0),
            activity: ActivityTracker::default(),
            endpoint: RwLock::new(None),
            ui_context: RwLock::new(serde_json::json!({})),
            queued_ui_actions: Mutex::new(Vec::new()),
            pending_ui_actions: Mutex::new(HashMap::new()),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum ControlRequest {
    Hello {
        token: String,
    },
    DbTool {
        id: String,
        func: String,
        #[serde(default)]
        args: Value,
    },
    UiAction {
        id: String,
        action: String,
        #[serde(default)]
        args: Value,
    },
    GetContext {
        id: String,
    },
    GetConnections {
        id: String,
    },
    ExportTable {
        id: String,
        #[serde(default)]
        args: Value,
    },
    ImportTable {
        id: String,
        #[serde(default)]
        args: Value,
    },
    TableTransfer {
        id: String,
        action: String,
        #[serde(default)]
        args: Value,
    },
}

fn parse_control_request(line: &str) -> Result<ControlRequest, String> {
    serde_json::from_str::<ControlRequest>(line)
        .map_err(|error| format!("invalid control request: {error}"))
}

fn is_allowed_db_tool(func: &str) -> bool {
    crate::config_relations::assistant::allowed(func)
        || READ_ONLY_DB_TOOLS.contains(&func)
        || crate::control_table_tools::READ_TOOLS.contains(&func)
        || crate::control_table_tools::WRITE_TOOLS.contains(&func)
}

fn is_allowed_ui_action(action: &str) -> bool {
    UI_ACTIONS.contains(&action)
}

/// The permission group that gates a control request, if any. Reads, context,
/// connection discovery, export and `refresh_table` stay ungated — the master
/// `enabled` switch is the only thing that can stop them. `refresh_table`
/// keeps the visible table consistent after writes, so it must not be blocked
/// by the navigate group (its window reveal is suppressed separately instead).
fn required_permission(request: &ControlRequest) -> Option<McpPermission> {
    match request {
        ControlRequest::DbTool { func, .. } => match func.as_str() {
            name if crate::config_relations::assistant::PROJECT_TOOLS.contains(&name) => Some(McpPermission::ReadProject),
            name if crate::config_relations::assistant::RULE_TOOLS.contains(&name) => Some(McpPermission::EditRelations),
            "start_reference_scan" | "preview_relation_rule" | "test_relation_rule_page" => Some(McpPermission::ScanRelations),
            "control_reference_scan" => {
                if let ControlRequest::DbTool { args, .. } = request {
                    if args.get("action").and_then(Value::as_str) == Some("resume") { return Some(McpPermission::ScanRelations); }
                }
                None
            }
            // A preview runs the statement before undoing it, so it needs the same leave.
            "run_write_query" | "preview_write_query" | "undo_ai_write" => Some(McpPermission::WriteData),
            "apply_table_design_change" | "create_table" => Some(McpPermission::Schema),
            "copy_tables" | "rename_table" | "drop_tables" => Some(McpPermission::ManageTables),
            _ => None,
        },
        ControlRequest::UiAction { action, .. } => match action.as_str() {
            "open_table" | "focus_column" | "focus_row" | "focus_cell" | "reveal_window"
            | "select_database" | "open_sql" | "select_range" | "scroll_table" => {
                Some(McpPermission::Navigate)
            }
            _ => None,
        },
        ControlRequest::ImportTable { .. } => Some(McpPermission::WriteData),
        ControlRequest::TableTransfer { .. } => Some(McpPermission::TableTransfer),
        _ => None,
    }
}

/// Activity classification for the `control-activity` window event: `write`
/// for permission-gated mutations, `ui` for any UI action, `read` for reads.
/// Hello is not activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlActivityKind {
    Read,
    Ui,
    Write,
}

impl ControlActivityKind {
    fn rank(self) -> u8 {
        match self {
            ControlActivityKind::Read => 1,
            ControlActivityKind::Ui => 2,
            ControlActivityKind::Write => 3,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ControlActivitySnapshot {
    pub seq: u64,
    pub active_count: usize,
    pub active_kind: Option<ControlActivityKind>,
}

#[derive(Default)]
struct ActivityTrackerInner {
    next_id: u64,
    seq: u64,
    in_flight: HashMap<u64, ControlActivityKind>,
}

#[derive(Default)]
struct ActivityTracker {
    inner: std::sync::Mutex<ActivityTrackerInner>,
}

impl ActivityTracker {
    fn strongest_kind(
        in_flight: &HashMap<u64, ControlActivityKind>,
    ) -> Option<ControlActivityKind> {
        in_flight.values().copied().max_by_key(|kind| kind.rank())
    }

    fn begin(&self, kind: ControlActivityKind) -> (u64, ControlActivitySnapshot) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.next_id += 1;
        inner.seq += 1;
        let id = inner.next_id;
        inner.in_flight.insert(id, kind);
        let snapshot = ControlActivitySnapshot {
            seq: inner.seq,
            active_count: inner.in_flight.len(),
            active_kind: Self::strongest_kind(&inner.in_flight),
        };
        (id, snapshot)
    }

    fn end(&self, id: u64) -> Option<ControlActivitySnapshot> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.in_flight.remove(&id)?;
        inner.seq += 1;
        Some(ControlActivitySnapshot {
            seq: inner.seq,
            active_count: inner.in_flight.len(),
            active_kind: Self::strongest_kind(&inner.in_flight),
        })
    }

    fn snapshot(&self) -> ControlActivitySnapshot {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ControlActivitySnapshot {
            seq: inner.seq,
            active_count: inner.in_flight.len(),
            active_kind: Self::strongest_kind(&inner.in_flight),
        }
    }
}

fn activity_event_payload(
    phase: &str,
    kind: ControlActivityKind,
    id: u64,
    snapshot: &ControlActivitySnapshot,
) -> Value {
    serde_json::json!({
        "phase": phase,
        "kind": kind,
        "id": format!("activity-{id}"),
        "seq": snapshot.seq,
        "activeCount": snapshot.active_count,
        "activeKind": snapshot.active_kind,
    })
}

struct ActivityGuard {
    app: AppHandle,
    id: u64,
    kind: ControlActivityKind,
}

impl ActivityGuard {
    fn start(app: &AppHandle, kind: ControlActivityKind) -> Self {
        let (id, snapshot) = app.state::<ControlServerState>().activity.begin(kind);
        let _ = app.emit(
            "control-activity",
            activity_event_payload("start", kind, id, &snapshot),
        );
        Self {
            app: app.clone(),
            id,
            kind,
        }
    }
}

impl Drop for ActivityGuard {
    fn drop(&mut self) {
        if let Some(snapshot) = self
            .app
            .state::<ControlServerState>()
            .activity
            .end(self.id)
        {
            let _ = self.app.emit(
                "control-activity",
                activity_event_payload("end", self.kind, self.id, &snapshot),
            );
        }
    }
}

fn read_request_timeout(request: &ControlRequest) -> Option<Duration> {
    match request {
        ControlRequest::DbTool { func, .. }
            if lane_of(request) == Lane::Read || func == "preview_write_query" =>
        {
            Some(READ_DB_TOOL_TIMEOUT)
        }
        ControlRequest::TableTransfer { action, .. } if action == "list" => {
            Some(READ_DB_TOOL_TIMEOUT)
        }
        ControlRequest::ExportTable { .. } => Some(EXPORT_TABLE_TIMEOUT),
        _ => None,
    }
}

/// Statements that must run in the order they were sent, and the refresh that
/// is meant to show their result.
fn lane_of(request: &ControlRequest) -> Lane {
    match request {
        ControlRequest::UiAction { action, .. } if action == "refresh_table" => Lane::Write,
        ControlRequest::UiAction { .. } | ControlRequest::GetContext { .. } => Lane::Interface,
        ControlRequest::TableTransfer { action, .. } if action == "run" => Lane::Write,
        ControlRequest::TableTransfer { .. } => Lane::Read,
        _ if required_permission(request).is_some_and(|permission| {
            matches!(
                permission,
                McpPermission::WriteData
                    | McpPermission::Schema
                    | McpPermission::ManageTables
                    | McpPermission::EditRelations
            )
        }) =>
        {
            Lane::Write
        }
        _ => Lane::Read,
    }
}

fn activity_kind(request: &ControlRequest) -> Option<ControlActivityKind> {
    if matches!(request, ControlRequest::DbTool { func, .. } if func == "preview_write_query") {
        return Some(ControlActivityKind::Read);
    }
    if matches!(request, ControlRequest::TableTransfer { action, .. } if action == "run") {
        return Some(ControlActivityKind::Write);
    }
    if matches!(request, ControlRequest::TableTransfer { .. }) {
        return Some(ControlActivityKind::Read);
    }
    if matches!(request, ControlRequest::UiAction { .. }) {
        return Some(ControlActivityKind::Ui);
    }
    if matches!(required_permission(request), Some(McpPermission::WriteData | McpPermission::Schema | McpPermission::ManageTables | McpPermission::EditRelations)) {
        return Some(ControlActivityKind::Write);
    }
    if matches!(request, ControlRequest::Hello { .. }) {
        return None;
    }
    Some(ControlActivityKind::Read)
}

fn arg_str(args: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(value) = args.get(*key).and_then(Value::as_str) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

/// Build the `control-workbench-action` event payload. Shape matches the
/// sidecar `workbench_action` payload that `normalizeWorkbenchAction` in
/// useAgent.js accepts; the frontend performs the final validation.
fn build_ui_action_payload(
    action: &str,
    args: &Value,
    fallback_connection_id: &str,
    fallback_database: &str,
) -> Result<Value, String> {
    if !is_allowed_ui_action(action) {
        return Err(format!("unsupported ui action: {action}"));
    }
    let table_name = arg_str(args, &["tableName", "table"]);
    if !matches!(action, "reveal_window" | "select_database" | "open_sql" | "get_view_state") && table_name.is_empty() {
        return Err("missing or invalid argument: tableName/table".to_string());
    }
    let mut connection_id = arg_str(args, &["connectionId", "connection_id"]);
    if connection_id.is_empty() {
        connection_id = fallback_connection_id.to_string();
    }
    let mut database = arg_str(args, &["database"]);
    if database.is_empty() {
        database = fallback_database.to_string();
    }
    let mut payload = serde_json::json!({
        "requestId": format!("control-{}", uuid::Uuid::new_v4().simple()),
        "action": action,
        "connectionId": connection_id,
        "database": database,
        "tableName": table_name,
        "tableComment": arg_str(args, &["tableComment", "table_comment"]),
    });
    if let Some(step) = args.get("demoStep").and_then(Value::as_str) {
        payload["demoStep"] = Value::String(step.chars().take(16).collect());
    }
    if action == "scroll_table" {
        let direction = arg_str(args, &["direction"]);
        if !["up", "down", "left", "right", "top", "bottom"].contains(&direction.as_str()) {
            return Err("direction 必须是 up/down/left/right/top/bottom".to_string());
        }
        let screens = match args.get("screens") {
            None => 1,
            Some(value) => value.as_u64().filter(|value| (1..=5).contains(value))
                .ok_or("screens 必须是 1-5 的整数")?,
        };
        payload["direction"] = Value::String(direction);
        payload["screens"] = serde_json::json!(screens);
    }
    if action == "focus_column" || action == "focus_cell" {
        let column_name = arg_str(args, &["columnName", "column"]);
        if column_name.is_empty() {
            return Err("missing or invalid argument: columnName/column".to_string());
        }
        payload["columnName"] = Value::String(column_name);
    }
    if action == "focus_row" || action == "focus_cell" {
        let row_key = arg_str(args, &["rowKey", "row_key"]);
        let row_identity = args
            .get("rowIdentity")
            .or_else(|| args.get("row_identity"))
            .filter(|value| value.is_object())
            .cloned();
        if row_key.is_empty() && row_identity.is_none() {
            return Err("missing or invalid argument: rowKey/rowIdentity".to_string());
        }
        payload["rowKey"] = Value::String(row_key);
        if let Some(identity) = row_identity {
            payload["rowIdentity"] = identity;
        }
    }
    if action == "open_table" {
        if let Some(filter) = args.get("filter").and_then(Value::as_str) {
            payload["filter"] = Value::String(filter.to_string());
        }
        if let Some(mode) = args.get("filterMode").or_else(|| args.get("filter_mode")).and_then(Value::as_str) {
            payload["filterMode"] = Value::String(mode.to_string());
        }
        if let Some(sort) = args.get("sort").filter(|value| value.is_object()) {
            payload["sort"] = sort.clone();
        }
    }
    if action == "select_database" {
        if database.is_empty() {
            return Err("missing or invalid argument: database".to_string());
        }
    }
    if action == "open_sql" {
        let sql = arg_str(args, &["sql", "query"]);
        if sql.is_empty() {
            return Err("missing or invalid argument: sql".to_string());
        }
        let sql = if args.get("run").and_then(Value::as_bool) == Some(true) {
            crate::agent::sql_guard::validate_read_only_sql(&sql, crate::agent::sql_guard::ReadOnlyLimit::None)
                .map_err(|_| "界面里只能直接执行只读查询；修改数据请用 run_write_query".to_string())?
        } else {
            sql
        };
        payload["sql"] = Value::String(sql);
        payload["run"] = Value::Bool(args.get("run").and_then(Value::as_bool) == Some(true));
    }
    if action == "select_range" {
        let start_key = arg_str(args, &["startRowKey", "start_row_key"]);
        let start_identity = args.get("startRowIdentity").or_else(|| args.get("start_row_identity")).filter(|value| value.is_object()).cloned();
        if start_key.is_empty() && start_identity.is_none() {
            return Err("missing or invalid argument: startRowKey/startRowIdentity".to_string());
        }
        let start_column = arg_str(args, &["startColumn", "start_column"]);
        if start_column.is_empty() {
            return Err("missing or invalid argument: startColumn".to_string());
        }
        payload["startRowKey"] = Value::String(start_key);
        if let Some(identity) = start_identity { payload["startRowIdentity"] = identity; }
        payload["startColumn"] = Value::String(start_column);
        payload["endRowKey"] = Value::String(arg_str(args, &["endRowKey", "end_row_key"]));
        if let Some(identity) = args.get("endRowIdentity").or_else(|| args.get("end_row_identity")).filter(|value| value.is_object()) { payload["endRowIdentity"] = identity.clone(); }
        payload["endColumn"] = Value::String(arg_str(args, &["endColumn", "end_column"]));
    }
    Ok(payload)
}

fn discovery_payload(port: u16, token: &str, pid: u32, version: &str) -> Value {
    serde_json::json!({
        "port": port,
        "token": token,
        "pid": pid,
        "version": version,
        "protocolVersion": CONTROL_PROTOCOL_VERSION,
    })
}

fn response_ok(id: &str, data: Value) -> Value {
    serde_json::json!({ "id": id, "ok": true, "data": data })
}

fn response_err(id: &str, error: &str) -> Value {
    serde_json::json!({ "id": id, "ok": false, "error": error })
}

fn request_id(request: &ControlRequest) -> &str {
    match request {
        ControlRequest::DbTool { id, .. }
        | ControlRequest::UiAction { id, .. }
        | ControlRequest::GetContext { id }
        | ControlRequest::GetConnections { id }
        | ControlRequest::ExportTable { id, .. }
        | ControlRequest::ImportTable { id, .. }
        | ControlRequest::TableTransfer { id, .. } => id.as_str(),
        ControlRequest::Hello { .. } => "",
    }
}

fn request_needs_frontend_ready(request: &ControlRequest) -> bool {
    !matches!(request, ControlRequest::Hello { .. } | ControlRequest::TableTransfer { .. })
        && !matches!(
            request,
            ControlRequest::UiAction { action, .. } if action == "reveal_window"
        )
}

async fn wait_for_frontend_ready(app: &AppHandle) -> Result<(), String> {
    timeout(FRONTEND_READY_TIMEOUT, async {
        while !app
            .state::<ControlServerState>()
            .ui_ready
            .load(Ordering::Acquire)
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .map_err(|_| "黑猫后台已启动，但数据库连接恢复超时，请打开黑猫检查连接状态".to_string())
}

/// Spawn the control endpoint. Failures are logged and never abort startup:
/// the endpoint only powers the optional external MCP integration.
pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let config = load_control_config(&app).unwrap_or_default();
        {
            let state = app.state::<ControlServerState>();
            state.enabled.store(config.enabled, Ordering::Release);
            *state.permissions.write().await = config.permissions;
        }
        if let Err(error) = run(app).await {
            eprintln!(
                "[dbscout] 本地控制端点启动失败(外部 MCP 集成本次不可用,其余功能不受影响): {error}"
            );
        }
    });
}

async fn run(app: AppHandle) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|error| format!("绑定回环端口失败: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("读取监听地址失败: {error}"))?
        .port();
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let endpoint = EndpointInfo {
        port,
        token: token.clone(),
        pid: std::process::id(),
        version: app.package_info().version.to_string(),
        protocol_version: CONTROL_PROTOCOL_VERSION,
    };
    *app.state::<ControlServerState>().endpoint.write().await = Some(endpoint);
    write_discovery_file(&app, port, &token)?;

    let http_app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = start_http_mcp(&http_app).await {
            http_app.state::<ControlServerState>().http_status.write().await.error = error;
        }
    });

    loop {
        let (stream, _) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                eprintln!("[dbscout] 控制端点 accept 失败: {error}");
                continue;
            }
        };
        let app = app.clone();
        let token = token.clone();
        tauri::async_runtime::spawn(async move {
            handle_connection(app, stream, token).await;
        });
    }
}

fn write_discovery_file(app: &AppHandle, port: u16, token: &str) -> Result<(), String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("无法获取应用数据目录: {error}"))?;
    std::fs::create_dir_all(&dir).map_err(|error| format!("创建应用数据目录失败: {error}"))?;
    let payload = discovery_payload(
        port,
        token,
        std::process::id(),
        &app.package_info().version.to_string(),
    );
    let body = serde_json::to_string_pretty(&payload)
        .map_err(|error| format!("序列化控制端点信息失败: {error}"))?;
    let path = dir.join(DISCOVERY_FILE_NAME);
    let temp = dir.join(format!("{DISCOVERY_FILE_NAME}.tmp"));
    write_private_file(&temp, body.as_bytes())?;
    if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|error| format!("替换控制端点发现文件失败: {error}"))?;
    }
    std::fs::rename(&temp, &path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        format!("写入控制端点发现文件失败: {error}")
    })
}

fn app_data_file(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join(name))
        .map_err(|error| format!("无法获取应用数据目录: {error}"))
}

fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|error| format!("创建本地控制文件失败: {error}"))?;
        std::io::Write::write_all(&mut file, bytes)
            .map_err(|error| format!("写入本地控制文件失败: {error}"))?;
        return Ok(());
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes).map_err(|error| format!("写入本地控制文件失败: {error}"))
    }
}

/// Persisted `control-config.json`: the master switch plus the permission
/// groups. Missing keys fall back to the defaults (enabled + every group on),
/// so files written by older versions load unchanged.
#[derive(Debug, Clone, Copy)]
struct ControlConfig {
    enabled: bool,
    permissions: McpPermissions,
}

impl Default for ControlConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            permissions: McpPermissions::default(),
        }
    }
}

fn parse_control_config(body: &str) -> Result<ControlConfig, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|error| format!("解析外部 MCP 配置失败: {error}"))?;
    let enabled = value.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let permissions = value
        .get("permissions")
        .cloned()
        .map(serde_json::from_value::<McpPermissions>)
        .transpose()
        .map_err(|error| format!("解析外部 MCP 权限配置失败: {error}"))?
        .unwrap_or_default();
    Ok(ControlConfig {
        enabled,
        permissions,
    })
}

fn load_control_config(app: &AppHandle) -> Result<ControlConfig, String> {
    let path = app_data_file(app, CONFIG_FILE_NAME)?;
    if !path.exists() {
        return Ok(ControlConfig::default());
    }
    let body =
        std::fs::read_to_string(path).map_err(|error| format!("读取外部 MCP 配置失败: {error}"))?;
    parse_control_config(&body)
}

fn save_control_config(
    app: &AppHandle,
    enabled: bool,
    permissions: McpPermissions,
) -> Result<(), String> {
    let path = app_data_file(app, CONFIG_FILE_NAME)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建外部 MCP 配置目录失败: {error}"))?;
    }
    write_private_file(
        &path,
        serde_json::json!({ "enabled": enabled, "permissions": permissions })
            .to_string()
            .as_bytes(),
    )
}

pub fn cleanup_discovery_file(app: &AppHandle) {
    if let Ok(path) = app_data_file(app, DISCOVERY_FILE_NAME) {
        let _ = std::fs::remove_file(path);
    }
}

async fn handle_connection(app: AppHandle, stream: tokio::net::TcpStream, token: String) {
    let (read_half, mut write_half) = stream.into_split();
    let mut lines = BufReader::new(read_half).lines();

    // The first line must be a valid hello carrying the launch token;
    // anything else drops the connection without a response body.
    let authenticated = match timeout(HELLO_TIMEOUT, lines.next_line()).await {
        Ok(Ok(Some(line))) => matches!(
            parse_control_request(&line),
            Ok(ControlRequest::Hello { token: presented }) if presented == token
        ),
        _ => false,
    };
    if !authenticated {
        let _ = write_half
            .write_all(b"{\"ok\":false,\"error\":\"unauthorized\"}\n")
            .await;
        return;
    }
    let hello = serde_json::json!({
        "ok": true,
        "app": "blackcat",
        "version": app.package_info().version.to_string(),
        "protocolVersion": CONTROL_PROTOCOL_VERSION,
        "enabled": app.state::<ControlServerState>().enabled.load(Ordering::Acquire),
        "permissions": *app.state::<ControlServerState>().permissions.read().await,
        "capabilities": ["get_connections", "table_query", "write_check", "write_undo", "table_transfer"],
    });
    if write_line(&mut write_half, &hello).await.is_err() {
        return;
    }

    app.state::<ControlServerState>()
        .active_clients
        .fetch_add(1, Ordering::AcqRel);
    let handler_app = app.clone();
    control_lanes::serve(
        lines,
        write_half,
        |line| parse_control_request(line).map_err(|error| response_err("", &error)),
        lane_of,
        move |request| {
            let app = handler_app.clone();
            async move {
                // Grid work shares these database connections; keep some free for it.
                let _slot = match lane_of(&request) {
                    Lane::Read => AI_READS.acquire().await.ok(),
                    _ => None,
                };
                dispatch(&app, request).await
            }
        },
    )
    .await;
    app.state::<ControlServerState>()
        .active_clients
        .fetch_sub(1, Ordering::AcqRel);
}

async fn dispatch(app: &AppHandle, request: ControlRequest) -> Value {
    if !app
        .state::<ControlServerState>()
        .enabled
        .load(Ordering::Acquire)
    {
        return response_err(
            request_id(&request),
            "黑猫 MCP 已关闭，请在黑猫左侧「黑猫 MCP」中开启",
        );
    }
    if let Some(permission) = required_permission(&request) {
        let granted =
            permission.granted(&app.state::<ControlServerState>().permissions.read().await.clone());
        if !granted {
            return response_err(
                request_id(&request),
                &format!(
                    "黑猫 MCP 未开启「{}」权限，请在黑猫左侧「黑猫 MCP」中开启后重试",
                    permission.label()
                ),
            );
        }
    }
    if let ControlRequest::DbTool { id, func, .. } = &request {
        if !is_allowed_db_tool(func) {
            return response_err(id, &format!("拒绝执行:{func} 不在工具白名单内"));
        }
    }
    if request_needs_frontend_ready(&request) {
        if let Err(error) = wait_for_frontend_ready(app).await {
            return response_err(request_id(&request), &error);
        }
    }
    let request_timeout = read_request_timeout(&request);
    let _activity_guard = activity_kind(&request).map(|kind| ActivityGuard::start(app, kind));
    match request {
        // A repeated hello after authentication is harmless; acknowledge it.
        ControlRequest::Hello { .. } => serde_json::json!({ "ok": true }),
        ControlRequest::DbTool { id, func, args } => {
            let outcome = match request_timeout {
                Some(limit) => match timeout(limit, run_db_tool(app, &func, args)).await {
                    Ok(result) => result,
                    Err(_) => Err(format!(
                        "读取操作超时（超过 {} 秒），已停止：{func}",
                        limit.as_secs()
                    )),
                },
                None => run_db_tool(app, &func, args).await,
            };
            match outcome {
                Ok(data) => response_ok(&id, data),
                Err(error) => response_err(&id, &error),
            }
        }
        ControlRequest::UiAction { id, action, args } => {
            match run_ui_action(app, &action, args).await {
                Ok(data) => response_ok(&id, data),
                Err(error) => response_err(&id, &error),
            }
        }
        ControlRequest::GetContext { id } => match current_context(app).await {
            Ok(data) => response_ok(&id, data),
            Err(error) => response_err(&id, &error),
        },
        ControlRequest::GetConnections { id } => {
            let state = app.state::<AppState>();
            let runtime = state.runtime.lock().await;
            let mut connections: Vec<_> = runtime.connections.values().collect();
            connections.sort_by(|a, b| a.id.cmp(&b.id));
            response_ok(&id, Value::Array(connections.into_iter().map(connection_summary).collect()))
        }
        ControlRequest::ExportTable { id, args } => {
            let outcome = match request_timeout {
                Some(limit) => match timeout(limit, export_table_xlsx(app, args)).await {
                    Ok(result) => result,
                    Err(_) => Err(format!(
                        "导出操作超时（超过 {} 秒），已停止",
                        limit.as_secs()
                    )),
                },
                None => export_table_xlsx(app, args).await,
            };
            match outcome {
                Ok(data) => response_ok(&id, data),
                Err(error) => response_err(&id, &error),
            }
        }
        ControlRequest::ImportTable { id, args } => match import_table_xlsx(app, args).await {
            Ok(data) => response_ok(&id, data),
            Err(error) => response_err(&id, &error),
        },
        ControlRequest::TableTransfer { id, action, args } => {
            let state = app.state::<AppState>();
            let outcome = match action.as_str() {
                "list" => match request_timeout {
                    Some(limit) => match timeout(
                        limit,
                        crate::table_transfer::list_for_mcp(app, &state.table_transfer),
                    )
                    .await
                    {
                        Ok(result) => result,
                        Err(_) => Err(format!(
                            "读取转表模板超时（超过 {} 秒），已停止",
                            limit.as_secs()
                        )),
                    },
                    None => crate::table_transfer::list_for_mcp(app, &state.table_transfer).await,
                },
                "run" => crate::table_transfer::run_for_mcp(app, &state.table_transfer, args).await,
                other => Err(format!("不支持的转表动作：{other}")),
            };
            match outcome {
                Ok(data) => response_ok(&id, data),
                Err(error) => response_err(&id, &error),
            }
        }
    }
}

async fn selected_runtime_context(app: &AppHandle) -> (String, String) {
    let state = app.state::<AppState>();
    let rt = state.runtime.lock().await;
    (
        rt.selected_connection_id.clone(),
        rt.selected_database.clone(),
    )
}

async fn run_db_tool(app: &AppHandle, func: &str, args: Value) -> Result<Value, String> {
    if crate::config_relations::assistant::allowed(func) {
        return crate::config_relations::assistant::run(app, func, args).await;
    }
    if crate::control_table_tools::READ_TOOLS.contains(&func)
        || crate::control_table_tools::WRITE_TOOLS.contains(&func)
    {
        crate::control_table_tools::validate_request(func, &args)?;
        // These need the bridge's connection pools; the others reuse desktop commands.
        if !matches!(
            func,
            "run_write_query" | "preview_write_query" | "list_ai_writes" | "undo_ai_write"
        ) {
            return crate::control_table_tools::run(app, func, args).await;
        }
    }
    let (selected_connection_id, selected_database) = selected_runtime_context(app).await;
    let connection_id = {
        let explicit = arg_str(&args, &["connectionId", "connection_id"]);
        if explicit.is_empty() {
            selected_connection_id
        } else {
            explicit
        }
    };
    let database = {
        let explicit = arg_str(&args, &["database"]);
        if explicit.is_empty() {
            selected_database
        } else {
            explicit
        }
    };
    let context = AgentContext {
        connection_id: Some(connection_id),
        database: Some(database),
        ..Default::default()
    };
    let state = app.state::<AppState>();
    crate::agent::db_bridge::handle_db_request(state, app.clone(), &context, func, args).await
}

pub async fn relation_permission(app: &AppHandle, permission: &str) -> bool {
    let state = app.state::<ControlServerState>();
    if !state.enabled.load(Ordering::Acquire) { return false; }
    let permissions = state.permissions.read().await;
    match permission {
        "project" => permissions.read_project,
        "scan" => permissions.scan_relations,
        "rules" => permissions.edit_relations,
        _ => false,
    }
}

async fn run_ui_action(app: &AppHandle, action: &str, args: Value) -> Result<Value, String> {
    let (selected_connection_id, selected_database) = selected_runtime_context(app).await;
    if action == "reveal_window" {
        window_reveal::reveal_main_window_passive(app);
        return Ok(serde_json::json!({ "action": action, "status": "done" }));
    }
    let payload =
        build_ui_action_payload(action, &args, &selected_connection_id, &selected_database)?;
    let request_id = payload
        .get("requestId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // Surface the window first so the user sees the tab open. refresh_table is
    // never gated (writes keep the visible table consistent through it), but
    // with navigation off it must not pull the window forward either — this
    // also covers the internal refresh triggered by import_table_xlsx.
    let permissions = *app.state::<ControlServerState>().permissions.read().await;
    if action != "get_view_state" && (action != "refresh_table" || permissions.navigate) {
        window_reveal::reveal_main_window_passive(app);
    }
    let (sender, receiver) = oneshot::channel();
    let control = app.state::<ControlServerState>();
    control
        .pending_ui_actions
        .lock()
        .await
        .insert(request_id.clone(), sender);

    if control.ui_ready.load(Ordering::Acquire) {
        if let Err(error) = app.emit(CONTROL_WORKBENCH_ACTION_EVENT, payload.clone()) {
            control.pending_ui_actions.lock().await.remove(&request_id);
            return Err(format!("发送界面动作事件失败: {error}"));
        }
    } else {
        control.queued_ui_actions.lock().await.push(payload);
    }

    match timeout(UI_ACTION_TIMEOUT, receiver).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("界面动作结果通道已关闭".to_string()),
        Err(_) => {
            control.pending_ui_actions.lock().await.remove(&request_id);
            control.queued_ui_actions.lock().await.retain(|queued| {
                queued.get("requestId").and_then(Value::as_str) != Some(request_id.as_str())
            });
            Err(format!("界面动作超时: {action}"))
        }
    }
}

/// Explicit allowlist: never serialize connection URLs or credentials.
fn connection_summary(connection: &RuntimeConnection) -> Value {
    serde_json::json!({
        "id": connection.id,
        "label": connection.label,
        "kind": connection.kind,
        "host": connection.host,
        "port": connection.port,
    })
}

async fn current_context(app: &AppHandle) -> Result<Value, String> {
    let state = app.state::<AppState>();
    let rt = state.runtime.lock().await;
    let connection = rt.connections.get(&rt.selected_connection_id);
    let mut context = serde_json::json!({
        "connectionId": rt.selected_connection_id,
        "connectionLabel": connection.map(|item| item.label.clone()).unwrap_or_default(),
        "databaseKind": connection
            .map(|item| serde_json::to_value(item.kind).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "database": rt.selected_database,
        "tableCount": rt.schema.len(),
    });
    drop(rt);
    let view = run_ui_action(app, "get_view_state", serde_json::json!({})).await?;
    if let Some(target) = context.as_object_mut() {
        if let Some(ui) = app
            .state::<ControlServerState>()
            .ui_context
            .read()
            .await
            .as_object()
        {
            for (key, value) in ui {
                if !value.is_null() && value.as_str().map(str::is_empty) != Some(true) {
                    target.insert(key.clone(), value.clone());
                }
            }
        }
        target.insert(
            "appVersion".to_string(),
            Value::String(app.package_info().version.to_string()),
        );
        target.insert("uiActions".to_string(), serde_json::json!(UI_ACTIONS));
        if let Some(snapshot) = view.get("context").and_then(Value::as_object) {
            target.extend(snapshot.clone());
        }
        target.insert(
            "externalMcpEnabled".to_string(),
            Value::Bool(
                app.state::<ControlServerState>()
                    .enabled
                    .load(Ordering::Acquire),
            ),
        );
        target.insert(
            "externalMcpPermissions".to_string(),
            serde_json::to_value(
                *app.state::<ControlServerState>()
                    .permissions
                    .read()
                    .await,
            )
            .unwrap_or_default(),
        );
    }
    Ok(context)
}

fn page_request(page: u32) -> crate::types::TablePageRequest {
    crate::types::TablePageRequest {
        page: Some(page),
        page_size: Some(10_000),
        offset: None,
        include_total: Some(false),
        filter: None,
        sort: None,
    }
}

fn append_xlsx_rows(
    target: &mut Vec<crate::table_xlsx::XlsxRow>,
    page: &crate::types::TableSessionPage,
    columns: &[String],
) {
    for (index, row) in page.rows.iter().enumerate() {
        let nulls = page.null_cells.get(index);
        target.push(
            columns
                .iter()
                .map(|column| {
                    let is_null = nulls
                        .map(|names| names.iter().any(|name| name == column))
                        .unwrap_or(false);
                    (
                        column.clone(),
                        if is_null {
                            None
                        } else {
                            row.get(column).cloned()
                        },
                    )
                })
                .collect(),
        );
    }
}

async fn read_table_for_xlsx(
    app: &AppHandle,
    connection_id: String,
    database: String,
    table_name: String,
) -> Result<(Vec<String>, Vec<crate::table_xlsx::XlsxRow>), String> {
    let first = crate::commands::open_table_session(
        Some(connection_id),
        Some(database),
        table_name,
        Some(page_request(1)),
        crate::perf::PerfContext::default(),
        app.state::<AppState>(),
    )
    .await?
    .into_inner();
    let session_id = first.session_id.clone();
    let columns = first
        .columns
        .iter()
        .map(|column| column.column_name.clone())
        .collect::<Vec<_>>();
    let mut rows = Vec::new();
    append_xlsx_rows(&mut rows, &first, &columns);
    let mut page = first.page;
    let mut has_more = first.has_more;
    let result = async {
        while has_more {
            page += 1;
            let next = crate::commands::fetch_table_page(
                session_id.clone(),
                Some(page_request(page)),
                None,
                crate::perf::PerfContext::default(),
                app.state::<AppState>(),
            )
            .await?
            .into_inner();
            if next.rows.is_empty() {
                break;
            }
            has_more = next.has_more;
            append_xlsx_rows(&mut rows, &next, &columns);
        }
        Ok::<_, String>((columns, rows))
    }
    .await;
    let _ = crate::commands::close_table_session(session_id, app.state::<AppState>()).await;
    result
}

async fn export_table_xlsx(app: &AppHandle, args: Value) -> Result<Value, String> {
    let (selected_connection_id, selected_database) = selected_runtime_context(app).await;
    let connection_id = {
        let explicit = arg_str(&args, &["connectionId", "connection_id"]);
        if explicit.is_empty() {
            selected_connection_id
        } else {
            explicit
        }
    };
    let database = {
        let explicit = arg_str(&args, &["database"]);
        if explicit.is_empty() {
            selected_database
        } else {
            explicit
        }
    };
    let table_name = arg_str(&args, &["table", "tableName"]);
    if connection_id.is_empty() || database.is_empty() || table_name.is_empty() {
        return Err("导出需要有效的 connectionId、database 和 table".to_string());
    }
    let (columns, rows) =
        read_table_for_xlsx(app, connection_id, database.clone(), table_name.clone()).await?;
    let row_count = rows.len();
    let column_count = columns.len();
    let path = crate::table_xlsx::write_agent_export_async(
        database.clone(),
        table_name.clone(),
        columns,
        rows,
    )
    .await?;
    Ok(serde_json::json!({
        "filePath": path,
        "database": database,
        "tableName": table_name,
        "rowCount": row_count,
        "columnCount": column_count,
    }))
}

async fn import_table_xlsx(app: &AppHandle, args: Value) -> Result<Value, String> {
    if args.get("confirmReplace").and_then(Value::as_bool) != Some(true) {
        return Err("导入是整表覆盖操作，必须显式传入 confirmReplace=true".to_string());
    }
    let rows_value = args
        .get("rows")
        .cloned()
        .ok_or_else(|| "导入数据缺少 rows".to_string())?;
    let rows = serde_json::from_value::<Vec<HashMap<String, String>>>(rows_value)
        .map_err(|error| format!("导入 rows 格式无效: {error}"))?;
    if rows.len() > MAX_IMPORT_ROWS {
        return Err(format!(
            "外部 MCP 单次最多导入 {MAX_IMPORT_ROWS} 行，请拆分文件或使用黑猫批量导入"
        ));
    }
    let mapped_columns = args
        .get("mappedColumns")
        .or_else(|| args.get("mapped_columns"))
        .cloned()
        .map(serde_json::from_value::<Vec<String>>)
        .transpose()
        .map_err(|error| format!("mappedColumns 格式无效: {error}"))?
        .unwrap_or_default();

    let (selected_connection_id, selected_database) = selected_runtime_context(app).await;
    let connection_id = {
        let explicit = arg_str(&args, &["connectionId", "connection_id"]);
        if explicit.is_empty() {
            selected_connection_id
        } else {
            explicit
        }
    };
    let database = {
        let explicit = arg_str(&args, &["database"]);
        if explicit.is_empty() {
            selected_database
        } else {
            explicit
        }
    };
    let table_name = arg_str(&args, &["table", "tableName"]);
    if connection_id.is_empty() || database.is_empty() || table_name.is_empty() {
        return Err("导入需要有效的 connectionId、database 和 table".to_string());
    }

    let opened = crate::commands::open_table_session(
        Some(connection_id.clone()),
        Some(database.clone()),
        table_name.clone(),
        Some(page_request(1)),
        crate::perf::PerfContext::default(),
        app.state::<AppState>(),
    )
    .await?
    .into_inner();
    let session_id = opened.session_id.clone();
    let import_result = crate::commands::replace_table_rows(
        crate::types::ReplaceTableRowsRequest {
            session_id: session_id.clone(),
            rows,
            mapped_columns,
            require_xlsx_backup: true,
            preview_only: false,
        },
        crate::perf::PerfContext::default(),
        app.clone(),
        app.state::<AppState>(),
    )
    .await;
    let _ = crate::commands::close_table_session(session_id, app.state::<AppState>()).await;
    let result = import_result?;
    let mut value =
        serde_json::to_value(&result).map_err(|error| format!("序列化导入结果失败: {error}"))?;
    if let Some(object) = value.as_object_mut() {
        object.insert("database".to_string(), Value::String(database.clone()));
        object.insert("tableName".to_string(), Value::String(table_name.clone()));
        object.insert(
            "sourcePath".to_string(),
            Value::String(arg_str(&args, &["sourcePath", "source_path"])),
        );
    }

    if app
        .state::<ControlServerState>()
        .ui_ready
        .load(Ordering::Acquire)
    {
        let refresh = run_ui_action(
            app,
            "refresh_table",
            serde_json::json!({
                "connectionId": connection_id,
                "database": database,
                "tableName": table_name,
            }),
        )
        .await;
        if let Some(object) = value.as_object_mut() {
            object.insert("uiRefresh".to_string(), Value::Bool(refresh.is_ok()));
        }
    }
    Ok(value)
}

fn quote_cli_arg(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\\\""))
}

async fn start_http_mcp(app: &AppHandle) -> Result<(), String> {
    let config_path = app_data_file(app, "mcp-http.json")?;
    let config = if config_path.exists() {
        serde_json::from_slice::<Value>(&std::fs::read(&config_path).map_err(|error| error.to_string())?)
            .map_err(|error| format!("HTTP MCP 配置损坏: {error}"))?
    } else {
        let config = serde_json::json!({
            "port": 17839,
            "token": format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
        });
        write_private_file(&config_path, &serde_json::to_vec(&config).map_err(|error| error.to_string())?)?;
        config
    };
    let port = config.get("port").and_then(Value::as_u64).filter(|port| *port > 0 && *port <= 65535)
        .ok_or("HTTP MCP 端口无效")?;
    let token = config.get("token").and_then(Value::as_str)
        .filter(|token| token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("HTTP MCP 令牌无效")?;
    let (mut node, server) = resolve_mcp_paths(app);
    if node == "node" {
        if let Some(home) = std::env::var_os("HOME") {
            let candidate = PathBuf::from(home).join(".local/bin/node");
            if candidate.exists() {
                node = candidate.to_string_lossy().to_string();
            }
        }
    }
    if node == "node" {
        for candidate in ["/opt/homebrew/bin/node", "/usr/local/bin/node", "/usr/bin/node"] {
            if std::path::Path::new(candidate).exists() {
                node = candidate.to_string();
                break;
            }
        }
    }
    let mut command = tokio::process::Command::new(node);
    command.args([server.as_str(), "--http-config", &config_path.to_string_lossy()])
        .env("DBSCOUT_CONTROL_ENDPOINT", app_data_file(app, DISCOVERY_FILE_NAME)?)
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command.spawn().map_err(|error| format!("HTTP MCP 启动失败，请安装 Node.js 20 或更高版本: {error}"))?;
    let stdout = child.stdout.take().ok_or("HTTP MCP 无法读取启动状态")?;
    let mut lines = BufReader::new(stdout).lines();
    let ready = timeout(Duration::from_secs(15), lines.next_line()).await
        .map_err(|_| "HTTP MCP 启动超时")?.map_err(|error| error.to_string())?;
    if ready.as_deref() != Some("ready") {
        return Err("HTTP MCP 启动失败，请检查 Node.js 版本和端口 17839 是否被占用".to_string());
    }
    let state = app.state::<ControlServerState>();
    *state.http_child.lock().await = Some(child);
    *state.http_status.write().await = HttpMcpStatus {
        url: format!("http://127.0.0.1:{port}/mcp"), token: token.to_string(), error: String::new(),
    };
    Ok(())
}

fn resolve_mcp_paths(app: &AppHandle) -> (String, String) {
    if let Ok(resource_dir) = app.path().resource_dir() {
        let node_names: &[&str] = if cfg!(target_os = "windows") {
            &["node.exe", "node"]
        } else {
            &["node", "node.exe"]
        };
        let node = node_names
            .iter()
            .map(|name| resource_dir.join("node").join(name))
            .find(|path| path.exists())
            .unwrap_or_else(|| PathBuf::from("node"));
        let server = resource_dir.join("mcp-server.mjs");
        if server.exists() {
            return (
                node.to_string_lossy().to_string(),
                server.to_string_lossy().to_string(),
            );
        }
    }
    (
        "node".to_string(),
        std::env::current_dir()
            .unwrap_or_default()
            .join("sidecar")
            .join("mcp-server.mjs")
            .to_string_lossy()
            .to_string(),
    )
}

async fn external_mcp_status(
    app: &AppHandle,
    state: &ControlServerState,
) -> Result<ExternalMcpStatus, String> {
    if let Some(child) = state.http_child.lock().await.as_mut() {
        if child.try_wait().map_err(|error| error.to_string())?.is_some() {
            let mut http = state.http_status.write().await;
            http.url.clear();
            http.token.clear();
            http.error = "HTTP MCP 已退出，请重启黑猫恢复连接".to_string();
        }
    }
    let (node_path, server_path) = resolve_mcp_paths(app);
    let app_path = std::env::current_exe()
        .map_err(|error| format!("无法获取黑猫程序路径: {error}"))?
        .to_string_lossy()
        .to_string();
    let install_command = format!(
        "claude mcp add --transport stdio --scope user blackcat -- {} {} --app-executable {}",
        quote_cli_arg(&node_path),
        quote_cli_arg(&server_path),
        quote_cli_arg(&app_path),
    );
    let codex_install_command = format!(
        "codex mcp add blackcat -- {} {} --app-executable {}",
        quote_cli_arg(&node_path),
        quote_cli_arg(&server_path),
        quote_cli_arg(&app_path),
    );
    Ok(ExternalMcpStatus {
        http: state.http_status.read().await.clone(),
        enabled: state.enabled.load(Ordering::Acquire),
        running: state.endpoint.read().await.is_some(),
        connected_clients: state.active_clients.load(Ordering::Acquire),
        protocol_version: CONTROL_PROTOCOL_VERSION,
        endpoint_file: app_data_file(app, DISCOVERY_FILE_NAME)?
            .to_string_lossy()
            .to_string(),
        node_path,
        server_path,
        app_path,
        install_command,
        codex_install_command,
        permissions: *state.permissions.read().await,
    })
}

#[tauri::command]
pub fn get_control_activity(
    state: State<'_, ControlServerState>,
) -> ControlActivitySnapshot {
    state.activity.snapshot()
}

#[tauri::command]
pub async fn get_external_mcp_status(
    app: AppHandle,
    state: State<'_, ControlServerState>,
) -> Result<ExternalMcpStatus, String> {
    external_mcp_status(&app, &state).await
}

#[tauri::command]
pub async fn set_external_mcp_enabled(
    enabled: bool,
    app: AppHandle,
    state: State<'_, ControlServerState>,
) -> Result<ExternalMcpStatus, String> {
    let permissions = *state.permissions.read().await;
    save_control_config(&app, enabled, permissions)?;
    state.enabled.store(enabled, Ordering::Release);
    if !enabled {
        state.queued_ui_actions.lock().await.clear();
        let pending = std::mem::take(&mut *state.pending_ui_actions.lock().await);
        for (_, sender) in pending {
            let _ = sender.send(Err("外部 MCP 已关闭".to_string()));
        }
    }
    external_mcp_status(&app, &state).await
}

#[tauri::command]
pub async fn set_external_mcp_permissions(
    permissions: McpPermissions,
    app: AppHandle,
    state: State<'_, ControlServerState>,
) -> Result<ExternalMcpStatus, String> {
    save_control_config(&app, state.enabled.load(Ordering::Acquire), permissions)?;
    *state.permissions.write().await = permissions;
    external_mcp_status(&app, &state).await
}

#[tauri::command]
pub async fn control_frontend_ready(
    state: State<'_, ControlServerState>,
) -> Result<Vec<Value>, String> {
    state.ui_ready.store(true, Ordering::Release);
    Ok(std::mem::take(&mut *state.queued_ui_actions.lock().await))
}

#[tauri::command]
pub async fn control_frontend_unready(state: State<'_, ControlServerState>) -> Result<(), String> {
    state.ui_ready.store(false, Ordering::Release);
    Ok(())
}

#[tauri::command]
pub async fn control_update_context(
    context: Value,
    state: State<'_, ControlServerState>,
) -> Result<(), String> {
    if !context.is_object() {
        return Err("界面上下文必须是对象".to_string());
    }
    *state.ui_context.write().await = context;
    Ok(())
}

#[tauri::command]
pub async fn control_complete_ui_action(
    request_id: String,
    ok: bool,
    message: Option<String>,
    context: Option<Value>,
    state: State<'_, ControlServerState>,
) -> Result<(), String> {
    if let Some(context) = context.clone().filter(|value| value.is_object()) {
        *state.ui_context.write().await = context;
    }
    let sender = state
        .pending_ui_actions
        .lock()
        .await
        .remove(&request_id)
        .ok_or_else(|| "界面动作已经超时或不存在".to_string())?;
    let result = if ok {
        Ok(serde_json::json!({
            "requestId": request_id,
            "status": "completed",
            "message": message.unwrap_or_default(),
            "context": context,
        }))
    } else {
        Err(message.unwrap_or_else(|| "界面动作执行失败".to_string()))
    };
    sender
        .send(result)
        .map_err(|_| "界面动作调用方已经离开".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_extensions_validate_and_require_navigation_permission() {
        for action in ["scroll_table", "select_range", "select_database", "open_sql"] {
            let request = ControlRequest::UiAction { id: "test".into(), action: action.into(), args: serde_json::json!({}) };
            assert_eq!(required_permission(&request), Some(McpPermission::Navigate));
        }
        let args = serde_json::json!({"table":"items", "direction":"down", "screens":2, "demoStep":"1/2"});
        let payload = build_ui_action_payload("scroll_table", &args, "server", "db").unwrap();
        assert_eq!(payload["direction"], "down");
        assert_eq!(payload["screens"], 2);
        assert_eq!(payload["demoStep"], "1/2");
        for args in [serde_json::json!({"table":"items", "direction":"bad"}), serde_json::json!({"table":"items", "direction":"down", "screens":0})] {
            assert!(build_ui_action_payload("scroll_table", &args, "", "").is_err());
        }
        assert!(build_ui_action_payload("get_view_state", &serde_json::json!({}), "", "").is_ok());
        let request = ControlRequest::UiAction { id: "test".into(), action: "get_view_state".into(), args: serde_json::json!({}) };
        assert_eq!(required_permission(&request), None);
    }

    #[test]
    fn external_mcp_is_enabled_by_default() {
        assert!(ControlServerState::default()
            .enabled
            .load(Ordering::Acquire));
    }

    #[test]
    fn relation_permissions_are_opt_in_and_enforced_at_endpoint() {
        let defaults = McpPermissions::default();
        assert!(!defaults.read_project && !defaults.scan_relations && !defaults.edit_relations);
        for name in crate::config_relations::assistant::READ_TOOLS { assert!(is_allowed_db_tool(name)); assert_eq!(required_permission(&db_tool(name)),None); }
        for name in crate::config_relations::assistant::PROJECT_TOOLS { assert_eq!(required_permission(&db_tool(name)),Some(McpPermission::ReadProject)); }
        assert_eq!(required_permission(&db_tool("apply_relation_rule")),Some(McpPermission::EditRelations));
        assert_eq!(required_permission(&db_tool("start_reference_scan")),Some(McpPermission::ScanRelations));
        assert_eq!(required_permission(&db_tool("test_relation_rule_page")),Some(McpPermission::ScanRelations));
        let request = |action| ControlRequest::DbTool { id:"test".into(),func:"control_reference_scan".into(),args:serde_json::json!({"action":action}) };
        assert_eq!(required_permission(&request("resume")),Some(McpPermission::ScanRelations));
        assert_eq!(required_permission(&request("cancel")),None);
        assert_eq!(required_permission(&request("pause")),None);
    }

    #[test]
    fn allows_table_tools_and_rejects_unknown_db_tools() {
        assert!(is_allowed_db_tool("run_read_query"));
        assert!(is_allowed_db_tool("list_tables"));
        assert!(is_allowed_db_tool("read_table_page"));
        for func in crate::control_table_tools::READ_TOOLS.iter()
            .chain(crate::control_table_tools::WRITE_TOOLS)
        {
            assert!(is_allowed_db_tool(func));
        }
        assert!(!is_allowed_db_tool("restore_snapshot"));
        assert!(!is_allowed_db_tool(""));
    }

    #[test]
    fn parses_db_tool_requests_from_json_lines() {
        let request =
            parse_control_request(r#"{"op":"db_tool","id":"1","func":"list_tables","args":{}}"#)
                .unwrap();
        match request {
            ControlRequest::DbTool { id, func, .. } => {
                assert_eq!(id, "1");
                assert_eq!(func, "list_tables");
            }
            other => panic!("unexpected request: {other:?}"),
        }
    }

    #[test]
    fn parses_connection_discovery_and_waits_for_restored_connections() {
        let request = parse_control_request(r#"{"op":"get_connections","id":"connections-1"}"#).unwrap();
        assert_eq!(request_id(&request), "connections-1");
        assert!(request_needs_frontend_ready(&request));
    }

    #[test]
    fn connection_discovery_never_exposes_credentials_or_urls() {
        let connection = RuntimeConnection {
            id: "mysql-7".into(),
            kind: crate::types::DatabaseKind::MySql,
            label: "测试连接".into(),
            host: "db.example".into(),
            port: 3307,
            username: "private-user".into(),
            mysql_url: Some("mysql://private-user:private-password@db.example:3307/test".into()),
            clickhouse_url: None,
            mongodb_url: None,
            redis_url: None,
            ssh_url: None,
            ops_options: None,
            database: Some("test".into()),
        };
        assert_eq!(connection_summary(&connection), serde_json::json!({
            "id":"mysql-7", "label":"测试连接", "kind":"mysql", "host":"db.example", "port":3307
        }));
    }

    #[test]
    fn only_reveal_window_and_table_transfer_bypass_frontend_connection_readiness() {
        let reveal = parse_control_request(
            r#"{"op":"ui_action","id":"1","action":"reveal_window","args":{}}"#,
        )
        .unwrap();
        let transfer = parse_control_request(
            r#"{"op":"table_transfer","id":"4","action":"list","args":{}}"#,
        )
        .unwrap();
        let open = parse_control_request(
            r#"{"op":"ui_action","id":"2","action":"open_table","args":{"table":"hero"}}"#,
        )
        .unwrap();
        let read =
            parse_control_request(r#"{"op":"db_tool","id":"3","func":"list_tables","args":{}}"#)
                .unwrap();

        assert!(!request_needs_frontend_ready(&reveal));
        assert!(!request_needs_frontend_ready(&transfer));
        assert!(request_needs_frontend_ready(&open));
        assert!(request_needs_frontend_ready(&read));
    }

    #[test]
    fn rejects_malformed_and_unknown_ops() {
        assert!(parse_control_request("not json").is_err());
        assert!(parse_control_request(r#"{"op":"drop_everything","id":"1"}"#).is_err());
    }

    #[test]
    fn hello_must_match_the_launch_token() {
        let ok = parse_control_request(r#"{"op":"hello","token":"secret"}"#).unwrap();
        assert!(matches!(
            ok,
            ControlRequest::Hello { token } if token == "secret"
        ));
    }

    #[test]
    fn open_table_payload_fills_selected_context_and_request_id() {
        let args = serde_json::json!({ "table": "player" });
        let payload = build_ui_action_payload("open_table", &args, "demo", "game_db").unwrap();
        assert_eq!(payload["action"], "open_table");
        assert_eq!(payload["tableName"], "player");
        assert_eq!(payload["connectionId"], "demo");
        assert_eq!(payload["database"], "game_db");
        assert!(payload["requestId"]
            .as_str()
            .unwrap()
            .starts_with("control-"));
    }

    #[test]
    fn explicit_database_wins_over_the_selected_fallback() {
        let args = serde_json::json!({ "tableName": "hero", "database": "other_db" });
        let payload = build_ui_action_payload("open_table", &args, "demo", "game_db").unwrap();
        assert_eq!(payload["database"], "other_db");
    }

    #[test]
    fn focus_actions_require_their_target_arguments() {
        let missing_column = serde_json::json!({ "table": "player" });
        assert!(build_ui_action_payload("focus_column", &missing_column, "", "").is_err());

        let with_column = serde_json::json!({ "table": "player", "column": "level" });
        let payload = build_ui_action_payload("focus_column", &with_column, "", "").unwrap();
        assert_eq!(payload["columnName"], "level");

        let missing_row = serde_json::json!({ "table": "player" });
        assert!(build_ui_action_payload("focus_row", &missing_row, "", "").is_err());

        let with_identity = serde_json::json!({ "table": "player", "rowIdentity": { "id": "1" } });
        let payload = build_ui_action_payload("focus_row", &with_identity, "", "").unwrap();
        assert_eq!(payload["rowIdentity"]["id"], "1");
    }

    #[test]
    fn ui_action_whitelist_rejects_arbitrary_actions() {
        let args = serde_json::json!({ "table": "player" });
        assert!(build_ui_action_payload("drop_table", &args, "", "").is_err());
        assert!(is_allowed_ui_action("reveal_window"));
    }

    #[test]
    fn discovery_payload_contains_all_fields_the_mcp_client_needs() {
        let payload = discovery_payload(43125, "tok", 4242, "0.1.25");
        assert_eq!(payload["port"], 43125);
        assert_eq!(payload["token"], "tok");
        assert_eq!(payload["pid"], 4242);
        assert_eq!(payload["version"], "0.1.25");
    }

    fn ui_action(action: &str) -> ControlRequest {
        parse_control_request(&format!(
            r#"{{"op":"ui_action","id":"1","action":"{action}","args":{{}}}}"#
        ))
        .unwrap()
    }

    fn db_tool(func: &str) -> ControlRequest {
        parse_control_request(&format!(
            r#"{{"op":"db_tool","id":"1","func":"{func}","args":{{}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn every_request_maps_to_its_permission_group_or_stays_ungated() {
        for action in [
            "open_table",
            "focus_column",
            "focus_row",
            "focus_cell",
            "reveal_window",
        ] {
            assert_eq!(
                required_permission(&ui_action(action)),
                Some(McpPermission::Navigate),
                "{action} should require the navigate group"
            );
        }
        // refresh_table is never gated: writes keep the visible table
        // consistent through it.
        assert_eq!(required_permission(&ui_action("refresh_table")), None);
        assert_eq!(required_permission(&ui_action("bogus_action")), None);

        for func in READ_ONLY_DB_TOOLS
            .iter()
            .chain(crate::control_table_tools::READ_TOOLS)
            // It runs the statement before undoing it.
            .filter(|func| **func != "preview_write_query")
        {
            assert_eq!(
                required_permission(&db_tool(func)),
                None,
                "read tool {func} should stay ungated"
            );
        }
        assert_eq!(
            required_permission(&db_tool("run_write_query")),
            Some(McpPermission::WriteData)
        );
        assert_eq!(
            required_permission(&db_tool("apply_table_design_change")),
            Some(McpPermission::Schema)
        );
        assert_eq!(required_permission(&db_tool("create_table")), Some(McpPermission::Schema));
        for func in ["copy_tables", "rename_table", "drop_tables"] {
            assert_eq!(
                required_permission(&db_tool(func)),
                Some(McpPermission::ManageTables),
                "{func} should require the manage-tables group"
            );
        }
        assert_eq!(required_permission(&db_tool("unknown_tool")), None);

        assert_eq!(
            required_permission(
                &parse_control_request(r#"{"op":"import_table","id":"1","args":{}}"#).unwrap()
            ),
            Some(McpPermission::WriteData)
        );
        for action in ["list", "run"] {
            assert_eq!(
                required_permission(
                    &parse_control_request(&format!(
                        r#"{{"op":"table_transfer","id":"1","action":"{action}","args":{{}}}}"#
                    ))
                    .unwrap()
                ),
                Some(McpPermission::TableTransfer)
            );
        }
        for op in [
            r#"{"op":"hello","token":"t"}"#,
            r#"{"op":"get_context","id":"1"}"#,
            r#"{"op":"get_connections","id":"1"}"#,
            r#"{"op":"export_table","id":"1","args":{}}"#,
        ] {
            assert_eq!(
                required_permission(&parse_control_request(op).unwrap()),
                None,
                "{op} should stay ungated"
            );
        }
    }

    #[test]
    fn permission_labels_match_the_dialog_group_names() {
        assert_eq!(McpPermission::Navigate.label(), "操作黑猫界面");
        assert_eq!(McpPermission::WriteData.label(), "修改数据");
        assert_eq!(McpPermission::Schema.label(), "修改表结构");
        assert_eq!(McpPermission::ManageTables.label(), "复制、重命名和删除表");
        assert_eq!(McpPermission::TableTransfer.label(), "一键转表");
        let permissions = McpPermissions {
            navigate: false,
            write_data: false,
            schema: false,
            manage_tables: false,
            table_transfer: false,
            ..Default::default()
        };
        for permission in [
            McpPermission::Navigate,
            McpPermission::WriteData,
            McpPermission::Schema,
            McpPermission::ManageTables,
            McpPermission::TableTransfer,
        ] {
            assert!(!permission.granted(&permissions));
        }
        assert!(McpPermission::Navigate.granted(&McpPermissions::default()));
        assert!(McpPermission::TableTransfer.granted(&McpPermissions::default()));
    }

    #[test]
    fn permissions_default_to_on_and_serialize_camel_case() {
        let permissions = McpPermissions::default();
        assert!(permissions.navigate);
        assert!(permissions.write_data);
        assert!(permissions.schema);
        assert!(permissions.manage_tables);
        assert!(permissions.table_transfer);
        let value = serde_json::to_value(permissions).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "navigate": true,
                "writeData": true,
                "schema": true,
                "manageTables": true,
                "tableTransfer": true,
                "readProject": false,
                "scanRelations": false,
                "editRelations": false,
            })
        );
    }

    #[test]
    fn old_config_files_without_permissions_keep_everything_on() {
        // Files written before permission groups existed carry only `enabled`.
        let config = parse_control_config(r#"{"enabled":false}"#).unwrap();
        assert!(!config.enabled);
        assert_eq!(config.permissions, McpPermissions::default());

        let config = parse_control_config(r#"{"enabled":true}"#).unwrap();
        assert!(config.enabled);
        assert_eq!(config.permissions, McpPermissions::default());
    }

    #[test]
    fn writes_and_interface_actions_are_ordered_and_reads_are_free() {
        for func in ["run_write_query", "undo_ai_write", "preview_write_query", "create_table", "drop_tables", "apply_relation_rule"] {
            assert_eq!(lane_of(&db_tool(func)), Lane::Write, "{func}");
        }
        for func in ["run_read_query", "read_table_page", "list_ai_writes", "start_reference_scan", "get_table_design"] {
            assert_eq!(lane_of(&db_tool(func)), Lane::Read, "{func}");
        }
        assert_eq!(lane_of(&ui_action("open_table")), Lane::Interface);
        assert_eq!(lane_of(&ui_action("refresh_table")), Lane::Write);
        let transfer_list = parse_control_request(r#"{"op":"table_transfer","id":"1","action":"list","args":{}}"#).unwrap();
        let transfer_run = parse_control_request(r#"{"op":"table_transfer","id":"2","action":"run","args":{"template":"决胜2","confirmed":true}}"#).unwrap();
        assert_eq!(lane_of(&transfer_list), Lane::Read);
        assert_eq!(lane_of(&transfer_run), Lane::Write);
        assert_eq!(read_request_timeout(&transfer_list), Some(READ_DB_TOOL_TIMEOUT));
        assert_eq!(read_request_timeout(&transfer_run), None);
        assert_eq!(activity_kind(&transfer_list), Some(ControlActivityKind::Read));
        assert_eq!(activity_kind(&transfer_run), Some(ControlActivityKind::Write));
        assert_eq!(activity_kind(&db_tool("preview_write_query")), Some(ControlActivityKind::Read));
        assert_eq!(required_permission(&db_tool("preview_write_query")), Some(McpPermission::WriteData));
    }

    #[test]
    fn activity_tracker_tracks_concurrent_requests_and_returns_to_idle() {
        let tracker = ActivityTracker::default();
        assert_eq!(
            tracker.snapshot(),
            ControlActivitySnapshot {
                seq: 0,
                active_count: 0,
                active_kind: None,
            }
        );

        let (read_id, start_read) = tracker.begin(ControlActivityKind::Read);
        assert_eq!(start_read.seq, 1);
        assert_eq!(start_read.active_count, 1);
        assert_eq!(start_read.active_kind, Some(ControlActivityKind::Read));

        let start_payload =
            activity_event_payload("start", ControlActivityKind::Read, read_id, &start_read);
        assert_eq!(start_payload["phase"], "start");
        assert_eq!(start_payload["kind"], "read");
        assert_eq!(start_payload["id"], format!("activity-{read_id}"));
        assert_eq!(start_payload["seq"], 1);
        assert_eq!(start_payload["activeCount"], 1);
        assert_eq!(start_payload["activeKind"], "read");

        let (write_id, start_write) = tracker.begin(ControlActivityKind::Write);
        assert_ne!(read_id, write_id);
        assert_eq!(start_write.seq, 2);
        assert_eq!(start_write.active_count, 2);
        assert_eq!(start_write.active_kind, Some(ControlActivityKind::Write));

        let (ui_id, start_ui) = tracker.begin(ControlActivityKind::Ui);
        assert_eq!(start_ui.seq, 3);
        assert_eq!(start_ui.active_count, 3);
        assert_eq!(start_ui.active_kind, Some(ControlActivityKind::Write));

        let end_write = tracker.end(write_id).unwrap();
        assert_eq!(end_write.seq, 4);
        assert_eq!(end_write.active_count, 2);
        assert_eq!(end_write.active_kind, Some(ControlActivityKind::Ui));
        // Ending the same id twice is a no-op.
        assert_eq!(tracker.end(write_id), None);

        let end_ui = tracker.end(ui_id).unwrap();
        assert_eq!(end_ui.seq, 5);
        assert_eq!(end_ui.active_count, 1);
        assert_eq!(end_ui.active_kind, Some(ControlActivityKind::Read));

        let end_read = tracker.end(read_id).unwrap();
        assert_eq!(end_read.seq, 6);
        assert_eq!(end_read.active_count, 0);
        assert_eq!(end_read.active_kind, None);

        let end_payload =
            activity_event_payload("end", ControlActivityKind::Read, read_id, &end_read);
        assert_eq!(end_payload["activeCount"], 0);
        assert!(end_payload["activeKind"].is_null());
    }

    #[test]
    fn activity_tracker_drop_cleans_up_on_early_return_and_panic() {
        struct TrackerScope<'a> {
            tracker: &'a ActivityTracker,
            id: u64,
        }
        impl Drop for TrackerScope<'_> {
            fn drop(&mut self) {
                let _ = self.tracker.end(self.id);
            }
        }

        let tracker = ActivityTracker::default();
        let early_return = || {
            let (id, _) = tracker.begin(ControlActivityKind::Read);
            let _scope = TrackerScope {
                tracker: &tracker,
                id,
            };
            Err::<(), _>("early exit")
        };
        assert!(early_return().is_err());
        assert_eq!(tracker.snapshot().active_count, 0);
        assert_eq!(tracker.snapshot().active_kind, None);

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (id, _) = tracker.begin(ControlActivityKind::Read);
            let _scope = TrackerScope {
                tracker: &tracker,
                id,
            };
            panic!("boom");
        }));
        assert!(panicked.is_err());
        assert_eq!(tracker.snapshot().active_count, 0);
        assert_eq!(tracker.snapshot().active_kind, None);
    }

    #[test]
    fn read_request_timeout_bounds_reads_and_exports_without_aborting_writes() {
        for func in [
            "list_tables",
            "read_table_page",
            "run_read_query",
            "search_values",
            "get_database_profile",
            "preview_write_query",
        ] {
            assert_eq!(
                read_request_timeout(&db_tool(func)),
                Some(READ_DB_TOOL_TIMEOUT),
                "{func}"
            );
        }
        let export = parse_control_request(r#"{"op":"export_table","id":"1","args":{}}"#).unwrap();
        assert_eq!(read_request_timeout(&export), Some(EXPORT_TABLE_TIMEOUT));

        for func in [
            "run_write_query",
            "undo_ai_write",
            "apply_table_design_change",
            "create_table",
            "copy_tables",
            "rename_table",
            "drop_tables",
            "apply_relation_rule",
        ] {
            assert_eq!(read_request_timeout(&db_tool(func)), None, "{func}");
        }
        let import = parse_control_request(r#"{"op":"import_table","id":"1","args":{}}"#).unwrap();
        assert_eq!(read_request_timeout(&import), None);
        assert_eq!(read_request_timeout(&ui_action("open_table")), None);
        assert_eq!(
            read_request_timeout(&parse_control_request(r#"{"op":"get_context","id":"1"}"#).unwrap()),
            None
        );
    }

    #[test]
    fn activity_kind_classifies_requests() {
        for name in ["read_relation_code", "search_relation_code", "start_reference_scan", "preview_relation_rule", "test_relation_rule_page"] {
            assert_eq!(activity_kind(&db_tool(name)), Some(ControlActivityKind::Read));
        }
        assert_eq!(activity_kind(&db_tool("apply_relation_rule")), Some(ControlActivityKind::Write));
        assert_eq!(activity_kind(&ui_action("open_table")), Some(ControlActivityKind::Ui));
        assert_eq!(activity_kind(&ui_action("refresh_table")), Some(ControlActivityKind::Ui));
        assert_eq!(activity_kind(&db_tool("run_write_query")), Some(ControlActivityKind::Write));
        assert_eq!(activity_kind(&db_tool("drop_tables")), Some(ControlActivityKind::Write));
        assert_eq!(activity_kind(&db_tool("list_tables")), Some(ControlActivityKind::Read));
        assert_eq!(activity_kind(&parse_control_request(r#"{"op":"import_table","id":"1","args":{}}"#).unwrap()), Some(ControlActivityKind::Write));
        assert_eq!(activity_kind(&parse_control_request(r#"{"op":"get_context","id":"1"}"#).unwrap()), Some(ControlActivityKind::Read));
        assert_eq!(activity_kind(&parse_control_request(r#"{"op":"hello","token":"t"}"#).unwrap()), None);
    }

    #[test]
    fn new_ui_action_payloads_validate_and_passthrough() {
        let p = build_ui_action_payload("select_database", &serde_json::json!({"database":"game_db"}), "c", "d").unwrap();
        assert_eq!(p["database"], "game_db");
        assert!(build_ui_action_payload("select_database", &serde_json::json!({}), "c", "").is_err());
        let p = build_ui_action_payload("open_sql", &serde_json::json!({"sql":"SELECT 1","run":true}), "", "").unwrap();
        assert_eq!(p["sql"], "SELECT 1");
        assert!(build_ui_action_payload("open_sql", &serde_json::json!({"sql":"DELETE FROM t","run":true}), "", "").is_err());
        assert!(build_ui_action_payload("open_sql", &serde_json::json!({"sql":"DELETE FROM t"}), "", "").is_ok());
        let p = build_ui_action_payload("open_table", &serde_json::json!({"table":"hero","filter":"等级","filterMode":"fuzzy","sort":{"column":"id","descending":true}}), "", "").unwrap();
        assert_eq!(p["filter"], "等级");
        assert_eq!(p["sort"]["column"], "id");
        let p = build_ui_action_payload("select_range", &serde_json::json!({"table":"hero","startRowKey":"id=1","startColumn":"name"}), "", "").unwrap();
        assert_eq!(p["startColumn"], "name");
        assert!(build_ui_action_payload("select_range", &serde_json::json!({"table":"hero","startColumn":"name"}), "", "").is_err());
    }

    #[test]
    fn partial_permission_objects_default_the_missing_groups_to_on() {
        let config = parse_control_config(
            r#"{"enabled":true,"permissions":{"navigate":false,"writeData":false}}"#,
        )
        .unwrap();
        assert!(config.enabled);
        assert!(!config.permissions.navigate);
        assert!(!config.permissions.write_data);
        assert!(config.permissions.schema);
        assert!(config.permissions.manage_tables);

        let config = parse_control_config(r#"{"permissions":{"manageTables":false}}"#).unwrap();
        assert!(config.enabled);
        assert!(!config.permissions.manage_tables);
        assert!(config.permissions.navigate);
    }
}
