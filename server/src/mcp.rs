//! The central server's authenticated, stateless MCP transport.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::{db, mcp_mysql, mcp_schema};

mod access_requests;
mod discovery;
mod enrollment;

const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Client {
    id: String,
    #[serde(default)]
    self_account_id: Option<String>,
    #[serde(default)]
    token: String,
    username: String,
    svn_username: String,
    connections: Vec<String>,
    #[serde(default)]
    can_write: bool,
    #[serde(default)]
    schema_connections: Vec<String>,
    #[serde(default)]
    self_service_read: HashSet<String>,
    #[serde(default)]
    self_service_write: HashSet<String>,
    #[serde(default)]
    instance_data_url: Option<String>,
    #[serde(skip)]
    granted_read: HashSet<String>,
    #[serde(skip)]
    granted_write: HashSet<String>,
    #[serde(skip)]
    granted_schema: HashSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    clients: Vec<Client>,
    connections: Vec<mcp_mysql::Connection>,
    #[serde(default)]
    instance: Option<discovery::Instance>,
    #[serde(default, rename = "selfService")]
    self_service: SelfService,
    #[serde(skip)]
    catalog: Vec<Value>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SelfService {
    #[serde(default)]
    read: HashSet<String>,
    #[serde(default)]
    write: HashSet<String>,
    #[serde(default)]
    instance_data_url: Option<String>,
}

impl Client {
    fn self_registered(account_id: &str) -> Self {
        Self {
            id: account_id.into(),
            username: account_id.into(),
            token: String::new(),
            self_account_id: None,
            svn_username: String::new(),
            connections: Vec::new(),
            can_write: false,
            schema_connections: Vec::new(),
            self_service_read: HashSet::new(),
            self_service_write: HashSet::new(),
            instance_data_url: None,
            granted_read: HashSet::new(),
            granted_write: HashSet::new(),
            granted_schema: HashSet::new(),
        }
    }

    fn svn_user(&self) -> Option<&str> {
        (!self.svn_username.is_empty()).then_some(self.svn_username.as_str())
    }

    fn inherits_shared_connection(&self, connection: &mcp_mysql::Connection) -> bool {
        self.svn_user().is_some() && connection.shared_config
    }
}

fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|c| c.is_ascii_hexdigit())
}

fn tokens_match(configured: &str, supplied: &str) -> bool {
    if configured.len() != supplied.len() { return false; }
    configured
        .bytes()
        .zip(supplied.bytes())
        .fold(0u8, |different, (a, b)| different | (a ^ b))
        == 0
}

impl Config {
    async fn read(path: &Path) -> Result<Self, &'static str> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|_| "无法读取 MCP 配置")?;
        let config: Self = serde_json::from_slice(&bytes).map_err(|_| "MCP 配置格式错误")?;
        let mut connections = HashSet::new();
        for connection in &config.connections {
            if !connection.valid() || connection.id.starts_with("instance/") || !connections.insert(&connection.id) {
                return Err("MCP 连接 ID 或连接参数无效");
            }
        }
        let valid_access_id = |id: &String| {
            connections.contains(id)
                || config.instance.as_ref().is_some_and(|instance| instance.id == *id)
        };
        if config.self_service.read.union(&config.self_service.write).any(|id| !valid_access_id(id)) {
            return Err("公共自助范围引用了未配置的连接或实例");
        }
        if let Some(url) = &config.self_service.instance_data_url {
            if !config.instance.as_ref().is_some_and(|instance| instance.accepts_data_url(url)) {
                return Err("公共自助业务账号配置无效");
            }
        }
        let mut ids = HashSet::new();
        let mut tokens = HashSet::new();
        let mut self_ids = HashSet::new();
        for client in &config.clients {
            if let Some(url) = &client.instance_data_url {
                if !config.instance.as_ref().is_some_and(|instance| instance.accepts_data_url(url)) {
                    return Err("业务连接需要使用目录所在 MySQL 实例的业务账号");
                }
            }
            if let Some(id) = &client.self_account_id {
                if !id.strip_prefix("self-").and_then(|v| uuid::Uuid::parse_str(v).ok()).is_some_and(|uuid| format!("self-{uuid}") == *id) || !self_ids.insert(id) {
                    return Err("自助账号绑定格式无效或重复");
                }
            }
            if client.token.is_empty() && client.self_account_id.is_none() {
                return Err("客户端缺少凭据或自助账号绑定");
            }
            if client.self_service_read.union(&client.self_service_write).any(|id| !valid_access_id(id)) {
                return Err("自助授权引用了未配置的连接");
            }
            if client.id.trim().is_empty()
                || client.username.trim().is_empty()
                || client.svn_username.trim().is_empty()
                || !ids.insert(&client.id)
                || (!client.token.is_empty() && (!valid_token(&client.token) || !tokens.insert(&client.token)))
                || client
                    .connections
                    .iter()
                    .any(|id| !connections.contains(id))
                || client
                    .schema_connections
                    .iter()
                    .any(|id| !client.connections.contains(id))
            {
                return Err("MCP 客户端身份或连接授权无效");
            }
        }
        if let Some(instance) = &config.instance {
            if !instance.valid() || connections.contains(&instance.id) {
                return Err("MCP 实例配置无效");
            }
        }
        Ok(config)
    }
}

