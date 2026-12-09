//! 黑猫 MCP 的自助读写授权与结构变更申请。

use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use super::{db::UserRow, mcp_mysql::Connection, Client, Config};

const MAX_PENDING: i64 = 32;
const RETAIN_DECISIONS: i64 = 32;
const MAX_ACTIVE_GRANTS: i64 = 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AccessRequest {
    scope: String,
    permission: String,
    reason: String,
}

fn receipt(row: SqliteRow) -> Value {
    json!({
        "requestId":row.get::<String, _>("request_id"),
        "scope":row.get::<String, _>("scope"),
        "permission":row.get::<String, _>("permission"),
        "reason":row.get::<String, _>("reason"),
        "createdAt":row.get::<String, _>("created_at"),
        "status":row.get::<String, _>("status")
    })
}

/// 以令牌绑定的身份登记申请。待审范围相同的重试返回原凭据。
pub(super) async fn submit(
    pool: &SqlitePool,
    config: &Config,
    user: &UserRow,
    client: &Client,
    request: AccessRequest,
) -> Result<Value, String> {
    let scope = request.scope.trim();
    let reason = request.reason.trim();
    if scope.is_empty()
        || scope.len() > 64
        || !scope
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Err(
            "scope 请填写具体库名（字母、数字、下划线）、all_cfg_actcfg 或 all_databases".into(),
        );
    }
    if !matches!(request.permission.as_str(), "read" | "write" | "schema") {
        return Err("permission 必须为 read、write 或 schema".into());
    }
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err("申请理由需为 1 至 500 个字符".into());
    }
    if request.permission == "schema" && client.svn_user().is_none() {
        return Err("表结构变更需要绑定业务账号".into());
    }
    let targets: Vec<_> = config
        .connections
        .iter()
        .filter(|c| matches_scope(scope, &c.database))
        .filter(|c| eligible(client, c, &request.permission))
        .map(|c| &c.database)
        .collect();
    if !targets.is_empty() {
        let mut result = grant(pool, user, client, scope, &request.permission, reason).await?;
        result["databases"] = json!(targets);
        return Ok(result);
    }
    if request.permission != "schema" {
        if request.permission == "write" {
            let reason = config.catalog.iter().find(|entry| entry["database"] == scope)
                .and_then(|entry| entry["writeBlockedBy"].as_str());
            match reason {
                Some("mysqlSelect") => return Err(format!("{scope} 业务连接缺少可识别的库级 SELECT 权限，写申请需要 SELECT 和 UPDATE")),
                Some("mysqlUpdate") => return Err(format!("{scope} 业务连接可读，缺少可识别的库级 UPDATE 权限")),
                Some("clientPolicy") => return Err(format!("当前客户端的自助写范围未包含 {scope} 所属实例")),
                _ => {}
            }
        }
        return Err("此范围没有已接入且允许本账号申请该权限的连接".into());
    }
    let db_error = |_| "保存 MCP 权限申请失败";
    let mut tx = pool.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO mcp_access_requests(request_id,user_id,client_id,svn_username,scope,permission,reason)
         SELECT ?,?,?,?,?,?,? WHERE
            (SELECT COUNT(*) FROM mcp_access_requests WHERE user_id=? AND status='pending') < ?
         ON CONFLICT(user_id,client_id,scope,permission) WHERE status='pending' DO NOTHING",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&user.id)
    .bind(&client.id)
    .bind(&client.svn_username)
    .bind(scope)
    .bind(&request.permission)
    .bind(reason)
    .bind(&user.id)
    .bind(MAX_PENDING)
    .execute(&mut *tx).await.map_err(db_error)?;
    let row = sqlx::query(
        "SELECT * FROM mcp_access_requests WHERE user_id=? AND client_id=?
         AND scope=? AND permission=? AND status='pending'",
    )
    .bind(&user.id)
    .bind(&client.id)
    .bind(scope)
    .bind(&request.permission)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?
    .ok_or("待审申请已满，请先联系管理员处理已有申请")?;
    // 每次受理时保留最近的已处理记录；待审申请受单独的容量限制。
    sqlx::query(
        "DELETE FROM mcp_access_requests WHERE rowid IN (
           SELECT rowid FROM mcp_access_requests WHERE user_id=? AND status<>'pending'
           AND request_id NOT IN (SELECT request_id FROM mcp_self_service_grants)
           ORDER BY rowid DESC LIMIT -1 OFFSET ?)",
    )
    .bind(&user.id)
    .bind(RETAIN_DECISIONS)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(receipt(row))
}

