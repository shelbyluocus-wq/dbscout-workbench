//! 新 MCP 身份的自助注册。业务账号、SVN 绑定与自助身份使用独立的命名空间。

use super::{rpc_error, tool, McpState, Request, PROTOCOL_VERSIONS};
use axum::{
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

const CAPACITY: i64 = 2048;
const LIFETIME: i64 = 90 * 86400;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Registration {
    token_hash: String,
    display_name: String,
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn identity(id: &str, display: &str, expiry: i64) -> Value {
    json!({"username":id,"displayName":display,"svnUsername":null,"identityType":"selfRegistered","expiresAt":expiry})
}

async fn register(pool: &SqlitePool, args: Value, source_ip: &str) -> Result<Value, &'static str> {
    let req: Registration = serde_json::from_value(args).map_err(|_| "注册参数无效")?;
    let name = req.display_name.trim();
    if !valid_hash(&req.token_hash)
        || !(1..=64).contains(&name.chars().count())
        || name.chars().any(char::is_control)
    {
        return Err("请输入显示名和本机生成的令牌摘要");
    }
    let err = |_| "注册存储不可用";
    let now = chrono::Utc::now().timestamp();
    let mut tx = pool.begin().await.map_err(err)?;
    prune_expired(&mut tx, now).await.map_err(err)?;
    sqlx::query(
        "INSERT INTO mcp_self_accounts(account_id,display_name,token_hash,expires_at,source_ip,created_at)
        SELECT ?,?,?,?,?,? WHERE (SELECT count(*) FROM mcp_self_accounts) < ?
        AND (SELECT count(*) FROM mcp_self_accounts WHERE source_ip=? AND created_at>?) < 32
        ON CONFLICT(token_hash) DO NOTHING",
    )
    .bind(format!("self-{}", Uuid::new_v4()))
    .bind(name)
    .bind(&req.token_hash)
    .bind(now + LIFETIME)
    .bind(source_ip)
    .bind(now)
    .bind(CAPACITY)
    .bind(source_ip)
    .bind(now-3600)
    .execute(&mut *tx)
    .await
    .map_err(err)?;
    let (id, display, expiry): (String, String, i64) = sqlx::query_as(
        "SELECT account_id,display_name,expires_at FROM mcp_self_accounts WHERE token_hash=?",
    )
    .bind(req.token_hash)
    .fetch_optional(&mut *tx)
    .await
    .map_err(err)?
    .ok_or("注册数量已达上限，请稍后重试")?;
    tx.commit().await.map_err(err)?;
    Ok(identity(&id, &display, expiry))
}

/// 回收已到期身份的权限状态。仍被修改审计引用的身份随审计保留。
async fn prune_expired(tx: &mut Transaction<'_, Sqlite>, now: i64) -> Result<(), sqlx::Error> {
    for statement in [
        "DELETE FROM mcp_self_service_grants WHERE user_id=client_id AND user_id IN (SELECT account_id FROM mcp_self_accounts WHERE expires_at<=?)",
        "DELETE FROM mcp_access_requests WHERE user_id=client_id AND user_id IN (SELECT account_id FROM mcp_self_accounts WHERE expires_at<=?)",
        "DELETE FROM mcp_self_accounts WHERE expires_at<=?",
    ] {
        sqlx::query(statement).bind(now).execute(&mut **tx).await?;
    }
    sqlx::query(
        "DELETE FROM users WHERE token='' AND id=username AND id GLOB 'self-*'
          AND NOT EXISTS (SELECT 1 FROM mcp_self_accounts WHERE account_id=users.id)
          AND NOT EXISTS (SELECT 1 FROM audit_log WHERE user_id=users.id)",
    ).execute(&mut **tx).await?;
    Ok(())
}

/// 为自助身份登记审计主体并校验归属。桌面登录令牌留空。
pub(super) async fn ensure_audit_user(
    tx: &mut Transaction<'_, Sqlite>,
    account: &str,
) -> Result<(), &'static str> {
    let err = |_| "无法登记自助账号的审计身份";
    let now = chrono::Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO users(id,username,display_name,token,created_at)
         SELECT account_id,account_id,display_name,'',datetime(created_at,'unixepoch')
         FROM mcp_self_accounts WHERE account_id=? AND expires_at>?
         ON CONFLICT DO NOTHING",
    ).bind(account).bind(now).execute(&mut **tx).await.map_err(err)?;
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM mcp_self_accounts a JOIN users u ON u.id=a.account_id
         WHERE a.account_id=? AND a.expires_at>? AND u.username=a.account_id AND u.token='')",
    ).bind(account).bind(now).fetch_one(&mut **tx).await.map_err(err)?;
    if !valid {
        return Err("自助账号已到期或审计身份冲突");
    }
    Ok(())
}

fn handshake(req: &Request) -> Value {
    let version = req.params["protocolVersion"]
        .as_str()
        .filter(|v| PROTOCOL_VERSIONS.contains(v))
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"blackcat-server","version":env!("CARGO_PKG_VERSION")}})
}

fn reply(id: Value, result: Value) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

fn tool_result(value: Result<Value, &str>) -> Value {
    match value {
        Ok(data) => json!({"content":[{"type":"text","text":data.to_string()}]}),
        Err(msg) => json!({"isError":true,"content":[{"type":"text","text":msg}]}),
    }
}