impl SelfService {
    fn apply_to(&self, client: &mut Client) {
        client.self_service_read.extend(self.read.iter().cloned());
        client.self_service_write.extend(self.write.iter().cloned());
        if client.instance_data_url.is_none() {
            client.instance_data_url.clone_from(&self.instance_data_url);
        }
    }
}

fn can_access_connection(client: &Client, connection: &mcp_mysql::Connection) -> bool {
    client.inherits_shared_connection(connection)
        || client.connections.contains(&connection.id)
        || client.granted_read.contains(&connection.id)
}

fn can_write_connection(client: &Client, connection: &mcp_mysql::Connection) -> bool {
    let assigned_write = client.can_write && client.connections.contains(&connection.id);
    connection.writable && (client.inherits_shared_connection(connection) || assigned_write || client.granted_write.contains(&connection.id))
}

fn can_change_schema(client: &Client, connection: &mcp_mysql::Connection) -> bool {
    connection.schema_writable
        && (client.inherits_shared_connection(connection)
            || client.schema_connections.contains(&connection.id)
            || client.granted_schema.contains(&connection.id))
}

pub async fn client_headers(path: &str, id: &str) -> Result<Value, &'static str> {
    let config = Config::read(Path::new(path)).await?;
    let client = config
        .clients
        .iter()
        .find(|client| client.id == id)
        .ok_or("MCP 客户端未配置")?;
    if client.token.is_empty() { return Err("自助账号凭据保存在使用者本机"); }
    Ok(json!({"Authorization": format!("Bearer {}", client.token)}))
}

#[derive(Clone)]
struct McpState {
    config_path: PathBuf,
    audit_pool: SqlitePool,
    max_revisions_per_table: usize,
}

pub fn router(
    config_path: PathBuf,
    audit_pool: SqlitePool,
    max_revisions_per_table: usize,
) -> Router {
    Router::new()
        .route("/mcp", post(handle))
        .route("/mcp/register", post(enrollment::bootstrap))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(McpState {
            config_path,
            audit_pool,
            max_revisions_per_table,
        })
}

#[derive(Deserialize)]
struct Request {
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

fn rpc_error(id: Value, code: i32, message: &str) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})).into_response()
}