fn matches_scope(scope: &str, database: &str) -> bool {
    match scope {
        "all_databases" => true,
        "all_cfg_actcfg" => database.ends_with("cfg"),
        exact => exact == database,
    }
}

pub(super) fn eligible(client: &Client, conn: &Connection, permission: &str) -> bool {
    let shared = client.inherits_shared_connection(conn);
    let assigned = shared || client.connections.contains(&conn.id);
    if permission == "schema" {
        return client.svn_user().is_some()
            && conn.schema_writable
            && (shared || client.schema_connections.contains(&conn.id) || client.self_service_write.contains(&conn.id));
    }
    if permission == "write" {
        let assigned_write = assigned && (shared || client.can_write);
        return conn.writable && (assigned_write || client.self_service_write.contains(&conn.id));
    }
    assigned
        || client.self_service_read.contains(&conn.id)
        || client.self_service_write.contains(&conn.id)
}

/// 每次鉴权用当前服务端策略约束已登记的授权，配置收回立即生效。
pub(super) async fn load_grants(
    pool: &SqlitePool,
    user_id: &str,
    config: &Config,
    client: &mut Client,
) -> Result<(), sqlx::Error> {
    client.granted_read.clear();
    client.granted_write.clear();
    client.granted_schema.clear();
    if client.self_service_read.is_empty() && client.self_service_write.is_empty() {
        return Ok(());
    }
    let grants: Vec<(String, String)> = sqlx::query_as(
        "SELECT scope, permission FROM mcp_self_service_grants WHERE user_id=? AND client_id=?",
    )
    .bind(user_id)
    .bind(&client.id)
    .fetch_all(pool)
    .await?;
    for (scope, permission) in grants {
        for conn in &config.connections {
            if !matches_scope(&scope, &conn.database) || !eligible(client, conn, &permission) {
                continue;
            }
            client.granted_read.insert(conn.id.clone());
            if permission == "write" || (permission == "schema" && conn.writable) {
                client.granted_write.insert(conn.id.clone());
            }
            if permission == "schema" {
                client.granted_schema.insert(conn.id.clone());
            }
        }
    }
    Ok(())
}

/// 凭据和授权原子落库，同一主体与范围共用编号，升级旧待办时保留原编号。
async fn grant(
    pool: &SqlitePool,
    user: &UserRow,
    client: &Client,
    scope: &str,
    permission: &str,
    reason: &str,
) -> Result<Value, String> {
    let db_error = |_| "登记 MCP 自助授权失败";
    let mut tx = pool.begin().await.map_err(db_error)?;
    if client.svn_user().is_none() {
        super::enrollment::ensure_audit_user(&mut tx, &user.id).await?;
    }
    sqlx::query(
        "INSERT INTO mcp_self_service_grants(user_id,client_id,scope,permission,request_id)
         SELECT ?,?,?,?,COALESCE((SELECT request_id FROM mcp_access_requests
           WHERE user_id=? AND client_id=? AND scope=? AND permission=? AND status='pending'),?)
         WHERE (SELECT COUNT(*) FROM mcp_self_service_grants WHERE user_id=?) < ?
         ON CONFLICT(user_id,client_id,scope,permission) DO NOTHING",
    )
    .bind(&user.id)
    .bind(&client.id)
    .bind(scope)
    .bind(permission)
    .bind(&user.id)
    .bind(&client.id)
    .bind(scope)
    .bind(permission)
    .bind(Uuid::new_v4().to_string())
    .bind(&user.id)
    .bind(MAX_ACTIVE_GRANTS)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    let row = sqlx::query(
        "INSERT INTO mcp_access_requests(request_id,user_id,client_id,svn_username,scope,permission,reason,status)
         SELECT request_id,user_id,client_id,?,scope,permission,?,'approved' FROM mcp_self_service_grants
         WHERE user_id=? AND client_id=? AND scope=? AND permission=?
         ON CONFLICT(request_id) DO UPDATE SET status='approved' RETURNING *",
    )
    .bind(&client.svn_username).bind(reason).bind(&user.id).bind(&client.id).bind(scope).bind(permission)
    .fetch_optional(&mut *tx).await.map_err(db_error)?
    .ok_or("有效授权范围数量已达到上限")?;
    tx.commit().await.map_err(db_error)?;
    Ok(receipt(row))
}