pub(super) async fn bootstrap(
    State(state): State<McpState>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<Request>,
) -> Response {
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req.jsonrpc != "2.0" {
        return rpc_error(
            req.id.unwrap_or(Value::Null),
            -32600,
            "无效的 JSON-RPC 版本",
        );
    }
    let Some(id) = req.id.clone() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let result = match req.method.as_str() {
        "initialize" => handshake(&req),
        "ping" => json!({}),
        "tools/list" => {
            json!({"tools":[tool("register_self","注册本人的新 MCP 身份，返回唯一账号 ID。令牌由客户端本地生成。",
            &["displayName","tokenHash"],json!({"displayName":{"type":"string","minLength":1,"maxLength":64},"tokenHash":{"type":"string","pattern":"^[0-9a-f]{64}$"}}),false)]})
        }
        "tools/call" if req.params["name"] == "register_self" => tool_result(
            register(
                &state.audit_pool,
                req.params["arguments"].clone(),
                &peer.ip().to_string(),
            )
            .await,
        ),
        "tools/call" => return rpc_error(id, -32602, "本入口仅提供 register_self"),
        _ => return rpc_error(id, -32601, "方法不存在"),
    };
    reply(id, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn enrollment_ownership_expiry_and_limits() {
        let pool = crate::db::connect("sqlite://:memory:").await.unwrap();
        let token = "a".repeat(64);
        let args = json!({"displayName":"测试显示名","tokenHash":format!("{:x}",Sha256::digest(token.as_bytes()))});
        let enroll = |args| register(&pool, args, "192.0.2.1");
        let (first, retry) = tokio::join!(enroll(args.clone()), enroll(args.clone()));
        let first = first.unwrap();
        assert_eq!(first, retry.unwrap());
        assert!(first["username"].as_str().unwrap().starts_with("self-"));
        assert!(first["svnUsername"].is_null());
        let mut invalid = args.clone();
        invalid["svnUsername"] = json!("somebody");
        assert!(enroll(invalid).await.is_err());
        assert!(lookup(&pool, &"b".repeat(64)).await.unwrap().is_none());
        let row = lookup(&pool, &token).await.unwrap().unwrap();
        let request = Request {
            jsonrpc: "2.0".into(),
            id: Some(json!(1)),
            method: "tools/call".into(),
            params: json!({"name":"renew_self","arguments":{}}),
        };
        sqlx::query("UPDATE mcp_self_accounts SET expires_at=?")
            .bind(chrono::Utc::now().timestamp() + 30)
            .execute(&pool)
            .await
            .unwrap();
        renew(&pool, &token, request, row.clone()).await;
        assert!(
            lookup(&pool, &token).await.unwrap().unwrap().2
                > chrono::Utc::now().timestamp() + 86400
        );
        for n in 1..32 {
            enroll(json!({"displayName":"同一显示名","tokenHash":format!("{n:064x}")}))
                .await
                .unwrap();
        }
        assert!(
            enroll(json!({"displayName":"超限","tokenHash":"b".repeat(64)}))
                .await
                .is_err()
        );
        assert_eq!(
            enroll(args.clone()).await.unwrap()["username"],
            first["username"]
        );
        sqlx::query("UPDATE mcp_self_accounts SET expires_at=0 WHERE account_id=?")
            .bind(&row.0)
            .execute(&pool)
            .await
            .unwrap();
        assert!(lookup(&pool, &token).await.unwrap().is_none());
        assert_ne!(enroll(args).await.unwrap()["username"], first["username"]);
    }
}

pub(super) fn renew_tool() -> Value {
    tool(
        "renew_self",
        "用当前个人令牌延长本账号的有效期。",
        &[],
        json!({}),
        false,
    )
}

pub(super) async fn lookup(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<(String, String, i64)>, sqlx::Error> {
    let hash = format!("{:x}", Sha256::digest(token.as_bytes()));
    sqlx::query_as(
        "SELECT account_id,display_name,expires_at FROM mcp_self_accounts WHERE token_hash=? AND expires_at>?")
        .bind(hash).bind(chrono::Utc::now().timestamp()).fetch_optional(pool).await
}

pub(super) async fn renew(
    pool: &SqlitePool,
    token: &str,
    req: Request,
    registered: (String, String, i64),
) -> Response {
    let (account, display, _) = registered;
    if req.jsonrpc != "2.0" {
        return rpc_error(
            req.id.unwrap_or(Value::Null),
            -32600,
            "无效的 JSON-RPC 版本",
        );
    }
    let Some(id) = req.id.clone() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let now = chrono::Utc::now().timestamp();
    let expiry = now + LIFETIME;
    let hash = format!("{:x}", Sha256::digest(token.as_bytes()));
    let updated = sqlx::query("UPDATE mcp_self_accounts SET expires_at=? WHERE token_hash=? AND expires_at>?")
        .bind(expiry).bind(hash).bind(now).execute(pool).await;
    let result = match updated {
        Ok(result) if result.rows_affected() == 1 => Ok(identity(&account, &display, expiry)),
        _ => Err("自助账号续期失败"),
    };
    reply(id, tool_result(result))
}