async fn handle(
    State(state): State<McpState>,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Response {
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|v| valid_token(v))
    else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let mut config = match Config::read(&state.config_path).await {
        Ok(config) => config,
        Err(message) => return (StatusCode::SERVICE_UNAVAILABLE, message).into_response(),
    };
    let configured = config
        .clients
        .iter()
        .find(|client| tokens_match(&client.token, token));
    let mut self_account = None;
    let mut effective = if let Some(client) = configured {
        client.clone()
    } else {
        let registered = match enrollment::lookup(&state.audit_pool, token).await {
            Ok(Some(row)) => row,
            Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        };
        if request.method == "tools/call" && request.params["name"] == "renew_self" {
            return enrollment::renew(&state.audit_pool, token, request, registered).await;
        }
        let client = config.clients.iter()
            .find(|c| c.self_account_id.as_deref() == Some(&registered.0))
            .cloned()
            .unwrap_or_else(|| Client::self_registered(&registered.0));
        self_account = Some(registered);
        client
    };
    let user = if effective.svn_user().is_some() {
        match db::find_user_by_username(&state.audit_pool, &effective.username).await {
            Ok(Some(user)) if !user.token.is_empty() => user,
            Ok(_) => return (StatusCode::FORBIDDEN, "MCP 配置绑定的黑猫账号不存在").into_response(),
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        }
    } else if let Some((account, display, _)) = &self_account {
        db::UserRow {
            id: account.clone(),
            username: account.clone(),
            display_name: display.clone(),
            token: String::new(),
        }
    } else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if request.jsonrpc != "2.0" {
        return rpc_error(
            request.id.unwrap_or(Value::Null),
            -32600,
            "无效的 JSON-RPC 版本",
        );
    }
    config.self_service.apply_to(&mut effective);
    let discover = discovery::needed(&config, &effective, &request);
    let Some(id) = request.id else {
        // Notifications cannot invoke a database operation.
        return StatusCode::ACCEPTED.into_response();
    };
    if discover {
        if let Err(message) = discovery::expand(&mut config, &mut effective).await {
            let result = json!({"isError":true,"content":[{"type":"text","text":message}]});
            return Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response();
        }
    }
    if matches!(request.method.as_str(), "tools/list" | "tools/call") {
        if access_requests::load_grants(&state.audit_pool, &user.id, &config, &mut effective).await.is_err() {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    }
    let client = &effective;
    let result = match request.method.as_str() {
        "initialize" => {
            let version = request.params["protocolVersion"]
                .as_str()
                .filter(|version| PROTOCOL_VERSIONS.contains(version))
                .unwrap_or(PROTOCOL_VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "blackcat-server", "version": env!("CARGO_PKG_VERSION") },
            })
        }
        "ping" => json!({}),
        "tools/list" => {
            let mut visible=tools(&config, client);
            if self_account.is_some() { visible.push(enrollment::renew_tool()); }
            json!({"tools":visible})
        }
        "tools/call" => {
            let Some(name) = request.params.get("name").and_then(Value::as_str) else {
                return rpc_error(id, -32602, "缺少工具名称");
            };
            let arguments = request
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = tokio::time::timeout(
                Duration::from_secs(20),
                call_tool(&state, &config, client, &user, name, arguments),
            )
            .await
            .unwrap_or_else(|_| {
                Err("操作超时。若本次是写入，请用 requestId 核对审计和当前值。".into())
            });
            match result {
                Ok(mut data) => {
                    if name == "get_identity" {
                        if let Some((id, _, expires_at)) = &self_account {
                            data["selfAccountId"] = json!(id);
                            if client.svn_user().is_none() {
                                data["identityType"] = json!("selfRegistered");
                                data["expiresAt"] = json!(expires_at);
                            }
                        }
                    }
                    json!({"content":[{"type":"text","text":data.to_string()}]})
                }
                Err(message) => json!({"isError":true,"content":[{"type":"text","text":message}]}),
            }
        }
        _ => return rpc_error(id, -32601, "方法不存在"),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

fn tools(config: &Config, client: &Client) -> Vec<Value> {
    let string = json!({"type":"string", "minLength":1});
    let nullable = json!({"type":["string","null"]});
    let simple = json!({});
    let connection = json!({"connectionId": string});
    let table = json!({"connectionId":string,"table":string});
    let mut tools = vec![
        tool(
            "get_identity",
            "查看调用者对应的黑猫账号和 SVN 用户名。",
            &[],
            simple.clone(),
            true,
        ),
        tool(
            "list_connections",
            "列出已授权 connections 和实时发现的业务库 availableDatabases，包含各库可申请的读写范围。",
            &[],
            simple,
            true,
        ),
        tool(
            "request_database_access",
            "为当前账号申请权限。read 和 write 即时登记并生效，databases 返回实际覆盖的已接入库。scope 填库名、all_cfg_actcfg 或 all_databases。schema 单独申请。",
            &["scope", "permission", "reason"],
            json!({"scope":{"type":"string","minLength":1,"maxLength":64},
                "permission":{"enum":["read","write","schema"]},
                "reason":{"type":"string","minLength":1,"maxLength":500}}),
            false,
        ),
        tool(
            "list_access_requests",
            "查看当前调用者提交的数据库权限申请和审批状态。",
            &[],
            json!({}),
            true,
        ),
        tool(
            "list_operation_records",
            "查看当前黑猫账号的服务端 MCP 改动记录，包括 SVN 用户名和提交状态。",
            &[],
            json!({"limit":{"type":"integer","minimum":1,"maximum":100},"auditId":string}),
            true,
        ),
        tool(
            "list_tables",
            "列出连接中已授权的表。",
            &["connectionId"],
            connection,
            true,
        ),
        tool(
            "describe_table",
            "查看表字段、类型和主键。",
            &["connectionId", "table"],
            table,
            true,
        ),
        tool(
            "read_table_page",
            "分页读表。值以字符串或 null 返回，单个值最多 4096 字符。",
            &["connectionId", "table"],
            json!({"connectionId":string,"table":string,"offset":{"type":"integer","minimum":0,"maximum":1000000},
                "limit":{"type":"integer","minimum":1,"maximum":100}}),
            true,
        ),
    ];
    if config.instance.as_ref().is_some_and(|instance| client.self_service_write.contains(&instance.id)) || config.connections.iter().any(|connection| {
        access_requests::eligible(client, connection, "write")
    }) {
        tools.push(tool(
            "update_cell", "经用户确认后修改一行中的一个非主键字段。需完整主键、读到的旧值和本次请求 UUID。",
            &["connectionId","table","primaryKey","column","expectedValue","newValue","confirmed","requestId"],
            json!({"connectionId":string,"table":string,"primaryKey":{"type":"object","additionalProperties":{"type":"string"}},
                "column":string,"expectedValue":nullable,"newValue":nullable,"confirmed":{"type":"boolean"},
                "requestId":{"type":"string","format":"uuid"}}), false,
        ));
    }
    if (client.svn_user().is_some()
        && config.instance.as_ref().is_some_and(|instance| client.self_service_write.contains(&instance.id)))
        || config.connections.iter().any(|connection| {
            can_change_schema(client, connection) || access_requests::eligible(client, connection, "schema")
        })
    {
        let column = json!({
            "type":"object","additionalProperties":false,"required":["name","type","comment"],
            "properties":{"name":string,"type":{"enum":["tinyint","smallint","int","tinyintUnsigned",
                "smallintUnsigned","intUnsigned","char","varchar","text","json"]},
                "length":{"type":"integer","minimum":1,"maximum":255},
                "default":{"type":["integer","string"]},"comment":{"type":"string"},
                "after":string}
        });
        let change = json!({
            "type":"object","additionalProperties":false,"required":["kind"],
            "properties":{"kind":{"enum":["createTable","addColumns","renameColumn"]},
                "columns":{"type":"array","minItems":1,"maxItems":64,"items":column},
                "primaryKey":{"type":"array","minItems":1,"maxItems":16,"items":string},
                "comment":{"type":"string"},"from":string,"to":string}
        });
        tools.push(tool(
            "preview_schema_change", "预览授权表的建表、追加列或改列名，返回当前结构、SQL 和预览凭据。",
            &["connectionId","table","change"],
            json!({"connectionId":string,"table":string,"change":change}), true,
        ));
        tools.push(tool(
            "apply_schema_change", "经用户确认后执行已预览的结构变更。同一 requestId 不重复执行。",
            &["connectionId","table","change","previewToken","confirmed","requestId"],
            json!({"connectionId":string,"table":string,"change":change,"previewToken":string,
                "confirmed":{"type":"boolean"},"requestId":{"type":"string","format":"uuid"}}), false,
        ));
    }
    tools
}

fn tool(
    name: &str,
    description: &str,
    required: &[&str],
    properties: Value,
    read_only: bool,
) -> Value {
    json!({"name":name, "description":description, "inputSchema":{
        "type":"object","properties":properties,"required":required,"additionalProperties":false,
    }, "annotations":{"readOnlyHint":read_only,"destructiveHint":!read_only}})
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    connection_id: String,
    table: Option<String>,
    offset: Option<u32>,
    limit: Option<u32>,
}

async fn call_tool(
    state: &McpState,
    config: &Config,
    client: &Client,
    user: &db::UserRow,
    name: &str,
    arguments: Value,
) -> Result<Value, String> {
    match name {
        "get_identity" => {
            return Ok(json!({
                "username":user.username,"displayName":user.display_name,"svnUsername":client.svn_user(),
            }))
        }
        "list_connections" => {
            return Ok(json!({"availableDatabases":config.catalog,"connections": config.connections.iter()
            .filter(|connection| can_access_connection(client, connection))
            .map(|connection| json!({"connectionId":connection.id,"name":connection.name,
                "database":connection.database,"canWrite":can_write_connection(client, connection),
                "canChangeSchema":can_change_schema(client, connection)}))
            .collect::<Vec<_>>()}))
        }
        "request_database_access" => {
            let request = serde_json::from_value(arguments).map_err(|_| "数据库权限申请参数无效")?;
            return access_requests::submit(&state.audit_pool, config, user, client, request).await;
        }
        "list_access_requests" => {
            if arguments != json!({}) {
                return Err("查询本人的申请无需参数".into());
            }
            return access_requests::list(&state.audit_pool, user, client).await;
        }
        "list_operation_records" => {
            let limit = match arguments.get("limit") {
                Some(value) => value
                    .as_u64()
                    .filter(|limit| (1..=100).contains(limit))
                    .ok_or("limit 必须为 1–100")?,
                None => 20,
            };
            let audit_id = match arguments.get("auditId") {
                Some(value) => Some(value.as_str().ok_or("auditId 必须是字符串")?),
                None => None,
            };
            return list_operation_records(&state.audit_pool, &user.id, limit as i64, audit_id)
                .await;
        }
        _ => {}
    }
    let connection_id = arguments["connectionId"]
        .as_str()
        .ok_or("缺少 connectionId")?;
    let connection = config
        .connections
        .iter()
        .find(|connection| {
            connection.id == connection_id && can_access_connection(client, connection)
        })
        .ok_or("该连接未授权")?;
    let resolved;
    let connection = if connection.discovered
        && matches!(
            name,
            "describe_table" | "read_table_page" | "update_cell" | "preview_schema_change" | "apply_schema_change"
        )
    {
        let table = arguments["table"].as_str().ok_or("缺少表名")?;
        let creates = matches!(name, "preview_schema_change" | "apply_schema_change")
            && arguments["change"]["kind"].as_str() == Some("createTable");
        resolved = if creates {
            connection.resolve_new_table(table)?
        } else {
            connection.resolve_table(table).await?
        };
        &resolved
    } else {
        connection
    };
    if name == "update_cell" {
        if !can_write_connection(client, connection) {
            return Err("该连接未授权写入".into());
        }
        let edit = serde_json::from_value(arguments).map_err(|_| "改单元格参数格式错误")?;
        let audit = mcp_mysql::AuditContext {
            pool: &state.audit_pool,
            user,
            svn_username: client.svn_user(),
            max_revisions_per_table: state.max_revisions_per_table,
        };
        return mcp_mysql::update_cell(connection, edit, audit).await;
    }
    if matches!(name, "preview_schema_change" | "apply_schema_change") {
        if !can_change_schema(client, connection) {
            return Err("该连接未授权结构变更".into());
        }
        let request = serde_json::from_value(arguments).map_err(|_| "结构变更参数格式错误")?;
        let audit = mcp_mysql::AuditContext {
            pool: &state.audit_pool,
            user,
            svn_username: client.svn_user(),
            max_revisions_per_table: state.max_revisions_per_table,
        };
        return mcp_schema::change_schema(connection, request, audit, name == "apply_schema_change").await;
    }
    let target: Target = serde_json::from_value(arguments).map_err(|_| "查询参数格式错误")?;
    debug_assert_eq!(target.connection_id, connection.id);
    match name {
        "list_tables" => mcp_mysql::list_tables(connection).await,
        "describe_table" => {
            mcp_mysql::describe_table(connection, target.table.as_deref().ok_or("缺少表名")?).await
        }
        "read_table_page" => {
            mcp_mysql::read_table_page(
                connection,
                target.table.as_deref().ok_or("缺少表名")?,
                target.offset.unwrap_or(0),
                target.limit.unwrap_or(20),
            )
            .await
        }
        _ => Err("未知的 Blackcat MCP 工具".into()),
    }
}

async fn list_operation_records(
    pool: &SqlitePool,
    user_id: &str,
    limit: i64,
    audit_id: Option<&str>,
) -> Result<Value, String> {
    let rows = sqlx::query(
        "SELECT client_id, ts, username, svn_username, connection_id, database, table_name, \
                row_identity, column_name, old_value, new_value, status, operation \
         FROM audit_log WHERE user_id = ? AND client_id LIKE 'mcp:%' \
         AND (? IS NULL OR client_id = ?) \
         ORDER BY ts DESC, rowid DESC LIMIT ?",
    )
    .bind(user_id)
    .bind(audit_id)
    .bind(audit_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|_| "读取 MCP 操作记录失败")?;
    let records: Vec<_> = rows
        .iter()
        .map(|row| {
            let row_identity = row
                .get::<Option<String>, _>("row_identity")
                .and_then(|identity| serde_json::from_str::<Value>(&identity).ok());
            json!({
                "auditId": row.get::<String, _>("client_id"),
                "timestamp": row.get::<String, _>("ts"),
                "username": row.get::<String, _>("username"),
                "svnUsername": row.get::<Option<String>, _>("svn_username"),
                "connectionId": row.get::<String, _>("connection_id"),
                "database": row.get::<String, _>("database"),
                "table": row.get::<String, _>("table_name"),
                "operation": row.get::<String, _>("operation"),
                "primaryKey": row_identity,
                "column": row.get::<Option<String>, _>("column_name"),
                "oldValue": row.get::<Option<String>, _>("old_value"),
                "newValue": row.get::<Option<String>, _>("new_value"),
                "status": row.get::<String, _>("status"),
            })
        })
        .collect();
    Ok(json!({"records": records}))
}