/// 仅列出当前账号、当前 MCP 客户端的申请。
pub(super) async fn list(
    pool: &SqlitePool,
    user: &UserRow,
    client: &Client,
) -> Result<Value, String> {
    let rows = sqlx::query(
        "SELECT * FROM mcp_access_requests WHERE user_id=? AND client_id=? ORDER BY rowid DESC",
    )
    .bind(&user.id)
    .bind(&client.id)
    .fetch_all(pool)
    .await
    .map_err(|_| "读取权限申请失败")?;
    Ok(json!({"requests":rows.into_iter().map(receipt).collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db,
        mcp::{call_tool, tools, Config, McpState},
    };

    #[tokio::test]
    async fn shared_policy_requires_each_self_account_to_apply() {
        let pool = db::connect("sqlite://:memory:").await.unwrap();
        let config: Config = serde_json::from_value(json!({
            "clients":[],
            "connections":[{
                "id":"fixture",
                "name":"fixture",
                "url":"mysql://fixture@localhost",
                "database":"fixturecfg",
                "tables":["sample"],
                "writable":true,
                "schemaWritable":true,
                "sharedConfig":true
            }],
            "selfService":{"read":["fixture"],"write":["fixture"]}
        })).unwrap();
        let state = McpState {
            config_path: Default::default(),
            audit_pool: pool.clone(),
            max_revisions_per_table: 0,
        };
        let id = format!("self-{}", Uuid::new_v4());
        sqlx::query(
            "INSERT INTO mcp_self_accounts VALUES (?,?,'fixture-hash',?,'127.0.0.1',0)"
        ).bind(&id).bind("测试账号").bind(chrono::Utc::now().timestamp() + 60)
            .execute(&pool).await.unwrap();
        let user = db::UserRow {
            id: id.clone(), username: id.clone(), display_name: "测试账号".into(), token: String::new(),
        };
        let mut client = Client::self_registered(&id);
        config.self_service.apply_to(&mut client);
        let conn = &config.connections[0];
        assert!(!super::super::can_access_connection(&client, conn));
        assert!(!super::super::can_write_connection(&client, conn));
        assert!(!super::super::can_change_schema(&client, conn));
        assert!(tools(&config, &client).iter().any(|entry| entry["name"] == "update_cell"));
        let identity = call_tool(&state, &config, &client, &user, "get_identity", json!({})).await.unwrap();
        assert_eq!(identity["username"], id);
        assert!(identity["svnUsername"].is_null());
        let apply = |perm| json!({"scope":"fixturecfg","permission":perm,"reason":"测试"});
        assert!(call_tool(&state, &config, &client, &user, "request_database_access", apply("schema")).await.is_err());
        let read = call_tool(&state, &config, &client, &user, "request_database_access", apply("read")).await.unwrap();
        assert_eq!(read["databases"], json!(["fixturecfg"]));
        load_grants(&pool, &user.id, &config, &mut client).await.unwrap();
        assert!(super::super::can_access_connection(&client, conn));
        assert!(!super::super::can_write_connection(&client, conn));
        let first = call_tool(&state, &config, &client, &user, "request_database_access", apply("write")).await.unwrap();
        let retry = call_tool(&state, &config, &client, &user, "request_database_access", apply("write")).await.unwrap();
        assert_eq!(first["status"], "approved");
        assert_eq!(first["requestId"], retry["requestId"]);
        load_grants(&pool, &user.id, &config, &mut client).await.unwrap();
        assert!(super::super::can_write_connection(&client, conn));
        assert!(!super::super::can_change_schema(&client, conn));
        let empty_token = db::find_user_by_token(&pool, "").await.unwrap();
        assert!(empty_token.is_none());

        let mut other = Client::self_registered("self-other");
        config.self_service.apply_to(&mut other);
        load_grants(&pool, &other.id.clone(), &config, &mut other).await.unwrap();
        assert!(!super::super::can_access_connection(&other, conn));
    }

    #[tokio::test]
    async fn request_lifecycle_and_account_limits() {
        let pool = db::connect("sqlite://:memory:").await.unwrap();
        let state = McpState {
            config_path: Default::default(),
            audit_pool: pool.clone(),
            max_revisions_per_table: 0,
        };
        let mut client = serde_json::from_value::<Client>(json!({
            "id":"fixture", "username":"u", "svnUsername":"svn", "token":"unused", "connections":[]
        }))
        .unwrap();
        let config = Config {
            clients: vec![],
            connections: vec![],
            instance: None,
            self_service: Default::default(),
            catalog: vec![],
        };
        sqlx::query("INSERT INTO users VALUES ('1','u','U','unused','today'),('2','v','V','unused','today')")
            .execute(&pool).await.unwrap();
        let user = db::find_user_by_username(&pool, "u")
            .await
            .unwrap()
            .unwrap();
        let other = db::find_user_by_username(&pool, "v")
            .await
            .unwrap()
            .unwrap();
        let args =
            json!({"scope":"all_cfg_actcfg","permission":"schema","reason":"核对全分区配置"});
        let names = tools(&config, &client);
        assert!(names.iter().any(|t| t["name"] == "request_database_access"));
        let submit_request = |args| {
            call_tool(
                &state,
                &config,
                &client,
                &user,
                "request_database_access",
                args,
            )
        };
        let (first, duplicate) =
            tokio::join!(submit_request(args.clone()), submit_request(args.clone()));
        let first = first.unwrap();
        assert_eq!(first, duplicate.unwrap());
        assert_eq!(first["status"], "pending");
        assert_eq!(first["scope"], "all_cfg_actcfg");
        assert_eq!(first["permission"], "schema");
        assert_eq!(first["reason"], args["reason"]);
        assert!(Uuid::parse_str(first["requestId"].as_str().unwrap()).is_ok());
        for (key, value) in [
            ("scope", "*"),
            ("permission", "admin"),
            ("reason", "  "),
            ("username", "v"),
        ] {
            let mut invalid = args.clone();
            invalid[key] = json!(value);
            assert!(submit_request(invalid).await.is_err());
        }
        assert_eq!(
            list(&pool, &other, &client).await.unwrap()["requests"],
            json!([])
        );
        let unauthorized = call_tool(
            &state,
            &config,
            &client,
            &user,
            "list_connections",
            json!({}),
        )
        .await
        .unwrap();
        assert_eq!(unauthorized["connections"], json!([]));
        for i in 1..MAX_PENDING {
            let mut db = args.clone();
            db["scope"] = json!(format!("newsg_{i}cfg"));
            assert!(submit_request(db).await.is_ok());
        }
        assert_eq!(submit_request(args.clone()).await.unwrap(), first);
        assert!(submit_request(
            json!({"scope":"newsg_20actcfg","permission":"schema","reason":"活动配置"})
        )
        .await
        .is_err());
        sqlx::query("UPDATE mcp_access_requests SET status='rejected' WHERE request_id=?")
            .bind(first["requestId"].as_str().unwrap())
            .execute(&pool)
            .await
            .unwrap();
        let history = call_tool(
            &state,
            &config,
            &client,
            &user,
            "list_access_requests",
            json!({}),
        )
        .await
        .unwrap();
        assert!(history["requests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["requestId"] == first["requestId"] && r["status"] == "rejected"));
        assert_ne!(
            submit_request(args.clone()).await.unwrap()["requestId"],
            first["requestId"]
        );
        for _ in 0..3 {
            sqlx::query("UPDATE mcp_access_requests SET status='approved' WHERE status='pending'")
                .execute(&pool)
                .await
                .unwrap();
            submit_request(args.clone()).await.unwrap();
        }
        let history = list(&pool, &user, &client).await.unwrap();
        assert_eq!(
            history["requests"].as_array().unwrap().len(),
            RETAIN_DECISIONS as usize + 1
        );
        client.id = "another-token".into();
        assert_eq!(
            list(&pool, &user, &client).await.unwrap()["requests"],
            json!([])
        );
        let all = json!({"scope":"all_databases","permission":"read","reason":"核对全部数据库"});
        assert!(call_tool(
            &state,
            &config,
            &client,
            &user,
            "request_database_access",
            all
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn self_service_read_then_write() {
        let pool = db::connect("sqlite://:memory:").await.unwrap();
        sqlx::query("INSERT INTO users VALUES ('1','u','U','unused','today')")
            .execute(&pool)
            .await
            .unwrap();
        let user = db::find_user_by_username(&pool, "u")
            .await
            .unwrap()
            .unwrap();
        let client: Client = serde_json::from_value(json!({
            "id":"fixture","username":"u","svnUsername":"s","token":"unused","connections":[],
            "canWrite":true,"selfServiceRead":["db"],"selfServiceWrite":["db"]
        }))
        .unwrap();
        let config: Config = serde_json::from_value(json!({"clients":[], "connections":[{
            "id":"db","name":"三区","database":"newsg_3cfg","url":"mysql://localhost",
            "tables":["fixture"],"writable":true
        }]}))
        .unwrap();
        let conn = &config.connections[0];
        sqlx::query("INSERT INTO mcp_access_requests(request_id,user_id,client_id,svn_username,scope,permission,reason)
            VALUES('old','1','fixture','s','all_databases','read','已提交')")
            .execute(&pool).await.unwrap();
        let request = |scope: &str, perm: &str| AccessRequest {
            scope: scope.into(),
            permission: perm.into(),
            reason: "联测".into(),
        };
        let read = submit(
            &pool,
            &config,
            &user,
            &client,
            request("all_databases", "read"),
        )
        .await
        .unwrap();
        assert_eq!(read["requestId"], "old");
        assert_eq!(read["status"], "approved");
        assert_eq!(read["databases"], json!(["newsg_3cfg"]));
        let mut effective = client.clone();
        load_grants(&pool, &user.id, &config, &mut effective)
            .await
            .unwrap();
        assert!(super::super::can_access_connection(&effective, conn));
        assert!(!super::super::can_write_connection(&effective, conn));
        let (first, repeat) = tokio::join!(
            submit(
                &pool,
                &config,
                &user,
                &client,
                request("newsg_3cfg", "write")
            ),
            submit(
                &pool,
                &config,
                &user,
                &client,
                request("newsg_3cfg", "write")
            )
        );
        assert_eq!(first.unwrap(), repeat.unwrap());
        load_grants(&pool, &user.id, &config, &mut effective)
            .await
            .unwrap();
        assert!(super::super::can_write_connection(&effective, conn));
        assert!(!super::super::can_change_schema(&effective, conn));
        assert_eq!(
            list(&pool, &user, &client).await.unwrap()["requests"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let mut other = client.clone();
        other.id = "other".into();
        load_grants(&pool, &user.id, &config, &mut other)
            .await
            .unwrap();
        assert!(!super::super::can_access_connection(&other, conn));
        let mut revoked = client.clone();
        revoked.self_service_write.clear();
        load_grants(&pool, &user.id, &config, &mut revoked)
            .await
            .unwrap();
        assert!(!super::super::can_write_connection(&revoked, conn));
        assert!(submit(
            &pool,
            &config,
            &user,
            &revoked,
            request("newsg_3cfg", "write")
        )
        .await
        .is_err());
    }
}
